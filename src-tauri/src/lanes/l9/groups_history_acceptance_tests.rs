//! L9-WP13 acceptance (D16, E15.4): the sealed group history store that L4-WP03 built
//! (`lanes/l4/groups_history.rs`) meets the L9 contract. These are the WP13 Gherkin cases its own
//! tests do not name: history survives a restart and no file holds a body in clear; an unreachable
//! keyring refuses everything; files whose key is gone are refused and no key is minted over them;
//! a repeated legacy import adds nothing. The envelope those files use moves to `pqc_seal` (CPE-1,
//! X-Wing) with L9-WP14; these tests hold across that change.
use crate::custody::{CustodyError, Keyring};
use crate::lanes::l4::groups_history::{GroupsHistoryStore, HistoryMsg, KEY_ACCOUNT};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Default)]
struct MemKeyring(Mutex<HashMap<String, Vec<u8>>>);

impl MemKeyring {
    fn has_key(&self) -> bool {
        self.0.lock().expect("lock").contains_key(KEY_ACCOUNT)
    }
}

impl Keyring for MemKeyring {
    fn get(&self, account: &str) -> Result<Option<Vec<u8>>, CustodyError> {
        Ok(self.0.lock().expect("lock").get(account).cloned())
    }
    fn set(&self, account: &str, secret: &[u8]) -> Result<(), CustodyError> {
        self.0
            .lock()
            .expect("lock")
            .insert(account.to_string(), secret.to_vec());
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), CustodyError> {
        self.0.lock().expect("lock").remove(account);
        Ok(())
    }
}

/// Copies the key of another keyring (the same OS keychain seen by a restarted app).
fn same_keychain(kr: &MemKeyring) -> MemKeyring {
    MemKeyring(Mutex::new(kr.0.lock().expect("lock").clone()))
}

struct DeadKeyring;

impl Keyring for DeadKeyring {
    fn get(&self, _a: &str) -> Result<Option<Vec<u8>>, CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
    fn set(&self, _a: &str, _s: &[u8]) -> Result<(), CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
    fn delete(&self, _a: &str) -> Result<(), CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
}

const G: &str = "c0ffeec0ffeec0ffeec0ffeec0ffeec0ffeec0ffeec0ffeec0ffeec0ffeec0ff";
const G2: &str = "d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1";
const G3: &str = "e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2";

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("l9-wp13-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("dir");
    d
}

fn body(i: usize) -> String {
    format!("orchard ledger line {i:03}: plum-cedar-{}", 4400 + i)
}

fn msg(i: usize) -> HistoryMsg {
    HistoryMsg {
        id: format!("m{i:03}"),
        sender: "0x3333333333333333333333333333333333333333".into(),
        body: body(i),
        ts: 1_000 + i as u64,
        sent_at: None,
        received_at: 1_000 + i as u64,
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Every byte of every file under `dir`, recursively (the store folder as a disk image sees it).
fn folder_bytes(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).expect("read_dir") {
            let p = e.expect("entry").path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push((p.clone(), std::fs::read(&p).expect("read")));
            }
        }
    }
    out.sort();
    out
}

fn load_all(s: &GroupsHistoryStore<'_>, group: &str) -> Vec<HistoryMsg> {
    s.load(group, None, 500).expect("load").messages
}

#[test]
fn restart_keeps_history() {
    let dir = tmp("restart");
    let kr = MemKeyring::default();
    let fifty: Vec<HistoryMsg> = (0..50).map(msg).collect();
    {
        let s = GroupsHistoryStore::new(&dir, &kr);
        s.append(G, fifty[..20].to_vec()).expect("append 1");
        s.append(G, fifty[20..].to_vec()).expect("append 2");
    }
    // A new process: a new store over the same folder and the same keychain item.
    let kr2 = same_keychain(&kr);
    let s = GroupsHistoryStore::new(&dir, &kr2);
    assert_eq!(load_all(&s, G), fifty);
}

#[test]
fn raw_disk_grep_finds_no_body() {
    let dir = tmp("grep");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    s.append(G, (0..50).map(msg).collect()).expect("append");
    s.append(G2, (50..60).map(msg).collect()).expect("append");
    s.erase(Some(G2))
        .expect("erase one group (writes and clears the marker)");
    let files = folder_bytes(&dir);
    assert!(!files.is_empty());
    for (p, bytes) in &files {
        for i in 0..60 {
            assert!(!contains(bytes, body(i).as_bytes()), "{p:?} holds body {i}");
        }
        assert!(
            !contains(bytes, b"plum-cedar"),
            "{p:?} holds part of a body"
        );
        assert!(
            !contains(bytes, b"orchard ledger"),
            "{p:?} holds part of a body"
        );
        assert!(!contains(bytes, b"0x3333"), "{p:?} holds a sender");
    }
    assert_eq!(load_all(&s, G).len(), 50);
}

