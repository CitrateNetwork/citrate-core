//! 0.6.0 L4-WP09 part a: the group identity link's on-chain anchor (AnchorRegistry, member's
//! choice, flag default off). Red first: written before `comms_link_anchor.rs`.
use super::*;
use crate::rpc::{RpcClient, RpcError, RpcTransport};
use serde_json::{json, Value};
use std::cell::RefCell;

const WALLET: &str = "0x1111111111111111111111111111111111111111";
const COMMS: &str = "0x2222222222222222222222222222222222222222";
const REGISTRY: &str = "0x00000000000000000000000000000000000a0c40";

fn payload(sig_byte: &str) -> CommsLinkPayload {
    CommsLinkPayload {
        wallet: WALLET.into(),
        comms: COMMS.into(),
        chain_id: 40204,
        nonce: format!("1796000000000.{}", "a".repeat(32)),
        issued_at_ms: 1_796_000_000_000,
        signature: format!("0x{}", sig_byte.repeat(65)),
    }
}

/// A transport answering each `eth_call`/`eth_getCode` from a script, recording requests.
struct Script {
    answers: RefCell<Vec<Value>>,
    seen: RefCell<Vec<Value>>,
}
impl Script {
    fn new(answers: Vec<Value>) -> Self {
        Script {
            answers: RefCell::new(answers),
            seen: RefCell::new(vec![]),
        }
    }
}
impl RpcTransport for Script {
    fn call(&self, body: Value) -> Result<Value, RpcError> {
        self.seen.borrow_mut().push(body);
        let mut a = self.answers.borrow_mut();
        if a.is_empty() {
            return Err(RpcError::Transport("no scripted answer".into()));
        }
        Ok(a.remove(0))
    }
}
fn result(hex: String) -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "result": hex})
}
fn reverted(data: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "error": {"code": 3, "message": "execution reverted", "data": data}})
}
fn code() -> Value {
    result("0x6080".into())
}
/// An ABI-encoded `Anchor` (kind, root, committer, block, timestamp).
fn anchor_word(kind: u8, root: &[u8; 32], committer: &str, block: u64) -> String {
    let mut out = Vec::new();
    let mut w = [0u8; 32];
    w[31] = kind;
    out.extend_from_slice(&w);
    out.extend_from_slice(root);
    let mut c = [0u8; 32];
    hex::decode_to_slice(&committer[2..], &mut c[12..]).unwrap();
    out.extend_from_slice(&c);
    let mut b = [0u8; 32];
    b[24..].copy_from_slice(&block.to_be_bytes());
    out.extend_from_slice(&b);
    out.extend_from_slice(&b);
    format!("0x{}", hex::encode(out))
}

#[test]
fn the_flag_is_off_unless_turned_on() {
    for (v, on) in [
        (None, false),
        (Some(""), false),
        (Some("0"), false),
        (Some("off"), false),
        (Some("1"), true),
        (Some("on"), true),
        (Some("true"), true),
    ] {
        assert_eq!(anchor_flag_on(v), on, "{v:?}");
    }
}

#[test]
fn anchor_value_is_payload_hash_not_addresses() {
    let p = payload("33");
    let v = anchor_value(&p);
    let hexv = hex::encode(v);
    assert!(
        !hexv.contains(&WALLET[2..]) && !hexv.contains(&COMMS[2..]),
        "never the addresses in clear"
    );
    assert_eq!(v, anchor_value(&p.clone()), "deterministic");
    assert_ne!(v, anchor_value(&payload("44")), "bound to the signature");
    let mut other = p.clone();
    other.comms = "0x3333333333333333333333333333333333333333".into();
    assert_ne!(v, anchor_value(&other), "bound to the group identity");
    // Address case does not change the value (the statement uses canonical addresses).
    let mut upper = p.clone();
    upper.wallet = WALLET.to_uppercase().replacen("0X", "0x", 1);
    assert_eq!(v, anchor_value(&upper));
}

#[test]
fn the_anchor_call_is_per_approval_kind_with_the_value() {
    let v = anchor_value(&payload("33"));
    let data = anchor_calldata(&v);
    assert_eq!(&data[..4], &crate::ceremony::anchor::ANCHOR_SELECTOR);
    assert_eq!(data.len(), 4 + 64);
    assert_eq!(
        data[4 + 31],
        PER_APPROVAL,
        "AnchorRegistry.AnchorKind.PerApproval: no contract change"
    );
    assert_eq!(&data[36..], &v);
}

#[test]
fn peer_shows_on_chain_only_when_anchor_read_matches() {
    let p = payload("33");
    let v = anchor_value(&p);
    // getAnchorBy(wallet, v) answers the wallet's own record.
    let rpc = RpcClient::with_transport(Script::new(vec![
        code(),
        result(anchor_word(PER_APPROVAL, &v, WALLET, 77)),
    ]));
    assert_eq!(
        peer_anchor_state(&rpc, Some(REGISTRY), &p),
        LinkAnchor::OnChain { block: 77 }
    );

    // Another committer, another root, another kind: never "on chain".
    let other = "0x9999999999999999999999999999999999999999";
    for ans in [
        anchor_word(PER_APPROVAL, &v, other, 77),
        anchor_word(PER_APPROVAL, &[7u8; 32], WALLET, 77),
        anchor_word(2, &v, WALLET, 77),
    ] {
        // getAnchorBy is not on the deployed registry (reverts with no data); getAnchor answers.
        let rpc = RpcClient::with_transport(Script::new(vec![code(), reverted("0x"), result(ans)]));
        assert_eq!(
            peer_anchor_state(&rpc, Some(REGISTRY), &p),
            LinkAnchor::NotAnchored
        );
    }

    // Not found, no registry in the book, no code, an unreachable node.
    let nf = format!(
        "0x{}",
        hex::encode(crate::anchor_proof::anchor_not_found_selector())
    );
    let rpc = RpcClient::with_transport(Script::new(vec![code(), reverted(&nf), reverted(&nf)]));
    assert_eq!(
        peer_anchor_state(&rpc, Some(REGISTRY), &p),
        LinkAnchor::NotAnchored
    );
    let rpc = RpcClient::with_transport(Script::new(vec![]));
    assert_eq!(peer_anchor_state(&rpc, None, &p), LinkAnchor::NoRegistry);
    let rpc = RpcClient::with_transport(Script::new(vec![result("0x".into())]));
    assert_eq!(
        peer_anchor_state(&rpc, Some(REGISTRY), &p),
        LinkAnchor::NoRegistry
    );
    let rpc = RpcClient::with_transport(Script::new(vec![]));
    assert_eq!(
        peer_anchor_state(&rpc, Some(REGISTRY), &p),
        LinkAnchor::Unreadable
    );
}

