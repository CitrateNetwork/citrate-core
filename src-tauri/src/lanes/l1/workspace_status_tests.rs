//! L1-WP21 part c tests: the workspace status the terminal default and the upgrade card read.

use super::*;
use std::path::PathBuf;

static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct Fx {
    base: PathBuf,
    home: PathBuf,
    store: GrantStore,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn fx() -> Fx {
    let raw = std::env::temp_dir().join(format!(
        "core-workspace-status-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&raw);
    for d in ["home/Citrate Workspace", "appdata"] {
        std::fs::create_dir_all(raw.join(d)).expect("mkdir");
    }
    let base = raw.canonicalize().expect("canonical");
    let home = base.join("home");
    let app = base.join("appdata");
    let store = GrantStore::new(app.clone(), home.clone()).protecting(app);
    Fx { base, home, store }
}

fn ws(f: &Fx) -> PathBuf {
    f.home.join(WORKSPACE_DIR_NAME)
}

#[test]
fn fresh_install_with_the_grant_turns_the_terminal_default_on() {
    let f = fx();
    f.store.add_folder(&ws(&f), true, true, 1).expect("grant");
    let st = status(&f.home, &f.store, Some(InstallKind::New), false);
    assert_eq!(st.path, ws(&f).display().to_string());
    assert!(st.granted);
    assert_eq!(
        st.fresh_default,
        cfg!(unix),
        "Windows: first run grants nothing"
    );
}

#[test]
fn upgrade_grants_nothing_and_has_no_fresh_default() {
    let f = fx();
    let st = status(&f.home, &f.store, Some(InstallKind::Upgrade), false);
    assert!(
        !st.granted && !st.fresh_default,
        "the checklist card offers it"
    );
    // Even a workspace the member granted by hand on an upgrade is not a fresh default.
    f.store.add_folder(&ws(&f), true, true, 1).expect("grant");
    let st = status(&f.home, &f.store, Some(InstallKind::Upgrade), false);
    assert!(st.granted && !st.fresh_default);
}

#[test]
fn revoke_turns_tools_off() {
    let f = fx();
    let ids = f.store.add_folder(&ws(&f), true, true, 1).expect("grant");
    assert!(status(&f.home, &f.store, Some(InstallKind::New), false).granted);
    f.store.revoke(&ids[0], 2).expect("revoke");
    let st = status(&f.home, &f.store, Some(InstallKind::New), false);
    assert!(
        !st.granted && !st.fresh_default,
        "one of the two grants gone is enough"
    );
}

#[test]
fn read_only_or_another_folder_is_not_the_workspace_grant() {
    let f = fx();
    f.store
        .add_folder(&ws(&f), true, false, 1)
        .expect("read only");
    assert!(!status(&f.home, &f.store, Some(InstallKind::New), false).granted);
    let f = fx();
    let other = f.home.join("Projects");
    std::fs::create_dir_all(&other).expect("mkdir");
    f.store
        .add_folder(&other, true, true, 1)
        .expect("another folder");
    assert!(
        !status(&f.home, &f.store, Some(InstallKind::New), false).granted,
        "a grant on another folder is not the workspace default"
    );
}

#[test]
fn missing_or_damaged_marker_has_no_fresh_default() {
    let f = fx();
    f.store.add_folder(&ws(&f), true, true, 1).expect("grant");
    assert!(!status(&f.home, &f.store, None, false).fresh_default);
}

#[test]
fn a_recorded_terminal_choice_ends_the_fresh_default() {
    // Review R1 C1 (#1462): once the member's terminal choice is on disk
    // (hermes/terminal-settings.json), webview storage loss must not turn the terminal back on.
    let f = fx();
    f.store.add_folder(&ws(&f), true, true, 1).expect("grant");
    let st = status(&f.home, &f.store, Some(InstallKind::New), true);
    assert!(st.granted);
    assert!(!st.fresh_default);
}
