// CORE-A3 — OIDC loopback-PKCE adversarial + integration suite (@rule8 evidence).
//
// Every ADV-* here is written RED-FIRST: the guard is neutralized, the test is
// shown failing, the guard restored, the test green (see the sprint's red→green
// table + the PR body). The whole flow runs HEADLESS against an in-test mock
// OIDC authority that MIRRORS THE REAL auth.citrate.ai: a real std `TcpListener`
// server serving a discovery document (`/.well-known/openid-configuration`)
// whose endpoints are `/auth` (authorization), `/token`, `/me` (userinfo),
// `/jwks`, `/token/revocation`; signing id_tokens with an **RS256** test key
// (the live authority signs RS256 — one RSA JWKS key); and registering the
// `/auth/callback` loopback redirect. Plus the A2 custody vault over an
// in-memory keyring fake. No live authority, real browser, or OS keyring is
// touched; those are honestly out-of-scope for CI and flagged in the sprint.
//
// The mock authority is a #[cfg(test)] fixture. It is NOT shipped (D-A3-2). It
// uses STATIC test RSA keys (embedded below) so no key-gen crate — and in
// particular NOT the banned `rsa` crate (RUSTSEC-2023-0071) — is pulled in;
// signing goes through jsonwebtoken's `aws_lc_rs` backend from a PEM.

use super::*;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};

use jsonwebtoken::{encode, EncodingKey, Header as JwtHeader};
use serde_json::json;

use crate::custody::{CustodyVault, Keyring};

// ===========================================================================
// STATIC test RSA keys (test-only; NEVER shipped). Two independent 2048-bit RSA
// keys: the real signer and an "attacker" key for the OIDC-2 multi-key JWKS
// probe. Each JWK modulus `n` (base64url) is precomputed to match its PEM; the
// exponent is the RSA default `e = AQAB` (65537). Mirrors the live authority's
// single RSA RS256 JWKS key. No `rsa` crate — jsonwebtoken signs from the PEM
// via `aws_lc_rs`.
// ===========================================================================

/// The real test signer (PKCS#8 PEM). Its public JWK is `(TEST_RSA1_N, "AQAB")`.
// CONSUMER-VERIFIERS: RSA-3072 (identity #80 floor; the verifier refuses < 3072 bits). TEST key
// only, never shipped, kept as a fixture file the gitleaks config allowlists by path.
const TEST_RSA1_PEM: &str = include_str!("fixtures/oidc-test-signer-rsa3072.pem");

/// Base64url modulus `n` matching `TEST_RSA1_PEM` (the real signer's JWK).
const TEST_RSA1_N: &str = "rCjJ_25GJYLu749__IKjtKRQ-B0UdU_lon7dQ5Wci65RbW_uCzHy0gsnT_0Oo2IzUsLRRtKJTWJTxy0ArZhVx0Ydj1iDfJ-g3UQ5j78N95Yvb30fhzycOijMw-QuHw5GLAzkInYXAoOIlbZO27ZBxUGEbCPiGTILkhtNVm3ScxIa_C_JwflNxiFHtVepPQW4oZL_rVdIjPG-CpGwqqccY9cx8jwhRXy6MMBhUqnEP6wCUiqv4R_9agweGwTfuUfkGT9ZgkY8sqbf4sV-Y8-Tmyxm-_nqdCP3mD3VempT1XME65bS3tVH7NYXgnk9MeOBOo5BsJzbeqQAbqc9AXEaiD3YlwBOrVNYtsbcIgDpKy8xphAfBRr5k5-HlUVKwVoKD1pu1Ts_9lJHRTMUeg6cc6NYXI5WVeNUYxqXzIkW0X7oHuQNwiOPVLmfWecvzvCTFjEPrKskbiJu2Dkv2q_4r3ZGAT4xSPH8d-ZwWPCq5CEOpokfN48r_QX4S8nvioYz";

/// The "attacker" test key (PKCS#8 PEM). Published FIRST in the OIDC-2 multi-key
/// JWKS probe; signs the token only under the `sign_with_attacker` knob.
const TEST_RSA2_PEM: &str = "-----BEGIN PRIVATE KEY-----
MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC1XNMhJtTTtdhz
RNXiuXwL9Rvt1NnEc+osl5QQLn92fsVYR9P7v0SEP9HrBURFDoxmzuR9b/UKQZRX
kdlMRHotZTYx6JpOc4yjONNemgLzManlHdbUpIDzQZDFmyf5gj6Apgb5KISWnMET
BuFgaNboeVYus/wJ5h4FoTj2WZh//NsSt0YDVAPboA7c1EfgMJmizrhO6T7V8K8m
I2Q9oCTCjCX9yaYf12aa6weRnRcQ2vwXHs9COL89POlB2hsE6UBoxudI9SiZCIBa
LS1z7oLMbIyE+3SFtCp7EXl8PXO9uvmOun1KYX/cJ4Ml6COFwpD9GO9I1Xk6KAZi
0tn5g7vLAgMBAAECggEAbmwL6B1aa2RGWzhH+Xjxe95KmO2FgUUKCQhpD8kftifN
Q8jH2nlD4DlzN+LHBDytY1MIbw8hZJM1HHQil3sB4G3FJ3H1sVpNAHvyxaCDt0o/
pM4cJO/byz/aQ1YKarHQGEf96umugH0EWO9RfX+XiYeG33yaMfS3xrm4ktVOMm3d
GeIQ4wsAuc3EwXyL6Av45SSIghZJQv6L617AujEzdJ2iI29NzlfX5h8sHim5EEts
9PUNfWswJd/8AMq4sfzUKbrrcQj0ezP1gHg0RSwSRR5sTsBDOidQ8QL17DAgUiDr
9pYlMYgvifEgnpisjdI78sxpfTrgp8KHRFZ4wl3VYQKBgQDXyFYm5N/5cwTTvcfC
2RGrsJerq7dRJ8L7obS7NwVJUHa4sBXDxaKD8kzN6nvpfyab8tvCKbzyEQhOWNPK
sSsUWHbOsQTK9X0kgKEG3gmbh3+NALyDj7BIFIAC7JhxLLDACwZMuR75IBWEeiCS
180RMXov+WYQzER5G1AixhF26QKBgQDXKjQXUrqxKSohjZIPb8zq77q6UeCK9b2c
3tAGSpyrMBJhjlACV+l5Nculnu5r+y0FgsCnvLIryO2FDaddS484jtYz5itulpGn
jXIzaHtECGvNU0cGc3OqMmVutrdKo5ykw0Ul2vEkeH7kQLs9Vg7/KpviURaNC8w7
BjaN07hUkwKBgQCkdj6jekHy/+Un9TdxnLxJHVkcMM6RfjqwSvlSz4ap8DfsX9jW
06Uf5+b98r/qoUyuA5XXELS/0peAD1es3we0hBBZTLYYcq6kyZzxfP3ZmpZuw6bq
pvN2nJlMoUM2zxcP59cvVtDyk6+SvvpgsTXM6ubz9aQDHYz6uQSE3G2nMQKBgHe7
R3N3GOZ+5q/3LMEkUJ6nunv2FgKdzt7dalsl59qnDIN3AvTa4NQPaHyIXVp/UkVP
xk9RBMCyteGlgG29Hzy012PYAHEwnmrjnhoXWQi5uutuHQbs9f9Ovf0G9iY1t3RE
KVVwaWIHH216y/bMzdmWZ1pgDzF70DFEOtVfbKK7AoGAHTszyURSXRokla5WmxPs
mYcLgHkGHrlZvR+GRdaPWUv9nH8aHFLf6exLMezZlb6d38FqR88m5xScNbUGZWqQ
aKwrvFVlsP/AyczKAkkSYXVpi/SEV6GGdUMNa91Sw1kzaIGW8Rzne1SBvxsAUCW6
k4m87phrUAqAuut70PKfqOY=
-----END PRIVATE KEY-----";

/// Base64url modulus `n` matching `TEST_RSA2_PEM` (the attacker JWK).
const TEST_RSA2_N: &str = "tVzTISbU07XYc0TV4rl8C_Ub7dTZxHPqLJeUEC5_dn7FWEfT-79EhD_R6wVERQ6MZs7kfW_1CkGUV5HZTER6LWU2MeiaTnOMozjTXpoC8zGp5R3W1KSA80GQxZsn-YI-gKYG-SiElpzBEwbhYGjW6HlWLrP8CeYeBaE49lmYf_zbErdGA1QD26AO3NRH4DCZos64Tuk-1fCvJiNkPaAkwowl_cmmH9dmmusHkZ0XENr8Fx7PQji_PTzpQdobBOlAaMbnSPUomQiAWi0tc-6CzGyMhPt0hbQqexF5fD1zvbr5jrp9SmF_3CeDJegjhcKQ_RjvSNV5OigGYtLZ-YO7yw";

/// RSA public exponent — the RSA default 65537 = `AQAB` (both test keys).
const TEST_RSA_E: &str = "AQAB";

// ===========================================================================
// A2 custody vault over an in-memory keyring (A3's real store dependency).
// ===========================================================================

#[derive(Default)]
struct FakeKeyring {
    store: StdMutex<HashMap<String, Vec<u8>>>,
}
impl Keyring for FakeKeyring {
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

const PASS: &[u8] = b"correct horse battery staple";

/// A shared keyring view so a "restart" can reopen the same vault.
struct Shared(Arc<FakeKeyring>);
impl Keyring for Shared {
    fn get(&self, a: &str) -> std::result::Result<Option<Vec<u8>>, CustodyError> {
        self.0.get(a)
    }
    fn set(&self, a: &str, s: &[u8]) -> std::result::Result<(), CustodyError> {
        self.0.set(a, s)
    }
    fn delete(&self, a: &str) -> std::result::Result<(), CustodyError> {
        self.0.delete(a)
    }
}

/// A fresh unlocked custody vault at a unique temp path (the A3 refresh-token
/// store). Returns the vault + shared keyring + its envelope path (so a "restart"
/// can rebuild a second vault over the SAME on-disk envelope + keyring).
fn fresh_vault() -> (CustodyVault, Arc<FakeKeyring>, PathBuf) {
    let fake = Arc::new(FakeKeyring::default());
    let mut p = std::env::temp_dir();
    let uniq = format!("citrate-core-oidc-test-{}-{}.enc", std::process::id(), {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        N.fetch_add(1, Ordering::Relaxed)
    });
    p.push(uniq);
    let _ = std::fs::remove_file(&p);
    let vault = CustodyVault::new(Box::new(Shared(fake.clone())), p.clone(), 30);
    vault.init(&mut PASS.to_vec()).unwrap();
    vault.unlock(&mut PASS.to_vec()).unwrap();
    (vault, fake, p)
}

/// Rebuild a vault over the SAME envelope + keyring (simulates an app restart).
fn reopen_vault(fake: Arc<FakeKeyring>, path: PathBuf) -> CustodyVault {
    CustodyVault::new(Box::new(Shared(fake)), path, 30)
}

// ===========================================================================
// The mock OIDC authority (D-A3-2). A real TcpListener server signing id_tokens
// with a TEST ES256 key and serving its public coords as JWKS.
// ===========================================================================

struct MockAuthority {
    base: String,
    issuer: String,
    client_id: String,
    behavior: Arc<StdMutex<Behavior>>,
    claims: Arc<StdMutex<serde_json::Value>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

#[derive(Clone)]
struct CodeGrant {
    code_challenge: String,
    nonce: String,
}

#[derive(Clone, Default)]
struct Behavior {
    /// Forge the id_token nonce (ADV-7 nonce).
    forge_nonce: bool,
    /// Sign the id_token with a WRONG key (ADV-7 signature).
    forge_signature: bool,
    /// Emit an expired id_token (ADV-7 exp).
    expired: bool,
    /// Emit a wrong issuer (ADV-7 iss).
    wrong_issuer: bool,
    /// Emit a wrong audience (ADV-7 aud).
    wrong_audience: bool,
    /// OIDC-1: OMIT the `aud` claim entirely (audience-confusion bypass probe).
    omit_aud: bool,
    /// OIDC-2: OMIT the `kid` from the id_token header.
    omit_kid: bool,
    /// OIDC-2: serve a MULTI-KEY JWKS (attacker key first, real key second),
    /// both kid-less, to probe the "first key" fallback.
    multikey_jwks: bool,
    /// A3-04/OIDC-3: on the refresh grant, mint an id_token for a DIFFERENT sub
    /// (subject-substitution probe).
    refresh_wrong_sub: bool,
    /// OIDC-2: sign the id_token with the ATTACKER key (the one published FIRST
    /// in the multi-key JWKS). Under a "first key" fallback + a kid-less token,
    /// this attacker-signed token would VERIFY. The fix rejects kid-less+multikey.
    sign_with_attacker: bool,
    /// NEW-1: emit a MULTI-valued `aud` = [client_id, "attacker-extra"].
    multi_aud: bool,
    /// NEW-1: set `azp` to this value; `None` omits the claim. Combined with
    /// `multi_aud` to probe OIDC Core §3.1.3.7 rules 4–5.
    azp: Option<String>,
    /// A3-AUTH: the discovery document advertises a WRONG `issuer` (an
    /// attacker-authority swap) — the client's trust-anchor gate must reject it.
    wrong_discovery_issuer: bool,
    /// A3-AUTH: sign the id_token with the WRONG alg header (`ES256`) while the
    /// JWKS key is RSA/RS256 — an alg-confusion / header-forgery probe. The
    /// alg-pin (header.alg must equal the JWKS key's alg) must reject it.
    forge_alg_es256: bool,
    /// L0-WP29: answer every refresh grant with this status and body, whatever the token.
    refresh_answer: Option<(u16, String)>,
    /// L0-WP29: read a refresh grant and close the connection without answering.
    refresh_hangup: bool,
    /// L0-WP29: answer every refresh grant with a 302 to this location.
    refresh_redirect: Option<String>,
    /// L0-WP29: the discovery document names this as the token endpoint.
    token_endpoint: Option<String>,
    authorization_endpoint: Option<String>,
    /// L0-WP29: the discovery document names this as the revocation endpoint.
    revocation_endpoint: Option<String>,
    /// CONSUMER-VERIFIERS: the /token response carries NO `citrate_pq_sig` (an RSA-only token).
    omit_pq_sig: bool,
    /// CONSUMER-VERIFIERS: the ML-DSA-65 half is signed by a key this build does not pin.
    pq_sign_unpinned: bool,
    /// CONSUMER-VERIFIERS: the ML-DSA-65 half is valid but over ANOTHER payload (a swapped
    /// id_token with the real token's PQ half).
    pq_sig_other_payload: bool,
}

/// CONSUMER-VERIFIERS: the mock authority's ML-DSA-65 token key (TEST seed, never shipped) and
/// the pin a build that trusts it carries.
const TEST_PQ_KID: &str = "citrate-pq-test-1";
fn test_pq_key(seed: u8) -> (citrate_pqc::sig::PqSigningKey, Vec<u8>) {
    citrate_pqc::sig::PqSigningKey::from_seed(citrate_pqc::sig::PqSigAlg::MlDsa65, &[seed; 32])
        .unwrap()
}
fn test_pq_pin() -> String {
    use base64::Engine as _;
    let (_, pk) = test_pq_key(0x5a);
    format!(
        "{TEST_PQ_KID}:{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(pk)
    )
}

impl MockAuthority {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let base = format!("http://127.0.0.1:{port}");
        let issuer = base.clone();
        let client_id = "citrate-core".to_string();

        // TEST RS256 signing key (never shipped) — mirrors the live authority's
        // single RSA JWKS key. Public modulus/exponent → JWKS. A second, unrelated
        // RSA key (never signs the real token) drives the OIDC-2 multi-key probe.
        let behavior = Arc::new(StdMutex::new(Behavior::default()));
        let claims = Arc::new(StdMutex::new(json!({
            "sub": "usr_2af4c19e",
            "email": "dana.okafor@fastmail.com",
            "wallet_address": "0xabc0000000000000000000000000000000000def",
            "kyc_status": "none",
            "tier": "free",
            "org_id": serde_json::Value::Null,
            "citrate_role": "member",
            "expires_at": "2027-07-11"
        })));

        let srv = ServerCtx {
            base: base.clone(),
            issuer: issuer.clone(),
            client_id: client_id.clone(),
            live_codes: Arc::new(StdMutex::new(HashMap::new())),
            valid_refresh: Arc::new(StdMutex::new(std::collections::HashSet::new())),
            behavior: behavior.clone(),
            claims: claims.clone(),
        };

        let handle = std::thread::spawn(move || {
            for stream in listener.incoming() {
                match stream {
                    Ok(s) => {
                        if srv.handle_conn(s) {
                            break; // shutdown sentinel received
                        }
                    }
                    Err(_) => break,
                }
            }
        });

        MockAuthority {
            base,
            issuer,
            client_id,
            behavior,
            claims,
            handle: Some(handle),
        }
    }

    /// Wire the client to the mock via its DISCOVERY URL only (mirrors prod: the
    /// client hardcodes the discovery URL + issuer trust anchor + client id, and
    /// derives every protocol endpoint from the discovery document).
    fn config(&self) -> AuthorityConfig {
        AuthorityConfig {
            discovery: format!("{}/.well-known/openid-configuration", self.base),
            kyc_start: format!("{}/kyc/start", self.base),
            // The mock authority serves the hand-off mint at the same shape as
            // production (citrate-identity #85); tests that do not exercise it
            // simply never call it.
            kyc_handoff: format!("{}/kyc/handoff", self.base),
            issuer: self.issuer.clone(),
            client_id: self.client_id.clone(),
            identity_pq_pin: test_pq_pin(),
        }
    }

    fn set_claim(&self, key: &str, value: serde_json::Value) {
        self.claims.lock().unwrap()[key] = value;
    }

    fn behavior(&self) -> std::sync::MutexGuard<'_, Behavior> {
        self.behavior.lock().unwrap()
    }

    /// Emulate the browser: hit /authorize, read its 302, then deliver the
    /// loopback callback to the app's listener IN A BACKGROUND THREAD. The
    /// callback GET blocks until the app's listener accepts + responds, which only
    /// happens after `login_with` returns from `open_browser` and enters
    /// `wait_for_callback`; delivering on a thread models a real (async) browser
    /// and avoids a deadlock (the app cannot serve the callback while still inside
    /// this closure).
    fn drive_browser(&self, auth_url: &str) -> Result<()> {
        let loc = location_of(auth_url);
        deliver_callback(loc);
        Ok(())
    }

    /// Test helper: the resolved `Endpoints` for direct-path tests (ADV-2/3/5)
    /// that call the private `exchange_code`/`build_authorize_url` without running
    /// the full login. Mirrors what `discover()` yields from the mock's document.
    fn endpoints(&self) -> Endpoints {
        Endpoints {
            authorization: format!("{}/auth", self.base),
            token: format!("{}/token", self.base),
            userinfo: format!("{}/me", self.base),
            jwks: format!("{}/jwks", self.base),
            revocation: Some(format!("{}/token/revocation", self.base)),
            id_token_signing_algs: vec!["RS256".to_string()],
        }
    }

