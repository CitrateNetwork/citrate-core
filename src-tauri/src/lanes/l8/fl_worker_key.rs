//! This computer's FL device worker key, and the join file it signs (L8-WP05, AR-E11.2).
//!
//! A federated round's roster is a fixed list of device worker keys: the coordinator and the
//! round record identify a device by the address its signatures recover to. This module gives
//! each computer its **own** worker key, never the wallet key:
//!
//! - **Minted once**, from the OS RNG, when the member sets this computer up for training
//!   ([`create`]). It is never replaced: with a record on disk, a second create refuses.
//! - **Sealed at rest** in the FL work folder as `worker-key.sealed`, with the same construction
//!   as the member's work terms (`fl_work`: a per-file AES-256-GCM key wrapped under an
//!   ML-KEM-768 key held in the OS keyring). The record is `MAGIC | version | created_at (u64-be)
//!   | 32-byte secp256k1 secret`; the address is re-derived from the secret on every open.
//! - **Not in the recovery kit.** A lost worker key costs a new roster entry, not funds; the kit
//!   backs up only the keys that protect member data (`recovery_kit::DEVICE_KEYS`).
//! - **Only the address leaves this module** to the webview ([`WorkerKeyStatus`]), and the
//!   signed join file ([`JoinRequest`]), which holds the address, the cluster and the signature.
//!
//! The join file is citrate-compute-pool's join file v1 (`training-worker/src/fl/join.rs`,
//! byte-compatible; the shared test vector is checked in the tests): the device key signs
//! `keccak256("citrate-fl-join/1" || v || chain_id || ledger || cluster_id || device ||
//! keccak256(label) || issued_at)` with a 65-byte recoverable signature (`v` 0 or 1). It proves
//! this computer holds the key it names, for one chain, ledger and cluster. Admission is the
//! round operator's decision (`citrate-fl-round roster`); per-round consent (D-29) still gates any
//! training.
//!
//! The signature is classical secp256k1 because the coordinator and the round ledger identify
//! devices by EVM address. The key at rest is sealed under ML-KEM-768 as above.
//!
//! Handing the key to the sandboxed worker process is a later step (it needs the worker
//! supervisor, L8-WP06); until then nothing outside this module reads the secret.
//!
//! Data source: `<app data>/fl-work/worker-key.sealed`, opened with the work key in the OS
//! keyring. No network.

use k256::ecdsa::{RecoveryId, Signature, SigningKey};
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use sha3::{Digest, Keccak256};
use zeroize::{Zeroize, Zeroizing};

use crate::fl_work::WorkStore;

/// Domain tag of the join digest (citrate-compute-pool join file v1).
pub const JOIN_DOMAIN: &[u8] = b"citrate-fl-join/1";
/// The join file version.
pub const JOIN_VERSION: u32 = 1;
/// Longest device label, in bytes.
pub const MAX_LABEL_BYTES: usize = 64;

const RECORD_MAGIC: &[u8; 4] = b"FLWK";
const RECORD_VERSION: u8 = 1;
const SECRET_LEN: usize = 32;
const RECORD_LEN: usize = 4 + 1 + 8 + SECRET_LEN;

/// What the webview may know about this computer's worker key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerKeyStatus {
    /// The device address on a round roster (`0x` + 40 lowercase hex).
    pub address: String,
    /// When the key was made, ms since the epoch.
    pub created_at: u64,
}

/// The join file v1, field for field and in the same JSON names as citrate-compute-pool's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JoinRequest {
    pub v: u32,
    pub chain_id: u64,
    pub ledger: String,
    pub cluster_id: String,
    pub device: String,
    pub label: String,
    /// Unix seconds.
    pub issued_at: u64,
    pub signature: String,
}

/// The device worker key. Its secret never leaves this module and is wiped on drop.
struct WorkerKey {
    signing: SigningKey,
    address: [u8; 20],
    created_at: u64,
}

impl std::fmt::Debug for WorkerKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkerKey")
            .field("address", &hex0x(&self.address))
            .field("created_at", &self.created_at)
            .finish_non_exhaustive()
    }
}

