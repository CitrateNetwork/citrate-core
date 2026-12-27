//! TOK1B (owner round 8 item 5): Core's clients for the two account-abstraction services a member
//! PQAccount's UserOp goes through.
//!
//! - **Sponsor** (citrate-bundler `sponsor/`, ERC-7677, behind `https://<bundler host>/paymaster`):
//!   `pm_getPaymasterStubData` (layout for gas estimation, nothing signed) and `pm_getPaymasterData`
//!   (the block-0 `Tok1bVerifyingPaymaster`'s ML-DSA-65 sponsorship), with the account's creation
//!   (`createAccount` calldata) in the context once the account is deployed.
//! - **Bundler** (citrate-bundler gate, `POST /rpc`, ERC-7769): `eth_supportedEntryPoints`,
//!   `eth_estimateUserOperationGas`, `eth_sendUserOperation`, `eth_getUserOperationReceipt`.
//!
//! **Data sources (Rule 7).** The endpoints and the four contract addresses come from the active
//! network profile's `pqAccounts` section (`network/profiles.json`, written at the genesis cut from
//! the ceremony book): [`AaStack::from_profile`]. Absent = the network has no PQ account stack and
//! every caller refuses with [`NO_AA_STACK`]. Every answer is read strictly (shape, width, size);
//! a sponsor that names another paymaster than the profile's is refused.
//!
//! **Transport.** Blocking `ureq` through Core's process TLS provider (L9-WP07: hybrid
//! X25519MLKEM768 first, TLS 1.3 only), `https` only (plain `http` only to a loopback devnet),
//! no redirects, bounded time and response size, and nothing at all while the build has no
//! network set (`rpc::check_rpc_allowed`). No credential is sent: the services' own limits apply.
//!
//! **Errors.** [`AaError::plain`] turns a refusal into one plain sentence for the member, with no
//! service code in it; [`AaError::detail`] is the service's own code and text, verbatim, for a
//! details or diagnostics field (SEND-FIX B8). [`AaError::explain`] is both in one line (the
//! error's `Display`; the mint card now takes the sentence and the detail apart). None of them claims what
//! happened to the op: the caller adds whether anything was signed or sent.

use std::cell::Cell;
use std::time::Duration;

use serde_json::{json, Value};

use super::aa_userop::{
    parse_address, parse_bytes, parse_quantity, parse_word, PaymasterFields, UserOp,
    MAX_FIELD_BYTES,
};
use crate::network_profile::PqAccounts;

/// The refusal when the active network has no PQ account stack.
pub const NO_AA_STACK: &str = "This network has no post-quantum account service (entry point, account factory, sponsor and bundler) in its profile, so Core cannot send account operations here. Nothing was signed or sent.";

/// The largest response Core reads from either service (a receipt with its logs is far smaller).
pub const MAX_RESPONSE_BYTES: u64 = 1024 * 1024;
/// Sponsor calls (the sponsor reads the chain and signs once).
pub const SPONSOR_TIMEOUT: Duration = Duration::from_secs(30);
/// Estimation and submission (the bundler simulates the whole op, STARK verify included).
pub const BUNDLER_TIMEOUT: Duration = Duration::from_secs(60);
/// One receipt poll.
pub const RECEIPT_TIMEOUT: Duration = Duration::from_secs(10);
/// The longest service message shown to the member.
const MAX_MESSAGE_CHARS: usize = 240;

// ------------------------------------------------------------------------------ the stack

/// The network's PQ account stack, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AaStack {
    pub chain_id: u64,
    /// EntryPoint v0.7.
    pub entry_point: [u8; 20],
    /// `PQAccountFactory` (citrate-chain#618).
    pub factory: [u8; 20],
    /// The `PQAccount` implementation the factory clones.
    pub implementation: [u8; 20],
    /// The block-0 `Tok1bVerifyingPaymaster`.
    pub paymaster: [u8; 20],
    pub bundler_url: String,
    pub sponsor_url: String,
}

fn profile_address(s: &str, name: &str) -> Result<[u8; 20], String> {
    let a = parse_address(&Value::from(s), name)
        .map_err(|_| format!("the network profile's {name} is not an address"))?;
    if a == [0u8; 20] {
        return Err(format!("the network profile's {name} is the zero address"));
    }
    Ok(a)
}

