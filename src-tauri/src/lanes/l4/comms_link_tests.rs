//! 0.6.0 L4-WP08a: the group identity link (AR-E5.3). Red first: written before `comms_link.rs`
//! and failing without it. Signatures come from real secp256k1 keys over the EIP-191 prehash, the
//! same form the wallet ceremony produces; the end-to-end test signs through a real ceremony and a
//! real (temp) custody vault.
use super::*;
use crate::custody::{CustodyError, CustodyVault, Keyring};
use std::collections::HashMap;
use std::sync::Mutex as StdMutex;

const MNEMONIC: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
/// The wallet that mnemonic derives (the canonical test wallet used across core's tests).
const MNEMONIC_WALLET: &str = "9858effd232b4033e47d90003d41ec34ecaeda94";
const PASS: &[u8] = b"correct horse battery staple";
const NOW: u64 = 1_796_000_000_000;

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

pub(super) fn tmp_dir(tag: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let p = std::env::temp_dir().join(format!(
        "citrate-comms-link-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&p);
    p
}

/// A test key from a one-byte seed (never 0), its canonical address.
pub(super) fn key(seed: u8) -> (k256::ecdsa::SigningKey, String) {
    let mut b = [0u8; 32];
    b[31] = seed;
    let sk = k256::ecdsa::SigningKey::from_slice(&b).unwrap();
    let addr = crate::comms::address_from_secret_hex(&hex::encode(b)).unwrap();
    (sk, addr)
}

/// EIP-191 sign `msg`, `0x` + r || s || v (v in {27, 28}), as the ceremony returns it.
pub(super) fn sign(sk: &k256::ecdsa::SigningKey, msg: &str) -> String {
    let digest = crate::wallet::eip191_prehash(msg.as_bytes());
    let (sig, rid) = sk.sign_prehash_recoverable(&digest).unwrap();
    let mut out = sig.to_bytes().to_vec();
    out.push(27 + rid.to_byte());
    format!("0x{}", hex::encode(out))
}

/// A link payload signed by `wallet_seed`'s key, naming `comms`, issued at `at`.
fn signed(wallet_seed: u8, comms: &str, chain: u64, at: u64) -> CommsLinkPayload {
    let (sk, wallet) = key(wallet_seed);
    let nonce = format!("{at}.{}", "ab".repeat(16));
    let stmt = link_statement(&wallet, comms, chain, &nonce);
    CommsLinkPayload {
        wallet: format!("0x{wallet}"),
        comms: format!("0x{comms}"),
        chain_id: chain,
        nonce,
        issued_at_ms: at,
        signature: sign(&sk, &stmt),
    }
}

#[test]
fn statement_names_all_fields_exactly() {
    let w = "9858effd232b4033e47d90003d41ec34ecaeda94";
    let c = "00000000000000000000000000000000000000c0";
    assert_eq!(
        link_statement(w, c, 40204, "1796000000000.abcd"),
        "Citrate group identity link\n\
         Wallet: 0x9858effd232b4033e47d90003d41ec34ecaeda94\n\
         Group identity: 0x00000000000000000000000000000000000000c0\n\
         Chain: 40204\n\
         Nonce: 1796000000000.abcd\n\
         \n\
         Signing lets your groups show your verified handles. It moves nothing and is shared only with your groups."
    );
    // Checksummed or 0x-prefixed input says the same thing: the statement is canonical.
    assert_eq!(
        link_statement(&format!("0x{}", w.to_uppercase()), c, 40204, "n"),
        link_statement(w, c, 40204, "n")
    );
}

#[test]
fn ingest_requires_sender_equals_comms_address() {
    let store = LinkStore::new(tmp_dir("sender"));
    let (_, comms) = key(2);
    let (_, other) = key(3);
    let p = signed(1, &comms, CHAIN_ID, NOW);
    assert_eq!(store.ingest(&other, &p, NOW), Ok(false));
    assert_eq!(store.wallet_for(&comms), None);
    // The sender may come with 0x and upper case: it is the same address.
    assert_eq!(
        store.ingest(&format!("0x{}", comms.to_uppercase()), &p, NOW),
        Ok(true)
    );
    assert_eq!(store.wallet_for(&comms), Some(key(1).1));
}

#[test]
fn ingest_requires_signature_recovers_wallet() {
    let store = LinkStore::new(tmp_dir("recover"));
    let (_, comms) = key(2);
    // Signed by key 9, claiming key 1's wallet.
    let mut p = signed(9, &comms, CHAIN_ID, NOW);
    p.wallet = format!("0x{}", key(1).1);
    assert_eq!(store.ingest(&comms, &p, NOW), Ok(false));
    // A signature that does not parse is a refusal, never an error the caller could retry blind.
    let mut q = signed(1, &comms, CHAIN_ID, NOW);
    q.signature = "0xzz".into();
    assert_eq!(store.ingest(&comms, &q, NOW), Ok(false));
    // A link naming another comms address than the one signed is refused too.
    let mut r = signed(1, &comms, CHAIN_ID, NOW);
    let (_, c4) = key(4);
    r.comms = format!("0x{c4}");
    assert_eq!(store.ingest(&c4, &r, NOW), Ok(false));
    assert_eq!(store.wallet_for(&comms), None);
    assert_eq!(store.wallet_for(&c4), None);
}

#[test]
fn ingest_rejects_wrong_chain_id() {
    let store = LinkStore::new(tmp_dir("chain"));
    let (_, comms) = key(2);
    // Honestly signed for another chain.
    let p = signed(1, &comms, 1, NOW);
    assert_eq!(store.ingest(&comms, &p, NOW), Ok(false));
    // Signed for 40204, then relabelled: the statement no longer matches the signature.
    let mut q = signed(1, &comms, CHAIN_ID, NOW);
    q.chain_id = 1;
    assert_eq!(store.ingest(&comms, &q, NOW), Ok(false));
    assert_eq!(store.wallet_for(&comms), None);
}

#[test]
fn ingest_rejects_replayed_older_nonce_for_same_comms() {
    let store = LinkStore::new(tmp_dir("replay"));
    let (_, comms) = key(2);
    let old = signed(1, &comms, CHAIN_ID, NOW - 60_000);
    let new = signed(5, &comms, CHAIN_ID, NOW);
    assert_eq!(store.ingest(&comms, &new, NOW), Ok(true));
    assert_eq!(store.ingest(&comms, &old, NOW), Ok(false));
    assert_eq!(store.wallet_for(&comms), Some(key(5).1));
    // The same payload again is accepted and changes nothing.
    assert_eq!(store.ingest(&comms, &new, NOW), Ok(true));
    assert_eq!(store.wallet_for(&comms), Some(key(5).1));
    // A newer link for the same comms address replaces the older one.
    let newer = signed(6, &comms, CHAIN_ID, NOW + 1);
    assert_eq!(store.ingest(&comms, &newer, NOW + 1), Ok(true));
    assert_eq!(store.wallet_for(&comms), Some(key(6).1));
}

#[test]
fn ingest_rejects_issue_time_not_bound_by_the_signed_nonce() {
    let store = LinkStore::new(tmp_dir("nonce"));
    let (_, comms) = key(2);
    // The issue time is read from the signed nonce; an unsigned field claiming a later time is
    // refused, so a replay cannot be made to look newer.
    let mut p = signed(1, &comms, CHAIN_ID, NOW - 60_000);
    p.issued_at_ms = NOW;
    assert_eq!(store.ingest(&comms, &p, NOW), Ok(false));
    // A nonce with no time, or junk, is refused.
    for bad in [
        "",
        "abc",
        ".ab",
        "12.",
        "-1.ab",
        "1796000000000.AB",
        "1796000000000.a b",
    ] {
        let (sk, wallet) = key(1);
        let stmt = link_statement(&wallet, &comms, CHAIN_ID, bad);
        let q = CommsLinkPayload {
            wallet: format!("0x{wallet}"),
            comms: format!("0x{comms}"),
            chain_id: CHAIN_ID,
            nonce: bad.into(),
            issued_at_ms: NOW,
            signature: sign(&sk, &stmt),
        };
        assert_eq!(store.ingest(&comms, &q, NOW), Ok(false), "nonce {bad:?}");
    }
}

#[test]
fn ingest_rejects_issue_time_beyond_the_future_bound() {
    let store = LinkStore::new(tmp_dir("future"));
    let (_, comms) = key(2);
    let far = signed(1, &comms, CHAIN_ID, NOW + FUTURE_BOUND_MS + 1);
    assert_eq!(store.ingest(&comms, &far, NOW), Ok(false));
    let near = signed(1, &comms, CHAIN_ID, NOW + FUTURE_BOUND_MS);
    assert_eq!(store.ingest(&comms, &near, NOW), Ok(true));
}

#[test]
fn oversized_fields_are_refused_before_any_crypto() {
    let store = LinkStore::new(tmp_dir("size"));
    let (_, comms) = key(2);
    let mut p = signed(1, &comms, CHAIN_ID, NOW);
    p.nonce = format!("{NOW}.{}", "a".repeat(MAX_NONCE_LEN));
    assert_eq!(store.ingest(&comms, &p, NOW), Ok(false));
    let mut q = signed(1, &comms, CHAIN_ID, NOW);
    q.signature = format!("0x{}", "1".repeat(200));
    assert_eq!(store.ingest(&comms, &q, NOW), Ok(false));
}

#[test]
fn peer_map_is_capped_and_drops_the_oldest_seen() {
    let store = LinkStore::with_cap(tmp_dir("cap"), 2);
    let (_, c2) = key(2);
    let (_, c3) = key(3);
    let (_, c4) = key(4);
    assert_eq!(
        store.ingest(&c2, &signed(1, &c2, CHAIN_ID, NOW), NOW),
        Ok(true)
    );
    assert_eq!(
        store.ingest(&c3, &signed(1, &c3, CHAIN_ID, NOW), NOW + 1),
        Ok(true)
    );
    assert_eq!(
        store.ingest(&c4, &signed(1, &c4, CHAIN_ID, NOW), NOW + 2),
        Ok(true)
    );
    assert_eq!(store.wallet_for(&c2), None);
    assert!(store.wallet_for(&c3).is_some());
    assert!(store.wallet_for(&c4).is_some());
}

#[test]
fn a_damaged_peer_file_fails_closed() {
    let dir = tmp_dir("damaged");
    let store = LinkStore::new(&dir);
    let (_, comms) = key(2);
    assert_eq!(
        store.ingest(&comms, &signed(1, &comms, CHAIN_ID, NOW), NOW),
        Ok(true)
    );
    std::fs::write(dir.join(PEERS_FILE), b"{not json").unwrap();
    // Nothing resolves from a file that does not parse, and ingest refuses to overwrite it.
    assert_eq!(store.wallet_for(&comms), None);
    assert!(store
        .ingest(&comms, &signed(1, &comms, CHAIN_ID, NOW), NOW)
        .is_err());
}

#[cfg(unix)]
#[test]
fn files_are_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tmp_dir("perms");
    let store = LinkStore::new(&dir);
    let (_, comms) = key(2);
    assert_eq!(
        store.ingest(&comms, &signed(1, &comms, CHAIN_ID, NOW), NOW),
        Ok(true)
    );
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join(PEERS_FILE)), 0o600);
}

