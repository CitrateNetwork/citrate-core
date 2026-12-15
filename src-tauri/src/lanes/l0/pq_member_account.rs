//! TOK1B (ADR_PQ_ACCOUNTS_2026-12-07, owner round 8 item 5): the member's post-quantum account in
//! Citrate Core, and the sponsored UserOperation it sends.
//!
//! **The account.** One hybrid `PQAccount` per member: signer = the member's ML-DSA-65 key
//! (generated here, sealed at rest), with the member's existing wallet key (secp256k1, custody
//! vault) as that signer's classical co-signer; threshold 1; no guardians; user salt 0. Its
//! address is the factory's CREATE2 address for that config (citrate-wallet-core
//! `pq_account::predict_account_address`, the same code the chain's goldens pin), so it exists
//! before it is deployed: the first UserOp deploys it through `initCode`
//! (`factory ++ createAccount(cfg, 0)`).
//!
//! Without guardians a lost key is unrecoverable (ADR PQB-12): the app says so before the first
//! use. Adding guardians is a `rotate` the member signs later; it does not move the address.
//!
//! **Where the secret lives.** The ML-DSA-65 seed (32 bytes; the key is `KeyGen_internal(seed)`)
//! is sealed with the app's post-quantum envelope (`lanes::l9::pqc_seal`, domain `MEMBER_PQ_KEY`,
//! X-Wing; key in the OS keyring), opened only to sign one UserOp hash, and wiped on drop
//! (`PqKey` holds it in `Zeroizing`). No command takes or returns it.
//!
//! **Signing (HIC-1).** Nothing signs until the member approves. The op's hash is opened as a
//! `personal_sign` SignatureCeremony for the wallet key, the co-signature the account checks
//! (`toEthSignedMessageHash(userOpHash)`). The ML-DSA half is made only after that ceremony
//! returned a wallet signature that recovers to the account's co-signer over this exact hash
//! ([`complete_signature`]), so a hybrid signature can only exist for an op the member approved.
//!
//! **Data sources (Rule 7).** The account stack (entry point, factory, implementation, paymaster,
//! bundler and sponsor URLs): the active network profile's `pqAccounts`
//! (`aa_client::AaStack`). The account's code and EntryPoint nonce, and the gas price: the chain
//! RPC (`eth_getCode`, `EntryPoint.getNonce`, `eth_gasPrice`). Sponsorship: the ERC-7677 sponsor.
//! Gas limits: the bundler's `eth_estimateUserOperationGas`.

use citrate_wallet_core::pq_account::{
    clone_runtime_code, encode_signature, predict_account_address, user_op_hash, verify_digest,
    AccountConfig, Mode, PackedUserOp, PqContext, PqKey, PqSigPart, PUBLIC_KEY_LEN, SIGNATURE_LEN,
};
use serde_json::json;
use sha3::{Digest as _, Keccak256};
use std::path::PathBuf;
use std::sync::Mutex;
use zeroize::{Zeroize, Zeroizing};

use super::aa_client::{AaClient, AaError, AaStack, JsonRpcPost, SponsorContext};
use super::aa_userop::{PaymasterFields, UserOp};
use crate::custody::Keyring;
use crate::hermes_history::{open_in, seal_in, KeyGen, KeySet, SealDomain};
use crate::rpc::{RpcClient, RpcTransport};

/// The keyring account (legacy `ai.citrate.core` service) holding the member key's sealing key.
pub const KEY_ACCOUNT: &str = "member-pq-key-v1";
/// The app-data folder holding the sealed key (shared with the STARK membership seed).
pub const KEY_DIR: &str = "membership";
const KEY_STEM: &str = "member-pq-key";
const KEY_EXT: &str = "sealed";
const DOMAIN: SealDomain = crate::lanes::l9::pqc_seal::MEMBER_PQ_KEY;
/// The largest sealed key file (header, KEM ciphertext, wrapped key, nonces, tags, 32 bytes).
const MAX_SEALED: u64 = 16 * 1024;
/// The CREATE2 user salt of a member's account (the first, and in 0.6.0 the only, account).
pub const USER_SALT: [u8; 32] = [0u8; 32];

/// `PQAccountFactory.createAccount` (citrate-chain#618).
pub const CREATE_ACCOUNT_SIGNATURE: &str =
    "createAccount((bytes32[],address[],uint8,uint8,bytes32[],address[],uint8,uint32),bytes32)";
