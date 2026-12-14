// L5-WP17 part a: LoRAFactory reads, the adapter manifest and the honest library states
// (L5_MODELS_MULTIMODAL_LORA 4). The transport is a scripted JSON-RPC test fixture; the chain
// side is the deployed ABI (citrate-chain contracts/src/LoRAFactory.sol, getLoRA :580).
//
// BDD map:
// - "Empty factory: totalAdapters() is 0, the library says no adapters are published on chain
//   yet": `an_empty_factory_is_the_honest_empty_state`, `no_address_is_not_an_empty_factory`.
// - "Download a published adapter: the manifest sha matches the file, base checked before the
//   gate": `manifest_sha_mismatch_refuses`, `base_mismatch_refuses_before_gate`,
//   `empty_cid_is_not_downloadable`.
// - Spec RED names: `selectors_match_origin_main_abi`, `decodes_getLoRA_tuple_round_trip`,
//   `rpc_failure_is_an_error_not_empty`.

use super::lora_factory::*;
use serde_json::{json, Value};
use std::cell::RefCell;

const FACTORY: &str = "0x62e9000000000000000000000000000000008890";

fn word(n: u64) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[24..32].copy_from_slice(&n.to_be_bytes());
    w
}

fn tail(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = word(b.len() as u64).to_vec();
    out.extend_from_slice(b);
    out.extend(std::iter::repeat_n(0u8, (32 - b.len() % 32) % 32));
    out
}

/// `getLoRA`'s return: base, creator, name-off, cid-off, rank, isPublic, then the two tails.
fn get_lora_ret(
    base: [u8; 32],
    creator: [u8; 20],
    name: &str,
    cid: &str,
    rank: u64,
    public: bool,
) -> Vec<u8> {
    let head = 6 * 32;
    let nt = tail(name);
    let ct = tail(cid);
    let mut c = [0u8; 32];
    c[12..].copy_from_slice(&creator);
    let mut out = Vec::new();
    out.extend_from_slice(&base);
    out.extend_from_slice(&c);
    out.extend_from_slice(&word(head as u64));
    out.extend_from_slice(&word((head + nt.len()) as u64));
    out.extend_from_slice(&word(rank));
    out.extend_from_slice(&word(public as u64));
    out.extend_from_slice(&nt);
    out.extend_from_slice(&ct);
    out
}

fn hashes_ret(hs: &[[u8; 32]]) -> Vec<u8> {
    let mut out = word(0x20).to_vec();
    out.extend_from_slice(&word(hs.len() as u64));
    for h in hs {
        out.extend_from_slice(h);
    }
    out
}

type Answer = Result<Vec<u8>, &'static str>;

/// Answers each eth_call by its 4-byte selector; records every call.
struct Chain<F: Fn(&str, &str) -> Answer> {
    answer: F,
    seen: RefCell<Vec<String>>,
}

impl<F: Fn(&str, &str) -> Answer> crate::rpc::RpcTransport for Chain<F> {
    fn call(&self, body: Value) -> Result<Value, crate::rpc::RpcError> {
        let p = &body["params"][0];
        let to = p["to"].as_str().unwrap_or_default().to_string();
        let data = p["data"].as_str().unwrap_or_default().to_string();
        self.seen.borrow_mut().push(data.clone());
        match (self.answer)(&to, &data) {
            Ok(b) => Ok(
                json!({"jsonrpc": "2.0", "id": body["id"], "result": format!("0x{}", hex::encode(b))}),
            ),
            Err("TRANSPORT") => Err(crate::rpc::RpcError::Transport("connection refused".into())),
            Err(m) => {
                Ok(json!({"jsonrpc": "2.0", "id": body["id"], "error": {"code": 3, "message": m}}))
            }
        }
    }
}

fn chain<F: Fn(&str, &str) -> Answer>(f: F) -> crate::rpc::RpcClient<Chain<F>> {
    crate::rpc::RpcClient::with_transport(Chain {
        answer: f,
        seen: RefCell::new(Vec::new()),
    })
}

const BASE: [u8; 32] = [0xB0; 32];
const LORA: [u8; 32] = [0x10; 32];
const SHA_A: &str = "aa00000000000000000000000000000000000000000000000000000000000000";
const SHA_B: &str = "bb00000000000000000000000000000000000000000000000000000000000000";

#[test]
fn selectors_match_origin_main_abi() {
    // L5 spec section 4 WP17 (read from the deployed code on 40204, 2026-11-26).
    assert_eq!(hex::encode(sel_get_lora()), "02867e21");
    assert_eq!(hex::encode(sel_get_model_loras()), "b7893ae9");
    assert_eq!(hex::encode(sel_total_adapters()), "a1b39b7f");
}

#[test]
#[allow(non_snake_case)]
fn decodes_getLoRA_tuple_round_trip() {
    let ret = get_lora_ret(BASE, [0xC1; 20], "tool-calls v2", "bafyadapter", 16, true);
    let e = decode_get_lora(LORA, &ret).unwrap();
    assert_eq!(e.lora_hash, format!("0x{}", hex::encode(LORA)));
    assert_eq!(e.base_model_hash, format!("0x{}", hex::encode(BASE)));
    assert_eq!(e.creator, format!("0x{}", "c1".repeat(20)));
    assert_eq!(e.name, "tool-calls v2");
    assert_eq!(e.ipfs_cid, "bafyadapter");
    assert_eq!(e.rank, 16);
    assert!(e.is_public);
    // A short or hostile return is an error, never a guessed entry.
    assert!(decode_get_lora(LORA, &ret[..100]).is_err());
    let mut bad = ret.clone();
    bad[2 * 32..3 * 32].copy_from_slice(&[0xFF; 32]);
    assert!(decode_get_lora(LORA, &bad).is_err());
}