/// A vault holding the canonical test wallet, so the ceremony really signs.
pub(super) fn vault() -> (CustodyVault, std::path::PathBuf) {
    let dir = tmp_dir("vault");
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("custody.enc");
    let v = CustodyVault::new(Box::new(MemKeyring::default()), p, 0);
    v.init(&mut PASS.to_vec()).unwrap();
    v.unlock(&mut PASS.to_vec()).unwrap();
    crate::wallet::import(&v, MNEMONIC).unwrap();
    (v, dir)
}

#[test]
fn approve_signs_the_statement_in_the_ceremony_and_export_returns_it() {
    let (v, _vdir) = vault();
    let ceremony = crate::ceremony::SignatureCeremony::new();
    let pending = PendingLinks::default();
    let store = LinkStore::new(tmp_dir("own"));
    let (_, comms) = key(2);
    let wallet = crate::wallet::address(&v).unwrap().address;

    let view = request_link(&ceremony, &pending, &wallet, &comms, NOW).unwrap();
    // Requesting signs nothing and stores nothing.
    assert_eq!(view.chain_id, CHAIN_ID);
    assert_eq!(store.own(), Ok(None));

    let out = approve_link(&ceremony, &v, &pending, &store, &view.id, false).unwrap();
    assert_eq!(out.wallet, format!("0x{MNEMONIC_WALLET}"));
    assert_eq!(out.comms, format!("0x{comms}"));
    assert!(!out.anchored, "nothing anchors in WP08");

    // Export gives the payload only for this wallet and this comms identity.
    let p = store.export(MNEMONIC_WALLET, &comms).unwrap().unwrap();
    assert_eq!(p.chain_id, CHAIN_ID);
    assert_eq!(store.export(MNEMONIC_WALLET, &key(3).1), Ok(None));
    assert_eq!(store.export(&key(3).1, &comms), Ok(None));

    // A peer accepts exactly that payload from that sender.
    let peer = LinkStore::new(tmp_dir("peer"));
    assert_eq!(peer.ingest(&comms, &p, NOW), Ok(true));
    assert_eq!(peer.wallet_for(&comms).as_deref(), Some(MNEMONIC_WALLET));

    // The ceremony id is single use: a second approve signs nothing.
    assert!(approve_link(&ceremony, &v, &pending, &store, &view.id, false).is_err());
}

