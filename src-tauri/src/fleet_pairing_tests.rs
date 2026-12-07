// HUP-S8.2 — fleet pairing tokens: signature, expiry, single use, link + QR encoding.
// Written red-first (module body absent, so these failed to compile), then brought green.

use super::*;

const NOW: u64 = 1_790_000_000;

fn issuer() -> PairIssuer {
    PairIssuer::from_seed([7u8; 32])
}

fn hints() -> Vec<String> {
    vec![
        "192.168.1.20:41234".to_string(),
        "100.64.0.9:41234".to_string(),
    ]
}

fn issue(iss: &mut PairIssuer) -> (PairClaim, String) {
    iss.issue("Studio", Some("T2"), hints(), NOW).unwrap()
}

// ---- signature ------------------------------------------------------------------------------

#[test]
fn issued_link_verifies_offline_against_the_embedded_issuer_key() {
    let mut iss = issuer();
    let (claim, link) = issue(&mut iss);
    assert!(link.starts_with(LINK_PREFIX));
    let got = verify_link(&link, NOW + 1).unwrap();
    assert_eq!(got, claim);
    assert_eq!(got.issuer_pub, iss.public_hex());
    assert_eq!(got.issuer_label, "Studio");
    assert_eq!(got.issuer_tier.as_deref(), Some("T2"));
    assert_eq!(got.hints, hints());
    assert_eq!(got.expires_at, NOW + PAIR_TTL_SECS);
}

#[test]
fn a_tampered_claim_fails_the_signature() {
    let mut iss = issuer();
    let (_claim, link) = issue(&mut iss);
    let (json, _c, sig) = decode_link(&link).unwrap();
    // Re-point the hints at another host without re-signing.
    let forged = String::from_utf8(json)
        .unwrap()
        .replace("192.168.1.20", "10.66.66.66");
    let forged_link = encode_link(forged.as_bytes(), &sig);
    assert_eq!(verify_link(&forged_link, NOW), Err(PairError::BadSignature));
    assert_eq!(iss.redeem(&forged_link, NOW), Err(PairError::BadSignature));
}

#[test]
fn a_link_signed_by_another_key_is_refused_by_the_issuer() {
    let mut mine = issuer();
    let mut other = PairIssuer::from_seed([9u8; 32]);
    let _ = issue(&mut mine);
    let (_c, foreign) = issue(&mut other);
    // Offline it is self-consistent (it IS validly signed by its own embedded key)...
    assert!(verify_link(&foreign, NOW).is_ok());
    // ...but the issuer only honours tokens it signed itself.
    assert_eq!(mine.redeem(&foreign, NOW), Err(PairError::UnknownToken));
}

#[test]
fn swapping_in_another_issuer_key_breaks_the_signature() {
    let mut a = issuer();
    let b = PairIssuer::from_seed([9u8; 32]);
    let (_c, link) = issue(&mut a);
    let (json, _c, sig) = decode_link(&link).unwrap();
    let swapped = String::from_utf8(json)
        .unwrap()
        .replace(&a.public_hex(), &b.public_hex());
    let swapped_link = encode_link(swapped.as_bytes(), &sig);
    assert_eq!(
        verify_link(&swapped_link, NOW),
        Err(PairError::BadSignature)
    );
}

#[test]
fn malformed_links_are_rejected_without_panicking() {
    for bad in [
        "",
        "https://example.com/pair?c=a&s=b",
        "citrate://pair?",
        "citrate://pair?c=!!!&s=???",
        "citrate://pair?c=e30&s=AAAA",
        "citrate://join?c=e30&s=AAAA",
    ] {
        assert_eq!(verify_link(bad, NOW), Err(PairError::Malformed), "{bad}");
    }
    let long = format!("{LINK_PREFIX}c={}&s=x", "A".repeat(MAX_LINK_LEN));
    assert_eq!(verify_link(&long, NOW), Err(PairError::Malformed));
}

#[test]
fn the_signature_is_domain_separated() {
    // A bare ed25519 signature over the claim JSON (no domain prefix) must not verify.
    use ed25519_dalek::Signer;
    let mut iss = issuer();
    let (_c, link) = issue(&mut iss);
    let (json, _c, _sig) = decode_link(&link).unwrap();
    let raw = ed25519_dalek::SigningKey::from_bytes(&[7u8; 32]).sign(&json);
    let undomained = encode_link(&json, &raw.to_bytes());
    assert_eq!(verify_link(&undomained, NOW), Err(PairError::BadSignature));
}

