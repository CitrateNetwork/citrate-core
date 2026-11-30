//! L6-WP16b (part 1): the desktop side of the LinkedIn link. The identity relay
//! (`auth.citrate.ai/oauth/linkedin/callback`, citrate-identity L6-WP16a) returns a signed social
//! assertion to the loopback instead of a handle; Core records a LinkedIn link only from an
//! assertion that verifies here.
//!
//! Data source (Rule 7): the loopback callback's query (`state`, `assertion`) and the identity
//! authority's published JWKS (`https://auth.citrate.ai/jwks`), read by the caller.
//!
//! A link is accepted only when every check holds:
//! - header `typ` is exactly [`ASSERTION_TYP`], `alg` is RS256, and `kid` names exactly one RSA
//!   signing key in the JWKS (no first-key fallback, no `none`, no HMAC);
//! - the signature verifies under that key;
//! - `iss` is [`ISSUER`] and `aud` is exactly the string [`ASSERTION_AUD`] (an OIDC ID token
//!   carries the client id as its audience, so it never passes here);
//! - `iat` is not in the future, `exp` is after `now`, and the lifetime is at most
//!   [`ASSERTION_MAX_LIFETIME_S`] (each with [`LEEWAY_S`] of clock skew);
//! - `network` is `linkedin`, `state_hash` is base64url SHA-256 of the state this desktop
//!   generated for the link, and `sub` and `handle` are non-empty and bounded.
//!
//! A callback that carries a bare `handle` or `sub` is refused whatever else it holds.
//!
//! Part 2 of the WP wires this into `social.rs` (`do_link` gains the LinkedIn relay branch and the
//! loopback capture of `state` and `assertion`); until then only the tests call it, hence the
//! dead-code allowance (the same one `agent_runtime_ipc.rs` carries).
#![cfg_attr(not(test), allow(dead_code))]

use base64::Engine as _;
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use serde::Deserialize;
use sha2::{Digest, Sha256};

pub const ASSERTION_TYP: &str = "citrate-social-assertion+jwt";
pub const ASSERTION_AUD: &str = "citrate-core-social";
pub const ASSERTION_MAX_LIFETIME_S: u64 = 300;
pub const LEEWAY_S: u64 = 30;
pub const ISSUER: &str = "https://auth.citrate.ai";
pub const JWKS_URL: &str = "https://auth.citrate.ai/jwks";
/// The longest handle kept (the relay's own bound).
pub const MAX_HANDLE: usize = 256;

/// What a verified assertion says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedAssertion {
    pub sub: String,
    pub handle: String,
}

#[derive(Deserialize)]
struct Claims {
    sub: String,
    aud: serde_json::Value,
    handle: String,
    network: String,
    state_hash: String,
    iat: u64,
    exp: u64,
}

#[derive(Deserialize)]
struct Jwk {
    kty: String,
    #[serde(default)]
    kid: Option<String>,
    #[serde(default)]
    alg: Option<String>,
    #[serde(default, rename = "use")]
    use_: Option<String>,
    #[serde(default)]
    n: Option<String>,
    #[serde(default)]
    e: Option<String>,
}

#[derive(Deserialize)]
struct Jwks {
    keys: Vec<Jwk>,
}

/// base64url(SHA-256(state)), no padding (the relay's `socialStateHash`).
pub fn state_hash(state: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(state.as_bytes()))
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// The one RSA signing key the JWKS publishes under `kid`.
fn key_for(jwks_json: &str, kid: &str) -> Result<DecodingKey, String> {
    let jwks: Jwks =
        serde_json::from_str(jwks_json).map_err(|_| "the identity key set is unreadable")?;
    let mut found = jwks.keys.iter().filter(|k| k.kid.as_deref() == Some(kid));
    let (Some(k), None) = (found.next(), found.next()) else {
        return Err("the assertion names no single published key".into());
    };
    if k.kty != "RSA"
        || k.alg.as_deref().is_some_and(|a| a != "RS256")
        || k.use_.as_deref().is_some_and(|u| u != "sig")
    {
        return Err("the published key is not an RS256 signing key".into());
    }
    let (Some(n), Some(e)) = (k.n.as_deref(), k.e.as_deref()) else {
        return Err("the published key is incomplete".into());
    };
    DecodingKey::from_rsa_components(n, e).map_err(|_| "the published key is malformed".into())
}

/// Verifies `jws` for the link this desktop started with `expected_state`, at `now_s`.
pub fn verify(
    jws: &str,
    jwks_json: &str,
    expected_state: &str,
    now_s: u64,
) -> Result<VerifiedAssertion, String> {
    let header =
        jsonwebtoken::decode_header(jws).map_err(|_| "the assertion is malformed".to_string())?;
    if header.typ.as_deref() != Some(ASSERTION_TYP) {
        return Err("the assertion has the wrong type".into());
    }
    if header.alg != Algorithm::RS256 {
        return Err("the assertion is not RS256".into());
    }
    let kid = header.kid.ok_or("the assertion names no key")?;
    let key = key_for(jwks_json, &kid)?;
    let mut v = Validation::new(Algorithm::RS256);
    v.set_audience(&[ASSERTION_AUD]);
    v.set_issuer(&[ISSUER]);
    v.set_required_spec_claims(&["exp", "iat", "iss", "aud", "sub"]);
    // Time is checked below against the caller's clock.
    v.validate_exp = false;
    v.validate_nbf = false;
    let c = jsonwebtoken::decode::<Claims>(jws, &key, &v)
        .map_err(|_| "the assertion does not verify".to_string())?
        .claims;
    if c.aud != serde_json::Value::String(ASSERTION_AUD.into()) {
        return Err("the assertion is for another audience".into());
    }
    if c.iat > now_s.saturating_add(LEEWAY_S) {
        return Err("the assertion is from the future".into());
    }
    if c.exp.saturating_add(LEEWAY_S) <= now_s {
        return Err("the assertion has expired".into());
    }
    if c.exp <= c.iat || c.exp - c.iat > ASSERTION_MAX_LIFETIME_S {
        return Err("the assertion lives too long".into());
    }
    if c.network != "linkedin" {
        return Err("the assertion is for another network".into());
    }
    if !ct_eq(
        c.state_hash.as_bytes(),
        state_hash(expected_state).as_bytes(),
    ) {
        return Err("the assertion belongs to another link".into());
    }
    let handle = c.handle.trim();
    if c.sub.is_empty()
        || handle.is_empty()
        || handle.chars().count() > MAX_HANDLE
        || handle.chars().any(char::is_control)
    {
        return Err("the assertion holds no usable handle".into());
    }
    Ok(VerifiedAssertion {
        sub: c.sub,
        handle: handle.to_string(),
    })
}

/// The assertion in a loopback callback's query pairs: exactly one `assertion`, and no bare
/// `handle` or `sub` (a URL never carries the handle the desktop records).
pub fn assertion_from_query(pairs: &[(String, String)]) -> Result<String, String> {
    if pairs.iter().any(|(k, _)| k == "handle" || k == "sub") {
        return Err("the callback carries an unsigned handle; it is refused".into());
    }
    let mut a = pairs.iter().filter(|(k, _)| k == "assertion");
    match (a.next(), a.next()) {
        (Some((_, v)), None) if !v.is_empty() => Ok(v.clone()),
        _ => Err("the callback carries no single assertion".into()),
    }
}

#[cfg(test)]
#[path = "social_assertion_tests.rs"]
mod tests;
