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

#[test]
fn the_flag_is_on_only_for_1() {
    assert!(seal_private_from(Some("1")));
    assert!(seal_private_from(Some(" 1 ")));
    for v in [None, Some(""), Some("0"), Some("true"), Some("yes")] {
        assert!(!seal_private_from(v), "{v:?}");
    }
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
