//! citrate-core — OIDC loopback sign-in (CORE-A3). @rule8 · T1 auth surface.
//!
//! Turns the honest `Unavailable` `auth` seam into a real RFC 8252 loopback
//! Authorization-Code + PKCE (S256) flow against auth.citrate.ai (the
//! `citrate-core` client). A3 is AUTH ONLY — per CLAUDE.md rule 3 there are **no
//! signing / wallet / UserOp code paths here** (that is B1). This module never
//! holds or touches a wallet key.
//!
//! ## Flow (A3.1)
//! 1. `auth_login` fetches the authority discovery document
//!    (`${issuer}/.well-known/openid-configuration`, HTTPS + cert-verified),
//!    verifies its `issuer` equals the hardcoded trust anchor
//!    (`https://auth.citrate.ai` — no attacker-authority swap), and derives the
//!    `authorization`/`token`/`userinfo`/`jwks` endpoints from it (the authority
//!    serves `/auth`, `/token`, `/me`, `/jwks` — NOT the OIDC-default paths). It
//!    then binds a single-use loopback listener on `127.0.0.1:<random>`
//!    (RFC 8252 — never `0.0.0.0`), mints a PKCE verifier + `state` + `nonce`,
//!    builds the authorization URL (`code_challenge_method=S256`, scope
//!    `openid profile wallet kyc offline_access`,
//!    `redirect_uri=http://127.0.0.1:<port>/auth/callback`), and opens the system
//!    browser (native GIO on Linux, tauri-plugin-opener elsewhere).
//! 2. The listener accepts ONE callback, parses `code`+`state` from the request
//!    line, validates `state` (CSRF — ADV-1/ADV-6), then closes. A bind-timeout
//!    fails closed and releases the port (ADV-10).
//! 3. `code` is exchanged at `/token` with the `code_verifier` (PKCE — ADV-2).
//!    The returned `id_token` is validated (nonce/iss/aud/exp/signature via the
//!    authority JWKS — ADV-7). The authority signs **RS256** (JWKS RSA key); the
//!    accepted algs are driven by discovery's
//!    `id_token_signing_alg_values_supported` ∩ what we can verify, and
//!    `header.alg` is gated to the matched JWKS key's alg (OIDC-1 alg-pin held).
//!
//! ## Token custody (A3.2 — mirrors A2's I-2 boundary)
//! - The rotating **refresh token → the A2 custody vault** (slot `oidc-refresh`,
//!   via the in-process `custody_put`/`custody_get`, NEVER an invoke). It
//!   survives an app restart so `auth_refresh` is silent.
//! - The **access token + expiry live in memory only** (this module's `Session`).
//! - **No token ever crosses the invoke boundary.** `auth_status` returns only
//!   claim-derived flags (signedIn / tier / org / role / kycStatus / walletAddr).
//!   The refresh token is never logged nor placed in any error string (ADV-8/9).

use crate::secret::SecretString;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use crate::custody::{CustodyError, CustodyVault};

#[cfg(target_os = "linux")]
#[path = "oidc_linux.rs"]
mod linux_browser;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// The custody vault slot holding the rotating refresh token (A3.2). Its bytes
/// NEVER leave the Rust process (in-process `custody_get`, never an invoke).
pub const REFRESH_SLOT: &str = "oidc-refresh";

/// The OAuth scope A3 requests: identity + the wallet/kyc/entitlement claims and
/// a refresh token (`offline_access`).
const SCOPE: &str = "openid profile wallet kyc offline_access";
/// The `prompt` the authorize request carries. OpenID Connect Core 11: an authorization server
/// ignores `offline_access` unless `prompt` contains `consent`, so without it the token answer
/// has no refresh token and the session ends with the access token (one hour, or a restart).
/// Citrate's identity service grants consent to its own first-party clients without a page, and
/// shows this client the sign-in page on every request, so the member sees no extra step.
const PROMPT: &str = "consent";

/// PKCE code-challenge method. **S256 only** — `plain` is never offered or
/// accepted (ADV-3).
const CODE_CHALLENGE_METHOD: &str = "S256";

/// How long the loopback listener waits for the browser callback before failing
/// closed and releasing the port (ADV-10).
const CALLBACK_TIMEOUT: Duration = Duration::from_secs(300);
/// Per-request deadline for the OIDC HTTP client (discovery / token / userinfo). The chain RPC got a
/// timeout in #206 but this client did not, so a stale/rotated refresh token or a slow authority made
/// `auth_refresh`/`auth_userinfo` hang with no bound. Bound them so they fail fast instead — critical
/// now that these run at launch (a returning user's silent refresh). Generous enough that a real,
/// slightly-slow authority still completes.
const OIDC_HTTP_TIMEOUT: Duration = Duration::from_secs(15);

/// Read cap on the single callback request so a malicious/oversized request
/// cannot exhaust memory. A real OIDC callback line is a few hundred bytes.
const MAX_CALLBACK_BYTES: usize = 8 * 1024;

// ---------------------------------------------------------------------------
// Authority endpoint config
// ---------------------------------------------------------------------------

/// The OIDC authority TRUST ANCHOR + the `citrate-core` client id. This holds the
/// hardcoded prod `issuer` (never derived from the wire) and the discovery URL;
/// the actual protocol endpoints (authorization/token/userinfo/jwks) are NOT
/// guessed — they are fetched from the discovery document at login/refresh and
/// gated so the discovery `issuer` equals this `issuer` (no attacker-authority
/// swap). Tests inject the mock authority's base URL + discovery URL.
#[derive(Debug, Clone)]
pub struct AuthorityConfig {
    /// The discovery document URL (`${issuer}/.well-known/openid-configuration`).
    /// Fetched over HTTPS (cert-verified) at login/refresh.
    pub discovery: String,
    /// The `/kyc/start` seam URL. Not part of the OIDC discovery document, so it
    /// is derived from the issuer directly (S2 browser-open only, not a protocol
    /// endpoint).
    pub kyc_start: String,
    /// `POST /kyc/handoff` — the AUTHENTICATED hand-off mint (citrate-identity #85).
    /// The app proves its subject with the access token it already holds and gets
    /// back a single-use, subject-bound URL. Not in discovery; derived from the
    /// issuer like `kyc_start`.
    pub kyc_handoff: String,
    /// The hardcoded production issuer — the TRUST ANCHOR. The discovery `issuer`
    /// MUST equal this or the whole flow fails closed (no endpoint is trusted from
    /// an authority whose issuer we did not pin).
    pub issuer: String,
    pub client_id: String,
    /// The identity authority's ML-DSA-65 token key(s), pinned in the build
    /// (CONSUMER-VERIFIERS, owner R6.1/R7.7): `<kid>:<base64url key>[,<kid>:<key>]`, parsed by
    /// `citrate_pqc::jws::PqPinSet`. Production is [`crate::identity_pq_pin::IDENTITY_PQ_PIN`];
    /// empty refuses every id_token ([`AuthError::IdentityPqNotPinned`]).
    pub identity_pq_pin: String,
}

impl AuthorityConfig {
    /// Production authority (auth.citrate.ai). The endpoints are NOT hardcoded
    /// here anymore — they come from discovery (the authority serves `/auth`,
    /// `/token`, `/me`, `/jwks`, NOT the OIDC-default paths). We hardcode only the
    /// discovery URL, the issuer trust anchor, the client id, and the kyc seam.
    /// `allow(dead_code)`: only exercised by a Tauri build; the mock drives CI.
    #[allow(dead_code)]
    pub fn production() -> Self {
        let base = "https://auth.citrate.ai";
        AuthorityConfig {
            discovery: format!("{base}/.well-known/openid-configuration"),
            kyc_start: format!("{base}/kyc/start"),
            kyc_handoff: format!("{base}/kyc/handoff"),
            issuer: base.to_string(),
            client_id: "citrate-core".to_string(),
            identity_pq_pin: crate::identity_pq_pin::IDENTITY_PQ_PIN.to_string(),
        }
    }
}

/// The OIDC protocol endpoints resolved FROM the discovery document. Only built
/// after the discovery `issuer` has been verified against the trust anchor, so
/// these URLs are authority-attested, not guessed.
#[derive(Debug, Clone)]
struct Endpoints {
    authorization: String,
    token: String,
    userinfo: String,
    jwks: String,
    /// The revocation endpoint (`revocation_endpoint`). Optional in discovery; a
    /// logout best-effort-revokes only when present.
    revocation: Option<String>,
    /// The id_token signing algs the authority advertises
    /// (`id_token_signing_alg_values_supported`). Intersected with what we can
    /// verify (RS256/ES256) to pin the accepted alg set.
    id_token_signing_algs: Vec<String>,
}

/// The discovery document fields A3 consumes (RFC 8414 / OIDC Discovery).
#[derive(Debug, Deserialize)]
struct DiscoveryDoc {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    /// OIDC serves userinfo at `userinfo_endpoint` (the authority uses `/me`).
    userinfo_endpoint: String,
    jwks_uri: String,
    #[serde(default)]
    revocation_endpoint: Option<String>,
    #[serde(default)]
    id_token_signing_alg_values_supported: Vec<String>,
}

// ---------------------------------------------------------------------------
// Errors — deliberately coarse; NEVER embeds a token (ADV-9).
// ---------------------------------------------------------------------------

/// An auth error. Display strings are safe to surface/log: they never contain a
/// token, code, verifier, or any secret (ADV-9). The refresh token in particular
/// is never formatted into any variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    /// The callback `state` did not match the one we minted (CSRF — ADV-1/6).
    StateMismatch,
    /// The `/token` exchange was rejected (bad/replayed code, PKCE mismatch —
    /// ADV-2/5). No token material is included.
    TokenExchange,
    /// The `id_token` failed validation (nonce/iss/aud/exp/signature — ADV-7), including a
    /// missing or failing ML-DSA-65 half (`citrate_pq_sig`, CONSUMER-VERIFIERS).
    IdTokenInvalid,
    /// This build pins no identity ML-DSA-65 key (`kit/src/identity_pq_pin.rs` is empty), so
    /// every identity token is refused (CONSUMER-VERIFIERS: no RSA-only fallback).
    IdentityPqNotPinned,
    /// The loopback listener timed out with no callback (ADV-10).
    Timeout,
    /// The local desktop could not start the browser. Never include its error or the login URL.
    BrowserUnavailable,
    /// The user closed the sign-in popup (or otherwise aborted the flow) before
    /// the callback arrived (CORE-D3.0). An HONEST, distinct outcome (Rule 1):
    /// the in-flight flow is cancelled cleanly, the loopback listener is torn
    /// down, and NO partial session is created. Never a fabricated success.
    SignInCancelled,
    /// No session (not signed in) — a refresh/userinfo was attempted signed-out.
    NotSignedIn,
    /// The custody vault is locked or unavailable (cannot store/read the token).
    Custody,
    /// The token endpoint answered a refresh grant with the OAuth error `invalid_grant` (RFC 6749
    /// section 5.2): the authority's own decision that this refresh token is over (revoked, expired
    /// or already rotated). The ONLY refresh failure that ends a session. A failure to reach the
    /// token endpoint, a timeout, or any other answer is [`Self::Network`] or [`Self::Rejected`].
    /// It speaks for the token this process sent: [`AuthManager::refresh`] runs one refresh at a
    /// time, so it is never the answer to a token another refresh of this process just rotated.
    GrantRefused,
    /// A sign-out could neither erase the sealed session (as [`Self::Custody`]) nor write the
    /// record beside the vault that the erase is owed. The running app still restores nothing
    /// ([`AuthManager::logout`]); the record does not outlast it.
    SignOutNotRecorded,
    /// A network/transport error talking to the authority. RESERVED for genuine
    /// transport failures (DNS, TLS, connection refused, timeout) — never a
    /// reply the authority actually sent. See [`Self::Unauthorized`] /
    /// [`Self::Rejected`].
    Network,
    /// The authority answered **401**: the access token is missing, expired, or
    /// rejected. Distinct from [`Self::Network`] because the remedy is entirely
    /// different — refresh the session / sign in again, not "check your
    /// connection". Collapsing this into `Network` told members the service was
    /// unreachable when it was answering fine (the 2026-08-04 wallet-link
    /// dead end); a signed-out session read as an outage.
    Unauthorized,
    /// The authority answered some other non-2xx. Carries ONLY the status code —
    /// never the body, which can echo attacker-influenced input and is not
    /// needed to choose a remedy (ADV-9: no token/secret material in any
    /// variant). `409` on a wallet link means "already linked to another
    /// identity"; `400` a replayed nonce or bad signature.
    Rejected(u16),
    /// The authority is unreachable / not yet deployed (honest, per Rule 1). The
    /// production `login`/`refresh` path surfaces this when auth.citrate.ai has
    /// not been redeployed yet (the sprint's hard dependency); the mock-driven
    /// tests never hit it, so it is `dead_code` in the test-cfg build only.
    #[allow(dead_code)]
    Unavailable,
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Rejected carries a code, so it cannot share the &'static str table.
        if let AuthError::Rejected(status) = self {
            return write!(
                f,
                "auth: the authority rejected the request (HTTP {status})"
            );
        }
        let s = match self {
            AuthError::StateMismatch => "auth: callback state mismatch (rejected)",
            AuthError::TokenExchange => "auth: token exchange rejected",
            // Keeps the words the app's launch notice already reads for a declined session.
            AuthError::GrantRefused => {
                "auth: token exchange rejected: the authority declined this session"
            }
            AuthError::IdTokenInvalid => "auth: id_token validation failed",
            AuthError::IdentityPqNotPinned => {
                "auth: this build pins no identity ML-DSA-65 key; sign-in is refused until a build with the pinned key"
            }
            AuthError::Timeout => "auth: sign-in timed out waiting for the browser",
            AuthError::BrowserUnavailable => "auth: could not open a system browser",
            AuthError::SignInCancelled => "auth: sign-in cancelled",
            AuthError::NotSignedIn => "auth: not signed in",
            AuthError::Custody => "auth: custody vault locked or unavailable",
            AuthError::SignOutNotRecorded => {
                "auth: custody vault locked or unavailable, and the pending sign-out could not be recorded on this computer; unlock the vault and sign out again before closing the app"
            }
            AuthError::Network => "auth: could not reach the authority",
            AuthError::Unauthorized => "auth: session expired or not authorized — sign in again",
            AuthError::Unavailable => "auth: authority unavailable",
            // Handled above (needs the status code); unreachable here.
            AuthError::Rejected(_) => "auth: the authority rejected the request",
        };
        f.write_str(s)
    }
}
impl std::error::Error for AuthError {}

/// What a failed silent refresh means for the caller's next step. This, not the error text, is
/// what the app decides on (`auth_refresh` carries it across the invoke boundary in
/// [`RefreshFailure`]). It holds no token, no claim and no part of any response body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RefreshFailureKind {
    /// The token endpoint declined the refresh token ([`AuthError::GrantRefused`]). The session
    /// is over; the only kind for which the caller may end and erase it.
    Refused,
    /// The refresh could not be completed and nothing says the session is over: the authority
    /// was not reached, timed out, or answered something other than a decision on the token.
    /// The sealed token is still the member's session; try again later.
    Transient,
    /// The sealed token could not be read or stored on this computer (vault locked or
    /// unavailable, or no token sealed).
    Locked,
    /// There is no session to refresh, or a sign-out or sign-in overtook this refresh (#825).
    NotSignedIn,
    /// The answer failed this build's own checks (signature, issuer, audience, subject).
    Invalid,
}

/// The error `auth_refresh` returns: the kind to decide on and the text to show or log. Like
/// every [`AuthError`] text it is free of token material (ADV-9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RefreshFailure {
    pub kind: RefreshFailureKind,
    pub message: String,
}

