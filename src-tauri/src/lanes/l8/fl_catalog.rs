//! The signed round catalogue (L8-WP03, AR-E11.1/11.2): `GET /v1/rounds` from the coordinator,
//! read and verified before Train together lists anything.
//!
//! **Data source.** The coordinator's `GET /v1/rounds` body (citrate-compute-pool
//! `training-coordinator/src/fl_catalog.rs`, L8-WP20): `{"v":1,"rounds":[...],"issuedAt":N,
//! "sig":"0x..."}`. The trusted signer is the operator address of the network profile's
//! `flCoordinator` (L8-WP02), passed in by the caller; this module never picks an address.
//!
//! **Verification order.** Size cap ([`MAX_CATALOGUE_BYTES`]), then JSON, then the signature,
//! then the typed shape, then each entry's fields, then freshness. The signature is checked over
//! this module's own canonical form of the parsed body (object keys sorted by byte order at every
//! depth, no whitespace, strings escaped as `serde_json` does, integers only), and the typed parse
//! reads that same parsed value. So whatever a JSON parser does with odd input (duplicate keys,
//! say), what is shown is exactly what was signed. `sig` is EIP-191 over
//! `keccak256(canonical JSON without sig)`: 65 bytes `r || s || v`, `v` 27 or 28, low `s` only,
//! so each signed body has one accepted signature value. The raw bytes and the `sig` string can
//! still be spelled several ways (whitespace, `\u` escapes, hex case), so nothing may key a cache
//! or a seen-list on them; key on `issuedAt` and the parsed rounds.
//!
//! **Hybrid (L0-WP02k).** A classical signature is accepted only as half of a hybrid with
//! ML-DSA-65. Beside `sig`, the envelope carries `sigMldsa65`: `0x` + the 3309-byte FIPS 204
//! ML-DSA-65 signature, under context [`CATALOGUE_MLDSA_CTX`], over
//! `keccak256(canonical JSON without sig and sigMldsa65)`; `sig` is over that same body. The
//! ML-DSA-65 key is the profile's pinned `flCoordinator.operatorMldsaPub` (a separate key made on
//! the FL host, citrate-compute-pool `pq-keygen`). Both halves are required: no pinned key, a
//! missing half or a half that does not verify lists nothing. ML-DSA signatures are randomized, so
//! unlike `sig` the `sigMldsa65` value is not unique per body either.
//!
//! **Freshness.** The coordinator stamps `issuedAt` when it serves the list. A list older than
//! [`MAX_AGE_SECS`] or more than [`MAX_FUTURE_SECS`] ahead of this computer's clock is refused,
//! and so is a list older than the newest one this computer has already accepted for the network
//! (`newest_seen`). The caller (WP03b) persists it per profile as
//! `max(newest_seen, accepted.issued_at)`. A coordinator clock up to [`MAX_FUTURE_SECS`] fast
//! raises that floor, so after its clock is corrected its lists are refused as older for up to
//! that long. Within the first hour, before a newer list
//! has been seen, a captured list still verifies: freshness bounds replay, it does not end it.
//!
//! **Network binding.** The signed body names its `chainId` (citrate-compute-pool WP20b, core
//! #1070), and a list for any chain but the active profile's is refused. Each network's profile
//! still names its own operator key (a WP25 runbook rule), so a key compromise stays on one
//! network.
//!
//! **Terms.** Each round carries `terms`: `null` until the owner publishes the round's terms,
//! then `{url, sha256}`, a hash-pinned reference to that document (`valid_terms_url`, the same
//! rule and shared vector as the coordinator; any other field is refused). The catalogue never carries the terms
//! themselves, so no amount, schedule or pool reaches this module; the caller fetches the
//! document and checks its SHA-256 before showing it.
//!
//! **Display.** Titles are free text from the operator. Control characters and the invisible
//! and reordering characters of [`is_invisible`] are stripped, combining marks are capped (none
//! leading a title, at most [`MAX_MARKS`] on one letter), edges are trimmed, and the result is cut
//! to [`MAX_TITLE_CHARS`] characters without parting a letter from its marks. A title with no
//! letter left (outside the listed mark ranges) is refused. These are hand ranges for the common
//! cases, not full Unicode tables.
//!
//! **Group rounds** are shown only to members of the group: an entry's `groupHash` must equal
//! `keccak256(32-byte MLS group id)` of a group the member is in (`fl_market::group_hash`, the
//! same rule the WorkMarket group offers use). This is display filtering, not confidentiality:
//! `/v1/rounds` is public, so anyone can read a group round's title and hash. Closed rounds
//! (`closesAt` not after now) are not shown.
//!
//! **Size.** [`MAX_CATALOGUE_BYTES`] is checked on a body already in memory; the HTTP read
//! (WP03b) must cap the read itself at the same size.
//!
//! The HTTP read and the `fl_together_rounds` command come with the profile's operator address
//! (WP02); this slice (WP03a) is the verifier they call. The HTTP read and the
//! `fl_together_rounds` command are in `lanes::l8::fl_together` (WP03b).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha3::{Digest, Keccak256};

