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