impl AuthError {
    /// Classify a failed [`AuthManager::refresh`]. Exhaustive on purpose: a new variant must be
    /// given a kind here before it compiles, and nothing falls into `Refused` by default.
    pub fn refresh_failure_kind(&self) -> RefreshFailureKind {
        match self {
            AuthError::GrantRefused => RefreshFailureKind::Refused,
            AuthError::Custody | AuthError::SignOutNotRecorded => RefreshFailureKind::Locked,
            AuthError::NotSignedIn => RefreshFailureKind::NotSignedIn,
            AuthError::IdTokenInvalid
            | AuthError::IdentityPqNotPinned
            | AuthError::StateMismatch => RefreshFailureKind::Invalid,
            AuthError::Network
            | AuthError::Unauthorized
            | AuthError::Rejected(_)
            | AuthError::Unavailable
            | AuthError::Timeout
            | AuthError::BrowserUnavailable
            | AuthError::TokenExchange
            | AuthError::SignInCancelled => RefreshFailureKind::Transient,
        }
    }
}

impl From<AuthError> for RefreshFailure {
    fn from(e: AuthError) -> Self {
        RefreshFailure {
            kind: e.refresh_failure_kind(),
            message: e.to_string(),
        }
    }
}

/// What a non-2xx answer of the token endpoint to a refresh grant means. Only a 400 or 401 whose
/// body is a JSON OBJECT with the member `error` equal to the string `invalid_grant` (an OAuth
/// error response, RFC 6749 section 5.2) is the authority declining the token. Every other
/// status (a 3xx, a 5xx, a 429, a proxy's error page), every other OAuth code and every body
/// of another shape (an array, a string, a nested object) carries the status only and is not a
/// decision about the session. The body is never kept (ADV-9).
fn refresh_refusal(status: u16, body: &str) -> AuthError {
    if matches!(status, 400 | 401) {
        if let Ok(serde_json::Value::Object(answer)) = serde_json::from_str(body) {
            if answer.get("error").and_then(|e| e.as_str()) == Some("invalid_grant") {
                return AuthError::GrantRefused;
            }
        }
    }
    AuthError::Rejected(status)
}

/// The origin (`scheme://host[:port]`) of an absolute http(s) URL, as written. `None` for
/// anything else, and for an authority part that carries userinfo, a backslash or whitespace.
fn url_origin(url: &str) -> Option<&str> {
    let scheme_end = url.find("://")?;
    if !matches!(&url[..scheme_end], "https" | "http") {
        return None;
    }
    let rest = &url[scheme_end + 3..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let plain = !authority.is_empty()
        && !authority
            .bytes()
            .any(|b| matches!(b, b'@' | b'\\') || b.is_ascii_whitespace() || b.is_ascii_control());
    plain.then(|| &url[..scheme_end + 3 + end])
}

/// Whether `url` is a path on the origin of `issuer`, compared as written (no case folding, no
/// default ports): the endpoints that receive the refresh token must be the pinned authority's.
fn on_issuer_origin(url: &str, issuer: &str) -> bool {
    match (url_origin(url), url_origin(issuer)) {
        (Some(a), Some(b)) => {
            a == b && url.as_bytes().get(a.len()) == Some(&b'/') && !url.contains('\\')
        }
        _ => false,
    }
}

/// CORE-ONBOARD-064: the one core-membership path the member's id_token is sent to.
pub const MEMBERSHIP_ORDER_PATH: &str = "/api/orders/current";

/// An id_token this close to its `exp` (seconds) is not sent: it could expire in flight.
const ID_TOKEN_SEND_MARGIN_SECS: u64 = 30;

/// `{origin}/api/orders/current` for a pinned membership base, or None. The base must be exactly
/// `https://<pinned host>` (a trailing `/` allowed): no path, query, fragment, credentials or
/// port, so the token can only ever reach that fixed path on a pinned host.
fn membership_order_url(base: &str) -> Option<String> {
    if !crate::config::is_valid_core_membership_url(base) {
        return None;
    }
    let u = url::Url::parse(base).ok()?;
    let host = u.host_str()?;
    let plain = matches!(u.path(), "" | "/")
        && u.query().is_none()
        && u.fragment().is_none()
        && u.username().is_empty()
        && u.password().is_none()
        && u.port().is_none();
    plain.then(|| format!("https://{host}{MEMBERSHIP_ORDER_PATH}"))
}

/// The `exp` claim of a compact JWT, read without verifying it. Only used on an id_token that
/// was just validated (both halves), to know when to stop sending it.
fn id_token_exp(compact: &str) -> Option<u64> {
    let payload = compact.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .ok()?;
    serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()?
        .get("exp")?
        .as_u64()
}

/// The flag beside the vault that says a sign-out could not erase the sealed session yet
/// ([`AuthManager::logout`]). While it is set no session is restored from the sealed token.
const SIGNOUT_PENDING_FLAG: &str = "signout-pending";

impl From<CustodyError> for AuthError {
    fn from(_: CustodyError) -> Self {
        // Collapse every custody failure to the opaque Custody variant — a
        // custody error string must not leak through the auth surface either.
        AuthError::Custody
    }
}

type Result<T> = std::result::Result<T, AuthError>;

/// The smallest RSA modulus an identity token key may have (identity #80: RSA-3072).
pub const RSA_MIN_BITS: usize = 3072;

/// Bit length of a base64url (unpadded) big-endian RSA modulus; 0 when it does not decode.
pub fn rsa_modulus_bits(n_b64url: &str) -> usize {
    use base64::Engine as _;
    let Ok(n) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(n_b64url) else {
        return 0;
    };
    match n.iter().position(|b| *b != 0) {
        None => 0,
        Some(i) => (n.len() - i - 1) * 8 + (8 - n[i].leading_zeros() as usize),
    }
}

// ---------------------------------------------------------------------------
// PKCE (ADV-2/3)
// ---------------------------------------------------------------------------

/// A PKCE pair: the high-entropy `verifier` (secret, zeroized) and its S256
/// `challenge` (public, sent on `/authorize`).
struct Pkce {
    verifier: Zeroizing<String>,
    challenge: String,
}

impl Pkce {
    /// Mint a fresh S256 PKCE pair. The verifier is 32 random bytes, base64url;
    /// the challenge is `base64url(sha256(verifier))`. S256 is the ONLY method
    /// this produces (ADV-3 — `plain` is never generated).
    fn new() -> Self {
        let mut raw = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut raw);
        let verifier = b64url(&raw);
        raw.zeroize();
        let digest = Sha256::digest(verifier.as_bytes());
        let challenge = b64url(&digest);
        Pkce {
            verifier: Zeroizing::new(verifier),
            challenge,
        }
    }
}

/// URL-safe, unpadded base64 (RFC 7636 / RFC 7515).
fn b64url(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// 32 bytes of URL-safe randomness for `state` / `nonce`.
fn random_token() -> String {
    let mut raw = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut raw);
    let out = b64url(&raw);
    raw.zeroize();
    out
}

// ---------------------------------------------------------------------------
// Cancellation (CORE-D3.0) — an honest user-abort signal
// ---------------------------------------------------------------------------

/// One login attempt. Cancellation and the session commit compete for the
/// pending state, including when cancellation comes from a cloned token.
#[derive(Clone, Default)]
pub struct CancelToken(Arc<AtomicU8>);

impl CancelToken {
    const PENDING: u8 = 0;
    const CANCELLED: u8 = 1;
    const COMMITTING: u8 = 2;

    /// A fresh, un-cancelled token.
    pub fn new() -> Self {
        Self::default()
    }

    /// Signal cancellation. Idempotent; safe to call from a window-event thread.
    pub fn cancel(&self) {
        let _ = self.0.compare_exchange(
            Self::PENDING,
            Self::CANCELLED,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
    }

    /// Whether cancellation has been requested.
    fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst) == Self::CANCELLED
    }

    fn claim_commit(&self) -> Result<()> {
        self.0
            .compare_exchange(
                Self::PENDING,
                Self::COMMITTING,
                Ordering::SeqCst,
                Ordering::SeqCst,
            )
            .map(|_| ())
            .map_err(|_| AuthError::SignInCancelled)
    }
}

// ---------------------------------------------------------------------------
// System-browser presentation (v0.5.0-rc.5 FIX 2)
// ---------------------------------------------------------------------------

/// "Open this URL in the user's default browser". The sign-in authorize page is
/// presented through THIS seam instead of an embedded webview: macOS blocks WebAuthn
/// in an embedded WKWebView, so passkeys (and browser wallet extensions) failed in
/// the old in-app popup. Production delegates to the desktop. Tests record the URL.
pub trait SystemBrowser: Send + Sync {
    fn open_url(&self, url: &str) -> Result<()>;
}

/// Present the authorize `url` in the system browser. Presentation only: the URL is
/// the public authorize URL built by `login_with_cancel` (client_id, loopback
/// redirect_uri, PKCE S256 challenge, state, nonce, scope); no token or verifier is
/// ever in it, and state/nonce/PKCE are verified exactly as before when the browser
/// redirects to the loopback. Anything that is not an http(s) URL is refused before
/// the opener is called (fail closed; the authority is https, the test mock http).
pub fn present_in_system_browser(browser: &dyn SystemBrowser, url: &str) -> Result<()> {
    let parsed = url::Url::parse(url).map_err(|_| AuthError::Network)?;
    if parsed.scheme() != "https" && parsed.scheme() != "http" {
        return Err(AuthError::Network);
    }
    browser.open_url(url)
}

/// The single in-flight sign-in attempt (FIX 2). With the authorize page in the
/// system browser there is no window whose close can cancel the wait, so the abort is
/// explicit: the app's Cancel button (`cancel_login`), or a new attempt, which
/// supersedes and cancels the previous one. The 300 s callback timeout still bounds
/// an abandoned tab. Nothing here touches PKCE/state/nonce/validation.
#[derive(Default)]
struct LoginAttempts(Mutex<Option<CancelToken>>);

impl LoginAttempts {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<CancelToken>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn begin(&self) -> CancelToken {
        let token = CancelToken::new();
        let mut cur = self.lock();
        if let Some(prev) = cur.replace(token.clone()) {
            prev.cancel();
        }
        token
    }

    fn end(&self, token: &CancelToken) {
        let mut cur = self.lock();
        if cur.as_ref().is_some_and(|t| Arc::ptr_eq(&t.0, &token.0)) {
            token.cancel();
            *cur = None;
        }
    }

    /// The caller holds the generation lock. Decide once, before any vault
    /// or session change. Release the attempt lock before I/O. Standalone
    /// login_with tokens may commit only when no other attempt is registered.
    fn claim_commit(&self, token: &CancelToken) -> Result<()> {
        let mut cur = self.lock();
        if cur.as_ref().is_some_and(|t| !Arc::ptr_eq(&t.0, &token.0)) {
            return Err(AuthError::SignInCancelled);
        }
        token.claim_commit()?;
        *cur = None;
        Ok(())
    }

    fn cancel(&self) -> bool {
        match self.lock().take() {
            Some(t) => {
                t.cancel();
                true
            }
            None => false,
        }
    }
}

// ---------------------------------------------------------------------------
// Loopback listener (ADV-4/6/10)
// ---------------------------------------------------------------------------

/// A bound single-use loopback listener. The bind is `127.0.0.1:0` — the OS
/// assigns a random free port and the socket is reachable ONLY from localhost
/// (ADV-4: never `0.0.0.0`). `port()` is the assigned port for the redirect URI.
struct LoopbackListener {
    listener: TcpListener,
    port: u16,
}

impl LoopbackListener {
    /// Bind `127.0.0.1:0`. RFC 8252: the redirect endpoint MUST be a loopback IP
    /// literal, never a wildcard/all-interfaces bind (ADV-4).
    fn bind() -> Result<Self> {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        let listener = TcpListener::bind(addr).map_err(|_| AuthError::Network)?;
        let port = listener
            .local_addr()
            .map_err(|_| AuthError::Network)?
            .port();
        Ok(LoopbackListener { listener, port })
    }

    fn port(&self) -> u16 {
        self.port
    }

    /// Accept exactly ONE callback and return the parsed `(code, state)`. Polls a
    /// NON-BLOCKING accept against a wall-clock deadline so a timeout releases the
    /// port deterministically (ADV-10: `self` — and its listener — is dropped on
    /// every exit path here, closing the socket). The listener is single-use: it
    /// accepts one connection, replies with a small close-the-tab page, and is
    /// consumed (ADV-5: no second code can be delivered to the same listener).
    ///
    /// This is the A3 entry point (used by the existing suite): it waits with NO
    /// cancellation. `wait_for_callback_cancellable` adds the CORE-D3.0 user-abort
    /// signal on top of the SAME accept loop.
    /// `allow(dead_code)`: the production path uses the cancellable form; this
    /// stays as the A3 suite's byte-for-byte entry point.
    #[cfg_attr(not(test), allow(dead_code))]
    fn wait_for_callback(self, timeout: Duration) -> Result<CallbackParams> {
        // A never-cancelled token: byte-for-byte the original ADV-10 behavior.
        self.wait_for_callback_cancellable(timeout, &CancelToken::new())
    }

    /// Same single-use accept loop as `wait_for_callback`, but ALSO polls a
    /// `CancelToken` each tick (CORE-D3.0). If the user aborts the flow (closes the
    /// popup), the loop returns `SignInCancelled` promptly and drops `self` — so
    /// the loopback listener is torn down and no partial session is created. The
    /// PKCE/state/nonce/exchange/validation path is untouched: this only decides
    /// WHETHER we keep waiting for the callback, never how a received one is
    /// handled. A timeout still fails closed exactly as before (ADV-10).
    fn wait_for_callback_cancellable(
        self,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<CallbackParams> {
        self.listener
            .set_nonblocking(true)
            .map_err(|_| AuthError::Network)?;
        let deadline = std::time::Instant::now() + timeout;
        loop {
            // Honest user-abort (Rule 1): checked BEFORE and between accepts so a
            // popup close aborts even while idly waiting. `self` drops here → the
            // loopback listener is closed and the port released.
            if cancel.is_cancelled() {
                return Err(AuthError::SignInCancelled);
            }
            match self.listener.accept() {
                Ok((stream, _peer)) => {
                    // Got the one connection; block on THIS stream (short timeout).
                    stream
                        .set_nonblocking(false)
                        .map_err(|_| AuthError::Network)?;
                    return Self::serve_callback(stream);
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if std::time::Instant::now() >= deadline {
                        // Fail closed; `self` drops here → port released.
                        return Err(AuthError::Timeout);
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(_) => return Err(AuthError::Network),
            }
        }
    }

    /// Read the callback request on an accepted stream, extract the `code` +
    /// `state` query params, and write a minimal close page. Any malformed/foreign
    /// request (no `code`/`state`) fails closed (ADV-6).
    fn serve_callback(mut stream: TcpStream) -> Result<CallbackParams> {
        let params = Self::read_request(&mut stream)?;
        // Best-effort friendly page; a write failure does not change the outcome.
        let body = "<!doctype html><meta charset=utf-8><title>Citrate</title>\
                    <body style=\"font-family:system-ui;padding:3rem;text-align:center\">\
                    <p>Signed in to Citrate Core. You can close this tab.</p>";
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes());
        let _ = stream.flush();
        Ok(params)
    }

    /// Read the first request line (`GET /callback?code=..&state=.. HTTP/1.1`)
    /// and parse the query. Capped at `MAX_CALLBACK_BYTES`.
    fn read_request(stream: &mut TcpStream) -> Result<CallbackParams> {
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .map_err(|_| AuthError::Network)?;
        let mut reader = BufReader::new(stream.try_clone().map_err(|_| AuthError::Network)?)
            .take(MAX_CALLBACK_BYTES as u64);
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .map_err(|_| AuthError::Network)?;
        // Request line: METHOD SP request-target SP HTTP-version
        let target = line
            .split_whitespace()
            .nth(1)
            .ok_or(AuthError::StateMismatch)?;
        parse_callback_target(target)
    }
}

/// The `(code, state)` parsed off the loopback callback.
#[derive(Clone, PartialEq, Eq)]
struct CallbackParams {
    code: String,
    state: String,
}

// A3-06: redact the authorization `code` (a bearer secret until exchanged) from
// any `{:?}`/dbg!/tracing output. No raw code ever reaches a log.
impl std::fmt::Debug for CallbackParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallbackParams")
            .field("code", &"<redacted>")
            .field("state", &"<redacted>")
            .finish()
    }
}