/// Largest catalogue body read (lane L8 3.1).
pub const MAX_CATALOGUE_BYTES: usize = 256 * 1024;
/// Oldest `issuedAt` accepted, in seconds before now.
pub const MAX_AGE_SECS: u64 = 3600;
/// Clock skew tolerated for an `issuedAt` ahead of this computer's clock.
pub const MAX_FUTURE_SECS: u64 = 600;
/// Longest title shown, in characters.
pub const MAX_TITLE_CHARS: usize = 120;
const CATALOGUE_VERSION: u64 = 1;
const EIP191_PREFIX: &[u8] = b"\x19Ethereum Signed Message:\n32";
/// The envelope field of the ML-DSA-65 half (citrate-compute-pool `SIG_MLDSA_FIELD`).
pub const SIG_MLDSA_FIELD: &str = "sigMldsa65";
/// FIPS 204 context of the catalogue's ML-DSA-65 signatures (citrate-compute-pool
/// `CATALOGUE_MLDSA_CTX`), so a signature made for any other purpose never verifies here.
pub const CATALOGUE_MLDSA_CTX: &[u8] = b"citrate-fl-catalogue/v1";
const MLDSA65_PK_LEN: usize = 1952;
const MLDSA65_SIG_LEN: usize = 3309;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoundKind {
    Group,
    Cooperative,
    Open,
}

/// One round, as the coordinator signs it (lane L8 3.1 `RoundCatalogEntry`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RoundCatalogEntry {
    pub round_id: String,
    pub title: String,
    pub kind: RoundKind,
    pub group_hash: Option<String>,
    pub base_model_sha256: String,
    pub start_adapter_sha256: String,
    pub data_class: String,
    pub lora_rank: u32,
    pub min_participants: u16,
    pub opens_at: u64,
    pub closes_at: u64,
    pub lease_hours: u64,
    pub frl_cluster_id: String,
    pub ordinal: u64,
    pub config_hash: String,
    pub terms: Option<RoundTerms>,
}

/// A hash-pinned reference to a round's published terms document. The catalogue carries only
/// where the document is and the SHA-256 to check it against: no amount, schedule or pool is on
/// this wire or in this module. `None` on an entry means the terms are not published yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoundTerms {
    pub url: String,
    pub sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct WireCatalogue {
    v: u64,
    chain_id: u64,
    rounds: Vec<RoundCatalogEntry>,
    issued_at: u64,
}

/// A verified catalogue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Catalogue {
    pub chain_id: u64,
    pub rounds: Vec<RoundCatalogEntry>,
    pub issued_at: u64,
}