#[test]
fn the_read_asks_for_the_wallets_record_first() {
    let p = payload("33");
    let v = anchor_value(&p);
    let t = Script::new(vec![
        code(),
        result(anchor_word(PER_APPROVAL, &v, WALLET, 5)),
    ]);
    let rpc = RpcClient::with_transport(t);
    peer_anchor_state(&rpc, Some(REGISTRY), &p);
    let seen = rpc.transport().seen.borrow();
    let data = seen[1]["params"][0]["data"].as_str().unwrap().to_string();
    let want = format!(
        "0x{}",
        hex::encode(crate::anchor_proof::get_anchor_by_calldata(&[0x11; 20], &v))
    );
    assert_eq!(data, want);
}

// Review B1 (reviewer-Q, @aa06ae0b): the status is read for a peer's STORED link, which passed the
// WP08 checks at ingest (wallet signature over the exact statement, relay sender == comms). A
// payload the webview hands in is never what is judged, so an unsigned or forged payload anchored
// by its named wallet can never read "verified on chain".
fn signed_link(wallet_seed: u8, comms_seed: u8, at: u64) -> (CommsLinkPayload, String, String) {
    let key = |seed: u8| {
        let mut b = [0u8; 32];
        b[31] = seed;
        let sk = k256::ecdsa::SigningKey::from_slice(&b).unwrap();
        (
            sk,
            crate::comms::address_from_secret_hex(&hex::encode(b)).unwrap(),
        )
    };
    let (sk, wallet) = key(wallet_seed);
    let (_, comms) = key(comms_seed);
    let nonce = format!("{at}.{}", "ab".repeat(16));
    let stmt = link_statement(&wallet, &comms, 40204, &nonce);
    let digest = crate::wallet::eip191_prehash(stmt.as_bytes());
    let (sig, rid) = sk.sign_prehash_recoverable(&digest).unwrap();
    let mut s = sig.to_bytes().to_vec();
    s.push(27 + rid.to_byte());
    let p = CommsLinkPayload {
        wallet: format!("0x{wallet}"),
        comms: format!("0x{comms}"),
        chain_id: 40204,
        nonce,
        issued_at_ms: at,
        signature: format!("0x{}", hex::encode(s)),
    };
    (p, format!("0x{wallet}"), comms)
}

fn store_dir(tag: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!(
        "citrate-comms-link-anchor-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&p);
    p
}

#[test]
fn an_unsigned_or_forged_payload_is_never_verified_on_chain() {
    const AT: u64 = 1_796_000_000_000;
    let store = super::super::comms_link::LinkStore::new(store_dir("forged"));
    // A forged link: the attacker's wallet names the victim's comms address, junk signature, and
    // the attacker anchored its value. The chain read would match it.
    let (_, _, victim) = signed_link(1, 2, AT);
    let mut forged = payload("11");
    forged.comms = format!("0x{victim}");
    assert_eq!(store.ingest(&victim, &forged, AT), Ok(false));
    let v = anchor_value(&forged);
    let anchored = || {
        RpcClient::with_transport(Script::new(vec![
            code(),
            result(anchor_word(PER_APPROVAL, &v, WALLET, 9)),
        ]))
    };
    let rpc = anchored();
    assert_eq!(
        stored_link_anchor_state(&rpc, Some(REGISTRY), &store, &victim),
        LinkAnchor::NotAnchored
    );
    assert!(
        rpc.transport().seen.borrow().is_empty(),
        "no chain read without a verified link"
    );
}

#[test]
fn a_stored_verified_link_reads_its_anchor() {
    const AT: u64 = 1_796_000_000_000;
    let store = super::super::comms_link::LinkStore::new(store_dir("stored"));
    let (p, wallet, comms) = signed_link(1, 2, AT);
    assert_eq!(store.ingest(&comms, &p, AT), Ok(true));
    let v = anchor_value(&p);
    let rpc = RpcClient::with_transport(Script::new(vec![
        code(),
        result(anchor_word(PER_APPROVAL, &v, &wallet, 41)),
    ]));
    assert_eq!(
        stored_link_anchor_state(&rpc, Some(REGISTRY), &store, &comms),
        LinkAnchor::OnChain { block: 41 }
    );
    // A different value anchored by the same wallet (not this stored link) is not it.
    let rpc = RpcClient::with_transport(Script::new(vec![
        code(),
        reverted("0x"),
        result(anchor_word(PER_APPROVAL, &[5u8; 32], &wallet, 41)),
    ]));
    assert_eq!(
        stored_link_anchor_state(&rpc, Some(REGISTRY), &store, &comms),
        LinkAnchor::NotAnchored
    );
}