// ---- expiry ---------------------------------------------------------------------------------

#[test]
fn a_link_expires_after_its_ttl() {
    let mut iss = issuer();
    let (_c, link) = issue(&mut iss);
    assert!(verify_link(&link, NOW + PAIR_TTL_SECS - 1).is_ok());
    assert_eq!(
        verify_link(&link, NOW + PAIR_TTL_SECS),
        Err(PairError::Expired)
    );
    assert_eq!(
        iss.redeem(&link, NOW + PAIR_TTL_SECS),
        Err(PairError::Expired)
    );
}

#[test]
fn an_expired_token_cannot_be_redeemed_later_either() {
    let mut iss = issuer();
    let (_c, link) = issue(&mut iss);
    assert_eq!(
        iss.redeem(&link, NOW + PAIR_TTL_SECS + 5),
        Err(PairError::Expired)
    );
    assert_eq!(iss.redeem(&link, NOW + 1), Err(PairError::UnknownToken));
}

#[test]
fn a_link_from_the_future_is_refused() {
    let mut iss = issuer();
    let (_c, link) = issue(&mut iss);
    assert_eq!(
        verify_link(&link, NOW - CLOCK_SKEW_SECS - 1),
        Err(PairError::NotYetValid)
    );
    assert!(verify_link(&link, NOW - CLOCK_SKEW_SECS).is_ok());
}

#[test]
fn a_signed_claim_with_an_overlong_lifetime_is_refused() {
    // Even a validly signed claim may not ask for more than the maximum lifetime.
    use ed25519_dalek::Signer;
    let sk = ed25519_dalek::SigningKey::from_bytes(&[3u8; 32]);
    let claim = PairClaim {
        v: CLAIM_VERSION,
        nonce: "00112233445566778899aabbccddeeff".into(),
        k: "ab".repeat(32),
        issuer_pub: hex::encode(sk.verifying_key().to_bytes()),
        issuer_label: "x".into(),
        issuer_tier: None,
        issued_at: NOW,
        expires_at: NOW + PAIR_TTL_SECS + 1,
        hints: vec![],
    };
    let json = serde_json::to_vec(&claim).unwrap();
    let sig = sk.sign(&signing_bytes(&json));
    let link = encode_link(&json, &sig.to_bytes());
    assert_eq!(verify_link(&link, NOW), Err(PairError::Malformed));
}

// ---- single use -----------------------------------------------------------------------------

#[test]
fn a_token_redeems_exactly_once() {
    let mut iss = issuer();
    let (claim, link) = issue(&mut iss);
    assert_eq!(iss.outstanding(NOW), 1);
    assert_eq!(iss.redeem(&link, NOW + 3), Ok(claim));
    assert_eq!(iss.redeem(&link, NOW + 4), Err(PairError::AlreadyUsed));
    assert_eq!(iss.outstanding(NOW + 4), 0);
}

#[test]
fn each_issue_mints_a_fresh_nonce() {
    let mut iss = issuer();
    let (a, la) = issue(&mut iss);
    let (b, lb) = issue(&mut iss);
    assert_ne!(a.nonce, b.nonce);
    assert_eq!(a.nonce.len(), 32);
    assert_ne!(la, lb);
    assert_eq!(iss.outstanding(NOW), 2);
    // Redeeming one leaves the other usable.
    assert!(iss.redeem(&la, NOW).is_ok());
    assert!(iss.redeem(&lb, NOW).is_ok());
}

#[test]
fn outstanding_tokens_are_capped() {
    let mut iss = issuer();
    for _ in 0..MAX_OUTSTANDING {
        issue(&mut iss);
    }
    assert_eq!(
        iss.issue("Studio", None, vec![], NOW).map(|_| ()),
        Err(PairError::TooManyOutstanding)
    );
    // Once they lapse, issuing works again.
    assert!(iss
        .issue("Studio", None, vec![], NOW + PAIR_TTL_SECS)
        .is_ok());
}

#[test]
fn issue_validates_label_and_hints() {
    let mut iss = issuer();
    assert_eq!(
        iss.issue(&"x".repeat(MAX_LABEL_LEN + 1), None, vec![], NOW)
            .map(|_| ()),
        Err(PairError::Malformed)
    );
    let many: Vec<String> = (0..MAX_HINTS + 1)
        .map(|i| format!("10.0.0.{i}:1"))
        .collect();
    assert_eq!(
        iss.issue("a", None, many, NOW).map(|_| ()),
        Err(PairError::Malformed)
    );
    assert_eq!(
        iss.issue("a", None, vec!["not an address".into()], NOW)
            .map(|_| ()),
        Err(PairError::Malformed)
    );
}

