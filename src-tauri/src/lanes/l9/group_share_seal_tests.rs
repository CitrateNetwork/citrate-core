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

/// A group id: 32 bytes as 64 hex characters.
const GROUP: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const GROUP_TWO: &str = "2222222222222222222222222222222222222222222222222222222222222222";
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
        let got = open_share(sk, GROUP, &s.object, Carrier::Sealed(&s.manifest[..])).unwrap();
        assert_eq!(opened(got), FILE);
    }
}

#[test]
fn a_non_member_is_refused() {
    let (_, a) = member(1);
    let (outsider, _) = member(9);
    let s = seal_for_members(GROUP, FILE, &[a]).unwrap();
    assert_eq!(
        open_share(
            &outsider,
            GROUP,
            &s.object,
            Carrier::Sealed(&s.manifest[..])
        )
        .err(),
        Some(ShareRefusal::NotARecipient)
    );
}

#[test]
fn a_member_added_later_gets_a_wrap_from_a_member_who_can_open() {
    let (a_sk, a) = member(1);
    let (late_sk, late) = member(5);
    let (outsider, _) = member(9);
    let s = seal_for_members(GROUP, FILE, std::slice::from_ref(&a)).unwrap();
    assert!(open_share(&late_sk, GROUP, &s.object, Carrier::Sealed(&s.manifest[..])).is_err());
    let m2 = add_recipient(
        &a_sk,
        GROUP,
        &s.object,
        &s.manifest,
        std::slice::from_ref(&a),
        &late,
    )
    .unwrap();
    // The object does not change; only the manifest grows.
    assert_eq!(
        opened(open_share(&late_sk, GROUP, &s.object, Carrier::Sealed(&m2[..])).unwrap()),
        FILE
    );
    assert_eq!(
        opened(open_share(&a_sk, GROUP, &s.object, Carrier::Sealed(&m2[..])).unwrap()),
        FILE
    );
    assert_eq!(
        manifest_recipients(&m2).unwrap(),
        vec![recipient_id(&a), recipient_id(&late)]
    );
    // Adding the same member again changes nothing; a non-member cannot add anyone.
    let both = [a.clone(), late.clone()];
    assert_eq!(
        add_recipient(&a_sk, GROUP, &s.object, &m2, &both, &late).unwrap(),
        m2
    );
    assert_eq!(
        add_recipient(
            &outsider,
            GROUP,
            &s.object,
            &s.manifest,
            std::slice::from_ref(&a),
            &late
        )
        .err(),
        Some(ShareRefusal::NotARecipient)
    );
}

#[test]
fn a_version_1_clear_share_still_reads_as_it_is() {
    let (sk, _) = member(1);
    // Version 1 is today's share: the plain bytes under the CID, no manifest.
    assert!(!is_sealed(FILE));
    assert!(matches!(
        open_share(&sk, GROUP, FILE, Carrier::ClearV1).unwrap(),
        Opened::Plain
    ));
    // It reads as it is only because the caller said version 1. With a manifest the caller
    // says "sealed", and clear bytes are then an error, not the file.
    let (_, a) = member(1);
    let s = seal_for_members(GROUP, b"other", &[a]).unwrap();
    assert_eq!(
        open_share(&sk, GROUP, FILE, Carrier::Sealed(&s.manifest[..])).err(),
        Some(ShareRefusal::NotSealed)
    );
}

#[test]
fn the_next_write_moves_a_clear_share_to_version_2_and_never_back() {
    let (a_sk, a) = member(1);
    let (_, b) = member(2);
    let v2 = reseal_for_members(
        &a_sk,
        GROUP,
        FILE,
        Carrier::ClearV1,
        &[a.clone(), b.clone()],
    )
    .unwrap();
    assert!(is_sealed(&v2.object));
    assert_eq!(v2.object[8], OBJECT_V2);
    assert_eq!(
        opened(open_share(&a_sk, GROUP, &v2.object, Carrier::Sealed(&v2.manifest[..])).unwrap()),
        FILE
    );
    // Writing again stays version 2 (a fresh key each time): no write produces a clear share.
    let again = reseal_for_members(
        &a_sk,
        GROUP,
        &v2.object,
        Carrier::Sealed(&v2.manifest[..]),
        &[a, b],
    )
    .unwrap();
    assert!(is_sealed(&again.object));
    assert_ne!(again.object, v2.object);
    assert_eq!(
        opened(
            open_share(
                &a_sk,
                GROUP,
                &again.object,
                Carrier::Sealed(&again.manifest[..])
            )
            .unwrap()
        ),
        FILE
    );
}