/// `https://<host>[...]`, or `http://` to a loopback devnet only. No user info in the URL.
pub fn check_endpoint_url(url: &str, name: &str) -> Result<(), String> {
    let bad = |why: &str| Err(format!("the network profile's {name} {why}"));
    let (scheme, rest) = match url.split_once("://") {
        Some(p) => p,
        None => return bad("is not a URL"),
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() {
        return bad("names no host");
    }
    if authority.contains('@') {
        return bad("must not carry credentials");
    }
    let host = if let Some(v6) = authority.strip_prefix('[') {
        v6.split(']').next().unwrap_or_default()
    } else {
        authority.split(':').next().unwrap_or_default()
    };
    if host.is_empty() {
        return bad("names no host");
    }
    match scheme {
        "https" => Ok(()),
        "http" if matches!(host, "127.0.0.1" | "localhost" | "::1") => Ok(()),
        "http" => bad("must use https (plain http only to this machine)"),
        _ => bad("must use https"),
    }
}

impl AaStack {
    /// The active profile's `pqAccounts`, or [`NO_AA_STACK`].
    pub fn from_profile(p: Option<&PqAccounts>, chain_id: Option<u64>) -> Result<AaStack, String> {
        let p = p.ok_or_else(|| NO_AA_STACK.to_string())?;
        let chain_id = chain_id.ok_or_else(|| {
            "the network profile names no chain id; Core cannot send account operations on it. Nothing was signed or sent.".to_string()
        })?;
        check_endpoint_url(&p.bundler_url, "bundlerUrl")?;
        check_endpoint_url(&p.sponsor_url, "sponsorUrl")?;
        Ok(AaStack {
            chain_id,
            entry_point: profile_address(&p.entry_point, "entryPoint")?,
            factory: profile_address(&p.factory, "factory")?,
            implementation: profile_address(&p.implementation, "implementation")?,
            paymaster: profile_address(&p.paymaster, "paymaster")?,
            bundler_url: p.bundler_url.clone(),
            sponsor_url: p.sponsor_url.clone(),
        })
    }
}

// ------------------------------------------------------------------------------ transport

/// The gate's header carrying a deployed PQAccount's creation proof (citrate-bundler
/// `gate/src/anon-sponsored.ts` CREATION_HEADER): its `createAccount(cfg, userSalt)` calldata.
pub const CREATION_HEADER: &str = "x-citrate-pq-account-creation";

/// One JSON POST with extra request headers: the HTTP status and the body (at most
/// `MAX_RESPONSE_BYTES`). Every transport must send `headers` (a dropped creation proof makes the
/// gate refuse a deployed account it has no memo for).
pub trait JsonRpcPost {
    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        timeout: Duration,
        headers: &[(&'static str, String)],
    ) -> Result<(u16, Vec<u8>), String>;
}

/// The production transport (ureq, the process TLS provider, no redirects, bounded).
pub struct UreqPost;

impl JsonRpcPost for UreqPost {
    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        timeout: Duration,
        headers: &[(&'static str, String)],
    ) -> Result<(u16, Vec<u8>), String> {
        crate::rpc::check_rpc_allowed().map_err(|e| e.to_string())?;
        check_endpoint_url(url, "service URL")?;
        let mut req = ureq::post(url)
            .config()
            .timeout_global(Some(timeout))
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .header("content-type", "application/json");
        for (k, v) in headers {
            req = req.header(*k, v.as_str());
        }
        let mut resp = req.send(body).map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        let bytes = resp
            .body_mut()
            .with_config()
            .limit(MAX_RESPONSE_BYTES)
            .read_to_vec()
            .map_err(|e| e.to_string())?;
        Ok((status, bytes))
    }
}

// ------------------------------------------------------------------------------ errors

/// Which service answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    Sponsor,
    Bundler,
}

impl Service {
    fn name(self) -> &'static str {
        match self {
            Service::Sponsor => "sponsor",
            Service::Bundler => "bundler",
        }
    }
}

/// A failed call. `message` is the service's text (untrusted; shown trimmed, never parsed further).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AaError {
    /// The service could not be reached (connection, TLS, timeout).
    Unreachable(Service, String),
    /// A non-JSON-RPC HTTP answer.
    Http(Service, u16),
    /// The service refused the request (a JSON-RPC error object).
    Rpc {
        service: Service,
        code: i64,
        message: String,
        retry_after_sec: Option<u64>,
    },
    /// The answer was not the shape ERC-7677 / ERC-7769 defines.
    BadResponse(Service, String),
}

fn clean(s: &str) -> String {
    let t: String = s
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_MESSAGE_CHARS)
        .collect();
    t.trim().to_string()
}

/// The member's sentence for a sponsor reason Core knows, or `None`. The reasons are
/// citrate-bundler's (`sponsor/src/sponsor.ts`, `calldata-policy.ts`, `account-origin.ts`,
/// `limits.ts` at f913725c); `aa_client_tests` holds the list and fails when one has no arm.
fn sponsor_reason_known(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "paymaster_paused" => {
            "Citrate's sponsor is paused right now, so it is not paying for operations"
        }
        "deposit_below_floor" | "daily_budget_spent" => {
            "Citrate's sponsor has used today's budget for paid operations"
        }
        "cost_above_cap" | "fee_above_attestor_ceiling" => {
            "the operation would cost more than the sponsor pays for one operation"
        }
        "op_gas_above_cap" => {
            "the operation needs more gas than the sponsor pays for one operation"
        }
        "zero_cost_op" => "the network quoted a zero gas price, which the sponsor does not sponsor",
        // PQ-SEND: the sponsor's answers for a member mint or a member's own WorkMarket call.
        "kyc_refused" => {
            "Citrate's sponsor pays for this only for a member whose identity check (KYC) is current"
        }
        "mint_would_revert" => {
            "the call would fail on the network (the sponsor simulated it), so the sponsor did not pay for it"
        }
        "mint_simulation_unavailable" => {
            "the sponsor could not check the call against the network right now"
        }
        "mint_call_malformed" => "the sponsor could not read the membership mint call",
        "mint_recipient_not_sender" => {
            "the sponsor pays for a membership mint only to the account that sends it"
        }
        "rate_limited" | "locked_out" => {
            "the sponsor is limiting requests from this account or address"
        }
        "chain_unavailable"
        | "limiter_unavailable"
        | "digest_mismatch"
        | "sign_failed"
        | "internal_error" => "the sponsor could not finish the request on its side",
        "chain_clock_drift" => {
            "the sponsor's clock and the network's clock disagree, so the sponsor did not sign"
        }
        "sponsor_key_mismatch" | "paymaster_entry_point_mismatch" => {
            "the sponsor's key or entry point does not match the network's paymaster"
        }
        "call_not_allowed"
        | "call_data_not_execute"
        | "value_on_contract_call"
        | "batch_too_large"
        | "call_data_too_large"
        | "transfer_recipient_not_pq_account"
        | "empty_call_data_without_deploy" => "the sponsor does not pay for this kind of call",
        "call_data_not_canonical" => "the sponsor could not read the call in the form Core sent it",
        "init_code_too_large" | "op_over_chain_size_cap" => {
            "the operation is larger than the network accepts"
        }
        "account_already_deployed"
        | "account_creation_required"
        | "account_not_a_factory_clone"
        | "account_not_deployed"
        | "factory_data_not_create_account"
        | "factory_not_block0"
        | "sender_not_factory_address" => {
            "the sponsor did not accept the account the operation comes from"
        }
        _ => return None,
    })
}

