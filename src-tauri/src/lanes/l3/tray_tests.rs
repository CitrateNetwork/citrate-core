//! L3-WP16 part a: the close-to-tray rule, the menu model and the setting (lanes/L3 WP16 RED list).

use super::tray::{
    load_tray_prefs, menu_items, on_close_requested, quit_label, save_tray_prefs, CloseAction,
    MenuAction, MenuFacts, TrayPrefs, MAIN_WINDOW, TRAY_PREFS_FILE,
};
use std::path::PathBuf;

const TRAY_SRC: &str = include_str!("tray.rs");
const HOOKS_SRC: &str = include_str!("hooks.rs");
const LIB_SRC: &str = include_str!("../../lib.rs");

fn scratch(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("l3-tray-{name}-{}-{nanos}", std::process::id()))
}

fn on() -> Result<TrayPrefs, String> {
    Ok(TrayPrefs { keep_running: true })
}
fn off() -> Result<TrayPrefs, String> {
    Ok(TrayPrefs {
        keep_running: false,
    })
}
fn facts(waiting: u32, svc_attached: bool) -> MenuFacts {
    MenuFacts {
        waiting,
        quiet_hours_on: false,
        svc_attached,
    }
}

#[test]
fn keep_running_is_on_by_default() {
    // Owner decision 2026-11-30 01:00Z.
    assert!(TrayPrefs::default().keep_running);
    let dir = scratch("default");
    assert_eq!(load_tray_prefs(&dir), Ok(TrayPrefs { keep_running: true }));
}

#[test]
fn close_requested_hides_when_keep_running_on() {
    assert_eq!(
        on_close_requested(MAIN_WINDOW, &on(), true),
        CloseAction::Hide
    );
}

#[test]
fn close_requested_quits_when_off() {
    assert_eq!(
        on_close_requested(MAIN_WINDOW, &off(), true),
        CloseAction::Close
    );
}

#[test]
fn close_requested_quits_when_no_tray_icon_exists() {
    // A hidden window with no icon to bring it back would strand the member.
    assert_eq!(
        on_close_requested(MAIN_WINDOW, &on(), false),
        CloseAction::Close
    );
}

#[test]
fn close_requested_quits_when_the_setting_is_unreadable() {
    let damaged: Result<TrayPrefs, String> = Err("damaged".into());
    assert_eq!(
        on_close_requested(MAIN_WINDOW, &damaged, true),
        CloseAction::Close
    );
}

#[test]
fn pop_out_windows_close_as_before() {
    for label in ["popout-code", "popout", "Main", ""] {
        assert_eq!(
            on_close_requested(label, &on(), true),
            CloseAction::Close,
            "{label}"
        );
    }
}

#[test]
fn damaged_setting_file_is_an_error_never_on() {
    let dir = scratch("damaged");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(TRAY_PREFS_FILE), b"{\"keepRunning\": \"yes\"}").unwrap();
    assert!(load_tray_prefs(&dir).is_err());
    std::fs::write(
        dir.join(TRAY_PREFS_FILE),
        b"{\"keepRunning\": true, \"x\": 1}",
    )
    .unwrap();
    assert!(load_tray_prefs(&dir).is_err());
}

#[test]
fn setting_round_trips() {
    let dir = scratch("roundtrip");
    let saved = save_tray_prefs(
        &dir,
        TrayPrefs {
            keep_running: false,
        },
    )
    .unwrap();
    assert!(!saved.keep_running);
    assert_eq!(
        load_tray_prefs(&dir),
        Ok(TrayPrefs {
            keep_running: false
        })
    );
    let raw = std::fs::read_to_string(dir.join(TRAY_PREFS_FILE)).unwrap();
    assert!(raw.contains("\"keepRunning\": false"), "{raw}");
}

