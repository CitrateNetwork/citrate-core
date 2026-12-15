//! 0.6.0 L4-WP03a: group chat history sealed at rest (D16). Red first: these were written before
//! `groups_history.rs` and fail without it.
use super::*;
use crate::custody::CustodyError;
use std::collections::HashMap;
use std::sync::Mutex as StdMutex;

#[derive(Default)]
struct MemKeyring {
    store: StdMutex<HashMap<String, Vec<u8>>>,
}

impl MemKeyring {
    fn raw(&self) -> Option<Vec<u8>> {
        self.store.lock().unwrap().get(KEY_ACCOUNT).cloned()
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
    let d = std::env::temp_dir().join(format!("grp-hist-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("dir");
    d
}

const G1: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
const G2: &str = "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2";
const SECRET: &str = "the orchard gate code is plum-cedar-4417";

fn msg(id: &str, body: &str, ts: u64) -> HistoryMsg {
    HistoryMsg {
        id: id.into(),
        sender: "0x2222222222222222222222222222222222222222".into(),
        body: body.into(),
        ts,
        sent_at: None,
        received_at: ts,
    }
}

fn file(dir: &Path, group: &str) -> PathBuf {
    dir.join(format!("g-{group}.sealed"))
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn all(s: &GroupsHistoryStore<'_>, group: &str) -> Vec<HistoryMsg> {
    s.load(group, None, MAX_PAGE).expect("load").messages
}

#[test]
fn sealed_file_has_no_plaintext_body() {
    let dir = tmp("plain");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    s.append(G1, vec![msg("m1", SECRET, 10)]).expect("append");
    let bytes = std::fs::read(file(&dir, G1)).expect("file");
    assert!(bytes.starts_with(b"CITRGHS\0"), "this store's own magic");
    assert!(!contains(&bytes, SECRET.as_bytes()), "no body in plaintext");
    assert!(
        !contains(&bytes, b"plum-cedar"),
        "no part of the body either"
    );
    assert!(!contains(&bytes, b"0x2222"), "no sender in plaintext");
    // Nothing else in the folder holds it.
    for e in std::fs::read_dir(&dir).expect("dir") {
        let b = std::fs::read(e.expect("entry").path()).expect("read");
        assert!(!contains(&b, SECRET.as_bytes()));
    }
    assert_eq!(all(&s, G1), vec![msg("m1", SECRET, 10)]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(file(&dir, G1))
            .expect("meta")
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "owner-only file");
        let mode = std::fs::metadata(&dir).expect("meta").permissions().mode();
        assert_eq!(mode & 0o077, 0, "owner-only folder");
    }
}

#[test]
fn wrong_key_opens_nothing() {
    let dir = tmp("wrongkey");
    let kr = MemKeyring::default();
    GroupsHistoryStore::new(&dir, &kr)
        .append(G1, vec![msg("m1", SECRET, 10)])
        .expect("append");
    // Another device's key (a fresh keyring holding a different minted key).
    let other = MemKeyring::default();
    let o = GroupsHistoryStore::new(tmp("wrongkey-other"), &other);
    o.append(G2, vec![msg("x", "x", 1)]).expect("mint");
    let s = GroupsHistoryStore::new(&dir, &other);
    let err = s.load(G1, None, 10).expect_err("another key opens nothing");
    assert!(err.contains("does not open"), "{err}");
    // It is never overwritten either.
    let before = std::fs::read(file(&dir, G1)).unwrap();
    assert!(s.append(G1, vec![msg("m2", "y", 11)]).is_err());
    assert_eq!(std::fs::read(file(&dir, G1)).unwrap(), before);
    // No key at all while files exist: refused, and no key is minted over them.
    let empty = MemKeyring::default();
    let e = GroupsHistoryStore::new(&dir, &empty);
    assert!(e.load(G1, None, 10).is_err());
    assert!(e.append(G1, vec![msg("m3", "z", 12)]).is_err());
    assert!(
        empty.raw().is_none(),
        "never mints over history it cannot open"
    );
    // An unreachable keychain refuses reads and writes.
    let d = GroupsHistoryStore::new(&dir, &DeadKeyring);
    assert!(d.load(G1, None, 10).is_err());
    assert!(d.append(G1, vec![msg("m4", "z", 13)]).is_err());
}

#[test]
fn changed_byte_opens_nothing() {
    let dir = tmp("tamper");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    s.append(G1, vec![msg("m1", SECRET, 10)]).expect("append");
    let path = file(&dir, G1);
    let good = std::fs::read(&path).unwrap();
    for i in [0, 9, 20, good.len() / 2, good.len() - 1] {
        let mut bad = good.clone();
        bad[i] ^= 0x01;
        std::fs::write(&path, &bad).unwrap();
        assert!(s.load(G1, None, 10).is_err(), "byte {i} changed");
    }
    // A file copied to another group's name does not open (the AAD binds the name).
    std::fs::write(&path, &good).unwrap();
    std::fs::write(file(&dir, G2), &good).unwrap();
    assert!(s.load(G2, None, 10).is_err());
    assert_eq!(all(&s, G1).len(), 1);
}

#[test]
fn append_dedups_by_id_and_keeps_ts_order() {
    let dir = tmp("dedup");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    s.append(G1, vec![msg("b", "two", 20), msg("a", "one", 10)])
        .unwrap();
    s.append(
        G1,
        vec![
            msg("a", "one again", 10),
            msg("c", "three", 15),
            msg("c", "dup", 15),
        ],
    )
    .unwrap();
    let got = all(&s, G1);
    let ids: Vec<&str> = got.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["a", "c", "b"]);
    assert_eq!(got[0].body, "one", "the first copy of an id wins");
    // Equal times order by id, so the order is total and stable.
    s.append(G1, vec![msg("z", "z", 15), msg("d", "d", 15)])
        .unwrap();
    let ids: Vec<String> = all(&s, G1).into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["a", "c", "d", "z", "b"]);
    // An empty append writes nothing (and mints no key).
    let kr2 = MemKeyring::default();
    let dir2 = tmp("dedup-empty");
    GroupsHistoryStore::new(&dir2, &kr2)
        .append(G1, vec![])
        .unwrap();
    assert!(kr2.raw().is_none());
    assert!(!file(&dir2, G1).exists());
    // Malformed messages are refused before anything is written.
    let mut no_id = msg("", "x", 1);
    assert!(s.append(G1, vec![no_id.clone()]).is_err());
    no_id.id = "x".repeat(MAX_ID_BYTES + 1);
    assert!(s.append(G1, vec![no_id]).is_err());
    assert!(s
        .append(G1, vec![msg("big", &"b".repeat(MAX_BODY_BYTES + 1), 1)])
        .is_err());
    assert_eq!(all(&s, G1).len(), 5);
    // Groups are kept apart.
    s.append(G2, vec![msg("g2", "other room", 1)]).unwrap();
    assert_eq!(all(&s, G2).len(), 1);
    assert_eq!(all(&s, G1).len(), 5);
}

#[test]
fn cap_5000_per_group_drops_oldest() {
    let dir = tmp("cap");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    let first: Vec<HistoryMsg> = (0..4990)
        .map(|i| msg(&format!("m{i:05}"), "x", i))
        .collect();
    s.append(G1, first).unwrap();
    let more: Vec<HistoryMsg> = (4990..5020)
        .map(|i| msg(&format!("m{i:05}"), "x", i))
        .collect();
    s.append(G1, more).unwrap();
    let mut kept = Vec::new();
    let mut before = None;
    loop {
        let p = s.load(G1, before, MAX_PAGE).unwrap();
        before = p.messages.first().map(|m| m.ts);
        let more = p.more;
        kept.splice(0..0, p.messages);
        if !more {
            break;
        }
    }
    assert_eq!(kept.len(), MAX_PER_GROUP);
    assert_eq!(kept[0].id, "m00020", "the 20 oldest went first");
    assert_eq!(kept[MAX_PER_GROUP - 1].id, "m05019");
    // The byte cap holds too: huge messages past 32 MiB keep only the newest that fit. (140 x 256
    // KiB is 35 MiB of JSON; the size is now exact, so 80 no longer passes the cap.)
    let big = "b".repeat(MAX_BODY_BYTES);
    let huge: Vec<HistoryMsg> = (0..140)
        .map(|i| msg(&format!("h{i:03}"), &big, i))
        .collect();
    let merged = merge(Vec::new(), huge);
    assert!(merged.len() < 140);
    assert!(json_len(&merged) <= MAX_FILE_BYTES);
    assert_eq!(merged.last().map(|m| m.id.as_str()), Some("h139"));
}

#[test]
fn load_before_ts_pages_backwards_with_more_flag() {
    let dir = tmp("page");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    // Nothing yet: an honest empty page, and no key minted by a read.
    assert_eq!(
        s.load(G1, None, 10).unwrap(),
        HistoryPage {
            messages: vec![],
            more: false
        }
    );
    assert!(kr.raw().is_none());
    // 300 messages (the Gherkin's member), ten per drain, each drain stamped with one receipt time.
    let msgs: Vec<HistoryMsg> = (0..300)
        .map(|i| {
            msg(
                &format!("m{i:03}"),
                &format!("body {i}"),
                1000 + (i / 10) * 7,
            )
        })
        .collect();
    s.append(G1, msgs.clone()).unwrap();
    let p1 = s.load(G1, None, 25).unwrap();
    assert!(p1.more);
    // 25 asked: the page grows to keep the run of equal times at its start whole (30 = 3 drains).
    assert_eq!(p1.messages.len(), 30);
    assert_eq!(p1.messages.last().unwrap().id, "m299");
    assert!(
        p1.messages.windows(2).all(|w| w[0].ts <= w[1].ts),
        "oldest first"
    );
    let mut seen: Vec<HistoryMsg> = p1.messages.clone();
    let mut before = p1.messages.first().map(|m| m.ts);
    let mut pages = 1;
    loop {
        let p = s.load(G1, before, 25).unwrap();
        pages += 1;
        assert!(p.messages.iter().all(|m| Some(m.ts) < before));
        before = p.messages.first().map(|m| m.ts);
        seen.splice(0..0, p.messages.clone());
        if !p.more {
            break;
        }
    }
    assert_eq!(
        seen, msgs,
        "paging backwards returns every message once, in order"
    );
    assert_eq!(pages, 10);
    // The limit is clamped to 1..=MAX_PAGE.
    assert_eq!(s.load(G1, None, 0).unwrap().messages.len(), 10);
    assert!(s.load(G1, None, u32::MAX).unwrap().messages.len() <= MAX_PAGE as usize);
    // History survives a restart: a new store over the same folder and keychain shows it.
    let again = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(again.load(G1, None, MAX_PAGE).unwrap().messages.len(), 300);
}

#[test]
fn erase_group_removes_file() {
    let dir = tmp("erase");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    s.append(G2, vec![msg("k1", "keep me", 11)]).unwrap();
    let old_copy = std::fs::read(file(&dir, G1)).unwrap();
    let key_before = kr.raw().unwrap();
    s.erase(Some(G1)).unwrap();
    assert!(!file(&dir, G1).exists());
    assert!(all(&s, G1).is_empty());
    // The key rotated: the other group reopens, an old copy of the erased file does not.
    assert_ne!(kr.raw().unwrap(), key_before);
    assert_eq!(all(&s, G2), vec![msg("k1", "keep me", 11)]);
    std::fs::write(file(&dir, G1), &old_copy).unwrap();
    assert!(
        s.load(G1, None, 10).is_err(),
        "an old copy opens with no key on the device"
    );
    std::fs::remove_file(file(&dir, G1)).unwrap();
    // A reseal that stopped half way ({new, prev} in the keychain) is finished by the next call.
    let ks = KeySet::decode(&kr.raw().unwrap()).unwrap();
    let next = KeySet {
        cur: KeyGen::mint(ks.cur.gen + 1),
        prev: Some(ks.cur),
    };
    kr.set(KEY_ACCOUNT, &next.encode()).unwrap();
    assert_eq!(all(&s, G2).len(), 1);
    let done = KeySet::decode(&kr.raw().unwrap()).unwrap();
    assert!(done.prev.is_none(), "the previous key left the keychain");
    let bytes = std::fs::read(file(&dir, G2)).unwrap();
    assert_eq!(file_gen_in(&DOMAIN, &bytes), Some(done.cur.gen));
    // Erasing the last group removes the key; erasing a group with no file is a no-op.
    s.erase(Some(G1)).unwrap();
    s.erase(Some(G2)).unwrap();
    assert!(kr.raw().is_none());
    // Erase all (sign-out): every file and the key.
    s.append(G1, vec![msg("n1", "x", 1)]).unwrap();
    s.append(G2, vec![msg("n2", "y", 2)]).unwrap();
    s.erase(None).unwrap();
    assert!(!file(&dir, G1).exists() && !file(&dir, G2).exists());
    assert!(kr.raw().is_none());
    // A bad id is refused by erase too.
    assert!(s.erase(Some("../../etc")).is_err());
}

#[test]
fn import_legacy_json_counts_and_rejects_malformed_entries() {
    // The store sits two levels inside this test's own folder, so "outside" (one and two levels
    // up, where the "../../outside" group id would land) is private to the test, not the shared
    // system temp dir that other tests (and earlier runs) write to.
    let root = tmp("import");
    let dir = root.join("outer").join("store");
    std::fs::create_dir_all(&dir).expect("dir");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    let legacy = serde_json::json!({
        G1: [
            { "id": "a", "groupId": G1, "sender": "0x22", "body": SECRET, "ts": 10 },
            { "id": "b", "groupId": G1, "sender": "0x22", "body": "two", "ts": 20, "sentAt": 19, "receivedAt": 20 },
            { "id": "c", "groupId": G2, "sender": "0x22", "body": "names another group", "ts": 30 },
            { "id": "d", "sender": "0x22", "body": "no ts" },
            { "id": "e", "sender": 7, "body": "sender not a string", "ts": 40 },
            { "id": "", "sender": "0x22", "body": "no id", "ts": 50 },
            { "id": "f", "sender": "0x22", "body": "negative ts", "ts": -1 },
            "not an object"
        ],
        G2: [ { "id": "x", "groupId": G2, "sender": "0x33", "body": "other", "ts": 5 } ],
        "../../outside": [ { "id": "y", "sender": "0x33", "body": "bad group id", "ts": 5 } ],
        "b2b2": [ { "id": "z", "sender": "0x33", "body": "short id", "ts": 5 } ],
        "c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3": "not a list",
        "d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4": []
    })
    .to_string();
    let r = s.import_legacy(&legacy).unwrap();
    assert_eq!(
        r,
        ImportReport {
            groups: 2,
            messages: 3,
            already: 0,
            dropped: 0,
            rejected: 8,
        }
    );
    let g1 = all(&s, G1);
    assert_eq!(
        g1.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert_eq!(
        g1[0].received_at, 10,
        "a legacy message's receipt time is its ts"
    );
    assert_eq!(g1[1].sent_at, Some(19));
    assert_eq!(all(&s, G2).len(), 1);
    // Only the two good groups have files; nothing left the folder.
    let names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(!dir.parent().unwrap().join("outside.sealed").exists());
    assert!(!root.join("outside.sealed").exists());
    // Importing again adds nothing new (dedup by id), still verifies, and says the messages were
    // already there.
    let again = s.import_legacy(&legacy).unwrap();
    assert_eq!((again.messages, again.already, again.dropped), (3, 3, 0));
    assert_eq!(all(&s, G1).len(), 2);
    // Not JSON, or not an object: refused, nothing written.
    let d2 = tmp("import-bad");
    let s2 = GroupsHistoryStore::new(&d2, &kr);
    assert!(s2.import_legacy("{not json").is_err());
    assert!(s2.import_legacy("[1,2]").is_err());
    assert_eq!(std::fs::read_dir(&d2).unwrap().count(), 0);
    // A file that does not open stops the import (it is never overwritten).
    std::fs::write(file(&d2, G1), b"CITRGHS\0garbage").unwrap();
    assert!(s2.import_legacy(&legacy).is_err());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn group_id_must_be_hex() {
    assert!(valid_group_id(G1));
    assert!(valid_group_id(&G1.to_ascii_uppercase()));
    let bads: Vec<String> = vec![
        String::new(),
        "../a1".into(),
        "a1a1".into(),
        format!("{G1}a"),
        format!("0x{}", &G1[2..]),
        format!("{}/", &G1[1..]),
        format!("{}.", &G1[1..]),
        format!("{}g", &G1[1..]),
        format!("{}\u{e9}", &G1[2..]),
    ];
    for bad in &bads {
        assert!(!valid_group_id(bad), "{bad:?}");
    }
    let dir = tmp("ids");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert!(s.append("../../x", vec![msg("a", "b", 1)]).is_err());
    assert!(s.load("../../x", None, 1).is_err());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    // Upper and lower case name the same group (one lower-case file).
    s.append(&G1.to_ascii_uppercase(), vec![msg("a", "b", 1)])
        .unwrap();
    assert_eq!(all(&s, G1).len(), 1);
    assert!(file(&dir, G1).exists());
}

#[test]
fn flag_defaults_on_and_only_off_words_turn_it_off() {
    assert!(flag_on(None));
    for on in ["1", "on", "true", "yes", "", "anything"] {
        assert!(flag_on(Some(on)), "{on:?}");
    }
    for off in ["0", "off", "OFF", " false ", "no"] {
        assert!(!flag_on(Some(off)), "{off:?}");
    }
}

// ---- review findings on 7fa86af0 (erase intent, damaged files, exact size, import report) ----

/// A keyring that lets `Some(n)` more writes through, then fails one (a keychain that went away
/// mid-erase).
#[derive(Default)]
struct FlakyKeyring {
    inner: MemKeyring,
    pass_then_fail: StdMutex<Option<u32>>,
    /// The next delete fails.
    fail_delete: StdMutex<bool>,
}

impl Keyring for FlakyKeyring {
    fn get(&self, account: &str) -> std::result::Result<Option<Vec<u8>>, CustodyError> {
        self.inner.get(account)
    }
    fn set(&self, account: &str, secret: &[u8]) -> std::result::Result<(), CustodyError> {
        let mut n = self.pass_then_fail.lock().unwrap();
        match *n {
            Some(0) => {
                *n = None;
                return Err(CustodyError::KeyringUnavailable);
            }
            Some(k) => *n = Some(k - 1),
            None => {}
        }
        drop(n);
        self.inner.set(account, secret)
    }
    fn delete(&self, account: &str) -> std::result::Result<(), CustodyError> {
        let mut f = self.fail_delete.lock().unwrap();
        if *f {
            *f = false;
            return Err(CustodyError::KeyringUnavailable);
        }
        drop(f);
        self.inner.delete(account)
    }
}

const G3: &str = "c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3";

/// After an erase of G1 (finished now or by the next command): G1 is gone for good, G2 opens, the
/// keychain holds one key, no marker is left, and an old copy of G1 opens with no key here.
fn assert_erased(
    dir: &Path,
    s: &GroupsHistoryStore<'_>,
    raw: &dyn Fn() -> Option<Vec<u8>>,
    old_g1: &[u8],
) {
    assert_eq!(all(s, G2), vec![msg("k1", "keep me", 11)]);
    assert!(all(s, G1).is_empty());
    assert!(!file(dir, G1).exists());
    assert!(!dir.join("rotate.pending").exists(), "the marker is gone");
    let ks = KeySet::decode(&raw().expect("a key")).unwrap();
    assert!(ks.prev.is_none(), "the previous key left the keychain");
    std::fs::write(file(dir, G1), old_g1).unwrap();
    assert!(
        s.load(G1, None, 10).is_err(),
        "an old copy of the erased group opens"
    );
    std::fs::remove_file(file(dir, G1)).unwrap();
}

#[test]
fn every_crash_point_in_an_erase_is_recoverable() {
    for at in [
        CrashPoint::MarkerWritten,
        CrashPoint::FileRemoved,
        CrashPoint::NewKeyStored,
        CrashPoint::FirstResealed,
        CrashPoint::AllResealed,
        CrashPoint::MarkerRemoved,
    ] {
        let dir = tmp(&format!("crash-{}", at as u8));
        let kr = MemKeyring::default();
        let s = GroupsHistoryStore::new(&dir, &kr);
        s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
        s.append(G2, vec![msg("k1", "keep me", 11)]).unwrap();
        let old_g1 = std::fs::read(file(&dir, G1)).unwrap();
        CRASH_AT.with(|c| c.set(at as u8));
        let r = s.erase(Some(G1));
        CRASH_AT.with(|c| c.set(0));
        assert!(r.is_err(), "{at:?}: the injected crash stops the erase");
        // The next command (any of them) finishes the erase before it serves anything.
        assert_erased(&dir, &s, &|| kr.raw(), &old_g1);
    }
}

#[test]
fn erase_survives_a_keychain_that_fails_mid_rotation() {
    // 0: storing {new, prev} fails; 1: dropping prev fails.
    for pass in [0u32, 1] {
        let dir = tmp(&format!("flaky-{pass}"));
        let kr = FlakyKeyring::default();
        let s = GroupsHistoryStore::new(&dir, &kr);
        s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
        s.append(G2, vec![msg("k1", "keep me", 11)]).unwrap();
        let old_g1 = std::fs::read(file(&dir, G1)).unwrap();
        *kr.pass_then_fail.lock().unwrap() = Some(pass);
        assert!(
            s.erase(Some(G1)).is_err(),
            "pass {pass}: the keychain write failed"
        );
        assert!(
            !file(&dir, G1).exists(),
            "the file went only after the marker was written"
        );
        assert_erased(&dir, &s, &|| kr.inner.raw(), &old_g1);
    }
}

#[test]
fn damaged_group_file_never_blocks_the_rotation() {
    let dir = tmp("damaged-rotation");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    s.append(G2, vec![msg("k1", "keep me", 11)]).unwrap();
    s.append(G3, vec![msg("c1", "to be damaged", 12)]).unwrap();
    // G3 keeps an intact header (its key generation) but a changed ciphertext byte.
    let mut g3 = std::fs::read(file(&dir, G3)).unwrap();
    let last = g3.len() - 1;
    g3[last] ^= 0x01;
    std::fs::write(file(&dir, G3), &g3).unwrap();
    let old_g1 = std::fs::read(file(&dir, G1)).unwrap();
    s.erase(Some(G1)).unwrap();
    assert_erased(&dir, &s, &|| kr.raw(), &old_g1);
    // The damaged file is left as it was: unreadable, never overwritten.
    assert_eq!(std::fs::read(file(&dir, G3)).unwrap(), g3);
    assert!(s.load(G3, None, 10).is_err());
    // A later erase and append still work.
    s.erase(Some(G2)).unwrap();
    assert!(all(&s, G2).is_empty());
}

#[test]
fn escape_heavy_messages_stay_under_the_file_cap_and_reopen() {
    let dir = tmp("escapes");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    // A control character is 1 byte in the body and 6 in JSON ("\u0001").
    let body = "\u{1}".repeat(MAX_BODY_BYTES);
    for batch in 0..5u64 {
        let msgs: Vec<HistoryMsg> = (0..10u64)
            .map(|i| {
                let n = batch * 10 + i;
                msg(&format!("e{n:03}"), &body, n)
            })
            .collect();
        s.append(G1, msgs).unwrap();
        // Every append leaves a file that opens again.
        let kept = all(&s, G1);
        assert!(!kept.is_empty());
        assert!(json_len(&kept) <= MAX_FILE_BYTES, "batch {batch}");
    }
    let kept = all(&s, G1);
    assert!(kept.len() < 50, "the byte cap dropped the oldest");
    assert_eq!(kept.last().map(|m| m.id.as_str()), Some("e049"));
}

#[test]
fn cap_keeps_the_messages_received_last_not_the_latest_claimed_send_time() {
    let prior: Vec<HistoryMsg> = (0..MAX_PER_GROUP as u64)
        .map(|i| msg(&format!("p{i:05}"), "x", 1_000_000 + i))
        .collect();
    // First delivered now, claiming a send time older than everything kept.
    let mut late = msg("late", "sent long ago", 5);
    late.received_at = 2_000_000;
    let merged = merge(prior, vec![late]);
    assert_eq!(merged.len(), MAX_PER_GROUP);
    assert_eq!(merged[0].id, "late", "kept, and shown by its ts");
    assert!(!merged.iter().any(|m| m.id == "p00000"));
}

#[test]
fn import_report_counts_what_reopened() {
    let dir = tmp("import-report");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    // Received last of everything here, so the cap keeps it.
    s.append(G1, vec![msg("a", "already here", 1_000_000)])
        .unwrap();
    let mut rows: Vec<serde_json::Value> = vec![
        // The same id with other words: the stored copy wins, counted as already there.
        serde_json::json!({ "id": "a", "sender": "0x22", "body": "conflicting copy", "ts": 1 }),
        // A repeated id inside the import is refused.
        serde_json::json!({ "id": "b", "sender": "0x22", "body": "one", "ts": 2 }),
        serde_json::json!({ "id": "b", "sender": "0x22", "body": "again", "ts": 2 }),
    ];
    // Past the per-group cap: the earliest received are left out.
    rows.extend((0..MAX_PER_GROUP).map(|i| {
        serde_json::json!({ "id": format!("n{i:05}"), "sender": "0x22", "body": "n", "ts": 10 + i })
    }));
    let legacy = serde_json::json!({ G1: rows }).to_string();
    let r = s.import_legacy(&legacy).unwrap();
    // a, b and the 5,000 new ones are valid; the cap keeps 5,000 of the 5,002 now in the group.
    assert_eq!(r.rejected, 1);
    assert_eq!(r.messages + r.dropped, 2 + MAX_PER_GROUP as u32);
    assert_eq!(r.messages as usize, MAX_PER_GROUP);
    assert_eq!(r.already, 1, "a was already there");
    assert_eq!(
        r.dropped, 2,
        "b and n00000 were received earliest and left out"
    );
    let ids = all_ids(&s, G1);
    assert_eq!(ids.len(), MAX_PER_GROUP);
    assert!(!ids.iter().any(|i| i == "b" || i == "n00000"));
    let stored_a = all_msgs(&s, G1)
        .into_iter()
        .find(|m| m.id == "a")
        .expect("a kept");
    assert_eq!(stored_a.body, "already here", "the stored copy wins");
}

fn all_msgs(s: &GroupsHistoryStore<'_>, group: &str) -> Vec<HistoryMsg> {
    let mut out = Vec::new();
    let mut before = None;
    loop {
        let p = s.load(group, before, MAX_PAGE).expect("load");
        before = p.messages.first().map(|m| m.ts);
        let more = p.more;
        out.splice(0..0, p.messages);
        if !more {
            return out;
        }
    }
}

fn all_ids(s: &GroupsHistoryStore<'_>, group: &str) -> Vec<String> {
    all_msgs(s, group).into_iter().map(|m| m.id).collect()
}

// ---- independent crypto review on 1ee8935b ----

#[test]
fn erasing_the_last_group_never_leaves_its_key_behind() {
    // A keychain delete that fails, then a crash right after the delete.
    for case in ["delete-fails", "crash-after-delete"] {
        let dir = tmp(&format!("last-{case}"));
        let kr = FlakyKeyring::default();
        let s = GroupsHistoryStore::new(&dir, &kr);
        s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
        let old_g1 = std::fs::read(file(&dir, G1)).unwrap();
        let old_key = kr.inner.raw().unwrap();
        if case == "delete-fails" {
            *kr.fail_delete.lock().unwrap() = true;
        } else {
            CRASH_AT.with(|c| c.set(CrashPoint::KeyDeleted as u8));
        }
        let r = s.erase(Some(G1));
        CRASH_AT.with(|c| c.set(0));
        assert!(r.is_err(), "{case}");
        // The next command recovers; a new group is sealed under a key the erased file never had.
        s.append(G2, vec![msg("k1", "keep me", 11)]).unwrap();
        assert_ne!(
            kr.inner.raw().unwrap(),
            old_key,
            "{case}: the old key is gone"
        );
        assert!(!dir.join("rotate.pending").exists(), "{case}");
        std::fs::write(file(&dir, G1), &old_g1).unwrap();
        assert!(s.load(G1, None, 10).is_err(), "{case}: an old copy opens");
        std::fs::remove_file(file(&dir, G1)).unwrap();
        assert_eq!(all(&s, G2).len(), 1);
    }
}

#[test]
fn erase_all_deletes_the_key_before_the_files() {
    let dir = tmp("erase-all-flaky");
    let kr = FlakyKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    let old_g1 = std::fs::read(file(&dir, G1)).unwrap();
    *kr.fail_delete.lock().unwrap() = true;
    assert!(s.erase(None).is_err());
    // Nothing was removed while the key stayed; the retry erases everything.
    assert!(file(&dir, G1).exists());
    s.erase(None).unwrap();
    assert!(kr.inner.raw().is_none() && !file(&dir, G1).exists());
    // A later append mints a new key; the old copy does not open with it.
    s.append(G2, vec![msg("k1", "x", 1)]).unwrap();
    std::fs::write(file(&dir, G1), &old_g1).unwrap();
    assert!(s.load(G1, None, 10).is_err());
}

#[test]
fn a_folder_posing_as_a_group_file_never_blocks_the_rotation() {
    let dir = tmp("non-regular");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    s.append(G2, vec![msg("k1", "keep me", 11)]).unwrap();
    std::fs::create_dir(file(&dir, G3)).unwrap();
    let old_g1 = std::fs::read(file(&dir, G1)).unwrap();
    s.erase(Some(G1)).unwrap();
    assert_erased(&dir, &s, &|| kr.raw(), &old_g1);
    assert!(
        s.load(G3, None, 10).is_err(),
        "a folder is never read as history"
    );
}

#[test]
fn a_marker_that_does_not_open_fails_closed() {
    let dir = tmp("bad-marker");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    std::fs::write(dir.join("rotate.pending"), b"CITRGHS\0not a marker").unwrap();
    assert!(s.load(G1, None, 10).is_err());
    assert!(s.append(G1, vec![msg("m2", "x", 11)]).is_err());
    // Nothing was resealed or removed.
    assert!(file(&dir, G1).exists());
}

#[test]
fn a_malformed_key_record_fails_closed_and_mints_nothing() {
    let dir = tmp("bad-key");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    kr.set(KEY_ACCOUNT, b"not a key record").unwrap();
    assert!(s.load(G1, None, 10).is_err());
    assert!(s.append(G1, vec![msg("m2", "x", 11)]).is_err());
    assert_eq!(kr.raw().unwrap(), b"not a key record".to_vec());
}

#[test]
fn one_append_is_bounded() {
    let dir = tmp("append-bound");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    let too_many: Vec<HistoryMsg> = (0..=MAX_PER_GROUP as u64)
        .map(|i| msg(&format!("x{i}"), "x", i))
        .collect();
    assert!(s.append(G1, too_many).is_err());
    assert!(!file(&dir, G1).exists());
}

// ---- L4-WP08g (0.6.2): a removal that is owed is remembered on disk, and the history belongs to
// the member who was signed in. Red first: written before `mark_removal_owed`, `settle_removal`,
// `claim` and `SessionGate` existed. ----

const MEMBER_A: &str = "sub-aaaa-1111";
const MEMBER_B: &str = "sub-bbbb-2222";

fn owed(dir: &Path) -> PathBuf {
    dir.join("removal.owed")
}

#[test]
fn a_removal_that_is_owed_closes_the_store_until_it_is_done() {
    let dir = tmp("owed-closes");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    s.mark_removal_owed().unwrap();
    assert!(owed(&dir).exists(), "the record is on disk");
    // A second store over the same folder is the app after a restart: nothing opens, nothing is
    // sealed, and nothing is imported while the removal is owed.
    let again = GroupsHistoryStore::new(&dir, &kr);
    assert!(again.load(G1, None, 10).is_err());
    assert!(again.append(G1, vec![msg("m2", "x", 11)]).is_err());
    assert!(again.append(G2, vec![msg("k1", "x", 12)]).is_err());
    assert!(again.import_legacy("{}").is_err());
    assert!(again.erase(Some(G1)).is_err());
    assert!(!file(&dir, G2).exists(), "nothing was sealed meanwhile");
    // Settling removes the key, every file and, last, the record.
    assert_eq!(again.settle_removal(), Ok(true));
    assert!(kr.raw().is_none() && !file(&dir, G1).exists() && !owed(&dir).exists());
    assert_eq!(again.settle_removal(), Ok(false), "nothing is owed now");
    assert!(all(&again, G1).is_empty());
}

#[test]
fn a_removal_that_fails_stays_owed_and_is_done_by_the_retry() {
    let dir = tmp("owed-retry");
    let kr = FlakyKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    s.mark_removal_owed().unwrap();
    *kr.fail_delete.lock().unwrap() = true;
    assert!(s.erase(None).is_err());
    assert!(owed(&dir).exists(), "a failed removal is still owed");
    assert!(file(&dir, G1).exists());
    assert!(
        s.load(G1, None, 10).is_err(),
        "and the history stays closed"
    );
    // The retry (the next start, or the member asking again) finishes it.
    assert_eq!(s.settle_removal(), Ok(true));
    assert!(kr.inner.raw().is_none() && !file(&dir, G1).exists() && !owed(&dir).exists());
}

#[test]
fn erase_all_clears_the_owed_record_only_after_everything_is_gone() {
    let dir = tmp("owed-erase-all");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    s.append(G2, vec![msg("k1", "x", 11)]).unwrap();
    // A folder posing as a group file cannot be removed as a file: the removal is not complete.
    std::fs::create_dir(file(&dir, G3)).unwrap();
    s.mark_removal_owed().unwrap();
    assert!(s.erase(None).is_err());
    assert!(
        owed(&dir).exists(),
        "not everything is gone, so it is still owed"
    );
    std::fs::remove_dir(file(&dir, G3)).unwrap();
    s.erase(None).unwrap();
    assert!(!owed(&dir).exists() && kr.raw().is_none());
    assert!(!file(&dir, G1).exists() && !file(&dir, G2).exists());
}

#[test]
fn a_removal_that_was_called_off_leaves_the_history_open() {
    let dir = tmp("owed-cancel");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    let already = s.mark_removal_owed().unwrap();
    s.cancel_removal(already).unwrap();
    assert_eq!(all(&s, G1).len(), 1);
    assert_eq!(s.settle_removal(), Ok(false));
    assert_eq!(
        all(&s, G1).len(),
        1,
        "settling with nothing owed removes nothing"
    );
}

#[test]
fn the_same_member_signing_in_again_keeps_the_history() {
    let dir = tmp("claim-same");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    let again = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(again.claim(MEMBER_A), Ok(Claim::Kept));
    assert_eq!(all(&again, G1).len(), 1);
    // The member's id is not kept as it is, and not in the folder at all.
    let record = kr.raw().unwrap();
    assert!(
        record.starts_with(RECORD_MAGIC),
        "the key record names its member"
    );
    assert!(!contains(&record, MEMBER_A.as_bytes()));
    assert!(!dir.join("member").exists());
}

#[test]
fn a_different_member_signing_in_removes_the_previous_members_history() {
    let dir = tmp("claim-other");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    let old_g1 = std::fs::read(file(&dir, G1)).unwrap();
    let old_key = kr.raw().unwrap();
    assert_eq!(s.claim(MEMBER_B), Ok(Claim::RemovedOtherMember));
    // The old key is gone; the record now names B.
    let record = kr.raw().unwrap();
    assert!(record != old_key && contains(&record, member_tag(MEMBER_B).as_bytes()));
    assert!(!file(&dir, G1).exists() && !owed(&dir).exists());
    assert!(all(&s, G1).is_empty());
    // What member B then keeps is sealed under a key the earlier history never had.
    s.append(G2, vec![msg("k1", "x", 11)]).unwrap();
    assert_ne!(kr.raw().unwrap(), old_key);
    std::fs::write(file(&dir, G1), &old_g1).unwrap();
    assert!(s.load(G1, None, 10).is_err());
    // And B is now the member the history belongs to.
    assert_eq!(s.claim(MEMBER_B), Ok(Claim::Kept));
    assert_eq!(all(&s, G2).len(), 1);
}

#[test]
fn a_different_member_cannot_open_history_that_could_not_be_removed() {
    let dir = tmp("claim-other-fails");
    let kr = FlakyKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    *kr.fail_delete.lock().unwrap() = true;
    assert!(s.claim(MEMBER_B).is_err());
    assert!(owed(&dir).exists(), "the removal is owed, on disk");
    assert!(s.load(G1, None, 10).is_err());
    assert!(s.append(G1, vec![msg("m2", "x", 11)]).is_err());
    // The next claim, by anyone, finishes the removal first.
    assert_eq!(s.claim(MEMBER_B), Ok(Claim::RemovedOwed));
    // Nothing of A's is left; the record now names B.
    assert!(kr
        .inner
        .raw()
        .is_some_and(|r| contains(&r, member_tag(MEMBER_B).as_bytes())));
    assert!(!file(&dir, G1).exists() && !owed(&dir).exists());
    assert_eq!(s.claim(MEMBER_B), Ok(Claim::Kept));
}

#[test]
fn a_claim_settles_a_removal_owed_from_the_last_sign_out_even_for_the_same_member() {
    let dir = tmp("claim-owed");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    s.mark_removal_owed().unwrap();
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::RemovedOwed));
    assert!(all(&s, G1).is_empty() && !owed(&dir).exists());
}

#[test]
fn a_member_record_that_cannot_be_read_as_one_is_another_member() {
    let dir = tmp("claim-bad-record");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    // The tag in the key record no longer names A.
    let mut record = kr.raw().unwrap();
    let at = RECORD_MAGIC.len();
    record[at..at + 64].copy_from_slice(&[b'0'; 64]);
    kr.set(KEY_ACCOUNT, &record).unwrap();
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::RemovedOtherMember));
    assert!(all(&s, G1).is_empty());
}

