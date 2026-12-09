//! L9-WP15 part 2: private IPFS objects (red first: none of this existed; kubo held plain bytes).
use super::ipfs_seal::*;
use crate::custody::{CustodyError, Keyring};
use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Default)]
struct MemKeyring(Mutex<HashMap<String, Vec<u8>>>);
impl Keyring for MemKeyring {
    fn get(&self, a: &str) -> Result<Option<Vec<u8>>, CustodyError> {
        Ok(self.0.lock().unwrap().get(a).cloned())
    }
    fn set(&self, a: &str, s: &[u8]) -> Result<(), CustodyError> {
        self.0.lock().unwrap().insert(a.into(), s.to_vec());
        Ok(())
    }
    fn delete(&self, a: &str) -> Result<(), CustodyError> {
        self.0.lock().unwrap().remove(a);
        Ok(())
    }
}

const SECRET: &[u8] = b"quarterly numbers: 12 34 56 (private)";

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn a_sealed_object_holds_no_plaintext_and_opens_on_this_device() {
    let kr = MemKeyring::default();
    let sealed = seal_object(&kr, SECRET).unwrap();
    assert!(!contains(&sealed, SECRET));
    assert!(
        &sealed[..8] == b"CITRIPF\0" && sealed[8] == 2,
        "pqc_seal v2 (CPE-1)"
    );
    assert!(is_sealed(&sealed));
    assert_eq!(&open_object(&kr, &sealed).unwrap().unwrap()[..], SECRET);
}

#[test]
fn a_plain_object_is_returned_unchanged() {
    let kr = MemKeyring::default();
    assert!(open_object(&kr, b"public artifact").unwrap().is_none());
    assert!(
        kr.get(KEY_ACCOUNT).unwrap().is_none(),
        "opening plain never mints a key"
    );
}

#[test]
fn another_devices_object_or_a_changed_byte_is_refused() {
    let (a, b) = (MemKeyring::default(), MemKeyring::default());
    let mut sealed = seal_object(&a, SECRET).unwrap();
    assert!(
        open_object(&b, &sealed).is_err(),
        "no key here: refused, not shown"
    );
    seal_object(&b, b"x").unwrap();
    assert!(open_object(&b, &sealed).is_err(), "another key: refused");
    let last = sealed.len() - 1;
    sealed[last] ^= 1;
    assert!(open_object(&a, &sealed).is_err());
}

// ---- owner round 8 (2026-12-09): private files are sealed BY DEFAULT in the soak release ----

#[test]
fn the_default_is_sealed() {
    // No setting at all: every file storage_add puts in kubo is sealed.
    assert!(seal_private_from(None), "unset means sealed");
}

#[test]
fn only_an_exact_0_turns_sealing_off() {
    assert!(!seal_private_from(Some("0")));
    assert!(!seal_private_from(Some(" 0 ")));
    // Anything else, including a typo or an empty value, keeps the safe default (fail closed).
    for v in [
        Some(""),
        Some("1"),
        Some(" 1 "),
        Some("false"),
        Some("off"),
        Some("no"),
        Some("00"),
    ] {
        assert!(seal_private_from(v), "{v:?} keeps sealing on");
    }
}

#[test]
fn the_default_path_round_trips_a_file_through_seal_and_open() {
    // What storage_add does with no setting: decide from the (absent) env value, seal, and the
    // object opens back to the same bytes on this device, with no plaintext in the stored bytes.
    let kr = MemKeyring::default();
    assert!(seal_private_from(None));
    let file: Vec<u8> = (0u32..70_000).map(|i| (i * 31 % 251) as u8).collect();
    let stored = seal_object(&kr, &file).unwrap();
    assert!(is_sealed(&stored));
    assert!(
        !contains(&stored, &file[..64]),
        "no plaintext prefix in the stored object"
    );
    let opened = open_object(&kr, &stored)
        .unwrap()
        .expect("a sealed object opens here");
    assert_eq!(&opened[..], &file[..]);
    // An empty file round-trips too.
    let empty = seal_object(&kr, b"").unwrap();
    assert_eq!(open_object(&kr, &empty).unwrap().expect("opens").len(), 0);
}