/// `PQAccount.execute` (citrate-chain#618).
pub const EXECUTE_SIGNATURE: &str = "execute(address,uint256,bytes)";
/// `EntryPoint.getNonce` (v0.7).
pub const GET_NONCE_SIGNATURE: &str = "getNonce(address,uint192)";

/// Margins over the bundler's estimate (the estimate runs with a stub signature that fails the
/// ML-DSA check after the precompile ran, so the real validation costs a little more).
const VERIFICATION_MARGIN_PCT: u128 = 30;
const CALL_MARGIN_PCT: u128 = 20;
const PRE_VERIFICATION_MARGIN_PCT: u128 = 10;

/// The least headroom verification keeps over the bundler's estimate, taken before any other
/// margin. The estimate runs with a stub signature, and the bundler refuses a signed operation whose
/// verification limit is not above what its own simulation used; the bare estimate was a few
/// thousand gas short of that on a proof-sized mint.
const VERIFICATION_HEADROOM: u128 = 100_000;

/// The most gas one sponsored operation may declare: verification + call + pre-verification +
/// paymaster verification + postOp. The sponsor (`SPONSOR_MAX_OP_GAS`) and the gate
/// (`GATE_MAX_SPONSORED_OP_GAS`) of citrate-bundler refuse anything above the same figure, so all
/// three change together. A membership mint declares 24.9M to 25.2M at its bare estimate (about
/// 630 KB of proof: roughly 10M of pre-verification gas, 10M of call gas, 2M of verification, 1.3M
/// for the paymaster), which the earlier 24,000,000 could not hold.
pub const MAX_OP_GAS: u128 = 28_000_000;
/// The most gas the bundler puts in one bundle (citrate-bundler `maxBundleGas`). One operation
/// at the cap leaves it the EntryPoint's own overhead.
pub const BUNDLE_GAS_LIMIT: u128 = 29_000_000;
/// The most gas a block's producer accepts in one transaction (the network's block gas ceiling).
pub const BLOCK_GAS_CEILING: u128 = 30_000_000;
// One operation fits one bundle, and one bundle fits one block.
const _: () = assert!(MAX_OP_GAS < BUNDLE_GAS_LIMIT && BUNDLE_GAS_LIMIT < BLOCK_GAS_CEILING);

/// Serializes the key's creation and every read of it in this process.
static KEY_LOCK: Mutex<()> = Mutex::new(());

fn keccak(b: &[u8]) -> [u8; 32] {
    Keccak256::digest(b).into()
}

/// The 4-byte selector of a function signature.
pub fn selector(sig: &str) -> [u8; 4] {
    let h = keccak(sig.as_bytes());
    [h[0], h[1], h[2], h[3]]
}

fn word_u64(v: u64) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[24..].copy_from_slice(&v.to_be_bytes());
    w
}

fn word_u128(v: u128) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[16..].copy_from_slice(&v.to_be_bytes());
    w
}

fn word_addr(a: &[u8; 20]) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[12..].copy_from_slice(a);
    w
}

fn hex0x(b: &[u8]) -> String {
    format!("0x{}", hex::encode(b))
}

// ------------------------------------------------------------------------------ sealed key

/// The member's sealed ML-DSA-65 key under one folder, keyed from `keyring`.
pub struct PqKeyStore<'a> {
    dir: PathBuf,
    keyring: &'a dyn Keyring,
}

impl<'a> PqKeyStore<'a> {
    pub fn new(dir: impl Into<PathBuf>, keyring: &'a dyn Keyring) -> Self {
        Self {
            dir: dir.into(),
            keyring,
        }
    }

    fn unreachable() -> String {
        "the keychain is not reachable; the member account key stays closed".into()
    }

    fn path(&self) -> PathBuf {
        self.dir.join(format!("{KEY_STEM}.{KEY_EXT}"))
    }

    fn keys(&self, mint_key: bool) -> Result<Option<KeySet>, String> {
        let stored = self
            .keyring
            .get(KEY_ACCOUNT)
            .map_err(|_| Self::unreachable())?;
        let Some(raw) = stored.map(Zeroizing::new) else {
            if self.path().exists() {
                return Err("a member account key exists on this device but its sealing key is not in the keychain; it cannot be opened".into());
            }
            if !mint_key {
                return Ok(None);
            }
            let keys = KeySet {
                cur: KeyGen::mint(1),
                prev: None,
            };
            self.keyring
                .set(KEY_ACCOUNT, &keys.encode())
                .map_err(|_| Self::unreachable())?;
            return Ok(Some(keys));
        };
        KeySet::decode(&raw).map(Some).map_err(|_| {
            "the member account's sealing key in the keychain is malformed; the key stays closed"
                .into()
        })
    }