/// Parse `code` + `state` from a callback request target
/// (`/callback?code=..&state=..`). A missing `code` or `state` (a foreign or
/// malformed request — ADV-6) fails closed with `StateMismatch`. We deliberately
/// do NOT reveal *which* was missing.
fn parse_callback_target(target: &str) -> Result<CallbackParams> {
    // Give the relative target an absolute base so `url` can parse the query.
    let parsed = url::Url::parse("http://127.0.0.1/")
        .and_then(|base| base.join(target))
        .map_err(|_| AuthError::StateMismatch)?;
    let mut code = None;
    let mut state = None;
    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "code" => code = Some(v.into_owned()),
            "state" => state = Some(v.into_owned()),
            _ => {}
        }
    }
    match (code, state) {
        (Some(code), Some(state)) if !code.is_empty() && !state.is_empty() => {
            Ok(CallbackParams { code, state })
        }
        _ => Err(AuthError::StateMismatch),
    }
}

// ---------------------------------------------------------------------------
// /authorize URL builder (ADV-3)
// ---------------------------------------------------------------------------

/// Build the authorization-endpoint URL (from the discovered
/// `authorization_endpoint`). `code_challenge_method` is hard-wired to `S256`
/// (ADV-3 — no caller can request `plain`).
fn build_authorize_url(
    authorization_endpoint: &str,
    client_id: &str,
    redirect_uri: &str,
    challenge: &str,
    state: &str,
    nonce: &str,
) -> Result<String> {
    let mut url = url::Url::parse(authorization_endpoint).map_err(|_| AuthError::Network)?;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("scope", SCOPE)
        .append_pair("prompt", PROMPT)
        .append_pair("state", state)
        .append_pair("nonce", nonce)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", CODE_CHALLENGE_METHOD);
    Ok(url.into_string_compat())
}

/// Small shim: `Url::into_string` was deprecated; keep call sites tidy.
trait UrlIntoString {
    fn into_string_compat(self) -> String;
}
impl UrlIntoString for url::Url {
    fn into_string_compat(self) -> String {
        String::from(self)
    }
}

// ---------------------------------------------------------------------------
// Token endpoint + claims
// ---------------------------------------------------------------------------

/// The `/token` response. `access_token` + `refresh_token` are secret; this
/// struct is confined to the exchange path and never serialized back out.
#[derive(Deserialize)]
struct TokenResponse {
    access_token: SecretString,
    #[serde(default)]
    refresh_token: Option<SecretString>,
    id_token: SecretString,
    #[serde(default = "default_expires_in")]
    expires_in: u64,
    /// The detached ML-DSA-65 entry over `id_token`'s payload (`<protected>.<signature>`,
    /// citrate-identity #80). Required: an id_token without it is refused. Public, not secret.
    #[serde(default)]
    citrate_pq_sig: Option<String>,
}

// A3-06: redact all token material from any `{:?}`/dbg!/tracing output. Even the
// id_token (which carries claims) is not printed. No token ever reaches a log.
impl std::fmt::Debug for TokenResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenResponse")
            .field("access_token", &"<redacted>")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "<redacted>"),
            )
            .field("id_token", &"<redacted>")
            .field("expires_in", &self.expires_in)
            .field(
                "citrate_pq_sig",
                &self.citrate_pq_sig.as_ref().map(|_| "<present>"),
            )
            .finish()
    }
}

fn default_expires_in() -> u64 {
    3600
}

/// The subset of id_token / userinfo claims A3 surfaces. Entitlement fields
/// (`tier`, `org_id`, `citrate_role`, `expires_at`) drive the frontend gating;
/// `kyc_status` drives the S2 seam; `wallet_address` is display-only (A3 does NOT
/// sign — rule 3).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Claims {
    #[serde(default)]
    pub sub: String,
    #[serde(default)]
    pub wallet_address: Option<String>,
    #[serde(default)]
    pub kyc_status: Option<String>,
    #[serde(default)]
    pub tier: Option<String>,
    #[serde(default)]
    pub org_id: Option<String>,
    #[serde(default)]
    pub citrate_role: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    /// The authority NESTS the entitlement under this claim key (matching
    /// citrate-identity's `ENTITLEMENT_CLAIM = https://citrate.ai/entitlement`).
    /// On the REAL /userinfo the tier/org/role/expiry live HERE, not as top-level
    /// claims (the A3 mock used top-level — this is the mock-vs-live fix that made
    /// the desktop app never see the granted membership). The accessors below
    /// prefer this nested value and fall back to any top-level field.
    #[serde(rename = "https://citrate.ai/entitlement", default)]
    pub entitlement: Option<EntitlementClaim>,
}

/// The nested entitlement object the authority returns under `ENTITLEMENT_CLAIM`.
/// `expiresAt` is epoch-ms (a JSON number) or absent; kept as a raw `Value` so the
/// accessor can normalize it to the `Option<String>` the frontend's A3-03 reads.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct EntitlementClaim {
    #[serde(default)]
    pub tier: Option<String>,
    #[serde(default, rename = "orgId")]
    pub org_id: Option<String>,
    #[serde(default, rename = "citrateRole")]
    pub citrate_role: Option<String>,
    #[serde(default, rename = "expiresAt")]
    pub expires_at: Option<serde_json::Value>,
}

/// Map the identity authority's ENTITLEMENT vocabulary onto the app's tier
/// vocabulary (`RANK` = free/pilot/enterprise in `state.ts`). The authority grants
/// the paid membership as `commercial.kyc` (citrate-identity `MEMBER_TIER`); the
/// desktop app's gating only knows `free`/`pilot`/`enterprise`, so an unmapped
/// `commercial.kyc` reads as an unknown tier and `isPaidEntitlementActive` fails
/// closed — the app never advances past checkout even with a real, granted
/// membership. This is the boundary that translates the two vocabularies. Unknown
/// tiers pass through verbatim (the frontend then fails them closed — honest).
fn normalize_tier(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "free" | "public" | "anonymous" => "free".to_string(),
        // The $48/yr Pilot membership. The authority issues it as `commercial.kyc`
        // (KYC-gated commercial member); the app models it as the `pilot` tier.
        "commercial.kyc" | "commercial" | "member" | "pilot" => "pilot".to_string(),
        "enterprise" | "enterprise.kyc" => "enterprise".to_string(),
        other => other.to_string(),
    }
}

impl Claims {
    /// Effective tier: the NESTED entitlement claim wins; fall back to a top-level
    /// `tier` (mock/back-compat). None ⇒ the frontend treats it as unpaid. The raw
    /// authority vocabulary is normalized onto the app's tier vocabulary so the
    /// granted `commercial.kyc` membership actually reads as a paid tier.
    fn eff_tier(&self) -> Option<String> {
        self.entitlement
            .as_ref()
            .and_then(|e| e.tier.clone())
            .or_else(|| self.tier.clone())
            .map(|t| normalize_tier(&t))
    }
    fn eff_org(&self) -> Option<String> {
        self.entitlement
            .as_ref()
            .and_then(|e| e.org_id.clone())
            .or_else(|| self.org_id.clone())
    }
    fn eff_role(&self) -> Option<String> {
        self.entitlement
            .as_ref()
            .and_then(|e| e.citrate_role.clone())
            .or_else(|| self.citrate_role.clone())
    }
    /// Effective expiry as a string (frontend `isExpiredClaim` accepts a digit
    /// string or ISO). Nested `expiresAt` (JSON number/string) wins; else top-level.
    fn eff_expires_at(&self) -> Option<String> {
        let nested = self.entitlement.as_ref().and_then(|e| match &e.expires_at {
            Some(serde_json::Value::String(s)) => Some(s.clone()),
            Some(serde_json::Value::Number(n)) => Some(n.to_string()),
            _ => None,
        });
        nested.or_else(|| self.expires_at.clone())
    }
}

/// An id_token `aud` claim: OIDC allows a single string OR an array of strings.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}

impl Audience {
    /// Whether `client_id` is (one of) the audience(s).
    fn contains(&self, client_id: &str) -> bool {
        match self {
            Audience::One(a) => a == client_id,
            Audience::Many(v) => v.iter().any(|a| a == client_id),
        }
    }

    /// Whether `aud` names MORE than one audience (OIDC Core §3.1.3.7 — a
    /// multi-valued `aud` triggers the `azp` requirement).
    fn is_multi(&self) -> bool {
        matches!(self, Audience::Many(v) if v.len() > 1)
    }
}

/// Registered id_token claims we validate against (iss/aud/azp/exp/nonce).
#[derive(Debug, Deserialize)]
struct IdTokenClaims {
    iss: String,
    /// OIDC-1: `aud` is a REQUIRED, non-defaulted field. A token that omits `aud`
    /// fails to deserialize here (and is separately marked required in the
    /// `Validation`), closing the audience-confusion bypass where an absent `aud`
    /// would otherwise pass `set_audience`.
    aud: Audience,
    /// NEW-1: `azp` (authorized party). OIDC Core §3.1.3.7 rules 4–5: when `aud`
    /// is multi-valued the RP MUST require `azp` and, if `azp` is present, it MUST
    /// equal our `client_id`. Optional in the wire (single-aud tokens may omit
    /// it); the multi-aud requirement is enforced in `decode_and_validate_id_token`.
    #[serde(default)]
    azp: Option<String>,
    #[serde(default)]
    nonce: Option<String>,
    // The entitlement/identity claims ride along in the id_token too; we reuse
    // the flattened `Claims` view after registered-claim validation.
    #[serde(flatten)]
    claims: Claims,
}

// ---------------------------------------------------------------------------
// JWKS (ADV-7)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct Jwks {
    keys: Vec<Jwk>,
}

/// One JWK. The live authority signs id_tokens with **RS256** (`kty=RSA`, the
/// modulus `n` + exponent `e`); we also keep EC P-256 support (`kty=EC`,
/// `crv=P-256`, `x`/`y`) so a future per-client ES256 key verifies without a
/// code change. `kid` selects the key by the token header; `alg`, when the JWKS
/// publishes it, is the pin the token `header.alg` is gated against.
#[derive(Debug, Deserialize)]
struct Jwk {
    #[serde(default)]
    kid: Option<String>,
    #[serde(default)]
    kty: Option<String>,
    /// The key's algorithm, e.g. `RS256`/`ES256`. When present it is authoritative
    /// for the alg-pin (`header.alg` must equal it). The live JWKS publishes it.
    #[serde(default)]
    alg: Option<String>,
    // RSA (RS256) components.
    #[serde(default)]
    n: Option<String>,
    #[serde(default)]
    e: Option<String>,
    // EC (ES256) components.
    #[serde(default)]
    x: Option<String>,
    #[serde(default)]
    y: Option<String>,
}

// ---------------------------------------------------------------------------
// HTTP seam — real `ureq` in production, injectable for tests
// ---------------------------------------------------------------------------

/// The HTTP operations the OIDC flow needs. Abstracted so tests drive the mock
/// authority over an in-process `TcpListener` while production uses `ureq` with
/// rustls TLS.
pub trait HttpClient: Send + Sync {
    /// `GET url` → body string. Used for JWKS + `/userinfo` (with bearer).
    fn get(&self, url: &str, bearer: Option<&str>) -> Result<String>;
    /// `POST url` with `application/x-www-form-urlencoded` body → body string.
    /// Used for `/token` + `/revoke`.
    fn post_form(&self, url: &str, form: &[(&str, &str)]) -> Result<String>;
    /// `POST url` with a form body, returning the status and the body whatever the status is.
    /// Only a failure to get an answer at all is an `Err` ([`AuthError::Network`]). The refresh
    /// grant uses it, because there the answer decides whether the session is over
    /// ([`refresh_refusal`]) and a lost request must never read as that decision. The default
    /// keeps a test fake that only knows `post_form` working.
    fn post_form_answer(&self, url: &str, form: &[(&str, &str)]) -> Result<(u16, String)> {
        self.post_form(url, form).map(|body| (200, body))
    }
    /// `POST url` with a JSON body and an optional bearer → body string.
    ///
    /// The identity ↔ wallet registry (`/identity/:sub/wallets`) is the first
    /// endpoint that needs BOTH a JSON body and an Authorization header, which
    /// neither `get` nor `post_form` can express. Default-implemented as
    /// unsupported so existing test fakes keep compiling and fail LOUDLY rather
    /// than silently succeeding if they are ever driven down this path.
    fn post_json(&self, _url: &str, _bearer: Option<&str>, _body: &str) -> Result<String> {
        Err(AuthError::Network)
    }
    /// `DELETE url` with a JSON body and an optional bearer → body string. Used by the #61 directory
    /// revoke (a signed tombstone). Default-implemented as unsupported so existing fakes keep
    /// compiling and fail LOUDLY rather than silently succeeding if driven down this path.
    fn delete_json(&self, _url: &str, _bearer: Option<&str>, _body: &str) -> Result<String> {
        Err(AuthError::Network)
    }
    /// [`Self::get`], keeping the authority's refusal code on a non-2xx ([`CodedError`]).
    /// Default: [`Self::get`] with no code, so existing fakes keep compiling unchanged.
    fn get_coded(&self, url: &str, bearer: Option<&str>) -> CodedResult<String> {
        self.get(url, bearer).map_err(CodedError::bare)
    }
    /// [`Self::post_json`], keeping the authority's refusal code on a non-2xx ([`CodedError`]).
    /// Default: [`Self::post_json`] with no code.
    fn post_json_coded(&self, url: &str, bearer: Option<&str>, body: &str) -> CodedResult<String> {
        self.post_json(url, bearer, body).map_err(CodedError::bare)
    }
    /// CORE-ONBOARD-064: `GET url` with the member's identity id_token as the bearer and its
    /// detached ML-DSA-65 half in `X-Citrate-PQ-Sig`, returning the status and the body whatever
    /// the status is (a 204 or 401 is an answer). No redirect is followed. Only
    /// [`AuthManager::get_membership_order`] calls it. Default-implemented as unsupported so
    /// existing fakes keep compiling and fail loudly if driven down this path.
    fn get_with_identity_token(
        &self,
        _url: &str,
        _id_token: &str,
        _pq_sig: &str,
    ) -> Result<(u16, String)> {
        Err(AuthError::Network)
    }
}

/// MINT-062: a failed authority call plus the authority's machine refusal code, when it sent one.
///
/// Some identity routes answer one status for several causes that need different remedies
/// (`POST /membership/stark/commitment`: 403 is `kyc_not_verified`, `kyc_expired`, `not_adult`,
/// `no_person` or `person_revoked`). [`AuthError::Rejected`] keeps only the status (ADV-9), so
/// this carries the code beside it. The code is never the body: it is the `error` field of a JSON
/// body, kept only when it is a short `snake_case` token ([`refusal_code`]), so nothing the
/// authority echoes from input, and no token, can ride in it.
#[derive(Debug, PartialEq, Eq)]
pub struct CodedError {
    pub error: AuthError,
    pub code: Option<String>,
}