/// Why no round is listed. Every variant lists nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogueError {
    TooLarge,
    NotJson,
    Unsigned,
    NotCanonical(String),
    BadSignature,
    WrongSigner,
    BadOperator,
    /// The profile pins no valid ML-DSA-65 key for the coordinator (fail closed).
    NoPqKey,
    /// The envelope has no ML-DSA-65 half (`sigMldsa65`).
    PqUnsigned,
    /// The ML-DSA-65 half does not verify under the pinned key.
    BadPqSignature,
    Version,
    Shape(String),
    Stale,
    FromFuture,
    Older,
    OtherChain,
}

impl CatalogueError {
    /// The words Train together shows.
    pub fn reason(&self) -> String {
        match self {
            Self::BadSignature
            | Self::WrongSigner
            | Self::Unsigned
            | Self::PqUnsigned
            | Self::BadPqSignature => {
                "the coordinator's list is not signed by Citrate's key for this network".into()
            }
            Self::BadOperator => "this network's coordinator key is not a valid address".into(),
            Self::NoPqKey => {
                "this network's coordinator has no post-quantum key pinned yet, so its list is not trusted".into()
            }
            Self::Stale => {
                "the coordinator's list is out of date; check this computer's clock".into()
            }
            Self::FromFuture => {
                "the coordinator's list is dated in the future; check this computer's clock".into()
            }
            Self::OtherChain => "the coordinator's list is for another network".into(),
            Self::Older => {
                "the coordinator sent an older list than one this computer already has".into()
            }
            Self::TooLarge => "the coordinator's list is too large".into(),
            Self::NotJson | Self::NotCanonical(_) | Self::Version | Self::Shape(_) => {
                "the coordinator's list is not in the expected form".into()
            }
        }
    }
}