#[test]
fn a_rejected_or_unknown_ceremony_stores_nothing() {
    let (v, _vdir) = vault();
    let ceremony = crate::ceremony::SignatureCeremony::new();
    let pending = PendingLinks::default();
    let store = LinkStore::new(tmp_dir("reject"));
    let (_, comms) = key(2);
    let wallet = crate::wallet::address(&v).unwrap().address;
    let view = request_link(&ceremony, &pending, &wallet, &comms, NOW).unwrap();
    ceremony.reject(&view.id).unwrap();
    assert!(approve_link(&ceremony, &v, &pending, &store, &view.id, false).is_err());
    assert!(approve_link(&ceremony, &v, &pending, &store, "999", false).is_err());
    assert_eq!(store.own(), Ok(None));
}

#[test]
fn a_locked_vault_signs_nothing() {
    let (v, _vdir) = vault();
    let ceremony = crate::ceremony::SignatureCeremony::new();
    let pending = PendingLinks::default();
    let store = LinkStore::new(tmp_dir("locked"));
    let (_, comms) = key(2);
    let wallet = crate::wallet::address(&v).unwrap().address;
    let view = request_link(&ceremony, &pending, &wallet, &comms, NOW).unwrap();
    v.lock();
    assert!(approve_link(&ceremony, &v, &pending, &store, &view.id, false).is_err());
    assert_eq!(store.own(), Ok(None));
}