impl CodedError {
    /// An error with no refusal code (transport faults, refusals before any request).
    pub fn bare(error: AuthError) -> Self {
        CodedError { error, code: None }
    }
}

/// The result of a coded authority call.
pub type CodedResult<T> = std::result::Result<T, CodedError>;

/// The longest refusal code kept from an error body.
pub const MAX_REFUSAL_CODE: usize = 64;
/// The most of an error body read to find its code (identity's error bodies are tens of bytes).
const MAX_REFUSAL_BODY: u64 = 4 * 1024;

/// The `error` field of a JSON error body, when it is a plain refusal code: 1 to
/// [`MAX_REFUSAL_CODE`] characters, a lowercase ASCII letter first, then lowercase letters,
/// digits and `_`. Anything else (not JSON, no `error`, not a string, another shape) is `None`.
pub fn refusal_code(body: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let code = v.get("error")?.as_str()?;
    let mut bytes = code.bytes();
    let first_ok = bytes.next().is_some_and(|b| b.is_ascii_lowercase());
    let rest_ok = bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    (first_ok && rest_ok && code.len() <= MAX_REFUSAL_CODE).then(|| code.to_string())
}

/// A response read with `http_status_as_error(false)`: the body on 2xx; a 3xx is refused unread
/// (`Rejected`, never followed); any other status is classified as [`classify_ureq`] does (401
/// `Unauthorized`, else `Rejected(status)`) with the body's [`refusal_code`].
fn coded_response(mut resp: ureq::http::Response<ureq::Body>) -> CodedResult<String> {
    let status = resp.status().as_u16();
    if resp.status().is_success() {
        return resp
            .body_mut()
            .read_to_string()
            .map_err(|_| CodedError::bare(AuthError::Network));
    }
    if resp.status().is_redirection() {
        return Err(CodedError::bare(AuthError::Rejected(status)));
    }
    let code = resp
        .body_mut()
        .with_config()
        .limit(MAX_REFUSAL_BODY)
        .read_to_string()
        .ok()
        .and_then(|b| refusal_code(&b));
    let error = if status == 401 {
        AuthError::Unauthorized
    } else {
        AuthError::Rejected(status)
    };
    Err(CodedError { error, code })
}

/// Classify a `ureq` failure, PRESERVING what the authority actually said.
///
/// ureq is configured (its default) to treat a non-2xx as `Err`, so a reply the
/// authority genuinely sent arrives here as an error. Mapping the whole enum to
/// [`AuthError::Network`] — as every call site used to — threw the status away
/// and told the member "could not reach the authority" when the authority had
/// answered promptly with `401`. That single lost byte is what made an expired
/// session indistinguishable from an outage.
///
/// Only genuine transport failures stay [`AuthError::Network`]. The status code
/// is the ONLY thing carried out of the response (ADV-9: never the body).
pub(crate) fn classify_ureq(err: &ureq::Error) -> AuthError {
    match err {
        ureq::Error::StatusCode(401) => AuthError::Unauthorized,
        ureq::Error::StatusCode(status) => AuthError::Rejected(*status),
        _ => AuthError::Network,
    }
}

/// Production HTTP client: blocking `ureq`.
pub struct UreqClient;

impl HttpClient for UreqClient {
    fn get(&self, url: &str, bearer: Option<&str>) -> Result<String> {
        let mut req = ureq::get(url)
            .config()
            .timeout_global(Some(OIDC_HTTP_TIMEOUT))
            .build();
        if let Some(tok) = bearer {
            req = req.header("Authorization", &format!("Bearer {tok}"));
        }
        let mut resp = req.call().map_err(|e| classify_ureq(&e))?;
        // A body-read failure IS a transport fault — Network is correct here.
        resp.body_mut()
            .read_to_string()
            .map_err(|_| AuthError::Network)
    }

    fn post_form(&self, url: &str, form: &[(&str, &str)]) -> Result<String> {
        let body = encode_form(form);
        // `Accept: application/json` is REQUIRED for GitHub's token endpoint: without it GitHub
        // returns `application/x-www-form-urlencoded`, which the token-response `serde_json` parse
        // then rejects (Commons CX-S1.2). Every OAuth2 token endpoint we call returns JSON when
        // asked, so this is universally safe (OIDC/Google/Notion/HF already do; GitHub needs it).
        let mut resp = ureq::post(url)
            .config()
            .timeout_global(Some(OIDC_HTTP_TIMEOUT))
            .build()
            .header("Content-Type", "application/x-www-form-urlencoded")
            .header("Accept", "application/json")
            .send(&body)
            .map_err(|_| AuthError::TokenExchange)?;
        resp.body_mut()
            .read_to_string()
            .map_err(|_| AuthError::TokenExchange)
    }

    fn post_form_answer(&self, url: &str, form: &[(&str, &str)]) -> Result<(u16, String)> {
        let body = encode_form(form);
        // A non-2xx is handed back as a response (not an `Err`), so the caller reads what the
        // token endpoint said. What is left as an `Err` is a request that got no answer.
        let mut resp = ureq::post(url)
            .config()
            .timeout_global(Some(OIDC_HTTP_TIMEOUT))
            .http_status_as_error(false)
            // No redirect is followed: only the token endpoint's own answer is read. A 3xx
            // comes back as it is and is `Rejected(status)` to the caller.
            .max_redirects(0)
            .build()
            .header("Content-Type", "application/x-www-form-urlencoded")
            .header("Accept", "application/json")
            .send(&body)
            .map_err(|_| AuthError::Network)?;
        let status = resp.status().as_u16();
        // An answer cut off mid-body is a transport fault as well.
        let text = resp
            .body_mut()
            .read_to_string()
            .map_err(|_| AuthError::Network)?;
        Ok((status, text))
    }

    fn get_with_identity_token(
        &self,
        url: &str,
        id_token: &str,
        pq_sig: &str,
    ) -> Result<(u16, String)> {
        // No redirect is followed: the request carries the member's id_token, and
        // `get_membership_order` pins it to the membership hosts. A 3xx comes back as an answer
        // the caller refuses, never a hop.
        let mut resp = ureq::get(url)
            .config()
            .timeout_global(Some(OIDC_HTTP_TIMEOUT))
            .http_status_as_error(false)
            .max_redirects(0)
            .build()
            .header("Authorization", &format!("Bearer {id_token}"))
            .header("X-Citrate-PQ-Sig", pq_sig)
            .header("Accept", "application/json")
            .call()
            .map_err(|_| AuthError::Network)?;
        let status = resp.status().as_u16();
        let text = resp
            .body_mut()
            .read_to_string()
            .map_err(|_| AuthError::Network)?;
        Ok((status, text))
    }

    fn post_json(&self, url: &str, bearer: Option<&str>, body: &str) -> Result<String> {
        // Never follow a redirect (as `rpc.rs` does): this request carries the member's bearer,
        // and `post_json_to_authority` pins it to the issuer origin. With redirects off ureq
        // hands the 3xx back as a response, so it is refused below as `Rejected(status)`, never
        // read as an answer and never a hop to wherever it points.
        let mut req = ureq::post(url)
            .config()
            .timeout_global(Some(OIDC_HTTP_TIMEOUT))
            .max_redirects(0)
            .build()
            .header("Content-Type", "application/json");
        if let Some(tok) = bearer {
            req = req.header("Authorization", &format!("Bearer {tok}"));
        }
        // A non-2xx from ureq is an Err — never mistake it for a successful link
        // with an odd body. `classify_ureq` keeps WHICH rejection it was: 401
        // (expired session) and 409 (already linked to another identity) need
        // opposite remedies, and both used to read as "could not reach".
        let mut resp = req.send(body).map_err(|e| classify_ureq(&e))?;
        if resp.status().is_redirection() {
            return Err(AuthError::Rejected(resp.status().as_u16()));
        }
        // A body-read failure IS a transport fault — Network is correct here.
        resp.body_mut()
            .read_to_string()
            .map_err(|_| AuthError::Network)
    }

    fn delete_json(&self, url: &str, bearer: Option<&str>, body: &str) -> Result<String> {
        // ureq's `delete()` builder is body-less (`WithoutBody`); the directory revoke needs a JSON
        // body, so build an `http::Request` and run it through a timeout-configured agent.
        let mut builder = ureq::http::Request::builder()
            .method("DELETE")
            .uri(url)
            .header("Content-Type", "application/json");
        if let Some(tok) = bearer {
            builder = builder.header("Authorization", format!("Bearer {tok}"));
        }
        let req = builder
            .body(body.to_string())
            .map_err(|_| AuthError::Network)?;
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(OIDC_HTTP_TIMEOUT))
            .build()
            .into();
        let mut resp = agent.run(req).map_err(|e| classify_ureq(&e))?;
        resp.body_mut()
            .read_to_string()
            .map_err(|_| AuthError::Network)
    }

    fn get_coded(&self, url: &str, bearer: Option<&str>) -> CodedResult<String> {
        // Same rules as `post_json_coded`: no redirect is followed, a non-2xx is read only for
        // its refusal code.
        let mut req = ureq::get(url)
            .config()
            .timeout_global(Some(OIDC_HTTP_TIMEOUT))
            .max_redirects(0)
            .http_status_as_error(false)
            .build();
        if let Some(tok) = bearer {
            req = req.header("Authorization", &format!("Bearer {tok}"));
        }
        let resp = req
            .call()
            .map_err(|e| CodedError::bare(classify_ureq(&e)))?;
        coded_response(resp)
    }

    fn post_json_coded(&self, url: &str, bearer: Option<&str>, body: &str) -> CodedResult<String> {
        // As `post_json` (never follows a redirect: the request carries the member's bearer),
        // but a non-2xx is read for its refusal code instead of being dropped.
        let mut req = ureq::post(url)
            .config()
            .timeout_global(Some(OIDC_HTTP_TIMEOUT))
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .header("Content-Type", "application/json");
        if let Some(tok) = bearer {
            req = req.header("Authorization", &format!("Bearer {tok}"));
        }
        let resp = req
            .send(body)
            .map_err(|e| CodedError::bare(classify_ureq(&e)))?;
        coded_response(resp)
    }
}

/// A one-time wallet-link challenge from `/identity/:sub/wallets/challenge`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WalletLinkChallenge {
    /// The one-time nonce; must be echoed back on submit.
    pub nonce: String,
    /// The exact message to sign, with the literal `0x<wallet>` placeholder where
    /// the address goes. Substitute — never re-derive the format (see
    /// `AuthManager::wallet_link_challenge`).
    #[serde(rename = "message_template")]
    pub message_template: String,
}

/// The placeholder the authority puts where the wallet address belongs.
pub const WALLET_LINK_PLACEHOLDER: &str = "0x<wallet>";

/// Substitute the real address into a link-challenge template.
///
/// Returns `None` when the placeholder is absent, which means the authority's
/// message format changed under us. Failing closed is deliberate: signing a
/// message we did not fully understand is exactly what the ceremony exists to
/// prevent, and a proof over the wrong string would fail verification anyway —
/// better to refuse before asking a human to approve it.
pub fn wallet_link_message(template: &str, address: &str) -> Option<String> {
    if !template.contains(WALLET_LINK_PLACEHOLDER) {
        return None;
    }
    // The authority lowercases the address when it builds the message.
    Some(template.replace(WALLET_LINK_PLACEHOLDER, &address.to_lowercase()))
}

/// Percent-encode a `sub` for use as a single path segment.
fn urlencoding_sub(sub: &str) -> String {
    url::form_urlencoded::byte_serialize(sub.as_bytes()).collect::<String>()
}

/// `application/x-www-form-urlencoded` body.
fn encode_form(form: &[(&str, &str)]) -> String {
    let mut s = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in form {
        s.append_pair(k, v);
    }
    s.finish()
}

// ---------------------------------------------------------------------------
// Session (in-memory access token) + the auth manager
// ---------------------------------------------------------------------------

/// The in-memory auth session. The access token lives here and NOWHERE else —
/// not on disk, not across the invoke boundary. Zeroized on drop / sign-out.
struct AuthSession {
    access_token: Zeroizing<String>,
    /// Absolute unix-seconds access-token expiry.
    expires_at: u64,
    claims: Claims,
    /// CORE-ONBOARD-064: the last id_token this session validated (both halves), with its
    /// detached ML-DSA-65 entry, kept in memory only for the one read core-membership accepts it
    /// for ([`AuthManager::get_membership_order`]). Never on disk, never across the invoke
    /// boundary, zeroized with the session.
    identity_proof: Option<IdentityProof>,
}

/// A validated id_token and its ML-DSA-65 half (see [`AuthSession::identity_proof`]).
struct IdentityProof {
    id_token: Zeroizing<String>,
    pq_sig: String,
    /// The id_token's `exp` (unix seconds), read from the token validated when it was stored.
    exp: u64,
}

/// Status flags crossing the invoke boundary (ADV-8). Claim-DERIVED only —
/// never a token. This is the ONLY thing `auth_status` returns.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthStatus {
    #[serde(rename = "signedIn")]
    pub signed_in: bool,
    pub sub: Option<String>,
    pub tier: Option<String>,
    pub org: Option<String>,
    pub role: Option<String>,
    #[serde(rename = "kycStatus")]
    pub kyc_status: Option<String>,
    #[serde(rename = "walletAddr")]
    pub wallet_addr: Option<String>,
    #[serde(rename = "expiresAt")]
    pub expires_at: Option<String>,
    pub email: Option<String>,
}

impl AuthStatus {
    fn signed_out() -> Self {
        AuthStatus::default()
    }
    fn from_claims(c: &Claims) -> Self {
        AuthStatus {
            signed_in: true,
            sub: (!c.sub.is_empty()).then(|| c.sub.clone()),
            // Prefer the NESTED entitlement claim (real authority); fall back to
            // top-level (mock/back-compat). This is what makes the granted
            // membership tier actually reach the frontend gating.
            tier: c.eff_tier(),
            org: c.eff_org(),
            role: c.eff_role(),
            kyc_status: c.kyc_status.clone(),
            wallet_addr: c.wallet_address.clone(),
            expires_at: c.eff_expires_at(),
            email: c.email.clone(),
        }
    }
}

/// #61 — a live directory binding for an exact handle (find-via-X lookup result). `boundAt` is the
/// unix-seconds timestamp the binding was last published at. camelCase for the invoke boundary.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryHit {
    pub address: String,
    pub bound_at: u64,
}

/// #61 — one directory search (typeahead) row. `handle` is the discovery key; the app decides display.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DirectorySearchHit {
    pub handle: String,
    pub address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}

/// The process-wide auth manager. Owns the authority config, the HTTP seam, a
/// reference to the A2 custody vault (for the refresh-token slot), and the
/// in-memory session. Everything secret is confined here; the invoke commands
/// only ever read claim-derived flags off it.
pub struct AuthManager {
    cfg: AuthorityConfig,
    http: Box<dyn HttpClient>,
    session: Mutex<Option<AuthSession>>,
    /// FIX 2: the in-flight system-browser sign-in, cancellable from the UI.
    attempts: LoginAttempts,
    /// #825: the session generation, advanced by every sign-in and sign-out. A refresh keeps the
    /// one it started in and writes its rotated token and session only while it still holds,
    /// under this lock, so a refresh overtaken by a sign-out (and a new sign-in) writes nothing.
    generation: Mutex<u64>,
    /// A sign-out of this process whose erase of the sealed session is still owed. The flag
    /// beside the vault says the same across a restart; this holds for the life of the process
    /// whatever becomes of that file. Set and read under the `generation` lock
    /// ([`Self::signout_pending`]).
    signout_owed: std::sync::atomic::AtomicBool,
    /// One refresh at a time ([`Self::refresh`]).
    refresh_gate: Mutex<()>,
    /// How many refreshes have finished, and what the last one returned: a caller that waited
    /// for one takes its result. Claim-derived flags or an [`AuthError`], never a token.
    refresh_done: Mutex<(u64, Option<Result<AuthStatus>>)>,
}