fn sponsor_reason(reason: &str) -> &'static str {
    sponsor_reason_known(reason).unwrap_or("the sponsor refused the operation")
}

/// The gate's own refusals (citrate-bundler `gate/src/server.ts` and `anon-sponsored.ts` at
/// f913725c). The gate answers with a JSON-RPC code shared by several reasons and names the reason
/// inside its message, so Core finds the reason word in the text. First match wins.
const GATE_REASONS: &[(&str, &str)] = &[
    (
        "duplicate_op",
        "this exact operation was already sent to the bundler",
    ),
    (
        "approval_resend_limit",
        "this operation was already sent to the bundler too many times",
    ),
    (
        "approval_not_charged",
        "the bundler has no record of the sponsor's approval for this operation",
    ),
    (
        "not_sponsored",
        "the bundler takes an operation from Core only when Citrate's sponsor pays for it",
    ),
    (
        "creation_proof_malformed",
        "the bundler could not check how your member account was created",
    ),
    (
        "factory_implementation_mismatch",
        "the bundler does not recognise this kind of member account on this network",
    ),
    (
        "sponsor_key_mismatch",
        "the sponsor's key does not match the network's paymaster",
    ),
    (
        "sponsor_signature_invalid",
        "the sponsor's approval did not verify at the bundler",
    ),
    (
        "sponsorship_window_closed",
        "the sponsor's approval had expired before the operation reached the bundler",
    ),
    (
        "sponsorship_not_yet_valid",
        "the sponsor's approval is not valid yet (the clocks disagree)",
    ),
    (
        "paymaster_refused",
        "the network's paymaster is paused or refused the operation",
    ),
    (
        "chain_unavailable",
        "the bundler could not reach the network to check the operation",
    ),
    (
        "limiter_unavailable",
        "the bundler could not check its request limits right now",
    ),
    (
        "op_hash_not_keyless",
        "the bundler does not hold this operation, so it cannot report on it",
    ),
    (
        "entry_point_not_ours",
        "the bundler does not serve this network's entry point",
    ),
    ("malformed_op", "the bundler could not read the operation"),
    (
        "simulation_unavailable",
        "the bundler could not check the call against the network right now",
    ),
    (
        "above the per-op cap",
        "the operation needs more gas than the sponsor pays for one operation",
    ),
    (
        "op size:",
        "the operation is larger than the network accepts",
    ),
    (
        "paymaster precheck",
        "the bundler's paymaster check refused the operation",
    ),
    (
        "upstream unreachable",
        "the bundler service behind Citrate's gate could not be reached",
    ),
    // A receipt read for an operation whose bundle the network refused (citrate-bundler,
    // `eth_getUserOperationReceipt` error -32004). The reason after the word is put into the
    // sentence by `bundle_refusal`; these rows are the sentence when the code is another one.
    (
        "op_dropped",
        "the network refused the operation and the bundler dropped it",
    ),
    (
        "bundle_refused",
        "the network refused the bundle that carried the operation, and the bundler will try again",
    ),
];

fn gate_reason(message: &str) -> Option<&'static str> {
    GATE_REASONS
        .iter()
        .find(|(word, _)| message.contains(word))
        .map(|(_, copy)| *copy)
}

/// The gate's reasons that mean an identical operation already went to the bundler.
const GATE_ALREADY_SENT: &[&str] = &["duplicate_op", "approval_resend_limit"];
/// The gate could not reach the bundler behind it (it may have timed out after the bundler took
/// the operation).
const GATE_UPSTREAM_UNREACHABLE: i64 = -32003;

/// The bundler's answer to a receipt read when the bundle that carried the operation was
/// refused by the network or the EntryPoint and the operation is in no block (citrate-bundler,
/// SEAM "a reason for an operation that was sent and not included").
pub const BUNDLE_REFUSED: i64 = -32004;
/// The message of [`BUNDLE_REFUSED`] is one of these words, a colon, then text. The word is
/// matched whole, with its colon: a longer word that starts the same way is not it.
const OP_DROPPED: &str = "op_dropped:";
const BUNDLE_RETRIED: &str = "bundle_refused:";
/// The bundler has no record of the operation. This is not a refusal and says nothing about
/// whether the operation was or will be included: Core reads it as "no answer".
const OP_UNKNOWN: &str = "op_unknown:";

