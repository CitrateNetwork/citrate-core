//! L5-WP17 part a (planset v060, L5_MODELS_MULTIMODAL_LORA 4): read LoRAFactory, check an
//! adapter's manifest, and say honestly what the on-chain library holds.
//!
//! **Data sources (Rule 7).** LoRAFactory's deployed read ABI through `eth_call` (citrate-chain
//! `contracts/src/LoRAFactory.sol`): `totalAdapters()` (public counter, `:85`),
//! `getModelLoRAs(bytes32)` (`:603`) and `getLoRA(bytes32)` (`:580`, returns base, creator,
//! name, ipfsCID, rank, isPublic). The base model hashes come from the ModelRegistry read
//! (`model_registry::read_registry_models`), because the factory has no list of every adapter.
//! An adapter's manifest is the JSON file at its CID root that names the adapter file's SHA-256,
//! the base model file's SHA-256, the licence and the data label; the bytes come through the
//! bundled IPFS node (content-addressed by the CID).
//!
//! **Honest states.** No factory address in this build's address book is `NoAddress`, never an
//! empty factory. `totalAdapters() == 0` is `Empty` ("No adapters are published on chain yet.",
//! as read on 40204 2026-11-26, E14). An RPC or decode failure is `Unreadable` with the reason,
//! never an empty list. An entry with no CID (training not completed, `completeTraining` is
//! operator-only, E15) is listed but not downloadable.
//!
//! **Order of checks for a download** (part b wires the fetch and the command): the CID is set;
//! the manifest parses (bounded, no unknown fields, 64-hex digests); its base equals the SHA-256 of
//! the base model being served, checked before any adapter byte is fetched; the adapter file's
//! SHA-256 equals the manifest's; then the existing eval gate (`fl_adapter_gate`) decides any
//! load. Nothing here loads, signs or writes on chain.
//!
//! Part b: the `lora_factory_list` command reads the address from the book
//! (`addresses::lora_factory()`), the base hashes from ModelRegistry and the library above. The
//! fetch path (`fetchable_cid`, `parse_manifest`, `check_base`, `check_adapter_bytes`) is wired by
//! part c (kubo fetch, then the gate), hence the `dead_code` allowance that part c removes.

#![cfg_attr(not(test), allow(dead_code))]

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::model_registry::{be_usize, decode_bytes32_array, read_string_at, selector};
use crate::rpc::{RpcClient, RpcTransport};

/// Most adapters read in one library listing (each is one `getLoRA` call).
pub const MAX_LISTED: usize = 200;
/// Largest manifest accepted, in bytes.
pub const MAX_MANIFEST_BYTES: usize = 16 * 1024;

pub fn sel_total_adapters() -> [u8; 4] {
    selector("totalAdapters()")
}
pub fn sel_get_model_loras() -> [u8; 4] {
    selector("getModelLoRAs(bytes32)")
}
pub fn sel_get_lora() -> [u8; 4] {
    selector("getLoRA(bytes32)")
}

/// One adapter as LoRAFactory records it. Name and CID are written by whoever created it:
/// untrusted text for the agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoraEntry {
    pub lora_hash: String,
    pub base_model_hash: String,
    pub creator: String,
    pub name: String,
    pub ipfs_cid: String,
    pub rank: u64,
    pub is_public: bool,
    /// A CID is recorded (training completed), so there is something to fetch.
    pub downloadable: bool,
}

/// What one listing read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Library {
    pub total_adapters: u64,
    pub entries: Vec<LoraEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryState {
    /// This build's address book has no LoRAFactory.
    NoAddress,
    /// `totalAdapters()` is 0.
    Empty,
    /// Adapters are listed.
    Listed,
    /// The chain could not be read; `note` says why.
    Unreadable,
}

/// The library as the app shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryView {
    pub state: LibraryState,
    pub factory: Option<String>,
    pub total_adapters: Option<u64>,
    pub entries: Vec<LoraEntry>,
    pub note: String,
}

fn call_obj(to: &str, sel: [u8; 4], tail: &[u8]) -> serde_json::Value {
    let mut data = sel.to_vec();
    data.extend_from_slice(tail);
    json!({ "to": to, "data": format!("0x{}", hex::encode(data)) })
}

