//! L9-WP14: the one sealed-domain implementation (`lanes::l9::pqc_seal`). Version 1 files
//! (ML-KEM-768) still open; new writes are version 2 (CPE-1, X-Wing); both are bound to their
//! domain, file name, generation and version byte. Pure: no keyring, no disk.
use super::pqc_seal::*;
use citrate_pqc::envelope;

const DOM_A: SealDomain = SealDomain {
    magic: b"CITRTSA\0",
    hkdf_info: b"citrate.core.test-a.kek.v1",
};
const DOM_B: SealDomain = SealDomain {
    magic: b"CITRTSB\0",
    hkdf_info: b"citrate.core.test-b.kek.v1",
};
/// Same magic as A, another label: the label alone must separate two domains.
const DOM_A_OTHER_LABEL: SealDomain = SealDomain {
    magic: b"CITRTSA\0",
    hkdf_info: b"citrate.core.test-a2.kek.v1",
};

const PT: &[u8] = b"pqc_seal: a message that must never be readable at rest";

fn one(gen: u32) -> KeySet {
    KeySet {
        cur: KeyGen::mint(gen),
        prev: None,
    }
}

#[test]
fn new_writes_are_cpe1() {
    let keys = one(7);
    let b = seal_version(&DOM_A, &keys.cur, "t-1", PT, V2).expect("seal");
    assert_eq!(&b[..8], DOM_A.magic);
    assert_eq!(b[8], V2);
    if std::env::var(WRITE_V1_ENV).is_err() {
        assert_eq!(
            seal_in(&DOM_A, &keys.cur, "t-1", PT).expect("seal")[8],
            V2,
            "version 2 by default"
        );
    }
    assert_eq!(&b[9..13], &7u32.to_be_bytes());
    let body = &b[HEADER_LEN..];
    assert_eq!(&body[..4], b"CPE1");
    assert_eq!(
        &body[8..16],
        DOM_A.magic,
        "CPE-1 domain magic is the store's magic"
    );
    assert_eq!(body.len(), envelope::MIN_LEN + PT.len());
    assert!(
        !b.windows(PT.len()).any(|w| w == PT),
        "no plaintext in the file"
    );
    assert_eq!(
        open_in(&DOM_A, &keys, "t-1", &b).as_deref().map(|v| &v[..]),
        Some(PT)
    );
    assert_eq!(file_gen_in(&DOM_A, &b), Some(7));
}

#[test]
fn v1_files_still_open() {
    let keys = one(1);
    let b = seal_version(&DOM_A, &keys.cur, "t-1", PT, V1).expect("seal v1");
    assert_eq!(b[8], V1);
    let mut i = HEADER_LEN;
    assert_eq!(
        take_part(&b, &mut i).map(<[u8]>::len),
        Some(1088),
        "ML-KEM-768 ciphertext"
    );
    assert_eq!(
        open_in(&DOM_A, &keys, "t-1", &b).as_deref().map(|v| &v[..]),
        Some(PT)
    );
    assert_eq!(file_gen_in(&DOM_A, &b), Some(1));
}

#[test]
fn both_versions_open_under_the_previous_key_during_an_erase() {
    let old = one(1);
    let v1 = seal_version(&DOM_A, &old.cur, "t-1", PT, V1).expect("v1");
    let v2 = seal_version(&DOM_A, &old.cur, "t-1", PT, V2).expect("v2");
    let rotating = KeySet {
        cur: KeyGen::mint(2),
        prev: KeySet::decode(&old.encode()).map(|k| k.cur).ok(),
    };
    for (what, b) in [("v1", &v1), ("v2", &v2)] {
        assert!(
            open_in(&DOM_A, &rotating, "t-1", b).is_some(),
            "{what} under prev"
        );
    }
    let done = one(2);
    for (what, b) in [("v1", &v1), ("v2", &v2)] {
        assert!(
            open_in(&DOM_A, &done, "t-1", b).is_none(),
            "{what}: old key gone"
        );
    }
}

#[test]
fn the_x_wing_key_follows_the_keyring_record() {
    // A record decoded from its bytes opens what the original key sealed: the X-Wing key is
    // derived from the stored seed, nothing else is needed.
    let keys = one(3);
    let b = seal_in(&DOM_A, &keys.cur, "t-1", PT).expect("seal");
    let again = KeySet::decode(&keys.encode()).expect("decode");
    assert!(open_in(&DOM_A, &again, "t-1", &b).is_some());
    assert_eq!(keys.encode().len(), KEY_ONE_LEN, "record size unchanged");
    // Another seed with the same generation number does not open it.
    assert!(open_in(&DOM_A, &one(3), "t-1", &b).is_none());
}

#[test]
fn domain_separation_between_modules() {
    let keys = one(1);
    for v in [V1, V2] {
        let b = seal_version(&DOM_A, &keys.cur, "t-1", PT, v).expect("seal");
        assert!(
            open_in(&DOM_B, &keys, "t-1", &b).is_none(),
            "v{v}: other magic"
        );
        assert_eq!(file_gen_in(&DOM_B, &b), None, "v{v}: not a B file");
        // Same magic, other HKDF label: the header matches, the KEK does not.
        assert_eq!(file_gen_in(&DOM_A_OTHER_LABEL, &b), Some(1));
        assert!(
            open_in(&DOM_A_OTHER_LABEL, &keys, "t-1", &b).is_none(),
            "v{v}: other label"
        );
    }
}