#[test]
fn the_issuer_key_is_not_derivable_from_the_link() {
    // The link carries the public key and a signature only; no secret-named field.
    let mut iss = issuer();
    let (_c, link) = issue(&mut iss);
    let (json, _c, _s) = decode_link(&link).unwrap();
    let text = String::from_utf8(json).unwrap();
    assert!(!text.contains(&hex::encode([7u8; 32])));
    for f in ["secret", "seed", "priv"] {
        assert!(!text.contains(f), "{f}");
    }
}

// ---- QR -------------------------------------------------------------------------------------

#[test]
fn the_link_encodes_to_a_square_qr_matrix() {
    let mut iss = issuer();
    let (_c, link) = issue(&mut iss);
    let qr = qr_matrix(&link).unwrap();
    assert_eq!(qr.rows.len(), qr.size);
    assert!(qr.rows.iter().all(|r| r.len() == qr.size));
    assert!(qr
        .rows
        .iter()
        .all(|r| r.chars().all(|c| c == '0' || c == '1')));
    // A version-1 QR is 21 modules; a signed link is far bigger than that.
    assert!(qr.size > 21);
    // Finder pattern: the top-left 7 modules of row 0 are dark.
    assert_eq!(&qr.rows[0][..7], "1111111");
    // Deterministic for the same input.
    assert_eq!(qr_matrix(&link).unwrap(), qr);
}

// ---- L7-WP02: persistent pairing key + single-use ledger ------------------------------------
// Written red-first: `from_keyring`, the ledger and `Unavailable` were absent.

use crate::custody::CustodyError;
use std::path::PathBuf;
use std::sync::Mutex as StdMutex;

#[derive(Default)]
struct MemKeyring {
    store: StdMutex<HashMap<String, Vec<u8>>>,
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
        Ok(())
    }
}

/// A fresh directory for one test, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("cpair-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        TempDir(d)
    }
    fn ledger(&self) -> PathBuf {
        self.0.join(LEDGER_FILE)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_pairing_key_is_the_same_after_restart() {
    let d = TempDir::new("same-key");
    let kr = MemKeyring::default();
    let first = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    let second = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    assert_eq!(first.public_hex(), second.public_hex());
    assert!(first.persistent() && second.persistent());
    // A different keychain is a different machine.
    let other = PairIssuer::from_keyring(&MemKeyring::default(), &d.ledger()).unwrap();
    assert_ne!(other.public_hex(), first.public_hex());
}

#[test]
fn the_pairing_key_never_touches_disk_outside_the_keyring() {
    let d = TempDir::new("no-key-on-disk");
    let kr = MemKeyring::default();
    let mut iss = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    let (_c, link) = issue(&mut iss);
    iss.redeem(&link, NOW + 1).unwrap();
    let _ = issue(&mut iss);
    let seed = kr
        .get(PAIRING_KEY_ACCOUNT)
        .unwrap()
        .expect("seed in the keychain");
    assert_eq!(seed.len(), 32);
    let seed_hex = hex::encode(&seed);
    for entry in std::fs::read_dir(&d.0).unwrap() {
        let bytes = std::fs::read(entry.unwrap().path()).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains(&seed_hex), "seed hex on disk");
        assert!(
            !bytes.windows(32).any(|w| w == seed.as_slice()),
            "seed bytes on disk"
        );
    }
    // Only nonces and times are in the ledger.
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(d.ledger()).unwrap()).unwrap();
    let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(keys, ["outstanding", "used", "v"]);
}

#[cfg(unix)]
#[test]
fn the_ledger_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let d = TempDir::new("owner-only");
    let mut iss = PairIssuer::from_keyring(&MemKeyring::default(), &d.ledger()).unwrap();
    let _ = issue(&mut iss);
    let mode = std::fs::metadata(d.ledger()).unwrap().permissions().mode();
    assert_eq!(mode & 0o077, 0, "{mode:o}");
}

#[test]
fn a_redeemed_token_stays_used_after_restart() {
    let d = TempDir::new("used-after-restart");
    let kr = MemKeyring::default();
    let mut iss = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    let (_c, link) = issue(&mut iss);
    assert!(iss.redeem(&link, NOW + 1).is_ok());
    drop(iss);
    let mut again = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    assert_eq!(again.redeem(&link, NOW + 2), Err(PairError::AlreadyUsed));
    drop(again);
    // And after another restart.
    let mut third = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    assert_eq!(third.redeem(&link, NOW + 3), Err(PairError::AlreadyUsed));
}