    /// The authorization-endpoint URL for the mock (the `/auth` path).
    fn authorize_endpoint(&self) -> String {
        format!("{}/auth", self.base)
    }
}

impl Drop for MockAuthority {
    fn drop(&mut self) {
        let _ = ureq::get(format!("{}/__shutdown", self.base)).call();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// The server-side context (owned by the accept thread).
struct ServerCtx {
    /// This authority's base URL — used to build the discovery document's
    /// absolute endpoint URLs (`/auth`, `/token`, `/me`, `/jwks`,
    /// `/token/revocation`), exactly as the live authority advertises them.
    base: String,
    issuer: String,
    client_id: String,
    live_codes: Arc<StdMutex<HashMap<String, CodeGrant>>>,
    valid_refresh: Arc<StdMutex<std::collections::HashSet<String>>>,
    behavior: Arc<StdMutex<Behavior>>,
    claims: Arc<StdMutex<serde_json::Value>>,
}

impl ServerCtx {
    /// Handle one connection. Returns true if it was the shutdown sentinel.
    fn handle_conn(&self, mut stream: TcpStream) -> bool {
        let (method, target, body) = match read_http(&mut stream) {
            Some(v) => v,
            None => return false,
        };
        let stream = &mut stream;
        let path = target.split('?').next().unwrap_or("").to_string();
        let query = parse_query(&target);
        match (method.as_str(), path.as_str()) {
            (_, "/__shutdown") => {
                write_resp(stream, 200, "text/plain", "bye");
                return true;
            }
            // Discovery — the real authority's endpoint paths (/auth, /token, /me,
            // /jwks, /token/revocation), advertised over the well-known doc.
            ("GET", "/.well-known/openid-configuration") => self.handle_discovery(stream),
            ("GET", "/auth") => self.handle_authorize(stream, &query),
            ("POST", "/token") => self.handle_token(stream, &body),
            ("GET", "/jwks") => self.handle_jwks(stream),
            ("GET", "/me") => self.handle_userinfo(stream),
            ("POST", "/token/revocation") => self.handle_revoke(stream, &body),
            // L0-WP29: where `refresh_redirect` points. Not the token endpoint, whatever it says.
            (_, "/elsewhere") => write_resp(
                stream,
                400,
                "application/json",
                "{\"error\":\"invalid_grant\"}",
            ),
            _ => write_resp(stream, 404, "text/plain", "not found"),
        }
        false
    }

    /// Serve the OIDC discovery document, MIRRORING auth.citrate.ai: issuer + the
    /// real endpoint paths (`/auth`, `/token`, `/me`, `/jwks`,
    /// `/token/revocation`) and `id_token_signing_alg_values_supported: ["RS256"]`.
    /// The `omit_discovery_issuer_match` / `wrong_discovery_issuer` knobs probe the
    /// trust-anchor gate.
    fn handle_discovery(&self, stream: &mut TcpStream) {
        let b = self.behavior.lock().unwrap().clone();
        let issuer = if b.wrong_discovery_issuer {
            "https://evil.example".to_string()
        } else {
            self.issuer.clone()
        };
        let doc = json!({
            "issuer": issuer,
            "authorization_endpoint": b.authorization_endpoint.unwrap_or_else(|| format!("{}/auth", self.base)),
            "token_endpoint": b.token_endpoint.clone().unwrap_or_else(|| format!("{}/token", self.base)),
            "userinfo_endpoint": format!("{}/me", self.base),
            "jwks_uri": format!("{}/jwks", self.base),
            "revocation_endpoint": b.revocation_endpoint.clone().unwrap_or_else(|| format!("{}/token/revocation", self.base)),
            "response_types_supported": ["code"],
            "grant_types_supported": ["authorization_code", "refresh_token"],
            "code_challenge_methods_supported": ["S256"],
            "id_token_signing_alg_values_supported": ["RS256"],
            "scopes_supported": ["openid", "profile", "wallet", "kyc", "offline_access"],
        });
        write_resp(stream, 200, "application/json", &doc.to_string());
    }

    fn handle_authorize(&self, stream: &mut TcpStream, q: &HashMap<String, String>) {
        // Enforce S256 server-side — a `plain` (or absent) method is rejected,
        // which proves our client only ever offers S256 (ADV-3).
        if q.get("code_challenge_method").map(String::as_str) != Some("S256") {
            write_resp(stream, 400, "text/plain", "PKCE S256 required");
            return;
        }
        let challenge = q.get("code_challenge").cloned().unwrap_or_default();
        let nonce = q.get("nonce").cloned().unwrap_or_default();
        let state = q.get("state").cloned().unwrap_or_default();
        let redirect = q.get("redirect_uri").cloned().unwrap_or_default();
        let code = format!("code_{}", rand_hex());
        self.live_codes.lock().unwrap().insert(
            code.clone(),
            CodeGrant {
                code_challenge: challenge,
                nonce,
            },
        );
        let location = format!("{redirect}?code={code}&state={state}");
        let resp = format!(
            "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let _ = stream.write_all(resp.as_bytes());
    }

    fn handle_token(&self, stream: &mut TcpStream, body: &str) {
        let form = parse_query(&format!("?{body}"));
        let grant = form.get("grant_type").map(String::as_str).unwrap_or("");
        if grant == "refresh_token" {
            let (answer, hangup, redirect) = {
                let b = self.behavior.lock().unwrap();
                (
                    b.refresh_answer.clone(),
                    b.refresh_hangup,
                    b.refresh_redirect.clone(),
                )
            };
            if hangup {
                let _ = stream.shutdown(std::net::Shutdown::Both);
                return;
            }
            if let Some(location) = redirect {
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
                let _ = stream.shutdown(std::net::Shutdown::Write);
                return;
            }
            if let Some((status, body)) = answer {
                write_resp(stream, status, "application/json", &body);
                return;
            }
            let rt = form.get("refresh_token").cloned().unwrap_or_default();
            if !self.valid_refresh.lock().unwrap().contains(&rt) {
                write_resp(
                    stream,
                    400,
                    "application/json",
                    "{\"error\":\"invalid_grant\"}",
                );
                return;
            }
            // Rotate: invalidate old, issue new.
            self.valid_refresh.lock().unwrap().remove(&rt);
            let new_rt = format!("rt_{}", rand_hex());
            self.valid_refresh.lock().unwrap().insert(new_rt.clone());
            let id_token = self.mint_id_token("", true);
            let out = self.token_json(&id_token, Some(&new_rt));
            write_resp(stream, 200, "application/json", &out);
            return;
        }
        // authorization_code grant.
        let code = form.get("code").cloned().unwrap_or_default();
        let verifier = form.get("code_verifier").cloned().unwrap_or_default();
        let grant = self.live_codes.lock().unwrap().remove(&code); // single-use
        let grant = match grant {
            Some(g) => g,
            None => {
                // Unknown / replayed code (ADV-5).
                write_resp(
                    stream,
                    400,
                    "application/json",
                    "{\"error\":\"invalid_grant\"}",
                );
                return;
            }
        };
        // PKCE S256 check: base64url(sha256(verifier)) must equal the challenge
        // (ADV-2). A wrong/missing verifier fails here.
        let computed = b64url(&sha2::Sha256::digest(verifier.as_bytes()));
        if computed != grant.code_challenge {
            write_resp(
                stream,
                400,
                "application/json",
                "{\"error\":\"invalid_grant\"}",
            );
            return;
        }
        let id_token = self.mint_id_token(&grant.nonce, false);
        let rt = format!("rt_{}", rand_hex());
        self.valid_refresh.lock().unwrap().insert(rt.clone());
        let out = self.token_json(&id_token, Some(&rt));
        write_resp(stream, 200, "application/json", &out);
    }

    fn token_json(&self, id_token: &str, refresh: Option<&str>) -> String {
        let rt = refresh
            .map(|r| format!(",\"refresh_token\":\"{r}\""))
            .unwrap_or_default();
        // CONSUMER-VERIFIERS: the live authority adds `citrate_pq_sig` (identity #80).
        let b = self.behavior.lock().unwrap().clone();
        let pq = if b.omit_pq_sig {
            String::new()
        } else {
            let (key, _) = test_pq_key(if b.pq_sign_unpinned { 0x77 } else { 0x5a });
            let over = if b.pq_sig_other_payload {
                self.mint_id_token("other-payload", false)
            } else {
                id_token.to_string()
            };
            // A probe token that is not RS256 (the ES256 alg-confusion probe) gets no PQ half:
            // the authority never cosigns one, and it is refused either way.
            match citrate_pqc::jws::cosign_compact(&over, TEST_PQ_KID, &key, &mut rand::rngs::OsRng) {
                Ok(sig) => format!(",\"citrate_pq_sig\":\"{sig}\""),
                Err(_) => String::new(),
            }
        };
        format!(
            "{{\"access_token\":\"at_{}\",\"token_type\":\"Bearer\",\"expires_in\":3600,\"id_token\":\"{id_token}\"{rt}{pq}}}",
            rand_hex()
        )
    }

    /// Mint an id_token, honoring the current `behavior` knobs (ADV-7 + OIDC).
    /// `refresh` selects the refresh-grant path (drives `refresh_wrong_sub`).
    fn mint_id_token(&self, nonce: &str, refresh: bool) -> String {
        let b = self.behavior.lock().unwrap().clone();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let exp = if b.expired { now - 3600 } else { now + 3600 };
        let iss = if b.wrong_issuer {
            "https://evil.example".to_string()
        } else {
            self.issuer.clone()
        };
        let aud = if b.wrong_audience {
            "some-other-client".to_string()
        } else {
            self.client_id.clone()
        };
        let effective_nonce = if b.forge_nonce {
            "forged-nonce".to_string()
        } else {
            nonce.to_string()
        };
        let claims = self.claims.lock().unwrap().clone();
        let mut payload = json!({
            "iss": iss,
            "exp": exp,
            "iat": now,
            "nonce": effective_nonce,
        });
        if let Some(obj) = payload.as_object_mut() {
            // OIDC-1 probe: only include `aud` when NOT omitting it.
            if !b.omit_aud {
                // NEW-1 probe: a MULTI-valued aud lists us AND an attacker party.
                if b.multi_aud {
                    obj.insert("aud".to_string(), json!([aud, "attacker-extra"]));
                } else {
                    obj.insert("aud".to_string(), json!(aud));
                }
            }
            // NEW-1 probe: emit `azp` when set.
            if let Some(azp) = &b.azp {
                obj.insert("azp".to_string(), json!(azp));
            }
            if let Some(extra) = claims.as_object() {
                for (k, v) in extra {
                    obj.insert(k.clone(), v.clone());
                }
            }
            // A3-04/OIDC-3 probe: swap the subject on the refresh id_token.
            if refresh && b.refresh_wrong_sub {
                obj.insert("sub".to_string(), json!("attacker-sub"));
            }
        }
        // The live authority signs RS256; the mock mirrors that.
        let mut header = JwtHeader::new(jsonwebtoken::Algorithm::RS256);
        // OIDC-2 probe: optionally omit the header kid.
        if !b.omit_kid {
            header.kid = Some("test-key-1".to_string());
        }
        let key = if b.forge_signature {
            // Sign with the "attacker" RSA key but keep the real key's kid → the
            // JWKS key for that kid won't verify this signature.
            EncodingKey::from_rsa_pem(TEST_RSA2_PEM.as_bytes()).unwrap()
        } else if b.sign_with_attacker {
            // Signed by the attacker key (published FIRST in the multikey JWKS).
            EncodingKey::from_rsa_pem(TEST_RSA2_PEM.as_bytes()).unwrap()
        } else {
            EncodingKey::from_rsa_pem(TEST_RSA1_PEM.as_bytes()).unwrap()
        };
        let jwt = encode(&header, &payload, &key).unwrap();
        if b.forge_alg_es256 {
            // Alg-confusion probe: rewrite the (RS256-signed) token's HEADER to
            // claim `alg:ES256` while the JWKS key is RSA/RS256. jsonwebtoken
            // cannot ENCODE that mismatch directly, so we splice the header JSON
            // and reuse the RS256 signature — the client's alg-pin must reject on
            // `header.alg != key.alg` BEFORE any signature check anyway.
            rewrite_jwt_alg(&jwt, "ES256")
        } else {
            jwt
        }
    }

    fn handle_jwks(&self, stream: &mut TcpStream) {
        let b = self.behavior.lock().unwrap().clone();
        // Mirror the live JWKS: RSA keys with `alg:"RS256"` + modulus/exponent.
        let body = if b.multikey_jwks {
            // OIDC-2 probe: two kid-less keys — an attacker key FIRST, then the
            // real one. A "first key" fallback would verify against the attacker.
            format!(
                "{{\"keys\":[\
                 {{\"kty\":\"RSA\",\"alg\":\"RS256\",\"use\":\"sig\",\"n\":\"{}\",\"e\":\"{}\"}},\
                 {{\"kty\":\"RSA\",\"alg\":\"RS256\",\"use\":\"sig\",\"n\":\"{}\",\"e\":\"{}\"}}]}}",
                TEST_RSA2_N, TEST_RSA_E, TEST_RSA1_N, TEST_RSA_E
            )
        } else {
            format!(
                "{{\"keys\":[{{\"kty\":\"RSA\",\"alg\":\"RS256\",\"use\":\"sig\",\"kid\":\"test-key-1\",\"n\":\"{}\",\"e\":\"{}\"}}]}}",
                TEST_RSA1_N, TEST_RSA_E
            )
        };
        write_resp(stream, 200, "application/json", &body);
    }

    fn handle_userinfo(&self, stream: &mut TcpStream) {
        let claims = self.claims.lock().unwrap().clone();
        write_resp(stream, 200, "application/json", &claims.to_string());
    }

    fn handle_revoke(&self, stream: &mut TcpStream, body: &str) {
        let form = parse_query(&format!("?{body}"));
        if let Some(tok) = form.get("token") {
            self.valid_refresh.lock().unwrap().remove(tok);
        }
        write_resp(stream, 200, "application/json", "{}");
    }
}

// --- tiny HTTP helpers for the mock server ---------------------------------

fn read_http(stream: &mut TcpStream) -> Option<(String, String, String)> {
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .ok()?;
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let reader = &mut reader;
    let mut request_line = String::new();
    reader.read_line(&mut request_line).ok()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            break;
        }
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut body = String::new();
    if content_length > 0 {
        let mut buf = vec![0u8; content_length];
        reader.read_exact(&mut buf).ok()?;
        body = String::from_utf8_lossy(&buf).to_string();
    }
    Some((method, target, body))
}

fn write_resp(stream: &mut TcpStream, status: u16, ctype: &str, body: &str) {
    let reason = match status {
        200 => "OK",
        302 => "Found",
        400 => "Bad Request",
        401 => "Unauthorized",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Not Found",
    };
    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
    // Half-close the WRITE side so the client gets a clean FIN after reading the
    // full response, then keep the read half open briefly so a client still
    // flushing its request body is never RST'd ("Peer disconnected").
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let mut drain = [0u8; 256];
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(200)));
    while let Ok(n) = stream.read(&mut drain) {
        if n == 0 {
            break;
        }
    }
}

fn parse_query(target: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Some(qs) = target.split_once('?').map(|(_, q)| q) {
        for pair in url::form_urlencoded::parse(qs.as_bytes()) {
            map.insert(pair.0.into_owned(), pair.1.into_owned());
        }
    }
    map
}

fn rand_hex() -> String {
    let mut b = [0u8; 8];
    rand::thread_rng().fill_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Rewrite the `alg` in a JWT's header to `new_alg`, keeping the original
/// (RS256) signature. Used only by the alg-confusion probe — the client's
/// alg-pin rejects on the header/JWKS-key alg mismatch before verifying, so the
/// stale signature is irrelevant. base64url decode header → patch `alg` → re-encode.
fn rewrite_jwt_alg(jwt: &str, new_alg: &str) -> String {
    let parts: Vec<&str> = jwt.split('.').collect();
    let header_bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(parts[0])
        .unwrap();
    let mut header: serde_json::Value = serde_json::from_slice(&header_bytes).unwrap();
    header["alg"] = json!(new_alg);
    let new_header = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(serde_json::to_vec(&header).unwrap());
    format!("{}.{}.{}", new_header, parts[1], parts[2])
}

/// Build an AuthManager wired to the mock authority over the real ureq client.
fn manager_for(auth: &MockAuthority) -> AuthManager {
    AuthManager::new(auth.config(), Box::new(UreqClient))
}

/// A ureq agent that does NOT auto-follow redirects, so a test can read the
/// authority's 302 `Location` (to extract the code/state) instead of ureq
/// silently following it to the loopback callback.
fn no_redirect_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .max_redirects(0)
        .max_redirects_will_error(false)
        .build()
        .into()
}

/// GET `url` without following redirects; return the `Location` header of the
/// 302 (the loopback callback URL carrying code+state).
fn location_of(url: &str) -> String {
    let resp = no_redirect_agent().get(url).call().unwrap();
    resp.headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string()
}

/// Deliver a loopback callback URL to the app's listener on a BACKGROUND thread.
/// The GET blocks until the app accepts+serves it (which happens only after the
/// caller returns from `open_browser`), so it must not run inline — that would
/// deadlock the single-threaded login flow.
fn deliver_callback(loc: String) {
    std::thread::spawn(move || {
        let _ = no_redirect_agent().get(&loc).call();
    });
}

// ===========================================================================
// Happy path + integration lifecycle
// ===========================================================================

#[test]
fn login_roundtrip_yields_claims_and_vaults_refresh() {
    let auth = MockAuthority::start();
    auth.set_claim("tier", json!("pilot"));
    let mgr = manager_for(&auth);
    let (vault, _fake, _path) = fresh_vault();

    let status = mgr
        .login_with(&vault, |url| auth.drive_browser(url))
        .expect("login should succeed against the mock authority");

    assert!(status.signed_in);
    assert_eq!(status.tier.as_deref(), Some("pilot"));
    assert_eq!(status.sub.as_deref(), Some("usr_2af4c19e"));
    // A3.2: the refresh token is in the A2 vault slot — NOT in memory/logs/UI.
    let slots = vault.list().unwrap();
    assert!(
        slots.iter().any(|s| s.name == REFRESH_SLOT),
        "refresh token must be persisted in the custody vault"
    );
}