fn keccak(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Keccak256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

/// Canonical JSON of `v` (module header). Refuses non-integer numbers.
pub fn canonical_json(v: &Value) -> Result<String, String> {
    let mut out = String::new();
    write_canonical(v, &mut out)?;
    Ok(out)
}

fn write_canonical(v: &Value, out: &mut String) -> Result<(), String> {
    match v {
        Value::Null | Value::Bool(_) | Value::String(_) => {
            out.push_str(&serde_json::to_string(v).map_err(|e| e.to_string())?)
        }
        Value::Number(n) => {
            if !(n.is_u64() || n.is_i64()) {
                return Err(format!("{n} is not an integer"));
            }
            out.push_str(&n.to_string());
        }
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(x, out)?;
            }
            out.push(']');
        }
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).map_err(|e| e.to_string())?);
                out.push(':');
                write_canonical(&o[k], out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

/// `keccak256(canonical JSON of body)`: the message of the ML-DSA-65 half (`body` without `sig`
/// and `sigMldsa65`).
pub fn envelope_inner_digest(body: &Value) -> Result<[u8; 32], String> {
    Ok(keccak(&[canonical_json(body)?.as_bytes()]))
}

fn eip191_digest(inner: &[u8; 32]) -> [u8; 32] {
    keccak(&[EIP191_PREFIX, inner])
}

/// The digest the operator signs for `body` (without `sig` and `sigMldsa65`). The verifier
/// computes it from the inner digest it also needs for the ML-DSA half; tests sign with this.
#[cfg_attr(not(test), allow(dead_code))]
pub fn envelope_digest(body: &Value) -> Result<[u8; 32], String> {
    Ok(eip191_digest(&envelope_inner_digest(body)?))
}

/// The pinned key: `0x` + exactly 1952 bytes of hex.
fn mldsa65_pub(raw: Option<&str>) -> Option<[u8; MLDSA65_PK_LEN]> {
    let h = raw?.strip_prefix("0x")?;
    if h.len() != MLDSA65_PK_LEN * 2 {
        return None;
    }
    hex::decode(h).ok()?.try_into().ok()
}

/// ML-DSA-65 verify of `sig_hex` (`0x` + 3309 bytes) over `digest` under [`CATALOGUE_MLDSA_CTX`].
fn verify_pq_half(pk: &[u8; MLDSA65_PK_LEN], digest: &[u8; 32], sig_hex: &str) -> bool {
    use libcrux_ml_dsa::ml_dsa_65::{verify, MLDSA65Signature, MLDSA65VerificationKey};
    let Some(h) = sig_hex.strip_prefix("0x") else {
        return false;
    };
    if h.len() != MLDSA65_SIG_LEN * 2 {
        return false;
    }
    let Some(sig) = hex::decode(h)
        .ok()
        .and_then(|b| <[u8; MLDSA65_SIG_LEN]>::try_from(b).ok())
    else {
        return false;
    };
    verify(
        &MLDSA65VerificationKey::new(*pk),
        digest,
        CATALOGUE_MLDSA_CTX,
        &MLDSA65Signature::new(sig),
    )
    .is_ok()
}

fn norm_address(s: &str) -> Option<String> {
    let h = s.strip_prefix("0x")?;
    (h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("0x{}", h.to_ascii_lowercase()))
}

/// Recover the signer of `digest`: 65 bytes, `v` 27 or 28, low `s`.
fn recover(digest: &[u8; 32], sig_hex: &str) -> Result<String, CatalogueError> {
    use k256::ecdsa::{RecoveryId, Signature, VerifyingKey};
    let h = sig_hex
        .strip_prefix("0x")
        .ok_or(CatalogueError::BadSignature)?;
    let raw = hex::decode(h).map_err(|_| CatalogueError::BadSignature)?;
    if raw.len() != 65 || !(raw[64] == 27 || raw[64] == 28) {
        return Err(CatalogueError::BadSignature);
    }
    let sig = Signature::from_slice(&raw[..64]).map_err(|_| CatalogueError::BadSignature)?;
    if sig.normalize_s().is_some() {
        return Err(CatalogueError::BadSignature);
    }
    let rec = RecoveryId::from_byte(raw[64] - 27).ok_or(CatalogueError::BadSignature)?;
    let vk = VerifyingKey::recover_from_prehash(digest, &sig, rec)
        .map_err(|_| CatalogueError::BadSignature)?;
    let enc = vk.to_encoded_point(false);
    let addr = keccak(&[&enc.as_bytes()[1..]]);
    Ok(format!("0x{}", hex::encode(&addr[12..])))
}

/// Most combining marks kept on one letter.
pub const MAX_MARKS: usize = 2;

/// Characters stripped from titles beside the C0/C1 controls: format characters and
/// default-ignorable code points (bidi marks, embeddings, overrides and isolates, zero-width
/// characters, the soft hyphen, variation selectors, Hangul and Mongolian fillers, tag
/// characters, interlinear annotation marks, the byte-order mark), and the line and paragraph
/// separators. None of them shows; the bidi ones can reorder what does, and tag characters can
/// carry hidden text an agent would read. The braille blank (U+2800) is stripped too: it shows
/// as nothing. Stripping the zero-width joiner splits joined emoji into their parts, an accepted
/// cost. Hand ranges, since this crate has no Unicode tables.
pub fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00ad}'
            | '\u{034f}'
            | '\u{0600}'..='\u{0605}'
            | '\u{061c}'
            | '\u{06dd}'
            | '\u{070f}'
            | '\u{0890}'..='\u{0891}'
            | '\u{08e2}'
            | '\u{115f}'..='\u{1160}'
            | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{2800}'
            | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}'
            | '\u{ffa0}'
            | '\u{fff0}'..='\u{fffb}'
            | '\u{110bd}'
            | '\u{110cd}'
            | '\u{13430}'..='\u{1343f}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}'
    )
}