/// What the bundler said about an operation it sent and the network refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendRefusal {
    /// The operation left the bundler's pool: it will not be sent again. False: the bundler
    /// still holds it and tries again with its next bundle.
    pub dropped: bool,
    /// The reason in the member's words (no code): what the network or the EntryPoint objected
    /// to, or that the reason is in the details when Core has no words for it.
    pub why: String,
}

/// The EntryPoint's and the node's refusal texts Core has words for (ERC-4337 EntryPoint v0.7
/// `AAxx` codes and the node's block gas refusal). Found by index search; first match wins.
const REFUSAL_REASONS: &[(&str, &str)] = &[
    (
        "AA25",
        "the account's next operation number was already used",
    ),
    ("AA22", "an approval in the operation had expired"),
    ("AA32", "the sponsor's approval had expired"),
    ("AA31", "the paymaster's deposit is too low to pay for it"),
    ("AA33", "the network's paymaster refused the operation"),
    (
        "AA34",
        "the sponsor's approval did not verify on the network",
    ),
    ("AA23", "the member account refused the operation"),
    ("AA24", "the member account's signature did not verify"),
    ("AA21", "the account could not cover the operation"),
    ("AA20", "the member account is not on the network"),
    (
        "AA10",
        "the member account already exists, so it cannot be created again",
    ),
    ("AA13", "the member account could not be created"),
    ("AA14", "the member account could not be created"),
    ("AA15", "the member account could not be created"),
    ("AA26", "the operation needed more gas than it declared"),
    ("AA36", "the operation needed more gas than it declared"),
    ("AA40", "the operation needed more gas than it declared"),
    ("AA41", "the operation needed more gas than it declared"),
    ("AA95", "the bundle ran out of gas"),
    ("AA50", "the paymaster's closing step failed"),
    ("AA51", "the operation cost more than was set aside for it"),
    (
        "gas limit",
        "the bundle needed more gas than one block allows",
    ),
];

/// The member's words for the text after the reason word of a [`BUNDLE_REFUSED`] answer.
fn refusal_reason(text: &str) -> &'static str {
    REFUSAL_REASONS
        .iter()
        .find(|(word, _)| text.contains(word))
        .map(|(_, copy)| *copy)
        .unwrap_or("the reason it gave is in the details")
}

/// A [`BUNDLE_REFUSED`] answer read into [`SendRefusal`], or `None` for a message that is
/// neither reason word with its colon ([`OP_UNKNOWN`] among them: it is not a refusal).
fn bundle_refusal(message: &str) -> Option<SendRefusal> {
    let (dropped, text) = match message.strip_prefix(OP_DROPPED) {
        Some(text) => (true, text),
        None => (false, message.strip_prefix(BUNDLE_RETRIED)?),
    };
    Some(SendRefusal {
        dropped,
        why: refusal_reason(text).to_string(),
    })
}

fn bundler_code(code: i64) -> &'static str {
    match code {
        -32001 => "the bundler requires an API key, which Core does not hold",
        -32002 => "the bundler's paymaster check refused the operation",
        -32003 => "the bundler service behind Citrate's gate could not be reached",
        -32004 => "the network refused the bundle that carried the operation",
        -32005 => "the bundler is limiting requests from this address",
        -32600 => "the bundler refused the request's size",
        -32601 => "the bundler does not offer this call",
        -32602 => "the bundler found a malformed field in the operation",
        -32500 => "the entry point or the account rejected the operation in simulation",
        -32501 => "the paymaster rejected the operation in simulation",
        -32502 => "the operation used a forbidden opcode in validation",
        -32503 => {
            "the sponsor's approval window had closed before the operation reached the bundler"
        }
        -32504 => "the bundler is throttling an address in the operation",
        -32505 => "an entity in the operation lacks the stake the bundler requires",
        -32507 => "the account's signature did not verify",
        -32508 => "the paymaster's deposit is too low to pay for the operation",
        -32521 => "the operation reverted when the bundler simulated it",
        _ => "the bundler refused the operation",
    }
}

impl AaError {
    /// The cause of a JSON-RPC refusal in the member's words, with the wait when one was given.
    fn rpc_cause(service: Service, code: i64, msg: &str, retry_after_sec: Option<u64>) -> String {
        let cause = match service {
            Service::Sponsor => match code {
                -32602 => "the sponsor found a malformed field in the operation",
                -32603 => "the sponsor could not finish the request on its side",
                _ => sponsor_reason(msg),
            },
            Service::Bundler if code == BUNDLE_REFUSED => {
                return match bundle_refusal(msg) {
                    Some(r) if r.dropped => format!(
                        "the network refused the operation and the bundler dropped it: {}",
                        r.why
                    ),
                    Some(r) => format!(
                        "the network refused the bundle that carried the operation ({}); the bundler still holds it and will try again",
                        r.why
                    ),
                    None if msg.starts_with(OP_UNKNOWN) => {
                        "the bundler has no record of the operation".to_string()
                    }
                    None => bundler_code(code).to_string(),
                };
            }
            Service::Bundler => gate_reason(msg).unwrap_or_else(|| bundler_code(code)),
        };
        let retry = retry_after_sec
            .map(|s| format!("; try again in {} min", s.div_ceil(60).max(1)))
            .unwrap_or_default();
        format!("{cause}{retry}")
    }