#[test]
fn forget_own_link_stops_export() {
    let (v, _vdir) = vault();
    let ceremony = crate::ceremony::SignatureCeremony::new();
    let pending = PendingLinks::default();
    let store = LinkStore::new(tmp_dir("forget"));
    let (_, comms) = key(2);
    let wallet = crate::wallet::address(&v).unwrap().address;
    let view = request_link(&ceremony, &pending, &wallet, &comms, NOW).unwrap();
    approve_link(&ceremony, &v, &pending, &store, &view.id, false).unwrap();
    store.forget_own().unwrap();
    assert_eq!(store.export(MNEMONIC_WALLET, &comms), Ok(None));
    // Idempotent.
    store.forget_own().unwrap();
}

#[test]
fn pending_table_is_bounded() {
    let ceremony = crate::ceremony::SignatureCeremony::new();
    let pending = PendingLinks::default();
    let (_, comms) = key(2);
    for i in 0..(MAX_PENDING as u64 + 3) {
        request_link(&ceremony, &pending, MNEMONIC_WALLET, &comms, NOW + i).unwrap();
    }
    assert!(pending.len() <= MAX_PENDING);
}

#[test]
fn the_flag_is_on_unless_turned_off() {
    assert!(crate::lanes::l4::groups_history::flag_on(None));
    assert!(!crate::lanes::l4::groups_history::flag_on(Some("off")));
    assert_eq!(FLAG, "CITRATE_COMMS_LINK");
}

#[test]
fn concurrent_ingests_keep_every_link() {
    // Review B1: N group messages handled at once all land.
    let store = std::sync::Arc::new(LinkStore::new(tmp_dir("concurrent")));
    let seeds: Vec<u8> = (20..36).collect();
    let handles: Vec<_> = seeds
        .iter()
        .map(|&s| {
            let store = store.clone();
            std::thread::spawn(move || {
                let (_, comms) = key(s);
                store.ingest(&comms, &signed(1, &comms, CHAIN_ID, NOW), NOW)
            })
        })
        .collect();
    for h in handles {
        assert_eq!(h.join().unwrap(), Ok(true));
    }
    for s in seeds {
        assert_eq!(store.wallet_for(&key(s).1), Some(key(1).1), "seed {s}");
    }
}