    /// Open the key, or `None` when this device has none.
    pub fn open(&self) -> Result<Option<PqKey>, String> {
        let _g = KEY_LOCK
            .lock()
            .map_err(|_| "member account key lock poisoned".to_string())?;
        self.open_locked()
    }

    fn open_locked(&self) -> Result<Option<PqKey>, String> {
        let path = self.path();
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return Err(format!(
                    "the member account key cannot be read ({})",
                    e.kind()
                ))
            }
        };
        let damaged = || {
            "the member account key does not open (changed, moved, or sealed under another key)"
                .to_string()
        };
        if !meta.is_file() || meta.len() > MAX_SEALED {
            return Err(damaged());
        }
        let keys = self.keys(false)?.ok_or_else(damaged)?;
        let bytes = std::fs::read(&path)
            .map_err(|e| format!("the member account key cannot be read ({})", e.kind()))?;
        let mut plain = open_in(&DOMAIN, &keys, KEY_STEM, &bytes).ok_or_else(damaged)?;
        if plain.len() != 32 {
            plain.zeroize();
            return Err(damaged());
        }
        let mut seed = Zeroizing::new([0u8; 32]);
        seed.copy_from_slice(&plain);
        plain.zeroize();
        Ok(Some(PqKey::from_seed(&seed)))
    }

    /// The key, made and sealed on first use. An existing key is never replaced: the account
    /// address and anything it holds depend on it.
    pub fn open_or_create(&self) -> Result<PqKey, String> {
        let _g = KEY_LOCK
            .lock()
            .map_err(|_| "member account key lock poisoned".to_string())?;
        if let Some(k) = self.open_locked()? {
            return Ok(k);
        }
        let keys = self.keys(true)?.ok_or_else(Self::unreachable)?;
        let key = PqKey::generate();
        let sealed = seal_in(&DOMAIN, &keys.cur, KEY_STEM, key.seed().as_ref())
            .map_err(|_| "the member account key could not be sealed".to_string())?;
        create_private_dir(&self.dir)?;
        let path = self.path();
        let staged = crate::atomic_file::stage_secret(&path, &sealed)
            .map_err(|e| format!("the member account key could not be saved ({})", e.kind()))?;
        crate::atomic_file::commit_staged(&staged, &path)
            .map_err(|e| format!("the member account key could not be saved ({})", e.kind()))?;
        Ok(key)
    }
}