#[test]
fn bound_to_the_file_name_and_the_generation() {
    let keys = one(5);
    for v in [V1, V2] {
        let b = seal_version(&DOM_A, &keys.cur, "t-1", PT, v).expect("seal");
        assert!(
            open_in(&DOM_A, &keys, "t-2", &b).is_none(),
            "v{v}: other name"
        );
        let mut g = b.clone();
        g[12] ^= 1; // generation 5 -> 4: no such key
        assert!(
            open_in(&DOM_A, &keys, "t-1", &g).is_none(),
            "v{v}: other generation"
        );
    }
}

#[test]
fn the_version_byte_is_authenticated() {
    // A v2 file relabelled v1 (or the reverse) never opens: the version is in the AAD and the
    // bodies differ in shape.
    let keys = one(1);
    let v1 = seal_version(&DOM_A, &keys.cur, "t-1", PT, V1).expect("v1");
    let v2 = seal_version(&DOM_A, &keys.cur, "t-1", PT, V2).expect("v2");
    let mut a = v1.clone();
    a[8] = V2;
    let mut b = v2.clone();
    b[8] = V1;
    assert!(open_in(&DOM_A, &keys, "t-1", &a).is_none());
    assert!(open_in(&DOM_A, &keys, "t-1", &b).is_none());
    // An unknown version is not a file of the domain and is never sealed.
    let mut c = v2.clone();
    c[8] = 3;
    assert_eq!(file_gen_in(&DOM_A, &c), None);
    assert!(open_in(&DOM_A, &keys, "t-1", &c).is_none());
    assert!(seal_version(&DOM_A, &keys.cur, "t-1", PT, 3).is_err());
    assert!(seal_version(&DOM_A, &keys.cur, "t-1", PT, 0).is_err());
}

#[test]
fn any_changed_byte_does_not_open_v2() {
    let keys = one(1);
    let b = seal_version(&DOM_A, &keys.cur, "t-1", PT, V2).expect("seal");
    let len = b.len();
    let cpe = HEADER_LEN;
    // Header, CPE-1 identifier and algorithms, domain magic, X-Wing ciphertext, DEK nonce,
    // wrapped DEK, payload nonce, payload, tag.
    for at in [
        0,
        8,
        9,
        cpe,
        cpe + 5,
        cpe + 10,
        cpe + 16,
        cpe + 700,
        cpe + 1136,
        cpe + 1150,
        cpe + 1200,
        cpe + 1210,
        len - 17,
        len - 1,
    ] {
        let mut t = b.clone();
        t[at] ^= 0x01;
        assert!(open_in(&DOM_A, &keys, "t-1", &t).is_none(), "byte {at}");
    }
    for cut in [HEADER_LEN, HEADER_LEN + 100, len - 1] {
        assert!(
            open_in(&DOM_A, &keys, "t-1", &b[..cut]).is_none(),
            "cut {cut}"
        );
    }
    let mut longer = b.clone();
    longer.push(0);
    assert!(
        open_in(&DOM_A, &keys, "t-1", &longer).is_none(),
        "trailing byte"
    );
}

#[test]
fn empty_and_large_plaintexts_round_trip() {
    let keys = one(1);
    for pt in [Vec::new(), vec![0xa5u8; 1024 * 1024]] {
        let b = seal_in(&DOM_A, &keys.cur, "t-1", &pt).expect("seal");
        assert_eq!(
            open_in(&DOM_A, &keys, "t-1", &b).as_deref().map(|v| &v[..]),
            Some(&pt[..])
        );
    }
}

#[test]
fn two_seals_of_the_same_file_differ() {
    let keys = one(1);
    let a = seal_in(&DOM_A, &keys.cur, "t-1", PT).expect("a");
    let b = seal_in(&DOM_A, &keys.cur, "t-1", PT).expect("b");
    assert_ne!(a, b, "fresh KEM randomness, DEK and nonces per seal");
}

#[test]
fn rollback_switch_reads_only_an_exact_one() {
    assert!(write_v1_from(Some("1")));
    assert!(write_v1_from(Some(" 1\n")));
    for v in [
        None,
        Some(""),
        Some("0"),
        Some("true"),
        Some("yes"),
        Some("2"),
        Some("11"),
    ] {
        assert!(!write_v1_from(v), "{v:?}");
    }
    assert_eq!(WRITE_V1_ENV, "CITRATE_SEAL_WRITE_V1");
}

#[test]
fn domains_are_unique() {
    // citrate-pqc FORMATS.md: two domains must differ in both the magic and the label. Also no
    // collision with the other at-rest formats Core writes under a CITR magic.
    let other_formats: [&[u8; 8]; 6] = [
        b"CITRDPL\0",
        b"CITRBAK\0",
        b"CITRKEY\0",
        b"CITRGAT\0",
        b"CITRFLW\0",
        b"CITRGRH\0",
    ];
    for (i, a) in DOMAINS.iter().enumerate() {
        assert!(!a.hkdf_info.is_empty());
        assert!(!other_formats.contains(&a.magic), "{:?}", a.magic);
        for b in &DOMAINS[i + 1..] {
            assert_ne!(a.magic, b.magic);
            assert_ne!(a.hkdf_info, b.hkdf_info);
        }
    }
}