#[test]
fn history_from_before_members_were_recorded_goes_to_the_first_member_who_signs_in() {
    // An upgrade: files and a key, no member record. Nothing says whose they are, so they are kept.
    let dir = tmp("claim-upgrade");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    assert_eq!(all(&s, G1).len(), 1);
    assert_eq!(s.claim(MEMBER_B), Ok(Claim::RemovedOtherMember));
}

#[test]
fn a_claim_needs_a_member() {
    let dir = tmp("claim-empty");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert!(s.claim("").is_err());
    assert!(s.claim(&"x".repeat(MAX_ID_BYTES + 1)).is_err());
    assert!(!dir.join("member").exists());
    assert!(kr.get(MEMBER_ACCOUNT).unwrap().is_none());
}

#[test]
fn erase_all_forgets_whose_history_it_was() {
    let dir = tmp("erase-all-member");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    s.erase(None).unwrap();
    assert!(!dir.join("member").exists());
    assert!(kr.get(MEMBER_ACCOUNT).unwrap().is_none());
    assert_eq!(
        s.claim(MEMBER_B),
        Ok(Claim::Kept),
        "nothing was left to remove"
    );
}

#[test]
fn the_session_gate_is_closed_until_a_member_claims_and_while_a_removal_runs() {
    let gate = SessionGate::new();
    assert!(!gate.is_open(), "closed at start: nobody is signed in");
    gate.open();
    assert!(gate.is_open());
    // Sign-out begins: closed at once. Ending the session failed: open again, as it was.
    gate.begin_removal();
    assert!(!gate.is_open());
    gate.cancel_removal();
    assert!(gate.is_open());
    // Sign-out begins and the session ends: it stays closed until the next claim.
    gate.begin_removal();
    assert!(!gate.is_open());
    gate.open();
    assert!(gate.is_open());
    // A removal that begins while it is closed and is called off does not open it.
    gate.close();
    gate.begin_removal();
    gate.cancel_removal();
    assert!(!gate.is_open());
}