impl AuthManager {
    pub fn new(cfg: AuthorityConfig, http: Box<dyn HttpClient>) -> Self {
        AuthManager {
            cfg,
            http,
            session: Mutex::new(None),
            attempts: LoginAttempts::default(),
            generation: Mutex::new(0),
            signout_owed: std::sync::atomic::AtomicBool::new(false),
            refresh_gate: Mutex::new(()),
            refresh_done: Mutex::new((0, None)),
        }
    }

    /// FIX 2: register a new sign-in attempt and return its cancel token. A prior
    /// attempt still waiting on its loopback is cancelled (it returns
    /// `SignInCancelled` and releases its port).
    pub fn begin_login_attempt(&self) -> CancelToken {
        self.attempts.begin()
    }

    /// FIX 2: deregister `token`'s attempt once its flow returned. A late end of a
    /// superseded attempt leaves the newer registration alone.
    pub fn end_login_attempt(&self, token: &CancelToken) {
        self.attempts.end(token)
    }

    /// FIX 2: cancel the in-flight sign-in (the app's Cancel button). Returns whether
    /// an attempt was in flight. The awaiting flow returns `SignInCancelled` with no
    /// partial session.
    pub fn cancel_login(&self) -> bool {
        self.attempts.cancel()
    }

    /// Recover a poisoned session lock instead of bricking auth (same DR-5 policy
    /// as custody). The only guarded state is `Option<AuthSession>`.
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<AuthSession>> {
        self.session.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn generation(&self) -> std::sync::MutexGuard<'_, u64> {
        self.generation.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether a sign-out still owes the erase of the sealed session: this process took one that
    /// could not erase, or the flag beside the vault is set (a flag that cannot be read, or a
    /// flag path that holds anything at all, counts as set). The caller holds the `generation`
    /// lock, so the answer and the generation it read belong together: [`Self::logout`] moves
    /// the generation and records the sign-out under that same lock.
    fn signout_pending(
        &self,
        _generation: &std::sync::MutexGuard<'_, u64>,
        vault: &CustodyVault,
    ) -> bool {
        self.signout_owed.load(std::sync::atomic::Ordering::SeqCst)
            || vault.has_flag(SIGNOUT_PENDING_FLAG)
    }

    /// Finish a pending sign-out: revoke (best effort) and erase the sealed session, and only
    /// when that is done remove the record of it. `Err(Custody)` leaves the record as it was.
    fn finish_pending_signout(&self, vault: &CustodyVault) -> Result<()> {
        self.erase_sealed_session(vault)?;
        vault
            .clear_flag(SIGNOUT_PENDING_FLAG)
            .map_err(|_| AuthError::Custody)?;
        self.signout_owed
            .store(false, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }

    fn refresh_done(&self) -> std::sync::MutexGuard<'_, (u64, Option<Result<AuthStatus>>)> {
        self.refresh_done.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn now() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    // --- discovery (consumed at login + refresh) ------------------------

    /// Fetch + validate the authority discovery document, returning the resolved
    /// protocol endpoints. The document is fetched over the configured
    /// `discovery` URL (HTTPS + cert-verified in prod via ureq/rustls), and its
    /// `issuer` MUST equal our hardcoded trust anchor (`self.cfg.issuer`) — a
    /// mismatch fails closed so an attacker cannot swap in a look-alike authority
    /// whose endpoints we would otherwise consume. Endpoints are then taken FROM
    /// the (issuer-verified) document, never guessed.
    fn discover(&self) -> Result<Endpoints> {
        let body = self.http.get(&self.cfg.discovery, None)?;
        let doc: DiscoveryDoc = serde_json::from_str(&body).map_err(|_| AuthError::Network)?;
        // TRUST ANCHOR: the discovery issuer must equal the pinned prod issuer.
        // This is the gate that makes every derived endpoint trustworthy.
        if doc.issuer != self.cfg.issuer {
            return Err(AuthError::IdTokenInvalid);
        }
        // The two endpoints that are sent the refresh token must be on the issuer's own origin.
        let on_origin = |url: &str| on_issuer_origin(url, &self.cfg.issuer);
        if !on_origin(&doc.token_endpoint)
            || !doc.revocation_endpoint.as_deref().is_none_or(on_origin)
        {
            return Err(AuthError::IdTokenInvalid);
        }
        Ok(Endpoints {
            authorization: doc.authorization_endpoint,
            token: doc.token_endpoint,
            userinfo: doc.userinfo_endpoint,
            jwks: doc.jwks_uri,
            revocation: doc.revocation_endpoint,
            id_token_signing_algs: doc.id_token_signing_alg_values_supported,
        })
    }

    // --- A3.1: the login flow -------------------------------------------

    /// Run the full loopback-PKCE sign-in against the authority, storing the
    /// refresh token in `vault` (A2) and the access token in memory. Returns the
    /// claim-derived status. This BLOCKS on the browser callback (bounded by
    /// `CALLBACK_TIMEOUT`) — callers run it off the UI thread.
    ///
    /// `open_browser` is injected so tests can drive the mock authority's
    /// `/authorize` (which 302s straight to the loopback) without a real browser;
    /// production passes the surface that navigates the in-app popup (CORE-D3.0).
    ///
    /// This is the A3 entry point (used by the full adversarial suite): it runs
    /// with NO cancellation. The CORE-D3.0 popup path calls `login_with_cancel`,
    /// which is IDENTICAL except it threads a `CancelToken` into the wait.
    /// `allow(dead_code)`: the production command uses `login_with_cancel`; this
    /// non-cancellable form stays as the A3 suite's byte-for-byte entry point.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn login_with<F>(&self, vault: &CustodyVault, open_browser: F) -> Result<AuthStatus>
    where
        F: FnOnce(&str) -> Result<()>,
    {
        // A never-cancelled token: byte-for-byte the original A3 login behavior.
        self.login_with_cancel(vault, &CancelToken::new(), open_browser)
    }

    /// The cancellable form of `login_with` (CORE-D3.0). EVERY security step —
    /// discovery + trust-anchor gate, loopback bind (127.0.0.1), PKCE S256, state,
    /// nonce, code exchange, RS256 id_token validation, refresh-token custody — is
    /// the SAME as `login_with`. The callback wait polls `cancel`. Cancellation
    /// or a newer attempt can still win during the token exchange or signature
    /// checks, up to the point where this attempt claims the session commit.
    pub fn login_with_cancel<F>(
        &self,
        vault: &CustodyVault,
        cancel: &CancelToken,
        open_browser: F,
    ) -> Result<AuthStatus>
    where
        F: FnOnce(&str) -> Result<()>,
    {
        // 0. Resolve the real endpoints from the (issuer-verified) discovery doc.
        //    The authority serves `/auth` `/token` `/me` `/jwks` — not the OIDC
        //    defaults — so we consume discovery instead of guessing.
        let endpoints = self.discover()?;

        // Both desktop launch routes get the same clean authority URL. Only this
        // client may add callback, PKCE, nonce and state parameters.
        if !on_issuer_origin(&endpoints.authorization, &self.cfg.issuer)
            || endpoints.authorization.contains(['?', '#'])
        {
            return Err(AuthError::IdTokenInvalid);
        }

        // 1. Bind the single-use loopback listener FIRST so we know the port.
        let listener = LoopbackListener::bind()?;
        // The authority registered `http://127.0.0.1:<port>/auth/callback` (verified
        // 303). The old `/callback` path 400s — this is the correct redirect path.
        let redirect_uri = format!("http://127.0.0.1:{}/auth/callback", listener.port());

        // 2. Mint PKCE + state + nonce and build the authorization URL (from the
        //    discovered `authorization_endpoint`).
        let pkce = Pkce::new();
        let state = random_token();
        let nonce = random_token();
        let auth_url = build_authorize_url(
            &endpoints.authorization,
            &self.cfg.client_id,
            &redirect_uri,
            &pkce.challenge,
            &state,
            &nonce,
        )?;

        // 3. Present the authorize URL in the system browser. The URL
        //    carries ONLY the public PKCE challenge + state + nonce + client_id +
        //    redirect_uri + scope — never a token or the verifier.
        if cancel.is_cancelled() {
            return Err(AuthError::SignInCancelled);
        }
        open_browser(&auth_url)?;

        // 4. Wait for exactly one callback; validate state (CSRF — ADV-1/6). The
        //    wait is cancellable: a popup close returns SignInCancelled (Rule 1).
        let cb = listener.wait_for_callback_cancellable(CALLBACK_TIMEOUT, cancel)?;
        if cancel.is_cancelled() {
            return Err(AuthError::SignInCancelled);
        }
        if !constant_time_eq(cb.state.as_bytes(), state.as_bytes()) {
            return Err(AuthError::StateMismatch);
        }

        // 5. Exchange the code (with the PKCE verifier — ADV-2).
        let tokens = self.exchange_code(&endpoints, &cb.code, &pkce.verifier, &redirect_uri)?;

        // 6. Validate the id_token (nonce/iss/aud/exp/sig — ADV-7).
        let claims = self.validate_id_token(
            &endpoints,
            tokens.id_token.expose(),
            tokens.citrate_pq_sig.as_deref(),
            &nonce,
        )?;

        // 7. Persist the refresh token in the A2 vault (A3.2); access token in
        //    memory only. The vault must be unlocked — else fail closed. A new
        //    generation (#825): a refresh still running from before is void.
        let mut generation = self.generation();
        self.attempts.claim_commit(cancel)?;
        *generation += 1;
        // A sign-out that could not erase its sealed session is finished first (best effort on
        // the revoke). Only when that erase is done is its record removed: the session stored
        // below is a new one and must not be erased at the next start. If the erase cannot be
        // done the sign-in stops here as `Custody`, with the record kept and nothing stored.
        if self.signout_pending(&generation, vault) {
            self.finish_pending_signout(vault)?;
        }
        if let Some(refresh) = tokens.refresh_token {
            self.store_refresh(vault, refresh)?;
        }
        self.set_session(
            tokens.access_token.expose(),
            tokens.expires_in,
            claims.clone(),
        );
        self.set_identity_proof(tokens.id_token.expose(), tokens.citrate_pq_sig.as_deref());
        drop(generation);

        Ok(AuthStatus::from_claims(&claims))
    }

    /// Exchange an authorization `code` at the token endpoint with the PKCE
    /// `verifier`.
    fn exchange_code(
        &self,
        endpoints: &Endpoints,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> Result<TokenResponse> {
        let body = self.http.post_form(
            &endpoints.token,
            &[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", redirect_uri),
                ("client_id", &self.cfg.client_id),
                ("code_verifier", verifier),
            ],
        )?;
        serde_json::from_str::<TokenResponse>(&body).map_err(|_| AuthError::TokenExchange)
    }

    /// Validate an id_token against the authority JWKS + registered claims
    /// (iss/aud/exp/nbf/signature) and the `nonce` we minted (ADV-7). Returns the
    /// parsed identity/entitlement claims.
    fn validate_id_token(
        &self,
        endpoints: &Endpoints,
        id_token: &str,
        pq_sig: Option<&str>,
        expected_nonce: &str,
    ) -> Result<Claims> {
        let data = self.decode_and_validate_id_token(endpoints, id_token, pq_sig)?;
        // nonce binds this id_token to THIS login attempt (replay defense).
        match data.nonce.as_deref() {
            Some(n) if constant_time_eq(n.as_bytes(), expected_nonce.as_bytes()) => {}
            _ => return Err(AuthError::IdTokenInvalid),
        }
        Ok(data.claims)
    }

    /// OIDC-3/A3-04: validate a refresh-response id_token WITHOUT the nonce check
    /// (a refresh grant omits `nonce`). iss/aud/exp/nbf/signature still enforced.
    fn validate_id_token_no_nonce(
        &self,
        endpoints: &Endpoints,
        id_token: &str,
        pq_sig: Option<&str>,
    ) -> Result<Claims> {
        Ok(self
            .decode_and_validate_id_token(endpoints, id_token, pq_sig)?
            .claims)
    }

    /// CONSUMER-VERIFIERS: the id_token must carry BOTH signatures. The ML-DSA-65 half
    /// (`pq_sig`) is checked against the identity key pinned in this build, and the RS256 half
    /// (`rs256`, the existing JWKS + registered-claim validation) runs on the same compact token
    /// in the same call (`citrate_pqc::jws::verify_dual_compact`). No pin, no `pq_sig`, or
    /// either half failing: refused. There is no RSA-only path.
    fn require_dual<T>(
        &self,
        id_token: &str,
        pq_sig: Option<&str>,
        rs256: impl FnOnce(&str) -> Result<T>,
    ) -> Result<T> {
        use citrate_pqc::jws::{verify_dual_compact, JwsError, PqPinSet};
        let pins = PqPinSet::parse(&self.cfg.identity_pq_pin).map_err(|e| match e {
            JwsError::NotPinned => AuthError::IdentityPqNotPinned,
            _ => AuthError::IdTokenInvalid,
        })?;
        let pq_sig = pq_sig.ok_or(AuthError::IdTokenInvalid)?;
        // Keep the RS256 path's own error (e.g. Network for an unreachable JWKS), as before.
        let mut rs256_err = None;
        let verified = verify_dual_compact(id_token, pq_sig, &pins, |compact| {
            rs256(compact).map_err(|e| rs256_err = Some(e))
        });
        match verified {
            Ok(v) => Ok(v.claims),
            Err(_) => Err(rs256_err.unwrap_or(AuthError::IdTokenInvalid)),
        }
    }

    /// Shared id_token decode + signature + registered-claim validation.
    ///
    /// **Alg pin (OIDC-1 — do NOT regress).** The accepted alg set is driven by
    /// discovery's `id_token_signing_alg_values_supported` INTERSECTED with what
    /// we can actually verify (RS256 + ES256). The token `header.alg` must be in
    /// that set AND must equal the alg the matched JWKS key carries (for the
    /// token's `kid`) — so `alg:none`, HS256, and any alg the authority does not
    /// advertise/key are rejected BEFORE any signature work. The `Validation` is
    /// built with exactly that single, key-attested alg (never a broad allow-list).
    ///
    /// Also enforces `aud` REQUIRED and equal to our client_id (OIDC-1 — absent
    /// `aud` is rejected, not silently accepted), `iss` required + re-checked,
    /// `exp` + `nbf` validated. Does NOT check nonce (callers add that where
    /// applicable).
    fn decode_and_validate_id_token(
        &self,
        endpoints: &Endpoints,
        id_token: &str,
        pq_sig: Option<&str>,
    ) -> Result<IdTokenClaims> {
        self.require_dual(id_token, pq_sig, |compact| {
            self.decode_and_validate_rs256(endpoints, compact)
        })
    }

    /// The RS256 half of [`Self::decode_and_validate_id_token`] (the pre-CONSUMER-VERIFIERS
    /// validation, unchanged). Only ever called through [`Self::require_dual`].
    fn decode_and_validate_rs256(
        &self,
        endpoints: &Endpoints,
        id_token: &str,
    ) -> Result<IdTokenClaims> {
        let header =
            jsonwebtoken::decode_header(id_token).map_err(|_| AuthError::IdTokenInvalid)?;
        // Resolve the JWKS key for this token's kid AND the alg it must verify
        // under. `jwk_decoding_key` returns (key, key_alg) where key_alg is the
        // alg pinned by the JWKS key (its published `alg`, or the sole alg the
        // key type can produce). `alg:none`/HS never survive: an HS/none header
        // simply won't equal the RSA/EC key's alg, and no key material exists for
        // it in the JWKS.
        let (key, key_alg) = self.jwk_decoding_key(endpoints, header.kid.as_deref())?;

        // Alg-pin gate 1: the authority must ADVERTISE this alg in discovery
        // (∩ what we can verify), and the token header's alg must equal the key's
        // alg. Both must hold — advertised, keyed, and header-matched.
        if !self.authority_accepts_alg(endpoints, key_alg) {
            return Err(AuthError::IdTokenInvalid);
        }
        if header.alg != key_alg {
            return Err(AuthError::IdTokenInvalid);
        }

        let mut validation = Validation::new(key_alg);
        validation.set_issuer(&[&self.cfg.issuer]);
        validation.set_audience(&[&self.cfg.client_id]);
        // OIDC-1: mark iss + aud REQUIRED (jsonwebtoken's default only requires
        // `exp`). Without this, a token that OMITS `aud` bypasses `set_audience`.
        validation.set_required_spec_claims(&["exp", "iss", "aud"]);
        validation.validate_exp = true;
        // OIDC-4: reject not-yet-valid tokens; small leeway for clock skew.
        validation.validate_nbf = true;
        validation.leeway = 30;

        let token = jsonwebtoken::decode::<IdTokenClaims>(id_token, &key, &validation)
            .map_err(|_| AuthError::IdTokenInvalid)?;
        let data = token.claims;

        // Defensive re-checks mirroring the library validation (belt + braces):
        // iss must equal our authority, and aud MUST contain our client_id — an
        // absent aud already failed deserialization + required-claims, this
        // guarantees a present-but-wrong or array aud is bound too (OIDC-1).
        if data.iss != self.cfg.issuer {
            return Err(AuthError::IdTokenInvalid);
        }
        if !data.aud.contains(&self.cfg.client_id) {
            return Err(AuthError::IdTokenInvalid);
        }
        // NEW-1 (OIDC Core §3.1.3.7 rules 4–5): a MULTI-valued `aud` requires
        // `azp` to be present AND equal to our client_id — otherwise a token
        // issued to a DIFFERENT authorized party that merely lists us in `aud`
        // (confused-deputy / multi-client misissuance) would be accepted. For a
        // single `aud` (the normal case) `azp` is optional; but if `azp` IS
        // present it must still name us (never a different party).
        match (data.aud.is_multi(), data.azp.as_deref()) {
            // Multi-aud with no azp, or an azp that isn't us → reject.
            (true, None) => return Err(AuthError::IdTokenInvalid),
            (true, Some(azp)) if azp != self.cfg.client_id => {
                return Err(AuthError::IdTokenInvalid)
            }
            // Single-aud but a present azp that names someone else → reject.
            (false, Some(azp)) if azp != self.cfg.client_id => {
                return Err(AuthError::IdTokenInvalid)
            }
            _ => {}
        }
        Ok(data)
    }

    /// The set of algs A3 can actually VERIFY (built into this client). The
    /// accepted set is always this ∩ what the authority advertises — never
    /// broader than what we can cryptographically check.
    fn verifiable_algs() -> [Algorithm; 2] {
        // RS256 (the live authority) + ES256 (kept so a future per-client ES256
        // key verifies without a code change). NOT HS*, NOT `none`.
        [Algorithm::RS256, Algorithm::ES256]
    }

    /// Whether `alg` is BOTH verifiable by us AND advertised by the authority in
    /// discovery (`id_token_signing_alg_values_supported`). If discovery does not
    /// list any algs (older/thin authority), fall back to the verifiable set so
    /// the RS256 key still works — but never accept an alg we cannot verify.
    fn authority_accepts_alg(&self, endpoints: &Endpoints, alg: Algorithm) -> bool {
        if !Self::verifiable_algs().contains(&alg) {
            return false;
        }
        let advertised = &endpoints.id_token_signing_algs;
        if advertised.is_empty() {
            return true;
        }
        advertised
            .iter()
            .filter_map(|s| alg_from_str(s))
            .any(|a| a == alg)
    }

    /// Fetch the JWKS and build the decoding key for `kid`, returning the key and
    /// the alg it is pinned to (its published `alg`, or the sole alg its key type
    /// can produce). RS256 (RSA `n`/`e`) is the live case; ES256 (EC `x`/`y`) is
    /// kept for a future per-client key. RSA verification goes through the
    /// `jsonwebtoken` `aws_lc_rs` backend — the `rsa` crate (RUSTSEC-2023-0071) is
    /// never pulled in.
    ///
    /// OIDC-2 key-selection policy (no first-key fallback):
    /// - token HAS a `kid` → require an EXACT `kid` match; else reject. A
    ///   kid-less JWKS key is NOT a match for a kid-bearing token.
    /// - token has NO `kid` → accept ONLY if the JWKS publishes exactly ONE key
    ///   (unambiguous). A kid-less token against a multi-key JWKS is rejected
    ///   (fail closed) rather than silently binding to the first key — which
    ///   otherwise lets an attacker-ordered JWKS or a rotation window decide the
    ///   verifying key by position instead of identity.
    fn jwk_decoding_key(
        &self,
        endpoints: &Endpoints,
        kid: Option<&str>,
    ) -> Result<(DecodingKey, Algorithm)> {
        let body = self.http.get(&endpoints.jwks, None)?;
        let jwks: Jwks = serde_json::from_str(&body).map_err(|_| AuthError::IdTokenInvalid)?;
        let jwk = match kid {
            Some(want) => jwks
                .keys
                .iter()
                .find(|k| k.kid.as_deref() == Some(want))
                .ok_or(AuthError::IdTokenInvalid)?,
            None => {
                // No kid: only a single-key JWKS is unambiguous.
                if jwks.keys.len() != 1 {
                    return Err(AuthError::IdTokenInvalid);
                }
                &jwks.keys[0]
            }
        };
        match jwk.kty.as_deref() {
            Some("RSA") => {
                // The JWKS key's alg pins the accepted header alg. If the key
                // publishes `alg`, honor it (must be RS*); else default to RS256
                // for an RSA key. An EC/HS alg on an RSA key is a mismatch → fail.
                let alg = match jwk.alg.as_deref() {
                    Some(a) => alg_from_str(a).ok_or(AuthError::IdTokenInvalid)?,
                    None => Algorithm::RS256,
                };
                if !matches!(alg, Algorithm::RS256 | Algorithm::RS384 | Algorithm::RS512) {
                    return Err(AuthError::IdTokenInvalid);
                }
                let n = jwk.n.as_deref().ok_or(AuthError::IdTokenInvalid)?;
                let e = jwk.e.as_deref().ok_or(AuthError::IdTokenInvalid)?;
                // CONSUMER-VERIFIERS: the authority's RSA key is at least 3072 bits (identity #80).
                if rsa_modulus_bits(n) < RSA_MIN_BITS {
                    return Err(AuthError::IdTokenInvalid);
                }
                let key = DecodingKey::from_rsa_components(n, e)
                    .map_err(|_| AuthError::IdTokenInvalid)?;
                Ok((key, alg))
            }
            Some("EC") => {
                let alg = match jwk.alg.as_deref() {
                    Some(a) => alg_from_str(a).ok_or(AuthError::IdTokenInvalid)?,
                    None => Algorithm::ES256,
                };
                if !matches!(alg, Algorithm::ES256 | Algorithm::ES384) {
                    return Err(AuthError::IdTokenInvalid);
                }
                let x = jwk.x.as_deref().ok_or(AuthError::IdTokenInvalid)?;
                let y = jwk.y.as_deref().ok_or(AuthError::IdTokenInvalid)?;
                let key =
                    DecodingKey::from_ec_components(x, y).map_err(|_| AuthError::IdTokenInvalid)?;
                Ok((key, alg))
            }
            _ => Err(AuthError::IdTokenInvalid),
        }
    }

    // --- A3.2: refresh-token custody + lifecycle ------------------------

    /// Store the rotating refresh token in the A2 vault slot `oidc-refresh`. The
    /// bytes are moved in and zeroized by `custody_put`; they never cross the
    /// invoke boundary and are never logged (ADV-8/9).
    fn store_refresh(&self, vault: &CustodyVault, refresh: SecretString) -> Result<()> {
        let mut bytes = refresh.expose().as_bytes().to_vec();
        let r = vault.put(REFRESH_SLOT, &mut bytes);
        bytes.zeroize();
        r.map_err(AuthError::from)
    }

    /// Silent refresh (A3.2): read the vaulted refresh token (in-process
    /// `custody_get`, never an invoke), exchange it at `/token`, rotate the
    /// stored token, and refresh the in-memory access token + claims. Survives an
    /// app restart because the token lives in the vault, not memory.
    ///
    /// What a failure means is in its variant: only [`AuthError::GrantRefused`] says the session
    /// is over ([`AuthError::refresh_failure_kind`]). On every other failure the sealed token is
    /// left as it was.
    ///
    /// One refresh runs at a time. A refresh token is single use: two grants sent side by side
    /// would leave one of them answered `invalid_grant` for a session that is alive. A caller
    /// that arrives while a refresh is running waits for it and takes its result; one that
    /// arrives after it reads the token that refresh sealed.
    ///
    /// A sign-out that could not erase the sealed session ([`Self::logout`]) is finished here
    /// first: the sealed session is erased and the answer is `NotSignedIn`, or the erase fails
    /// and the answer is `Custody`. Either way nothing is restored from it.
    pub fn refresh(&self, vault: &CustodyVault) -> Result<AuthStatus> {
        let seen = self.refresh_done().0;
        let _one_at_a_time = self.refresh_gate.lock().unwrap_or_else(|e| e.into_inner());
        {
            let done = self.refresh_done();
            if done.0 != seen {
                if let Some(result) = done.1.clone() {
                    return result;
                }
            }
        }
        let result = self.refresh_once(vault);
        let mut done = self.refresh_done();
        done.0 = done.0.wrapping_add(1);
        done.1 = Some(result.clone());
        result
    }

    /// One refresh grant, start to finish ([`Self::refresh`] runs them one at a time).
    fn refresh_once(&self, vault: &CustodyVault) -> Result<AuthStatus> {
        // #825: the generation this refresh belongs to; nothing is written if it moved. Read
        // together with the pending sign-out, under one lock: a sign-out is either seen here
        // or has not moved the generation yet, in which case it voids this refresh below.
        // A pending one is finished under that lock too, so its erase cannot land on a session
        // a sign-in stored meanwhile.
        let started = {
            let generation = self.generation();
            if self.signout_pending(&generation, vault) {
                self.finish_pending_signout(vault)?;
                return Err(AuthError::NotSignedIn);
            }
            *generation
        };
        // A refresh that a sign-out or a sign-in overtook reports that, whatever else it was
        // told on the way: its token was revoked under it, so the answer it got is not about
        // the session that is current now.
        self.refresh_grant(vault, started).map_err(|e| {
            if *self.generation() != started {
                AuthError::NotSignedIn
            } else {
                e
            }
        })
    }

    /// The grant itself, for the generation `started`.
    fn refresh_grant(&self, vault: &CustodyVault, started: u64) -> Result<AuthStatus> {
        // Re-resolve endpoints from discovery (same trust-anchor gate as login).
        let endpoints = self.discover()?;
        let refresh = vault.custody_get(REFRESH_SLOT).map_err(AuthError::from)?;
        let refresh_str = std::str::from_utf8(&refresh)
            .map_err(|_| AuthError::Custody)?
            .to_string();
        let (status, body) = self.http.post_form_answer(
            &endpoints.token,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", &refresh_str),
                ("client_id", &self.cfg.client_id),
            ],
        )?;
        if !(200..300).contains(&status) {
            return Err(refresh_refusal(status, &body));
        }
        let tokens: TokenResponse =
            serde_json::from_str(&body).map_err(|_| AuthError::TokenExchange)?;

        // A3-04: if the refresh response carries an id_token, RE-VALIDATE it
        // (iss/aud/exp/ES256 signature via JWKS) — a refresh grant normally omits
        // `nonce`, so nonce is not re-checked, but the signature/issuer/audience/
        // expiry must still hold. Enforce `sub` CONTINUITY against the prior
        // session: a refreshed session must belong to the same subject, so a
        // swapped/injected id_token for a different user fails closed.
        let prior_sub = {
            let guard = self.lock();
            guard.as_ref().map(|s| s.claims.sub.clone())
        };
        let refreshed_id_token = !tokens.id_token.expose().is_empty();
        if refreshed_id_token {
            let refreshed = self.validate_id_token_no_nonce(
                &endpoints,
                tokens.id_token.expose(),
                tokens.citrate_pq_sig.as_deref(),
            )?;
            if let Some(prev) = prior_sub.as_deref() {
                if !prev.is_empty() && !refreshed.sub.is_empty() && refreshed.sub != prev {
                    return Err(AuthError::IdTokenInvalid);
                }
            }
        }

        // Rotate: store the NEW refresh token if the authority rotated it, and the
        // access token, only while no sign-out or sign-in came since (#825).
        {
            let generation = self.generation();
            if *generation != started {
                return Err(AuthError::NotSignedIn);
            }
            if let Some(new_refresh) = tokens.refresh_token {
                self.store_refresh(vault, new_refresh)?;
            }
            // A refreshed access token carries fresh claims via /userinfo (federation
            // RP rule); prefer a live /userinfo re-check for entitlement.
            self.set_session_token(tokens.access_token.expose(), tokens.expires_in);
            // The refreshed id_token was validated above (both halves, iss/aud/exp, sub
            // continuity); without one the previous proof stays until its own `exp`.
            if refreshed_id_token {
                self.set_identity_proof(tokens.id_token.expose(), tokens.citrate_pq_sig.as_deref());
            }
        }
        let claims = self.userinfo_inner(&endpoints, tokens.access_token.expose())?;
        // sub continuity also holds against /userinfo.
        if let Some(prev) = prior_sub.as_deref() {
            if !prev.is_empty() && !claims.sub.is_empty() && claims.sub != prev {
                return Err(AuthError::IdTokenInvalid);
            }
        }
        {
            let generation = self.generation();
            if *generation != started {
                return Err(AuthError::NotSignedIn);
            }
            self.set_session_claims(claims.clone());
        }
        Ok(AuthStatus::from_claims(&claims))
    }

    /// [`Self::refresh`] for a caller that has no other use for the vault (the `auth_refresh`
    /// command). A vault that is locked is opened for this refresh alone and locked again when
    /// it returns, so a refresh in the background does not leave the vault open behind it
    /// ([`CustodyVault::auto_unlock_scoped`]). A vault that was open, or that anyone else asked
    /// to open meanwhile, stays open. If the vault cannot be opened the refresh fails closed
    /// as [`AuthError::Custody`], as it did before.
    pub fn refresh_scoped(&self, vault: &CustodyVault) -> Result<AuthStatus> {
        let _open = vault.auto_unlock_scoped();
        self.refresh(vault)
    }

    // --- A3.3: live /userinfo re-check ----------------------------------

    /// Live `/userinfo` re-check (the federation RP rule): re-reads the
    /// entitlement claim from the authority using the in-memory access token, and
    /// updates the session claims. Errors `NotSignedIn` if there is no session.
    pub fn userinfo(&self) -> Result<AuthStatus> {
        let endpoints = self.discover()?;
        let access = {
            let guard = self.lock();
            let sess = guard.as_ref().ok_or(AuthError::NotSignedIn)?;
            sess.access_token.to_string()
        };
        let claims = self.userinfo_inner(&endpoints, &access)?;
        let st = AuthStatus::from_claims(&claims);
        self.set_session_claims(claims.clone());
        Ok(st)
    }

    fn userinfo_inner(&self, endpoints: &Endpoints, access: &str) -> Result<Claims> {
        let body = self.http.get(&endpoints.userinfo, Some(access))?;
        serde_json::from_str::<Claims>(&body).map_err(|_| AuthError::Network)
    }

    // --- identity ↔ wallet registry (the wallet_address binding) --------

    /// Ask the authority for a one-time wallet-link challenge.
    ///
    /// WHY THIS LIVES HERE. The registry endpoints need the session bearer, and
    /// the access token never leaves this module (I-2) — the same posture as
    /// `userinfo`. Callers get the nonce + message and never the token.
    ///
    /// The returned `message_template` carries the literal `0x<wallet>` where the
    /// address belongs. Callers MUST substitute rather than re-derive the format:
    /// the authority rebuilds this exact string from (authority, sub, address,
    /// nonce, chainId) and verifies the signature against it, so a client that
    /// formats its own message would produce a proof that silently fails to
    /// recover to the signer.
    pub fn wallet_link_challenge(&self) -> Result<WalletLinkChallenge> {
        let (sub, access) = self.session_sub_and_token()?;
        let url = format!(
            "{}/identity/{}/wallets/challenge",
            self.cfg.issuer.trim_end_matches('/'),
            urlencoding_sub(&sub)
        );
        let body = self.http.post_json(&url, Some(&access), "{}")?;
        serde_json::from_str::<WalletLinkChallenge>(&body).map_err(|_| AuthError::Network)
    }

    /// Submit a proven wallet link. `signature` must be the EIP-191 signature of
    /// the challenge message by `address`'s own key.
    ///
    /// A non-2xx (replayed nonce, a wallet already linked to another identity, a
    /// signature that does not recover) surfaces as an error — never a silent
    /// success, because the caller's next step is to trust that the authority now
    /// serves this address as `wallet_address`.
    pub fn wallet_link_submit(&self, address: &str, signature: &str, nonce: &str) -> Result<()> {
        let (sub, access) = self.session_sub_and_token()?;
        let url = format!(
            "{}/identity/{}/wallets",
            self.cfg.issuer.trim_end_matches('/'),
            urlencoding_sub(&sub)
        );
        let body = serde_json::json!({
            "address": address,
            "signature": signature,
            "nonce": nonce,
        })
        .to_string();
        self.http.post_json(&url, Some(&access), &body)?;
        Ok(())
    }

    /// Make an already-linked wallet the CANONICAL one — the address the
    /// authority serves as the `wallet_address` claim, and therefore the address
    /// the treasury pays.
    ///
    /// Canonical defaults to FIRST-linked at the authority, so that a restart or
    /// a stray second link can never silently move a member's pay-to address.
    /// That default is right, and it is also why this call has to exist: when a
    /// member's device custody vault is replaced, the desktop mints a NEW custody
    /// EOA and links it, but the claim stays pinned to the wallet linked first.
    /// `walletIsLinked` requires `wallet_address == this device's custody
    /// address`, so onboarding blocks — permanently, and silently, because the
    /// link itself succeeded. Observed live 2026-08-04.
    ///
    /// The authority refuses any address that is not already a PROVEN link for
    /// this sub, so this can only re-order wallets whose ownership the EIP-191
    /// challenge already established. It cannot introduce an address.
    ///
    /// A non-2xx surfaces as an error rather than a silent success: the caller's
    /// next step is to trust that the authority now serves this address.
    pub fn wallet_set_canonical(&self, address: &str) -> Result<()> {
        let (sub, access) = self.session_sub_and_token()?;
        let url = format!(
            "{}/identity/{}/wallets/{}/canonical",
            self.cfg.issuer.trim_end_matches('/'),
            urlencoding_sub(&sub),
            urlencoding_sub(address)
        );
        self.http.post_json(&url, Some(&access), "{}")?;
        Ok(())
    }

    // --- #61: self-published bindings directory (find-via-X) --------------
    // The directory is mounted on the authority (`{issuer}/directory/*`) and Bearer-gated, so these
    // reuse the in-memory access token exactly like `wallet_set_canonical` — the token is NEVER
    // returned to a caller, only the parsed result. The two publish PROOFS (the app's verified social
    // IdentityBinding = ownership_proof, and a fresh directory-scoped `sig` from the SignatureCeremony)
    // are assembled in citrate-core and passed IN; this layer only makes the authenticated call.

    /// Publish (opt-in) a self-published `(platform, handle) ↔ address` binding. Returns the outcome
    /// the authority reports (`"stored"` | `"unchanged"`). A 409 (a newer binding won) or 422 (a proof
    /// failed) surfaces as an error (never a false "published", ADV-9 / Rule 1).
    #[allow(clippy::too_many_arguments)]
    pub fn directory_publish(
        &self,
        platform: &str,
        handle: &str,
        address: &str,
        display_name: Option<&str>,
        bound_at: u64,
        ownership_nonce: &str,
        ownership_sig: &str,
        sig: &str,
    ) -> Result<String> {
        let (_sub, access) = self.session_sub_and_token()?;
        let url = format!(
            "{}/directory/bindings",
            self.cfg.issuer.trim_end_matches('/')
        );
        let mut body = serde_json::json!({
            "platform": platform,
            "handle": handle,
            "address": address,
            "bound_at": bound_at,
            "ownership_proof": { "nonce": ownership_nonce, "signature": ownership_sig },
            "sig": sig,
        });
        if let Some(dn) = display_name.filter(|d| !d.is_empty()) {
            body["display_name"] = serde_json::Value::String(dn.to_string());
        }
        let resp = self
            .http
            .post_json(&url, Some(&access), &body.to_string())?;
        let v: serde_json::Value = serde_json::from_str(&resp).map_err(|_| AuthError::Network)?;
        Ok(v.get("status")
            .and_then(|s| s.as_str())
            .unwrap_or("stored")
            .to_string())
    }

    /// Revoke (tombstone) this member's directory binding for `(platform, handle)`. `sig` is a fresh
    /// signature over the directory revoke statement by the SAME address (assembled in citrate-core).
    pub fn directory_revoke(
        &self,
        platform: &str,
        handle: &str,
        address: &str,
        sig: &str,
    ) -> Result<()> {
        let (_sub, access) = self.session_sub_and_token()?;
        let url = format!(
            "{}/directory/bindings",
            self.cfg.issuer.trim_end_matches('/')
        );
        let body = serde_json::json!({
            "platform": platform,
            "handle": handle,
            "address": address,
            "sig": sig,
        })
        .to_string();
        self.http.delete_json(&url, Some(&access), &body)?;
        Ok(())
    }

    /// Look up the live binding for an EXACT handle. `None` when nobody published it (never a guess).
    pub fn directory_lookup(&self, platform: &str, handle: &str) -> Result<Option<DirectoryHit>> {
        let (_sub, access) = self.session_sub_and_token()?;
        let url = format!(
            "{}/directory/lookup?platform={}&handle={}",
            self.cfg.issuer.trim_end_matches('/'),
            urlencoding_sub(platform),
            urlencoding_sub(handle),
        );
        let resp = self.http.get(&url, Some(&access))?;
        let trimmed = resp.trim();
        if trimmed.is_empty() || trimmed == "null" {
            return Ok(None);
        }
        let v: serde_json::Value = serde_json::from_str(trimmed).map_err(|_| AuthError::Network)?;
        // A miss also arrives as JSON `null`.
        if v.is_null() {
            return Ok(None);
        }
        let address = v.get("address").and_then(|a| a.as_str());
        let bound_at = v.get("bound_at").and_then(|b| b.as_u64());
        match (address, bound_at) {
            (Some(a), Some(t)) => Ok(Some(DirectoryHit {
                address: a.to_string(),
                bound_at: t,
            })),
            _ => Ok(None),
        }
    }

    /// Typeahead search — up to the authority's cap of live bindings whose handle starts with `query`.
    /// Honest-empty on a blank/too-short prefix or no matches (never a fabricated row).
    pub fn directory_search(&self, platform: &str, query: &str) -> Result<Vec<DirectorySearchHit>> {
        let (_sub, access) = self.session_sub_and_token()?;
        let url = format!(
            "{}/directory/search?platform={}&q={}",
            self.cfg.issuer.trim_end_matches('/'),
            urlencoding_sub(platform),
            urlencoding_sub(query),
        );
        let resp = self.http.get(&url, Some(&access))?;
        let arr: Vec<serde_json::Value> = serde_json::from_str(resp.trim()).unwrap_or_default();
        Ok(arr
            .into_iter()
            .filter_map(|v| {
                let handle = v.get("handle").and_then(|h| h.as_str())?.to_string();
                let address = v.get("address").and_then(|a| a.as_str())?.to_string();
                let display_name = v
                    .get("display_name")
                    .and_then(|d| d.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string());
                Some(DirectorySearchHit {
                    handle,
                    address,
                    display_name,
                })
            })
            .collect())
    }

    /// The signed-in sub plus its access token. Both come from the live session;
    /// `NotSignedIn` when there is none.
    fn session_sub_and_token(&self) -> Result<(String, String)> {
        let guard = self.lock();
        let sess = guard.as_ref().ok_or(AuthError::NotSignedIn)?;
        if sess.claims.sub.is_empty() {
            return Err(AuthError::NotSignedIn);
        }
        Ok((sess.claims.sub.clone(), sess.access_token.to_string()))
    }

    /// 0.6.0 L6-WP05 (seam for L0): `POST` a JSON body to `path` on THIS authority, with the live
    /// session's access token as the bearer, and return the response body.
    ///
    /// The connections token relay (`/oauth/relay/v1/{provider}/{token|refresh|revoke}`) is a
    /// Citrate service for signed-in members, so it needs the member's bearer. The access token
    /// still never leaves this module (I-2): the caller names a PATH, never a URL, and the request
    /// always goes to the pinned issuer origin, so the bearer cannot be sent anywhere else. A path
    /// that is not a plain absolute path (`//host`, a scheme, `\`, `@`, `..`) is refused before
    /// any request. `NotSignedIn` with no session; `Unauthorized` without a request when the
    /// session's access token has expired (the caller refreshes, then retries); a reply is
    /// classified as in [`classify_ureq`] (401 is `Unauthorized`, any other non-2xx
    /// `Rejected(status)`, never the body).
    pub fn post_json_to_authority(&self, path: &str, body: &str) -> Result<String> {
        let (url, access) = self.authority_url_and_bearer(path)?;
        self.http.post_json(&url, Some(access.as_str()), body)
    }

    /// CORE-MINT (bundler#25): `GET` `path` on THIS authority with the live session's access token
    /// as the bearer, and return the response body. Same rules as [`Self::post_json_to_authority`]:
    /// a plain absolute path on the pinned issuer only, `NotSignedIn` with no session,
    /// `Unauthorized` without a request when the token has expired, and a non-2xx classified
    /// (`Rejected(status)`, never the body). Used to read the member's PQAccount binding
    /// (`GET /aa/pq-account`).
    pub fn get_json_from_authority(&self, path: &str) -> Result<String> {
        let (url, access) = self.authority_url_and_bearer(path)?;
        self.http.get(&url, Some(access.as_str()))
    }

    /// MINT-062: [`Self::post_json_to_authority`] that keeps the authority's refusal code on a
    /// non-2xx ([`CodedError`]). Same pinning: a plain absolute path on the issuer only,
    /// `NotSignedIn` with no session, `Unauthorized` without a request when the token expired.
    /// Used for `POST /membership/stark/commitment`, whose 403 and 409 each have several causes.
    pub fn post_json_to_authority_coded(&self, path: &str, body: &str) -> CodedResult<String> {
        let (url, access) = self
            .authority_url_and_bearer(path)
            .map_err(CodedError::bare)?;
        self.http.post_json_coded(&url, Some(access.as_str()), body)
    }

    /// MINT-062: [`Self::get_json_from_authority`] that keeps the authority's refusal code.
    pub fn get_json_from_authority_coded(&self, path: &str) -> CodedResult<String> {
        let (url, access) = self
            .authority_url_and_bearer(path)
            .map_err(CodedError::bare)?;
        self.http.get_coded(&url, Some(access.as_str()))
    }

    /// The issuer URL for a plain absolute `path`, plus the live, unexpired access token.
    fn authority_url_and_bearer(&self, path: &str) -> Result<(String, Zeroizing<String>)> {
        let plain = path.starts_with('/')
            && !path.starts_with("//")
            && !path.contains("..")
            && !path
                .bytes()
                .any(|b| matches!(b, b'\\' | b'@' | b':' | b'?' | b'#') || b.is_ascii_whitespace());
        if !plain {
            return Err(AuthError::Rejected(400));
        }
        let access = {
            let guard = self.lock();
            let sess = guard.as_ref().ok_or(AuthError::NotSignedIn)?;
            if sess.claims.sub.is_empty() {
                return Err(AuthError::NotSignedIn);
            }
            if sess.expires_at <= Self::now() {
                return Err(AuthError::Unauthorized);
            }
            Zeroizing::new(sess.access_token.to_string())
        };
        let url = format!("{}{path}", self.cfg.issuer.trim_end_matches('/'));
        Ok((url, access))
    }

    /// CORE-ONBOARD-064: read the member's current membership order from core-membership
    /// (`GET {membership}/api/orders/current`, core-membership#104), so the app can say "Paid"
    /// before the bond is on chain. Returns the status (200 order, 204 no order, 401 refused) and
    /// the body.
    ///
    /// The member's identity id_token goes ONLY here: `membership_base` must be an https URL on a
    /// pinned membership host (`config::CORE_MEMBERSHIP_HOSTS`) with no path, query, fragment,
    /// credentials or port, and the path is fixed. core-membership accepts this token (audience
    /// `citrate-core`) on that one read route only. An id_token within 30 s of its `exp` is not
    /// sent ([`AuthError::Unauthorized`]): the caller refreshes or falls back to chain reads.
    pub fn get_membership_order(&self, membership_base: &str) -> Result<(u16, String)> {
        let url = membership_order_url(membership_base).ok_or(AuthError::Rejected(400))?;
        let (id_token, pq_sig) = {
            let guard = self.lock();
            let sess = guard.as_ref().ok_or(AuthError::NotSignedIn)?;
            if sess.claims.sub.is_empty() {
                return Err(AuthError::NotSignedIn);
            }
            let proof = sess
                .identity_proof
                .as_ref()
                .ok_or(AuthError::Unauthorized)?;
            if proof.exp <= Self::now().saturating_add(ID_TOKEN_SEND_MARGIN_SECS) {
                return Err(AuthError::Unauthorized);
            }
            (proof.id_token.clone(), proof.pq_sig.clone())
        };
        self.http
            .get_with_identity_token(&url, id_token.as_str(), &pq_sig)
    }

    // --- A3.4: KYC seam -------------------------------------------------

    /// The `/kyc/start` URL to open in the browser (S2). Polling is done via
    /// `userinfo` (the `kyc_status` claim) — no separate command needed.
    pub fn kyc_start_url(&self) -> &str {
        &self.cfg.kyc_start
    }

    /// Mint a SUBJECT-BOUND hand-off URL for an authority surface.
    ///
    /// `auth.citrate.ai` used to resolve the acting user from the BROWSER cookie,
    /// so opening a bare `/kyc/start` handed the member whichever account their
    /// browser held — a member could verify the WRONG identity (2026-08-06:
    /// signed in as a test member, KYC opened the admin's verified account).
    ///
    /// citrate-identity #85 closed that: we POST the access token we already hold,
    /// the authority mints a single-use nonce bound to OUR `sub`, and the consuming
    /// page resolves from the nonce and IGNORES the cookie.
    ///
    /// `target` is `"kyc"` or `"account"`. Errors are the caller's cue to fall back
    /// to the bare URL — degraded (cookie-resolved) but not broken.
    pub fn handoff_url(&self, target: &str) -> Result<String> {
        let (_sub, access) = self.session_sub_and_token()?;
        let body = serde_json::json!({ "target": target }).to_string();
        let raw = self
            .http
            .post_json(&self.cfg.kyc_handoff, Some(&access), &body)?;
        let v: serde_json::Value =
            serde_json::from_str(&raw).map_err(|_| AuthError::Rejected(200))?;
        v.get("url")
            .and_then(|u| u.as_str())
            .map(|u| u.to_string())
            .ok_or(AuthError::Rejected(200))
    }

    /// The pinned issuer (the trust anchor). Surfaced so a ceremony can display
    /// the true asker verbatim; carries no secret.
    pub fn issuer(&self) -> &str {
        &self.cfg.issuer
    }

    // --- A3.2: logout ---------------------------------------------------

    /// Sign out (A3.2): wipe the in-memory session, revoke the refresh token at the authority
    /// and erase it from the vault.
    ///
    /// The in-memory session is wiped first and always, so this process holds no live token
    /// whatever follows. The sealed session is erased whatever the lock state of the vault: a
    /// locked vault is opened for the erase alone and locked again
    /// ([`CustodyVault::auto_unlock_scoped`]). The revoke at the authority is best effort (an
    /// unreachable authority does not keep the local secret alive).
    ///
    /// If the sealed session cannot be erased (the vault cannot be opened, or the write fails)
    /// the answer is `Err(Custody)`: the sign-out is not complete and says so. It is recorded
    /// twice, in this process and in a flag beside the vault, and from then on no session is
    /// restored from the sealed token: the next [`Self::refresh`] (the launch resume) erases it
    /// first, and so does the next sign-in, which fails as `Custody` until that erase is done.
    ///
    /// If the flag cannot be written either, the answer is `Err(SignOutNotRecorded)`: this
    /// process still restores nothing, but nothing on disk says so for the next start.
    pub fn logout(&self, vault: &CustodyVault) -> Result<()> {
        let recorded = {
            // #825: a new generation first, so a refresh in flight writes nothing after this.
            let mut generation = self.generation();
            *generation += 1;
            // Wipe the in-memory access token + claims.
            *self.lock() = None;
            // Recorded before the erase is tried and under the generation lock: a refresh
            // either started before this sign-out (and is void) or sees it pending. The flag
            // is for a process that dies before the erase; it erases at its next start.
            self.signout_owed
                .store(true, std::sync::atomic::Ordering::SeqCst);
            vault.set_flag(SIGNOUT_PENDING_FLAG)
        };
        match self.erase_sealed_session(vault) {
            Ok(()) => {
                // The erase is done, so nothing is owed. A flag that cannot be removed here is
                // read as pending later and costs one more (empty) erase; it restores nothing.
                self.signout_owed
                    .store(false, std::sync::atomic::Ordering::SeqCst);
                let _ = vault.clear_flag(SIGNOUT_PENDING_FLAG);
                Ok(())
            }
            Err(_) if recorded.is_err() => Err(AuthError::SignOutNotRecorded),
            Err(e) => Err(e),
        }
    }

    /// Revoke (best effort) and erase the sealed refresh token, opening a locked vault for this
    /// alone. `Err(Custody)` when the vault cannot be opened or the slot cannot be cleared; an
    /// empty slot is a success.
    fn erase_sealed_session(&self, vault: &CustodyVault) -> Result<()> {
        let _open = vault.auto_unlock_scoped().map_err(|_| AuthError::Custody)?;
        // The revocation endpoint comes from discovery (`revocation_endpoint`, served at
        // `/token/revocation`). If the authority is unreachable or advertises none, the network
        // revoke is skipped; the local secret is still erased below.
        if let Ok(refresh) = vault.custody_get(REFRESH_SLOT) {
            if let Ok(refresh_str) = std::str::from_utf8(&refresh) {
                if let Ok(endpoints) = self.discover() {
                    if let Some(revocation) = endpoints.revocation.as_deref() {
                        let _ = self.http.post_form(
                            revocation,
                            &[
                                ("token", refresh_str),
                                ("token_type_hint", "refresh_token"),
                                ("client_id", &self.cfg.client_id),
                            ],
                        );
                    }
                }
            }
        }
        // Clear the vault slot (revocable secret, the A2 F-1 case). An absent slot is a success.
        vault
            .clear_slot(REFRESH_SLOT)
            .map_err(|_| AuthError::Custody)
    }

    // --- status (the ONLY claim-derived boundary — ADV-8) ---------------

    /// Claim-derived status flags. NEVER returns a token. Respects access-token
    /// expiry: an expired in-memory session reads as signed-out flags until a
    /// refresh renews it (the caller decides whether to refresh).
    pub fn status(&self) -> AuthStatus {
        let guard = self.lock();
        match guard.as_ref() {
            Some(sess) if sess.expires_at > Self::now() => AuthStatus::from_claims(&sess.claims),
            // Expired but present: still surface the identity flags (signed in,
            // pending refresh) so the UI does not flap to signed-out on every
            // expiry tick; entitlement remains claim-derived, never a token.
            Some(sess) => AuthStatus::from_claims(&sess.claims),
            None => AuthStatus::signed_out(),
        }
    }

    // --- session helpers ------------------------------------------------

    fn set_session(&self, access_token: &str, expires_in: u64, claims: Claims) {
        *self.lock() = Some(AuthSession {
            access_token: Zeroizing::new(access_token.to_string()),
            expires_at: Self::now() + expires_in,
            claims,
            identity_proof: None,
        });
    }

    fn set_session_token(&self, access_token: &str, expires_in: u64) {
        let mut guard = self.lock();
        match guard.as_mut() {
            Some(sess) => {
                sess.access_token = Zeroizing::new(access_token.to_string());
                sess.expires_at = Self::now() + expires_in;
            }
            None => {
                *guard = Some(AuthSession {
                    access_token: Zeroizing::new(access_token.to_string()),
                    expires_at: Self::now() + expires_in,
                    claims: Claims::default(),
                    identity_proof: None,
                });
            }
        }
    }

    fn set_session_claims(&self, claims: Claims) {
        if let Some(sess) = self.lock().as_mut() {
            sess.claims = claims;
        }
    }

    /// CORE-ONBOARD-064: keep a just-validated id_token and its ML-DSA-65 half on the session
    /// (see [`AuthSession::identity_proof`]). Nothing is kept without both halves and an `exp`.
    fn set_identity_proof(&self, id_token: &str, pq_sig: Option<&str>) {
        let (Some(pq_sig), Some(exp)) = (pq_sig, id_token_exp(id_token)) else {
            return;
        };
        if let Some(sess) = self.lock().as_mut() {
            sess.identity_proof = Some(IdentityProof {
                id_token: Zeroizing::new(id_token.to_string()),
                pq_sig: pq_sig.to_string(),
                exp,
            });
        }
    }
}

/// Map a JWS `alg` string to the `jsonwebtoken::Algorithm`. Returns `None` for
/// an unknown / unsupported alg — including `none` and the HS* family, which A3
/// never verifies (so a header/JWKS advertising them can never pin an accepted
/// alg). Only the RS* / ES* families we can verify are mapped.
fn alg_from_str(s: &str) -> Option<Algorithm> {
    match s {
        "RS256" => Some(Algorithm::RS256),
        "RS384" => Some(Algorithm::RS384),
        "RS512" => Some(Algorithm::RS512),
        "ES256" => Some(Algorithm::ES256),
        "ES384" => Some(Algorithm::ES384),
        _ => None,
    }
}

/// Constant-time byte compare for `state` / `nonce` equality (no early-exit
/// timing signal on a CSRF probe). Length mismatch short-circuits (the length is
/// not the secret; both are our own high-entropy tokens).
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

// ---------------------------------------------------------------------------
// Tauri command surface. Mirrors A2's I-2: NO command returns a token. Every
// command returns AuthStatus (claim-derived flags) or `()`. The token-boundary
// test enumerates these and asserts none carries token bytes.
// ---------------------------------------------------------------------------

use tauri::{Manager, State};

/// Managed Tauri state: the process-wide auth manager.
pub struct AuthState(pub AuthManager);

fn err_str(e: AuthError) -> String {
    e.to_string()
}

/// Non-Linux production browser. No embedded webview or credentials cross the bridge.
#[cfg(not(target_os = "linux"))]
struct TauriOpener(tauri::AppHandle);

#[cfg(not(target_os = "linux"))]
impl SystemBrowser for TauriOpener {
    fn open_url(&self, url: &str) -> Result<()> {
        use tauri_plugin_opener::OpenerExt;
        self.0
            .opener()
            .open_url(url.to_string(), None::<&str>)
            .map_err(|_| AuthError::Network)
    }
}

/// `auth_status` — claim-derived flags ONLY (ADV-8). No token ever crosses here.
#[tauri::command]
pub async fn auth_status(app_h: tauri::AppHandle) -> std::result::Result<AuthStatus, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        let st0 = tauri::Manager::try_state::<AuthState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        auth_status_sync(st0)
    })
    .await
}

