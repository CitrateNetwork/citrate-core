//! L1-WP21 (part a) tests: the default workspace folder and its grant.

use super::*;
use crate::agent_grants::{Access, GrantStore, Loaded};
use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;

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
        "core-workspace-default-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&raw);
    for d in ["home", "appdata"] {
        std::fs::create_dir_all(raw.join(d)).expect("mkdir");
    }
    let base = raw.canonicalize().expect("canonical");
    let home = base.join("home");
    let app = base.join("appdata");
    let store = GrantStore::new(app.clone(), home.clone()).protecting(app);
    Fx { base, home, store }
}

fn live_grants(store: &GrantStore) -> Vec<(String, Access)> {
    match store.load() {
        Loaded::Ok(st) => st
            .grants
            .iter()
            .filter(|g| g.revoked_at.is_none())
            .map(|g| (g.root.clone(), g.access))
            .collect(),
        Loaded::Corrupted(e) => panic!("corrupted: {e}"),
    }
}

fn no_push(_: &crate::agent_grants::GrantState) -> crate::hermes::GrantsPushOutcome {
    crate::hermes::GrantsPushOutcome {
        updated: 0,
        failed: vec![],
    }
}

#[test]
fn fresh_install_creates_and_grants_workspace() {
    let f = fx();
    let out =
        ensure_workspace(&f.home, &f.store, Install::Fresh, |_| Ok(()), no_push).expect("granted");
    let ws = f.home.join(WORKSPACE_DIR_NAME);
    assert_eq!(out, WorkspaceOutcome::Granted(ws.clone()));
    let mode = std::fs::metadata(&ws).expect("folder").permissions().mode() & 0o777;
    assert_eq!(mode, 0o700, "{mode:o}");
    let root = ws.display().to_string();
    let mut g = live_grants(&f.store);
    g.sort_by_key(|(_, a)| format!("{a:?}"));
    assert_eq!(g, vec![(root.clone(), Access::Read), (root, Access::Write)]);
}

#[test]
fn upgrade_grants_nothing() {
    let f = fx();
    let out =
        ensure_workspace(&f.home, &f.store, Install::Upgrade, |_| Ok(()), no_push).expect("ok");
    assert_eq!(out, WorkspaceOutcome::Offered);
    assert!(
        !f.home.join(WORKSPACE_DIR_NAME).exists(),
        "nothing is created"
    );
    assert!(
        live_grants(&f.store).is_empty(),
        "nothing is granted silently"
    );
}

#[test]
fn a_second_fresh_run_grants_once() {
    let f = fx();
    for _ in 0..2 {
        ensure_workspace(&f.home, &f.store, Install::Fresh, |_| Ok(()), no_push).expect("ok");
    }
    assert_eq!(live_grants(&f.store).len(), 2);
}

#[test]
fn workspace_cannot_be_home_or_root() {
    // A link in the workspace's place (to the home folder) is refused, never followed.
    let f = fx();
    std::os::unix::fs::symlink(&f.home, f.home.join(WORKSPACE_DIR_NAME)).expect("link");
    assert!(ensure_workspace(&f.home, &f.store, Install::Fresh, |_| Ok(()), no_push).is_err());
    assert!(live_grants(&f.store).is_empty());
    // The root folder or a relative path as the home is refused.
    for home in [Path::new("/"), Path::new("home")] {
        let f = fx();
        assert!(ensure_workspace(home, &f.store, Install::Fresh, |_| Ok(()), no_push).is_err());
    }
    // A file in the workspace's place is refused too.
    let f = fx();
    std::fs::write(f.home.join(WORKSPACE_DIR_NAME), "x").expect("file");
    assert!(ensure_workspace(&f.home, &f.store, Install::Fresh, |_| Ok(()), no_push).is_err());
}

#[test]
fn an_existing_workspace_folder_is_granted_as_it_is() {
    let f = fx();
    let ws = f.home.join(WORKSPACE_DIR_NAME);
    std::fs::create_dir(&ws).expect("mkdir");
    std::fs::set_permissions(&ws, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    ensure_workspace(&f.home, &f.store, Install::Fresh, |_| Ok(()), no_push).expect("ok");
    let mode = std::fs::metadata(&ws).expect("meta").permissions().mode() & 0o777;
    assert_eq!(mode, 0o755, "the member's own folder is not changed");
    assert_eq!(live_grants(&f.store).len(), 2);
}

#[test]
fn an_existing_folder_others_can_write_is_offered_not_granted() {
    for mode in [0o775, 0o757, 0o777] {
        let f = fx();
        let ws = f.home.join(WORKSPACE_DIR_NAME);
        std::fs::create_dir(&ws).expect("mkdir");
        std::fs::set_permissions(&ws, std::fs::Permissions::from_mode(mode)).expect("chmod");
        let out = ensure_workspace(&f.home, &f.store, Install::Fresh, |_| Ok(()), no_push);
        assert_eq!(out, Ok(WorkspaceOutcome::Offered), "{mode:o}");
        assert!(live_grants(&f.store).is_empty(), "{mode:o}");
        let kept = std::fs::metadata(&ws).expect("meta").permissions().mode() & 0o777;
        assert_eq!(kept, mode, "the member's folder is not changed");
    }
}

#[test]
fn grant_recorded_in_hic_outbox() {
    let f = fx();
    let seen = Mutex::new(Vec::new());
    ensure_workspace(
        &f.home,
        &f.store,
        Install::Fresh,
        |ev| {
            seen.lock().expect("lock").push(ev);
            Ok(())
        },
        no_push,
    )
    .expect("ok");
    let root = f.home.join(WORKSPACE_DIR_NAME).display().to_string();
    let seen = seen.into_inner().expect("lock");
    assert_eq!(seen.len(), 1);
    assert_eq!(
        seen[0],
        crate::hic_records::grant_added(&root, &["g-1".to_string(), "g-2".to_string()])
    );
    // A grant whose record cannot be written is not kept.
    let f = fx();
    let e = ensure_workspace(
        &f.home,
        &f.store,
        Install::Fresh,
        |_| Err("disk full".into()),
        no_push,
    )
    .unwrap_err();
    assert!(e.contains("not kept"), "{e}");
    assert!(live_grants(&f.store).is_empty());
}
