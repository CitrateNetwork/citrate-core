//! 0.6.0 L4-WP18a: the sealed media intake store (AR-E7.1). Red first: these were written before
//! `media_intake.rs` and fail without it.
use super::*;
use crate::custody::CustodyError;
use std::collections::HashMap;
use std::sync::Mutex as StdMutex;

#[derive(Default)]
struct MemKeyring {
    store: StdMutex<HashMap<String, Vec<u8>>>,
}

impl MemKeyring {
    fn has_key(&self) -> bool {
        self.store.lock().unwrap().contains_key(KEY_ACCOUNT)
    }
}

impl Keyring for MemKeyring {
    fn get(&self, account: &str) -> std::result::Result<Option<Vec<u8>>, CustodyError> {
        Ok(self.store.lock().unwrap().get(account).cloned())
    }
    fn set(&self, account: &str, secret: &[u8]) -> std::result::Result<(), CustodyError> {
        self.store
            .lock()
            .unwrap()
            .insert(account.to_string(), secret.to_vec());
        Ok(())
    }
    fn delete(&self, account: &str) -> std::result::Result<(), CustodyError> {
        self.store.lock().unwrap().remove(account);
        Ok(())
    }
}

struct DeadKeyring;

impl Keyring for DeadKeyring {
    fn get(&self, _a: &str) -> std::result::Result<Option<Vec<u8>>, CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
    fn set(&self, _a: &str, _s: &[u8]) -> std::result::Result<(), CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
    fn delete(&self, _a: &str) -> std::result::Result<(), CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("media-intake-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("dir");
    d
}

const SECRET: &[u8] = b"the greenhouse alarm code is quince-harbor-2291";
/// sha256("the greenhouse alarm code is quince-harbor-2291"), computed independently.
fn secret_sha() -> String {
    use sha2::{Digest as _, Sha256};
    hex::encode(Sha256::digest(SECRET))
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Every regular file in `dir` (one level), with its bytes.
fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
                .map(|e| {
                    (
                        e.file_name().to_string_lossy().to_string(),
                        std::fs::read(e.path()).unwrap(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn put_bytes(s: &MediaStore<'_>, name: &str, bytes: &[u8]) -> MediaRef {
    s.put(name, "text/plain", None, Some(bytes.to_vec()))
        .expect("put")
}

// ---- the named red tests (lane file L4-WP18) ----

#[test]
fn put_returns_sha256_and_size() {
    let dir = tmp("sha");
    let kr = MemKeyring::default();
    let s = MediaStore::new(&dir, &kr);
    let r = put_bytes(&s, "note.txt", SECRET);
    assert_eq!(r.sha256, secret_sha());
    assert_eq!(r.bytes, SECRET.len() as u64);
    assert!(!r.by_reference, "a small file is copied, not referenced");
    assert!(valid_blob_id(&r.blob_id));
    // The frozen MediaRef shape on the wire (camelCase, no extra field for a copy).
    let v = serde_json::to_value(&r).unwrap();
    let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(|k| k.as_str()).collect();
    keys.sort();
    assert_eq!(keys, ["blobId", "bytes", "sha256"]);
}

#[test]
fn sealed_blob_has_no_plaintext() {
    let dir = tmp("plain");
    let kr = MemKeyring::default();
    let s = MediaStore::new(&dir, &kr);
    put_bytes(&s, "greenhouse-alarm-notes.txt", SECRET);
    let on_disk = files(&dir);
    assert!(!on_disk.is_empty(), "something was written");
    for (name, bytes) in &on_disk {
        assert!(!contains(bytes, SECRET), "{name} holds the plaintext");
        assert!(
            !contains(bytes, b"greenhouse-alarm-notes"),
            "{name} holds the file name in the clear"
        );
        assert!(
            bytes.starts_with(b"CITRMED\0"),
            "{name} is not a media file"
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "the media folder is owner-only");
        for (name, _) in &on_disk {
            let m = std::fs::metadata(dir.join(name))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(m, 0o600, "{name} is owner-only");
        }
    }
}

#[test]
fn get_after_restart() {
    let dir = tmp("restart");
    let kr = MemKeyring::default();
    let id = {
        let s = MediaStore::new(&dir, &kr);
        put_bytes(&s, "a.txt", SECRET).blob_id
    };
    // A new store over the same folder and keyring: the app was restarted.
    let s = MediaStore::new(&dir, &kr);
    assert_eq!(&s.get(&id).unwrap()[..], SECRET);
    // A different device key opens nothing.
    let other = MemKeyring::default();
    let foreign = MediaStore::new(&dir, &other);
    assert!(foreign.get(&id).is_err());
}

#[test]
fn delete_removes() {
    let dir = tmp("delete");
    let kr = MemKeyring::default();
    let s = MediaStore::new(&dir, &kr);
    let a = put_bytes(&s, "a.txt", b"first");
    let b = put_bytes(&s, "b.txt", b"second");
    s.delete(&a.blob_id).unwrap();
    assert!(s.get(&a.blob_id).is_err(), "a deleted blob does not open");
    assert_eq!(&s.get(&b.blob_id).unwrap()[..], b"second");
    assert!(kr.has_key(), "the key stays while a blob remains");
    // Deleting twice is not an error.
    s.delete(&a.blob_id).unwrap();
    s.delete(&b.blob_id).unwrap();
    assert!(files(&dir).is_empty(), "every file of both blobs is gone");
    assert!(!kr.has_key(), "the last delete erases the key too");
}

#[test]
fn over_limit_returns_reference_not_copy() {
    let dir = tmp("ref");
    let src = tmp("ref-src").join("field-recording.wav");
    let body: Vec<u8> = (0..4096u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&src, &body).unwrap();
    let kr = MemKeyring::default();
    let s = MediaStore::new(&dir, &kr).with_copy_limit(1024);
    let r = s
        .put(
            "field-recording.wav",
            "audio/wav",
            Some(src.to_str().unwrap()),
            None,
        )
        .unwrap();
    assert!(
        r.by_reference,
        "a file over the copy limit is kept by reference"
    );
    assert_eq!(r.bytes, body.len() as u64);
    use sha2::{Digest as _, Sha256};
    assert_eq!(r.sha256, hex::encode(Sha256::digest(&body)));
    // The wire shape says so.
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["byReference"], serde_json::json!(true));
    // No copy of the content was made: nothing on disk is the size of the file or contains it.
    for (name, bytes) in files(&dir) {
        assert!(!contains(&bytes, &body[..256]), "{name} holds a copy");
        assert!(bytes.len() < body.len(), "{name} is as large as the file");
    }
    // Opening a reference says what it is, and never reads a large file into memory.
    let err = s.get(&r.blob_id).unwrap_err();
    assert!(err.contains("kept by reference"), "{err}");
    // A file under the limit, by path, is copied.
    let small = tmp("ref-small").join("small.bin");
    std::fs::write(&small, b"tiny").unwrap();
    let c = s
        .put("small.bin", "", Some(small.to_str().unwrap()), None)
        .unwrap();
    assert!(!c.by_reference);
    assert_eq!(&s.get(&c.blob_id).unwrap()[..], b"tiny");
}

#[test]
fn blob_id_is_hex_only() {
    // The store sits two levels inside this test's own folder, so the file planted "outside" it
    // (where a traversal would land) is private to the test. It used to be planted next to the
    // store in the system temp dir itself and stayed there, where groups_history's import test
    // asserts that no such file exists.
    let root = tmp("hex");
    let dir = root.join("outer").join("store");
    std::fs::create_dir_all(&dir).expect("dir");
    let kr = MemKeyring::default();
    let s = MediaStore::new(&dir, &kr);
    put_bytes(&s, "a.txt", SECRET);
    // Plant a file outside the store that a traversal would reach.
    std::fs::write(dir.parent().unwrap().join("outside.sealed"), b"x").unwrap();
    for bad in [
        "../outside",
        "..",
        "",
        "b-../../outside",
        "/etc/passwd",
        "ABCDEF0123456789ABCDEF0123456789",
        "abcdef0123456789abcdef012345678",
        "abcdef0123456789abcdef0123456789a",
        "abcdef0123456789abcdef012345678g",
        "abcdef0123456789abcdef01234567\u{0}9",
    ] {
        assert!(!valid_blob_id(bad), "{bad:?} accepted");
        assert!(s.get(bad).is_err(), "get {bad:?}");
        assert!(s.delete(bad).is_err(), "delete {bad:?}");
    }
    assert!(dir.parent().unwrap().join("outside.sealed").exists());
    let _ = std::fs::remove_dir_all(&root);
}

// ---- characterization and edges ----

#[test]
fn exactly_one_source_is_required() {
    let dir = tmp("source");
    let kr = MemKeyring::default();
    let s = MediaStore::new(&dir, &kr);
    assert!(s.put("a", "", None, None).is_err());
    let p = tmp("source-src").join("a.txt");
    std::fs::write(&p, b"a").unwrap();
    assert!(s
        .put("a", "", Some(p.to_str().unwrap()), Some(b"a".to_vec()))
        .is_err());
}

#[test]
fn any_name_and_mime_is_kept_never_refused() {
    let dir = tmp("names");
    let kr = MemKeyring::default();
    let s = MediaStore::new(&dir, &kr);
    let long = "x".repeat(10_000);
    for (name, mime) in [
        ("", ""),
        ("no-extension", "application/x-whatever"),
        ("contract.sol", "not a mime type at all \u{7}"),
        (long.as_str(), "image/png"),
        ("archive.zip", "application/zip"),
    ] {
        let r = s.put(name, mime, None, Some(b"payload".to_vec()));
        assert!(r.is_ok(), "{name:?} / {mime:?} was refused: {r:?}");
    }
}

#[test]
fn pasted_bytes_over_the_limit_are_refused_with_a_reason() {
    let dir = tmp("paste-big");
    let kr = MemKeyring::default();
    let s = MediaStore::new(&dir, &kr).with_copy_limit(8);
    let err = s
        .put("shot.png", "image/png", None, Some(vec![7u8; 9]))
        .unwrap_err();
    assert!(err.contains("Add files"), "{err}");
    assert!(files(&dir).is_empty());
}

#[test]
fn a_protected_location_is_never_read() {
    let dir = tmp("deny");
    let ssh = tmp("deny-src").join(".ssh");
    std::fs::create_dir_all(&ssh).unwrap();
    let key = ssh.join("id_ed25519");
    std::fs::write(&key, b"protected-location fixture, not a key").unwrap();
    let kr = MemKeyring::default();
    let s = MediaStore::new(&dir, &kr);
    let err = s
        .put("id_ed25519", "", Some(key.to_str().unwrap()), None)
        .unwrap_err();
    assert!(err.contains("credentials"), "{err}");
    assert!(files(&dir).is_empty());
}

#[cfg(unix)]
#[test]
fn a_symlink_into_a_protected_location_is_never_read() {
    let dir = tmp("deny-link");
    let src = tmp("deny-link-src");
    let ssh = src.join(".ssh");
    std::fs::create_dir_all(&ssh).unwrap();
    std::fs::write(ssh.join("id_rsa"), b"protected-location fixture, not a key").unwrap();
    let link = src.join("holiday.png");
    std::os::unix::fs::symlink(ssh.join("id_rsa"), &link).unwrap();
    let kr = MemKeyring::default();
    let s = MediaStore::new(&dir, &kr);
    assert!(s
        .put(
            "holiday.png",
            "image/png",
            Some(link.to_str().unwrap()),
            None
        )
        .is_err());
}

#[test]
fn a_folder_is_not_a_file() {
    let dir = tmp("folder");
    let kr = MemKeyring::default();
    let s = MediaStore::new(&dir, &kr);
    let f = tmp("folder-src");
    assert!(s.put("f", "", Some(f.to_str().unwrap()), None).is_err());
}

#[test]
fn a_changed_byte_or_a_renamed_file_opens_nothing() {
    let dir = tmp("tamper");
    let kr = MemKeyring::default();
    let s = MediaStore::new(&dir, &kr);
    let a = put_bytes(&s, "a.txt", b"alpha");
    let b = put_bytes(&s, "b.txt", b"bravo");
    // Swap the two blobs' content files: the AAD binds each to its own id.
    let pa = dir.join(format!("b-{}.sealed", a.blob_id));
    let pb = dir.join(format!("b-{}.sealed", b.blob_id));
    let (ba, bb) = (std::fs::read(&pa).unwrap(), std::fs::read(&pb).unwrap());
    std::fs::write(&pa, &bb).unwrap();
    std::fs::write(&pb, &ba).unwrap();
    assert!(s.get(&a.blob_id).is_err());
    assert!(s.get(&b.blob_id).is_err());
    // Restore one and flip a byte.
    let mut flipped = ba.clone();
    let last = flipped.len() - 1;
    flipped[last] ^= 1;
    std::fs::write(&pa, &flipped).unwrap();
    assert!(s.get(&a.blob_id).is_err());
}

#[test]
fn blobs_without_their_key_are_refused_and_no_key_is_minted_over_them() {
    let dir = tmp("nokey");
    let kr = MemKeyring::default();
    let s = MediaStore::new(&dir, &kr);
    put_bytes(&s, "a.txt", SECRET);
    let empty = MemKeyring::default();
    let s2 = MediaStore::new(&dir, &empty);
    assert!(s2.put("b.txt", "", None, Some(b"b".to_vec())).is_err());
    assert!(
        !empty.has_key(),
        "no key was minted over blobs it cannot open"
    );
}

#[test]
fn an_unreachable_keyring_refuses_everything() {
    let dir = tmp("dead");
    let s = MediaStore::new(&dir, &DeadKeyring);
    let err = s.put("a", "", None, Some(b"a".to_vec())).unwrap_err();
    assert!(err.contains("keychain"), "{err}");
    assert!(s.get("0123456789abcdef0123456789abcdef").is_err());
    assert!(files(&dir).is_empty());
}

#[test]
fn disk_errors_name_their_reason() {
    assert_eq!(io_reason(std::io::ErrorKind::StorageFull), "disk full");
    assert_eq!(
        io_reason(std::io::ErrorKind::PermissionDenied),
        "permission denied"
    );
    // The message the chip shows is built from this reason.
    let e = std::io::Error::from(std::io::ErrorKind::StorageFull);
    assert_eq!(
        save_error(&e),
        "could not be saved on this device (disk full)"
    );
}

#[test]
fn flag_is_on_unless_switched_off() {
    assert!(flag_on(None));
    assert!(flag_on(Some("1")));
    assert!(flag_on(Some("on")));
    for off in ["0", "off", "false", "no", " OFF "] {
        assert!(!flag_on(Some(off)), "{off:?}");
    }
}

#[test]
fn the_copy_limit_is_the_owner_value() {
    // Owner answer L4-Q3 (10_OWNER_QUESTIONS.md): 512 MB per file.
    assert_eq!(COPY_LIMIT, 512 * 1024 * 1024);
}

#[test]
fn names_lose_control_and_bidi_characters() {
    // U+202E would show "gpj.exe" as "exe.jpg".
    assert_eq!(clean_name("photo\u{202e}gpj.exe"), "photogpj.exe");
    assert_eq!(clean_name("a\u{0}b\u{7}c\u{2066}d"), "abcd");
    assert_eq!(clean_name("   "), "unnamed");
    assert_eq!(clean_name(&"é".repeat(400)).chars().count(), MAX_NAME_CHARS);
    assert_eq!(clean_mime(" Image/PNG "), "image/png");
    assert_eq!(clean_mime("text/plain; charset=utf-8"), GENERIC_MIME);
    assert_eq!(clean_mime("../../x"), GENERIC_MIME);
}

#[cfg(unix)]
#[test]
fn a_fifo_is_refused_without_blocking() {
    let dir = tmp("fifo");
    let fifo = tmp("fifo-src").join("pipe");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("mkfifo");
    assert!(made.success());
    let kr = MemKeyring::default();
    let s = MediaStore::new(&dir, &kr);
    // Opening a FIFO for reading would block until a writer comes; the check comes first.
    let err = s
        .put("pipe", "", Some(fifo.to_str().unwrap()), None)
        .unwrap_err();
    assert!(err.contains("not a file"), "{err}");
}

// ---- L4-WP18 media GC (LEAD DECISION 2026-12-07) ----------------------------------------------

#[test]
fn erase_all_removes_every_file_and_the_key() {
    let d = tmp("gc-all");
    let k = MemKeyring::default();
    let s = MediaStore::new(&d, &k);
    let a = s
        .put("a.txt", "text/plain", None, Some(SECRET.to_vec()))
        .unwrap();
    let _b = s
        .put("b.txt", "text/plain", None, Some(b"two".to_vec()))
        .unwrap();
    assert!(k.has_key());
    s.erase_all().unwrap();
    assert!(!k.has_key(), "crypto-erase: the key is gone");
    assert!(files(&d).is_empty(), "every sealed file is gone");
    assert!(s.get(&a.blob_id).is_err());
    // Erasing an empty or missing store is not an error.
    s.erase_all().unwrap();
    MediaStore::new(d.join("never-made"), &k)
        .erase_all()
        .unwrap();
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn erase_all_leaves_foreign_files_alone() {
    let d = tmp("gc-foreign");
    let k = MemKeyring::default();
    let s = MediaStore::new(&d, &k);
    s.put("a.txt", "text/plain", None, Some(SECRET.to_vec()))
        .unwrap();
    std::fs::write(d.join("notes.txt"), b"not ours").unwrap();
    s.erase_all().unwrap();
    assert_eq!(
        files(&d).into_iter().map(|f| f.0).collect::<Vec<_>>(),
        vec!["notes.txt".to_string()]
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn erase_all_with_an_unreachable_keyring_removes_nothing() {
    let d = tmp("gc-dead");
    let k = MemKeyring::default();
    MediaStore::new(&d, &k)
        .put("a.txt", "text/plain", None, Some(SECRET.to_vec()))
        .unwrap();
    let before = files(&d).len();
    assert!(MediaStore::new(&d, &DeadKeyring).erase_all().is_err());
    assert_eq!(
        files(&d).len(),
        before,
        "the key goes first, so nothing is removed without it"
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn delete_media_removes_each_and_the_last_takes_the_key() {
    use crate::hermes_history::MediaGc;
    let d = tmp("gc-many");
    let k = MemKeyring::default();
    let s = MediaStore::new(&d, &k);
    let a = s
        .put("a.txt", "text/plain", None, Some(SECRET.to_vec()))
        .unwrap();
    let b = s
        .put("b.txt", "text/plain", None, Some(b"two".to_vec()))
        .unwrap();
    s.delete_media(std::slice::from_ref(&a.blob_id)).unwrap();
    assert!(s.get(&a.blob_id).is_err());
    assert!(s.get(&b.blob_id).is_ok());
    // An id already gone and a malformed id are skipped, never a path.
    s.delete_media(&[a.blob_id.clone(), "../x".into(), b.blob_id.clone()])
        .unwrap();
    assert!(files(&d).is_empty());
    assert!(!k.has_key());
    let _ = std::fs::remove_dir_all(&d);
}

// L3-WP08 part b: the leftover-media sweep lists the blobs with their age.
#[test]
fn list_blobs_names_each_blob_once_with_its_time() {
    let d = tmp("gc-list");
    let k = MemKeyring::default();
    let s = MediaStore::new(&d, &k);
    assert!(s.list_blobs().unwrap().is_empty());
    let a = put_bytes(&s, "a.txt", SECRET);
    let b = put_bytes(&s, "b.txt", b"two");
    std::fs::write(d.join("notes.txt"), b"not ours").unwrap();
    let mut ids: Vec<String> = s
        .list_blobs()
        .unwrap()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    ids.sort();
    let mut want = vec![a.blob_id, b.blob_id];
    want.sort();
    assert_eq!(ids, want);
    assert!(MediaStore::new(d.join("none"), &k)
        .list_blobs()
        .unwrap()
        .is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

// ---- L4-WP18i (0.6.2 MEDIA): the total cap, oldest-unpinned eviction, pins and usage ----

fn set_age(dir: &Path, id: &str, secs_ago: u64) {
    let at = std::time::SystemTime::now() - std::time::Duration::from_secs(secs_ago);
    for p in [format!("b-{id}.sealed"), format!("m-{id}.sealed")] {
        let f = std::fs::File::options()
            .write(true)
            .open(dir.join(p))
            .expect("open");
        f.set_modified(at).expect("set mtime");
    }
}

/// Three blobs of 1000 bytes, oldest first, and the store's sealed bytes for them.
fn three(dir: &Path, kr: &MemKeyring) -> (Vec<String>, u64) {
    let s = MediaStore::new(dir, kr);
    let ids: Vec<String> = (0..3u8)
        .map(|i| put_bytes(&s, &format!("f{i}.bin"), &[i; 1000]).blob_id)
        .collect();
    for (i, id) in ids.iter().enumerate() {
        set_age(dir, id, 3000 - 1000 * i as u64);
    }
    (ids, s.usage().expect("usage").bytes)
}

#[test]
fn the_total_cap_is_five_gb() {
    assert_eq!(TOTAL_CAP, 5_000_000_000);
    let dir = tmp("cap-const");
    let kr = MemKeyring::default();
    assert_eq!(MediaStore::new(&dir, &kr).usage().unwrap().cap, TOTAL_CAP);
}

#[test]
fn usage_counts_sealed_bytes_and_items() {
    let dir = tmp("usage");
    let kr = MemKeyring::default();
    let s = MediaStore::new(&dir, &kr);
    assert_eq!(
        s.usage().unwrap(),
        MediaUsage {
            bytes: 0,
            items: 0,
            cap: TOTAL_CAP
        }
    );
    put_bytes(&s, "a", SECRET);
    put_bytes(&s, "b", &[7u8; 2000]);
    let blob_bytes: u64 = files(&dir)
        .iter()
        .filter(|(n, _)| n.starts_with("b-"))
        .map(|(_, b)| b.len() as u64)
        .sum();
    let u = s.usage().unwrap();
    assert_eq!(u.items, 2);
    assert_eq!(u.bytes, blob_bytes);
    assert!(
        u.bytes > 2000 + SECRET.len() as u64,
        "sealed bytes, not plaintext"
    );
    // A foreign file in the folder is not counted.
    std::fs::write(dir.join("gallery.json"), b"{}").unwrap();
    assert_eq!(s.usage().unwrap(), u);
}

#[test]
fn a_put_over_the_cap_evicts_the_oldest_unpinned_first() {
    let dir = tmp("evict");
    let kr = MemKeyring::default();
    let (ids, used) = three(&dir, &kr);
    let s = MediaStore::new(&dir, &kr).with_total_cap(used + used / 6);
    s.pin(&ids[0], true).expect("pin the oldest");
    let r = put_bytes(&s, "new.bin", &[9u8; 1000]);
    assert_eq!(r.evicted, vec![ids[1].clone()], "the oldest unpinned went");
    assert!(s.get(&ids[0]).is_ok(), "pinned stays");
    assert!(s.get(&ids[1]).unwrap_err().contains("not on this device"));
    assert!(s.get(&ids[2]).is_ok());
    assert_eq!(&s.get(&r.blob_id).unwrap()[..], &[9u8; 1000][..]);
    assert!(s.usage().unwrap().bytes <= used + used / 6);
    // On the wire: `evicted` names what went.
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["evicted"], serde_json::json!([ids[1]]));
}

#[test]
fn under_the_cap_nothing_is_evicted_and_the_shape_is_unchanged() {
    let dir = tmp("no-evict");
    let kr = MemKeyring::default();
    let (ids, used) = three(&dir, &kr);
    let s = MediaStore::new(&dir, &kr).with_total_cap(used * 2);
    let r = put_bytes(&s, "new.bin", &[1u8; 10]);
    assert!(r.evicted.is_empty());
    assert!(serde_json::to_value(&r).unwrap().get("evicted").is_none());
    assert!(ids.iter().all(|id| s.get(id).is_ok()));
}

#[test]
fn a_store_full_of_pinned_media_refuses_and_keeps_nothing_new() {
    let dir = tmp("full");
    let kr = MemKeyring::default();
    let (ids, used) = three(&dir, &kr);
    let s = MediaStore::new(&dir, &kr).with_total_cap(used + 10);
    for id in &ids {
        s.pin(id, true).unwrap();
    }
    let before = files(&dir).len();
    let err = s
        .put(
            "new.bin",
            "application/octet-stream",
            None,
            Some(vec![2u8; 1000]),
        )
        .expect_err("full");
    assert!(err.contains("full"), "{err}");
    assert!(err.contains("pinned"), "{err}");
    assert!(
        err.contains(" GB of "),
        "the refusal names the usage and the cap: {err}"
    );
    assert_eq!(
        files(&dir).len(),
        before,
        "the new file left nothing behind"
    );
    assert!(
        ids.iter().all(|id| s.get(id).is_ok()),
        "no pinned item went"
    );
}

#[test]
fn a_pin_is_sealed_in_the_record_and_survives_a_restart() {
    let dir = tmp("pin");
    let kr = MemKeyring::default();
    let id = put_bytes(&MediaStore::new(&dir, &kr), "a", SECRET).blob_id;
    MediaStore::new(&dir, &kr).pin(&id, true).unwrap();
    assert_eq!(MediaStore::new(&dir, &kr).is_pinned(&id), Ok(true));
    for (_, b) in files(&dir) {
        assert!(
            !contains(&b, b"pinned"),
            "the pin is inside the sealed record"
        );
    }
    MediaStore::new(&dir, &kr).pin(&id, false).unwrap();
    assert_eq!(MediaStore::new(&dir, &kr).is_pinned(&id), Ok(false));
    assert!(MediaStore::new(&dir, &kr).pin("../x", true).is_err());
    assert!(MediaStore::new(&dir, &kr)
        .pin(&"0".repeat(32), true)
        .unwrap_err()
        .contains("not on this device"));
    // The content is unchanged by a pin.
    assert_eq!(&MediaStore::new(&dir, &kr).get(&id).unwrap()[..], SECRET);
}

#[test]
fn a_record_written_before_pins_reads_as_unpinned() {
    // Records sealed by 0.6.1 have no `pinned` field.
    let rec: Record = serde_json::from_str(
        r#"{"name":"a","mime":"text/plain","sha256":"00","bytes":1,"path":null}"#,
    )
    .unwrap();
    assert!(!rec.pinned);
}

#[test]
fn a_generated_image_referenced_from_a_reply_survives_the_leftover_sweep() {
    let dir = tmp("sweep");
    let kr = MemKeyring::default();
    let s = MediaStore::new(&dir, &kr);
    let kept = put_bytes(&s, "Generated image.png", &[0x89, b'P', b'N', b'G']).blob_id;
    let orphan = put_bytes(&s, "gone.png", &[1, 2, 3]).blob_id;
    // The reply as the chat history keeps it (L1-WP28a appends the generated copy to `media`).
    let msgs = serde_json::json!([
        {"id": "m1", "who": "You", "text": "draw a lemon"},
        {"id": "m2", "who": "Agent", "text": "", "media": [{
            "id": format!("gen-{kept}"), "kind": "image", "mime": "image/png",
            "name": "Generated image.png", "bytes": 4, "sha256": "ab".repeat(32),
            "blobId": kept, "source": "generated"
        }]}
    ]);
    let refs = crate::hermes_history::media_ids(&msgs);
    assert!(refs.contains(&kept));
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(3 * 24 * 60 * 60);
    let rep = crate::lanes::l3::data_hygiene::sweep_orphan_media(
        &s.list_blobs().unwrap(),
        Some(&refs),
        later,
        &|id| s.delete(id),
    );
    assert_eq!((rep.kept_referenced, rep.removed), (1, 1));
    assert!(s.get(&kept).is_ok(), "the referenced generated image stays");
    assert!(s.get(&orphan).is_err(), "an unreferenced old blob goes");
}

#[test]
fn tripwire_the_new_commands_name_their_data_source_and_are_registered() {
    let src = include_str!("media_intake.rs");
    for cmd in [
        "media_intake_usage",
        "media_intake_pinned",
        "media_intake_pin",
        "media_intake_erase_all",
    ] {
        let at = src.find(&format!("pub async fn {cmd}(")).expect(cmd);
        let head = &src[..at];
        let doc = &head[head.rfind("\n\n").unwrap_or(0)..];
        assert!(
            doc.contains("/// Data source:"),
            "{cmd} names its data source"
        );
        assert!(
            crate::commands::registry_source().contains(&format!("media_intake::{cmd}")),
            "{cmd} registered"
        );
    }
    // Each command is the thin wrapper over its store method (the commands need an AppHandle,
    // so this pins the call; the store methods are tested above).
    for (cmd, call) in [
        (
            "media_intake_usage",
            "with_store(app, false, |s| s.usage()).await",
        ),
        (
            "media_intake_pinned",
            "with_store(app, false, move |s| s.is_pinned(&blob_id)).await",
        ),
        (
            "media_intake_pin",
            "with_store(app, false, move |s| s.pin(&blob_id, pinned)).await",
        ),
        (
            "media_intake_erase_all",
            "with_store(app, false, |s| s.erase_all()).await",
        ),
    ] {
        let at = src.find(&format!("pub async fn {cmd}(")).expect(cmd);
        let body = &src[at..at + src[at..].find("\n}\n").expect("end")];
        assert!(body.contains(call), "{cmd} calls {call}");
    }
    let perms = include_str!("../../../permissions/l4-commands.toml");
    for cmd in [
        "media_intake_usage",
        "media_intake_pinned",
        "media_intake_pin",
        "media_intake_erase_all",
    ] {
        assert!(perms.contains(&format!("\"{cmd}\"")), "{cmd} allowed");
    }
}

#[test]
fn sizes_read_as_decimal_gb_with_one_decimal() {
    assert_eq!(gb(TOTAL_CAP), "5.0 GB");
    assert_eq!(gb(4_840_000_000), "4.8 GB");
    assert_eq!(gb(0), "0.0 GB");
}

#[test]
fn usage_with_no_media_folder_is_empty_and_an_unreadable_folder_says_so() {
    let kr = MemKeyring::default();
    let gone = tmp("usage-none").join("never-made");
    let u = MediaStore::new(&gone, &kr)
        .usage()
        .expect("no folder yet is empty");
    assert_eq!((u.bytes, u.items, u.cap), (0, 0, TOTAL_CAP));

    // A file where the folder should be: read_dir fails with something other than NotFound.
    let not_dir = tmp("usage-file").join("media");
    std::fs::write(&not_dir, b"x").expect("file");
    let err = MediaStore::new(&not_dir, &kr)
        .usage()
        .expect_err("not a folder");
    assert!(err.contains("the media folder cannot be read"), "{err}");
}

#[test]
fn a_file_kept_by_reference_counts_as_an_item_with_no_sealed_bytes() {
    let dir = tmp("usage-ref");
    let src = tmp("usage-ref-src").join("long.wav");
    std::fs::write(&src, vec![3u8; 4096]).expect("src");
    let kr = MemKeyring::default();
    let s = MediaStore::new(&dir, &kr).with_copy_limit(1024);
    let r = s
        .put(
            "long.wav",
            "audio/wav",
            Some(src.to_str().expect("utf8")),
            None,
        )
        .expect("put");
    assert!(r.by_reference);
    let u = s.usage().expect("usage");
    assert_eq!(
        (u.items, u.bytes),
        (1, 0),
        "one record, no sealed content file"
    );
}

#[test]
fn eviction_that_lands_exactly_on_the_cap_keeps_the_new_item() {
    let dir = tmp("evict-exact");
    let kr = MemKeyring::default();
    let (ids, used) = three(&dir, &kr);
    // Same plaintext size, so the same sealed size: the cap holds exactly three.
    let s = MediaStore::new(&dir, &kr).with_total_cap(used);
    let r = put_bytes(&s, "new.bin", &[9u8; 1000]);
    assert_eq!(
        r.evicted,
        vec![ids[0].clone()],
        "one went; exactly at the cap is within it"
    );
    assert_eq!(s.usage().expect("usage").bytes, used);
}

#[test]
fn eviction_tolerates_a_missing_record_and_reports_a_file_it_cannot_remove() {
    // A content file whose record is gone is still removed to make room.
    let dir = tmp("evict-orphan");
    let kr = MemKeyring::default();
    let (ids, used) = three(&dir, &kr);
    std::fs::remove_file(dir.join(format!("{RECORD_PREFIX}{}.sealed", ids[0])))
        .expect("drop record");
    let s = MediaStore::new(&dir, &kr).with_total_cap(used);
    let r = put_bytes(&s, "new.bin", &[9u8; 1000]);
    assert_eq!(r.evicted, vec![ids[0].clone()]);

    // A record that cannot be removed (a folder in its place) stops the put, which keeps nothing new.
    let dir = tmp("evict-stuck");
    let (ids, used) = three(&dir, &kr);
    let rec = dir.join(format!("{RECORD_PREFIX}{}.sealed", ids[0]));
    std::fs::remove_file(&rec).expect("drop record");
    std::fs::create_dir(&rec).expect("dir in its place");
    let before: Vec<String> = files(&dir).into_iter().map(|f| f.0).collect();
    let s = MediaStore::new(&dir, &kr).with_total_cap(used);
    let err = s
        .put("new.bin", "text/plain", None, Some(vec![9u8; 1000]))
        .expect_err("stuck");
    assert!(err.contains("the media could not be removed"), "{err}");
    let after: Vec<String> = files(&dir).into_iter().map(|f| f.0).collect();
    assert!(
        after.iter().all(|n| before.contains(n)),
        "nothing new kept: {after:?}"
    );
}