/// Combining marks: the combining blocks (diacritics, extended, supplement, for symbols, half
/// marks) and the common Cyrillic, Hebrew, Arabic, Thai and kana marks. A mark outside these
/// ranges counts as a letter, so the cap is looser for it and a title of such marks alone is
/// shown.
fn is_combining(c: char) -> bool {
    matches!(
        c,
        '\u{0300}'..='\u{036f}'
            | '\u{0483}'..='\u{0489}'
            | '\u{0591}'..='\u{05bd}'
            | '\u{05bf}'
            | '\u{05c1}'..='\u{05c2}'
            | '\u{05c4}'..='\u{05c5}'
            | '\u{05c7}'
            | '\u{0610}'..='\u{061a}'
            | '\u{064b}'..='\u{065f}'
            | '\u{0670}'
            | '\u{06d6}'..='\u{06dc}'
            | '\u{06df}'..='\u{06e4}'
            | '\u{06e7}'..='\u{06e8}'
            | '\u{06ea}'..='\u{06ed}'
            | '\u{0e31}'
            | '\u{0e34}'..='\u{0e3a}'
            | '\u{0e47}'..='\u{0e4e}'
            | '\u{3099}'..='\u{309a}'
            | '\u{1ab0}'..='\u{1aff}'
            | '\u{1dc0}'..='\u{1dff}'
            | '\u{20d0}'..='\u{20ff}'
            | '\u{fe20}'..='\u{fe2f}'
    )
}

fn display_title(t: &str) -> Option<String> {
    // Letters with their kept marks: no mark before the first letter, at most MAX_MARKS after one.
    let mut clusters: Vec<Vec<char>> = Vec::new();
    for c in t.chars().filter(|c| !c.is_control() && !is_invisible(*c)) {
        if is_combining(c) {
            if let Some(last) = clusters.last_mut() {
                if last.len() <= MAX_MARKS && !last[0].is_whitespace() {
                    last.push(c);
                }
            }
        } else {
            clusters.push(vec![c]);
        }
    }
    let start = clusters.iter().position(|g| !g[0].is_whitespace())?;
    let end = clusters.iter().rposition(|g| !g[0].is_whitespace())? + 1;
    let mut out = String::new();
    let mut n = 0;
    for g in &clusters[start..end] {
        if n + g.len() > MAX_TITLE_CHARS {
            break;
        }
        n += g.len();
        out.extend(g);
    }
    let out = out.trim_end().to_string();
    (!out.is_empty()).then_some(out)
}

/// Longest terms URL accepted (the coordinator's own limit).
pub const MAX_TERMS_URL: usize = 512;

/// The terms link a member may be shown: `https`, a host, no user, password or port, no `\` or
/// `%` anywhere, printable ASCII, at most [`MAX_TERMS_URL`] bytes, and already in the form a URL
/// parser (`url::Url`, as browsers read it) gives back, so the host in the signed string is the
/// host a reader opens.
fn valid_terms_url(u: &str) -> bool {
    if u.len() > MAX_TERMS_URL
        || !u.bytes().all(|b| b.is_ascii_graphic())
        || u.contains('\\')
        || u.contains('%')
    {
        return false;
    }
    let Ok(p) = url::Url::parse(u) else {
        return false;
    };
    p.scheme() == "https"
        && p.host_str().is_some_and(|h| !h.is_empty())
        && p.username().is_empty()
        && p.password().is_none()
        && p.port().is_none()
        && p.as_str() == u
}