#[test]
fn integration_lifecycle_login_restart_refresh_userinfo_logout() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, fake, path) = fresh_vault();

    // login → refresh token in the vault.
    mgr.login_with(&vault, |url| auth.drive_browser(url))
        .unwrap();
    assert!(vault.list().unwrap().iter().any(|s| s.name == REFRESH_SLOT));

    // "restart": a brand-new manager + a re-opened vault over the same envelope.
    let mgr2 = manager_for(&auth);
    let vault2 = reopen_vault(fake, path);
    vault2.unlock(&mut PASS.to_vec()).unwrap();
    // status is signed-out on the fresh manager (access token was in memory only).
    assert!(!mgr2.status().signed_in);

    // silent refresh reads the vaulted token and re-establishes the session.
    auth.set_claim("tier", json!("pilot"));
    let refreshed = mgr2.refresh(&vault2).expect("silent refresh from vault");
    assert!(refreshed.signed_in);
    assert_eq!(refreshed.tier.as_deref(), Some("pilot"));

    // live /userinfo re-check reflects a claim change (entitlement engine input).
    auth.set_claim("tier", json!("enterprise"));
    auth.set_claim("org_id", json!("BA-7"));
    let info = mgr2.userinfo().unwrap();
    assert_eq!(info.tier.as_deref(), Some("enterprise"));
    assert_eq!(info.org.as_deref(), Some("BA-7"));

    // logout revokes + clears the vault slot + wipes memory.
    mgr2.logout(&vault2).unwrap();
    assert!(!mgr2.status().signed_in);
    assert!(
        !vault2
            .list()
            .unwrap()
            .iter()
            .any(|s| s.name == REFRESH_SLOT),
        "logout must clear the refresh-token vault slot"
    );
    // The now-revoked refresh token can no longer mint a session.
    assert!(mgr2.refresh(&vault2).is_err());
}

// ===========================================================================
// ADV-1 — callback state mismatch (CSRF)
// ===========================================================================

#[test]
fn adv1_state_mismatch_is_rejected() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();

    let r = mgr.login_with(&vault, |url| {
        // Read the authority's 302, then deliver the code with a BAD state.
        let loc = location_of(url);
        let tampered = replace_query(&loc, "state", "attacker-state");
        deliver_callback(tampered);
        Ok(())
    });
    assert_eq!(r.unwrap_err(), AuthError::StateMismatch);
    // GUARD: `constant_time_eq(cb.state, state)` in login_with. RED (guard removed
    // → the tampered state is accepted): confirmed failing; GREEN with the check.
}

// ===========================================================================
// ADV-2 — PKCE verifier mismatch
// ===========================================================================

#[test]
fn adv2_pkce_verifier_mismatch_rejects_token_exchange() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);

    let pkce = super::Pkce::new();
    let redirect = "http://127.0.0.1:1/auth/callback";
    let ep = auth.endpoints();
    let url = build_authorize_url(
        &auth.authorize_endpoint(),
        &auth.config().client_id,
        redirect,
        &pkce.challenge,
        "st",
        "no",
    )
    .unwrap();
    let loc = location_of(&url);
    let code = parse_query(&loc).get("code").cloned().unwrap();

    // Wrong verifier → invalid_grant → TokenExchange error.
    let bad = mgr.exchange_code(&ep, &code, "totally-wrong-verifier", redirect);
    assert_eq!(bad.unwrap_err(), AuthError::TokenExchange);
}

#[test]
fn adv2b_correct_verifier_succeeds() {
    // Positive control: the SAME code shape with the CORRECT verifier exchanges
    // fine — proving ADV-2's failure is the verifier, not a broken exchange.
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let pkce = super::Pkce::new();
    let redirect = "http://127.0.0.1:1/auth/callback";
    let ep = auth.endpoints();
    let url = build_authorize_url(
        &auth.authorize_endpoint(),
        &auth.config().client_id,
        redirect,
        &pkce.challenge,
        "st",
        "no",
    )
    .unwrap();
    let loc = location_of(&url);
    let code = parse_query(&loc).get("code").cloned().unwrap();
    let ok = mgr.exchange_code(&ep, &code, &pkce.verifier, redirect);
    assert!(ok.is_ok());
}

// ===========================================================================
// The authorize request asks for consent, so the refresh token is issued (0.6.2)
// ===========================================================================

/// OpenID Connect Core 11: an authorization server ignores `offline_access` unless the request's
/// `prompt` contains `consent`. Citrate's identity service follows that rule (its client-flow
/// regression test signs `citrate-core` in with `prompt=consent` and then refreshes), and it grants
/// consent to its own first-party clients without a consent page. Without the parameter the token
/// answer carries no refresh token and the session ends with the access token.
#[test]
fn the_authorize_request_asks_for_consent_so_a_refresh_token_is_issued() {
    let url = build_authorize_url(
        "https://auth.example/auth",
        "citrate-core",
        "http://127.0.0.1:1/auth/callback",
        "chal",
        "st",
        "no",
    )
    .unwrap();
    let query: HashMap<String, String> = url::Url::parse(&url)
        .unwrap()
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(query.get("prompt").map(String::as_str), Some("consent"));
    let scope = query.get("scope").cloned().unwrap_or_default();
    assert!(
        scope.split(' ').any(|s| s == "offline_access"),
        "scope was {scope}"
    );
    // One prompt value only: no `none` (which would forbid the sign-in page) beside it.
    assert_eq!(url.matches("prompt=").count(), 1);
}

// ===========================================================================
// ADV-3 — PKCE plain downgrade attempt (S256 enforced)
// ===========================================================================

#[test]
fn adv3_plain_downgrade_rejected_and_client_never_offers_it() {
    let auth = MockAuthority::start();
    let url = build_authorize_url(
        &auth.authorize_endpoint(),
        &auth.config().client_id,
        "http://127.0.0.1:1/auth/callback",
        "chal",
        "st",
        "no",
    )
    .unwrap();
    // (a) Our authorization URL always carries method=S256 — never plain (ADV-3).
    assert!(url.contains("code_challenge_method=S256"));
    assert!(!url.contains("plain"));

    // (b) The authority hard-rejects any non-S256 method — a downgrade probe
    //     yields no 302 (no auth code).
    let downgraded = url.replace("S256", "plain");
    let is_302 = no_redirect_agent()
        .get(&downgraded)
        .call()
        .ok()
        .map(|r| r.headers().get("location").is_some())
        .unwrap_or(false);
    assert!(
        !is_302,
        "a plain PKCE downgrade must not yield an auth code"
    );
}

// ===========================================================================
// A3-AUTH-1 — redirect path. The live authority registered
// `http://127.0.0.1:<port>/auth/callback` (verified 303); the old `/callback`
// path 400s. The full login builds the redirect_uri; assert its PATH is
// `/auth/callback` (RED: reverting to `/callback` makes this assert fail).
// ===========================================================================

#[test]
fn a3auth1_redirect_uri_path_is_auth_callback() {
    // Capture the redirect_uri the login flow actually sends by intercepting the
    // authorization request the mock receives (it echoes `redirect_uri` into its
    // 302 Location). We drive a real login and read the delivered callback path.
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();

    let seen_path = Arc::new(StdMutex::new(String::new()));
    let seen_path2 = seen_path.clone();
    mgr.login_with(&vault, |auth_url| {
        // The mock's 302 Location is `<redirect_uri>?code=..&state=..`; parse the
        // redirect_uri's PATH out of it and record it before delivering.
        let loc = location_of(auth_url);
        let parsed = url::Url::parse(&loc).unwrap();
        *seen_path2.lock().unwrap() = parsed.path().to_string();
        deliver_callback(loc);
        Ok(())
    })
    .unwrap();

    assert_eq!(
        *seen_path.lock().unwrap(),
        "/auth/callback",
        "the loopback redirect path MUST be /auth/callback (authority registration), not /callback"
    );
}

// ===========================================================================
// A3-AUTH-2 — discovery trust anchor. The client fetches the discovery document
// and MUST reject one whose `issuer` != the pinned prod issuer (attacker-
// authority swap). RED: dropping the `doc.issuer != self.cfg.issuer` gate lets
// the swapped-issuer authority's endpoints be consumed.
// ===========================================================================

#[test]
fn a3auth2_discovery_issuer_mismatch_is_rejected() {
    let auth = MockAuthority::start();
    auth.behavior().wrong_discovery_issuer = true;
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    let r = mgr.login_with(&vault, |u| auth.drive_browser(u));
    assert_eq!(
        r.unwrap_err(),
        AuthError::IdTokenInvalid,
        "a discovery doc whose issuer != the trust anchor must fail closed"
    );
    // Nothing vaulted when discovery is rejected.
    assert!(!vault.list().unwrap().iter().any(|s| s.name == REFRESH_SLOT));
}

// ===========================================================================
// A3-AUTH-3 — RS256 verification. The live authority signs RS256 (one RSA JWKS
// key). A valid RS256 id_token is ACCEPTED (positive control — the whole flow
// now runs on RS256, not ES256); a forged-alg header (ES256 stamped on an
// RSA-keyed token) is REJECTED by the alg-pin (header.alg must equal the JWKS
// key's alg). This is the OIDC-1 alg-pin, re-expressed for the RS256 authority.
// ===========================================================================

#[test]
fn a3auth3_valid_rs256_id_token_accepted() {
    // Positive control: with NO tamper the RS256-signed id_token validates and
    // signs the member in — proving the RS256 JWKS path (n/e via aws_lc_rs) works.
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    let st = mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    assert!(st.signed_in);
}

#[test]
fn a3auth3_forged_alg_header_is_rejected() {
    // alg-confusion probe: the token header claims ES256 while the JWKS key is
    // RSA/RS256. Rejected by the alg-pin (`header.alg != key_alg`), backstopped by
    // jsonwebtoken's own `Validation::new(RS256)` — defense in depth. `alg:none`
    // and HS256 headers die the same way (they never equal the RSA key's alg).
    run_id_token_attack(|b| b.forge_alg_es256 = true);
}

#[test]
fn a3auth3_alg_pin_gates_on_discovery_and_verifiable_set() {
    // Unit-isolate the alg-pin's `authority_accepts_alg` (the part jsonwebtoken
    // does NOT do): the accepted alg must be BOTH verifiable by us AND advertised
    // in discovery `id_token_signing_alg_values_supported`.
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);

    // Authority advertises only RS256 (the live shape).
    let rs_only = Endpoints {
        authorization: format!("{}/auth", auth.base),
        token: format!("{}/token", auth.base),
        userinfo: format!("{}/me", auth.base),
        jwks: format!("{}/jwks", auth.base),
        revocation: None,
        id_token_signing_algs: vec!["RS256".to_string()],
    };
    assert!(mgr.authority_accepts_alg(&rs_only, Algorithm::RS256));
    // ES256 is verifiable by us, but NOT advertised → rejected (no silent widen).
    assert!(!mgr.authority_accepts_alg(&rs_only, Algorithm::ES256));
    // HS256 is never verifiable → rejected regardless of advertising.
    assert!(!mgr.authority_accepts_alg(&rs_only, Algorithm::HS256));

    // An authority advertising ES256 too → ES256 now accepted (future per-client).
    let rs_es = Endpoints {
        id_token_signing_algs: vec!["RS256".to_string(), "ES256".to_string()],
        ..rs_only.clone()
    };
    assert!(mgr.authority_accepts_alg(&rs_es, Algorithm::ES256));
    // Empty advertised set → fall back to the verifiable set (thin authority).
    let thin = Endpoints {
        id_token_signing_algs: vec![],
        ..rs_only.clone()
    };
    assert!(mgr.authority_accepts_alg(&thin, Algorithm::RS256));
    assert!(!mgr.authority_accepts_alg(&thin, Algorithm::HS256));
}

// ===========================================================================
// ADV-4 — loopback listener binds 127.0.0.1 only, never 0.0.0.0
// ===========================================================================

#[test]
fn adv4_loopback_binds_localhost_only() {
    let l = LoopbackListener::bind().unwrap();
    let addr = l.listener.local_addr().unwrap();
    assert_eq!(
        addr.ip(),
        std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
        "the callback listener MUST bind 127.0.0.1, never 0.0.0.0 (RFC 8252)"
    );
    assert!(addr.ip().is_loopback());
    assert_ne!(
        addr.ip(),
        std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED)
    );
}

// ===========================================================================
// ADV-5 — authorization-code replay / injection (single-use)
// ===========================================================================

#[test]
fn adv5_code_is_single_use() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let pkce = super::Pkce::new();
    let redirect = "http://127.0.0.1:1/auth/callback";
    let ep = auth.endpoints();
    let url = build_authorize_url(
        &auth.authorize_endpoint(),
        &auth.config().client_id,
        redirect,
        &pkce.challenge,
        "st",
        "no",
    )
    .unwrap();
    let loc = location_of(&url);
    let code = parse_query(&loc).get("code").cloned().unwrap();

    // First exchange succeeds; replay of the SAME code is rejected (single-use).
    assert!(mgr
        .exchange_code(&ep, &code, &pkce.verifier, redirect)
        .is_ok());
    let replay = mgr.exchange_code(&ep, &code, &pkce.verifier, redirect);
    assert_eq!(replay.unwrap_err(), AuthError::TokenExchange);

    // Injection: a code that was never issued is likewise rejected.
    let injected = mgr.exchange_code(&ep, "code_never_issued", &pkce.verifier, redirect);
    assert_eq!(injected.unwrap_err(), AuthError::TokenExchange);
}

// ===========================================================================
// ADV-6 — foreign-origin callback with wrong/no state rejected; listener closes
// ===========================================================================

#[test]
fn adv6_callback_without_state_is_rejected_and_listener_closes() {
    // A callback lacking `state` (a foreign/malformed request) fails closed.
    assert_eq!(
        parse_callback_target("/callback?code=abc").unwrap_err(),
        AuthError::StateMismatch
    );
    assert_eq!(
        parse_callback_target("/callback").unwrap_err(),
        AuthError::StateMismatch
    );
    // A full login where the browser delivers no state fails + releases the port.
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    let r = mgr.login_with(&vault, |url| {
        let loc = location_of(url);
        let stripped = strip_query(&loc, "state");
        deliver_callback(stripped);
        Ok(())
    });
    assert_eq!(r.unwrap_err(), AuthError::StateMismatch);
}

// ===========================================================================
// ADV-7 — id_token nonce / iss / aud / exp / signature each validated
// ===========================================================================

#[test]
fn adv7_forged_nonce_rejected() {
    run_id_token_attack(|b| b.forge_nonce = true);
}
#[test]
fn adv7_wrong_issuer_rejected() {
    run_id_token_attack(|b| b.wrong_issuer = true);
}
#[test]
fn adv7_wrong_audience_rejected() {
    run_id_token_attack(|b| b.wrong_audience = true);
}
#[test]
fn adv7_expired_rejected() {
    run_id_token_attack(|b| b.expired = true);
}
#[test]
fn adv7_forged_signature_rejected() {
    run_id_token_attack(|b| b.forge_signature = true);
}

#[test]
fn adv7_valid_id_token_accepted() {
    // Positive control: with NO tamper, a full login validates + signs in.
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    let st = mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    assert!(st.signed_in);
}

fn run_id_token_attack(set: impl FnOnce(&mut Behavior)) {
    let auth = MockAuthority::start();
    {
        let mut b = auth.behavior();
        set(&mut b);
    }
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    let r = mgr.login_with(&vault, |u| auth.drive_browser(u));
    assert_eq!(
        r.unwrap_err(),
        AuthError::IdTokenInvalid,
        "a tampered id_token must be rejected"
    );
    // Nothing was vaulted on a failed login.
    assert!(!vault.list().unwrap().iter().any(|s| s.name == REFRESH_SLOT));
}

// ===========================================================================
// OIDC-1 — audience-confusion: an id_token that OMITS `aud` must be rejected
// (absence must NOT bypass the audience binding — the classic multi-RP token
// substitution). Red-first: without `set_required_spec_claims(aud)` + the manual
// `aud.contains(client_id)` re-check, an aud-less token was accepted with
// attacker-chosen claims.
// ===========================================================================

#[test]
fn oidc1_absent_aud_is_rejected() {
    run_id_token_attack(|b| b.omit_aud = true);
}

#[test]
fn oidc1_wrong_aud_still_rejected() {
    // Present-but-wrong aud (the original ADV-7 case) remains rejected.
    run_id_token_attack(|b| b.wrong_audience = true);
}

// ===========================================================================
// OIDC-2 — JWKS key selection: a kid-LESS id_token against a MULTI-key JWKS must
// fail closed (no "first key" fallback that an attacker-ordered JWKS could
// exploit). Red-first: the old `_ => true` matcher picked the first (attacker)
// key and accepted a token it did not sign to verify against the real key.
// ===========================================================================

#[test]
fn oidc2_kidless_token_multikey_jwks_is_rejected() {
    // The attacker publishes their key FIRST in a kid-less multi-key JWKS and
    // signs the id_token with it. Under a "first key" fallback this token would
    // VERIFY (attacker forges any claims). The fix rejects kid-less+multikey, so
    // the attacker-signed token is refused.
    run_id_token_attack(|b| {
        b.omit_kid = true;
        b.multikey_jwks = true;
        b.sign_with_attacker = true;
    });
}

#[test]
fn oidc2_kidless_token_single_key_jwks_refused_under_the_dual_rule() {
    // Was the positive control "a kid-less token against a SINGLE-key JWKS validates".
    // CONSUMER-VERIFIERS: a dual-signed token's RS256 header must name its key
    // (citrate_pqc::jws, identity #80 always sets kid), so a kid-less token is now refused
    // even when the JWKS has one key and the RSA and ML-DSA signatures are real.
    let auth = MockAuthority::start();
    {
        let mut b = auth.behavior();
        b.omit_kid = true; // single-key JWKS (multikey_jwks stays false)
    }
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    let err = mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap_err();
    assert_eq!(err, AuthError::IdTokenInvalid);
}

// ===========================================================================
// NEW-1 — multi-aud + azp (OIDC Core §3.1.3.7 rules 4–5). A multi-valued `aud`
// that lists us alongside another party must be rejected UNLESS `azp` names us.
// A single-aud token with an `azp` naming someone else is also rejected.
// ===========================================================================

#[test]
fn new1_multi_aud_without_azp_is_rejected() {
    // aud = [citrate-core, attacker-extra], no azp → reject (§3.1.3.7 rule 4).
    run_id_token_attack(|b| b.multi_aud = true);
}

#[test]
fn new1_multi_aud_with_foreign_azp_is_rejected() {
    // aud multi + azp = attacker-extra (not us) → reject (§3.1.3.7 rule 5).
    run_id_token_attack(|b| {
        b.multi_aud = true;
        b.azp = Some("attacker-extra".to_string());
    });
}

#[test]
fn new1_single_aud_with_foreign_azp_is_rejected() {
    // Single aud (us) but azp names a different party → reject: a present azp
    // must still be us.
    run_id_token_attack(|b| b.azp = Some("attacker-extra".to_string()));
}