// ---- L4-WP08g, second review round: the two facts that decide who may read (a removal is owed;
// whose history it is) are held with the key in the OS keyring, the owed record on disk as well,
// and a record on disk that was removed or changed never opens the history. Red first. ----

/// Member A signed in, kept one message, and signed out; the removal failed (the keychain refused
/// the delete). It is owed, and the key and the file are still there.
fn a_sign_out_whose_removal_failed(dir: &Path, kr: &FlakyKeyring) {
    let s = GroupsHistoryStore::new(dir, kr);
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    s.mark_removal_owed().unwrap();
    *kr.fail_delete.lock().unwrap() = true;
    assert!(s.erase(None).is_err());
    assert!(kr.inner.raw().is_some() && file(dir, G1).exists());
    assert!(s.load(G1, None, 10).is_err());
}

/// What a member can read of G1 after a claim; empty when the store refuses.
fn readable(s: &GroupsHistoryStore<'_>) -> Vec<String> {
    s.load(G1, None, MAX_PAGE)
        .map(|p| p.messages.into_iter().map(|m| m.body).collect())
        .unwrap_or_default()
}

#[test]
fn an_owed_removal_whose_disk_record_was_removed_is_still_owed() {
    let dir = tmp("so4-h1");
    let kr = FlakyKeyring::default();
    a_sign_out_whose_removal_failed(&dir, &kr);
    std::fs::remove_file(owed(&dir)).unwrap();
    let again = GroupsHistoryStore::new(&dir, &kr);
    assert!(again.load(G1, None, 10).is_err(), "still closed");
    assert_eq!(again.settle_removal(), Ok(true));
    assert_eq!(again.claim(MEMBER_A), Ok(Claim::Kept));
    assert!(readable(&again).is_empty());
    assert!(!file(&dir, G1).exists());
    assert!(kr
        .inner
        .raw()
        .is_some_and(|r| contains(&r, member_tag(MEMBER_A).as_bytes())));
}