/// Blocking body of [`auth_status`]; reached only through [`crate::blocking::off_main`].
pub fn auth_status_sync(state: State<'_, AuthState>) -> std::result::Result<AuthStatus, String> {
    Ok(state.0.status())
}

/// `auth_login` — run the loopback-PKCE flow, presenting the authorize page in the
/// user's SYSTEM browser (v0.5.0-rc.5 FIX 2). Returns claim-derived status (never a
/// token). Needs the custody vault (unlocked) to store the refresh token.
///
/// Why the system browser: macOS blocks WebAuthn inside an embedded WKWebView, so the
/// old in-app popup (CORE-D3.0) could not use passkeys or browser wallet extensions.
/// RFC 8252 recommends the system browser for native apps anyway.
///
/// PRESENTATION SWAP ONLY: discovery + trust anchor, loopback bind (127.0.0.1), PKCE
/// S256, state, nonce, code exchange, RS256 id_token validation and refresh-token
/// custody are unchanged. The browser navigates to the SAME authorize URL and the SAME
/// loopback listener catches `code` + `state` when the authority redirects to
/// `http://127.0.0.1:<port>/auth/callback`.
///
/// Abort: closing the browser tab sends nothing to the loopback, so the wait ends by
/// the app's Cancel (`auth_login_cancel`), a new sign-in attempt (which supersedes this
/// one), or the 300 s timeout. Every exit returns cleanly with no partial session.
#[tauri::command]
pub async fn auth_login(
    app: tauri::AppHandle,
    auth: State<'_, AuthState>,
    custody: State<'_, crate::custody::CustodyState>,
    choose_browser: Option<bool>,
) -> std::result::Result<AuthStatus, String> {
    // ASYNC so Tauri runs this OFF the main thread: the loopback wait blocks for up to
    // CALLBACK_TIMEOUT while the member authenticates in their browser.
    let cancel = auth.0.begin_login_attempt();
    #[cfg(not(target_os = "linux"))]
    let browser = {
        let _ = choose_browser;
        TauriOpener(app.clone())
    };
    #[cfg(target_os = "linux")]
    let browser = linux_browser::Desktop {
        app: &app,
        cancel: &cancel,
        choose: choose_browser == Some(true),
    };
    let result = auth.0.login_with_cancel(&custody.0, &cancel, |url| {
        present_in_system_browser(&browser, url)
    });
    auth.0.end_login_attempt(&cancel);

    // Bring the app back to the front after a completed sign-in (the member was in
    // their browser). Best-effort, on the main thread; a failure changes nothing.
    if result.is_ok() {
        let app_main = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(w) = app_main.get_webview_window("main") {
                let _ = w.set_focus();
            }
        });
    }

    result.map_err(err_str)
}