#[test]
fn an_empty_factory_is_the_honest_empty_state() {
    let rpc = chain(|_, d| {
        if d.starts_with("0xa1b39b7f") {
            Ok(word(0).to_vec())
        } else {
            Err("unexpected")
        }
    });
    let lib = read_library(&rpc, FACTORY, &[BASE]).unwrap();
    assert_eq!(lib.total_adapters, 0);
    assert!(lib.entries.is_empty());
    let v = library_view(Some(FACTORY), Ok(lib));
    assert_eq!(v.state, LibraryState::Empty);
    assert_eq!(v.note, "No adapters are published on chain yet.");
    // Only totalAdapters was asked: nothing else is read from an empty factory.
    assert_eq!(rpc.transport().seen.borrow().len(), 1);
}

#[test]
fn no_address_is_not_an_empty_factory() {
    let v = library_view(None, Err("not read".into()));
    assert_eq!(v.state, LibraryState::NoAddress);
    assert!(v.note.contains("address book"), "{}", v.note);
    assert_eq!(v.factory, None);
}

#[test]
fn rpc_failure_is_an_error_not_empty() {
    let rpc = chain(|_, _| Err("TRANSPORT"));
    let r = read_library(&rpc, FACTORY, &[BASE]);
    assert!(r.is_err());
    let v = library_view(Some(FACTORY), r);
    assert_eq!(v.state, LibraryState::Unreadable);
    assert!(v.entries.is_empty());
    assert!(!v.note.contains("No adapters"), "{}", v.note);
}

#[test]
fn published_adapters_are_listed_per_registered_base() {
    let rpc = chain(|to, d| {
        assert_eq!(to, FACTORY);
        if d.starts_with("0xa1b39b7f") {
            Ok(word(1).to_vec())
        } else if d.starts_with("0xb7893ae9") {
            assert!(d.ends_with(&hex::encode(BASE)));
            Ok(hashes_ret(&[LORA]))
        } else if d.starts_with("0x02867e21") {
            Ok(get_lora_ret(
                BASE,
                [0xC1; 20],
                "tool-calls",
                "bafyadapter",
                8,
                true,
            ))
        } else {
            Err("unexpected")
        }
    });
    let v = library_view(Some(FACTORY), read_library(&rpc, FACTORY, &[BASE]));
    assert_eq!(v.state, LibraryState::Listed);
    assert_eq!(v.entries.len(), 1);
    assert!(v.entries[0].downloadable);
}

#[test]
fn empty_cid_is_not_downloadable() {
    let ret = get_lora_ret(BASE, [0xC1; 20], "untrained", "", 8, true);
    let e = decode_get_lora(LORA, &ret).unwrap();
    assert!(!e.downloadable);
    let err = fetchable_cid(&e).unwrap_err();
    assert!(err.contains("training"), "{err}");
}

fn manifest(adapter: &str, base: &str) -> Vec<u8> {
    json!({"schema": 1, "adapterSha256": adapter, "baseModelSha256": base, "license": "Apache-2.0", "dataLabel": "tool calls v2"})
        .to_string()
        .into_bytes()
}

#[test]
fn manifest_sha_mismatch_refuses() {
    let m = parse_manifest(&manifest(SHA_A, SHA_B)).unwrap();
    assert!(check_adapter_bytes(&m, SHA_A).is_ok());
    let e = check_adapter_bytes(&m, SHA_B).unwrap_err();
    assert!(e.contains("does not match"), "{e}");
    // Case and 0x do not matter; anything not 64 hex digits is refused at parse time.
    assert!(check_adapter_bytes(&m, &format!("0x{}", SHA_A.to_uppercase())).is_ok());
    assert!(parse_manifest(&manifest("abc", SHA_B)).is_err());
    assert!(parse_manifest(b"{\"schema\":1}").is_err());
    let extra = json!({"schema": 1, "adapterSha256": SHA_A, "baseModelSha256": SHA_B, "license": "x", "dataLabel": "y", "run": "sh"});
    assert!(
        parse_manifest(extra.to_string().as_bytes()).is_err(),
        "unknown fields are refused"
    );
    assert!(parse_manifest(&vec![b' '; MAX_MANIFEST_BYTES + 1]).is_err());
}

#[test]
fn base_mismatch_refuses_before_gate() {
    let m = parse_manifest(&manifest(SHA_A, SHA_B)).unwrap();
    assert!(check_base(&m, Some(SHA_B)).is_ok());
    let e = check_base(&m, Some(SHA_A)).unwrap_err();
    assert!(e.contains("base model"), "{e}");
    // No served base: refused, never assumed to match.
    assert!(check_base(&m, None).is_err());
}

#[test]
fn registry_ids_become_base_hashes_or_an_error() {
    let id = format!("0x{}", hex::encode(BASE));
    assert_eq!(base_hash(&id).unwrap(), BASE);
    assert_eq!(base_hash(&hex::encode(BASE)).unwrap(), BASE);
    assert!(base_hash("0x1234").is_err());
    assert!(base_hash("0xzz").is_err());
}

#[test]
fn the_command_reads_the_book_and_never_invents_a_library() {
    // Structure pins (the RPC is live): the address comes from the book, a missing address is
    // NoAddress, and the result is library_view over the real reads.
    let src = include_str!("lora_factory.rs");
    let cmd = &src[src
        .find("pub async fn lora_factory_list(")
        .expect("command")..];
    assert!(cmd.contains("crate::addresses::lora_factory()"));
    assert!(cmd.contains("library_view(None, Err("));
    assert!(cmd.contains("read_registry_models(&rpc)"));
    assert!(cmd.contains("read_library(&rpc, factory, &bases)"));
    assert!(cmd.contains("RpcClient::citrate()"));
}