#[test]
fn new1_multi_aud_with_our_azp_is_accepted() {
    // Positive control: aud multi + azp = citrate-core (us) → accepted.
    let auth = MockAuthority::start();
    {
        let mut b = auth.behavior();
        b.multi_aud = true;
        b.azp = Some("citrate-core".to_string());
    }
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    let st = mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    assert!(st.signed_in);
}

// ===========================================================================
// A3-04 / OIDC-3 — refresh id_token re-validation + `sub` continuity. A refresh
// response whose id_token is minted for a DIFFERENT subject must be rejected
// (subject substitution), not silently adopted.
// ===========================================================================

#[test]
fn a3_04_refresh_subject_substitution_is_rejected() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    // Establish a session for the legitimate sub.
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    let prior = mgr.status().sub.clone();
    assert!(prior.is_some());
    // The authority now mints refresh id_tokens for a DIFFERENT sub.
    auth.behavior().refresh_wrong_sub = true;
    let r = mgr.refresh(&vault);
    assert_eq!(
        r.unwrap_err(),
        AuthError::IdTokenInvalid,
        "a refresh id_token for a different subject must be rejected"
    );
}

// ===========================================================================
// A3-01 — custody boundary: the `custody_put` INVOKE path must not address a
// backend-owned slot (`oidc-refresh`), so a compromised/XSS'd webview cannot
// overwrite the vaulted refresh token. The in-process `put` (used by the auth
// backend) is unrestricted; the command wrapper is the untrusted boundary.
// ===========================================================================

#[test]
fn a3_01_backend_reserved_slot_predicate() {
    use crate::custody::is_backend_reserved_slot;
    assert!(is_backend_reserved_slot(REFRESH_SLOT));
    assert!(is_backend_reserved_slot("oidc-refresh"));
    assert!(is_backend_reserved_slot("oidc-anything"));
    // Ordinary user slots are NOT reserved (webview may write those).
    assert!(!is_backend_reserved_slot("my-note"));
    assert!(!is_backend_reserved_slot("gateway-key"));
}

#[test]
fn a3_01_in_process_put_still_writes_backend_slot() {
    // The in-process API (what the auth backend uses) can write the reserved slot
    // — only the invoke command is gated. Prove the round-trip still works.
    let (vault, _f, _p) = fresh_vault();
    let mut bytes = b"rt_secret".to_vec();
    vault.put(REFRESH_SLOT, &mut bytes).unwrap();
    let got = vault.custody_get(REFRESH_SLOT).unwrap();
    assert_eq!(&got[..], b"rt_secret");
}

// ===========================================================================
// ADV-8 — token boundary: no invoke command returns a token
// ===========================================================================

#[test]
fn adv8_no_auth_invoke_command_returns_a_token() {
    // Structural boundary proof against the real source: every registered auth
    // command's return type is AuthStatus (claim-derived) or (); NONE is a token.
    let src = include_str!("oidc.rs");

    // AuthStatus must not carry any token field.
    let start = src
        .find("pub struct AuthStatus")
        .expect("AuthStatus exists");
    let body = &src[start..start + 800];
    for f in [
        "access_token",
        "refresh_token",
        "accessToken",
        "refreshToken",
    ] {
        assert!(
            !body.contains(f),
            "AuthStatus must not expose a token field ({f})"
        );
    }

    // NOTE (WP-S1.2): the "auth commands are registered in lib.rs" assertion
    // moved to citrate-core's lib.rs test module (`auth_commands_are_registered`)
    // — after the kit extraction the real generate_handler! registry lives in the
    // app crate, not the kit. This test keeps the oidc.rs SOURCE assertions below.
    // Their #[tauri::command] signatures return AuthStatus or ().
    // Signatures assert the SECURITY property (return type is AuthStatus/(), never a token). Note
    // auth_userinfo/auth_refresh are `async fn` (run off the main thread — the login-pinwheel fix);
    // async changes the threading, NOT the return type, so the token-boundary proof is intact.
    for sig in [
        // HUP-S0.1b: auth_status is an async wrapper (off the main thread) over auth_status_sync;
        // both return AuthStatus, never a token.
        "pub async fn auth_status(app_h: tauri::AppHandle) -> std::result::Result<AuthStatus, String>",
        "pub fn auth_status_sync(state: State<'_, AuthState>) -> std::result::Result<AuthStatus, String>",
        "pub async fn auth_userinfo(auth: State<'_, AuthState>) -> std::result::Result<AuthStatus, String>",
        "pub async fn auth_refresh(",
    ] {
        assert!(src.contains(sig), "expected command signature: {sig}");
    }
    // No command returns TokenResponse — it is confined to the private path.
    assert!(
        !src.contains("-> std::result::Result<TokenResponse"),
        "no command may return TokenResponse"
    );
}

#[test]
fn adv8_status_is_claim_derived_only_at_runtime() {
    // Runtime half: after a real login, the status snapshot serializes to
    // flags/claims and NEVER contains token-shaped material.
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    let st = mgr.status();
    let json = serde_json::to_string(&st).unwrap();
    assert!(!json.contains("at_"), "access-token prefix must not appear");
    assert!(
        !json.contains("rt_"),
        "refresh-token prefix must not appear"
    );
    assert!(st.signed_in);
}

// ===========================================================================
// ADV-9 — refresh token never in logs / errors
// ===========================================================================

#[test]
fn adv9_refresh_token_absent_from_errors() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();

    // Read the raw refresh token from the vault (in-process) so we know its value.
    let rt = vault.custody_get(REFRESH_SLOT).unwrap();
    let rt_str = std::str::from_utf8(&rt).unwrap().to_string();
    assert!(rt_str.starts_with("rt_"));

    // Force a refresh failure (revoke server-side first) and inspect the error.
    let _ = ureq::post(format!("{}/token/revocation", auth.base))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .send(format!("token={rt_str}"));
    let err = mgr.refresh(&vault).unwrap_err();
    let msg = err.to_string();
    assert!(
        !msg.contains(&rt_str) && !msg.contains("rt_"),
        "an error string must never contain the refresh token"
    );

    // Every variant's Display is secret-free.
    for e in [
        AuthError::StateMismatch,
        AuthError::TokenExchange,
        AuthError::IdTokenInvalid,
        AuthError::Timeout,
        AuthError::NotSignedIn,
        AuthError::Custody,
        AuthError::Network,
    ] {
        let s = e.to_string();
        assert!(!s.contains("rt_") && !s.contains("at_"));
    }
}

// ===========================================================================
// ADV-10 — listener timeout / no callback fails closed, port released
// ===========================================================================

#[test]
fn adv10_listener_timeout_fails_closed_and_releases_port() {
    let l = LoopbackListener::bind().unwrap();
    let port = l.port();
    let start = std::time::Instant::now();
    let r = l.wait_for_callback(std::time::Duration::from_millis(150));
    assert_eq!(r.unwrap_err(), AuthError::Timeout);
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
    // The port is released: a fresh bind on the same port eventually succeeds.
    let mut rebound = false;
    for _ in 0..50 {
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            rebound = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        rebound,
        "the loopback port must be released after a timeout"
    );
}

// ===========================================================================
// CORE-D3.0 — in-app popup sign-in: user-cancel / abort path. The popup webview
// itself needs a running Tauri app and is out-of-scope for a Rust unit test
// (flagged in the sprint, same as a real browser is for A3); the AUTH LOGIC is
// tested exactly as A3 does — driving the loopback flow directly. These tests
// cover the NEW cancellation seam that the popup's window-close event drives:
// a cancelled flow returns SignInCancelled, tears down the loopback listener, and
// leaves NO partial session (Rule 1). The presentation swap changes nothing about
// PKCE/state/nonce/exchange/validation, so the whole A3 suite above still applies
// unchanged (it drives the SAME login via the non-cancellable `login_with`).
// ===========================================================================

#[test]
fn d3_0_user_close_before_callback_cancels_cleanly() {
    // Simulate the popup's window-close event firing BEFORE any callback arrives:
    // the open_browser closure sets the cancel token (as the close handler would)
    // and delivers NO callback. The awaiting flow must return SignInCancelled,
    // with no refresh token vaulted and no session established.
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();

    let cancel = super::CancelToken::new();
    let r = mgr.login_with_cancel(&vault, &cancel, |_url| {
        // The user closes the popup instead of authenticating: no callback is
        // delivered; the window-close event cancels the flow.
        cancel.cancel();
        Ok(())
    });

    assert_eq!(
        r.unwrap_err(),
        AuthError::SignInCancelled,
        "a user-closed popup must abort with the honest SignInCancelled error"
    );
    // No partial session: nothing was vaulted and status is signed-out (Rule 1).
    assert!(!vault.list().unwrap().iter().any(|s| s.name == REFRESH_SLOT));
    assert!(!mgr.status().signed_in);
}

#[test]
fn d3_0_cancel_token_unset_completes_a_normal_login() {
    // Positive control: with the SAME cancellable entry point but the token NEVER
    // set, a normal login completes — proving cancellation is the ONLY behavioral
    // difference from `login_with`, and the security flow is otherwise identical.
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();

    let cancel = super::CancelToken::new();
    let st = mgr
        .login_with_cancel(&vault, &cancel, |url| auth.drive_browser(url))
        .expect("an uncancelled cancellable login must succeed");
    assert!(st.signed_in);
    assert!(vault.list().unwrap().iter().any(|s| s.name == REFRESH_SLOT));
}

#[test]
fn d3_0_cancelled_wait_releases_the_loopback_port() {
    // The cancel seam at the listener level: a pre-cancelled token makes
    // wait_for_callback_cancellable return SignInCancelled promptly AND drop the
    // listener, so the loopback port is released (no orphaned listener). Mirrors
    // ADV-10's port-release proof, but for the user-abort exit path.
    let l = LoopbackListener::bind().unwrap();
    let port = l.port();
    let cancel = super::CancelToken::new();
    cancel.cancel();
    let start = std::time::Instant::now();
    let r = l.wait_for_callback_cancellable(std::time::Duration::from_secs(300), &cancel);
    assert_eq!(r.unwrap_err(), AuthError::SignInCancelled);
    // Prompt: it did not wait out the 300s timeout.
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
    // The port is released: a fresh bind on the same port eventually succeeds.
    let mut rebound = false;
    for _ in 0..50 {
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            rebound = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        rebound,
        "a cancelled sign-in must release the loopback port"
    );
}

#[test]
fn d3_0_sign_in_cancelled_error_is_secret_free_and_distinct() {
    // Rule 1 honesty: SignInCancelled is a DISTINCT, secret-free error — never
    // conflated with Timeout, and never carrying token material.
    let s = AuthError::SignInCancelled.to_string();
    assert!(!s.contains("rt_") && !s.contains("at_"));
    assert_ne!(AuthError::SignInCancelled, AuthError::Timeout);
    assert_ne!(AuthError::SignInCancelled, AuthError::Network);
    assert_eq!(s, "auth: sign-in cancelled");
}

// ===========================================================================
// v0.5.0-rc.5 FIX 2 — sign-in in the SYSTEM browser (passkeys).
//
// macOS blocks WebAuthn inside an embedded WKWebView, so passkeys (and wallet
// extensions) failed in the in-app popup. The authorize URL now opens in the
// user's default browser through the `SystemBrowser` seam (tauri-plugin-opener in
// production, a recording mock here), and the SAME loopback listener completes
// the code+PKCE flow. With no window to close, the user's abort is the explicit
// `cancel_login` (the app's Cancel button) or a fresh attempt superseding the old
// one; the 300 s timeout still bounds an abandoned browser tab.
// ===========================================================================

/// A recording `SystemBrowser`: remembers every URL it was asked to open and then
/// runs `then` (drive the mock authority, deliver a tampered callback, or nothing).
struct RecordingBrowser<F: Fn(&str) -> Result<()> + Send + Sync> {
    opened: StdMutex<Vec<String>>,
    then: F,
}

impl<F: Fn(&str) -> Result<()> + Send + Sync> RecordingBrowser<F> {
    fn new(then: F) -> Self {
        RecordingBrowser {
            opened: StdMutex::new(Vec::new()),
            then,
        }
    }
    fn opened(&self) -> Vec<String> {
        self.opened.lock().unwrap().clone()
    }
}

impl<F: Fn(&str) -> Result<()> + Send + Sync> super::SystemBrowser for RecordingBrowser<F> {
    fn open_url(&self, url: &str) -> Result<()> {
        self.opened.lock().unwrap().push(url.to_string());
        (self.then)(url)
    }
}

#[test]
fn fix2_system_browser_receives_the_authorize_url_and_the_loopback_completes_login() {
    let auth = MockAuthority::start();
    auth.set_claim("tier", json!("pilot"));
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    let browser = RecordingBrowser::new(|u: &str| auth.drive_browser(u));

    let cancel = mgr.begin_login_attempt();
    let st = mgr
        .login_with_cancel(&vault, &cancel, |u| {
            super::present_in_system_browser(&browser, u)
        })
        .expect("a system-browser sign-in completes over the loopback");
    mgr.end_login_attempt(&cancel);

    assert!(st.signed_in);
    assert_eq!(st.tier.as_deref(), Some("pilot"));
    let opened = browser.opened();
    assert_eq!(opened.len(), 1, "exactly one browser open per attempt");
    let url = &opened[0];
    assert!(
        url.starts_with(&auth.endpoints().authorization),
        "opens the discovered authorize endpoint"
    );
    assert!(url.contains("code_challenge_method=S256"));
    assert!(url.contains("state=") && url.contains("nonce="));
    assert!(
        url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A"),
        "the loopback redirect is unchanged"
    );
    assert!(
        !url.contains("code_verifier"),
        "the PKCE verifier never leaves the app"
    );
    assert!(vault.list().unwrap().iter().any(|s| s.name == REFRESH_SLOT));
}

#[test]
fn fix2_system_browser_path_still_rejects_a_state_mismatch() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    let browser = RecordingBrowser::new(|u: &str| {
        let loc = location_of(u);
        deliver_callback(replace_query(&loc, "state", "attacker-state"));
        Ok(())
    });
    let cancel = mgr.begin_login_attempt();
    let r = mgr.login_with_cancel(&vault, &cancel, |u| {
        super::present_in_system_browser(&browser, u)
    });
    mgr.end_login_attempt(&cancel);
    assert_eq!(r.unwrap_err(), AuthError::StateMismatch);
    assert!(!mgr.status().signed_in);
    assert!(!vault.list().unwrap().iter().any(|s| s.name == REFRESH_SLOT));
}

#[test]
fn fix2_opener_failure_returns_promptly_without_a_session() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    let browser = RecordingBrowser::new(|_u: &str| Err(AuthError::Network));
    let start = std::time::Instant::now();
    let cancel = mgr.begin_login_attempt();
    let r = mgr.login_with_cancel(&vault, &cancel, |u| {
        super::present_in_system_browser(&browser, u)
    });
    mgr.end_login_attempt(&cancel);
    assert_eq!(r.unwrap_err(), AuthError::Network);
    assert!(
        start.elapsed() < std::time::Duration::from_secs(5),
        "no wait for a callback that cannot come"
    );
    assert!(!mgr.status().signed_in);
}

#[test]
fn wp53_issuer_must_also_own_the_browser_destination() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    for destination in [
        "https://other.example/auth".to_string(),
        format!("{}/auth?state=unexpected", auth.base),
        format!("{}/auth#fragment", auth.base),
    ] {
        auth.behavior().authorization_endpoint = Some(destination);
        let result = mgr.login_with(&vault, |_| Err(AuthError::Network));
        assert_eq!(result.unwrap_err(), AuthError::IdTokenInvalid);
        assert!(!mgr.status().signed_in);
    }
}

#[test]
fn fix2_present_refuses_a_non_web_url_and_never_calls_the_opener() {
    let browser = RecordingBrowser::new(|_u: &str| Ok(()));
    for bad in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "citrate://x",
        "not a url",
    ] {
        assert!(
            super::present_in_system_browser(&browser, bad).is_err(),
            "{bad}"
        );
    }
    assert!(browser.opened().is_empty());
}

#[test]
fn fix2_cancel_login_aborts_a_waiting_browser_sign_in() {
    // The user closed the browser tab: nothing will ever hit the loopback. The
    // app's Cancel button calls `cancel_login`, which must end the wait promptly
    // with SignInCancelled and no partial session.
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    let browser = RecordingBrowser::new(|_u: &str| Ok(())); // opens, user walks away
    let start = std::time::Instant::now();
    let r = std::thread::scope(|sc| {
        let cancel = mgr.begin_login_attempt();
        sc.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(150));
            assert!(mgr.cancel_login(), "an attempt was in flight");
        });
        let r = mgr.login_with_cancel(&vault, &cancel, |u| {
            super::present_in_system_browser(&browser, u)
        });
        mgr.end_login_attempt(&cancel);
        r
    });
    assert_eq!(r.unwrap_err(), AuthError::SignInCancelled);
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
    assert!(!mgr.status().signed_in);
    assert!(!vault.list().unwrap().iter().any(|s| s.name == REFRESH_SLOT));
    // Nothing left in flight afterwards.
    assert!(!mgr.cancel_login());
}

#[test]
fn fix2_a_new_attempt_supersedes_the_prior_one() {
    // Clicking "Continue in your browser" again (after closing the first tab) must
    // not leave the first attempt waiting on its loopback for 300 s.
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let first = mgr.begin_login_attempt();
    let second = mgr.begin_login_attempt();
    assert!(first.is_cancelled(), "the superseded attempt is cancelled");
    assert!(!second.is_cancelled());
    // Ending the FIRST (late) must not clear the second's registration.
    mgr.end_login_attempt(&first);
    assert!(mgr.cancel_login(), "the second attempt is still registered");
    assert!(second.is_cancelled());
    mgr.end_login_attempt(&second);
    assert!(!mgr.cancel_login());
}

/// Pause only the first valid login's JWKS response. The browser callback
/// and token exchange have both finished. A retry can proceed independently.
struct GatedLogin {
    parked: StdMutex<Option<std::sync::mpsc::Sender<()>>>,
    release: StdMutex<std::sync::mpsc::Receiver<()>>,
}

impl HttpClient for GatedLogin {
    fn get(&self, url: &str, bearer: Option<&str>) -> Result<String> {
        let response = UreqClient.get(url, bearer)?;
        if url.ends_with("/jwks") {
            let first = self.parked.lock().unwrap().take();
            if let Some(sender) = first {
                sender.send(()).unwrap();
                self.release
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10))
                    .expect("release the validated login response");
            }
        }
        Ok(response)
    }

    fn post_form(&self, url: &str, form: &[(&str, &str)]) -> Result<String> {
        UreqClient.post_form(url, form)
    }
}