#[test]
fn a_reseal_without_a_member_leaves_them_out_of_the_new_version() {
    let (a_sk, a) = member(1);
    let (b_sk, b) = member(2);
    let s = seal_for_members(GROUP, FILE, &[a.clone(), b]).unwrap();
    let next = reseal_for_members(
        &a_sk,
        GROUP,
        &s.object,
        Carrier::Sealed(&s.manifest[..]),
        &[a],
    )
    .unwrap();
    assert_eq!(
        open_share(
            &b_sk,
            GROUP,
            &next.object,
            Carrier::Sealed(&next.manifest[..])
        )
        .err(),
        Some(ShareRefusal::NotARecipient)
    );
    // The removed member's old wrap does not open the new object (a new object key).
    assert_eq!(
        open_share(&b_sk, GROUP, &next.object, Carrier::Sealed(&s.manifest[..])).err(),
        Some(ShareRefusal::WrongObject)
    );
    // What they already fetched still opens for them: stated, not hidden.
    assert_eq!(
        opened(open_share(&b_sk, GROUP, &s.object, Carrier::Sealed(&s.manifest[..])).unwrap()),
        FILE
    );
}

#[test]
fn a_sealed_object_without_its_manifest_or_with_another_groups_is_refused() {
    let (a_sk, a) = member(1);
    let s = seal_for_members(GROUP, FILE, std::slice::from_ref(&a)).unwrap();
    assert_eq!(
        open_share(&a_sk, GROUP, &s.object, Carrier::ClearV1).err(),
        Some(ShareRefusal::NoManifest)
    );
    let other = seal_for_members(GROUP, b"another file", std::slice::from_ref(&a)).unwrap();
    assert_eq!(
        open_share(
            &a_sk,
            GROUP,
            &s.object,
            Carrier::Sealed(&other.manifest[..])
        )
        .err(),
        Some(ShareRefusal::WrongObject)
    );
    // The same object and manifest presented under another group's name do not open.
    assert!(open_share(
        &a_sk,
        GROUP_TWO,
        &s.object,
        Carrier::Sealed(&s.manifest[..])
    )
    .is_err());
}