fn create_private_dir(dir: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("the membership folder cannot be made ({})", e.kind()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("the membership folder cannot be protected ({})", e.kind()))?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------ the account

/// The member account's config: one hybrid signer pair, no guardians.
pub fn member_config(pk_hash: [u8; 32], wallet: [u8; 20]) -> Result<AccountConfig, String> {
    let cfg = AccountConfig::single(pk_hash, Mode::Hybrid, Some(wallet)).normalized();
    cfg.validate().map_err(|e| e.to_string())?;
    Ok(cfg)
}

fn abi_b32_array(v: &[[u8; 32]]) -> Vec<u8> {
    let mut t = word_u64(v.len() as u64).to_vec();
    for x in v {
        t.extend_from_slice(x);
    }
    t
}

fn abi_addr_array(v: &[[u8; 20]]) -> Vec<u8> {
    let mut t = word_u64(v.len() as u64).to_vec();
    for x in v {
        t.extend_from_slice(&word_addr(x));
    }
    t
}

/// `createAccount(cfg, userSalt)` calldata: the op's `factoryData`.
pub fn create_account_calldata(cfg: &AccountConfig, user_salt: &[u8; 32]) -> Vec<u8> {
    let tails = [
        abi_b32_array(&cfg.signers),
        abi_addr_array(&cfg.signer_cosigners),
        abi_b32_array(&cfg.guardians),
        abi_addr_array(&cfg.guardian_cosigners),
    ];
    // The tuple head is 8 words; its dynamic members' offsets count from the tuple's start.
    let mut offs = [0usize; 4];
    let mut off = 8 * 32;
    for (slot, t) in offs.iter_mut().zip(tails.iter()) {
        *slot = off;
        off += t.len();
    }
    let mut out = Vec::with_capacity(4 + 64 + off);
    out.extend_from_slice(&selector(CREATE_ACCOUNT_SIGNATURE));
    out.extend_from_slice(&word_u64(64)); // the tuple sits after the two head words
    out.extend_from_slice(user_salt);
    out.extend_from_slice(&word_u64(offs[0] as u64));
    out.extend_from_slice(&word_u64(offs[1] as u64));
    out.extend_from_slice(&word_u64(u64::from(cfg.threshold)));
    out.extend_from_slice(&word_u64(cfg.mode as u64));
    out.extend_from_slice(&word_u64(offs[2] as u64));
    out.extend_from_slice(&word_u64(offs[3] as u64));
    out.extend_from_slice(&word_u64(u64::from(cfg.guardian_threshold)));
    out.extend_from_slice(&word_u64(u64::from(cfg.recovery_delay)));
    for t in &tails {
        out.extend_from_slice(t);
    }
    out
}

/// `execute(dest, value, data)` calldata: the op's `callData` for one call.
pub fn execute_calldata(dest: &[u8; 20], value: u128, data: &[u8]) -> Vec<u8> {
    let padded = data.len().div_ceil(32) * 32;
    let mut out = Vec::with_capacity(4 + 4 * 32 + padded);
    out.extend_from_slice(&selector(EXECUTE_SIGNATURE));
    out.extend_from_slice(&word_addr(dest));
    out.extend_from_slice(&word_u128(value));
    out.extend_from_slice(&word_u64(96));
    out.extend_from_slice(&word_u64(data.len() as u64));
    out.extend_from_slice(data);
    out.resize(out.len() + (padded - data.len()), 0);
    out
}

/// The member's account on one network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberAccount {
    pub address: [u8; 20],
    pub config: AccountConfig,
    /// `createAccount(config, USER_SALT)`: the first op's `factoryData`, and the sponsor's
    /// creation proof once the account is deployed.
    pub factory_data: Vec<u8>,
}

/// The member account for `pk_hash` with `wallet` as its co-signer, on `stack`'s factory.
pub fn member_account(
    stack: &AaStack,
    pk_hash: [u8; 32],
    wallet: [u8; 20],
) -> Result<MemberAccount, String> {
    let config = member_config(pk_hash, wallet)?;
    let address =
        predict_account_address(&stack.factory, &stack.implementation, &config, &USER_SALT);
    let factory_data = create_account_calldata(&config, &USER_SALT);
    Ok(MemberAccount {
        address,
        config,
        factory_data,
    })
}

/// Whether the account is on chain yet. Code at the address that is not the factory's clone of
/// the profile's implementation is refused (it is not this member's account).
pub fn is_deployed<T: RpcTransport>(
    rpc: &RpcClient<T>,
    stack: &AaStack,
    account: &[u8; 20],
) -> Result<bool, String> {
    let code = rpc
        .get_code(&hex0x(account))
        .map_err(|e| format!("could not read your account from the chain: {e}"))?;
    if code.is_empty() {
        return Ok(false);
    }
    let clone = clone_runtime_code(&stack.implementation);
    let ok = code
        .split_at_checked(clone.len())
        .is_some_and(|(head, tail)| head == clone.as_slice() && tail.iter().all(|b| *b == 0));
    if ok {
        Ok(true)
    } else {
        Err(format!(
            "the address {} holds code that is not a PQAccount clone of this network's implementation; Core will not use it",
            hex0x(account)
        ))
    }
}

/// `EntryPoint.getNonce(account, 0)`.
pub fn entry_point_nonce<T: RpcTransport>(
    rpc: &RpcClient<T>,
    stack: &AaStack,
    account: &[u8; 20],
) -> Result<[u8; 32], String> {
    let mut data = selector(GET_NONCE_SIGNATURE).to_vec();
    data.extend_from_slice(&word_addr(account));
    data.extend_from_slice(&[0u8; 32]);
    let out = rpc
        .eth_call(json!({ "to": hex0x(&stack.entry_point), "data": hex0x(&data) }))
        .map_err(|e| format!("could not read your account's nonce from the entry point: {e}"))?;
    <[u8; 32]>::try_from(out.get(..32).unwrap_or_default()).map_err(|_| {
        "the entry point returned no nonce (is it deployed on this network?)".to_string()
    })
}