fn late_login_race(retry: bool) {
    let auth = MockAuthority::start();
    let (parked_tx, parked_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let mgr = AuthManager::new(
        auth.config(),
        Box::new(GatedLogin {
            parked: StdMutex::new(Some(parked_tx)),
            release: StdMutex::new(release_rx),
        }),
    );
    let (vault, _f, _p) = fresh_vault();
    let first = mgr.begin_login_attempt();
    std::thread::scope(|scope| {
        let stale =
            scope.spawn(|| mgr.login_with_cancel(&vault, &first, |url| auth.drive_browser(url)));
        parked_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("first login reached identity verification");
        let expected = if retry {
            let second = mgr.begin_login_attempt();
            let status = mgr
                .login_with_cancel(&vault, &second, |url| auth.drive_browser(url))
                .unwrap();
            assert!(status.signed_in);
            assert!(!mgr.cancel_login(), "the session commit already won");
            mgr.end_login_attempt(&second);
            Some(sealed_refresh_token(&vault))
        } else {
            assert!(mgr.cancel_login());
            None
        };
        release_tx.send(()).unwrap();
        let result = stale.join().unwrap();
        mgr.end_login_attempt(&first);
        assert_eq!(result.unwrap_err(), AuthError::SignInCancelled);
        assert_eq!(mgr.status().signed_in, retry);
        assert_eq!(*mgr.generation(), u64::from(retry));
        if let Some(expected) = expected {
            assert!(expected == sealed_refresh_token(&vault));
        } else {
            assert!(!vault.list().unwrap().iter().any(|s| s.name == REFRESH_SLOT));
        }
    });
}

#[test]
fn wp53_cancel_after_callback_leaves_no_sealed_session() {
    late_login_race(false);
}

#[test]
fn wp53_late_response_cannot_overwrite_a_completed_retry() {
    late_login_race(true);
}

#[test]
fn wp53_claim_is_single_use_and_preserves_other_attempts() {
    let attempts = LoginAttempts::default();
    let active = attempts.begin();
    assert_eq!(
        attempts.claim_commit(&CancelToken::new()),
        Err(AuthError::SignInCancelled)
    );
    attempts.claim_commit(&active).unwrap();
    assert!(!attempts.cancel());
    active.cancel();
    assert!(!active.is_cancelled());
    assert_eq!(
        attempts.claim_commit(&active),
        Err(AuthError::SignInCancelled)
    );
    let cancelled = attempts.begin();
    cancelled.clone().cancel();
    assert_eq!(
        attempts.claim_commit(&cancelled),
        Err(AuthError::SignInCancelled)
    );
    attempts.end(&cancelled);
}

#[test]
fn fix2_sign_in_no_longer_uses_an_embedded_webview() {
    // Structural guard: the production command presents through the system
    // browser; no embedded sign-in WebviewWindow exists (macOS blocks WebAuthn there).
    let src = include_str!("oidc.rs");
    let prod = src.split("#[cfg(test)]").next().unwrap_or(src);
    assert!(!prod.contains(&["Webview", "WindowBuilder"].concat()));
    assert!(!prod.contains(&["auth", "-popup"].concat()));
    assert!(prod.contains("present_in_system_browser(&browser"));
}

// --- small query-string editors used by the CSRF tests --------------------

fn replace_query(u: &str, key: &str, val: &str) -> String {
    let mut parsed = url::Url::parse(u).unwrap();
    let pairs: Vec<(String, String)> = parsed
        .query_pairs()
        .map(|(k, v)| {
            if k == key {
                (k.into_owned(), val.to_string())
            } else {
                (k.into_owned(), v.into_owned())
            }
        })
        .collect();
    parsed.query_pairs_mut().clear().extend_pairs(pairs);
    parsed.to_string()
}

fn strip_query(u: &str, key: &str) -> String {
    let mut parsed = url::Url::parse(u).unwrap();
    let pairs: Vec<(String, String)> = parsed
        .query_pairs()
        .filter(|(k, _)| k != key)
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    parsed.query_pairs_mut().clear().extend_pairs(pairs);
    parsed.to_string()
}

// ─────────────────────────────────────────────────────────────────────────────
// HTTP-STATUS FIDELITY — the authority's answer must survive the error mapping.
//
// Regression for the 2026-08-04 wallet-link dead end: every `ureq` failure was
// mapped to `AuthError::Network`, so an expired session (401) surfaced to the
// member as "auth: could not reach the authority" while auth.citrate.ai was
// answering in ~190ms. The remedy for 401 (sign in again) and for a transport
// fault (check the network) are opposite, so collapsing them made the real
// cause undiagnosable from the UI.
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn a_401_is_unauthorized_not_network() {
    // THE regression. An expired/rejected token must never read as unreachable.
    let e = classify_ureq(&ureq::Error::StatusCode(401));
    assert_eq!(e, AuthError::Unauthorized);
    assert_ne!(
        e,
        AuthError::Network,
        "a 401 must not masquerade as a transport failure"
    );
}

#[test]
fn other_non_2xx_keeps_its_status_code() {
    // 409 = wallet already linked to another identity; 400 = replayed nonce.
    assert_eq!(
        classify_ureq(&ureq::Error::StatusCode(409)),
        AuthError::Rejected(409)
    );
    assert_eq!(
        classify_ureq(&ureq::Error::StatusCode(400)),
        AuthError::Rejected(400)
    );
    assert_eq!(
        classify_ureq(&ureq::Error::StatusCode(500)),
        AuthError::Rejected(500)
    );
}

#[test]
fn a_genuine_transport_fault_is_still_network() {
    // Network keeps its meaning: only when nothing was received from the peer.
    let io = ureq::Error::Io(std::io::Error::new(
        std::io::ErrorKind::ConnectionRefused,
        "connection refused",
    ));
    assert_eq!(classify_ureq(&io), AuthError::Network);
}

#[test]
fn each_variant_renders_an_actionable_remedy() {
    // The member-facing string must point at the right fix.
    let unauth = AuthError::Unauthorized.to_string();
    assert!(
        unauth.contains("sign in again"),
        "401 must tell the member to re-authenticate, got: {unauth}"
    );
    assert!(
        !unauth.contains("could not reach"),
        "401 must not blame the connection, got: {unauth}"
    );

    // A rejection must name the status so a support report is actionable.
    let rejected = AuthError::Rejected(409).to_string();
    assert!(
        rejected.contains("409"),
        "the status code must survive, got: {rejected}"
    );

    // And Network still means what it says.
    assert!(AuthError::Network.to_string().contains("could not reach"));
}

#[test]
fn rejected_never_leaks_a_response_body() {
    // ADV-9: only the status code crosses out of the response. `Rejected` holds a
    // u16 by construction, so there is no body to leak — asserted structurally so
    // a future widening to carry the body fails here first.
    let rendered = AuthError::Rejected(403).to_string();
    assert_eq!(
        rendered,
        "auth: the authority rejected the request (HTTP 403)"
    );
}

// Commons CX-S1.2 — the real UreqClient.post_form MUST send `Accept: application/json`, or
// GitHub's token endpoint replies form-encoded and the JSON token-parse fails. Proven over a
// real loopback socket that captures the request bytes (same discipline as the mock authority).
#[test]
fn post_form_sends_accept_application_json() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let n = sock.read(&mut buf).unwrap();
        let req = String::from_utf8_lossy(&buf[..n]).into_owned();
        let body = "{}";
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = sock.write_all(resp.as_bytes());
        req
    });

    let url = format!("http://{addr}/token");
    let out = UreqClient.post_form(&url, &[("grant_type", "authorization_code")]);
    assert!(
        out.is_ok(),
        "post_form should succeed against the loopback server"
    );

    let req = server.join().unwrap().to_lowercase();
    assert!(
        req.contains("accept: application/json"),
        "post_form must send Accept: application/json (GitHub returns form-encoded otherwise); got:\n{req}"
    );
    assert!(req.contains("content-type: application/x-www-form-urlencoded"));
}

// The kidless-token flake (2026-11-28, merge queue): a member's token exchange could fail with
// `TokenExchange` (or `Network` on discovery) because a socket read was interrupted by a signal.
// ureq sets socket timeouts (SO_RCVTIMEO), and Linux never restarts such a read after a signal,
// even with SA_RESTART; ureq before 3.5.0 handed the EINTR back as an error (fixed upstream in
// algesten/ureq#1205). The signal is SIGCHLD from an exiting child: on the build host only SIGCHLD
// reached the process (ftrace), and it is delivered rather than dropped when a thread has signals
// blocked at that moment (glibc's posix_spawn blocks them in the spawning thread), so the
// supervisor spawning and reaping sidecars can interrupt an in-flight sign-in or refresh.
// Here: children are spawned and reaped on other threads while the real UreqClient posts to a
// loopback server that answers after a short delay, so the read is in flight when SIGCHLD lands.
// It discriminates on Linux (CI); on macOS a default-ignored SIGCHLD does not interrupt the read,
// so it passes there with either ureq.
#[cfg(unix)]
#[test]
fn post_form_survives_sigchld_from_children_spawned_on_other_threads() {
    use std::sync::atomic::{AtomicBool, Ordering};
    const CALLS: usize = 60;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let served = Arc::new(AtomicBool::new(false));
    let server = {
        let served = served.clone();
        std::thread::spawn(move || {
            // Serve until the client is done (a failed call must not leave this thread waiting).
            while !served.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut sock, _)) => {
                        sock.set_nonblocking(false).unwrap();
                        let _ = read_http(&mut sock);
                        // Long enough for several children to exit while the client waits in recv.
                        std::thread::sleep(std::time::Duration::from_millis(25));
                        write_resp(&mut sock, 200, "application/json", "{}");
                    }
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(2)),
                }
            }
        })
    };
    let stop = Arc::new(AtomicBool::new(false));
    // `false` (wherever this OS keeps it) twice, and a missing binary (on Linux a spawn that fails
    // after the fork, as the supervisor's spawn-failure tests do).
    let falses = ["/usr/bin/false", "/bin/false"]
        .into_iter()
        .filter(|p| std::path::Path::new(p).exists());
    let bins: Vec<&'static str> = falses
        .clone()
        .chain(falses)
        .take(2)
        .chain(["/nonexistent/citrate-core-test-binary"])
        .collect();
    let spawners: Vec<_> = bins
        .into_iter()
        .map(|bin| {
            let stop = stop.clone();
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let spawned = match std::process::Command::new(bin)
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn()
                    {
                        Ok(mut c) => {
                            let _ = c.wait();
                            true
                        }
                        Err(_) => false,
                    };
                    // macOS reports a missing binary without creating a process: do not spin there.
                    // On Linux the failed spawn did fork a child (and its SIGCHLD), so keep going.
                    if !spawned && cfg!(not(target_os = "linux")) {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                }
            })
        })
        .collect();
    let url = format!("http://{addr}/token");
    let failures: Vec<_> = (0..CALLS)
        .filter_map(|i| {
            UreqClient
                .post_form(&url, &[("grant_type", "authorization_code")])
                .err()
                .map(|e| (i, e))
        })
        .collect();
    stop.store(true, Ordering::Relaxed);
    served.store(true, Ordering::Relaxed);
    for s in spawners {
        s.join().unwrap();
    }
    server.join().unwrap();
    assert!(
        failures.is_empty(),
        "post_form failed while children were exiting: {failures:?}"
    );
}

/// 0.6.0 L6-WP05: records what `post_json_to_authority` sent.
#[derive(Default)]
struct RecordingJson {
    calls: StdMutex<Vec<(String, Option<String>, String)>>,
}
struct RecordingJsonClient(Arc<RecordingJson>);
impl HttpClient for RecordingJsonClient {
    fn get(&self, _url: &str, _bearer: Option<&str>) -> Result<String> {
        Err(AuthError::Network)
    }
    fn post_form(&self, _url: &str, _form: &[(&str, &str)]) -> Result<String> {
        Err(AuthError::Network)
    }
    fn post_json(&self, url: &str, bearer: Option<&str>, body: &str) -> Result<String> {
        self.0.calls.lock().unwrap().push((
            url.to_string(),
            bearer.map(str::to_string),
            body.to_string(),
        ));
        Ok("{\"ok\":true}".to_string())
    }
}

/// L6-WP05: the member's bearer goes to the pinned issuer origin only, on a plain path; a path
/// that could steer it elsewhere is refused before any request, and no session means NotSignedIn.
#[test]
fn l6_wp05_post_json_to_authority_sends_the_bearer_to_the_issuer_only() {
    let rec = Arc::new(RecordingJson::default());
    let mgr = AuthManager::new(
        AuthorityConfig::production(),
        Box::new(RecordingJsonClient(rec.clone())),
    );
    assert_eq!(
        mgr.post_json_to_authority("/oauth/relay/v1/github/token", "{}"),
        Err(AuthError::NotSignedIn)
    );
    assert!(rec.calls.lock().unwrap().is_empty());

    mgr.set_session(
        "FIXTURE-MEMBER-AT",
        3600,
        Claims {
            sub: "did:citrate:fixture".to_string(),
            ..Claims::default()
        },
    );
    let out = mgr
        .post_json_to_authority("/oauth/relay/v1/github/token", "{\"code\":\"c\"}")
        .expect("posted");
    assert_eq!(out, "{\"ok\":true}");
    {
        let calls = rec.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(
            calls[0].0,
            "https://auth.citrate.ai/oauth/relay/v1/github/token"
        );
        assert_eq!(calls[0].1.as_deref(), Some("FIXTURE-MEMBER-AT"));
        assert_eq!(calls[0].2, "{\"code\":\"c\"}");
    }

    for bad in [
        "oauth/relay",
        "//evil.example/x",
        "/x@evil.example",
        "/x:443",
        "/../x",
        "/x\\y",
        "/x?to=evil",
        "/x#frag",
        "/x y",
        "https://evil.example/x",
    ] {
        assert_eq!(
            mgr.post_json_to_authority(bad, "{}"),
            Err(AuthError::Rejected(400)),
            "{bad}"
        );
    }
    assert_eq!(
        rec.calls.lock().unwrap().len(),
        1,
        "no refused path was sent"
    );

    // An expired session token is never sent: the caller refreshes first.
    mgr.set_session(
        "FIXTURE-MEMBER-AT-OLD",
        0,
        Claims {
            sub: "did:citrate:fixture".to_string(),
            ..Claims::default()
        },
    );
    assert_eq!(
        mgr.post_json_to_authority("/oauth/relay/v1/github/token", "{}"),
        Err(AuthError::Unauthorized)
    );
    assert_eq!(
        rec.calls.lock().unwrap().len(),
        1,
        "an expired bearer was not sent"
    );
}

/// L6-WP05 (P3): the real `UreqClient::post_json` never follows a redirect, so the bearer that
/// `post_json_to_authority` pins to the issuer cannot be carried to a host a 3xx names. Proven
/// over two real loopback sockets: the first answers 307 to the second, which must never be hit.
#[test]
fn l6_wp05_post_json_never_follows_a_redirect() {
    let elsewhere = TcpListener::bind("127.0.0.1:0").unwrap();
    let elsewhere_addr = elsewhere.local_addr().unwrap();
    elsewhere.set_nonblocking(true).unwrap();
    let first = TcpListener::bind("127.0.0.1:0").unwrap();
    let first_addr = first.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = first.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = sock.read(&mut buf).unwrap();
        let resp = format!(
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{elsewhere_addr}/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let _ = sock.write_all(resp.as_bytes());
    });

    let url = format!("http://{first_addr}/oauth/relay/v1/github/token");
    let out = UreqClient.post_json(&url, Some("FIXTURE-MEMBER-AT"), "{}");
    server.join().unwrap();
    assert_eq!(
        out,
        Err(AuthError::Rejected(307)),
        "a 3xx is refused, not read"
    );
    assert!(
        elsewhere.accept().is_err(),
        "the redirect target must never receive a connection"
    );
}

// ===========================================================================
// #825 (L3-WP19b review): a refresh that started before a sign-out never writes after it
// ===========================================================================

/// Delegates to ureq, but parks a `grant_type=refresh_token` exchange until released.
struct GatedRefresh {
    parked: std::sync::mpsc::Sender<()>,
    release: StdMutex<std::sync::mpsc::Receiver<()>>,
}

impl HttpClient for GatedRefresh {
    fn get(&self, url: &str, bearer: Option<&str>) -> Result<String> {
        UreqClient.get(url, bearer)
    }
    fn post_form(&self, url: &str, form: &[(&str, &str)]) -> Result<String> {
        let refreshing = form
            .iter()
            .any(|(k, v)| *k == "grant_type" && *v == "refresh_token");
        let out = UreqClient.post_form(url, form);
        if refreshing {
            let _ = self.parked.send(());
            let _ = self.release.lock().unwrap().recv();
        }
        out
    }
}

#[test]
fn issue_825_a_refresh_overtaken_by_sign_out_and_sign_in_writes_nothing() {
    let auth = MockAuthority::start();
    let (parked_tx, parked_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let mgr = Arc::new(AuthManager::new(
        auth.config(),
        Box::new(GatedRefresh {
            parked: parked_tx,
            release: StdMutex::new(release_rx),
        }),
    ));
    let (vault, _f, _p) = fresh_vault();
    let vault = Arc::new(vault);
    mgr.login_with(&vault, |url| auth.drive_browser(url))
        .unwrap();

    // A refresh from the first session reaches the authority and is parked with its answer.
    let (m, v) = (mgr.clone(), vault.clone());
    let stale = std::thread::spawn(move || m.refresh(&v));
    parked_rx.recv().expect("the refresh exchange ran");

    // Meanwhile the member signs out and straight back in.
    mgr.logout(&vault).unwrap();
    mgr.login_with(&vault, |url| auth.drive_browser(url))
        .unwrap();
    let new_token = vault
        .custody_get(REFRESH_SLOT)
        .expect("the new session's token")
        .to_vec();

    release_tx.send(()).unwrap();
    let r = stale.join().unwrap();
    assert_eq!(
        r.unwrap_err(),
        AuthError::NotSignedIn,
        "the stale refresh reports the sign-out"
    );
    assert_eq!(
        vault
            .custody_get(REFRESH_SLOT)
            .expect("still the new token")
            .to_vec(),
        new_token,
        "the stale refresh must not overwrite the new session's refresh token"
    );
    assert!(mgr.status().signed_in, "the new session stands");
}

// ===========================================================================
// CONSUMER-VERIFIERS (owner R3.5/R6.1/R7.7): identity tokens are dual-signed and Core REQUIRES
// the ML-DSA-65 half (`citrate_pq_sig`) under the identity key pinned in the build. Red first:
// before the change an RS256-only token signed in, and an empty pin was not a refusal.
// ===========================================================================

#[test]
fn cv_a_dual_signed_token_with_the_pinned_key_signs_in() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    assert!(mgr.status().sub.is_some());
}

#[test]
fn cv_an_rsa_only_token_without_citrate_pq_sig_is_refused() {
    run_id_token_attack(|b| b.omit_pq_sig = true);
}