#[test]
fn quit_item_calls_shutdown_all_sidecars() {
    // Quit goes through AppHandle::exit, so lib.rs's ExitRequested arm runs the existing teardown.
    let arm = TRAY_SRC
        .rsplit("MenuAction::Quit => ")
        .next()
        .expect("the Quit arm in on_menu (the last match arm on Quit)");
    assert!(
        arm.trim_start().starts_with("app.exit(0)"),
        "Quit must call app.exit(0)"
    );
    let run = LIB_SRC
        .split(".run(|app_handle, event|")
        .nth(1)
        .expect("lib.rs run closure");
    let exit_arm = run
        .split("shutdown_all_sidecars(app_handle)")
        .next()
        .unwrap();
    assert!(
        exit_arm.contains("tauri::RunEvent::ExitRequested"),
        "teardown runs on ExitRequested"
    );
    // The tray never prevents an exit.
    assert!(!TRAY_SRC.contains("prevent_exit"));
}

#[test]
fn menu_lists_waiting_count_without_titles() {
    let labels = |n| -> Vec<String> {
        menu_items(&facts(n, false))
            .into_iter()
            .map(|(_, l)| l)
            .collect()
    };
    assert!(labels(0).contains(&"Inbox".to_string()));
    assert!(labels(3).contains(&"Inbox (3 waiting)".to_string()));
    assert!(labels(250).contains(&"Inbox (99+ waiting)".to_string()));
    // The only input from the inbox is a number.
    assert!(TRAY_SRC.contains("pub async fn tray_set_waiting(app: tauri::AppHandle, count: u32)"));
    let actions: Vec<MenuAction> = menu_items(&facts(1, false))
        .into_iter()
        .map(|(a, _)| a)
        .collect();
    assert_eq!(actions, MenuAction::ALL.to_vec());
}

#[test]
fn no_approve_or_sign_menu_item() {
    for svc in [false, true] {
        for quiet in [false, true] {
            let f = MenuFacts {
                waiting: 2,
                quiet_hours_on: quiet,
                svc_attached: svc,
            };
            for (action, label) in menu_items(&f) {
                let l = format!("{} {}", action.id(), label).to_lowercase();
                for word in ["approve", "sign", "confirm", "accept", "send", "allow"] {
                    assert!(!l.contains(word), "{word} in {l}");
                }
            }
        }
    }
    // Source scan: the tray reaches no ceremony, signing or approval code.
    for needle in ["ceremony", "sign_", "approve", "wallet", "custody"] {
        assert!(!TRAY_SRC.contains(needle), "tray.rs names {needle}");
    }
}

#[test]
fn svc_present_changes_quit_copy() {
    assert_eq!(quit_label(false), "Quit (your node stops)");
    assert_eq!(quit_label(true), "Quit Citrate");
    let quit = |svc| {
        menu_items(&facts(0, svc))
            .into_iter()
            .find(|(a, _)| *a == MenuAction::Quit)
            .map(|(_, l)| l)
    };
    assert_eq!(quit(false).as_deref(), Some("Quit (your node stops)"));
    assert_eq!(quit(true).as_deref(), Some("Quit Citrate"));
    // The tray never starts or stops the service.
    for op in ["SvcOp::", "svc_units", "install("] {
        assert!(!TRAY_SRC.contains(op), "tray.rs uses {op}");
    }
}

#[test]
fn quiet_hours_item_says_what_it_does() {
    let label = |quiet_hours_on| {
        menu_items(&MenuFacts {
            waiting: 0,
            quiet_hours_on,
            svc_attached: false,
        })[2]
            .1
            .clone()
    };
    assert_eq!(label(false), "Turn quiet hours on");
    assert_eq!(label(true), "Turn quiet hours off");
}

#[test]
fn menu_ids_round_trip_and_copy_has_no_em_dash() {
    for a in MenuAction::ALL {
        assert_eq!(MenuAction::from_id(a.id()), Some(a));
    }
    assert_eq!(MenuAction::from_id("tray-approve"), None);
    for (_, l) in menu_items(&facts(5, true)) {
        assert!(!l.contains('\u{2014}'), "{l}");
    }
}

#[test]
fn hooks_add_the_plugin_and_guard_the_tray_build() {
    assert!(HOOKS_SRC.contains("builder.plugin(super::tray::plugin())"));
    assert!(
        HOOKS_SRC.contains("catch_unwind"),
        "a missing AppIndicator must not crash start-up"
    );
    // A failed build is reported and start-up goes on.
    let setup = HOOKS_SRC.split("pub(crate) fn setup").nth(1).unwrap();
    assert!(!setup.contains("tray::build(handle))?"));
}