fn is_b32(s: &str) -> bool {
    s.strip_prefix("0x")
        .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn valid_data_class(s: &str) -> bool {
    (1..=48).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !s.starts_with('-')
        && !s.ends_with('-')
}

/// Check one signed entry's fields and normalize its hashes and title (also used for the round
/// detail's entry).
pub(crate) fn check_entry(e: &mut RoundCatalogEntry) -> Result<(), String> {
    let id = e.round_id.clone();
    let bad = |why: &str| format!("round {id}: {why}");
    for (name, v) in [
        ("roundId", &e.round_id),
        ("baseModelSha256", &e.base_model_sha256),
        ("startAdapterSha256", &e.start_adapter_sha256),
        ("frlClusterId", &e.frl_cluster_id),
        ("configHash", &e.config_hash),
    ] {
        if !is_b32(v) {
            return Err(bad(&format!("{name} is not 0x + 64 hex")));
        }
    }
    match (e.kind, &e.group_hash) {
        (RoundKind::Group, Some(g)) if is_b32(g) => {}
        (RoundKind::Group, _) => return Err(bad("a group round needs a valid groupHash")),
        (_, Some(_)) => return Err(bad("only a group round carries a groupHash")),
        (_, None) => {}
    }
    if !valid_data_class(&e.data_class) {
        return Err(bad("dataClass is not 1 to 48 of a-z, 0-9 and -"));
    }
    if !(1..=256).contains(&e.lora_rank) {
        return Err(bad("loraRank is not 1 to 256"));
    }
    if e.opens_at >= e.closes_at {
        return Err(bad("opensAt is not before closesAt"));
    }
    e.title = display_title(&e.title).ok_or_else(|| bad("the title has nothing to show"))?;
    // One spelling for every hash, so comparisons with locally computed hashes (group filter,
    // duplicates, model and adapter checks later) never miss on case.
    for h in [
        &mut e.round_id,
        &mut e.base_model_sha256,
        &mut e.start_adapter_sha256,
        &mut e.frl_cluster_id,
        &mut e.config_hash,
    ] {
        *h = h.to_ascii_lowercase();
    }
    e.group_hash = e.group_hash.as_ref().map(|g| g.to_ascii_lowercase());
    if let Some(t) = &mut e.terms {
        if !valid_terms_url(&t.url) {
            return Err(bad(
                "terms.url is not an https URL with a host and no credentials",
            ));
        }
        if !is_b32(&t.sha256) {
            return Err(bad("terms.sha256 is not 0x + 64 hex"));
        }
        t.sha256 = t.sha256.to_ascii_lowercase();
    }
    Ok(())
}

/// Check that `body` (at most [`MAX_CATALOGUE_BYTES`]) is a JSON object whose `sig` is
/// `operator`'s signature and whose `sigMldsa65` is the pinned `operator_mldsa_pub`'s, both over
/// the canonical JSON of the rest (module header), and return that rest. The catalogue and the
/// round detail (`fl_round_detail`, L8-WP12) are signed this way. No pinned key fails closed.
pub(crate) fn verify_signed(
    body: &[u8],
    operator: &str,
    operator_mldsa_pub: Option<&str>,
) -> Result<Value, CatalogueError> {
    let operator = norm_address(operator).ok_or(CatalogueError::BadOperator)?;
    let pq_key = mldsa65_pub(operator_mldsa_pub).ok_or(CatalogueError::NoPqKey)?;
    if body.len() > MAX_CATALOGUE_BYTES {
        return Err(CatalogueError::TooLarge);
    }
    let mut v: Value = serde_json::from_slice(body).map_err(|_| CatalogueError::NotJson)?;
    let obj = v.as_object_mut().ok_or(CatalogueError::Unsigned)?;
    let sig = match obj.remove("sig") {
        Some(Value::String(s)) => s,
        _ => return Err(CatalogueError::Unsigned),
    };
    let pq_sig = match obj.remove(SIG_MLDSA_FIELD) {
        Some(Value::String(s)) => s,
        _ => return Err(CatalogueError::PqUnsigned),
    };
    let inner = envelope_inner_digest(&v).map_err(CatalogueError::NotCanonical)?;
    let digest = eip191_digest(&inner);
    if recover(&digest, &sig)? != operator {
        return Err(CatalogueError::WrongSigner);
    }
    if !verify_pq_half(&pq_key, &inner, &pq_sig) {
        return Err(CatalogueError::BadPqSignature);
    }
    Ok(v)
}

/// Test-only ML-DSA-65 half (fixed test seeds; never a real key).
#[cfg(test)]
pub(crate) mod test_pq {
    use super::*;
    use std::sync::OnceLock;

    const SEED: [u8; 32] = [0x5au8; 32];

    fn keypair(seed: [u8; 32]) -> libcrux_ml_dsa::ml_dsa_65::MLDSA65KeyPair {
        libcrux_ml_dsa::ml_dsa_65::generate_key_pair(seed)
    }

    /// The test key's public half as the profile pins it (`0x` + 1952 bytes, lowercase).
    pub(crate) fn pub_hex() -> &'static str {
        static PK: OnceLock<String> = OnceLock::new();
        PK.get_or_init(|| {
            format!(
                "0x{}",
                hex::encode(keypair(SEED).verification_key.as_slice())
            )
        })
    }

    /// Add `sigMldsa65` over `body` (without `sig` / `sigMldsa65`) to `env`, with the test key.
    pub(crate) fn add_pq_half(body: &Value, env: &mut Value) {
        add_pq_half_with(body, env, SEED);
    }

    /// As [`add_pq_half`] with another seed.
    pub(crate) fn add_pq_half_with(body: &Value, env: &mut Value, seed: [u8; 32]) {
        let mut b = body.clone();
        if let Some(o) = b.as_object_mut() {
            o.remove("sig");
            o.remove(SIG_MLDSA_FIELD);
        }
        let d = envelope_inner_digest(&b).expect("canonical");
        let kp = keypair(seed);
        let sig =
            libcrux_ml_dsa::ml_dsa_65::sign(&kp.signing_key, &d, CATALOGUE_MLDSA_CTX, [0x11u8; 32])
                .expect("sign");
        env[SIG_MLDSA_FIELD] = Value::String(format!("0x{}", hex::encode(sig.as_slice())));
    }
}