/// The verification gas limit the estimate op declares. The bundler (eth-infinitism v0.7) runs
/// `simulateHandleOp` with the op's own limits and fills a MISSING `verificationGasLimit` with
/// 10,000,000; Core always sends the field, so it sends that value (0 made every estimate fail in
/// simulation, PQ-SEND devnet e2e 2026-12-13 finding 1). The sponsor's stub prices the op with it
/// (10M x the gas price stays under its per-op cost cap) and the declared limit comes from the
/// estimate, never from this value.
pub const ESTIMATE_VERIFICATION_GAS: u128 = 10_000_000;

/// Filler for the estimate signature's ML-DSA and ECDSA bytes. Calldata costs 4 gas per zero byte
/// and 16 per non-zero byte (EIP-2028), and a real signature is (almost) all non-zero bytes, so a
/// zero filler under-prices preVerificationGas by 12 gas per byte (~40k gas for one hybrid pair;
/// the bundler then refuses the real op, devnet e2e finding 2). Non-zero filler prices the stub at
/// or above the real signature.
pub const ESTIMATE_FILLER: u8 = 0x5a;

/// A hybrid signature of the right size AND calldata cost for gas estimation: the member's real
/// public key (so the account's key-hash check passes and the ML-DSA precompile runs), and
/// non-zero filler for the ML-DSA signature and the classical one (v = 27). It verifies nothing.
pub fn estimate_signature(public_key: &[u8; PUBLIC_KEY_LEN]) -> Vec<u8> {
    let mut ecdsa = vec![ESTIMATE_FILLER; 64];
    ecdsa.push(27);
    encode_signature(&[PqSigPart {
        index: 0,
        public_key: public_key.to_vec(),
        signature: vec![ESTIMATE_FILLER; SIGNATURE_LEN],
        ecdsa,
    }])
}

/// Extra preVerificationGas for the sponsor's stub `paymasterData`: its ML-DSA-65 signature is
/// zeros in the stub and random bytes in the signed fields, so each zero byte of the stub will
/// cost 12 more calldata gas (EIP-2028) than the estimate counted.
pub fn layout_zero_byte_gas(op: &UserOp) -> u128 {
    op.paymaster
        .as_ref()
        .map(|p| 12 * p.data.iter().filter(|b| **b == 0).count() as u128)
        .unwrap_or(0)
}

/// The intrinsic gas of `data` as a transaction's input (EIP-2028): 21,000, plus 4 per zero byte
/// and 16 per non-zero byte.
pub fn intrinsic_gas(data: &[u8]) -> u128 {
    data.iter()
        .fold(21_000u128, |g, b| g + if *b == 0 { 4 } else { 16 })
}

fn with_margin(v: u128, pct: u128) -> u128 {
    v.saturating_add(v.saturating_mul(pct) / 100)
}

/// `1234567` -> `"1,234,567"`.
fn grouped(v: u128) -> String {
    let d = v.to_string();
    let mut out = String::with_capacity(d.len() + d.len() / 3);
    for (i, ch) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// What an operation does, for the sentences that name it (SEND-FIX B7: a send is not "this mint").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpKind {
    /// The membership mint.
    Mint,
    /// A plain SALT transfer (`execute(to, value, "")`).
    Send,
    /// A contract call.
    Call,
}

impl OpKind {
    /// The word the member reads: "this mint", "this send", "this call".
    pub fn noun(self) -> &'static str {
        match self {
            OpKind::Mint => "mint",
            OpKind::Send => "send",
            OpKind::Call => "call",
        }
    }
}

/// Why an operation could not be built: a service's answer (kept whole, so the caller can show the
/// plain sentence and keep the code for diagnostics) or Core's own sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpRefusal {
    Service(AaError),
    Other(String),
}

impl OpRefusal {
    /// The member's sentence, with no service code in it.
    pub fn plain(&self) -> String {
        match self {
            OpRefusal::Service(e) => e.plain(),
            OpRefusal::Other(s) => s.clone(),
        }
    }

    /// The service's own code and text, when a service answered.
    pub fn detail(&self) -> Option<String> {
        match self {
            OpRefusal::Service(e) => Some(e.detail()),
            OpRefusal::Other(_) => None,
        }
    }
}