#[test]
fn cv_an_ml_dsa_half_from_an_unpinned_key_is_refused() {
    run_id_token_attack(|b| b.pq_sign_unpinned = true);
}

#[test]
fn cv_an_ml_dsa_half_over_another_payload_is_refused() {
    run_id_token_attack(|b| b.pq_sig_other_payload = true);
}

#[test]
fn cv_an_empty_pin_refuses_every_token_with_a_clear_error() {
    let auth = MockAuthority::start();
    let mut cfg = auth.config();
    cfg.identity_pq_pin = String::new();
    let mgr = AuthManager::new(cfg, Box::new(UreqClient));
    let (vault, _f, _p) = fresh_vault();
    let err = mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap_err();
    assert_eq!(err, AuthError::IdentityPqNotPinned);
    assert!(err.to_string().contains("pins no identity ML-DSA-65 key"));
    assert!(!vault.list().unwrap().iter().any(|s| s.name == REFRESH_SLOT));
}

#[test]
fn cv_production_reads_the_build_pin_and_it_is_empty_or_valid() {
    let cfg = AuthorityConfig::production();
    assert_eq!(cfg.identity_pq_pin, crate::identity_pq_pin::IDENTITY_PQ_PIN);
    match citrate_pqc::jws::PqPinSet::parse(&cfg.identity_pq_pin) {
        Ok(_) | Err(citrate_pqc::jws::JwsError::NotPinned) => {}
        Err(e) => panic!("the committed identity pin is malformed: {e}"),
    }
}

/// The soak key sitting (2026-12-10, `ceremony_kind` soak) minted the identity ML-DSA-65 token
/// key. Source: `identity.pq_pin` of the sitting's outputs file (POST-import sha256
/// baeb62b99b77c92d78b72b88ea59296efe4f9664bd98d937ef21bcc4159c81af). The build pins exactly
/// that key: its kid, one key (no successor yet), 1952 bytes, SHA-256 of the key bytes.
#[test]
fn cv_the_build_pins_the_soak_sitting_identity_key() {
    use base64::Engine as _;
    use sha2::Digest as _;
    let pin = crate::identity_pq_pin::IDENTITY_PQ_PIN;
    citrate_pqc::jws::PqPinSet::parse(pin).expect("the committed identity pin parses");
    let (kid, key) = pin.split_once(':').expect("<kid>:<base64url key>");
    assert_eq!(kid, "citrate-soak-pq-a1058a139f423782");
    assert!(!key.contains(','), "one key, no rotation successor");
    let key = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(key)
        .expect("base64url");
    assert_eq!(key.len(), 1952);
    assert_eq!(
        hex::encode(sha2::Sha256::digest(&key)),
        "a1058a139f423782aaa0ec14de950aba445a3dc7096c0023f3e00cb494fd8068"
    );
}

#[test]
fn cv_a_refresh_without_the_ml_dsa_half_is_refused() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    auth.behavior().omit_pq_sig = true;
    assert_eq!(mgr.refresh(&vault).unwrap_err(), AuthError::IdTokenInvalid);
    // The refused refresh consumed the mock's rotating refresh token: sign in again.
    auth.behavior().omit_pq_sig = false;
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    auth.behavior().pq_sign_unpinned = true;
    assert_eq!(mgr.refresh(&vault).unwrap_err(), AuthError::IdTokenInvalid);
}

#[test]
fn cv_rsa_keys_under_3072_bits_are_refused() {
    assert_eq!(rsa_modulus_bits(TEST_RSA1_N), 3072);
    assert_eq!(rsa_modulus_bits(TEST_RSA2_N), 2048);
    assert!(rsa_modulus_bits(TEST_RSA2_N) < RSA_MIN_BITS);
    assert_eq!(rsa_modulus_bits("not base64!"), 0);
    assert_eq!(rsa_modulus_bits("AAAA"), 0);
}

/// CORE-MINT (bundler#25): records what `get_json_from_authority` sent.
#[derive(Default)]
struct RecordingGet {
    calls: StdMutex<Vec<(String, Option<String>)>>,
}
struct RecordingGetClient(Arc<RecordingGet>);
impl HttpClient for RecordingGetClient {
    fn get(&self, url: &str, bearer: Option<&str>) -> Result<String> {
        self.0
            .calls
            .lock()
            .unwrap()
            .push((url.to_string(), bearer.map(str::to_string)));
        Ok("{\"account\":\"0x\"}".to_string())
    }
    fn post_form(&self, _url: &str, _form: &[(&str, &str)]) -> Result<String> {
        Err(AuthError::Network)
    }
}

/// The member's bearer goes to the pinned issuer origin only, on a plain path, for a GET too
/// (the member PQAccount binding read, `GET /aa/pq-account`).
#[test]
fn core_mint_get_json_from_authority_sends_the_bearer_to_the_issuer_only() {
    let rec = Arc::new(RecordingGet::default());
    let mgr = AuthManager::new(
        AuthorityConfig::production(),
        Box::new(RecordingGetClient(rec.clone())),
    );
    assert_eq!(
        mgr.get_json_from_authority("/aa/pq-account"),
        Err(AuthError::NotSignedIn)
    );
    mgr.set_session(
        "FIXTURE-MEMBER-AT",
        3600,
        Claims {
            sub: "did:citrate:fixture".to_string(),
            ..Claims::default()
        },
    );
    assert_eq!(
        mgr.get_json_from_authority("/aa/pq-account").expect("got"),
        "{\"account\":\"0x\"}"
    );
    {
        let calls = rec.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "https://auth.citrate.ai/aa/pq-account");
        assert_eq!(calls[0].1.as_deref(), Some("FIXTURE-MEMBER-AT"));
    }
    for bad in [
        "aa",
        "//evil.example/x",
        "/x?y",
        "/../x",
        "https://evil.example/x",
    ] {
        assert_eq!(
            mgr.get_json_from_authority(bad),
            Err(AuthError::Rejected(400)),
            "{bad}"
        );
    }
    assert_eq!(
        rec.calls.lock().unwrap().len(),
        1,
        "no refused path was sent"
    );
    mgr.set_session(
        "FIXTURE-MEMBER-AT-OLD",
        0,
        Claims {
            sub: "did:citrate:fixture".to_string(),
            ..Claims::default()
        },
    );
    assert_eq!(
        mgr.get_json_from_authority("/aa/pq-account"),
        Err(AuthError::Unauthorized)
    );
    assert_eq!(
        rec.calls.lock().unwrap().len(),
        1,
        "an expired token is never sent"
    );
}

// ===========================================================================
// L0-WP29 (core#1754, hardening): what a failed silent refresh means is carried by a kind, and
// only the token endpoint's own `invalid_grant` answer is the kind that ends a session.
// `auth_refresh` opens a locked vault for the refresh alone.
// ===========================================================================

/// A vault provisioned the way the app does it (device-bound, no member passphrase), so it can
/// be opened again by `ensure_auto_unlocked` and `auto_unlock_scoped` after a lock.
fn device_vault() -> CustodyVault {
    let fake = Arc::new(FakeKeyring::default());
    let mut p = std::env::temp_dir();
    let uniq = format!("citrate-core-oidc-wp29-{}-{}.enc", std::process::id(), {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        N.fetch_add(1, Ordering::Relaxed)
    });
    p.push(uniq);
    let _ = std::fs::remove_file(&p);
    let vault = CustodyVault::new(Box::new(Shared(fake)), p, 30);
    vault.ensure_auto_unlocked().unwrap();
    vault
}

fn sealed_refresh_token(vault: &CustodyVault) -> String {
    let rt = vault.custody_get(REFRESH_SLOT).expect("the sealed token");
    std::str::from_utf8(&rt).unwrap().to_string()
}

#[test]
fn wp29_only_invalid_grant_from_the_token_endpoint_is_a_refusal() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    let sealed = sealed_refresh_token(&vault);

    // The authority's decision: RFC 6749 5.2 `invalid_grant`, on a 400 or a 401.
    for status in [400u16, 401] {
        auth.behavior().refresh_answer = Some((
            status,
            "{\"error\":\"invalid_grant\",\"error_description\":\"grant request is invalid\"}"
                .to_string(),
        ));
        let err = mgr.refresh(&vault).unwrap_err();
        assert_eq!(err, AuthError::GrantRefused, "HTTP {status} invalid_grant");
        assert_eq!(err.refresh_failure_kind(), RefreshFailureKind::Refused);
    }

    // Everything else the token endpoint can answer is NOT a decision about the session.
    let not_a_decision: [(u16, &str); 9] = [
        (500, "{\"error\":\"server_error\"}"),
        (502, "<html>bad gateway</html>"),
        (503, "{\"error\":\"temporarily_unavailable\"}"),
        (503, "{\"error\":\"invalid_grant\"}"),
        (429, "{\"error\":\"slow_down\"}"),
        (429, "{\"error\":\"invalid_grant\"}"),
        (408, ""),
        (400, "{\"error\":\"invalid_client\"}"),
        (400, "not json"),
    ];
    for (status, body) in not_a_decision {
        auth.behavior().refresh_answer = Some((status, body.to_string()));
        let err = mgr.refresh(&vault).unwrap_err();
        assert_eq!(err, AuthError::Rejected(status), "HTTP {status} {body}");
        assert_eq!(
            err.refresh_failure_kind(),
            RefreshFailureKind::Transient,
            "HTTP {status} {body}"
        );
    }

    // No failure above touched the sealed token, and it still works once the authority answers.
    assert_eq!(sealed_refresh_token(&vault), sealed);
    auth.behavior().refresh_answer = None;
    assert!(mgr.refresh(&vault).expect("the session is intact").signed_in);
}

#[test]
fn wp29_a_refresh_that_gets_no_answer_is_transient_and_keeps_the_sealed_token() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    let sealed = sealed_refresh_token(&vault);

    // The token endpoint takes the request and drops the connection.
    auth.behavior().refresh_hangup = true;
    let err = mgr.refresh(&vault).unwrap_err();
    assert_eq!(err, AuthError::Network);
    assert_eq!(err.refresh_failure_kind(), RefreshFailureKind::Transient);
    assert_eq!(sealed_refresh_token(&vault), sealed);

    // The same member, the same sealed token, a working authority: the session resumes.
    auth.behavior().refresh_hangup = false;
    assert!(mgr.refresh(&vault).expect("the session is intact").signed_in);
}

#[test]
fn wp29_a_revoked_token_is_refused_by_kind() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    let rt = sealed_refresh_token(&vault);
    let _ = ureq::post(format!("{}/token/revocation", auth.base))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .send(format!("token={rt}"));
    let failure = RefreshFailure::from(mgr.refresh(&vault).unwrap_err());
    assert_eq!(failure.kind, RefreshFailureKind::Refused);
    assert!(!failure.message.contains(&rt) && !failure.message.contains("rt_"));
    // The launch notice on the app side still reads these words for a declined session.
    assert!(failure.message.contains("token exchange rejected"));
}

#[test]
fn wp29_every_auth_error_has_a_kind_and_only_one_is_a_refusal() {
    use RefreshFailureKind::*;
    let table = [
        (AuthError::GrantRefused, Refused),
        (AuthError::Custody, Locked),
        (AuthError::NotSignedIn, NotSignedIn),
        (AuthError::IdTokenInvalid, Invalid),
        (AuthError::IdentityPqNotPinned, Invalid),
        (AuthError::StateMismatch, Invalid),
        (AuthError::Network, Transient),
        (AuthError::Unauthorized, Transient),
        (AuthError::Rejected(400), Transient),
        (AuthError::Rejected(401), Transient),
        (AuthError::Rejected(429), Transient),
        (AuthError::Rejected(503), Transient),
        (AuthError::Unavailable, Transient),
        (AuthError::Timeout, Transient),
        (AuthError::BrowserUnavailable, Transient),
        (AuthError::TokenExchange, Transient),
        (AuthError::SignInCancelled, Transient),
    ];
    for (err, kind) in table {
        assert_eq!(err.refresh_failure_kind(), kind, "{err:?}");
        let s = err.to_string();
        assert!(!s.contains("rt_") && !s.contains("at_"), "{err:?}");
    }
}

#[test]
fn wp29_the_failure_crosses_the_bridge_as_kind_and_message() {
    for (err, kind) in [
        (AuthError::GrantRefused, "refused"),
        (AuthError::Network, "transient"),
        (AuthError::Custody, "locked"),
        (AuthError::NotSignedIn, "notSignedIn"),
        (AuthError::IdTokenInvalid, "invalid"),
    ] {
        let text = err.to_string();
        let wire = serde_json::to_value(RefreshFailure::from(err)).unwrap();
        assert_eq!(wire, json!({ "kind": kind, "message": text }));
    }
    // The command returns it (the token-boundary test above pins the other signatures).
    let src = include_str!("oidc.rs");
    assert!(src.contains(") -> std::result::Result<AuthStatus, RefreshFailure> {"));
}

#[test]
fn wp29_a_scoped_refresh_locks_a_vault_it_found_locked() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let vault = device_vault();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();

    // The vault locked itself (auto-lock) while the app stayed open.
    vault.lock();
    assert!(!vault.is_unlocked());
    let before = {
        vault.ensure_auto_unlocked().unwrap();
        let rt = sealed_refresh_token(&vault);
        vault.lock();
        rt
    };

    let st = mgr.refresh_scoped(&vault).expect("the refresh ran");
    assert!(st.signed_in);
    assert!(
        !vault.is_unlocked(),
        "a refresh that found the vault locked leaves it locked"
    );
    // It did its work inside the scope: the rotated token is sealed.
    vault.ensure_auto_unlocked().unwrap();
    assert_ne!(sealed_refresh_token(&vault), before);
}

#[test]
fn wp29_a_scoped_refresh_leaves_an_open_vault_open() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let vault = device_vault();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    assert!(vault.is_unlocked());
    assert!(mgr.refresh_scoped(&vault).expect("the refresh ran").signed_in);
    assert!(
        vault.is_unlocked(),
        "the member's open vault is not locked under them"
    );
}

#[test]
fn wp29_a_failed_scoped_refresh_still_locks_the_vault_and_keeps_the_token() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let vault = device_vault();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    let sealed = sealed_refresh_token(&vault);
    vault.lock();

    auth.behavior().refresh_answer = Some((503, String::new()));
    let err = mgr.refresh_scoped(&vault).unwrap_err();
    assert_eq!(err.refresh_failure_kind(), RefreshFailureKind::Transient);
    assert!(!vault.is_unlocked());

    vault.ensure_auto_unlocked().unwrap();
    assert_eq!(sealed_refresh_token(&vault), sealed);
}

// ===========================================================================
// L0-WP29, review round 2. The tests named revui2_* are the independent reviewer's, adopted.
// A sign-out erases the sealed session whatever the lock state; refreshes run one at a time; a
// refusal is a JSON object from the token endpoint itself, on the issuer's origin.
// ===========================================================================

/// op1: the token endpoint refuses the refresh while the vault is locked (the background case).
/// The app then asks core to erase the session (`logout`). Is the sealed token gone?
#[test]
fn revui2_op1_a_refused_session_on_a_locked_vault_is_erased_by_the_logout_that_follows() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let vault = device_vault();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    auth.behavior().refresh_answer = Some((400, "{\"error\":\"invalid_grant\"}".to_string()));
    vault.lock();
    let err = mgr.refresh_scoped(&vault).unwrap_err();
    assert_eq!(err.refresh_failure_kind(), RefreshFailureKind::Refused);
    assert!(!vault.is_unlocked(), "the scope locked the vault again");
    mgr.logout(&vault).unwrap();
    assert!(!vault.is_unlocked(), "the sign-out left the vault as it found it");
    vault.ensure_auto_unlocked().unwrap();
    let still = vault.custody_get(REFRESH_SLOT).is_ok();
    assert!(!still, "the refused token is still sealed after the erase");
}

/// op3 (behaviour on main as well): a sign-out on a vault that has auto-locked.
#[test]
fn revui2_op3_a_sign_out_on_a_locked_vault_leaves_nothing_resumable() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let vault = device_vault();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    vault.lock();
    mgr.logout(&vault).unwrap();
    vault.ensure_auto_unlocked().unwrap();
    let still = vault.custody_get(REFRESH_SLOT).is_ok();
    let resumable = mgr.refresh(&vault).is_ok();
    assert!(!still && !resumable);
}

/// op4: answers that look like a refusal but are not one, and one hostile echo.
#[test]
fn revui2_op4_near_refusals_are_not_refusals_and_no_answer_text_is_kept() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    let rt = sealed_refresh_token(&vault);
    let echo = format!("{{\"error\":\"{rt}\",\"error_description\":\"{rt}\"}}");
    let near: Vec<(u16, String)> = vec![
        (403, "{\"error\":\"invalid_grant\"}".into()),
        (404, "{\"error\":\"invalid_grant\"}".into()),
        (400, "{\"error\":\"INVALID_GRANT\"}".into()),
        (400, "{\"error\":\"invalid_grant \"}".into()),
        (400, "{\"error_description\":\"invalid_grant\"}".into()),
        (400, "invalid_grant".into()),
        (400, "<html>invalid_grant</html>".into()),
        (400, "{\"error\":[\"invalid_grant\"]}".into()),
        (200, "{\"error\":\"invalid_grant\"}".into()),
        (400, echo.clone()),
        (500, echo),
    ];
    for (status, body) in near {
        auth.behavior().refresh_answer = Some((status, body.clone()));
        let err = mgr.refresh(&vault).unwrap_err();
        let dbg = format!("{err:?}");
        let f = RefreshFailure::from(err);
        assert_ne!(f.kind, RefreshFailureKind::Refused, "HTTP {status} {body}");
        assert!(!f.message.contains(&rt), "the message echoes the answer");
        assert!(!dbg.contains(&rt), "the debug text echoes the answer");
        assert_eq!(sealed_refresh_token(&vault), rt, "HTTP {status}: token untouched");
    }
    // A body that is not a JSON object is never a refusal.
    for body in [
        "[\"invalid_grant\"]",
        "\"invalid_grant\"",
        "[{\"error\":\"invalid_grant\"}]",
        "null",
        "{\"error\":{\"error\":\"invalid_grant\"}}",
    ] {
        auth.behavior().refresh_answer = Some((400, body.to_string()));
        let k = mgr.refresh(&vault).unwrap_err().refresh_failure_kind();
        assert_ne!(k, RefreshFailureKind::Refused, "HTTP 400 {body}");
        assert_eq!(sealed_refresh_token(&vault), rt, "{body}: token untouched");
    }
    // The two real ones, with extra members and whitespace.
    for (status, body) in [
        (400u16, " {\"error\" : \"invalid_grant\", \"x\": 1}\n"),
        (401u16, "{\"error_description\":\"d\",\"error\":\"invalid_grant\"}"),
    ] {
        auth.behavior().refresh_answer = Some((status, body.to_string()));
        let err = mgr.refresh(&vault).unwrap_err();
        assert_eq!(err.refresh_failure_kind(), RefreshFailureKind::Refused);
        assert_eq!(sealed_refresh_token(&vault), rt, "core itself erases nothing");
    }
}