    /// One plain sentence for the member. No service code, HTTP status or transport text: those
    /// are [`Self::detail`].
    pub fn plain(&self) -> String {
        match self {
            AaError::Unreachable(s, _) => format!("Citrate's {} could not be reached", s.name()),
            AaError::Http(s, 413) => {
                format!("Citrate's {} refused the request as too large", s.name())
            }
            AaError::Http(s, 429) => format!("Citrate's {} is limiting requests", s.name()),
            AaError::Http(s, _) => format!("Citrate's {} answered with an error", s.name()),
            AaError::BadResponse(s, _) => {
                format!("Citrate's {} sent an answer Core cannot read", s.name())
            }
            AaError::Rpc {
                service,
                code,
                message,
                retry_after_sec,
            } => Self::rpc_cause(*service, *code, &clean(message), *retry_after_sec),
        }
    }

    /// The service's own code and text, verbatim (trimmed), for a details or diagnostics field.
    /// It is never part of the sentence the member reads first.
    pub fn detail(&self) -> String {
        match self {
            AaError::Unreachable(s, e) => format!("{}: unreachable: {}", s.name(), clean(e)),
            AaError::Http(s, code) => format!("{}: HTTP {code}", s.name()),
            AaError::BadResponse(s, e) => {
                format!("{}: unreadable answer: {}", s.name(), clean(e))
            }
            AaError::Rpc {
                service,
                code,
                message,
                ..
            } => format!("{}: {code} {}", service.name(), clean(message)),
        }
    }

    /// After `eth_sendUserOperation`: this failure does not say the operation was refused, so it
    /// may be on its way to a block (LASTWORK F-11). True for a lost or unreadable answer, for the
    /// gate losing the bundler behind it, and for the gate saying this exact operation was
    /// already sent. Every other JSON-RPC refusal means the bundler did not take it.
    pub fn outcome_unknown_on_send(&self) -> bool {
        match self {
            AaError::Rpc {
                service: Service::Bundler,
                code,
                message,
                ..
            } => {
                *code == GATE_UPSTREAM_UNREACHABLE
                    || GATE_ALREADY_SENT.iter().any(|w| message.contains(w))
            }
            AaError::Rpc { .. } => false,
            _ => true,
        }
    }

    /// After `eth_getUserOperationReceipt`: the bundler says the network refused the bundle that
    /// carried this operation ([`BUNDLE_REFUSED`]), with whether it dropped the operation and
    /// the reason in plain words. `None` for every other failure, and for a -32004 answer whose
    /// message starts with neither reason word (Core does not guess which it is).
    pub fn refused_after_send(&self) -> Option<SendRefusal> {
        match self {
            AaError::Rpc {
                service: Service::Bundler,
                code,
                message,
                ..
            } if *code == BUNDLE_REFUSED => bundle_refusal(&clean(message)),
            _ => None,
        }
    }

    /// The sentence and the service's code in one line, for a surface with no details field (the
    /// membership mint card, `membership_pq_mint`).
    pub fn explain(&self) -> String {
        match self {
            AaError::Unreachable(s, e) => {
                format!("Citrate's {} could not be reached ({})", s.name(), clean(e))
            }
            AaError::Http(s, 413) => format!(
                "Citrate's {} refused the request as too large (HTTP 413)",
                s.name()
            ),
            AaError::Http(s, 429) => {
                format!("Citrate's {} is limiting requests (HTTP 429)", s.name())
            }
            AaError::Http(s, code) => {
                format!("Citrate's {} answered HTTP {code}", s.name())
            }
            AaError::BadResponse(s, e) => format!(
                "Citrate's {} sent an answer Core cannot read ({})",
                s.name(),
                clean(e)
            ),
            AaError::Rpc { .. } => format!("{} ({})", self.plain(), self.detail()),
        }
    }
}

impl std::fmt::Display for AaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.explain())
    }
}

impl std::error::Error for AaError {}

// ------------------------------------------------------------------------------ the client

/// ERC-7677 context for the sponsor: the account's creation once it is deployed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SponsorContext {
    /// `createAccount(cfg, userSalt)` calldata (the op's `factoryData` before deployment).
    pub creation_factory_data: Option<Vec<u8>>,
}

impl SponsorContext {
    fn to_json(&self) -> Value {
        match &self.creation_factory_data {
            Some(fd) => json!({ "pqAccount": { "factoryData": format!("0x{}", hex::encode(fd)) } }),
            None => json!({}),
        }
    }
}

/// A sponsor answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sponsorship {
    pub paymaster: PaymasterFields,
    /// ERC-7677 `isFinal` on a stub (`Some(false)` = call `pm_getPaymasterData` next).
    pub is_final: Option<bool>,
}

/// `eth_estimateUserOperationGas`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GasEstimate {
    pub pre_verification_gas: u128,
    pub verification_gas_limit: u128,
    pub call_gas_limit: u128,
    pub paymaster_verification_gas_limit: Option<u128>,
}

/// `eth_getUserOperationReceipt`, the facts Core shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpReceipt {
    pub user_op_hash: [u8; 32],
    pub success: bool,
    pub actual_gas_cost: u128,
    pub transaction_hash: [u8; 32],
    pub block_number: u128,
}