impl From<String> for OpRefusal {
    fn from(s: String) -> Self {
        OpRefusal::Other(s)
    }
}

impl From<AaError> for OpRefusal {
    fn from(e: AaError) -> Self {
        OpRefusal::Service(e)
    }
}

/// The declared (verification, call, pre-verification) limits for the bundler's estimate plus
/// `paymaster_gas` (paymaster verification + postOp), within [`MAX_OP_GAS`].
///
/// `call_data_gas` is the intrinsic gas of the operation's call data ([`intrinsic_gas`]). The
/// bundler's call figure is a node estimate of the call as a transaction of its own, so it holds
/// that intrinsic gas, which pre-verification gas already pays. For an account with no code yet
/// (a member's first operation) the figure holds nothing else: it is the node's buffer over the
/// call data's cost, with no execution in it. So the least the call may declare is its figure less
/// `call_data_gas`, and the least total is refused up front when it is over the cap (the sponsor
/// would not pay for it).
///
/// Above the least, the room under the cap goes first to pre-verification (+10 %; an
/// under-declared one is refused by the bundler), then to the call (up to its full figure +20 %),
/// then to verification (up to +30 %; its first [`VERIFICATION_HEADROOM`] is part of the least).
/// When everything fits, every limit has its full margin. The sponsor and the gate each simulate
/// the execution phase with the declared call limit before anything is paid, so a call limit that
/// is too small is refused there with nothing signed.
pub fn clamp_to_op_cap(
    kind: OpKind,
    verification: u128,
    call: u128,
    pre_verification: u128,
    paymaster_gas: u128,
    call_data_gas: u128,
) -> Result<(u128, u128, u128), String> {
    let verification_full = with_margin(verification, VERIFICATION_MARGIN_PCT);
    let verification_least =
        verification.saturating_add((verification_full - verification).min(VERIFICATION_HEADROOM));
    let call_least = call.saturating_sub(call_data_gas);
    let least = verification_least
        .saturating_add(call_least)
        .saturating_add(pre_verification)
        .saturating_add(paymaster_gas);
    if least > MAX_OP_GAS {
        return Err(format!(
            "this {} needs {} gas, more than the {} Citrate's sponsor pays for one operation; nothing was signed or sent",
            kind.noun(),
            grouped(least),
            grouped(MAX_OP_GAS)
        ));
    }
    let mut room = MAX_OP_GAS - least;
    let mut take = |floor: u128, full: u128| {
        let extra = full.saturating_sub(floor).min(room);
        room -= extra;
        floor + extra
    };
    let p = take(
        pre_verification,
        with_margin(pre_verification, PRE_VERIFICATION_MARGIN_PCT),
    );
    let c = take(call_least, with_margin(call, CALL_MARGIN_PCT));
    let v = take(verification_least, verification_full);
    Ok((v, c, p))
}

fn paymaster_gas(op: &UserOp) -> u128 {
    op.paymaster
        .as_ref()
        .map(|pm| {
            pm.verification_gas_limit
                .saturating_add(pm.post_op_gas_limit)
        })
        .unwrap_or(0)
}

/// The wallet-core packed form of an op (for its hash).
pub fn packed_for_hash(op: &UserOp) -> PackedUserOp {
    let p = op.packed();
    PackedUserOp {
        sender: p.sender,
        nonce: p.nonce,
        init_code: p.init_code,
        call_data: p.call_data,
        account_gas_limits: p.account_gas_limits,
        pre_verification_gas: p.pre_verification_gas,
        gas_fees: p.gas_fees,
        paymaster_and_data: p.paymaster_and_data,
        signature: Vec::new(),
    }
}

/// The creation proof to send with `op` from `account`: its `createAccount` calldata when the op
/// does not deploy it (the account is on chain), none for a deploying op (its initCode is the proof).
pub fn creation_proof<'a>(op: &UserOp, account: &'a MemberAccount) -> Option<&'a [u8]> {
    op.factory
        .is_none()
        .then_some(account.factory_data.as_slice())
}

/// EntryPoint v0.7 `getUserOpHash` of `op` on `stack`.
pub fn op_hash(op: &UserOp, stack: &AaStack) -> [u8; 32] {
    user_op_hash(&packed_for_hash(op), &stack.entry_point, stack.chain_id)
}