#[test]
fn an_owed_removal_is_finished_for_the_next_member_whatever_is_left_on_disk() {
    let dir = tmp("so4-h2");
    let kr = FlakyKeyring::default();
    a_sign_out_whose_removal_failed(&dir, &kr);
    std::fs::remove_file(owed(&dir)).unwrap();
    let _ = std::fs::remove_file(dir.join("member"));
    let again = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(again.claim(MEMBER_B), Ok(Claim::RemovedOwed));
    assert!(readable(&again).is_empty());
    assert!(!file(&dir, G1).exists());
}

#[test]
fn whose_history_it_is_does_not_depend_on_a_file_on_disk() {
    // A session that ended by itself: nothing removed, nothing owed.
    let dir = tmp("so4-h3");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    assert!(
        !dir.join("member").exists(),
        "the member is not recorded in the folder"
    );
    let _ = std::fs::remove_file(dir.join("member"));
    let again = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(again.claim(MEMBER_B), Ok(Claim::RemovedOtherMember));
    assert!(readable(&again).is_empty());
}

#[test]
fn a_member_file_written_into_the_folder_changes_nothing() {
    let dir = tmp("so4-h4");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    // Whatever is put there, by anyone who can write the folder, is not read.
    std::fs::write(dir.join("member"), member_tag(MEMBER_B)).unwrap();
    let again = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(again.claim(MEMBER_B), Ok(Claim::RemovedOtherMember));
    assert!(readable(&again).is_empty());
    assert!(!dir.join("member").exists(), "and the stray file is gone");
}