#[test]
fn an_outstanding_token_survives_restart_and_redeems_once() {
    let d = TempDir::new("outstanding-survives");
    let kr = MemKeyring::default();
    let mut iss = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    let (claim, link) = issue(&mut iss);
    drop(iss);
    let mut after = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    assert_eq!(after.outstanding(NOW + 1), 1);
    assert_eq!(after.redeem(&link, NOW + 1).unwrap(), claim);
    assert_eq!(after.redeem(&link, NOW + 2), Err(PairError::AlreadyUsed));
}

#[test]
fn a_corrupt_ledger_fails_closed() {
    let d = TempDir::new("corrupt");
    let kr = MemKeyring::default();
    let mut iss = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    let (_c, open) = issue(&mut iss);
    drop(iss);
    std::fs::write(d.ledger(), b"{not json").unwrap();
    let mut after = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    // Every earlier link is unknown, and the unreadable file is left as it is until a write.
    assert_eq!(after.redeem(&open, NOW + 1), Err(PairError::UnknownToken));
    assert_eq!(std::fs::read(d.ledger()).unwrap(), b"{not json");
    // Issuing still works, and that write replaces the unreadable file with a good one.
    let (_c, fresh) = issue(&mut after);
    assert!(after.redeem(&fresh, NOW + 1).is_ok());
    drop(after);
    let mut third = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    assert_eq!(third.redeem(&fresh, NOW + 2), Err(PairError::AlreadyUsed));
    // An oversized ledger is unreadable too.
    std::fs::write(d.ledger(), vec![b' '; 64 * 1024 + 1]).unwrap();
    let mut big = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    assert_eq!(big.outstanding(NOW), 0);
    assert_eq!(big.redeem(&fresh, NOW + 2), Err(PairError::UnknownToken));
}

#[test]
fn ledger_entries_expire_and_are_pruned() {
    let d = TempDir::new("prune");
    let kr = MemKeyring::default();
    let mut iss = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    let (old_used, used_link) = issue(&mut iss);
    let (old_open, _open_link) = issue(&mut iss);
    iss.redeem(&used_link, NOW + 1).unwrap();
    // After both have expired, the next write drops them.
    let later = NOW + PAIR_TTL_SECS + 1;
    let (fresh, _l) = iss.issue("Studio", Some("T2"), hints(), later).unwrap();
    let text = String::from_utf8(std::fs::read(d.ledger()).unwrap()).unwrap();
    assert!(!text.contains(&old_used.nonce), "{text}");
    assert!(!text.contains(&old_open.nonce), "{text}");
    assert!(text.contains(&fresh.nonce), "{text}");
}

/// The comms key's keychain account (owned by `comms.rs`, private there): the wallet-derived
/// CONNECT-S5 key. Named here only to seed one keychain with all three keys.
const COMMS_ACCOUNT_FOR_TEST: &str = "comms-member-key-v2";

/// The 32-byte x coordinate of a secp256k1 key's public point, for a byte-level comparison with
/// the 32-byte ed25519 pairing public key.
fn secp_pub_x(seed: &[u8]) -> Vec<u8> {
    let sk = k256::ecdsa::SigningKey::from_slice(seed).unwrap();
    let point = sk.verifying_key().to_encoded_point(true);
    point.as_bytes()[1..].to_vec()
}