#[test]
fn the_domain_is_unique_among_core_seal_domains() {
    let others: Vec<&[u8; 8]> = super::pqc_seal::DOMAINS
        .iter()
        .map(|d| d.magic)
        .chain([
            b"CITRFLW\0",
            b"CITRDPL\0",
            b"CITRBAK\0",
            b"CITRKEY\0",
            b"CITRGAT\0",
            b"CITRGRH\0",
        ])
        .collect();
    assert!(!others.contains(&IPFS_PRIVATE.magic));
    assert!(super::pqc_seal::DOMAINS
        .iter()
        .all(|d| d.hkdf_info != IPFS_PRIVATE.hkdf_info));
}

/// A keyring whose reads of an absent key are slow, so two first-use adds overlap the way two
/// storage_add calls on the blocking pool can on a fresh install.
#[derive(Default)]
struct SlowFirstReadKeyring(MemKeyring);
impl Keyring for SlowFirstReadKeyring {
    fn get(&self, a: &str) -> Result<Option<Vec<u8>>, CustodyError> {
        let v = self.0.get(a)?;
        if v.is_none() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        Ok(v)
    }
    fn set(&self, a: &str, s: &[u8]) -> Result<(), CustodyError> {
        self.0.set(a, s)
    }
    fn delete(&self, a: &str) -> Result<(), CustodyError> {
        self.0.delete(a)
    }
}

/// Review follow-up (red first): concurrent first-use adds must agree on ONE key, or files sealed
/// under the overwritten key never open again.
#[test]
fn concurrent_first_use_adds_mint_one_key_and_every_object_opens() {
    let kr = std::sync::Arc::new(SlowFirstReadKeyring::default());
    let handles: Vec<_> = (0..4u8)
        .map(|i| {
            let kr = kr.clone();
            std::thread::spawn(move || seal_object(&*kr, &[i; 64]).expect("seal"))
        })
        .collect();
    let sealed: Vec<Vec<u8>> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    for (i, s) in sealed.iter().enumerate() {
        let plain = open_object(&*kr, s)
            .expect("every object opens with the key that stayed in the keyring")
            .expect("sealed");
        assert_eq!(&plain[..], &[i as u8; 64][..]);
    }
}

// ---- #1633 review (REVIEWER-T, lead decision): the seal is a per-call choice ----
// Files (no argument, or private = true) is sealed unless the env override is exactly 0; a group
// share passes private = false so the other members can read the CID.

#[test]
fn an_add_without_the_argument_is_sealed() {
    assert!(
        seal_for_add(None, None),
        "the Files path with no argument is sealed"
    );
    assert!(
        seal_for_add(None, Some("")),
        "an empty override keeps it sealed"
    );
    assert!(seal_for_add(None, Some("1")));
}

#[test]
fn a_private_add_is_sealed_unless_the_override_is_0() {
    assert!(seal_for_add(Some(true), None));
    assert!(seal_for_add(Some(true), Some("yes")));
    assert!(
        !seal_for_add(Some(true), Some("0")),
        "the env override still applies"
    );
    assert!(!seal_for_add(None, Some("0")));
}

#[test]
fn a_group_share_add_is_never_sealed() {
    for env in [None, Some("1"), Some("0"), Some("")] {
        assert!(!seal_for_add(Some(false), env), "{env:?}");
    }
}

#[test]
fn storage_add_takes_the_choice_and_decides_through_seal_for_add() {
    let src = include_str!("../../storage.rs");
    let at = src.find("pub async fn storage_add(").expect("storage_add");
    let sig = &src[at..at + src[at..].find('{').expect("body")];
    assert!(
        sig.contains("private: Option<bool>"),
        "storage_add takes private: Option<bool>"
    );
    let at = src
        .find("pub fn storage_add_sync(")
        .expect("storage_add_sync");
    let body = &src[at..at + 1600.min(src.len() - at)];
    let compact: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    assert!(
        compact.contains("seal_for_add(private,"),
        "storage_add_sync decides via seal_for_add"
    );
    assert!(
        !body.contains("default off"),
        "the stale default-off comment is gone"
    );
}
