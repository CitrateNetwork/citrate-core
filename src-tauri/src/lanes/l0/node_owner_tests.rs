//! V60 SVC-1 (M1): the node owner lock.

use super::*;
use std::os::unix::fs::PermissionsExt;

fn tmp_root(tag: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let p = std::env::temp_dir().join(format!("cno-{tag}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).expect("temp root");
    p
}

fn mode(p: &std::path::Path) -> u32 {
    std::fs::symlink_metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
fn one_holder_at_a_time_and_a_drop_releases() {
    let root = tmp_root("one");
    let path = root.join("svc").join("node.owner");
    let first = OwnerLock::try_acquire(&path).expect("first");
    assert_eq!(
        OwnerLock::try_acquire(&path).unwrap_err(),
        OwnerError::HeldElsewhere
    );
    // `acquire` waits a moment, then reports the holder too.
    assert_eq!(
        OwnerLock::acquire(&path).unwrap_err(),
        OwnerError::HeldElsewhere
    );
    drop(first);
    let again = OwnerLock::acquire(&path).expect("released on drop");
    drop(again);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_lock_lives_owner_only_in_a_private_dir() {
    let root = tmp_root("mode");
    let path = root.join("svc").join("node.owner");
    let l = OwnerLock::try_acquire(&path).unwrap();
    assert_eq!(mode(&root.join("svc")), 0o700);
    assert_eq!(mode(&path), 0o600);
    drop(l);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_link_at_the_lock_path_is_refused() {
    let root = tmp_root("link");
    let dir = root.join("svc");
    crate::lanes::l0::svc::ensure_svc_dir(&dir).unwrap();
    let target = root.join("target");
    std::fs::write(&target, "").unwrap();
    std::os::unix::fs::symlink(&target, dir.join("node.owner")).unwrap();
    assert!(matches!(
        OwnerLock::try_acquire(&dir.join("node.owner")),
        Err(OwnerError::Io(_))
    ));
    let _ = std::fs::remove_dir_all(&root);
}