/// A device vault plus its keyring, so a test can take the device passphrase away and give it
/// back (a keychain that cannot be read for a while).
fn device_vault_with_keyring() -> (CustodyVault, Arc<FakeKeyring>, PathBuf) {
    let fake = Arc::new(FakeKeyring::default());
    let mut p = std::env::temp_dir();
    let uniq = format!("citrate-core-oidc-wp29b-{}-{}.enc", std::process::id(), {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        N.fetch_add(1, Ordering::Relaxed)
    });
    p.push(uniq);
    let _ = std::fs::remove_file(&p);
    let vault = CustodyVault::new(Box::new(Shared(fake.clone())), p.clone(), 30);
    vault.ensure_auto_unlocked().unwrap();
    (vault, fake, p)
}

const DEVICE_PASSPHRASE_ACCOUNT: &str = "custody-auto-passphrase";

#[test]
fn wp29_a_sign_out_that_cannot_erase_says_so_and_the_next_start_erases_before_any_session() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, fake, path) = device_vault_with_keyring();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    let sealed = sealed_refresh_token(&vault);
    // The vault has locked itself and the keychain cannot be read: the vault cannot be opened.
    vault.lock();
    let pass = fake.get(DEVICE_PASSPHRASE_ACCOUNT).unwrap().unwrap();
    fake.delete(DEVICE_PASSPHRASE_ACCOUNT).unwrap();
    // The sign-out cannot erase the sealed session, and says so. This process holds no session.
    assert_eq!(mgr.logout(&vault), Err(AuthError::Custody));
    assert_eq!(mgr.status(), AuthStatus::signed_out());
    // The next start: the keychain is back and the launch opens the vault, as it always does.
    fake.set(DEVICE_PASSPHRASE_ACCOUNT, &pass).unwrap();
    let vault = reopen_vault(fake, path);
    let mgr = manager_for(&auth);
    vault.ensure_auto_unlocked().unwrap();
    // The resume restores nothing: the member signed out. The sealed session is erased first.
    let err = mgr.refresh(&vault).unwrap_err();
    assert_eq!(err, AuthError::NotSignedIn);
    assert_eq!(mgr.status(), AuthStatus::signed_out());
    assert!(vault.custody_get(REFRESH_SLOT).is_err(), "erased");
    // And it was revoked at the authority: a copy of the old token renews nothing.
    let mut old = sealed.into_bytes();
    vault.put(REFRESH_SLOT, &mut old).unwrap();
    assert_eq!(mgr.refresh(&vault), Err(AuthError::GrantRefused));
    // A new sign-in starts clean and its session renews.
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    assert!(mgr.refresh(&vault).is_ok());
    assert!(mgr.refresh(&vault).is_ok());
}

#[test]
fn wp29_a_sign_out_on_a_locked_vault_revokes_and_leaves_the_vault_locked() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let vault = device_vault();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    let sealed = sealed_refresh_token(&vault);
    vault.lock();
    mgr.logout(&vault).unwrap();
    assert!(!vault.is_unlocked(), "left as it was found");
    vault.ensure_auto_unlocked().unwrap();
    assert!(vault.custody_get(REFRESH_SLOT).is_err(), "erased");
    let mut old = sealed.into_bytes();
    vault.put(REFRESH_SLOT, &mut old).unwrap();
    assert_eq!(mgr.refresh(&vault), Err(AuthError::GrantRefused), "revoked");
}

#[test]
fn wp29_a_sign_out_on_an_open_vault_leaves_it_open() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let vault = device_vault();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    mgr.logout(&vault).unwrap();
    assert!(vault.is_unlocked());
    assert!(vault.custody_get(REFRESH_SLOT).is_err());
}

#[test]
fn wp29_two_refreshes_at_once_both_succeed_and_the_session_lives() {
    let auth = MockAuthority::start();
    let mgr = Arc::new(manager_for(&auth));
    let vault = Arc::new(device_vault());
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    for round in 0..12 {
        vault.lock();
        let hs: Vec<_> = (0..2)
            .map(|_| {
                let (m, v) = (mgr.clone(), vault.clone());
                std::thread::spawn(move || m.refresh_scoped(&v).map(|_| ()))
            })
            .collect();
        for h in hs {
            assert_eq!(h.join().unwrap(), Ok(()), "round {round}");
        }
        assert!(!vault.is_unlocked(), "round {round}: locked once both are done");
        // The session is alive: the sealed token is the one the authority holds now.
        assert!(mgr.refresh_scoped(&vault).is_ok(), "round {round}");
    }
}

#[test]
fn wp29_a_refresh_follows_no_redirect_and_its_target_is_never_the_answer() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    let rt = sealed_refresh_token(&vault);
    for location in ["/elsewhere".to_string(), format!("{}/elsewhere", auth.base)] {
        auth.behavior().refresh_redirect = Some(location.clone());
        let err = mgr.refresh(&vault).unwrap_err();
        assert_eq!(err, AuthError::Rejected(302), "{location}");
        assert_eq!(err.refresh_failure_kind(), RefreshFailureKind::Transient);
        assert_eq!(sealed_refresh_token(&vault), rt);
    }
    auth.behavior().refresh_redirect = None;
    assert!(mgr.refresh(&vault).is_ok());
}

#[test]
fn wp29_a_token_or_revocation_endpoint_off_the_issuer_origin_is_refused_at_discovery() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, _f, _p) = fresh_vault();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    let rt = sealed_refresh_token(&vault);
    let host = auth.base.trim_start_matches("http://").to_string();
    // The same server under another host name, another port, and the issuer's host as userinfo.
    let elsewhere = [
        auth.base.replace("127.0.0.1", "localhost"),
        "http://127.0.0.1:1".to_string(),
        format!("http://{host}@{host}"),
    ];
    for origin in &elsewhere {
        auth.behavior().token_endpoint = Some(format!("{origin}/token"));
        let err = mgr.refresh(&vault).unwrap_err();
        assert_eq!(err, AuthError::IdTokenInvalid, "token endpoint {origin}");
        assert_eq!(err.refresh_failure_kind(), RefreshFailureKind::Invalid);
        assert_eq!(sealed_refresh_token(&vault), rt, "nothing was sent or rotated");
    }
    auth.behavior().token_endpoint = None;
    for origin in &elsewhere {
        auth.behavior().revocation_endpoint = Some(format!("{origin}/token/revocation"));
        assert_eq!(mgr.refresh(&vault).unwrap_err(), AuthError::IdTokenInvalid);
    }
    auth.behavior().revocation_endpoint = None;
    assert!(mgr.refresh(&vault).is_ok());
}

#[test]
fn wp29_an_endpoint_is_on_the_issuer_origin_only_as_written() {
    let issuer = "https://auth.citrate.ai";
    for ok in [
        "https://auth.citrate.ai/token",
        "https://auth.citrate.ai/token/revocation",
        "https://auth.citrate.ai/",
    ] {
        assert!(on_issuer_origin(ok, issuer), "{ok}");
    }
    for other in [
        "https://auth.citrate.ai",
        "https://auth.citrate.ai.example/token",
        "https://auth.citrate.ai:444/token",
        "https://auth.citrate.ai@example.org/token",
        "https://example.org/https://auth.citrate.ai/token",
        "https://example.org\\@auth.citrate.ai/token",
        "https://auth.citrate.ai\\.example.org/token",
        "http://auth.citrate.ai/token",
        "HTTPS://auth.citrate.ai/token",
        "https://AUTH.citrate.ai/token",
        "//auth.citrate.ai/token",
        "/token",
        "ftp://auth.citrate.ai/token",
        "https://auth.citrate.ai?x=/token",
        "https:// auth.citrate.ai/token",
        "",
    ] {
        assert!(!on_issuer_origin(other, issuer), "{other}");
    }
    // An issuer written with a trailing slash or a path still names its origin.
    assert!(on_issuer_origin(
        "https://auth.citrate.ai/token",
        "https://auth.citrate.ai/"
    ));
    assert!(!on_issuer_origin("https://auth.citrate.ai/token", "auth.citrate.ai"));
}

// ===========================================================================
// MINT-062: coded authority calls (POST /membership/stark/commitment)
// ===========================================================================

/// The refusal code is the `error` field of a JSON body, only as a short snake_case token.
#[test]
fn mint_062_refusal_code_keeps_only_a_plain_error_token() {
    assert_eq!(
        refusal_code("{\"error\":\"no_person\"}").as_deref(),
        Some("no_person")
    );
    assert_eq!(
        refusal_code("{\"error\":\"stark_attestor_starting\",\"x\":1}").as_deref(),
        Some("stark_attestor_starting")
    );
    assert_eq!(
        refusal_code("{\"error\":\"rate2_limit\"}").as_deref(),
        Some("rate2_limit")
    );
    for body in [
        "",
        "not json",
        "{}",
        "{\"error\":1}",
        "{\"error\":\"\"}",
        "{\"error\":\"No_Person\"}",
        "{\"error\":\"_lead\"}",
        "{\"error\":\"2fa\"}",
        "{\"error\":\"has space\"}",
        "{\"error\":\"eyJhbGciOi.token-ish\"}",
        "{\"error\":\"echo <script>\"}",
        "[\"no_person\"]",
    ] {
        assert_eq!(refusal_code(body), None, "{body}");
    }
    let long = format!("{{\"error\":\"{}\"}}", "a".repeat(MAX_REFUSAL_CODE + 1));
    assert_eq!(refusal_code(&long), None, "an overlong code is dropped");
    let max = format!("{{\"error\":\"{}\"}}", "a".repeat(MAX_REFUSAL_CODE));
    assert!(refusal_code(&max).is_some());
}

/// One recorded coded call: method, URL, bearer, body.
type CodedCall = (String, String, Option<String>, Option<String>);

/// A fake that answers every coded call with a fixed outcome and records what was sent.
struct CodedFake {
    calls: StdMutex<Vec<CodedCall>>,
    answer: StdMutex<Option<CodedResult<String>>>,
}
impl CodedFake {
    fn new() -> Arc<Self> {
        Arc::new(CodedFake {
            calls: StdMutex::new(vec![]),
            answer: StdMutex::new(None),
        })
    }
    fn answer(&self, a: CodedResult<String>) {
        *self.answer.lock().unwrap() = Some(a);
    }
    fn take(&self) -> CodedResult<String> {
        self.answer
            .lock()
            .unwrap()
            .take()
            .unwrap_or(Err(CodedError::bare(AuthError::Network)))
    }
}
struct CodedFakeClient(Arc<CodedFake>);
impl HttpClient for CodedFakeClient {
    fn get(&self, _url: &str, _bearer: Option<&str>) -> Result<String> {
        Err(AuthError::Network)
    }
    fn post_form(&self, _url: &str, _form: &[(&str, &str)]) -> Result<String> {
        Err(AuthError::Network)
    }
    fn get_coded(&self, url: &str, bearer: Option<&str>) -> CodedResult<String> {
        self.0.calls.lock().unwrap().push((
            "GET".into(),
            url.into(),
            bearer.map(str::to_string),
            None,
        ));
        self.0.take()
    }
    fn post_json_coded(&self, url: &str, bearer: Option<&str>, body: &str) -> CodedResult<String> {
        self.0.calls.lock().unwrap().push((
            "POST".into(),
            url.into(),
            bearer.map(str::to_string),
            Some(body.into()),
        ));
        self.0.take()
    }
}

/// The coded calls keep the pinning of the plain ones (issuer origin, plain path, no session,
/// expired token) and pass the authority's code through.
#[test]
fn mint_062_coded_authority_calls_pin_the_issuer_and_keep_the_code() {
    let fake = CodedFake::new();
    let mgr = AuthManager::new(
        AuthorityConfig::production(),
        Box::new(CodedFakeClient(fake.clone())),
    );
    let path = "/membership/stark/commitment";
    assert_eq!(
        mgr.post_json_to_authority_coded(path, "{}"),
        Err(CodedError::bare(AuthError::NotSignedIn))
    );
    assert_eq!(
        mgr.get_json_from_authority_coded(path),
        Err(CodedError::bare(AuthError::NotSignedIn))
    );
    assert!(fake.calls.lock().unwrap().is_empty());

    mgr.set_session(
        "FIXTURE-MEMBER-AT",
        3600,
        Claims {
            sub: "did:citrate:fixture".to_string(),
            ..Claims::default()
        },
    );
    fake.answer(Err(CodedError {
        error: AuthError::Rejected(403),
        code: Some("no_person".into()),
    }));
    assert_eq!(
        mgr.post_json_to_authority_coded(path, "{\"commitment\":\"0x01\"}"),
        Err(CodedError {
            error: AuthError::Rejected(403),
            code: Some("no_person".into())
        })
    );
    fake.answer(Ok("{\"status\":\"queued\"}".into()));
    assert_eq!(
        mgr.get_json_from_authority_coded(path).as_deref(),
        Ok("{\"status\":\"queued\"}")
    );
    {
        let calls = fake.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].0, "POST");
        assert_eq!(calls[0].1, "https://auth.citrate.ai/membership/stark/commitment");
        assert_eq!(calls[0].2.as_deref(), Some("FIXTURE-MEMBER-AT"));
        assert_eq!(calls[0].3.as_deref(), Some("{\"commitment\":\"0x01\"}"));
        assert_eq!(calls[1].0, "GET");
        assert_eq!(calls[1].1, "https://auth.citrate.ai/membership/stark/commitment");
    }
    for bad in ["membership", "//evil.example/x", "/x?y", "/../x", "https://evil.example/x"] {
        assert_eq!(
            mgr.post_json_to_authority_coded(bad, "{}"),
            Err(CodedError::bare(AuthError::Rejected(400))),
            "{bad}"
        );
        assert_eq!(
            mgr.get_json_from_authority_coded(bad),
            Err(CodedError::bare(AuthError::Rejected(400))),
            "{bad}"
        );
    }
    assert_eq!(fake.calls.lock().unwrap().len(), 2, "no refused path was sent");
    mgr.set_session(
        "FIXTURE-MEMBER-AT-OLD",
        0,
        Claims {
            sub: "did:citrate:fixture".to_string(),
            ..Claims::default()
        },
    );
    assert_eq!(
        mgr.post_json_to_authority_coded(path, "{}"),
        Err(CodedError::bare(AuthError::Unauthorized))
    );
    assert_eq!(fake.calls.lock().unwrap().len(), 2, "an expired token is never sent");
}

/// A fake with only the plain methods still answers the coded ones (no code), so every
/// existing `HttpClient` keeps working.
#[test]
fn mint_062_coded_defaults_fall_back_to_the_plain_calls() {
    let rec = Arc::new(RecordingJson::default());
    let client = RecordingJsonClient(rec.clone());
    assert_eq!(
        client.post_json_coded("https://auth.citrate.ai/x", Some("AT"), "{}"),
        Ok("{\"ok\":true}".to_string())
    );
    assert_eq!(
        client.get_coded("https://auth.citrate.ai/x", Some("AT")),
        Err(CodedError::bare(AuthError::Network))
    );
}

/// One loopback HTTP answer: `status line`, extra headers and a body. Returns the request read.
fn serve_once(listener: TcpListener, status: &'static str, extra: String, body: &'static str) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let mut buf = [0u8; 8192];
        let n = sock.read(&mut buf).unwrap();
        let resp = format!(
            "HTTP/1.1 {status}\r\n{extra}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = sock.write_all(resp.as_bytes());
        String::from_utf8_lossy(&buf[..n]).to_string()
    })
}

/// The real `UreqClient` reads the code out of a refusal, maps 401 to `Unauthorized`, returns a
/// 2xx body, drops a body that is not a plain code, and never follows a redirect.
#[test]
fn mint_062_ureq_coded_calls_read_the_refusal_code_over_a_socket() {
    let cases: [(&str, &str, CodedResult<String>); 6] = [
        (
            "403 Forbidden",
            "{\"error\":\"no_person\"}",
            Err(CodedError {
                error: AuthError::Rejected(403),
                code: Some("no_person".into()),
            }),
        ),
        (
            "503 Service Unavailable",
            "{\"error\":\"stark_attestor_starting\"}",
            Err(CodedError {
                error: AuthError::Rejected(503),
                code: Some("stark_attestor_starting".into()),
            }),
        ),
        (
            "401 Unauthorized",
            "{\"error\":\"unauthorized\",\"reason\":\"access token required\"}",
            Err(CodedError {
                error: AuthError::Unauthorized,
                code: Some("unauthorized".into()),
            }),
        ),
        (
            "409 Conflict",
            "{\"error\":\"Bearer abc.def\"}",
            Err(CodedError::bare(AuthError::Rejected(409))),
        ),
        (
            "502 Bad Gateway",
            "<html>bad gateway</html>",
            Err(CodedError::bare(AuthError::Rejected(502))),
        ),
        (
            "200 OK",
            "{\"status\":\"queued\"}",
            Ok("{\"status\":\"queued\"}".to_string()),
        ),
    ];
    for (status, body, want) in cases {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/membership/stark/commitment", l.local_addr().unwrap());
        let server = serve_once(l, status, String::new(), body);
        let got = UreqClient.post_json_coded(&url, Some("FIXTURE-MEMBER-AT"), "{\"commitment\":\"0x01\"}");
        let req = server.join().unwrap();
        assert_eq!(got, want, "{status}");
        assert!(req.starts_with("POST /membership/stark/commitment "), "{req}");
        assert!(req.contains("Bearer FIXTURE-MEMBER-AT"), "the bearer is sent");

        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/membership/stark/commitment", l.local_addr().unwrap());
        let server = serve_once(l, status, String::new(), body);
        let got = UreqClient.get_coded(&url, Some("FIXTURE-MEMBER-AT"));
        let req = server.join().unwrap();
        assert_eq!(got, want, "GET {status}");
        assert!(req.starts_with("GET /membership/stark/commitment "), "{req}");
    }

    let elsewhere = TcpListener::bind("127.0.0.1:0").unwrap();
    let elsewhere_addr = elsewhere.local_addr().unwrap();
    elsewhere.set_nonblocking(true).unwrap();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/membership/stark/commitment", l.local_addr().unwrap());
    let server = serve_once(
        l,
        "307 Temporary Redirect",
        format!("Location: http://{elsewhere_addr}/steal\r\n"),
        "",
    );
    let got = UreqClient.post_json_coded(&url, Some("FIXTURE-MEMBER-AT"), "{}");
    server.join().unwrap();
    assert_eq!(got, Err(CodedError::bare(AuthError::Rejected(307))));
    assert!(elsewhere.accept().is_err(), "the redirect target is never contacted");
}