fn word_u64(w: &[u8]) -> Result<u64, String> {
    be_usize(w).map(|n| n as u64)
}

/// Decode `getLoRA`'s return. Head = 6 words: `0 base | 1 creator | 2 name-off | 3 cid-off |
/// 4 rank | 5 isPublic`; the strings are head-relative.
pub fn decode_get_lora(lora: [u8; 32], ret: &[u8]) -> Result<LoraEntry, String> {
    if ret.len() < 6 * 32 {
        return Err("getLoRA: short return (< 6 head words)".into());
    }
    let w = |i: usize| &ret[i * 32..(i + 1) * 32];
    if w(1)[..12].iter().any(|&b| b != 0) {
        return Err("getLoRA: creator is not an address".into());
    }
    let public = word_u64(w(5))?;
    if public > 1 {
        return Err("getLoRA: isPublic is not a bool".into());
    }
    let name = read_string_at(ret, be_usize(w(2))?)?;
    let ipfs_cid = read_string_at(ret, be_usize(w(3))?)?;
    Ok(LoraEntry {
        lora_hash: format!("0x{}", hex::encode(lora)),
        base_model_hash: format!("0x{}", hex::encode(w(0))),
        creator: format!("0x{}", hex::encode(&w(1)[12..])),
        name,
        downloadable: !ipfs_cid.trim().is_empty(),
        ipfs_cid,
        rank: word_u64(w(4))?,
        is_public: public == 1,
    })
}

/// Read the library: `totalAdapters()`, then, only when it is not 0, each base model's adapters
/// (`getModelLoRAs`) and each adapter (`getLoRA`), at most [`MAX_LISTED`].
pub fn read_library<T: RpcTransport>(
    rpc: &RpcClient<T>,
    factory: &str,
    bases: &[[u8; 32]],
) -> Result<Library, String> {
    let total_ret = rpc
        .eth_call(call_obj(factory, sel_total_adapters(), &[]))
        .map_err(|e| e.to_string())?;
    let total = word_u64(total_ret.get(..32).ok_or("totalAdapters: short return")?)?;
    let mut entries = Vec::new();
    if total > 0 {
        'bases: for base in bases {
            let ret = rpc
                .eth_call(call_obj(factory, sel_get_model_loras(), base))
                .map_err(|e| e.to_string())?;
            for h in decode_bytes32_array(&ret)? {
                if entries.len() >= MAX_LISTED {
                    break 'bases;
                }
                let ret = rpc
                    .eth_call(call_obj(factory, sel_get_lora(), &h))
                    .map_err(|e| e.to_string())?;
                entries.push(decode_get_lora(h, &ret)?);
            }
        }
    }
    Ok(Library {
        total_adapters: total,
        entries,
    })
}

/// The library view for `factory` (the address book's LoRAFactory, if any) and its read.
pub fn library_view(factory: Option<&str>, read: Result<Library, String>) -> LibraryView {
    let Some(f) = factory else {
        return LibraryView {
            state: LibraryState::NoAddress,
            factory: None,
            total_adapters: None,
            entries: Vec::new(),
            note: "LoRAFactory is not in this build's address book, so on-chain adapters cannot be listed.".into(),
        };
    };
    match read {
        Err(e) => LibraryView {
            state: LibraryState::Unreadable,
            factory: Some(f.to_string()),
            total_adapters: None,
            entries: Vec::new(),
            note: format!("The on-chain adapter library could not be read: {e}"),
        },
        Ok(lib) if lib.total_adapters == 0 => LibraryView {
            state: LibraryState::Empty,
            factory: Some(f.to_string()),
            total_adapters: Some(0),
            entries: Vec::new(),
            note: "No adapters are published on chain yet.".into(),
        },
        Ok(lib) => LibraryView {
            state: LibraryState::Listed,
            factory: Some(f.to_string()),
            total_adapters: Some(lib.total_adapters),
            note: format!(
                "{} of {} published adapters are for a base model in the registry.",
                lib.entries.len(),
                lib.total_adapters
            ),
            entries: lib.entries,
        },
    }
}