#[test]
fn any_changed_byte_is_refused() {
    let (a_sk, a) = member(1);
    let s = seal_for_members(GROUP, FILE, &[a]).unwrap();
    let mut object = s.object.clone();
    let last = object.len() - 1;
    object[last] ^= 1;
    assert!(open_share(&a_sk, GROUP, &object, Carrier::Sealed(&s.manifest[..])).is_err());
    for at in [9, 40, s.manifest.len() - 1] {
        let mut manifest = s.manifest.clone();
        manifest[at] ^= 1;
        assert!(
            open_share(&a_sk, GROUP, &s.object, Carrier::Sealed(&manifest[..])).is_err(),
            "manifest byte {at}"
        );
    }
    assert_eq!(
        open_share(&a_sk, GROUP, &s.object, Carrier::Sealed(&s.manifest[..20])).err(),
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
    assert!(
        own_public_key(&kr).unwrap().is_none(),
        "reading the public key never mints either"
    );
    assert!(kr.get(KEY_ACCOUNT).unwrap().is_none());
    let pk = mint_own_key(&kr).unwrap();
    assert_eq!(pk.len(), kem::PUBLIC_KEY_LEN);
    assert_eq!(mint_own_key(&kr).unwrap(), pk, "minted once");
    assert_eq!(own_public_key(&kr).unwrap(), Some(pk.clone()));
    let stored = kr.get(KEY_ACCOUNT).unwrap().unwrap();
    assert!(
        !contains(&pk, &stored[4..]),
        "the seed is not the public key"
    );
    let (_, other) = member(2);
    let s = seal_for_members(GROUP, FILE, &[other, pk]).unwrap();
    assert_eq!(
        opened(open_share_here(&kr, GROUP, &s.object, Carrier::Sealed(&s.manifest[..])).unwrap()),
        FILE
    );
    // A device with no share key is not a recipient of anything, and opening mints nothing.
    let fresh = MemKeyring::default();
    assert_eq!(
        open_share_here(&fresh, GROUP, &s.object, Carrier::Sealed(&s.manifest[..])).err(),
        Some(ShareRefusal::NotARecipient)
    );
    assert!(fresh.get(KEY_ACCOUNT).unwrap().is_none());
    // A clear (version 1) share needs no key at all.
    assert!(matches!(
        open_share_here(&fresh, GROUP, FILE, Carrier::ClearV1).unwrap(),
        Opened::Plain
    ));
}

#[test]
fn a_malformed_key_record_is_an_error_not_a_new_key() {
    let kr = MemKeyring::default();
    kr.set(KEY_ACCOUNT, b"nonsense").unwrap();
    assert_eq!(own_public_key(&kr).err(), Some(ShareRefusal::Keychain));
    assert_eq!(mint_own_key(&kr).err(), Some(ShareRefusal::Keychain));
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
        NotSealed,
        UnknownVersion,
        ListMismatch,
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
        open_share(
            &a_sk,
            GROUP_TWO,
            &s.object,
            Carrier::Sealed(&s.manifest[..])
        )
        .err(),
        Some(ShareRefusal::WrongGroup)
    );
}

// ---- Hardening (review of #1786). Red first: each of these failed before the change.

/// A key list split into its head (up to the entry count) and its entries.
fn entries_of(manifest: &[u8]) -> (usize, Vec<Vec<u8>>) {
    let glen = u16::from_be_bytes([manifest[9], manifest[10]]) as usize;
    let count_at = 11 + glen + 32;
    let n = u16::from_be_bytes([manifest[count_at], manifest[count_at + 1]]) as usize;
    let mut i = count_at + 2;
    let mut out = Vec::new();
    for _ in 0..n {
        let len = u32::from_be_bytes(manifest[i + 32..i + 36].try_into().unwrap()) as usize;
        out.push(manifest[i..i + 36 + len].to_vec());
        i += 36 + len;
    }
    (count_at, out)
}

#[test]
fn a_clear_object_next_to_a_key_list_is_refused() {
    let (a_sk, a) = member(1);
    let s = seal_for_members(GROUP, FILE, &[a]).unwrap();
    // A key list says "this share is sealed": bytes that are not that sealed object are an
    // error, never handed back as the file.
    assert!(open_share(
        &a_sk,
        GROUP,
        b"some other plain bytes",
        Carrier::Sealed(&s.manifest[..])
    )
    .is_err());
    assert!(open_share(&a_sk, GROUP, b"", Carrier::Sealed(&s.manifest[..])).is_err());
}

#[test]
fn an_object_of_another_version_is_refused_and_never_read_as_clear() {
    let (a_sk, a) = member(1);
    let s = seal_for_members(GROUP, FILE, &[a]).unwrap();
    for v in [0u8, 1, 3, 0xFF] {
        let mut other = s.object.clone();
        other[8] = v;
        assert!(
            open_share(&a_sk, GROUP, &other, Carrier::Sealed(&s.manifest[..])).is_err(),
            "version {v} with a key list"
        );
        assert!(
            open_share(&a_sk, GROUP, &other, Carrier::ClearV1).is_err(),
            "version {v} without one"
        );
    }
    // An unknown version is named as such, with or without a key list.
    let mut v3 = s.object.clone();
    v3[8] = 3;
    assert_eq!(
        open_share(&a_sk, GROUP, &v3, Carrier::Sealed(&s.manifest[..])).err(),
        Some(ShareRefusal::UnknownVersion)
    );
    assert_eq!(
        open_share(&a_sk, GROUP, &v3, Carrier::ClearV1).err(),
        Some(ShareRefusal::UnknownVersion)
    );
    assert_eq!(
        open_share_here(&MemKeyring::default(), GROUP, &v3, Carrier::ClearV1).err(),
        Some(ShareRefusal::UnknownVersion)
    );
}