fn keccak(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Keccak256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

fn hex0x(b: &[u8]) -> String {
    format!("0x{}", hex::encode(b))
}

fn parse_hex<const N: usize>(s: &str, what: &str) -> Result<[u8; N], String> {
    let h = s.strip_prefix("0x").unwrap_or(s);
    let v = hex::decode(h).map_err(|_| format!("{what} is not hex"))?;
    v.try_into()
        .map_err(|_| format!("{what} must be {N} bytes of hex"))
}

fn address_of(key: &SigningKey) -> [u8; 20] {
    let point = key.verifying_key().to_encoded_point(false);
    let h = keccak(&[&point.as_bytes()[1..]]);
    let mut a = [0u8; 20];
    a.copy_from_slice(&h[12..]);
    a
}

impl WorkerKey {
    fn mint(created_at: u64) -> Self {
        let signing = SigningKey::random(&mut OsRng);
        let address = address_of(&signing);
        WorkerKey {
            signing,
            address,
            created_at,
        }
    }

    fn encode(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::with_capacity(RECORD_LEN));
        out.extend_from_slice(RECORD_MAGIC);
        out.push(RECORD_VERSION);
        out.extend_from_slice(&self.created_at.to_be_bytes());
        let mut secret = self.signing.to_bytes();
        out.extend_from_slice(&secret);
        secret.as_mut_slice().zeroize();
        out
    }

    fn decode(b: &[u8]) -> Result<Self, String> {
        let bad = || "the worker key record is not one this app reads".to_string();
        if b.len() != RECORD_LEN || &b[..4] != RECORD_MAGIC || b[4] != RECORD_VERSION {
            return Err(bad());
        }
        let mut at = [0u8; 8];
        at.copy_from_slice(&b[5..13]);
        let signing = SigningKey::from_slice(&b[13..]).map_err(|_| bad())?;
        let address = address_of(&signing);
        Ok(WorkerKey {
            signing,
            address,
            created_at: u64::from_be_bytes(at),
        })
    }

    fn status(&self) -> WorkerKeyStatus {
        WorkerKeyStatus {
            address: hex0x(&self.address),
            created_at: self.created_at,
        }
    }

    /// A recoverable signature over a prehashed digest: `r || s || v`, `v` 0 or 1, low `s`.
    fn sign_digest(&self, digest: &[u8; 32]) -> Result<[u8; 65], String> {
        let (sig, rec): (Signature, RecoveryId) = self
            .signing
            .sign_prehash_recoverable(digest)
            .map_err(|_| "the worker key could not sign".to_string())?;
        let mut out = [0u8; 65];
        out[..64].copy_from_slice(&sig.to_bytes());
        out[64] = rec.to_byte();
        Ok(out)
    }
}

/// Printable text, no control characters, within the length bound.
pub fn valid_label(label: &str) -> bool {
    !label.trim().is_empty()
        && label.len() <= MAX_LABEL_BYTES
        && !label.chars().any(char::is_control)
}

/// The join digest (citrate-compute-pool `fl::join::join_digest`).
pub fn join_digest(
    v: u32,
    chain_id: u64,
    ledger: &[u8; 20],
    cluster_id: &[u8; 32],
    device: &[u8; 20],
    label: &str,
    issued_at: u64,
) -> [u8; 32] {
    keccak(&[
        JOIN_DOMAIN,
        &v.to_be_bytes(),
        &chain_id.to_be_bytes(),
        ledger,
        cluster_id,
        device,
        &keccak(&[label.as_bytes()]),
        &issued_at.to_be_bytes(),
    ])
}

fn load(store: &WorkStore<'_>) -> Result<Option<WorkerKey>, String> {
    match store.worker_key_record()? {
        None => Ok(None),
        Some(plain) => WorkerKey::decode(&plain).map(Some),
    }
}

/// This computer's worker key, or none before the member set it up. Never mints.
pub fn status(store: &WorkStore<'_>) -> Result<Option<WorkerKeyStatus>, String> {
    Ok(load(store)?.map(|k| k.status()))
}

/// Make this computer's worker key, once. `now_ms` is the creation time.
pub fn create(store: &WorkStore<'_>, now_ms: u64) -> Result<WorkerKeyStatus, String> {
    if load(store)?.is_some() {
        return Err("this computer already has a worker key; it was left as it is".into());
    }
    let key = WorkerKey::mint(now_ms);
    store.create_worker_key_record(&key.encode())?;
    // Read back through the seal, so the status names the key that is actually stored.
    load(store)?
        .map(|k| k.status())
        .ok_or_else(|| "the worker key was not stored".to_string())
}