/// The CID to fetch, or why there is none.
pub fn fetchable_cid(e: &LoraEntry) -> Result<&str, String> {
    let cid = e.ipfs_cid.trim();
    if cid.is_empty() {
        return Err(
            "this adapter has no weights recorded on chain yet (its training was not completed)"
                .into(),
        );
    }
    Ok(cid)
}

/// The manifest at an adapter's CID root.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdapterManifest {
    pub schema: u32,
    pub adapter_sha256: String,
    pub base_model_sha256: String,
    pub license: String,
    pub data_label: String,
}

fn norm_sha(s: &str) -> Option<String> {
    let h = s.trim().trim_start_matches("0x").to_ascii_lowercase();
    (h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())).then_some(h)
}

/// Parse a manifest: at most [`MAX_MANIFEST_BYTES`], schema 1, exactly the known fields, both
/// digests 64 hex digits, licence and label present.
pub fn parse_manifest(bytes: &[u8]) -> Result<AdapterManifest, String> {
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err("the adapter manifest is larger than this app accepts".into());
    }
    let m: AdapterManifest = serde_json::from_slice(bytes)
        .map_err(|_| "the adapter manifest could not be read".to_string())?;
    if m.schema != 1 {
        return Err(format!("unknown adapter manifest schema {}", m.schema));
    }
    if norm_sha(&m.adapter_sha256).is_none() || norm_sha(&m.base_model_sha256).is_none() {
        return Err("the adapter manifest's digests are not SHA-256 values".into());
    }
    if m.license.trim().is_empty() || m.data_label.trim().is_empty() {
        return Err("the adapter manifest names no licence or data label".into());
    }
    Ok(m)
}

/// The manifest's base must be the base model being served (its SHA-256), checked before any
/// adapter byte is fetched. No served base is a refusal.
pub fn check_base(m: &AdapterManifest, served_base_sha256: Option<&str>) -> Result<(), String> {
    let served = served_base_sha256
        .and_then(norm_sha)
        .ok_or("no verified base model is served, so the adapter's base cannot be checked")?;
    if norm_sha(&m.base_model_sha256).as_deref() != Some(served.as_str()) {
        return Err("this adapter was made for another base model than the one served".into());
    }
    Ok(())
}

/// The fetched adapter file's SHA-256 must be the manifest's.
pub fn check_adapter_bytes(m: &AdapterManifest, file_sha256: &str) -> Result<(), String> {
    match (norm_sha(&m.adapter_sha256), norm_sha(file_sha256)) {
        (Some(a), Some(f)) if a == f => Ok(()),
        _ => Err("the adapter file does not match its manifest's SHA-256".into()),
    }
}

/// A registry model id (`0x` + 64 hex) as the 32-byte hash `getModelLoRAs` takes.
pub fn base_hash(id: &str) -> Result<[u8; 32], String> {
    let h = id.trim().strip_prefix("0x").unwrap_or(id.trim());
    let v = hex::decode(h).map_err(|_| format!("registry model id {id} is not hex"))?;
    v.try_into()
        .map_err(|_| format!("registry model id {id} is not 32 bytes"))
}

/// **lora_factory_list**: the on-chain adapter library, read off the main thread.
/// Data source: the address book's LoRAFactory, ModelRegistry `getAllModelHashes`/`getModel` for
/// the bases, and LoRAFactory `totalAdapters`/`getModelLoRAs`/`getLoRA` (all `eth_call` on the
/// live RPC).
/// Never an invented entry: no address, an empty factory and a failed read each have their state.
#[tauri::command]
pub async fn lora_factory_list() -> Result<LibraryView, String> {
    crate::blocking::off_main(|| {
        let Some(factory) = crate::addresses::lora_factory() else {
            return Ok(library_view(None, Err(String::new())));
        };
        let rpc = RpcClient::citrate();
        let read = crate::model_registry::read_registry_models(&rpc).and_then(|models| {
            let bases = models
                .iter()
                .map(|m| base_hash(&m.id))
                .collect::<Result<Vec<_>, _>>()?;
            read_library(&rpc, factory, &bases)
        });
        Ok(library_view(Some(factory), read))
    })
    .await
}