#[test]
fn no_changed_or_cut_sealed_object_reads_as_clear() {
    let (a_sk, a) = member(1);
    let s = seal_for_members(GROUP, FILE, &[a]).unwrap();
    // Every single-bit change and every cut of the sealed object is an error.
    for at in 0..s.object.len() {
        for bit in 0..8 {
            let mut o = s.object.clone();
            o[at] ^= 1 << bit;
            assert!(
                open_share(&a_sk, GROUP, &o, Carrier::Sealed(&s.manifest[..])).is_err(),
                "byte {at} bit {bit}"
            );
        }
    }
    for cut in 0..s.object.len() {
        assert!(
            open_share(
                &a_sk,
                GROUP,
                &s.object[..cut],
                Carrier::Sealed(&s.manifest[..])
            )
            .is_err(),
            "cut at {cut}"
        );
    }
}

#[test]
fn a_key_list_with_an_entry_dropped_or_made_up_opens_for_nobody() {
    let (a_sk, a) = member(1);
    let (b_sk, b) = member(2);
    let s = seal_for_members(GROUP, FILE, &[a, b]).unwrap();
    let (count_at, entries) = entries_of(&s.manifest);
    // One entry dropped.
    let mut cut = s.manifest[..count_at].to_vec();
    cut.extend_from_slice(&1u16.to_be_bytes());
    cut.extend_from_slice(&entries[0]);
    assert!(open_share(&a_sk, GROUP, &s.object, Carrier::Sealed(&cut[..])).is_err());
    assert!(open_share(&b_sk, GROUP, &s.object, Carrier::Sealed(&cut[..])).is_err());
    // One entry made up.
    let mut padded = s.manifest[..count_at].to_vec();
    padded.extend_from_slice(&3u16.to_be_bytes());
    padded.extend_from_slice(&entries[0]);
    padded.extend_from_slice(&entries[1]);
    padded.extend_from_slice(&[0xEE; 32]);
    padded.extend_from_slice(&4u32.to_be_bytes());
    padded.extend_from_slice(&[1, 2, 3, 4]);
    assert!(open_share(&a_sk, GROUP, &s.object, Carrier::Sealed(&padded[..])).is_err());
    assert!(open_share(&b_sk, GROUP, &s.object, Carrier::Sealed(&padded[..])).is_err());
    // The entries in another order.
    let mut swapped = s.manifest[..count_at + 2].to_vec();
    swapped.extend_from_slice(&entries[1]);
    swapped.extend_from_slice(&entries[0]);
    assert!(open_share(&a_sk, GROUP, &s.object, Carrier::Sealed(&swapped[..])).is_err());
    // The key list as it was sealed still opens for both.
    assert_eq!(
        opened(open_share(&a_sk, GROUP, &s.object, Carrier::Sealed(&s.manifest[..])).unwrap()),
        FILE
    );
    assert_eq!(
        opened(open_share(&b_sk, GROUP, &s.object, Carrier::Sealed(&s.manifest[..])).unwrap()),
        FILE
    );
}

#[test]
fn the_group_id_has_one_canonical_form() {
    let (a_sk, a) = member(1);
    let lower = "ab".repeat(32);
    let upper = format!("0x{}", "AB".repeat(32));
    assert_eq!(canonical_group(&lower), canonical_group(&upper));
    assert_eq!(canonical_group(&lower), Ok([0xAB; GROUP_ID_LEN]));
    for bad in ["", "0x", "0xgroup-one", &lower[1..], &format!("{lower}00")] {
        assert_eq!(canonical_group(bad), Err(ShareRefusal::BadGroup), "{bad}");
        assert_eq!(
            seal_for_members(bad, FILE, std::slice::from_ref(&a)).err(),
            Some(ShareRefusal::BadGroup)
        );
    }
    let s = seal_for_members(&upper, FILE, &[a]).unwrap();
    // The same 32-byte group id opens whatever its case or prefix.
    assert_eq!(
        opened(open_share(&a_sk, &lower, &s.object, Carrier::Sealed(&s.manifest[..])).unwrap()),
        FILE
    );
    assert_eq!(
        opened(open_share(&a_sk, &upper, &s.object, Carrier::Sealed(&s.manifest[..])).unwrap()),
        FILE
    );
}