/// The bundler's JSON-RPC code for "this operation has no receipt, and this is what I know"
/// (citrate-bundler `CitrateOps.ts`). The message starts with one word: [`no_receipt_standing`].
/// The same code as [`BUNDLE_REFUSED`], which the Wallet's send path reads with
/// [`AaError::refused_after_send`]; this is the mint card's reading of it.
const NO_RECEIPT_CODE: i64 = BUNDLE_REFUSED;

/// Where a sent operation stands, as the bundler tells it. An older bundler answers only a
/// receipt or `null`; a newer one also says why there is no receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpStanding {
    /// In a block.
    Included(OpReceipt),
    /// `null`: no receipt yet and nothing else to say.
    Waiting,
    /// `op_unknown`: this bundler has no record of the operation. Not a refusal and not an
    /// outcome: its record is in memory, so after a restart it answers this for an operation
    /// that can still be included.
    NoRecord { detail: String },
    /// `bundle_refused`: the last send was refused; the bundler still holds the operation and
    /// tries again.
    SendRefused { cause: &'static str, detail: String },
    /// `op_dropped`: the bundler no longer holds the operation and will not send it.
    Dropped { cause: &'static str, detail: String },
    /// The same code with a word this version does not know: nothing is claimed.
    Unexplained { detail: String },
}

/// The member's words for why an operation was not included. `text` is the node's or the
/// EntryPoint's own (free text after the bundler's word); it is matched, never shown.
fn not_included_cause(text: &str) -> &'static str {
    if text.contains("no longer valid") {
        "the sponsor's approval for it ran out before it was included"
    } else if text.contains("no longer in the mempool") {
        "it stopped being valid, or a newer operation from this account replaced it"
    } else if text.contains("EntryPoint refused") {
        "the network's entry point refused it"
    } else {
        "the network did not accept it"
    }
}

/// A failed receipt read that is in fact the bundler's account of an operation with no receipt,
/// or `None` for any other failure.
pub fn no_receipt_standing(e: &AaError) -> Option<OpStanding> {
    let AaError::Rpc {
        service: Service::Bundler,
        code: NO_RECEIPT_CODE,
        message,
        ..
    } = e
    else {
        return None;
    };
    let (word, text) = message.split_once(':').unwrap_or((message.as_str(), ""));
    let detail = e.detail();
    Some(match word.trim() {
        "op_unknown" => OpStanding::NoRecord { detail },
        "bundle_refused" => OpStanding::SendRefused {
            cause: not_included_cause(text),
            detail,
        },
        "op_dropped" => OpStanding::Dropped {
            cause: not_included_cause(text),
            detail,
        },
        _ => OpStanding::Unexplained { detail },
    })
}

/// One service's JSON-RPC client.
pub struct AaClient<P: JsonRpcPost> {
    post: P,
    url: String,
    service: Service,
    next_id: Cell<u64>,
}

fn hex0x(b: &[u8]) -> String {
    format!("0x{}", hex::encode(b))
}

impl<P: JsonRpcPost> AaClient<P> {
    pub fn sponsor(post: P, stack: &AaStack) -> Self {
        Self::new(post, stack.sponsor_url.clone(), Service::Sponsor)
    }

    pub fn bundler(post: P, stack: &AaStack) -> Self {
        Self::new(post, stack.bundler_url.clone(), Service::Bundler)
    }

    pub fn new(post: P, url: String, service: Service) -> Self {
        Self {
            post,
            url,
            service,
            next_id: Cell::new(1),
        }
    }

    fn bad(&self, why: impl Into<String>) -> AaError {
        AaError::BadResponse(self.service, why.into())
    }