#[test]
fn the_pairing_key_is_not_the_device_key_or_comms_key() {
    assert_eq!(PAIRING_KEY_ACCOUNT, "fleet-pairing-key-v1");
    assert_ne!(PAIRING_KEY_ACCOUNT, crate::device_link::DEVICE_KEY_ACCOUNT);
    assert_ne!(PAIRING_KEY_ACCOUNT, COMMS_ACCOUNT_FOR_TEST);
    let d = TempDir::new("own-account");
    let kr = MemKeyring::default();
    // One keychain holding the device key (minted the way the app mints it) and a comms key.
    let device_hex =
        crate::device_link::load_or_mint_device_seed(&kr, crate::device_link::mint_device_seed)
            .unwrap();
    let device_seed = hex::decode(device_hex.as_str()).unwrap();
    // Test-only copy out of the Zeroizing wrapper.
    let comms_seed: [u8; 32] = *crate::device_link::mint_device_seed();
    kr.set(COMMS_ACCOUNT_FOR_TEST, &comms_seed).unwrap();
    let iss = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    let store = kr.store.lock().unwrap();
    // Minting the pairing key wrote only its own account and left the other two as they were.
    let mut accounts: Vec<&str> = store.keys().map(String::as_str).collect();
    accounts.sort();
    let mut want = [
        COMMS_ACCOUNT_FOR_TEST,
        crate::device_link::DEVICE_KEY_ACCOUNT,
        PAIRING_KEY_ACCOUNT,
    ];
    want.sort();
    assert_eq!(accounts, want);
    assert_eq!(store[crate::device_link::DEVICE_KEY_ACCOUNT], device_seed);
    assert_eq!(store[COMMS_ACCOUNT_FOR_TEST], comms_seed.to_vec());
    // The pairing public key is ed25519 over its own stored seed.
    let seed: [u8; 32] = store[PAIRING_KEY_ACCOUNT].as_slice().try_into().unwrap();
    assert_eq!(PairIssuer::from_seed(seed).public_hex(), iss.public_hex());
    // Different secret material from both other keys.
    assert_ne!(seed.as_slice(), device_seed.as_slice());
    assert_ne!(seed, comms_seed);
    // And a different public key: not either key's secp256k1 public x coordinate, and not the
    // ed25519 key either seed would give if it were reused as a pairing seed.
    let pairing_pub = hex::decode(iss.public_hex()).unwrap();
    assert_ne!(pairing_pub, secp_pub_x(&device_seed));
    assert_ne!(pairing_pub, secp_pub_x(&comms_seed));
    let device_as_pairing: [u8; 32] = device_seed.as_slice().try_into().unwrap();
    assert_ne!(PairIssuer::from_seed(device_as_pairing).public_hex(), iss.public_hex());
    assert_ne!(PairIssuer::from_seed(comms_seed).public_hex(), iss.public_hex());
}

#[test]
fn a_keychain_fallback_names_the_error_and_never_the_key() {
    let d = TempDir::new("fallback-warning");
    // An unreachable keychain: the warning names the keychain error.
    let (iss, warn) = crate::fleet::pairing_issuer(&DeadKeyring, &d.ledger());
    assert!(!iss.persistent());
    let w = warn.expect("a fallback is reported");
    assert!(w.contains("keyring unavailable"), "{w}");
    assert!(w.contains("this run"), "says the key is temporary: {w}");
    // A stored value of the wrong length: named, and its bytes never appear in the warning.
    let kr = MemKeyring::default();
    let stored = [0xA7u8; 16];
    kr.set(PAIRING_KEY_ACCOUNT, &stored).unwrap();
    let (iss, warn) = crate::fleet::pairing_issuer(&kr, &d.ledger());
    assert!(!iss.persistent());
    let w = warn.expect("a fallback is reported");
    assert!(w.contains("not 32 bytes"), "{w}");
    assert!(!w.to_lowercase().contains(&hex::encode(stored)), "{w}");
    assert!(!w.contains(&iss.public_hex()), "{w}");
    // A working keychain: no warning.
    let (iss, warn) = crate::fleet::pairing_issuer(&MemKeyring::default(), &d.ledger());
    assert!(iss.persistent());
    assert!(warn.is_none());
}

#[test]
fn an_issue_that_cannot_be_recorded_is_reported() {
    let d = TempDir::new("issue-unrecorded");
    let kr = MemKeyring::default();
    let mut iss = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    let _ = issue(&mut iss);
    assert_eq!(iss.last_issue_unrecorded(), None);
    // The ledger path is blocked: the link is still made (it works in this run), and reported.
    std::fs::remove_file(d.ledger()).unwrap();
    std::fs::create_dir_all(d.ledger().join("block")).unwrap();
    let (_c, link) = issue(&mut iss);
    assert!(iss.last_issue_unrecorded().is_some());
    // Once the ledger can be written again, the next link clears the report.
    std::fs::remove_dir_all(d.ledger()).unwrap();
    let _ = issue(&mut iss);
    assert_eq!(iss.last_issue_unrecorded(), None);
    // The unrecorded link redeems once in this run.
    assert!(iss.redeem(&link, NOW + 1).is_ok());
    // An in-memory issuer has no ledger, so nothing is unrecorded (ephemeralKey says it instead).
    let mut mem = issuer();
    let _ = issue(&mut mem);
    assert_eq!(mem.last_issue_unrecorded(), None);
}