#[cfg(unix)]
#[test]
fn a_link_in_place_of_the_owed_record_counts_as_owed() {
    let dir = tmp("so4-h5");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    // No removal was begun; a link to nothing sits where the record goes.
    std::os::unix::fs::symlink(dir.join("no-such-file"), owed(&dir)).unwrap();
    assert!(
        s.load(G1, None, 10).is_err(),
        "closed, never read as not owed"
    );
    assert_eq!(s.settle_removal(), Ok(true));
    assert!(std::fs::symlink_metadata(owed(&dir)).is_err());
    assert!(kr.raw().is_none() && !file(&dir, G1).exists());
}

#[test]
fn a_removal_owed_on_disk_only_is_owed() {
    // The keychain could not be reached when the removal began: the disk record alone holds it.
    let dir = tmp("so4-disk-only");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    assert_eq!(s.mark_removal_owed(), Ok(false));
    kr.delete(OWED_ACCOUNT).unwrap();
    assert!(s.load(G1, None, 10).is_err());
    assert_eq!(s.settle_removal(), Ok(true));
    assert!(readable(&s).is_empty() && !owed(&dir).exists());
}

#[test]
fn beginning_a_removal_says_whether_one_was_already_owed() {
    let dir = tmp("so4-already");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(s.mark_removal_owed(), Ok(false));
    assert_eq!(s.mark_removal_owed(), Ok(true));
    // Also when only one of the two records is left.
    std::fs::remove_file(owed(&dir)).unwrap();
    assert_eq!(s.mark_removal_owed(), Ok(true));
    assert!(owed(&dir).exists(), "and both records are written again");
}