/// A sealed object and its key list built by hand around a chosen object key: the object
/// commits to `committed`, and each entry of `wraps` holds the key given for that member.
fn hand_built(committed: &[u8; 32], wraps: &[(&[u8], [u8; 32])]) -> (Vec<u8>, Vec<u8>) {
    use citrate_pqc::{envelope, sym};
    use hmac::{Hmac, Mac};
    use sha2::{Digest, Sha256};
    let group = canonical_group(GROUP).unwrap();
    let framed = |magic: &[u8; 8], version: u8| {
        let mut out = magic.to_vec();
        out.push(version);
        out.extend_from_slice(&(group.len() as u16).to_be_bytes());
        out.extend_from_slice(&group);
        out
    };
    let object_aad = framed(OBJECT_MAGIC, OBJECT_V2);
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(committed).unwrap();
    mac.update(b"citrate.core.group-share.commit.v1");
    mac.update(&object_aad);
    let commit = mac.finalize().into_bytes();
    let mut value_aad = object_aad.clone();
    value_aad.extend_from_slice(&commit);
    let mut object = OBJECT_MAGIC.to_vec();
    object.push(OBJECT_V2);
    object.extend_from_slice(&commit);
    let k = sym::SymKey::from_bytes(committed).unwrap();
    object.extend_from_slice(&sym::seal_value(&k, &value_aad, FILE).unwrap());
    let digest: [u8; 32] = Sha256::digest(&object).into();
    let ids: Vec<[u8; 32]> = wraps.iter().map(|(pk, _)| recipient_id(pk)).collect();
    let mut h = Sha256::new();
    h.update(b"citrate.core.group-share.recipients.v1");
    h.update((ids.len() as u16).to_be_bytes());
    for id in &ids {
        h.update(id);
    }
    let list: [u8; 32] = h.finalize().into();
    let mut manifest = framed(MANIFEST_MAGIC, MANIFEST_V1);
    manifest.extend_from_slice(&digest);
    manifest.extend_from_slice(&(ids.len() as u16).to_be_bytes());
    let domain = envelope::Domain {
        magic: *WRAP.magic,
        hkdf_info: WRAP.hkdf_info,
    };
    for ((pk, held), id) in wraps.iter().zip(&ids) {
        let mut aad = framed(MANIFEST_MAGIC, MANIFEST_V1);
        aad.extend_from_slice(&digest);
        aad.extend_from_slice(&list);
        aad.extend_from_slice(id);
        let pk = kem::HybridPublicKey::from_bytes(pk).unwrap();
        let ct = envelope::seal(&pk, &domain, &aad, held).unwrap();
        manifest.extend_from_slice(id);
        manifest.extend_from_slice(&(ct.len() as u32).to_be_bytes());
        manifest.extend_from_slice(&ct);
    }
    (object, manifest)
}