#[test]
fn the_ledger_is_capped_on_write() {
    let d = TempDir::new("ledger-cap");
    let kr = MemKeyring::default();
    let mut iss = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    let mut links = Vec::new();
    // Many more redeems inside one link lifetime than the cap.
    for i in 0..(MAX_USED as u64 + 40) {
        let (_c, link) = iss.issue("Studio", Some("T2"), hints(), NOW + i).unwrap();
        iss.redeem(&link, NOW + i).unwrap();
        links.push(link);
    }
    let (_c, open) = iss.issue("Studio", Some("T2"), hints(), NOW + 300).unwrap();
    let len = std::fs::metadata(d.ledger()).unwrap().len();
    assert!(len <= MAX_LEDGER_BYTES, "{len}");
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(d.ledger()).unwrap()).unwrap();
    assert!(v["used"].as_object().unwrap().len() <= MAX_USED);
    // The capped file still reads back after a restart: the newest used link stays used, the
    // open link redeems, and a used link dropped by the cap is still refused (unknown).
    drop(iss);
    let mut after = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    let newest = links.last().unwrap();
    assert_eq!(after.redeem(newest, NOW + 301), Err(PairError::AlreadyUsed));
    assert_eq!(after.redeem(&links[0], NOW + 301), Err(PairError::UnknownToken));
    assert!(after.redeem(&open, NOW + 301).is_ok());
}

#[test]
fn a_same_user_ledger_edit_can_reopen_a_used_link_only_until_it_expires() {
    // Documented limit (module docs, "Same-user tampering"): the ledger is owner-only but not
    // authenticated, so a program running as the same OS user can move a used nonce back to
    // outstanding. That reopens that one link, and only for the rest of its 10 minutes.
    let d = TempDir::new("same-user-edit");
    let kr = MemKeyring::default();
    let mut iss = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    let (claim, link) = issue(&mut iss);
    iss.redeem(&link, NOW + 1).unwrap();
    drop(iss);
    let mut outstanding = serde_json::Map::new();
    outstanding.insert(claim.nonce.clone(), claim.expires_at.into());
    let edited = serde_json::json!({ "v": 1, "outstanding": outstanding, "used": {} });
    std::fs::write(d.ledger(), serde_json::to_vec(&edited).unwrap()).unwrap();
    let mut reopened = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    assert!(reopened.redeem(&link, NOW + 2).is_ok());
    drop(reopened);
    std::fs::write(d.ledger(), serde_json::to_vec(&edited).unwrap()).unwrap();
    let mut late = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    assert_eq!(late.redeem(&link, claim.expires_at), Err(PairError::Expired));
}

#[test]
fn a_keychain_failure_is_an_error_not_a_silent_key() {
    let d = TempDir::new("dead-keychain");
    assert!(PairIssuer::from_keyring(&DeadKeyring, &d.ledger()).is_err());
    // A stored value of the wrong length is refused, never replaced.
    let kr = MemKeyring::default();
    kr.set(PAIRING_KEY_ACCOUNT, &[1u8; 16]).unwrap();
    assert!(PairIssuer::from_keyring(&kr, &d.ledger()).is_err());
    assert_eq!(kr.get(PAIRING_KEY_ACCOUNT).unwrap().unwrap(), vec![1u8; 16]);
    // The in-memory fallback says it is not persistent.
    assert!(!PairIssuer::new_random().persistent());
    assert!(!crate::fleet::pairing_issuer(&DeadKeyring, &d.ledger()).0.persistent());
    assert!(crate::fleet::pairing_issuer(&MemKeyring::default(), &d.ledger()).0.persistent());
}

#[test]
fn a_redeem_that_cannot_be_recorded_is_refused_and_the_token_stays_open() {
    let d = TempDir::new("unwritable");
    let kr = MemKeyring::default();
    let mut iss = PairIssuer::from_keyring(&kr, &d.ledger()).unwrap();
    let (claim, link) = issue(&mut iss);
    // Make the ledger path unwritable: a directory with content sits where the file goes.
    std::fs::remove_file(d.ledger()).unwrap();
    std::fs::create_dir_all(d.ledger().join("block")).unwrap();
    assert_eq!(iss.redeem(&link, NOW + 1), Err(PairError::Unavailable));
    assert_eq!(iss.outstanding(NOW + 1), 1, "the token is still open");
    // Once the ledger can be written again, the same link redeems once.
    std::fs::remove_dir_all(d.ledger()).unwrap();
    assert_eq!(iss.redeem(&link, NOW + 2).unwrap(), claim);
    assert_eq!(iss.redeem(&link, NOW + 3), Err(PairError::AlreadyUsed));
    assert!(!PairError::Unavailable.message().is_empty());
}

