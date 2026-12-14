//! L9-WP19a (#1634): group shares sealed to the members' hybrid keys. Red first: none of this
//! existed; a group share was added in the clear.
use super::group_share_seal::*;
use crate::custody::{CustodyError, Keyring};
use citrate_pqc::kem;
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

const GROUP: &str = "0xgroup-one";
const FILE: &[u8] = b"training notes for round 4 (members only)";

fn member(n: u8) -> (kem::HybridSecretKey, Vec<u8>) {
    let (sk, pk) = kem::from_seed(&[n; 32]);
    (sk, pk.as_bytes().to_vec())
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn opened(o: Opened) -> Vec<u8> {
    match o {
        Opened::Sealed(p) => p.to_vec(),
        Opened::Plain => panic!("expected a sealed share"),
    }
}

#[test]
fn a_share_is_sealed_to_every_member_and_holds_no_plaintext() {
    let (_, a) = member(1);
    let (_, b) = member(2);
    let (_, c) = member(3);
    let s = seal_for_members(GROUP, FILE, &[a.clone(), b.clone(), c.clone()]).unwrap();
    assert!(is_sealed(&s.object));
    assert_eq!(&s.object[..8], OBJECT_MAGIC);
    assert_eq!(s.object[8], OBJECT_V2);
    assert!(!contains(&s.object, FILE));
    assert!(!contains(&s.manifest, FILE));
    assert_eq!(&s.manifest[..8], MANIFEST_MAGIC);
    let ids = manifest_recipients(&s.manifest).unwrap();
    assert_eq!(
        ids,
        vec![recipient_id(&a), recipient_id(&b), recipient_id(&c)]
    );
}

#[test]
fn each_member_opens_the_share_with_their_own_key() {
    let members: Vec<_> = (1..=4).map(member).collect();
    let pks: Vec<Vec<u8>> = members.iter().map(|m| m.1.clone()).collect();
    let s = seal_for_members(GROUP, FILE, &pks).unwrap();
    for (sk, _) in &members {
        let got = open_share(sk, GROUP, &s.object, Some(&s.manifest[..])).unwrap();
        assert_eq!(opened(got), FILE);
    }
}

#[test]
fn a_non_member_is_refused() {
    let (_, a) = member(1);
    let (outsider, _) = member(9);
    let s = seal_for_members(GROUP, FILE, &[a]).unwrap();
    assert_eq!(
        open_share(&outsider, GROUP, &s.object, Some(&s.manifest[..])).err(),
        Some(ShareRefusal::NotARecipient)
    );
}

#[test]
fn a_member_added_later_gets_a_wrap_from_a_member_who_can_open() {
    let (a_sk, a) = member(1);
    let (late_sk, late) = member(5);
    let (outsider, _) = member(9);
    let s = seal_for_members(GROUP, FILE, std::slice::from_ref(&a)).unwrap();
    assert!(open_share(&late_sk, GROUP, &s.object, Some(&s.manifest[..])).is_err());
    let m2 = add_recipient(&a_sk, GROUP, &s.object, &s.manifest, &late).unwrap();
    // The object does not change; only the manifest grows.
    assert_eq!(
        opened(open_share(&late_sk, GROUP, &s.object, Some(&m2[..])).unwrap()),
        FILE
    );
    assert_eq!(
        opened(open_share(&a_sk, GROUP, &s.object, Some(&m2[..])).unwrap()),
        FILE
    );
    assert_eq!(
        manifest_recipients(&m2).unwrap(),
        vec![recipient_id(&a), recipient_id(&late)]
    );
    // Adding the same member again changes nothing; a non-member cannot add anyone.
    assert_eq!(
        add_recipient(&a_sk, GROUP, &s.object, &m2, &late).unwrap(),
        m2
    );
    assert_eq!(
        add_recipient(&outsider, GROUP, &s.object, &s.manifest, &late).err(),
        Some(ShareRefusal::NotARecipient)
    );
}

#[test]
fn a_version_1_clear_share_still_reads_as_it_is() {
    let (sk, _) = member(1);
    // Version 1 is today's share: the plain bytes under the CID, no manifest.
    assert!(!is_sealed(FILE));
    assert!(matches!(
        open_share(&sk, GROUP, FILE, None).unwrap(),
        Opened::Plain
    ));
    // A manifest next to a plain object changes nothing: plain stays plain.
    let (_, a) = member(1);
    let s = seal_for_members(GROUP, b"other", &[a]).unwrap();
    assert!(matches!(
        open_share(&sk, GROUP, FILE, Some(&s.manifest[..])).unwrap(),
        Opened::Plain
    ));
}

#[test]
fn the_next_write_moves_a_clear_share_to_version_2_and_never_back() {
    let (a_sk, a) = member(1);
    let (_, b) = member(2);
    let v2 = reseal_for_members(&a_sk, GROUP, FILE, None, &[a.clone(), b.clone()]).unwrap();
    assert!(is_sealed(&v2.object));
    assert_eq!(v2.object[8], OBJECT_V2);
    assert_eq!(
        opened(open_share(&a_sk, GROUP, &v2.object, Some(&v2.manifest[..])).unwrap()),
        FILE
    );
    // Writing again stays version 2 (a fresh key each time): no write produces a clear share.
    let again =
        reseal_for_members(&a_sk, GROUP, &v2.object, Some(&v2.manifest[..]), &[a, b]).unwrap();
    assert!(is_sealed(&again.object));
    assert_ne!(again.object, v2.object);
    assert_eq!(
        opened(open_share(&a_sk, GROUP, &again.object, Some(&again.manifest[..])).unwrap()),
        FILE
    );
}

#[test]
fn a_reseal_without_a_member_leaves_them_out_of_the_new_version() {
    let (a_sk, a) = member(1);
    let (b_sk, b) = member(2);
    let s = seal_for_members(GROUP, FILE, &[a.clone(), b]).unwrap();
    let next = reseal_for_members(&a_sk, GROUP, &s.object, Some(&s.manifest[..]), &[a]).unwrap();
    assert_eq!(
        open_share(&b_sk, GROUP, &next.object, Some(&next.manifest[..])).err(),
        Some(ShareRefusal::NotARecipient)
    );
    // The removed member's old wrap does not open the new object (a new object key).
    assert_eq!(
        open_share(&b_sk, GROUP, &next.object, Some(&s.manifest[..])).err(),
        Some(ShareRefusal::WrongObject)
    );
    // What they already fetched still opens for them: stated, not hidden.
    assert_eq!(
        opened(open_share(&b_sk, GROUP, &s.object, Some(&s.manifest[..])).unwrap()),
        FILE
    );
}

#[test]
fn a_sealed_object_without_its_manifest_or_with_another_groups_is_refused() {
    let (a_sk, a) = member(1);
    let s = seal_for_members(GROUP, FILE, std::slice::from_ref(&a)).unwrap();
    assert_eq!(
        open_share(&a_sk, GROUP, &s.object, None).err(),
        Some(ShareRefusal::NoManifest)
    );
    let other = seal_for_members(GROUP, b"another file", std::slice::from_ref(&a)).unwrap();
    assert_eq!(
        open_share(&a_sk, GROUP, &s.object, Some(&other.manifest[..])).err(),
        Some(ShareRefusal::WrongObject)
    );
    // The same object and manifest presented under another group's name do not open.
    assert!(open_share(&a_sk, "0xgroup-two", &s.object, Some(&s.manifest[..])).is_err());
}

#[test]
fn any_changed_byte_is_refused() {
    let (a_sk, a) = member(1);
    let s = seal_for_members(GROUP, FILE, &[a]).unwrap();
    let mut object = s.object.clone();
    let last = object.len() - 1;
    object[last] ^= 1;
    assert!(open_share(&a_sk, GROUP, &object, Some(&s.manifest[..])).is_err());
    for at in [9, 40, s.manifest.len() - 1] {
        let mut manifest = s.manifest.clone();
        manifest[at] ^= 1;
        assert!(
            open_share(&a_sk, GROUP, &s.object, Some(&manifest[..])).is_err(),
            "manifest byte {at}"
        );
    }
    assert_eq!(
        open_share(&a_sk, GROUP, &s.object, Some(&s.manifest[..20])).err(),
        Some(ShareRefusal::Malformed)
    );
}

#[test]
fn bad_inputs_are_refused_before_anything_is_sealed() {
    let (_, a) = member(1);
    assert_eq!(
        seal_for_members(GROUP, FILE, &[]).err(),
        Some(ShareRefusal::NoRecipients)
    );
    assert_eq!(
        seal_for_members("", FILE, std::slice::from_ref(&a)).err(),
        Some(ShareRefusal::BadGroup)
    );
    assert_eq!(
        seal_for_members(GROUP, FILE, &[vec![7u8; 33]]).err(),
        Some(ShareRefusal::BadKey)
    );
    let many: Vec<Vec<u8>> = vec![a.clone(); MAX_RECIPIENTS + 1];
    // The same member listed many times is one recipient.
    let s = seal_for_members(GROUP, FILE, &many).unwrap();
    assert_eq!(manifest_recipients(&s.manifest).unwrap().len(), 1);
}

#[test]
fn the_wrap_domain_and_magics_are_this_stores_alone() {
    use super::ipfs_seal::IPFS_PRIVATE;
    use super::pqc_seal::DOMAINS;
    let mine: [&[u8; 8]; 3] = [OBJECT_MAGIC, MANIFEST_MAGIC, WRAP.magic];
    for (i, m) in mine.iter().enumerate() {
        for other in &mine[i + 1..] {
            assert_ne!(m, other);
        }
        assert_ne!(*m, IPFS_PRIVATE.magic);
        for d in DOMAINS {
            assert_ne!(*m, d.magic);
            assert_ne!(WRAP.hkdf_info, d.hkdf_info);
        }
    }
    assert_ne!(WRAP.hkdf_info, IPFS_PRIVATE.hkdf_info);
}

#[test]
fn this_devices_share_key_is_minted_once_and_opens_what_is_sealed_to_it() {
    let kr = MemKeyring::default();
    assert!(
        own_secret_key(&kr).unwrap().is_none(),
        "reading never mints"
    );
    let pk = own_public_key(&kr).unwrap();
    assert_eq!(pk.len(), kem::PUBLIC_KEY_LEN);
    assert_eq!(own_public_key(&kr).unwrap(), pk, "minted once");
    let stored = kr.get(KEY_ACCOUNT).unwrap().unwrap();
    assert!(
        !contains(&pk, &stored[4..]),
        "the seed is not the public key"
    );
    let (_, other) = member(2);
    let s = seal_for_members(GROUP, FILE, &[other, pk]).unwrap();
    assert_eq!(
        opened(open_share_here(&kr, GROUP, &s.object, Some(&s.manifest[..])).unwrap()),
        FILE
    );
    // A device with no share key is not a recipient of anything, and opening mints nothing.
    let fresh = MemKeyring::default();
    assert_eq!(
        open_share_here(&fresh, GROUP, &s.object, Some(&s.manifest[..])).err(),
        Some(ShareRefusal::NotARecipient)
    );
    assert!(fresh.get(KEY_ACCOUNT).unwrap().is_none());
    // A clear (version 1) share needs no key at all.
    assert!(matches!(
        open_share_here(&fresh, GROUP, FILE, None).unwrap(),
        Opened::Plain
    ));
}

#[test]
fn a_malformed_key_record_is_an_error_not_a_new_key() {
    let kr = MemKeyring::default();
    kr.set(KEY_ACCOUNT, b"nonsense").unwrap();
    assert_eq!(own_public_key(&kr).err(), Some(ShareRefusal::Keychain));
    assert_eq!(kr.get(KEY_ACCOUNT).unwrap().unwrap(), b"nonsense");
}

#[test]
fn every_refusal_has_a_plain_sentence() {
    use ShareRefusal::*;
    let all = [
        NoRecipients,
        TooManyRecipients,
        BadGroup,
        BadKey,
        NoManifest,
        Malformed,
        WrongGroup,
        WrongObject,
        NotARecipient,
        DoesNotOpen,
        Keychain,
        Seal,
    ];
    for (i, r) in all.iter().enumerate() {
        let m = r.message();
        assert!(m.len() > 10 && !m.contains('\u{2014}') && !m.ends_with('.'));
        for other in &all[i + 1..] {
            assert_ne!(m, other.message());
        }
    }
}

#[test]
fn the_same_share_under_another_groups_name_is_named_as_such() {
    let (a_sk, a) = member(1);
    let s = seal_for_members(GROUP, FILE, &[a]).unwrap();
    assert_eq!(
        open_share(&a_sk, "0xgroup-two", &s.object, Some(&s.manifest[..])).err(),
        Some(ShareRefusal::WrongGroup)
    );
}