#[test]
fn concurrent_older_and_newer_links_resolve_to_the_newer() {
    // Review B1/S2: whatever the order the two land in, the newest issue time wins.
    for round in 0..20u64 {
        let store = std::sync::Arc::new(LinkStore::new(tmp_dir("race")));
        let (_, comms) = key(2);
        let old = signed(5, &comms, CHAIN_ID, NOW - 1000 - round);
        let new = signed(6, &comms, CHAIN_ID, NOW);
        let (s1, s2) = (store.clone(), store.clone());
        let (c1, c2) = (comms.clone(), comms.clone());
        let a = std::thread::spawn(move || s1.ingest(&c1, &old, NOW));
        let b = std::thread::spawn(move || s2.ingest(&c2, &new, NOW));
        let _ = a.join().unwrap();
        assert_eq!(b.join().unwrap(), Ok(true));
        assert_eq!(store.wallet_for(&comms), Some(key(6).1), "round {round}");
    }
}

// ------------------------------------------------------------------ L4-WP08c (red first)
// Review N1 (citrate-security#213): the approval card previews 120 characters of a ~310-character
// statement, so the link UI shows the whole pending statement next to it. Review S4: the link files
// are erased on sign-out.

#[test]
fn the_pending_statement_is_the_whole_text_the_wallet_signs() {
    let (v, _vdir) = vault();
    let ceremony = crate::ceremony::SignatureCeremony::new();
    let pending = PendingLinks::default();
    let store = LinkStore::new(tmp_dir("stmt"));
    let (_, comms) = key(2);
    let wallet = crate::wallet::address(&v).unwrap().address;
    let view = request_link(&ceremony, &pending, &wallet, &comms, NOW).unwrap();

    let shown = pending
        .statement(&view.id)
        .expect("an open request has its statement");
    assert!(shown.starts_with("Citrate group identity link\n"));
    assert!(shown.contains(&format!("Wallet: 0x{MNEMONIC_WALLET}\n")));
    assert!(shown.contains(&format!("Group identity: 0x{comms}\n")));
    assert!(shown.contains("Chain: 40204\n"));
    assert!(shown.ends_with("It moves nothing and is shared only with your groups."));
    assert!(
        shown.len() > 120,
        "longer than the card's preview, which is why it is shown in full"
    );

    // What was shown is exactly what the wallet signed.
    approve_link(&ceremony, &v, &pending, &store, &view.id, false).unwrap();
    let p = store.own().unwrap().unwrap();
    let recovered = crate::wallet::recover_personal_hex(shown.as_bytes(), &p.signature).unwrap();
    assert_eq!(
        canonical_address(&recovered).as_deref(),
        Some(MNEMONIC_WALLET)
    );

    // A finished or unknown request shows nothing.
    assert_eq!(pending.statement(&view.id), None);
    assert_eq!(pending.statement("999"), None);
}

#[test]
fn erase_removes_this_members_link_and_every_peer_link() {
    let dir = tmp_dir("erase");
    let store = LinkStore::new(&dir);
    let (_, comms) = key(2);
    let p = signed(1, &comms, CHAIN_ID, NOW);
    assert_eq!(store.ingest(&comms, &p, NOW), Ok(true));
    store.save_own(&p).unwrap();
    assert!(store.wallet_for(&comms).is_some());

    store.erase().unwrap();
    assert_eq!(store.wallet_for(&comms), None);
    assert_eq!(store.own(), Ok(None));
    assert!(!dir.join(OWN_FILE).exists() && !dir.join(PEERS_FILE).exists());
    // Idempotent, and fine on a device that never linked.
    store.erase().unwrap();
    LinkStore::new(tmp_dir("erase-empty")).erase().unwrap();
}

#[test]
fn erase_clears_a_damaged_peer_file_too() {
    let dir = tmp_dir("erase-damaged");
    let store = LinkStore::new(&dir);
    let (_, comms) = key(2);
    assert_eq!(
        store.ingest(&comms, &signed(1, &comms, CHAIN_ID, NOW), NOW),
        Ok(true)
    );
    std::fs::write(dir.join(PEERS_FILE), b"{ not json").unwrap();
    store.erase().unwrap();
    assert!(
        !dir.join(PEERS_FILE).exists(),
        "sign-out leaves no record of seen wallets"
    );
    // After erase, ingest works again from an empty map.
    assert_eq!(
        store.ingest(&comms, &signed(1, &comms, CHAIN_ID, NOW), NOW),
        Ok(true)
    );
}