/// Verify a `GET /v1/rounds` body against the network's `operator` address and pinned ML-DSA-65
/// key `operator_mldsa_pub` (both halves required, module header) at time `now`
/// (Unix seconds), for the active profile's `chain_id`. `newest_seen` is the `issuedAt` of the newest list already accepted for this
/// network (0 for none); an older list is refused. Returns every round, or an error and no rounds.
pub fn verify_catalogue(
    body: &[u8],
    operator: &str,
    operator_mldsa_pub: Option<&str>,
    chain_id: u64,
    now: u64,
    newest_seen: u64,
) -> Result<Catalogue, CatalogueError> {
    let v = verify_signed(body, operator, operator_mldsa_pub)?;
    let wire: WireCatalogue =
        serde_json::from_value(v).map_err(|e| CatalogueError::Shape(e.to_string()))?;
    if wire.v != CATALOGUE_VERSION {
        return Err(CatalogueError::Version);
    }
    if wire.chain_id != chain_id {
        return Err(CatalogueError::OtherChain);
    }
    let mut seen = BTreeSet::new();
    let mut rounds = wire.rounds;
    for e in &mut rounds {
        check_entry(e).map_err(CatalogueError::Shape)?;
        if !seen.insert(e.round_id.clone()) {
            return Err(CatalogueError::Shape(format!(
                "round {} is listed twice",
                e.round_id
            )));
        }
    }
    if wire.issued_at.saturating_add(MAX_AGE_SECS) < now {
        return Err(CatalogueError::Stale);
    }
    if wire.issued_at > now.saturating_add(MAX_FUTURE_SECS) {
        return Err(CatalogueError::FromFuture);
    }
    if wire.issued_at < newest_seen {
        return Err(CatalogueError::Older);
    }
    Ok(Catalogue {
        chain_id,
        rounds,
        issued_at: wire.issued_at,
    })
}

/// The rounds this member is shown at `now`: every open non-group round, and an open group round
/// only when its `groupHash` is the hash of one of `member_group_ids` (hex MLS group ids from
/// comms). A round whose `closesAt` is not after `now` is not shown.
pub fn rounds_for_member(
    c: &Catalogue,
    member_group_ids: &[String],
    now: u64,
) -> Vec<RoundCatalogEntry> {
    let mine: BTreeSet<String> = member_group_ids
        .iter()
        .filter_map(|g| crate::fl_market::group_hash(g))
        .collect();
    c.rounds
        .iter()
        .filter(|r| r.closes_at > now)
        .filter(|r| match r.kind {
            RoundKind::Group => r.group_hash.as_ref().is_some_and(|g| mine.contains(g)),
            RoundKind::Cooperative | RoundKind::Open => true,
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    include!("fl_catalog_tests.rs");
}