#[test]
fn a_removal_begins_when_only_the_disk_record_can_be_written() {
    let dir = tmp("so4-dead-keyring");
    let s = GroupsHistoryStore::new(&dir, &DeadKeyring);
    assert!(s.mark_removal_owed().is_ok());
    assert!(owed(&dir).exists());
    assert!(s.load(G1, None, 10).is_err());
}

#[test]
fn everything_is_gone_only_when_the_keyring_holds_no_key_member_or_owed_record() {
    let dir = tmp("so4-all-gone");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    assert!(kr.raw().is_some_and(|r| r.starts_with(RECORD_MAGIC)));
    s.mark_removal_owed().unwrap();
    assert!(kr.get(OWED_ACCOUNT).unwrap().is_some());
    assert_eq!(s.settle_removal(), Ok(true));
    assert!(kr.get(KEY_ACCOUNT).unwrap().is_none());
    assert!(kr.get(MEMBER_ACCOUNT).unwrap().is_none());
    assert!(kr.get(OWED_ACCOUNT).unwrap().is_none());
    assert!(!owed(&dir).exists());
}

#[test]
fn a_removal_called_off_never_clears_one_owed_from_an_earlier_sign_out() {
    let dir = tmp("so5-h8");
    let kr = FlakyKeyring::default();
    a_sign_out_whose_removal_failed(&dir, &kr);
    // The next start: A signs in, the claim tries the owed removal and it fails again.
    let again = GroupsHistoryStore::new(&dir, &kr);
    *kr.fail_delete.lock().unwrap() = true;
    assert!(again.claim(MEMBER_A).is_err());
    // A signs out again; the session end is reported as failed, so this removal is called off.
    let already = again.mark_removal_owed().unwrap();
    assert!(already, "one was owed before this sign-out began");
    again.cancel_removal(already).unwrap();
    assert!(owed(&dir).exists(), "what was owed before is still owed");
    assert!(again.load(G1, None, 10).is_err());
    assert_eq!(again.claim(MEMBER_A), Ok(Claim::RemovedOwed));
    assert!(readable(&again).is_empty());
}

