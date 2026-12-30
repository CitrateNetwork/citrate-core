//! Native Linux HTTPS handoff. A detached xdg-open spawn can succeed even when
//! the helper then exits unsuccessfully. Ask GIO directly and let the user
//! choose a different registered HTTPS handler on a fresh attempt.
//!
//! The chooser receives only the HTTPS content type. No authorization URL,
//! verifier or token goes to the renderer, clipboard, shell or app log.
use super::{AuthError, CancelToken, Result, SystemBrowser};
use gtk::{gio, glib, prelude::*};
use std::time::{Duration, Instant};
use tauri::Manager;

const HANDLER: &str = "x-scheme-handler/https";
const PICK_TIMEOUT: Duration = Duration::from_secs(60);

pub(super) struct Desktop<'a> {
    pub app: &'a tauri::AppHandle,
    pub cancel: &'a CancelToken,
    pub choose: bool,
}

impl SystemBrowser for Desktop<'_> {
    fn open_url(&self, url: &str) -> Result<()> {
        let choice = if self.choose {
            Some(self.pick()?)
        } else {
            None
        };
        if self.cancel.is_cancelled() {
            return Err(AuthError::SignInCancelled);
        }
        launch(url, choice.as_deref())
    }
}

impl Desktop<'_> {
    fn pick(&self) -> Result<String> {
        let window = self
            .app
            .get_webview_window("main")
            .ok_or(AuthError::BrowserUnavailable)?;
        let (send, receive) = std::sync::mpsc::channel();
        let cancel = self.cancel.clone();
        let deadline = Instant::now() + PICK_TIMEOUT;
        self.app
            .run_on_main_thread(move || {
                let Ok(parent) = window.gtk_window() else {
                    let _ = send.send(Err(AuthError::BrowserUnavailable));
                    return;
                };
                glib::MainContext::default().spawn_local(async move {
                    let _ = send.send(pick_browser(&parent, cancel, deadline).await);
                });
            })
            .map_err(|_| AuthError::BrowserUnavailable)?;
        receive
            .recv_timeout(PICK_TIMEOUT + Duration::from_secs(1))
            .map_err(|_| AuthError::BrowserUnavailable)?
    }
}

async fn pick_browser(
    parent: &gtk::ApplicationWindow,
    cancel: CancelToken,
    deadline: Instant,
) -> Result<String> {
    if cancel.is_cancelled() || Instant::now() >= deadline {
        return Err(AuthError::SignInCancelled);
    }
    let dialog = gtk::AppChooserDialog::for_content_type(
        Some(parent),
        gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
        HANDLER,
    );
    dialog.set_heading("Choose a web browser to sign in at auth.citrate.ai");
    // Even if a second login supersedes this one, a stale dialog cannot launch the browser.
    let weak = dialog.downgrade();
    let timer = glib::timeout_add_local(Duration::from_millis(200), move || {
        if cancel.is_cancelled() || Instant::now() >= deadline {
            if let Some(dialog) = weak.upgrade() {
                dialog.response(gtk::ResponseType::Cancel);
            }
        }
        glib::ControlFlow::Continue
    });
    let response = dialog.run_future().await;
    timer.remove();
    let picked = if response == gtk::ResponseType::Ok && Instant::now() < deadline {
        dialog
            .app_info()
            .and_then(|app| app.id())
            .map(|id| id.to_string())
            .ok_or(AuthError::BrowserUnavailable)
    } else {
        Err(AuthError::SignInCancelled)
    };
    dialog.close();
    picked
}

fn launch(url: &str, chosen: Option<&str>) -> Result<()> {
    let context = gio::AppLaunchContext::new();
    if std::env::var_os("APPIMAGE").is_some() {
        // AppImage libraries and module paths belong to Core, not to the host browser.
        // Keep the display, Wayland, D-Bus and desktop session intact.
        for key in [
            "APPIMAGE",
            "APPDIR",
            "LD_LIBRARY_PATH",
            "LD_PRELOAD",
            "GIO_MODULE_DIR",
            "GIO_EXTRA_MODULES",
            "GSETTINGS_SCHEMA_DIR",
            "GTK_PATH",
            "GTK_EXE_PREFIX",
            "GTK_DATA_PREFIX",
            "GDK_PIXBUF_MODULE_FILE",
            "GDK_PIXBUF_MODULEDIR",
        ] {
            context.unsetenv(key);
        }
    }
    match chosen {
        None => gio::AppInfo::launch_default_for_uri(url, Some(&context)),
        Some(id) => {
            // GTK also lets the user browse unrelated applications. Never send the
            // request to a handler that isn't registered for HTTPS.
            let browser = gio::AppInfo::all_for_type(HANDLER)
                .into_iter()
                .find(|app| app.supports_uris() && app.id().as_deref() == Some(id))
                .ok_or(AuthError::BrowserUnavailable)?;
            browser.launch_uris(&[url], Some(&context))
        }
    }
    .map_err(|_| AuthError::BrowserUnavailable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unregistered_chooser_entry_cannot_receive_the_login_url() {
        assert_eq!(
            launch("https://auth.citrate.ai/auth", Some("")),
            Err(AuthError::BrowserUnavailable)
        );
    }

    #[test]
    #[ignore = "requires an isolated Xvfb and D-Bus session via scripts/ci/linux-native-acceptance/browser-opener.py (#2080)"]
    fn wp53_private_desktop() {
        assert_eq!(std::env::var("WP53_FIXTURE").as_deref(), Ok("1"));
        gtk::init().expect("private Xvfb");
        let default = gio::AppInfo::default_for_uri_scheme("https").expect("test default");
        assert_eq!(default.id().as_deref(), Some("wp53-default.desktop"));
        let trace =
            std::path::PathBuf::from(std::env::var_os("HOME").expect("test home")).join("trace");
        let wait_for = |expected: &str| {
            for _ in 0..100 {
                if std::fs::read_to_string(&trace).unwrap_or_default() == expected {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!("unexpected browser handoff");
        };
        let uri = "https://example.invalid/auth?state=TEST123&nonce=TEST456&code_challenge=TEST789";
        // The old detached launcher reports success even though xdg-open exits 4.
        assert!(tauri_plugin_opener::open_url(uri, None::<&str>).is_ok());
        wait_for("failed\n");
        launch(uri, None).expect("default desktop");
        wait_for("failed\ndefault\n");
        let app = gtk::Application::new(
            Some("ai.citrate.BrowserTest"),
            gio::ApplicationFlags::empty(),
        );
        app.register(None::<&gio::Cancellable>)
            .expect("test application");
        let parent = gtk::ApplicationWindow::new(&app);
        parent.show();
        let context = glib::MainContext::default();
        for answer in [gtk::ResponseType::Cancel, gtk::ResponseType::Ok] {
            glib::timeout_add_local_once(Duration::from_millis(350), move || {
                for window in gtk::Window::list_toplevels() {
                    if let Ok(dialog) = window.downcast::<gtk::AppChooserDialog>() {
                        dialog.response(answer);
                    }
                }
            });
            let choice = context.block_on(pick_browser(
                &parent,
                CancelToken::new(),
                Instant::now() + Duration::from_secs(3),
            ));
            match answer {
                gtk::ResponseType::Cancel => assert_eq!(choice, Err(AuthError::SignInCancelled)),
                _ => assert!(matches!(
                    choice.as_deref(),
                    Ok("wp53-default.desktop" | "wp53-manual.desktop")
                )),
            }
        }
        launch(uri, Some("wp53-manual.desktop")).expect("explicit handler");
        wait_for("failed\ndefault\nmanual\n");
    }
}