/// A sponsored op, ready for the member's approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedOp {
    /// The op with the sponsor's signed paymaster fields and no signature yet.
    pub op: UserOp,
    /// `getUserOpHash(op)`: what the member approves and both keys sign.
    pub hash: [u8; 32],
    /// Whether this op also deploys the account.
    pub deploying: bool,
    /// The most the paymaster's deposit can pay for it (gas limits x max fee), in wei.
    pub max_cost_wei: u128,
}

/// Build the op for one call from the member's account: account state and fees from the chain,
/// the sponsor's stub, the bundler's estimate (plus margins), then the sponsor's signed fields.
/// Nothing is signed by the member here. `kind` names the operation in Core's own refusals.
#[allow(clippy::too_many_arguments)]
pub fn prepare_op<T: RpcTransport, P: JsonRpcPost>(
    kind: OpKind,
    rpc: &RpcClient<T>,
    sponsor: &AaClient<P>,
    bundler: &AaClient<P>,
    stack: &AaStack,
    account: &MemberAccount,
    public_key: &[u8; PUBLIC_KEY_LEN],
    call_data: Vec<u8>,
) -> Result<PreparedOp, OpRefusal> {
    let deployed = is_deployed(rpc, stack, &account.address)?;
    let nonce = entry_point_nonce(rpc, stack, &account.address)?;
    let gas_price = u128::from(
        rpc.gas_price()
            .map_err(|e| format!("could not read the network's gas price: {e}"))?,
    );
    let (factory, factory_data, ctx) = if deployed {
        (
            None,
            Vec::new(),
            SponsorContext {
                creation_factory_data: Some(account.factory_data.clone()),
            },
        )
    } else {
        (
            Some(stack.factory),
            account.factory_data.clone(),
            SponsorContext::default(),
        )
    };
    let mut op = UserOp {
        sender: account.address,
        nonce,
        factory,
        factory_data,
        call_data,
        call_gas_limit: 0,
        verification_gas_limit: ESTIMATE_VERIFICATION_GAS,
        pre_verification_gas: 0,
        max_fee_per_gas: gas_price,
        max_priority_fee_per_gas: gas_price,
        paymaster: None,
        signature: estimate_signature(public_key),
    };
    op.check().map_err(|e| e.to_string())?;

    // 1. The sponsor's layout (nothing signed), 2. the bundler's estimate with it.
    let layout = sponsor.paymaster_estimate_fields(&op, stack, &ctx)?;
    op.paymaster = Some(layout.paymaster);
    // A deployed account sends its creation proof to the gate (CREATION_HEADER): its memo of an
    // earlier proof lapses after 30 days unused, and a block-0 account never had one.
    let creation = deployed.then_some(account.factory_data.as_slice());
    let est = bundler.estimate_gas_for(&op, stack, creation)?;
    if let (Some(pm), Some(v)) = (op.paymaster.as_mut(), est.paymaster_verification_gas_limit) {
        pm.verification_gas_limit = pm.verification_gas_limit.max(v);
    }
    // Margins over the estimate, within the sponsor's per-op cap (refused up front when over).
    let (v, c, p) = clamp_to_op_cap(
        kind,
        est.verification_gas_limit,
        est.call_gas_limit,
        est.pre_verification_gas
            .saturating_add(layout_zero_byte_gas(&op)),
        paymaster_gas(&op),
        intrinsic_gas(&op.call_data),
    )?;
    op.verification_gas_limit = v;
    op.call_gas_limit = c;
    op.pre_verification_gas = p;

    // 3. The sponsor signs exactly these limits (its digest covers them).
    let signed = sponsor.paymaster_data(&op, stack, &ctx)?;
    op.paymaster = Some(signed.paymaster);
    op.signature = Vec::new();
    op.check().map_err(|e| e.to_string())?;
    let pm: &PaymasterFields = op
        .paymaster
        .as_ref()
        .ok_or_else(|| "the sponsor returned no paymaster".to_string())?;
    let gas = op
        .verification_gas_limit
        .saturating_add(op.call_gas_limit)
        .saturating_add(pm.verification_gas_limit)
        .saturating_add(pm.post_op_gas_limit)
        .saturating_add(op.pre_verification_gas);
    if gas > MAX_OP_GAS {
        return Err(OpRefusal::Other(format!(
            "the sponsor's paymaster limits take this {} to {} gas, over the {} per-operation cap; nothing was signed or sent",
            kind.noun(),
            grouped(gas),
            grouped(MAX_OP_GAS)
        )));
    }
    let max_cost_wei = gas.saturating_mul(op.max_fee_per_gas);
    let hash = op_hash(&op, stack);
    Ok(PreparedOp {
        op,
        hash,
        deploying: !deployed,
        max_cost_wei,
    })
}