// ===========================================================================
// AR-L0-WP29 round 3: a pending sign-out holds until its erase is done.
// ===========================================================================

/// The flag file beside `envelope` that records a sign-out whose erase is still owed.
fn signout_flag_path(envelope: &std::path::Path) -> PathBuf {
    let mut os = envelope.to_path_buf().into_os_string();
    os.push(".signout-pending.flag");
    PathBuf::from(os)
}

/// A device vault in a folder of its own, so a test can take the whole folder away and give it
/// back (a data folder that cannot be written for a while). Returns the vault, its keyring, the
/// envelope path and the folder.
fn device_vault_in_own_folder() -> (CustodyVault, Arc<FakeKeyring>, PathBuf, PathBuf) {
    let fake = Arc::new(FakeKeyring::default());
    let mut dir = std::env::temp_dir();
    dir.push(format!("citrate-core-oidc-wp29c-{}-{}", std::process::id(), {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        N.fetch_add(1, Ordering::Relaxed)
    }));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("vault.enc");
    let vault = CustodyVault::new(Box::new(Shared(fake.clone())), path.clone(), 30);
    vault.ensure_auto_unlocked().unwrap();
    (vault, fake, path, dir)
}

/// Delegates to the real client; can hold a refresh grant back before it is sent.
struct ParkedGrantHttp {
    park: Arc<std::sync::atomic::AtomicBool>,
    parked: StdMutex<std::sync::mpsc::Sender<()>>,
    release: StdMutex<std::sync::mpsc::Receiver<()>>,
}

impl HttpClient for ParkedGrantHttp {
    fn get(&self, url: &str, bearer: Option<&str>) -> Result<String> {
        UreqClient.get(url, bearer)
    }
    fn post_form(&self, url: &str, form: &[(&str, &str)]) -> Result<String> {
        UreqClient.post_form(url, form)
    }
    fn post_form_answer(&self, url: &str, form: &[(&str, &str)]) -> Result<(u16, String)> {
        use std::sync::atomic::Ordering;
        if self.park.swap(false, Ordering::SeqCst) {
            let _ = self.parked.lock().unwrap().send(());
            let _ = self.release.lock().unwrap().recv();
        }
        UreqClient.post_form_answer(url, form)
    }
}

struct ParkedGrant {
    park: Arc<std::sync::atomic::AtomicBool>,
    parked: std::sync::mpsc::Receiver<()>,
    release: std::sync::mpsc::Sender<()>,
}

fn manager_with_parked_grant(auth: &MockAuthority) -> (Arc<AuthManager>, ParkedGrant) {
    let park = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (ptx, prx) = std::sync::mpsc::channel();
    let (rtx, rrx) = std::sync::mpsc::channel();
    let http = ParkedGrantHttp {
        park: park.clone(),
        parked: StdMutex::new(ptx),
        release: StdMutex::new(rrx),
    };
    (
        Arc::new(AuthManager::new(auth.config(), Box::new(http))),
        ParkedGrant {
            park,
            parked: prx,
            release: rtx,
        },
    )
}

/// From the round 3 review (probe o1): a sign-out that could not erase, then a sign-in tried
/// while the vault still cannot be opened. The pending sign-out stays recorded until the erase
/// is done, and the session the member signed out of does not come back.
#[test]
fn rv3_o1_a_sign_in_that_cannot_erase_must_not_drop_the_pending_sign_out() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, fake, path) = device_vault_with_keyring();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    vault.lock();
    let pass = fake.get(DEVICE_PASSPHRASE_ACCOUNT).unwrap().unwrap();
    fake.delete(DEVICE_PASSPHRASE_ACCOUNT).unwrap();
    assert_eq!(mgr.logout(&vault), Err(AuthError::Custody));
    assert!(
        vault.has_flag("signout-pending"),
        "the failed sign-out is recorded"
    );
    // A sign-in is tried; the keychain is still unreadable, so the vault cannot be opened.
    let signin = mgr.login_with(&vault, |u| auth.drive_browser(u));
    assert_eq!(signin, Err(AuthError::Custody));
    assert_eq!(
        mgr.status(),
        AuthStatus::signed_out(),
        "a failed sign-in is no session"
    );
    let flag_after = vault.has_flag("signout-pending");
    // Later the keychain is back and the app starts.
    fake.set(DEVICE_PASSPHRASE_ACCOUNT, &pass).unwrap();
    let vault = reopen_vault(fake, path);
    let mgr = manager_for(&auth);
    let resumed = mgr.refresh_scoped(&vault);
    assert!(
        resumed.is_err() && !mgr.status().signed_in,
        "the session the member signed out of was restored"
    );
    assert_eq!(resumed, Err(AuthError::NotSignedIn));
    assert!(flag_after, "the flag was removed before the erase was done");
    vault.ensure_auto_unlocked().unwrap();
    assert!(vault.custody_get(REFRESH_SLOT).is_err(), "erased");
}

/// The same within one run: the sign-in that cannot erase holds no session, and the manager
/// that took the sign-out erases and revokes before anything else once the vault opens.
#[test]
fn wp29_a_sign_in_that_cannot_erase_stores_nothing_and_holds_no_session() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, fake, _path) = device_vault_with_keyring();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    let sealed = sealed_refresh_token(&vault);
    vault.lock();
    let pass = fake.get(DEVICE_PASSPHRASE_ACCOUNT).unwrap().unwrap();
    fake.delete(DEVICE_PASSPHRASE_ACCOUNT).unwrap();
    assert_eq!(mgr.logout(&vault), Err(AuthError::Custody));
    assert_eq!(
        mgr.login_with(&vault, |u| auth.drive_browser(u)),
        Err(AuthError::Custody)
    );
    assert!(vault.has_flag("signout-pending"));
    assert!(!mgr.status().signed_in);
    // The keychain is back in the same run: the same manager erases before anything else.
    fake.set(DEVICE_PASSPHRASE_ACCOUNT, &pass).unwrap();
    assert_eq!(mgr.refresh_scoped(&vault), Err(AuthError::NotSignedIn));
    assert!(!vault.has_flag("signout-pending"), "the erase is done");
    vault.ensure_auto_unlocked().unwrap();
    assert!(vault.custody_get(REFRESH_SLOT).is_err(), "erased");
    // Revoked as well: a copy of the old token renews nothing.
    let mut old = sealed.into_bytes();
    vault.put(REFRESH_SLOT, &mut old).unwrap();
    assert_eq!(mgr.refresh(&vault), Err(AuthError::GrantRefused));
    // A sign-in on a vault that opens finishes the erase and starts clean.
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    assert!(mgr.refresh(&vault).is_ok());
}

/// A sign-out that can neither erase the sealed session nor record that the erase is owed says
/// exactly that, and this process still restores nothing afterwards.
#[test]
fn wp29_a_sign_out_that_can_neither_erase_nor_record_says_so_and_holds_for_this_run() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, fake, path, dir) = device_vault_in_own_folder();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    vault.lock();
    let pass = fake.get(DEVICE_PASSPHRASE_ACCOUNT).unwrap().unwrap();
    fake.delete(DEVICE_PASSPHRASE_ACCOUNT).unwrap();
    // The data folder is away: nothing can be written beside the vault.
    let mut away = dir.clone().into_os_string();
    away.push("-away");
    let away = PathBuf::from(away);
    let _ = std::fs::remove_dir_all(&away);
    std::fs::rename(&dir, &away).unwrap();
    let err = mgr.logout(&vault).unwrap_err();
    assert_eq!(err.refresh_failure_kind(), RefreshFailureKind::Locked);
    assert!(
        err.to_string().contains("could not be recorded"),
        "the error names both failures: {err}"
    );
    assert_eq!(mgr.status(), AuthStatus::signed_out());
    // Folder and keychain are back. The flag was never written.
    std::fs::rename(&away, &dir).unwrap();
    fake.set(DEVICE_PASSPHRASE_ACCOUNT, &pass).unwrap();
    assert!(!signout_flag_path(&path).exists());
    // The same run restores nothing: the erase is done first.
    assert_eq!(mgr.refresh_scoped(&vault), Err(AuthError::NotSignedIn));
    assert!(!mgr.status().signed_in);
    vault.ensure_auto_unlocked().unwrap();
    assert!(vault.custody_get(REFRESH_SLOT).is_err(), "erased");
    // With the erase done, a sign-in works and its session renews.
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    assert!(mgr.refresh(&vault).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A pending sign-out is held by the running app itself, not only by the file beside the vault.
#[test]
fn wp29_a_pending_sign_out_holds_for_this_run_when_its_flag_file_is_gone() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, fake, path) = device_vault_with_keyring();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    vault.lock();
    let pass = fake.get(DEVICE_PASSPHRASE_ACCOUNT).unwrap().unwrap();
    fake.delete(DEVICE_PASSPHRASE_ACCOUNT).unwrap();
    assert_eq!(mgr.logout(&vault), Err(AuthError::Custody));
    std::fs::remove_file(signout_flag_path(&path)).unwrap();
    fake.set(DEVICE_PASSPHRASE_ACCOUNT, &pass).unwrap();
    assert_eq!(mgr.refresh_scoped(&vault), Err(AuthError::NotSignedIn));
    assert!(!mgr.status().signed_in);
    vault.ensure_auto_unlocked().unwrap();
    assert!(vault.custody_get(REFRESH_SLOT).is_err(), "erased");
}

/// A flag path that holds something other than a plain file reads as a pending sign-out.
#[cfg(unix)]
#[test]
fn wp29_a_flag_path_that_is_a_link_reads_as_a_pending_sign_out() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, fake, path) = device_vault_with_keyring();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    vault.lock();
    let pass = fake.get(DEVICE_PASSPHRASE_ACCOUNT).unwrap().unwrap();
    fake.delete(DEVICE_PASSPHRASE_ACCOUNT).unwrap();
    assert_eq!(mgr.logout(&vault), Err(AuthError::Custody));
    let flag = signout_flag_path(&path);
    std::fs::remove_file(&flag).unwrap();
    std::os::unix::fs::symlink("/nonexistent/citrate-wp29", &flag).unwrap();
    // The next start, keychain back.
    fake.set(DEVICE_PASSPHRASE_ACCOUNT, &pass).unwrap();
    let vault = reopen_vault(fake, path);
    let mgr = manager_for(&auth);
    assert_eq!(mgr.refresh_scoped(&vault), Err(AuthError::NotSignedIn));
    assert!(!mgr.status().signed_in);
    assert!(
        std::fs::symlink_metadata(&flag).is_err(),
        "the link is removed once the erase is done"
    );
    vault.ensure_auto_unlocked().unwrap();
    assert!(vault.custody_get(REFRESH_SLOT).is_err(), "erased");
}

/// A refresh whose grant goes out after a sign-out reports `notSignedIn`, whatever the token
/// endpoint answered.
#[test]
fn wp29_a_refresh_overtaken_by_a_sign_out_reports_not_signed_in() {
    use std::sync::atomic::Ordering;
    let auth = MockAuthority::start();
    let (mgr, grant) = manager_with_parked_grant(&auth);
    let vault = Arc::new(device_vault());
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    vault.lock();
    grant.park.store(true, Ordering::SeqCst);
    let (m, v) = (mgr.clone(), vault.clone());
    let refresh = std::thread::spawn(move || m.refresh_scoped(&v));
    grant.parked.recv().unwrap();
    mgr.logout(&vault).unwrap();
    grant.release.send(()).unwrap();
    let r = refresh.join().unwrap();
    assert_eq!(r, Err(AuthError::NotSignedIn));
    assert_eq!(
        r.unwrap_err().refresh_failure_kind(),
        RefreshFailureKind::NotSignedIn
    );
    assert!(!vault.is_unlocked(), "both scopes gone: locked");
    assert!(!mgr.status().signed_in);
    assert!(!vault.has_flag("signout-pending"));
    vault.ensure_auto_unlocked().unwrap();
    assert!(vault.custody_get(REFRESH_SLOT).is_err(), "nothing sealed");
}

/// The same with a new sign-in behind the sign-out: the stale refresh reports `notSignedIn`
/// and the new session stands.
#[test]
fn wp29_a_refresh_overtaken_by_a_sign_out_and_a_sign_in_reports_not_signed_in() {
    use std::sync::atomic::Ordering;
    let auth = MockAuthority::start();
    let (mgr, grant) = manager_with_parked_grant(&auth);
    let vault = Arc::new(device_vault());
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    grant.park.store(true, Ordering::SeqCst);
    let (m, v) = (mgr.clone(), vault.clone());
    let stale = std::thread::spawn(move || m.refresh_scoped(&v));
    grant.parked.recv().unwrap();
    mgr.logout(&vault).unwrap();
    mgr.login_with(&vault, |u| auth.drive_browser(u)).unwrap();
    let new_token = sealed_refresh_token(&vault);
    grant.release.send(()).unwrap();
    assert_eq!(stale.join().unwrap(), Err(AuthError::NotSignedIn));
    assert!(mgr.status().signed_in, "the new session stands in memory");
    assert_eq!(
        sealed_refresh_token(&vault),
        new_token,
        "the new session's token stands"
    );
    assert!(mgr.refresh_scoped(&vault).is_ok(), "the new session renews");
}

// ===========================================================================
// CORE-ONBOARD-064: the member's id_token reads the current order from core-membership
// (core-membership#104), and goes nowhere else.
// ===========================================================================

/// Records what `get_with_identity_token` sent.
#[derive(Default)]
struct RecordingIdGet {
    calls: StdMutex<Vec<(String, String, String)>>,
}
struct RecordingIdGetClient(Arc<RecordingIdGet>);
impl HttpClient for RecordingIdGetClient {
    fn get(&self, _url: &str, _bearer: Option<&str>) -> Result<String> {
        Err(AuthError::Network)
    }
    fn post_form(&self, _url: &str, _form: &[(&str, &str)]) -> Result<String> {
        Err(AuthError::Network)
    }
    fn get_with_identity_token(
        &self,
        url: &str,
        id_token: &str,
        pq_sig: &str,
    ) -> Result<(u16, String)> {
        self.0.calls.lock().unwrap().push((
            url.to_string(),
            id_token.to_string(),
            pq_sig.to_string(),
        ));
        Ok((204, String::new()))
    }
}

/// An unsigned compact token with only an `exp` (the session stores tokens it validated; the
/// read only needs `exp` back).
fn token_with_exp(exp: u64) -> String {
    let e = |v: serde_json::Value| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(serde_json::to_vec(&v).unwrap())
    };
    format!("{}.{}.sig", e(json!({"alg": "RS256"})), e(json!({"exp": exp})))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

#[test]
fn onboard064_the_order_url_is_a_fixed_path_on_a_pinned_membership_host() {
    for ok in [
        "https://membership.citrate.ai",
        "https://membership.citrate.ai/",
        "https://core-membership.vercel.app",
    ] {
        assert_eq!(
            membership_order_url(ok).as_deref(),
            Some(
                format!(
                    "https://{}/api/orders/current",
                    url::Url::parse(ok).unwrap().host_str().unwrap()
                )
                .as_str()
            ),
            "{ok}"
        );
    }
    for bad in [
        "http://membership.citrate.ai",
        "https://membership.citrate.ai.evil.example",
        "https://evil.example",
        "https://membership.citrate.ai/api/me",
        "https://membership.citrate.ai/?x=1",
        "https://membership.citrate.ai/#f",
        "https://membership.citrate.ai:8443",
        "https://user@membership.citrate.ai",
        "https://auth.citrate.ai",
        "",
    ] {
        assert_eq!(membership_order_url(bad), None, "{bad}");
    }
}

#[test]
fn onboard064_the_id_token_goes_to_the_order_read_only_and_only_while_fresh() {
    let rec = Arc::new(RecordingIdGet::default());
    let mgr = AuthManager::new(
        AuthorityConfig::production(),
        Box::new(RecordingIdGetClient(rec.clone())),
    );
    let base = "https://membership.citrate.ai";
    assert_eq!(mgr.get_membership_order(base), Err(AuthError::NotSignedIn));
    let member = Claims {
        sub: "did:citrate:fixture".to_string(),
        ..Claims::default()
    };
    mgr.set_session("FIXTURE-AT", 3600, member.clone());
    // No validated id_token on the session: nothing is sent.
    assert_eq!(mgr.get_membership_order(base), Err(AuthError::Unauthorized));
    // Both halves are needed to keep one.
    mgr.set_identity_proof(&token_with_exp(now_secs() + 600), None);
    assert_eq!(mgr.get_membership_order(base), Err(AuthError::Unauthorized));
    assert!(rec.calls.lock().unwrap().is_empty());

    let fresh = token_with_exp(now_secs() + 600);
    mgr.set_identity_proof(&fresh, Some("PROT.PQSIG"));
    assert_eq!(mgr.get_membership_order(base), Ok((204, String::new())));
    {
        let calls = rec.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "https://membership.citrate.ai/api/orders/current");
        assert_eq!(calls[0].1, fresh);
        assert_eq!(calls[0].2, "PROT.PQSIG");
    }
    // Never to a host that is not pinned, nor another path.
    for bad in ["https://evil.example", "https://membership.citrate.ai/api/me"] {
        assert_eq!(
            mgr.get_membership_order(bad),
            Err(AuthError::Rejected(400)),
            "{bad}"
        );
    }
    // Within the margin of its exp: not sent.
    mgr.set_identity_proof(&token_with_exp(now_secs() + 10), Some("PROT.PQSIG"));
    assert_eq!(mgr.get_membership_order(base), Err(AuthError::Unauthorized));
    // A new session (sign-in) starts with no proof until its own id_token is validated.
    mgr.set_session("FIXTURE-AT-2", 3600, member);
    assert_eq!(mgr.get_membership_order(base), Err(AuthError::Unauthorized));
    assert_eq!(rec.calls.lock().unwrap().len(), 1, "only the one fresh send");
}

#[test]
fn onboard064_sign_in_and_refresh_keep_the_validated_id_token_and_sign_out_drops_it() {
    let auth = MockAuthority::start();
    let mgr = manager_for(&auth);
    let (vault, fake, path) = fresh_vault();
    mgr.login_with(&vault, |url| auth.drive_browser(url))
        .unwrap();
    let held = |m: &AuthManager| {
        m.lock()
            .as_ref()
            .and_then(|s| s.identity_proof.as_ref())
            .map(|p| (p.exp > now_secs(), !p.pq_sig.is_empty()))
    };
    assert_eq!(held(&mgr), Some((true, true)));

    let mgr2 = manager_for(&auth);
    let vault2 = reopen_vault(fake, path);
    vault2.unlock(&mut PASS.to_vec()).unwrap();
    assert_eq!(held(&mgr2), None);
    mgr2.refresh(&vault2).expect("silent refresh");
    assert_eq!(held(&mgr2), Some((true, true)));

    mgr2.logout(&vault2).unwrap();
    assert_eq!(held(&mgr2), None);
}