#[test]
fn one_object_and_key_list_open_to_one_file_for_every_member() {
    let (a_sk, a) = member(1);
    let (b_sk, b) = member(2);
    let (k1, k2) = ([0x11u8; 32], [0x22u8; 32]);
    // The hand-built form is the module's own format: with one key for everyone it opens.
    let (object, manifest) = hand_built(&k1, &[(&a[..], k1), (&b[..], k1)]);
    assert!(is_sealed(&object));
    for sk in [&a_sk, &b_sk] {
        assert_eq!(
            opened(open_share(sk, GROUP, &object, Carrier::Sealed(&manifest[..])).unwrap()),
            FILE
        );
    }
    // An object is tied to one key. A member whose entry holds any other key is refused, so
    // two members never open one object to two files.
    let (object, manifest) = hand_built(&k1, &[(&a[..], k1), (&b[..], k2)]);
    assert_eq!(
        opened(open_share(&a_sk, GROUP, &object, Carrier::Sealed(&manifest[..])).unwrap()),
        FILE
    );
    assert_eq!(
        open_share(&b_sk, GROUP, &object, Carrier::Sealed(&manifest[..])).err(),
        Some(ShareRefusal::DoesNotOpen)
    );
    assert_eq!(
        verified_recipients(&b_sk, GROUP, &object, &manifest).err(),
        Some(ShareRefusal::DoesNotOpen)
    );
    assert_eq!(
        add_recipient(
            &b_sk,
            GROUP,
            &object,
            &manifest,
            &[a.clone(), b.clone()],
            &member(3).1
        )
        .err(),
        Some(ShareRefusal::DoesNotOpen)
    );
    // The tie is part of the object: it sits in the bytes the key list's digest covers.
    let s = seal_for_members(GROUP, FILE, &[a]).unwrap();
    assert_eq!(
        s.object.len(),
        OBJECT_HEAD + citrate_pqc::sym::CPS1_MIN_LEN + FILE.len()
    );
    let again = seal_for_members(GROUP, FILE, &[b]).unwrap();
    assert_ne!(s.object[9..OBJECT_HEAD], again.object[9..OBJECT_HEAD]);
}

#[test]
fn the_recipient_list_is_given_only_after_this_devices_entry_opened_under_it() {
    let (a_sk, a) = member(1);
    let (_, b) = member(2);
    let (outsider, _) = member(9);
    let s = seal_for_members(GROUP, FILE, &[a.clone(), b.clone()]).unwrap();
    assert_eq!(
        verified_recipients(&a_sk, GROUP, &s.object, &s.manifest).unwrap(),
        vec![recipient_id(&a), recipient_id(&b)]
    );
    assert_eq!(
        verified_recipients(&outsider, GROUP, &s.object, &s.manifest).err(),
        Some(ShareRefusal::NotARecipient)
    );
    let (count_at, entries) = entries_of(&s.manifest);
    let mut cut = s.manifest[..count_at].to_vec();
    cut.extend_from_slice(&1u16.to_be_bytes());
    cut.extend_from_slice(&entries[0]);
    assert_eq!(
        verified_recipients(&a_sk, GROUP, &s.object, &cut).err(),
        Some(ShareRefusal::DoesNotOpen)
    );
}

#[test]
fn adding_a_member_needs_the_keys_of_exactly_the_current_recipients() {
    let (a_sk, a) = member(1);
    let (b_sk, b) = member(2);
    let (late_sk, late) = member(5);
    let (_, other) = member(7);
    let s = seal_for_members(GROUP, FILE, &[a.clone(), b.clone()]).unwrap();
    for wrong in [
        vec![],
        vec![a.clone()],
        vec![a.clone(), other.clone()],
        vec![a.clone(), b.clone(), other.clone()],
    ] {
        assert_eq!(
            add_recipient(&a_sk, GROUP, &s.object, &s.manifest, &wrong, &late).err(),
            Some(ShareRefusal::ListMismatch)
        );
    }
    // Any order of the right keys; the manifest keeps its order and every member still opens.
    let m2 = add_recipient(
        &a_sk,
        GROUP,
        &s.object,
        &s.manifest,
        &[b.clone(), a.clone()],
        &late,
    )
    .unwrap();
    assert_eq!(
        verified_recipients(&late_sk, GROUP, &s.object, &m2).unwrap(),
        vec![recipient_id(&a), recipient_id(&b), recipient_id(&late)]
    );
    for sk in [&a_sk, &b_sk, &late_sk] {
        assert_eq!(
            opened(open_share(sk, GROUP, &s.object, Carrier::Sealed(&m2[..])).unwrap()),
            FILE
        );
    }
    // An entry of the earlier list does not open under the new list, and the reverse.
    let (count_at, old) = entries_of(&s.manifest);
    let (_, new) = entries_of(&m2);
    let mut mixed = m2[..count_at + 2].to_vec();
    mixed.extend_from_slice(&old[0]);
    mixed.extend_from_slice(&new[1]);
    mixed.extend_from_slice(&new[2]);
    assert_eq!(
        open_share(&a_sk, GROUP, &s.object, Carrier::Sealed(&mixed[..])).err(),
        Some(ShareRefusal::DoesNotOpen)
    );
}