#[test]
fn keyring_unreachable_refuses() {
    let dir = tmp("dead");
    let kr = MemKeyring::default();
    GroupsHistoryStore::new(&dir, &kr)
        .append(G, (0..5).map(msg).collect())
        .expect("append");
    let before = folder_bytes(&dir);
    let s = GroupsHistoryStore::new(&dir, &DeadKeyring);
    assert!(s.load(G, None, 500).is_err(), "load refused");
    assert!(s.append(G, vec![msg(9)]).is_err(), "append refused");
    assert!(s.erase(Some(G)).is_err(), "erase refused");
    let one = serde_json::json!({ G: [{ "id": "x", "sender": "0x3333", "body": "b", "ts": 1 }] });
    assert!(
        s.import_legacy(&one.to_string()).is_err(),
        "import refused (an empty import touches nothing and is Ok)"
    );
    assert_eq!(folder_bytes(&dir), before, "nothing on disk changed");
    // An empty folder with a dead keyring: no key can be minted, so a write is refused too.
    let empty = tmp("dead-empty");
    assert!(GroupsHistoryStore::new(&empty, &DeadKeyring)
        .append(G, vec![msg(1)])
        .is_err());
    assert!(
        folder_bytes(&empty).is_empty(),
        "nothing written without a key"
    );
}

#[test]
fn no_key_files_refused_never_reminted() {
    let dir = tmp("nokey");
    let kr = MemKeyring::default();
    GroupsHistoryStore::new(&dir, &kr)
        .append(G, (0..5).map(msg).collect())
        .expect("append");
    let before = folder_bytes(&dir);
    // The keychain item is gone (a restored keychain, another user, a wiped item).
    let lost = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &lost);
    assert!(
        s.load(G, None, 500).is_err(),
        "files without their key are refused"
    );
    assert!(s.append(G, vec![msg(9)]).is_err(), "no write over them");
    assert!(
        s.append(G2, vec![msg(9)]).is_err(),
        "nor into another group"
    );
    let one = serde_json::json!({ G2: [{ "id": "x", "sender": "0x3333", "body": "b", "ts": 1 }] });
    assert!(s.import_legacy(&one.to_string()).is_err(), "nor an import");
    assert!(!lost.has_key(), "no key minted over existing files");
    assert_eq!(
        folder_bytes(&dir),
        before,
        "the files are left as they were"
    );
}

#[test]
fn migrate_legacy_idempotent() {
    let dir = tmp("legacy");
    let kr = MemKeyring::default();
    let s = GroupsHistoryStore::new(&dir, &kr);
    // citrate.groups.history.v1: 3 groups, 120 messages.
    let group = |g: &str, from: usize, n: usize| -> serde_json::Value {
        (from..from + n)
            .map(|i| {
                serde_json::json!({
                    "id": format!("m{i:03}"), "groupId": g, "sender": "0x3333",
                    "body": body(i), "ts": 1_000 + i,
                })
            })
            .collect()
    };
    let legacy =
        serde_json::json!({ G: group(G, 0, 50), G2: group(G2, 50, 40), G3: group(G3, 90, 30) })
            .to_string();
    let first = s.import_legacy(&legacy).expect("import");
    assert_eq!(
        (
            first.groups,
            first.messages,
            first.already,
            first.dropped,
            first.rejected
        ),
        (3, 120, 0, 0, 0)
    );
    let disk = folder_bytes(&dir);
    let second = s.import_legacy(&legacy).expect("repeat import");
    assert_eq!(
        (second.messages, second.already, second.rejected),
        (120, 120, 0),
        "a repeat import finds every message already there and adds none"
    );
    let total: usize = [G, G2, G3].iter().map(|g| load_all(&s, g).len()).sum();
    assert_eq!(total, 120);
    let names = |v: &[(PathBuf, Vec<u8>)]| v.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>();
    assert_eq!(names(&folder_bytes(&dir)), names(&disk), "no new file");
}