/// `auth_login_cancel` — abort the in-flight browser sign-in (the Cancel button while
/// "Waiting for your browser"). The awaiting `auth_login` returns
/// `auth: sign-in cancelled` and releases its loopback port; no session is created.
/// True means a pending attempt was cancelled. False means no pending attempt
/// remained, including when the commit already won. No token crosses here.
#[tauri::command]
pub async fn auth_login_cancel(auth: State<'_, AuthState>) -> std::result::Result<bool, String> {
    Ok(auth.0.cancel_login())
}

/// `auth_userinfo` — live `/userinfo` entitlement re-check. Claim-derived only.
/// ASYNC so Tauri runs it OFF the main thread (like `auth_login`): the body makes blocking HTTP
/// round-trips to the authority (discovery + userinfo), which on the main thread would freeze the
/// webview. The OIDC client is bounded by `OIDC_HTTP_TIMEOUT`, so a slow authority fails fast.
#[tauri::command]
pub async fn auth_userinfo(auth: State<'_, AuthState>) -> std::result::Result<AuthStatus, String> {
    auth.0.userinfo().map_err(err_str)
}

/// `auth_refresh` — silent refresh from the vaulted token. Claim-derived only.
/// ASYNC so Tauri runs it OFF the main thread. This runs at launch for a returning user (a vaulted
/// refresh token exists) and makes up to three blocking HTTP round-trips (discovery + token +
/// userinfo); on the main thread that was the login pinwheel. Bounded by `OIDC_HTTP_TIMEOUT`.
///
/// The error is a [`RefreshFailure`]: `kind` says what the failure means (only `refused` is the
/// authority declining the session), `message` is the same token-free text as before. A locked
/// vault is opened for the refresh alone ([`AuthManager::refresh_scoped`]).
#[tauri::command]
pub async fn auth_refresh(
    auth: State<'_, AuthState>,
    custody: State<'_, crate::custody::CustodyState>,
) -> std::result::Result<AuthStatus, RefreshFailure> {
    auth.0
        .refresh_scoped(&custody.0)
        .map_err(RefreshFailure::from)
}