#[test]
fn a_removal_called_off_clears_the_records_it_wrote() {
    let dir = tmp("so5-cancel-own");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    let already = s.mark_removal_owed().unwrap();
    assert!(!already);
    s.cancel_removal(already).unwrap();
    assert!(!owed(&dir).exists() && kr.get(OWED_ACCOUNT).unwrap().is_none());
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    assert_eq!(readable(&s), vec![SECRET.to_string()]);
}

#[test]
fn the_gate_remembers_a_removal_owed_before_this_one_began() {
    let gate = SessionGate::new();
    gate.open();
    gate.begin_removal();
    gate.note_already_owed(true);
    assert!(gate.already_owed());
    gate.cancel_removal();
    assert!(!gate.is_open(), "an earlier owed removal keeps it closed");
    // A removal that was not owed before: calling it off opens it as it was.
    gate.open();
    gate.begin_removal();
    gate.note_already_owed(false);
    assert!(!gate.already_owed());
    gate.cancel_removal();
    assert!(gate.is_open());
}

#[test]
fn reads_and_writes_are_refused_by_flag_and_by_gate_and_removals_never_are() {
    // gated, flag on, gate open
    assert!(command_refusal(true, true, true).is_none());
    assert!(command_refusal(true, false, true).is_some_and(|m| m.contains(FLAG)));
    assert_eq!(
        command_refusal(true, true, false).as_deref(),
        Some(NOT_CLAIMED)
    );
    assert!(command_refusal(true, false, false).is_some());
    for (flag, gate) in [(true, true), (true, false), (false, true), (false, false)] {
        assert!(command_refusal(false, flag, gate).is_none());
    }
}