// ------------------------------------------------------------------------------ signing

/// EIP-191 `personal_sign` prehash of a 32-byte message (`toEthSignedMessageHash(bytes32)`).
pub fn eth_signed_message_hash(hash: &[u8; 32]) -> [u8; 32] {
    let mut b = Vec::with_capacity(60);
    b.extend_from_slice(b"\x19Ethereum Signed Message:\n32");
    b.extend_from_slice(hash);
    keccak(&b)
}

/// The address a 65-byte `r||s||v` (v 27/28) EIP-191 signature over `hash` recovers to, with the
/// same rules as OpenZeppelin's `ECDSA.tryRecover` (low s, v 27 or 28).
pub fn recover_personal(hash: &[u8; 32], sig: &[u8]) -> Result<[u8; 20], String> {
    use k256::ecdsa::{RecoveryId, Signature, VerifyingKey};
    let bad = || "the wallet signature is not a valid personal_sign signature".to_string();
    if sig.len() != 65 {
        return Err(bad());
    }
    let v = sig[64];
    if v != 27 && v != 28 {
        return Err(bad());
    }
    let s = Signature::from_slice(&sig[..64]).map_err(|_| bad())?;
    if s.normalize_s().is_some() {
        // A high-s signature: the account's ECDSA.tryRecover refuses it.
        return Err(bad());
    }
    let rid = RecoveryId::from_byte(v - 27).ok_or_else(bad)?;
    let vk = VerifyingKey::recover_from_prehash(&eth_signed_message_hash(hash), &s, rid)
        .map_err(|_| bad())?;
    let point = vk.to_encoded_point(false);
    let h = keccak(&point.as_bytes()[1..]);
    let mut a = [0u8; 20];
    a.copy_from_slice(&h[12..]);
    Ok(a)
}

/// The account signature for an approved op: the wallet's co-signature (from the member's
/// approved ceremony) must recover to the account's co-signer over `hash`; only then does the
/// ML-DSA-65 key sign, and its signature is checked as the 0x0123 precompile checks it.
pub fn complete_signature(
    key: &PqKey,
    account: &MemberAccount,
    hash: &[u8; 32],
    wallet_sig: &[u8],
) -> Result<Vec<u8>, String> {
    complete_signature_for(key, account, hash, wallet_sig, PqContext::UserOp)
}

/// [`complete_signature`] under any of the account's FIPS 204 contexts: `UserOp` for an op hash,
/// `Erc1271` for an ERC-1271 digest (the identity binding, `pq_account_binding`). The same rules:
/// the ML-DSA key signs only after the co-signature over the same 32 bytes recovers to the
/// account's co-signer.
pub fn complete_signature_for(
    key: &PqKey,
    account: &MemberAccount,
    hash: &[u8; 32],
    wallet_sig: &[u8],
    ctx: PqContext,
) -> Result<Vec<u8>, String> {
    let cosigner = account
        .config
        .signer_cosigners
        .first()
        .ok_or_else(|| "the account has no co-signer".to_string())?;
    if recover_personal(hash, wallet_sig)? != *cosigner {
        return Err(
            "the wallet signature is not from this account's co-signer; nothing was sent"
                .to_string(),
        );
    }
    if account.config.signers.first() != Some(&key.public_key_hash()) {
        return Err("the ML-DSA-65 member key on this device is not this account's signer".into());
    }
    let sig = key
        .sign_digest(ctx, hash)
        .map_err(|e| format!("the ML-DSA-65 signature failed: {e}"))?;
    if !verify_digest(key.public_key(), ctx.bytes(), hash, &sig) {
        return Err("the ML-DSA-65 signature did not verify; nothing was sent".into());
    }
    Ok(encode_signature(&[PqSigPart {
        index: 0,
        public_key: key.public_key().to_vec(),
        signature: sig.to_vec(),
        ecdsa: wallet_sig.to_vec(),
    }]))
}

#[cfg(test)]
#[path = "pq_member_account_tests.rs"]
mod tests;