#[test]
fn an_edited_ledger_cannot_hold_pairing_shut() {
    let d = TempDir::new("edited-dos");
    let kr = MemKeyring::default();
    // Far-future entries (no real link lives that long) are dropped on load.
    let mut outstanding = serde_json::Map::new();
    for i in 0..MAX_OUTSTANDING {
        outstanding.insert(format!("{i:032x}"), u64::MAX.into());
    }
    let mut used = serde_json::Map::new();
    used.insert(format!("{:032x}", 99), u64::MAX.into());
    let edited = serde_json::json!({ "v": 1, "outstanding": outstanding, "used": used });
    std::fs::write(d.ledger(), serde_json::to_vec(&edited).unwrap()).unwrap();
    let mut iss = PairIssuer::from_keyring_at(&kr, &d.ledger(), NOW).unwrap();
    assert_eq!(iss.outstanding(NOW), 0);
    assert!(iss.issue("Studio", Some("T2"), hints(), NOW).is_ok());
    // More outstanding links than an issuer ever holds: the ledger is treated as unreadable.
    let mut outstanding = serde_json::Map::new();
    for i in 0..(MAX_OUTSTANDING + 1) {
        outstanding.insert(format!("{i:032x}"), (NOW + 10).into());
    }
    let edited = serde_json::json!({ "v": 1, "outstanding": outstanding, "used": {} });
    std::fs::write(d.ledger(), serde_json::to_vec(&edited).unwrap()).unwrap();
    let mut iss = PairIssuer::from_keyring_at(&kr, &d.ledger(), NOW).unwrap();
    assert_eq!(iss.outstanding(NOW), 0);
    assert!(iss.issue("Studio", Some("T2"), hints(), NOW).is_ok());
    // Nonces that are not 32 hex characters (padding meant to push writes over the size cap) are
    // dropped on load.
    let mut outstanding = serde_json::Map::new();
    outstanding.insert("x".repeat(4096), (NOW + 10).into());
    let edited = serde_json::json!({ "v": 1, "outstanding": outstanding, "used": {} });
    std::fs::write(d.ledger(), serde_json::to_vec(&edited).unwrap()).unwrap();
    let mut iss = PairIssuer::from_keyring_at(&kr, &d.ledger(), NOW).unwrap();
    assert_eq!(iss.outstanding(NOW), 0);
    // A real ledger (expiries within a link's lifetime) loads as written.
    let (claim, link) = issue(&mut iss);
    drop(iss);
    let mut again = PairIssuer::from_keyring_at(&kr, &d.ledger(), NOW + 1).unwrap();
    assert_eq!(again.redeem(&link, NOW + 1).unwrap(), claim);
}

// ---- L7-WP05b: an open link in the ledger is seen without the pairing key ----------------------