/// `auth_logout` — revoke + clear the vault slot + wipe memory. Returns `()`.
#[tauri::command]
pub async fn auth_logout(app_h: tauri::AppHandle) -> std::result::Result<(), String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        let st0 = tauri::Manager::try_state::<AuthState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let st1 = tauri::Manager::try_state::<crate::custody::CustodyState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        auth_logout_sync(st0, st1)
    })
    .await
}

/// Blocking body of [`auth_logout`]; reached only through [`crate::blocking::off_main`].
pub fn auth_logout_sync(
    auth: State<'_, AuthState>,
    custody: State<'_, crate::custody::CustodyState>,
) -> std::result::Result<(), String> {
    auth.0.logout(&custody.0).map_err(err_str)
}

/// `kyc_start` — open the authority `/kyc/start` in the system browser (S2).
/// Returns `()`. Status is then read via `auth_userinfo` (the `kycStatus` flag).
#[tauri::command]
pub async fn kyc_start(app_h: tauri::AppHandle) -> std::result::Result<(), String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        let st1 = tauri::Manager::try_state::<AuthState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        kyc_start_sync(app_h.clone(), st1)
    })
    .await
}

/// Blocking body of [`kyc_start`]; reached only through [`crate::blocking::off_main`].
pub fn kyc_start_sync(
    app: tauri::AppHandle,
    auth: State<'_, AuthState>,
) -> std::result::Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    // Prefer the authenticated hand-off so the page binds to THIS app's subject.
    // Falling back to the bare URL keeps a signed-out/offline case working, at the
    // old (cookie-resolved) fidelity — degraded, never silently wrong-account,
    // because the UI still names the account it intends.
    let url = auth
        .0
        .handoff_url("kyc")
        .unwrap_or_else(|_| auth.0.kyc_start_url().to_string());
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|_| err_str(AuthError::Network))
}

/// Build the managed auth state for a Tauri build: production authority + ureq.
pub fn build_auth_state() -> AuthState {
    AuthState(AuthManager::new(
        AuthorityConfig::production(),
        Box::new(UreqClient),
    ))
}

#[cfg(test)]
mod tests {
    include!("oidc_tests.rs");
}