    /// One JSON-RPC 2.0 call: the `result`, or the service's error object as [`AaError::Rpc`].
    pub fn call(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, AaError> {
        self.call_with(method, params, timeout, None)
    }

    /// [`Self::call`], with a deployed account's creation proof in [`CREATION_HEADER`] when
    /// `creation` is set (the gate admits an anonymous sponsored op from a deployed block-0-factory
    /// account only with that proof or its own memo of an earlier one, which lapses).
    pub fn call_with(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
        creation: Option<&[u8]>,
    ) -> Result<Value, AaError> {
        let headers: Vec<(&'static str, String)> = creation
            .map(|fd| vec![(CREATION_HEADER, hex0x(fd))])
            .unwrap_or_default();
        let id = self.next_id.get();
        self.next_id.set(id.wrapping_add(1));
        let body = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let bytes = serde_json::to_vec(&body).map_err(|e| self.bad(e.to_string()))?;
        let (status, resp) = self
            .post
            .post_json(&self.url, &bytes, timeout, &headers)
            .map_err(|e| AaError::Unreachable(self.service, e))?;
        let parsed: Option<Value> = serde_json::from_slice(&resp).ok();
        let Some(v) = parsed.filter(Value::is_object) else {
            return Err(if status == 200 {
                self.bad("not a JSON object")
            } else {
                AaError::Http(self.service, status)
            });
        };
        if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
            let code = err.get("code").and_then(Value::as_i64);
            let Some(code) = code else {
                return Err(if status == 200 {
                    self.bad("an error without a code")
                } else {
                    AaError::Http(self.service, status)
                });
            };
            return Err(AaError::Rpc {
                service: self.service,
                code,
                message: err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                retry_after_sec: err
                    .get("data")
                    .and_then(|d| d.get("retryAfterSec"))
                    .and_then(Value::as_u64),
            });
        }
        if status != 200 {
            return Err(AaError::Http(self.service, status));
        }
        if v.get("id").and_then(Value::as_u64) != Some(id) {
            return Err(self.bad("the answer is for another request"));
        }
        v.get("result")
            .cloned()
            .ok_or_else(|| self.bad("no result"))
    }

    /// `pm_supportedEntryPoints` (sponsor) or `eth_supportedEntryPoints` (bundler).
    pub fn supported_entry_points(&self) -> Result<Vec<[u8; 20]>, AaError> {
        let method = match self.service {
            Service::Sponsor => "pm_supportedEntryPoints",
            Service::Bundler => "eth_supportedEntryPoints",
        };
        let r = self.call(method, json!([]), SPONSOR_TIMEOUT)?;
        let arr = r
            .as_array()
            .ok_or_else(|| self.bad("supported entry points is not a list"))?;
        if arr.len() > 16 {
            return Err(self.bad("too many entry points"));
        }
        arr.iter()
            .map(|a| parse_address(a, "entry point").map_err(|e| self.bad(e)))
            .collect()
    }

    /// Refuses a service that does not serve the network's entry point.
    pub fn require_entry_point(&self, entry_point: &[u8; 20]) -> Result<(), AaError> {
        if self.supported_entry_points()?.contains(entry_point) {
            Ok(())
        } else {
            Err(self.bad(format!(
                "it does not serve the network's entry point {}",
                hex0x(entry_point)
            )))
        }
    }

    fn sponsorship(&self, r: &Value, stack: &AaStack) -> Result<Sponsorship, AaError> {
        let f = |k: &str| r.get(k).ok_or_else(|| self.bad(format!("{k} missing")));
        let address = parse_address(f("paymaster")?, "paymaster").map_err(|e| self.bad(e))?;
        if address != stack.paymaster {
            return Err(self.bad(format!(
                "it named paymaster {}, not the network's {}",
                hex0x(&address),
                hex0x(&stack.paymaster)
            )));
        }
        let paymaster = PaymasterFields {
            address,
            verification_gas_limit: parse_quantity(
                f("paymasterVerificationGasLimit")?,
                "paymasterVerificationGasLimit",
            )
            .map_err(|e| self.bad(e))?,
            post_op_gas_limit: parse_quantity(
                f("paymasterPostOpGasLimit")?,
                "paymasterPostOpGasLimit",
            )
            .map_err(|e| self.bad(e))?,
            data: parse_bytes(f("paymasterData")?, "paymasterData", MAX_FIELD_BYTES)
                .map_err(|e| self.bad(e))?,
        };
        let is_final = match r.get("isFinal") {
            None | Some(Value::Null) => None,
            Some(Value::Bool(b)) => Some(*b),
            Some(_) => return Err(self.bad("isFinal is not a boolean")),
        };
        Ok(Sponsorship {
            paymaster,
            is_final,
        })
    }

    fn pm_params(&self, op: &UserOp, stack: &AaStack, ctx: &SponsorContext) -> Value {
        json!([
            op.to_rpc(),
            hex0x(&stack.entry_point),
            format!("0x{:x}", stack.chain_id),
            ctx.to_json(),
        ])
    }

    /// `pm_getPaymasterStubData`: the paymaster fields' layout for gas estimation (unsigned).
    pub fn paymaster_estimate_fields(
        &self,
        op: &UserOp,
        stack: &AaStack,
        ctx: &SponsorContext,
    ) -> Result<Sponsorship, AaError> {
        let r = self.call(
            "pm_getPaymasterStubData",
            self.pm_params(op, stack, ctx),
            SPONSOR_TIMEOUT,
        )?;
        self.sponsorship(&r, stack)
    }

    /// `pm_getPaymasterData`: the sponsor's signed paymaster fields for exactly this op.
    pub fn paymaster_data(
        &self,
        op: &UserOp,
        stack: &AaStack,
        ctx: &SponsorContext,
    ) -> Result<Sponsorship, AaError> {
        let r = self.call(
            "pm_getPaymasterData",
            self.pm_params(op, stack, ctx),
            SPONSOR_TIMEOUT,
        )?;
        self.sponsorship(&r, stack)
    }

    /// `eth_estimateUserOperationGas` without a creation proof (tests).
    #[cfg(test)]
    pub fn estimate_gas(&self, op: &UserOp, stack: &AaStack) -> Result<GasEstimate, AaError> {
        self.estimate_gas_for(op, stack, None)
    }

    /// `eth_estimateUserOperationGas`, with the sender's creation proof (`createAccount` calldata) when the
    /// account is already deployed ([`Self::call_with`]).
    pub fn estimate_gas_for(
        &self,
        op: &UserOp,
        stack: &AaStack,
        creation: Option<&[u8]>,
    ) -> Result<GasEstimate, AaError> {
        let r = self.call_with(
            "eth_estimateUserOperationGas",
            json!([op.to_rpc(), hex0x(&stack.entry_point)]),
            BUNDLER_TIMEOUT,
            creation,
        )?;
        let q = |k: &str| {
            r.get(k)
                .ok_or_else(|| self.bad(format!("{k} missing")))
                .and_then(|v| parse_quantity(v, k).map_err(|e| self.bad(e)))
        };
        Ok(GasEstimate {
            pre_verification_gas: q("preVerificationGas")?,
            verification_gas_limit: q("verificationGasLimit")?,
            call_gas_limit: q("callGasLimit")?,
            paymaster_verification_gas_limit: match r.get("paymasterVerificationGasLimit") {
                None | Some(Value::Null) => None,
                Some(v) => Some(
                    parse_quantity(v, "paymasterVerificationGasLimit").map_err(|e| self.bad(e))?,
                ),
            },
        })
    }

    /// `eth_sendUserOperation` without a creation proof (tests).
    #[cfg(test)]
    pub fn send(&self, op: &UserOp, stack: &AaStack) -> Result<[u8; 32], AaError> {
        self.send_for(op, stack, None)
    }

    /// `eth_sendUserOperation`: the userOpHash the bundler accepted. With the sender's creation proof when the account is already deployed
    /// ([`Self::call_with`]).
    pub fn send_for(
        &self,
        op: &UserOp,
        stack: &AaStack,
        creation: Option<&[u8]>,
    ) -> Result<[u8; 32], AaError> {
        let r = self.call_with(
            "eth_sendUserOperation",
            json!([op.to_rpc(), hex0x(&stack.entry_point)]),
            BUNDLER_TIMEOUT,
            creation,
        )?;
        parse_word(&r, "userOpHash").map_err(|e| self.bad(e))
    }

    /// [`Self::receipt`], with the bundler's account of an operation that has no receipt read as
    /// a standing instead of a failed read. Any other failure stays an error.
    pub fn standing(&self, user_op_hash: &[u8; 32]) -> Result<OpStanding, AaError> {
        match self.receipt(user_op_hash) {
            Ok(Some(r)) => Ok(OpStanding::Included(r)),
            Ok(None) => Ok(OpStanding::Waiting),
            Err(e) => no_receipt_standing(&e).ok_or(e),
        }
    }

    /// `eth_getUserOperationReceipt`: `None` while the op is not yet in a block.
    pub fn receipt(&self, user_op_hash: &[u8; 32]) -> Result<Option<OpReceipt>, AaError> {
        self.receipt_for(user_op_hash, None)
    }

    /// When a local sponsored call is known, bind every supplied receipt field to it.
    /// Some older bundlers omit optional metadata. A contradiction is never an omission.
    pub(super) fn receipt_for(
        &self,
        user_op_hash: &[u8; 32],
        sponsored: Option<(&AaStack, &str, &str)>,
    ) -> Result<Option<OpReceipt>, AaError> {
        let r = self.call(
            "eth_getUserOperationReceipt",
            json!([hex0x(user_op_hash)]),
            RECEIPT_TIMEOUT,
        )?;
        if r.is_null() {
            return Ok(None);
        }
        let get = |v: &Value, k: &str| -> Result<Value, AaError> {
            v.get(k)
                .cloned()
                .ok_or_else(|| self.bad(format!("{k} missing")))
        };
        let success = get(&r, "success")?
            .as_bool()
            .ok_or_else(|| self.bad("success is not a boolean"))?;
        let inner = get(&r, "receipt")?;
        let answered =
            parse_word(&get(&r, "userOpHash")?, "userOpHash").map_err(|e| self.bad(e))?;
        if answered != *user_op_hash {
            return Err(self.bad(format!(
                "it answered with another operation's receipt ({})",
                hex0x(&answered)
            )));
        }
        if let Some((stack, account, nonce)) = sponsored {
            let sender =
                parse_address(&Value::from(account), "account").map_err(|e| self.bad(e))?;
            for (object, name, expected) in [
                (&r, "sender", sender),
                (&r, "paymaster", stack.paymaster),
                (&r, "entryPoint", stack.entry_point),
                (&inner, "to", stack.entry_point),
            ] {
                if let Some(v) = object.get(name) {
                    if parse_address(v, name).map_err(|e| self.bad(e))? != expected {
                        return Err(
                            self.bad(format!("receipt {name} does not match the sponsored call"))
                        );
                    }
                }
            }
            if let Some(v) = r.get("nonce") {
                // A UserOperation nonce can be a full 256-bit word, with or without padding.
                let digits = v
                    .as_str()
                    .and_then(|s| s.strip_prefix("0x"))
                    .filter(|s| {
                        !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
                    })
                    .ok_or_else(|| self.bad("receipt nonce is not a hex quantity"))?;
                if !format!("0x{digits:0>64}").eq_ignore_ascii_case(nonce) {
                    return Err(self.bad("receipt nonce does not match the sponsored call"));
                }
            }
            if let Some(v) = inner.get("status") {
                if parse_quantity(v, "status").map_err(|e| self.bad(e))? != 1 {
                    return Err(self.bad("the transaction carrying the operation did not succeed"));
                }
            }
        }
        let transaction_hash = parse_word(&get(&inner, "transactionHash")?, "transactionHash")
            .map_err(|e| self.bad(e))?;
        let block_number =
            parse_quantity(&get(&inner, "blockNumber")?, "blockNumber").map_err(|e| self.bad(e))?;
        if transaction_hash == answered || transaction_hash == [0; 32] || block_number == 0 {
            return Err(self.bad("the receipt has no distinct mined transaction"));
        }
        Ok(Some(OpReceipt {
            user_op_hash: answered,
            success,
            actual_gas_cost: parse_quantity(&get(&r, "actualGasCost")?, "actualGasCost")
                .map_err(|e| self.bad(e))?,
            transaction_hash,
            block_number,
        }))
    }
}

#[cfg(test)]
#[path = "aa_client_tests.rs"]
mod tests;