#[test]
fn the_ledger_says_whether_a_link_is_open_without_the_key() {
    let d = std::env::temp_dir().join(format!("fleet-ledger-open-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let ledger = d.join(LEDGER_FILE);
    let _ = std::fs::remove_file(&ledger);
    assert!(!ledger_has_open_link(&ledger, NOW), "no ledger, no open link");
    let open = serde_json::json!({ "v": 1, "outstanding": { "00112233445566778899aabbccddeeff": NOW + 60 }, "used": {} });
    std::fs::write(&ledger, open.to_string()).unwrap();
    assert!(ledger_has_open_link(&ledger, NOW));
    assert!(!ledger_has_open_link(&ledger, NOW + 60), "expired at its expiry time");
    let used_only = serde_json::json!({ "v": 1, "outstanding": {}, "used": { "00112233445566778899aabbccddeeff": NOW + 60 } });
    std::fs::write(&ledger, used_only.to_string()).unwrap();
    assert!(!ledger_has_open_link(&ledger, NOW));
    std::fs::write(&ledger, b"not json").unwrap();
    assert!(!ledger_has_open_link(&ledger, NOW));
}

// ---- L7-WP12: transcript signature and retiring a link sent in the clear -----------------------

#[test]
fn a_transcript_signature_verifies_only_for_that_key_and_transcript() {
    let iss = issuer();
    let t = [3u8; 32];
    let sig = iss.sign_transcript(&t);
    assert!(verify_transcript(&iss.public_hex(), &sig, &t));
    assert!(!verify_transcript(&iss.public_hex(), &sig, &[4u8; 32]));
    let other = PairIssuer::from_seed([8u8; 32]);
    assert!(!verify_transcript(&other.public_hex(), &sig, &t));
    assert!(!verify_transcript(&iss.public_hex(), &sig[..63], &t));
    assert!(!verify_transcript("zz", &sig, &t));
}

#[test]
fn transcript_and_reply_signatures_are_domain_separated() {
    let iss = issuer();
    let t = [3u8; 32];
    // A reply proof over the same 32 bytes is not a transcript signature, and the other way.
    let reply_sig = hex::decode(iss.sign_reply(&t)).unwrap();
    assert!(!verify_transcript(&iss.public_hex(), &reply_sig, &t));
    let t_sig = hex::encode(iss.sign_transcript(&t));
    assert!(!verify_reply(&iss.public_hex(), &t_sig, &t));
}

#[test]
fn a_link_sent_in_the_clear_is_retired_once_and_only_if_ours() {
    let mut iss = issuer();
    let (_c, link) = issue(&mut iss);
    let mut other = PairIssuer::from_seed([8u8; 32]);
    let (_c2, foreign) = issue(&mut other);
    assert!(!iss.retire(&foreign, NOW), "another issuer's link changes nothing");
    assert!(!iss.retire("citrate://pair?junk", NOW));
    assert_eq!(iss.outstanding(NOW), 1);
    assert!(iss.retire(&link, NOW));
    assert_eq!(iss.outstanding(NOW), 0);
    assert!(!iss.retire(&link, NOW), "already closed");
    assert_eq!(iss.redeem(&link, NOW), Err(PairError::AlreadyUsed));
    assert!(!PairError::UpdateRequired.message().is_empty());
}

#[test]
fn a_link_carries_a_32_byte_secret_the_issuer_derives_again() {
    let mut iss = issuer();
    let (claim, link) = issue(&mut iss);
    assert_eq!(claim.v, CLAIM_VERSION);
    assert_eq!(claim.k.len(), 64);
    assert_eq!(hex::decode(&claim.k).unwrap(), iss.link_secret(&claim.nonce).to_vec());
    // The same key derives it again (after a restart too); another key or nonce does not.
    assert_eq!(
        issuer().link_secret(&claim.nonce)[..],
        iss.link_secret(&claim.nonce)[..]
    );
    assert_ne!(
        PairIssuer::from_seed([8u8; 32]).link_secret(&claim.nonce)[..],
        iss.link_secret(&claim.nonce)[..]
    );
    let (other, _) = issue(&mut iss);
    assert_ne!(other.k, claim.k);
    assert_eq!(verify_link(&link, NOW).unwrap().k, claim.k);
}

#[test]
fn a_link_without_a_valid_secret_is_refused() {
    use ed25519_dalek::Signer;
    let sk = ed25519_dalek::SigningKey::from_bytes(&[3u8; 32]);
    let good = serde_json::json!({
        "v": CLAIM_VERSION, "nonce": "00112233445566778899aabbccddeeff", "k": "ab".repeat(32),
        "issuerPub": hex::encode(sk.verifying_key().to_bytes()), "issuerLabel": "x",
        "issuerTier": null, "issuedAt": NOW, "expiresAt": NOW + 60, "hints": [],
    });
    let link_of = |v: &serde_json::Value| {
        let json = serde_json::to_vec(v).unwrap();
        encode_link(&json, &sk.sign(&signing_bytes(&json)).to_bytes())
    };
    assert!(verify_link(&link_of(&good), NOW).is_ok());
    let mut v1 = good.clone();
    v1.as_object_mut().unwrap().remove("k");
    v1["v"] = serde_json::json!(1);
    assert_eq!(verify_link(&link_of(&v1), NOW), Err(PairError::Malformed), "a v1 link");
    for bad in ["ab".repeat(31), "zz".repeat(32), String::new()] {
        let mut b = good.clone();
        b["k"] = serde_json::json!(bad);
        assert_eq!(verify_link(&link_of(&b), NOW), Err(PairError::Malformed), "k = {bad:?}");
    }
}

#[test]
fn only_an_open_link_gets_a_pairing_session() {
    let mut iss = issuer();
    let (claim, link) = issue(&mut iss);
    assert_eq!(iss.check_open(&claim.nonce, NOW), Ok(()));
    assert_eq!(iss.check_open(&claim.nonce, claim.expires_at), Err(PairError::Expired));
    assert_eq!(
        iss.check_open("ffeeddccbbaa99887766554433221100", NOW),
        Err(PairError::UnknownToken)
    );
    iss.redeem(&link, NOW).unwrap();
    assert_eq!(iss.check_open(&claim.nonce, NOW), Err(PairError::AlreadyUsed));
}