#[test]
fn a_clear_read_happens_only_when_the_caller_expects_version_1() {
    let (a_sk, a) = member(1);
    let kr = MemKeyring::default();
    assert!(matches!(
        open_share(&a_sk, GROUP, FILE, Carrier::ClearV1).unwrap(),
        Opened::Plain
    ));
    // Bytes that start as a sealed object are never handed back as a file.
    let s = seal_for_members(GROUP, FILE, std::slice::from_ref(&a)).unwrap();
    let mut clash = OBJECT_MAGIC.to_vec();
    clash.push(OBJECT_V2);
    clash.extend_from_slice(b"a clear file");
    for o in [&s.object[..], &clash[..], &OBJECT_MAGIC[..]] {
        assert_eq!(
            open_share(&a_sk, GROUP, o, Carrier::ClearV1).err(),
            Some(ShareRefusal::NoManifest)
        );
        assert_eq!(
            open_share_here(&kr, GROUP, o, Carrier::ClearV1).err(),
            Some(ShareRefusal::NoManifest)
        );
    }
    // With a key list, short or clear bytes are an error whatever they are.
    for o in [
        &b""[..],
        &OBJECT_MAGIC[..],
        &s.object[..9],
        &s.object[..OBJECT_HEAD],
    ] {
        assert!(open_share(&a_sk, GROUP, o, Carrier::Sealed(&s.manifest[..])).is_err());
    }
    // The next write of a share the caller holds as sealed never treats clear bytes as the file.
    assert_eq!(
        reseal_for_members(&a_sk, GROUP, FILE, Carrier::Sealed(&s.manifest[..]), &[a]).err(),
        Some(ShareRefusal::NotSealed)
    );
    assert!(
        kr.get(KEY_ACCOUNT).unwrap().is_none(),
        "no read minted a key"
    );
}

#[test]
fn the_share_key_is_erased_and_a_later_mint_is_a_new_key() {
    let kr = MemKeyring::default();
    erase_own_key(&kr).unwrap();
    let pk = mint_own_key(&kr).unwrap();
    let s = seal_for_members(GROUP, FILE, std::slice::from_ref(&pk)).unwrap();
    erase_own_key(&kr).unwrap();
    assert!(kr.get(KEY_ACCOUNT).unwrap().is_none());
    assert!(own_public_key(&kr).unwrap().is_none());
    assert!(own_secret_key(&kr).unwrap().is_none());
    assert_eq!(
        open_share_here(&kr, GROUP, &s.object, Carrier::Sealed(&s.manifest[..])).err(),
        Some(ShareRefusal::NotARecipient)
    );
    assert_ne!(mint_own_key(&kr).unwrap(), pk);
    // A malformed record is removed too, and a keychain that keeps the record is an error.
    kr.set(KEY_ACCOUNT, b"nonsense").unwrap();
    erase_own_key(&kr).unwrap();
    assert!(kr.get(KEY_ACCOUNT).unwrap().is_none());
    struct Sticky(MemKeyring);
    impl Keyring for Sticky {
        fn get(&self, a: &str) -> Result<Option<Vec<u8>>, CustodyError> {
            self.0.get(a)
        }
        fn set(&self, a: &str, s: &[u8]) -> Result<(), CustodyError> {
            self.0.set(a, s)
        }
        fn delete(&self, _: &str) -> Result<(), CustodyError> {
            Ok(())
        }
    }
    let sticky = Sticky(MemKeyring::default());
    mint_own_key(&sticky).unwrap();
    assert_eq!(erase_own_key(&sticky).err(), Some(ShareRefusal::Keychain));
}