/// The join file for `cluster_id` on `ledger`, signed by this computer's worker key.
/// `chain_id` must be the chain this build targets; `issued_at` is unix seconds.
pub fn join_request(
    store: &WorkStore<'_>,
    expected_chain_id: u64,
    chain_id: u64,
    ledger: &str,
    cluster_id: &str,
    label: &str,
    issued_at: u64,
) -> Result<JoinRequest, String> {
    if chain_id != expected_chain_id {
        return Err(format!(
            "this build joins rounds on chain {expected_chain_id}, not {chain_id}"
        ));
    }
    let ledger_b = parse_hex::<20>(ledger, "the ledger address")?;
    let cluster_b = parse_hex::<32>(cluster_id, "the cluster id")?;
    if ledger_b == [0u8; 20] || cluster_b == [0u8; 32] {
        return Err("the ledger address and the cluster id must not be zero".into());
    }
    if !valid_label(label) {
        return Err(format!(
            "the device name must be 1 to {MAX_LABEL_BYTES} bytes of printable text"
        ));
    }
    let key = load(store)?
        .ok_or_else(|| "set this computer up for training first (no worker key yet)".to_string())?;
    let digest = join_digest(
        JOIN_VERSION,
        chain_id,
        &ledger_b,
        &cluster_b,
        &key.address,
        label,
        issued_at,
    );
    let sig = key.sign_digest(&digest)?;
    Ok(JoinRequest {
        v: JOIN_VERSION,
        chain_id,
        ledger: hex0x(&ledger_b),
        cluster_id: hex0x(&cluster_b),
        device: hex0x(&key.address),
        label: label.to_string(),
        issued_at,
        signature: hex0x(&sig),
    })
}

// ------------------------------------------------------------------------------ commands

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default()
}

fn with_store<T: Send + 'static>(
    app: tauri::AppHandle,
    f: impl FnOnce(&WorkStore<'_>) -> Result<T, String> + Send + 'static,
) -> impl std::future::Future<Output = Result<T, String>> {
    crate::blocking::off_main(move || {
        use tauri::Manager;
        let keyring = crate::custody::OsKeyring::legacy();
        let dir = app
            .path()
            .app_data_dir()
            .map_err(|e| e.to_string())?
            .join(crate::fl_work::WORK_DIR);
        f(&WorkStore::new(dir, &keyring))
    })
}

/// **fl_worker_key_status**: this computer's worker key address, or null before it is set up.
/// Data source: `<app data>/fl-work/worker-key.sealed` and the work key in the OS keyring.
#[tauri::command]
pub async fn fl_worker_key_status(
    app_h: tauri::AppHandle,
) -> Result<Option<WorkerKeyStatus>, String> {
    with_store(app_h, status).await
}

/// **fl_worker_key_create**: set this computer up for training: make its worker key, once.
/// Data source: the OS RNG; written to `<app data>/fl-work/worker-key.sealed` under the work key.
#[tauri::command]
pub async fn fl_worker_key_create(app_h: tauri::AppHandle) -> Result<WorkerKeyStatus, String> {
    with_store(app_h, |s| create(s, now_ms())).await
}

/// **fl_worker_join_request**: the join file asking for this computer to be on a round's roster,
/// signed by its worker key, for the operator to admit. Sends nothing.
/// Data source: `<app data>/fl-work/worker-key.sealed` and the build's address book chain id.
#[tauri::command]
pub async fn fl_worker_join_request(
    app_h: tauri::AppHandle,
    chain_id: u64,
    ledger: String,
    cluster_id: String,
    label: String,
) -> Result<JoinRequest, String> {
    let expected = crate::addresses::chain_id();
    with_store(app_h, move |s| {
        join_request(
            s,
            expected,
            chain_id,
            &ledger,
            &cluster_id,
            &label,
            now_ms() / 1000,
        )
    })
    .await
}

#[cfg(test)]
#[path = "fl_worker_key_tests.rs"]
mod tests;