// ---- third review round (hardening): whose history it is lives in the history key's own record

/// Whether A's message can be read through `s`. In these tests an item is removed or replaced
/// directly, as another process of the same OS user can do without being able to read it.
fn readable_by(s: &GroupsHistoryStore<'_>) -> bool {
    readable(s).iter().any(|b| b == SECRET)
}

#[test]
fn removing_the_member_item_does_not_hand_history_to_the_next_member() {
    let dir = tmp("so4b-k1");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    // A's session ends by itself (nothing removed). The member item goes.
    kr.delete(MEMBER_ACCOUNT).unwrap();
    let again = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(again.claim(MEMBER_B), Ok(Claim::RemovedOtherMember));
    assert!(!readable_by(&again));
}

#[test]
fn replacing_the_member_item_does_not_hand_history_to_the_next_member() {
    let dir = tmp("so4b-k2");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    kr.set(MEMBER_ACCOUNT, member_tag(MEMBER_B).as_bytes())
        .unwrap();
    let again = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(again.claim(MEMBER_B), Ok(Claim::RemovedOtherMember));
    assert!(!readable_by(&again));
}

#[test]
fn removing_every_owed_record_and_the_member_item_does_not_hand_history_to_the_next_member() {
    let dir = tmp("so4b-k3");
    let kr = FlakyKeyring::default();
    a_sign_out_whose_removal_failed(&dir, &kr);
    std::fs::remove_file(owed(&dir)).unwrap();
    kr.inner.delete(OWED_ACCOUNT).unwrap();
    kr.inner.delete(MEMBER_ACCOUNT).unwrap();
    let again = GroupsHistoryStore::new(&dir, &kr);
    let _ = again.settle_removal();
    let claim = again.claim(MEMBER_B);
    assert!(
        matches!(claim, Ok(Claim::RemovedOtherMember) | Err(_)),
        "{claim:?}"
    );
    assert!(!readable_by(&again));
}

#[test]
fn a_key_record_put_in_place_of_the_members_own_opens_nothing() {
    for case in ["unclaimed", "claimed-by-b"] {
        let dir = tmp(&format!("so4b-replace-{case}"));
        let kr = MemKeyring::default();
        let s = GroupsHistoryStore::new(&dir, &kr);
        assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
        s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
        // Anyone can write a record; nobody without the key can write one holding it.
        let fresh = KeySet {
            cur: KeyGen::mint(1),
            prev: None,
        };
        let mut record = Vec::new();
        if case == "claimed-by-b" {
            record.extend_from_slice(b"CGHM1\0");
            record.extend_from_slice(member_tag(MEMBER_B).as_bytes());
        }
        record.extend_from_slice(&fresh.encode());
        kr.set(KEY_ACCOUNT, &record).unwrap();
        let again = GroupsHistoryStore::new(&dir, &kr);
        let _ = again.claim(MEMBER_B);
        assert!(!readable_by(&again), "{case}");
    }
}

#[test]
fn erasing_the_last_group_keeps_whose_history_it_is() {
    let dir = tmp("so4b-last-group");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    s.append(G1, vec![msg("m1", "first", 10)]).unwrap();
    s.erase(Some(G1)).unwrap();
    s.append(G2, vec![msg("m2", SECRET, 11)]).unwrap();
    kr.delete(MEMBER_ACCOUNT).unwrap();
    let again = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(again.claim(MEMBER_B), Ok(Claim::RemovedOtherMember));
    assert!(again
        .load(G2, None, 10)
        .map(|p| p.messages.is_empty())
        .unwrap_or(true));
}

#[test]
fn an_unreadable_keyring_refuses_every_path_that_asks_whether_a_removal_is_owed() {
    let dir = tmp("so4b-k7");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    s.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    let blind = UnreadableKeyring { inner: &kr };
    let b = GroupsHistoryStore::new(&dir, &blind);
    assert!(b.load(G1, None, 10).is_err());
    assert!(b.append(G1, vec![msg("x", "x", 1)]).is_err());
    assert!(b.settle_removal().is_err(), "not \"nothing owed\"");
    assert!(b.claim(MEMBER_A).is_err());
    assert!(b.import_legacy("{}").is_err());
    // Beginning a removal then answers "already owed", so calling it off clears nothing.
    assert_eq!(b.mark_removal_owed(), Ok(true));
}

/// Reads fail; writes and deletes go through.
struct UnreadableKeyring<'a> {
    inner: &'a MemKeyring,
}

impl Keyring for UnreadableKeyring<'_> {
    fn get(&self, _a: &str) -> std::result::Result<Option<Vec<u8>>, CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
    fn set(&self, a: &str, s: &[u8]) -> std::result::Result<(), CustodyError> {
        self.inner.set(a, s)
    }
    fn delete(&self, a: &str) -> std::result::Result<(), CustodyError> {
        self.inner.delete(a)
    }
}

#[test]
fn a_key_minted_later_in_the_run_names_the_member_who_claimed() {
    let dir = tmp("so4b-later-mint");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(s.claim(MEMBER_A), Ok(Claim::Kept));
    // The key record goes before anything was kept; the next key is minted by an append.
    kr.delete(KEY_ACCOUNT).unwrap();
    let in_run = GroupsHistoryStore::new(&dir, &kr).with_member_tag(Some(member_tag(MEMBER_A)));
    in_run.append(G1, vec![msg("m1", SECRET, 10)]).unwrap();
    let next = GroupsHistoryStore::new(&dir, &kr);
    assert_eq!(next.claim(MEMBER_B), Ok(Claim::RemovedOtherMember));
    assert!(!readable_by(&next));
}
