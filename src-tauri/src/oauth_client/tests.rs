// 0.6.0 L6-WP05: OAuth client v2 tests (lanes/L6 WP05 RED list, plus the lead's additions:
// long tokens, OAuth state, declined consent, refresh, revoke, and no credential in an IPC
// payload or a log line). The provider and the relay are test seams (Rule 1: a TEST seam, never
// a live socket presented as real); the vault runs headless over an in-memory keyring; the
// listener tests use a real loopback socket on an OS-assigned port.

use super::relay::{self, RelayError, RelayOp, RelayTransport};
use super::*;
use crate::connections::*;
use crate::custody::{CustodyError, CustodyVault, Keyring};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zeroize::Zeroizing;

const PASS: &[u8] = b"correct horse battery staple";

/// Every fixture credential below contains this, so one substring check covers them all.
const MARK: &str = "FIXTURE-WP05";

#[derive(Default)]
struct FakeKeyring {
    store: Mutex<HashMap<String, Vec<u8>>>,
}
impl Keyring for FakeKeyring {
    fn get(&self, a: &str) -> std::result::Result<Option<Vec<u8>>, CustodyError> {
        Ok(self.store.lock().unwrap().get(a).cloned())
    }
    fn set(&self, a: &str, s: &[u8]) -> std::result::Result<(), CustodyError> {
        self.store.lock().unwrap().insert(a.to_string(), s.to_vec());
        Ok(())
    }
    fn delete(&self, a: &str) -> std::result::Result<(), CustodyError> {
        self.store.lock().unwrap().remove(a);
        Ok(())
    }
}

fn tmp(tag: &str) -> PathBuf {
    let n: u64 = rand::random();
    std::env::temp_dir().join(format!(
        "citrate-core-wp05-{tag}-{}-{n:016x}",
        std::process::id()
    ))
}

fn fresh_vault() -> CustodyVault {
    let p = tmp("vault");
    let vault = CustodyVault::new(Box::new(FakeKeyring::default()), p, 30);
    vault.init(&mut PASS.to_vec()).unwrap();
    vault.unlock(&mut PASS.to_vec()).unwrap();
    vault
}

/// One recorded form POST: the URL and its fields.
type FormPost = (String, Vec<(String, String)>);

/// The provider side: records every form POST and answers from a script.
#[derive(Default)]
struct Provider {
    posts: Mutex<Vec<FormPost>>,
    answers: Mutex<VecDeque<std::result::Result<String, crate::oidc::AuthError>>>,
}
struct ProviderHttp(Arc<Provider>);
impl crate::oidc::HttpClient for ProviderHttp {
    fn get(
        &self,
        url: &str,
        _bearer: Option<&str>,
    ) -> std::result::Result<String, crate::oidc::AuthError> {
        panic!("no GET expected, got {url}")
    }
    fn post_form(
        &self,
        url: &str,
        form: &[(&str, &str)],
    ) -> std::result::Result<String, crate::oidc::AuthError> {
        self.0.posts.lock().unwrap().push((
            url.to_string(),
            form.iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        ));
        self.0
            .answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Err(crate::oidc::AuthError::Network))
    }
}

/// An HTTP seam that fails the test if any request is made.
struct NoNetwork;
impl crate::oidc::HttpClient for NoNetwork {
    fn get(
        &self,
        url: &str,
        _bearer: Option<&str>,
    ) -> std::result::Result<String, crate::oidc::AuthError> {
        panic!("no request may be made here, got GET {url}")
    }
    fn post_form(
        &self,
        url: &str,
        _form: &[(&str, &str)],
    ) -> std::result::Result<String, crate::oidc::AuthError> {
        panic!("no request may be made here, got POST {url}")
    }
}

/// The relay side: records (provider, op, body) and answers from a script.
#[derive(Default)]
struct FakeRelay {
    calls: Mutex<Vec<(String, RelayOp, String)>>,
    answers: Mutex<VecDeque<std::result::Result<String, RelayError>>>,
    /// What `ready` answers (`None`: a live session).
    not_ready: Option<RelayError>,
}
impl FakeRelay {
    fn answering(answers: Vec<std::result::Result<String, RelayError>>) -> Self {
        FakeRelay {
            calls: Mutex::new(Vec::new()),
            answers: Mutex::new(answers.into()),
            not_ready: None,
        }
    }
    fn without_session(err: RelayError) -> Self {
        FakeRelay {
            not_ready: Some(err),
            ..FakeRelay::default()
        }
    }
    fn calls(&self) -> Vec<(String, RelayOp, String)> {
        self.calls.lock().unwrap().clone()
    }
}
impl RelayTransport for FakeRelay {
    fn post(
        &self,
        provider: &str,
        op: RelayOp,
        body: &str,
    ) -> std::result::Result<Zeroizing<String>, RelayError> {
        self.calls
            .lock()
            .unwrap()
            .push((provider.to_string(), op, body.to_string()));
        self.answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Err(RelayError::Network))
            .map(Zeroizing::new)
    }
    fn ready(&self) -> std::result::Result<(), RelayError> {
        self.not_ready.map_or(Ok(()), Err)
    }
}

type Logs = Arc<Mutex<Vec<String>>>;

fn capture() -> (Logs, LogSink) {
    let logs: Logs = Arc::default();
    let sink = logs.clone();
    (
        logs,
        Box::new(move |line: &str| sink.lock().unwrap().push(line.to_string())),
    )
}

/// A v2 (relay) manager with no dev file and a provider seam that must not be called.
fn relay_mgr() -> (ConnectionManager, Logs) {
    let (logs, sink) = capture();
    let mgr =
        ConnectionManager::for_tests(Box::new(NoNetwork), tmp("nodev").join("oauth.dev.json"))
            .with_v2(true)
            .with_log(sink);
    (mgr, logs)
}

fn github_plan() -> ClientPlan {
    ClientPlan::Relay {
        client_id: GITHUB_CLIENT_ID_FOR_TESTS,
        provider: "github",
    }
}

const GITHUB_CLIENT_ID_FOR_TESTS: &str = super::providers::GITHUB_CLIENT_ID;

fn record_json(slot_service: Service, vault: &CustodyVault, rec: serde_json::Value) {
    let mut bytes = serde_json::to_vec(&rec).unwrap();
    vault.put(&slot(slot_service), &mut bytes).unwrap();
}

fn sealed(service: Service, vault: &CustodyVault) -> serde_json::Value {
    let bytes = vault.custody_get(&slot(service)).expect("slot present");
    serde_json::from_slice(&bytes).expect("record parses")
}

fn body_keys(body: &str) -> BTreeSet<String> {
    let v: serde_json::Value = serde_json::from_str(body).expect("relay body is JSON");
    v.as_object()
        .expect("relay body is an object")
        .keys()
        .cloned()
        .collect()
}

// ---------------------------------------------------------------------------
// 05a: registry, dev file, relay exchange
// ---------------------------------------------------------------------------

#[test]
fn release_build_ignores_dev_file() {
    // Every dev-file item in connections.rs is compiled only into a debug build.
    let src = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/connections.rs"));
    let prod = src
        .split("\n#[cfg(test)]\nmod tests {")
        .next()
        .unwrap_or(src);
    for item in [
        "struct ClientCreds",
        "fn dev_credentials_path",
        "fn parse_dev_credentials",
        "fn env_prefix",
        "fn creds(",
        "fn exchange_and_store(",
        "DevFile(ClientCreds)",
    ] {
        let at = prod
            .find(item)
            .unwrap_or_else(|| panic!("{item} not found"));
        let before: Vec<&str> = prod[..at].lines().rev().take(3).collect();
        assert!(
            before
                .iter()
                .any(|l| l.trim() == "#[cfg(debug_assertions)]"),
            "{item} must be #[cfg(debug_assertions)]: {before:?}"
        );
    }
    // The registry and the relay client never read a file or the dev-file variable.
    for (name, file) in [
        ("providers.rs", include_str!("providers.rs")),
        ("relay.rs", include_str!("relay.rs")),
        ("refresh.rs", include_str!("refresh.rs")),
        ("revoke.rs", include_str!("revoke.rs")),
    ] {
        assert!(!file.contains("std::fs"), "{name} reads a file");
        assert!(
            !file.contains("CITRATE_OAUTH_DEV_FILE"),
            "{name} names the dev file"
        );
        assert!(
            !file.contains("client_secret"),
            "{name} names a client secret"
        );
    }
    // provider_setup answers from the compiled table only.
    let gh = provider_setup("github").expect("github row");
    assert_eq!(gh.mode, ClientMode::Relay);
    assert_eq!(gh.client_id, Some("Ov23liUgI4U92ZzDXwnt"));
    assert!(gh.configured);
}

#[test]
#[cfg(not(debug_assertions))]
fn release_build_never_reads_a_dev_file_it_is_pointed_at() {
    // The behavioural half of the RED test: a release build handed a valid dev file ignores it.
    let dev = tmp("release-dev");
    std::fs::write(
        &dev,
        "GITHUB_CLIENT_ID=dev-gh-id\nGITHUB_CLIENT_SECRET=FIXTURE-WP05-DEV-SECRET\n",
    )
    .unwrap();
    // The shipped flag (off): not configured, never the dev file, no browser.
    let off = ConnectionManager::for_tests(Box::new(NoNetwork), dev.clone());
    assert!(!off.is_configured(Service::GitHub));
    assert_eq!(
        off.plan(Service::GitHub).err(),
        Some(ConnError::NotConfigured)
    );
    let vault = fresh_vault();
    let err = off
        .connect_with(Service::GitHub, &vault, None, |_| panic!("no browser"))
        .unwrap_err();
    assert_eq!(err, ConnError::NotConfigured);
    // v2 on: the compiled relay row and its public id, never the dev file's.
    let on = ConnectionManager::for_tests(Box::new(NoNetwork), dev.clone()).with_v2(true);
    let plan = on.plan(Service::GitHub).expect("the relay row");
    assert_eq!(plan.mode(), "relay");
    assert_eq!(plan.client_id(), GITHUB_CLIENT_ID_FOR_TESTS);
    let _ = std::fs::remove_file(&dev);
}

#[test]
#[cfg(debug_assertions)]
fn debug_build_still_reads_dev_file() {
    let dev = tmp("dev");
    std::fs::write(
        &dev,
        "GITHUB_CLIENT_ID=dev-gh-id\nGITHUB_CLIENT_SECRET=FIXTURE-WP05-DEV-SECRET\n",
    )
    .unwrap();
    let provider = Arc::new(Provider::default());
    provider.answers.lock().unwrap().push_back(Ok(
        r#"{"access_token":"FIXTURE-WP05-AT","scope":"repo,read:org","token_type":"bearer"}"#
            .to_string(),
    ));
    // The dev file wins even with v2 on (development keeps its own app).
    let mgr =
        ConnectionManager::new(Box::new(ProviderHttp(provider.clone())), dev.clone()).with_v2(true);
    let plan = mgr
        .plan(Service::GitHub)
        .expect("configured from the dev file");
    assert_eq!(plan.mode(), "dev-file");
    assert_eq!(plan.client_id(), "dev-gh-id");
    let vault = fresh_vault();
    let st = mgr
        .exchange_with_plan(Service::GitHub, &plan, &vault, "code", "verifier", None)
        .expect("exchanged");
    assert!(st.connected);
    let posts = provider.posts.lock().unwrap().clone();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].0, "https://github.com/login/oauth/access_token");
    assert!(posts[0]
        .1
        .iter()
        .any(|(k, v)| k == "client_secret" && v == "FIXTURE-WP05-DEV-SECRET"));
    let _ = std::fs::remove_file(&dev);
}

#[test]
fn relay_mode_never_sends_a_secret_from_device() {
    let (mgr, _logs) = relay_mgr();
    assert!(
        mgr.is_configured(Service::GitHub),
        "GitHub is a relay-mode service in v2"
    );
    let plan = mgr.plan(Service::GitHub).expect("relay plan");
    assert_eq!(plan.mode(), "relay");
    assert_eq!(plan.client_id(), "Ov23liUgI4U92ZzDXwnt");

    let relay = FakeRelay::answering(vec![Ok(
        r#"{"access_token":"FIXTURE-WP05-AT","token_type":"bearer","scope":"repo,read:org"}"#
            .to_string(),
    )]);
    let vault = fresh_vault();
    let st = mgr
        .exchange_with_plan(
            Service::GitHub,
            &plan,
            &vault,
            "the-code",
            "the-verifier",
            Some(&relay),
        )
        .expect("exchanged through the relay");
    assert!(st.connected);
    assert_eq!(st.scope.as_deref(), Some("repo,read:org"));
    let calls = relay.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "github");
    assert_eq!(calls[0].1, RelayOp::Token);
    // Exactly the frozen fields: no client id, no secret.
    assert_eq!(
        body_keys(&calls[0].2),
        BTreeSet::from([
            "code".to_string(),
            "code_verifier".to_string(),
            "redirect_uri".to_string()
        ])
    );
    let body: serde_json::Value = serde_json::from_str(&calls[0].2).unwrap();
    assert_eq!(body["redirect_uri"], OAUTH_REDIRECT_URI);
    assert_eq!(body["code"], "the-code");
    assert_eq!(body["code_verifier"], "the-verifier");
    assert!(!calls[0].2.contains("secret"));
    assert_eq!(
        sealed(Service::GitHub, &vault)["access_token"],
        "FIXTURE-WP05-AT"
    );

    // Notion would send the hosted bounce, as registered on the relay.
    let notion = relay::token_body("c", "v", Service::Notion.redirect_uri()).unwrap();
    assert!(notion.contains("https://auth.citrate.ai/oauth/callback"));
}

#[test]
fn relay_mode_without_a_session_says_sign_in_and_opens_no_browser() {
    let (mgr, _logs) = relay_mgr();
    let vault = fresh_vault();
    let err = mgr
        .connect_with(Service::GitHub, &vault, None, |_| panic!("no browser"))
        .unwrap_err();
    assert_eq!(err, ConnError::NotSignedIn);
    assert_eq!(err.to_string(), "Sign in to Citrate to connect");
    // The production shape: a relay is always passed, and it has no session to offer (none in
    // memory and none restorable from the vault). Still no listener, no browser, no relay call.
    for (no_session, want) in [
        (RelayError::NotSignedIn, ConnError::NotSignedIn),
        (RelayError::Vault, ConnError::Vault),
        (RelayError::Network, ConnError::Network),
    ] {
        let relay = FakeRelay::without_session(no_session);
        let err = mgr
            .connect_with(Service::GitHub, &vault, Some(&relay), |_| {
                panic!("no browser before a session")
            })
            .unwrap_err();
        assert_eq!(err, want, "{no_session:?}");
        assert!(relay.calls().is_empty(), "{no_session:?}");
    }
    // A relay that reports no session maps to the same answer, and nothing is stored.
    let relay = FakeRelay::answering(vec![Err(RelayError::NotSignedIn)]);
    let err = mgr
        .exchange_with_plan(
            Service::GitHub,
            &github_plan(),
            &vault,
            "c",
            "v",
            Some(&relay),
        )
        .unwrap_err();
    assert_eq!(err, ConnError::NotSignedIn);
    assert!(mgr.status(&vault).iter().all(|s| !s.connected));
    // 503 not_configured / relay_disabled is "not configured", never a device secret.
    let relay = FakeRelay::answering(vec![Err(RelayError::NotConfigured)]);
    let err = mgr
        .exchange_with_plan(
            Service::GitHub,
            &github_plan(),
            &vault,
            "c",
            "v",
            Some(&relay),
        )
        .unwrap_err();
    assert_eq!(err, ConnError::NotConfigured);
}

/// The production relay over an open vault with no Citrate refresh token (signed out, or never
/// signed in): "sign in", with no request. A locked vault is the vault's answer.
#[test]
fn a_signed_out_member_with_an_open_vault_is_told_to_sign_in() {
    let auth = crate::oidc::AuthManager::new(
        crate::oidc::AuthorityConfig::production(),
        Box::new(NoNetwork),
    );
    let vault = fresh_vault();
    let live = relay::AuthorityRelay::new(&auth, &vault);
    assert_eq!(live.ready(), Err(RelayError::NotSignedIn));
    assert_eq!(
        live.post("github", RelayOp::Token, "{}").err(),
        Some(RelayError::NotSignedIn)
    );
    assert_eq!(
        RelayError::NotSignedIn.into_conn(ConnError::TokenExchange),
        ConnError::NotSignedIn
    );
    vault.lock();
    assert_eq!(live.ready(), Err(RelayError::Vault));
}

#[test]
fn relay_answer_with_an_error_field_is_a_failed_exchange() {
    // GitHub answers a bad code with 200 and an `error` field; the relay passes it through.
    let (mgr, logs) = relay_mgr();
    let vault = fresh_vault();
    let relay = FakeRelay::answering(vec![Ok(
        r#"{"error":"bad_verification_code","error_description":"The code passed is incorrect or expired."}"#
            .to_string(),
    )]);
    let err = mgr
        .exchange_with_plan(
            Service::GitHub,
            &github_plan(),
            &vault,
            "c",
            "v",
            Some(&relay),
        )
        .unwrap_err();
    assert_eq!(err, ConnError::TokenExchange);
    assert!(mgr.status(&vault).iter().all(|s| !s.connected));
    assert!(logs
        .lock()
        .unwrap()
        .iter()
        .any(|l| l.contains("exchange via relay failed")));
}

#[test]
fn public_pkce_mode_sends_verifier_only() {
    let provider = Arc::new(Provider::default());
    provider
        .answers
        .lock()
        .unwrap()
        .push_back(Ok(r#"{"access_token":"FIXTURE-WP05-AT"}"#.to_string()));
    let mgr = ConnectionManager::for_tests(
        Box::new(ProviderHttp(provider.clone())),
        tmp("nodev").join("none"),
    )
    .with_v2(true);
    let vault = fresh_vault();
    mgr.exchange_with_plan(
        Service::HuggingFace,
        &ClientPlan::PublicPkce {
            client_id: "public-id",
        },
        &vault,
        "c",
        "the-verifier",
        None,
    )
    .expect("public exchange");
    let posts = provider.posts.lock().unwrap().clone();
    assert_eq!(posts.len(), 1);
    let keys: BTreeSet<&str> = posts[0].1.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        keys,
        BTreeSet::from([
            "grant_type",
            "code",
            "redirect_uri",
            "client_id",
            "code_verifier"
        ])
    );
}

#[test]
fn not_configured_reason_names_the_missing_registration() {
    // Hugging Face is the one native service still without a registered client.
    let hf = provider_setup("hf").expect("hf");
    assert_eq!(hf.provider, "huggingface");
    assert!(!hf.configured);
    assert_eq!(hf.client_id, None);
    let reason = hf.reason.expect("a reason");
    assert!(reason.contains("Hugging Face"), "{reason}");
    assert!(reason.contains("CONNECTIONS_RUNBOOK"), "{reason}");
    assert!(!reason.contains('\u{2014}'), "no em-dash: {reason}");
    assert!(provider_setup("github").and_then(|s| s.reason).is_none());
    // L6-WP06 (lead, 2026-11-28): Notion's public integration id is compiled in.
    let notion = provider_setup("notion").expect("notion");
    assert!(notion.configured && notion.reason.is_none());
    assert_eq!(notion.client_id, Some(super::providers::NOTION_CLIENT_ID));
    assert!(provider_setup("slack").is_none());
    // The Citrate Core Google Desktop client's public id is compiled in (relay row `google`,
    // citrate-identity #99): Drive, Sheets and Calendar share it, through the relay.
    for id in ["gdrive", "gsheets", "gcal"] {
        let s = provider_setup(id).expect(id);
        assert_eq!(s.provider, "google", "{id}");
        assert!(s.configured && s.reason.is_none(), "{id}");
        assert_eq!(s.mode, ClientMode::Relay, "{id}");
        assert_eq!(
            s.client_id,
            Some(super::providers::GOOGLE_CLIENT_ID),
            "{id}"
        );
    }
    assert!(super::providers::GOOGLE_CLIENT_ID.ends_with(".apps.googleusercontent.com"));

    // With v2 on and no dev file, every service but Hugging Face is configured; with v2 off,
    // none is.
    let (mgr, logs) = relay_mgr();
    for svc in ALL_SERVICES {
        let want = !matches!(svc, Service::HuggingFace);
        assert_eq!(mgr.is_configured(svc), want, "{svc:?}");
    }
    let vault = fresh_vault();
    let err = mgr
        .connect_with(Service::HuggingFace, &vault, None, |_| panic!("no browser"))
        .unwrap_err();
    assert_eq!(err, ConnError::NotConfigured);
    assert!(logs
        .lock()
        .unwrap()
        .iter()
        .any(|l| l.starts_with("connections: hf not configured:") && l.contains("Hugging Face")));
    let off = ConnectionManager::for_tests(Box::new(NoNetwork), tmp("nodev").join("none"));
    assert!(ALL_SERVICES.iter().all(|s| !off.is_configured(*s)));
}

#[test]
fn github_requests_repo_and_read_org() {
    assert_eq!(Service::GitHub.default_scopes(), &["repo", "read:org"]);
    let url = authorize_url(Service::GitHub, GITHUB_CLIENT_ID_FOR_TESTS, "s", "c");
    assert!(url.contains("scope=repo%20read%3Aorg"), "{url}");
    assert!(url.contains("client_id=Ov23liUgI4U92ZzDXwnt"), "{url}");
    assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A8975%2Foauth%2Fcallback"));
}

#[test]
fn relay_paths_are_the_frozen_endpoints_on_the_pinned_issuer() {
    let issuer = crate::oidc::AuthorityConfig::production().issuer;
    for (op, seg) in [
        (RelayOp::Token, "token"),
        (RelayOp::Refresh, "refresh"),
        (RelayOp::Revoke, "revoke"),
    ] {
        assert_eq!(
            format!("{issuer}{}", relay::relay_path("github", op)),
            format!("https://auth.citrate.ai/oauth/relay/v1/github/{seg}")
        );
    }
}

#[test]
fn token_record_shape_unchanged_for_existing_slots() {
    // A record exactly as `exchange_and_store` wrote it at a826e441.
    let vault = fresh_vault();
    record_json(
        Service::GitHub,
        &vault,
        serde_json::json!({
            "access_token": "FIXTURE-WP05-OLD-AT",
            "refresh_token": null,
            "token_type": "bearer",
            "scope": "repo",
            "expires_at": null,
            "connected_at": 1_700_000_000u64,
        }),
    );
    let (mgr, _logs) = relay_mgr();
    let gh = mgr
        .status(&vault)
        .into_iter()
        .find(|s| s.service == "github")
        .unwrap();
    assert!(gh.connected);
    assert_eq!(gh.scope.as_deref(), Some("repo"));
    assert_eq!(gh.connected_at, Some(1_700_000_000));
    assert_eq!(
        sealed_access_token(Service::GitHub, &vault)
            .unwrap()
            .as_str(),
        "FIXTURE-WP05-OLD-AT"
    );
    assert_eq!(
        mgr.fresh_access_token(Service::GitHub, &vault, None)
            .unwrap()
            .as_str(),
        "FIXTURE-WP05-OLD-AT"
    );

    // A record WP05 writes has the same keys.
    let relay = FakeRelay::answering(vec![
        Ok(r#"{"access_token":"FIXTURE-WP05-AT"}"#.to_string()),
    ]);
    mgr.exchange_with_plan(
        Service::GitHub,
        &github_plan(),
        &vault,
        "c",
        "v",
        Some(&relay),
    )
    .unwrap();
    let keys: BTreeSet<String> = sealed(Service::GitHub, &vault)
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(
        keys,
        [
            "access_token",
            "refresh_token",
            "token_type",
            "scope",
            "expires_at",
            "connected_at"
        ]
        .iter()
        .map(|s| s.to_string())
        .collect::<BTreeSet<_>>()
    );
}

// ---------------------------------------------------------------------------
// Token handling: no length or shape assumption
// ---------------------------------------------------------------------------

fn long_tokens() -> Vec<String> {
    // An opaque bearer in the full RFC 6750 b64token alphabet, 500 characters.
    let mut opaque = String::from(MARK);
    while opaque.len() < 499 {
        opaque.push_str("aZ09-_.~+/");
    }
    opaque.truncate(499);
    opaque.push('=');
    // A fine-grained PAT shape: `github_pat_` + 22 + `_` + 59 characters (93 in all).
    let pat = format!("github_pat_11{MARK}AAAAAAAA_{}", "b".repeat(59));
    assert_eq!(opaque.len(), 500);
    assert_eq!(pat.len(), 93);
    vec![opaque, pat]
}

#[test]
fn long_and_pat_shaped_tokens_store_seal_unseal_and_redact_unchanged() {
    for tok in long_tokens() {
        let (mgr, logs) = relay_mgr();
        let vault = fresh_vault();
        let refresh = format!("{tok}-refresh");
        let answer = serde_json::json!({
            "access_token": tok,
            "refresh_token": refresh,
            "token_type": "bearer",
            "expires_in": 3600,
        })
        .to_string();
        let relay = FakeRelay::answering(vec![Ok(answer)]);
        let st = mgr
            .exchange_with_plan(
                Service::GitHub,
                &github_plan(),
                &vault,
                "c",
                "v",
                Some(&relay),
            )
            .expect("a long token stores");
        // Sealed and unsealed byte for byte.
        let rec = sealed(Service::GitHub, &vault);
        assert_eq!(rec["access_token"].as_str(), Some(tok.as_str()));
        assert_eq!(rec["refresh_token"].as_str(), Some(refresh.as_str()));
        assert_eq!(
            sealed_access_token(Service::GitHub, &vault)
                .unwrap()
                .as_str(),
            tok
        );
        assert_eq!(
            mgr.fresh_access_token(Service::GitHub, &vault, None)
                .unwrap()
                .as_str(),
            tok
        );
        // Not in the status payload or a log line.
        let payload = serde_json::to_string(&st).unwrap();
        assert!(!payload.contains(MARK), "{payload}");
        assert!(logs.lock().unwrap().iter().all(|l| !l.contains(MARK)));

        // secret_shapes redacts it whole, in every form a log line could carry it.
        for line in [
            format!("Authorization: Bearer {tok}"),
            format!("access_token={tok}"),
            format!("{{\"access_token\":\"{tok}\"}}"),
            format!("refresh_token: {refresh}"),
        ] {
            let out = crate::secret_shapes::redact(&line);
            assert!(!out.contains(MARK), "left a part of the token: {out}");
            assert!(
                !out.contains(&tok[tok.len() - 16..]),
                "left the token's tail: {out}"
            );
            assert!(out.contains(crate::secret_shapes::REDACTED), "{out}");
        }
    }
    // The PAT shape is caught bare, with no key in front of it.
    let pat = &long_tokens()[1];
    let bare = crate::secret_shapes::redact(&format!("cloned with {pat} ok"));
    assert!(!bare.contains("github_pat_"), "{bare}");
    assert_eq!(crate::secret_shapes::first_shape(pat), Some("token"));
}

// ---------------------------------------------------------------------------
// OAuth state and declined consent
// ---------------------------------------------------------------------------

#[test]
fn invalid_or_missing_state_is_rejected() {
    for target in [
        "/oauth/callback?code=c",
        "/oauth/callback?code=c&state=",
        "/oauth/callback?code=c&state=wrong",
        "/oauth/callback?code=c&state=the-flow-statf",
        "/oauth/callback?state=the-flow-state",
        "/oauth/callback?error=access_denied",
        "/oauth/callback?error=access_denied&state=wrong",
        "/oauth/callback?error=&state=the-flow-state",
        "/",
    ] {
        assert!(
            matches!(classify_callback(target, "the-flow-state"), Served::Foreign),
            "{target}"
        );
    }
    assert!(matches!(
        classify_callback(
            "/oauth/callback?code=c&state=the-flow-state",
            "the-flow-state"
        ),
        Served::Code(_)
    ));
    assert!(matches!(
        classify_callback(
            "/oauth/callback?error=access_denied&state=the-flow-state",
            "the-flow-state"
        ),
        Served::Declined
    ));
    // An error callback that also carries a code is not a denial.
    assert!(matches!(
        classify_callback(
            "/oauth/callback?error=x&code=c&state=wrong",
            "the-flow-state"
        ),
        Served::Foreign
    ));
}

fn hit(port: u16, req: &[u8]) -> String {
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    s.write_all(req).unwrap();
    let mut resp = String::new();
    let _ = s.read_to_string(&mut resp);
    resp
}

#[test]
fn denied_consent_ends_the_flow_cleanly_and_nothing_is_connected() {
    let listener = ConnectionListener::bind_on(0).unwrap();
    let port = listener.port();
    let h = std::thread::spawn(move || {
        // A drive-by denial with the wrong state does not end the flow.
        let first = hit(
            port,
            b"GET /oauth/callback?error=access_denied&state=guess HTTP/1.1\r\nHost: x\r\n\r\n",
        );
        let second = hit(
            port,
            b"GET /oauth/callback?error=access_denied&error_description=The+user+denied&state=the-flow-state HTTP/1.1\r\nHost: x\r\n\r\n",
        );
        (first, second)
    });
    let err = listener
        .wait_for_callback(Duration::from_secs(10), "the-flow-state")
        .unwrap_err();
    let (first, second) = h.join().unwrap();
    assert_eq!(err, ConnError::Declined);
    assert!(first.starts_with("HTTP/1.1 400"), "{first}");
    assert!(second.starts_with("HTTP/1.1 200"), "{second}");
    assert!(second.contains("Nothing was connected"), "{second}");
    assert_eq!(
        err.to_string(),
        "the sign-in was declined at the provider; nothing was connected"
    );
    // Nothing reached the vault: every service reads not connected.
    let (mgr, _logs) = relay_mgr();
    let vault = fresh_vault();
    assert!(mgr.status(&vault).iter().all(|s| !s.connected));
}

// ---------------------------------------------------------------------------
// 05b: refresh
// ---------------------------------------------------------------------------

fn seal_expiring(vault: &CustodyVault, expires_at: u64, refresh: Option<&str>) {
    record_json(
        Service::GitHub,
        vault,
        serde_json::json!({
            "access_token": "FIXTURE-WP05-AT-OLD",
            "refresh_token": refresh,
            "token_type": "bearer",
            "scope": "repo",
            "expires_at": expires_at,
            "connected_at": 1_700_000_000u64,
        }),
    );
}

#[test]
fn expired_token_triggers_refresh_before_use() {
    let (mgr, logs) = relay_mgr();
    let vault = fresh_vault();
    seal_expiring(&vault, 1, Some("FIXTURE-WP05-RT-OLD"));
    assert!(
        sealed_access_token(Service::GitHub, &vault).is_none(),
        "the expired token is never sent as is"
    );
    let relay = FakeRelay::answering(vec![Ok(
        r#"{"access_token":"FIXTURE-WP05-AT-NEW","expires_in":28800,"refresh_token":"FIXTURE-WP05-RT-NEW"}"#
            .to_string(),
    )]);
    let tok = mgr
        .fresh_access_token(Service::GitHub, &vault, Some(&relay))
        .expect("refreshed");
    assert_eq!(tok.as_str(), "FIXTURE-WP05-AT-NEW");
    let calls = relay.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].1, RelayOp::Refresh);
    assert_eq!(
        body_keys(&calls[0].2),
        BTreeSet::from(["refresh_token".to_string()])
    );
    assert!(calls[0].2.contains("FIXTURE-WP05-RT-OLD"));
    // connected_at and scope survive a refresh that does not restate them.
    let rec = sealed(Service::GitHub, &vault);
    assert_eq!(rec["connected_at"], 1_700_000_000u64);
    assert_eq!(rec["scope"], "repo");
    // A valid token is returned without another call.
    mgr.fresh_access_token(Service::GitHub, &vault, Some(&relay))
        .unwrap();
    assert_eq!(relay.calls().len(), 1);
    assert!(logs
        .lock()
        .unwrap()
        .iter()
        .any(|l| l == "connections: github token refreshed via relay"));
}

#[test]
fn refresh_rotates_both_tokens_atomically() {
    let (mgr, _logs) = relay_mgr();
    let vault = fresh_vault();
    seal_expiring(&vault, 1, Some("FIXTURE-WP05-RT-1"));
    let relay = FakeRelay::answering(vec![
        Ok(r#"{"access_token":"FIXTURE-WP05-AT-2","refresh_token":"FIXTURE-WP05-RT-2","expires_in":0}"#.to_string()),
        Ok(r#"{"access_token":"FIXTURE-WP05-AT-3","refresh_token":"FIXTURE-WP05-RT-3","expires_in":3600}"#.to_string()),
    ]);
    // The first refresh hands back an already-expired token: refreshed once, then reauth.
    assert_eq!(
        mgr.fresh_access_token(Service::GitHub, &vault, Some(&relay))
            .unwrap_err(),
        ConnError::ReauthRequired
    );
    // Both tokens rotated in the one record.
    let rec = sealed(Service::GitHub, &vault);
    assert_eq!(rec["access_token"], "FIXTURE-WP05-AT-2");
    assert_eq!(rec["refresh_token"], "FIXTURE-WP05-RT-2");
    // The next use sends the NEW refresh token; the old one is never reused.
    let tok = mgr
        .fresh_access_token(Service::GitHub, &vault, Some(&relay))
        .unwrap();
    assert_eq!(tok.as_str(), "FIXTURE-WP05-AT-3");
    let calls = relay.calls();
    assert_eq!(calls.len(), 2);
    assert!(calls[0].2.contains("FIXTURE-WP05-RT-1"));
    assert!(calls[1].2.contains("FIXTURE-WP05-RT-2"));
    assert!(!calls[1].2.contains("FIXTURE-WP05-RT-1"));
    assert_eq!(
        sealed(Service::GitHub, &vault)["refresh_token"],
        "FIXTURE-WP05-RT-3"
    );
}

/// A relay whose first refresh blocks until the test releases it, so a refresh can be held
/// mid network call. Any later call is counted and refused.
struct GatedRelay {
    entered: Mutex<std::sync::mpsc::Sender<()>>,
    release: Mutex<std::sync::mpsc::Receiver<()>>,
    calls: std::sync::atomic::AtomicUsize,
}
impl RelayTransport for GatedRelay {
    fn post(
        &self,
        _provider: &str,
        _op: RelayOp,
        _body: &str,
    ) -> std::result::Result<Zeroizing<String>, RelayError> {
        let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if n > 0 {
            return Err(RelayError::Network);
        }
        self.entered.lock().unwrap().send(()).unwrap();
        self.release
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .expect("the test releases the refresh");
        Ok(Zeroizing::new(
            r#"{"access_token":"FIXTURE-WP05-AT-NEW","expires_in":28800,"refresh_token":"FIXTURE-WP05-RT-NEW"}"#
                .to_string(),
        ))
    }
    fn ready(&self) -> std::result::Result<(), RelayError> {
        Ok(())
    }
}

/// The refresh lock is per service: while GitHub's refresh is blocked inside its relay call,
/// Notion's valid token is served without waiting, and a second GitHub caller queues, then reads
/// the rotated record without sending the old refresh token again.
#[test]
fn refresh_lock_is_per_service_and_serializes_one_service() {
    let (mgr, _logs) = relay_mgr();
    let vault = fresh_vault();
    seal_expiring(&vault, 1, Some("FIXTURE-WP05-RT-OLD"));
    record_json(
        Service::Notion,
        &vault,
        serde_json::json!({
            "access_token": "FIXTURE-WP05-NOTION",
            "refresh_token": null,
            "token_type": "bearer",
            "scope": "",
            "expires_at": u64::MAX,
            "connected_at": 1_700_000_000u64,
        }),
    );
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let relay = GatedRelay {
        entered: Mutex::new(entered_tx),
        release: Mutex::new(release_rx),
        calls: std::sync::atomic::AtomicUsize::new(0),
    };
    let (m, v, r) = (&mgr, &vault, &relay);
    std::thread::scope(|s| {
        let first = s.spawn(move || m.fresh_access_token(Service::GitHub, v, Some(r)));
        entered_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("the GitHub refresh reached the relay");
        // GitHub's lock is held across that call; Notion is not behind it.
        let (tx, rx) = std::sync::mpsc::channel();
        s.spawn(move || tx.send(m.fresh_access_token(Service::Notion, v, None)));
        let notion = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("Notion did not wait on GitHub's refresh");
        assert_eq!(notion.unwrap().as_str(), "FIXTURE-WP05-NOTION");
        // A second GitHub caller queues behind the first, then sees the rotated record.
        let second = s.spawn(move || m.fresh_access_token(Service::GitHub, v, Some(r)));
        std::thread::sleep(Duration::from_millis(200));
        assert!(!second.is_finished(), "the second GitHub caller waits");
        release_tx.send(()).unwrap();
        assert_eq!(
            first.join().unwrap().unwrap().as_str(),
            "FIXTURE-WP05-AT-NEW"
        );
        assert_eq!(
            second.join().unwrap().unwrap().as_str(),
            "FIXTURE-WP05-AT-NEW"
        );
    });
    assert_eq!(
        relay.calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the old refresh token is sent once"
    );
}

/// A disconnect that arrives while a refresh is inside its relay call waits for it, then revokes
/// and clears the slot: the refreshed token is never written back after the disconnect.
#[test]
fn a_disconnect_during_a_refresh_waits_and_no_token_comes_back() {
    let (mgr, _logs) = relay_mgr();
    let vault = fresh_vault();
    seal_expiring(&vault, 1, Some("FIXTURE-WP05-RT-OLD"));
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let relay = GatedRelay {
        entered: Mutex::new(entered_tx),
        release: Mutex::new(release_rx),
        calls: std::sync::atomic::AtomicUsize::new(0),
    };
    let (m, v, r) = (&mgr, &vault, &relay);
    std::thread::scope(|s| {
        let refresh = s.spawn(move || m.fresh_access_token(Service::GitHub, v, Some(r)));
        entered_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("the refresh reached the relay");
        let disconnect = s.spawn(move || m.disconnect_with(Service::GitHub, v, Some(r)));
        std::thread::sleep(Duration::from_millis(200));
        assert!(
            !disconnect.is_finished(),
            "the disconnect waits for the refresh in flight"
        );
        release_tx.send(()).unwrap();
        assert_eq!(
            refresh.join().unwrap().unwrap().as_str(),
            "FIXTURE-WP05-AT-NEW"
        );
        disconnect.join().unwrap().expect("disconnected");
    });
    // The revoke went out after the refresh (second relay call), and the slot stays empty.
    assert_eq!(relay.calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert!(mgr.status(&vault).iter().all(|s| !s.connected));
    assert_eq!(
        mgr.fresh_access_token(Service::GitHub, &vault, None)
            .unwrap_err(),
        ConnError::NotConnected
    );
}

/// The relay refusing the refresh token (400) means it is dead: it is forgotten so later uses
/// go straight to "connect again". An outage (502) or a network fault keeps it for next time,
/// and a network fault says so instead of "connect again".
#[test]
fn a_refused_refresh_token_is_forgotten_and_an_outage_keeps_it() {
    let (mgr, logs) = relay_mgr();
    let vault = fresh_vault();
    seal_expiring(&vault, 1, Some("FIXTURE-WP05-RT-OLD"));
    let refused = FakeRelay::answering(vec![Err(RelayError::Rejected(400))]);
    assert_eq!(
        mgr.fresh_access_token(Service::GitHub, &vault, Some(&refused))
            .unwrap_err(),
        ConnError::ReauthRequired
    );
    assert_eq!(refused.calls().len(), 1);
    let rec = sealed(Service::GitHub, &vault);
    assert!(
        rec["refresh_token"].is_null(),
        "the dead refresh token is gone"
    );
    assert_eq!(rec["access_token"], "FIXTURE-WP05-AT-OLD");
    assert_eq!(rec["connected_at"], 1_700_000_000u64);
    assert!(logs
        .lock()
        .unwrap()
        .iter()
        .any(|l| l.contains("refresh token refused; forgotten")));
    let again = FakeRelay::default();
    assert_eq!(
        mgr.fresh_access_token(Service::GitHub, &vault, Some(&again))
            .unwrap_err(),
        ConnError::ReauthRequired
    );
    assert!(again.calls().is_empty(), "nothing re-sent");

    for (err, want) in [
        (RelayError::Rejected(502), ConnError::ReauthRequired),
        (RelayError::Network, ConnError::Network),
        (RelayError::RateLimited, ConnError::RateLimited),
    ] {
        seal_expiring(&vault, 1, Some("FIXTURE-WP05-RT-OLD"));
        let relay = FakeRelay::answering(vec![Err(err)]);
        assert_eq!(
            mgr.fresh_access_token(Service::GitHub, &vault, Some(&relay))
                .unwrap_err(),
            want,
            "{err:?}"
        );
        assert!(
            !sealed(Service::GitHub, &vault)["refresh_token"].is_null(),
            "{err:?} keeps the refresh token"
        );
    }
}

#[test]
fn refresh_once_then_reauth_required() {
    let (mgr, logs) = relay_mgr();
    let vault = fresh_vault();
    seal_expiring(&vault, 1, Some("FIXTURE-WP05-RT-OLD"));
    let relay = FakeRelay::answering(vec![Err(RelayError::Rejected(400))]);
    assert_eq!(
        mgr.fresh_access_token(Service::GitHub, &vault, Some(&relay))
            .unwrap_err(),
        ConnError::ReauthRequired
    );
    assert_eq!(relay.calls().len(), 1, "exactly one refresh attempt");
    // The record is left as it was (the member reconnects); nothing was half-written.
    assert_eq!(
        sealed(Service::GitHub, &vault)["access_token"],
        "FIXTURE-WP05-AT-OLD"
    );
    assert!(logs
        .lock()
        .unwrap()
        .iter()
        .any(|l| l.starts_with("connections: github refresh via relay failed")));

    // No refresh token sealed: reauth with no call at all.
    seal_expiring(&vault, 1, None);
    let none = FakeRelay::default();
    assert_eq!(
        mgr.fresh_access_token(Service::GitHub, &vault, Some(&none))
            .unwrap_err(),
        ConnError::ReauthRequired
    );
    assert!(none.calls().is_empty());

    // Signed out of Citrate: says so, and the relay is not called without a session.
    seal_expiring(&vault, 1, Some("FIXTURE-WP05-RT-OLD"));
    assert_eq!(
        mgr.fresh_access_token(Service::GitHub, &vault, None)
            .unwrap_err(),
        ConnError::NotSignedIn
    );
    // A locked vault is never forced open.
    vault.lock();
    assert_eq!(
        mgr.fresh_access_token(Service::GitHub, &vault, Some(&none))
            .unwrap_err(),
        ConnError::Vault
    );
}

#[test]
fn a_token_inside_the_skew_with_nothing_to_refresh_with_stays_usable() {
    let (mgr, _logs) = relay_mgr();
    let vault = fresh_vault();
    seal_expiring(&vault, now_unix() + 30, None);
    assert_eq!(
        mgr.fresh_access_token(Service::GitHub, &vault, None)
            .unwrap()
            .as_str(),
        "FIXTURE-WP05-AT-OLD"
    );
}

// ---------------------------------------------------------------------------
// 05b: revoke
// ---------------------------------------------------------------------------

fn connect_github(mgr: &ConnectionManager, vault: &CustodyVault) {
    let relay = FakeRelay::answering(vec![Ok(
        r#"{"access_token":"FIXTURE-WP05-AT","token_type":"bearer","scope":"repo,read:org"}"#
            .to_string(),
    )]);
    mgr.exchange_with_plan(
        Service::GitHub,
        &github_plan(),
        vault,
        "c",
        "v",
        Some(&relay),
    )
    .unwrap();
}

#[test]
fn revoke_path_calls_the_relay_then_clears_the_slot() {
    let (mgr, logs) = relay_mgr();
    let vault = fresh_vault();
    connect_github(&mgr, &vault);
    let relay = FakeRelay::answering(vec![Ok(
        r#"{"revoked":true,"upstream_status":204}"#.to_string()
    )]);
    connection_disconnect_with(&mgr, &vault, Some(&relay), "github".to_string())
        .expect("a confirmed revoke disconnects cleanly");
    let calls = relay.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        (calls[0].0.as_str(), calls[0].1),
        ("github", RelayOp::Revoke)
    );
    assert_eq!(
        body_keys(&calls[0].2),
        BTreeSet::from(["token".to_string()])
    );
    assert!(calls[0].2.contains("FIXTURE-WP05-AT"));
    assert!(
        vault.custody_get(&slot(Service::GitHub)).is_err(),
        "slot cleared"
    );
    assert!(mgr.status(&vault).iter().all(|s| !s.connected));
    assert!(logs
        .lock()
        .unwrap()
        .iter()
        .any(|l| l.contains("github disconnect: revoked at the provider")));
}

#[test]
fn revoke_clears_slot_even_if_provider_revocation_fails() {
    for failure in [
        Err(RelayError::Rejected(502)),
        Err(RelayError::Network),
        Err(RelayError::NotSignedIn),
        Ok(r#"{"error":"provider_rejected","revoked":false,"upstream_status":404}"#.to_string()),
        // A 2xx that does not say revoked:true is not a confirmed revoke.
        Ok(r#"{}"#.to_string()),
        Ok(r#"{"upstream_status":204}"#.to_string()),
        Ok(r#"{"revoked":null}"#.to_string()),
        Ok("not json".to_string()),
        Ok(String::new()),
    ] {
        let (mgr, _logs) = relay_mgr();
        let vault = fresh_vault();
        connect_github(&mgr, &vault);
        let relay = FakeRelay::answering(vec![failure]);
        let msg = connection_disconnect_with(&mgr, &vault, Some(&relay), "github".to_string())
            .expect_err("a failed revoke is reported");
        assert!(msg.starts_with("Disconnected on this device"), "{msg}");
        assert!(
            msg.contains("GitHub did not confirm it revoked access"),
            "{msg}"
        );
        assert!(!msg.contains('\u{2014}'), "no em-dash: {msg}");
        assert!(!msg.contains(MARK), "{msg}");
        assert!(
            vault.custody_get(&slot(Service::GitHub)).is_err(),
            "slot cleared anyway"
        );
        assert!(mgr.status(&vault).iter().all(|s| !s.connected));
    }
}

#[test]
fn the_revoke_attempt_is_recorded_before_the_slot_is_cleared() {
    let vault = Arc::new(fresh_vault());
    let seen: Arc<Mutex<Vec<(String, bool)>>> = Arc::default();
    let (sink_vault, sink_seen) = (vault.clone(), seen.clone());
    let mgr = ConnectionManager::for_tests(Box::new(NoNetwork), tmp("nodev").join("none"))
        .with_v2(true)
        .with_log(Box::new(move |line: &str| {
            let present = sink_vault.custody_get(&slot(Service::GitHub)).is_ok();
            sink_seen.lock().unwrap().push((line.to_string(), present));
        }));
    connect_github(&mgr, &vault);
    let relay = FakeRelay::answering(vec![Err(RelayError::Rejected(502))]);
    let outcome = mgr
        .disconnect_with(Service::GitHub, &vault, Some(&relay))
        .unwrap();
    assert!(matches!(outcome, revoke::RevokeOutcome::Failed(_)));
    let seen = seen.lock().unwrap().clone();
    let (line, present) = seen
        .iter()
        .find(|(l, _)| l.contains("github disconnect"))
        .expect("the attempt is recorded");
    assert!(line.contains("revoke failed"), "{line}");
    assert!(*present, "recorded while the slot still existed");
    assert!(vault.custody_get(&slot(Service::GitHub)).is_err());
}

#[test]
fn providers_without_a_revoke_endpoint_disconnect_locally_without_a_call() {
    // Notion has no relay revoke row: disconnect is local only.
    let (mgr, logs) = relay_mgr();
    let vault = fresh_vault();
    record_json(
        Service::Notion,
        &vault,
        serde_json::json!({"access_token": "FIXTURE-WP05-NOTION", "connected_at": 1u64}),
    );
    let relay = FakeRelay::default();
    connection_disconnect_with(&mgr, &vault, Some(&relay), "notion".to_string()).unwrap();
    assert!(relay.calls().is_empty());
    assert!(vault.custody_get(&slot(Service::Notion)).is_err());
    assert!(logs
        .lock()
        .unwrap()
        .iter()
        .any(|l| l.contains("notion disconnect: no revoke path")));
    // Nothing stored: still fine, still cleared.
    connection_disconnect_with(&mgr, &vault, Some(&relay), "github".to_string()).unwrap();
    assert!(relay.calls().is_empty());
}

/// L6-WP20c (inventory C-07): the relay's `google` row has a revocation endpoint, so a Google
/// connection made through the relay is revoked there on disconnect, with the refresh token
/// (which ends the grant) when one is sealed.
#[test]
fn a_google_disconnect_revokes_through_the_relay() {
    for (service, id) in [
        (Service::GoogleDrive, "gdrive"),
        (Service::GoogleSheets, "gsheets"),
        (Service::GoogleCalendar, "gcal"),
    ] {
        assert!(super::relay_revokes(service), "{id}");
        let (mgr, logs) = relay_mgr();
        let vault = fresh_vault();
        record_json(
            service,
            &vault,
            serde_json::json!({
                "access_token": "FIXTURE-WP20-G-AT",
                "refresh_token": "FIXTURE-WP20-G-RT",
                "connected_at": 1u64
            }),
        );
        let relay = FakeRelay::answering(vec![Ok(
            r#"{"revoked":true,"upstream_status":200}"#.to_string()
        )]);
        connection_disconnect_with(&mgr, &vault, Some(&relay), id.to_string())
            .expect("a confirmed revoke disconnects cleanly");
        let calls = relay.calls();
        assert_eq!(calls.len(), 1, "{id}");
        assert_eq!(
            (calls[0].0.as_str(), calls[0].1),
            ("google", RelayOp::Revoke)
        );
        assert_eq!(
            body_keys(&calls[0].2),
            BTreeSet::from(["token".to_string()])
        );
        assert!(
            calls[0].2.contains("FIXTURE-WP20-G-RT"),
            "the refresh token"
        );
        assert!(!calls[0].2.contains("FIXTURE-WP20-G-AT"));
        assert!(vault.custody_get(&slot(service)).is_err(), "slot cleared");
        let logs = logs.lock().unwrap().clone();
        assert!(
            logs.iter()
                .any(|l| l.contains(&format!("{id} disconnect: revoked at the provider"))),
            "{logs:?}"
        );
        assert!(logs.iter().all(|l| !l.contains("FIXTURE-WP20")), "{logs:?}");
    }
    // Without a refresh token the access token is sent.
    let (mgr, _logs) = relay_mgr();
    let vault = fresh_vault();
    record_json(
        Service::GoogleCalendar,
        &vault,
        serde_json::json!({"access_token": "FIXTURE-WP20-G-AT", "connected_at": 1u64}),
    );
    let relay = FakeRelay::answering(vec![Ok(
        r#"{"revoked":true,"upstream_status":200}"#.to_string()
    )]);
    connection_disconnect_with(&mgr, &vault, Some(&relay), "gcal".to_string()).expect("revoked");
    assert!(relay.calls()[0].2.contains("FIXTURE-WP20-G-AT"));
    // Notion still has no relay revoke row.
    assert!(!super::relay_revokes(Service::Notion));
    assert!(!super::relay_revokes(Service::HuggingFace));
}

/// L6-WP20c: Drive, Sheets and Calendar share one Google client. While another of them is still
/// sealed, disconnecting one removes its token here and revokes nothing (a revoke would end the
/// others' access); the member is told. The last one disconnected is revoked.
#[test]
fn a_google_disconnect_keeps_the_grant_while_another_google_connection_is_sealed() {
    let (mgr, logs) = relay_mgr();
    let vault = fresh_vault();
    for service in [Service::GoogleSheets, Service::GoogleCalendar] {
        record_json(
            service,
            &vault,
            serde_json::json!({
                "access_token": "FIXTURE-WP20-G-AT",
                "refresh_token": "FIXTURE-WP20-G-RT",
                "connected_at": 1u64
            }),
        );
    }
    // A GitHub connection beside them changes nothing: it is another provider.
    connect_github(&mgr, &vault);
    let relay = FakeRelay::answering(vec![Ok(
        r#"{"revoked":true,"upstream_status":200}"#.to_string()
    )]);
    let msg = connection_disconnect_with(&mgr, &vault, Some(&relay), "gsheets".to_string())
        .expect_err("the member is told the grant was kept");
    assert!(msg.starts_with("Disconnected on this device"), "{msg}");
    assert!(msg.contains("was not revoked while another"), "{msg}");
    assert!(!msg.contains('\u{2014}'), "no em dash: {msg}");
    assert!(!msg.contains("FIXTURE"), "{msg}");
    assert!(relay.calls().is_empty(), "nothing was revoked");
    assert!(vault.custody_get(&slot(Service::GoogleSheets)).is_err());
    assert!(
        vault.custody_get(&slot(Service::GoogleCalendar)).is_ok(),
        "the other connection keeps its token"
    );
    assert!(logs
        .lock()
        .unwrap()
        .iter()
        .any(|l| l.contains("gsheets disconnect: not revoked; another Google connection")));
    // The last Google connection is revoked at Google.
    connection_disconnect_with(&mgr, &vault, Some(&relay), "gcal".to_string())
        .expect("the last one is revoked");
    let calls = relay.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0.as_str(), "google");
    assert!(vault.custody_get(&slot(Service::GoogleCalendar)).is_err());
    assert!(
        vault.custody_get(&slot(Service::GitHub)).is_ok(),
        "GitHub untouched"
    );
}

#[test]
fn a_locked_vault_refuses_disconnect_without_calling_anyone() {
    let (mgr, _logs) = relay_mgr();
    let vault = fresh_vault();
    connect_github(&mgr, &vault);
    vault.lock();
    let relay = FakeRelay::default();
    assert_eq!(
        mgr.disconnect_with(Service::GitHub, &vault, Some(&relay))
            .unwrap_err(),
        ConnError::Vault
    );
    assert!(relay.calls().is_empty());
}

// ---------------------------------------------------------------------------
// No token or secret in an IPC payload or a log line
// ---------------------------------------------------------------------------

#[test]
#[cfg(debug_assertions)]
fn no_token_or_secret_reaches_an_ipc_payload_or_a_log_line() {
    let (logs, sink) = capture();
    let dev = tmp("dev-ipc");
    std::fs::write(
        &dev,
        "GOOGLE_CLIENT_ID=dev-google-id\nGOOGLE_CLIENT_SECRET=FIXTURE-WP05-DEV-SECRET\n",
    )
    .unwrap();
    let provider = Arc::new(Provider::default());
    {
        let mut a = provider.answers.lock().unwrap();
        // Sheets exchange (dev file), then a refresh, then the revoke.
        a.push_back(Ok(r#"{"access_token":"FIXTURE-WP05-G-AT","refresh_token":"FIXTURE-WP05-G-RT","expires_in":0,"scope":"spreadsheets"}"#.to_string()));
        a.push_back(Ok(
            r#"{"access_token":"FIXTURE-WP05-G-AT2","expires_in":3600}"#.to_string(),
        ));
        a.push_back(Ok(String::new()));
    }
    let mgr = ConnectionManager::new(Box::new(ProviderHttp(provider.clone())), dev.clone())
        .with_v2(true)
        .with_log(sink);
    let vault = fresh_vault();
    let mut payloads: Vec<String> = Vec::new();

    // GitHub through the relay: connect, a failed exchange, a refresh with no refresh token,
    // a failed revoke.
    let relay = FakeRelay::answering(vec![
        Ok(r#"{"access_token":"FIXTURE-WP05-AT","refresh_token":"FIXTURE-WP05-RT","expires_in":3600}"#.to_string()),
        Err(RelayError::Rejected(400)),
        Err(RelayError::Rejected(502)),
    ]);
    let st = mgr
        .exchange_with_plan(
            Service::GitHub,
            &github_plan(),
            &vault,
            "FIXTURE-WP05-CODE",
            "FIXTURE-WP05-VERIFIER",
            Some(&relay),
        )
        .unwrap();
    payloads.push(serde_json::to_string(&st).unwrap());
    let err = mgr
        .exchange_with_plan(
            Service::Notion,
            &ClientPlan::Relay {
                client_id: "n",
                provider: "notion",
            },
            &vault,
            "FIXTURE-WP05-CODE",
            "FIXTURE-WP05-VERIFIER",
            Some(&relay),
        )
        .unwrap_err();
    payloads.push(err.to_string());
    payloads.push(serde_json::to_string(&mgr.status(&vault)).unwrap());

    // Google Sheets through the dev file: exchange, refresh, revoke.
    let plan = mgr.plan(Service::GoogleSheets).unwrap();
    let st = mgr
        .exchange_with_plan(
            Service::GoogleSheets,
            &plan,
            &vault,
            "FIXTURE-WP05-CODE",
            "FIXTURE-WP05-VERIFIER",
            None,
        )
        .unwrap();
    payloads.push(serde_json::to_string(&st).unwrap());
    let tok = mgr
        .fresh_access_token(Service::GoogleSheets, &vault, None)
        .unwrap();
    assert_eq!(tok.as_str(), "FIXTURE-WP05-G-AT2");
    payloads.push(
        connection_disconnect_with(&mgr, &vault, None, "gsheets".to_string())
            .err()
            .unwrap_or_default(),
    );
    payloads.push(
        connection_disconnect_with(&mgr, &vault, Some(&relay), "github".to_string())
            .err()
            .unwrap_or_default(),
    );
    payloads.push(serde_json::to_string(&mgr.status(&vault)).unwrap());

    // The Google revoke went to Google's endpoint with the refresh token alone.
    let posts = provider.posts.lock().unwrap().clone();
    assert_eq!(posts.len(), 3);
    assert_eq!(posts[2].0, "https://oauth2.googleapis.com/revoke");
    assert_eq!(
        posts[2].1,
        vec![("token".to_string(), "FIXTURE-WP05-G-RT".to_string())]
    );

    let logs = logs.lock().unwrap().clone();
    assert!(logs.len() >= 6, "{logs:?}");
    for text in payloads.iter().chain(logs.iter()) {
        assert!(!text.contains(MARK), "credential leaked: {text}");
        assert!(!text.contains("client_secret"), "{text}");
        assert!(!text.to_ascii_lowercase().contains("bearer "), "{text}");
    }
    // The member was told the GitHub revoke failed.
    assert!(payloads
        .iter()
        .any(|p| p.contains("GitHub did not confirm")));
    let _ = std::fs::remove_file(&dev);
}

#[test]
fn the_command_surface_still_returns_only_claim_free_types() {
    // WP05 adds no command and changes no command return type (lanes/L6 section 3.2).
    let src = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/connections.rs"));
    let prod = src
        .split("\n#[cfg(test)]\nmod tests {")
        .next()
        .unwrap_or(src);
    assert_eq!(prod.matches("\n#[tauri::command]\n").count(), 3);
    for module in [
        include_str!("mod.rs"),
        include_str!("providers.rs"),
        include_str!("relay.rs"),
        include_str!("refresh.rs"),
        include_str!("revoke.rs"),
    ] {
        // An attribute on a line of its own (a doc comment may name it).
        assert!(!module.lines().any(|l| l.trim() == "#[tauri::command]"));
    }
}

// ---------------------------------------------------------------------------
// 05a review: the session rule of the relay client (refresh once, retry once)
// ---------------------------------------------------------------------------

use crate::oidc::AuthError;
use relay::{RelaySession, SessionGate};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A scripted Citrate session: POST answers and refresh answers in order, with call counts.
struct ScriptedSession {
    posts: Mutex<VecDeque<std::result::Result<String, AuthError>>>,
    refreshes: Mutex<VecDeque<std::result::Result<(), AuthError>>>,
    signed_in: bool,
    post_calls: AtomicUsize,
    refresh_calls: AtomicUsize,
    paths: Mutex<Vec<String>>,
}

impl ScriptedSession {
    fn new(
        posts: Vec<std::result::Result<String, AuthError>>,
        refreshes: Vec<std::result::Result<(), AuthError>>,
    ) -> Self {
        ScriptedSession {
            posts: Mutex::new(posts.into()),
            refreshes: Mutex::new(refreshes.into()),
            signed_in: true,
            post_calls: AtomicUsize::new(0),
            refresh_calls: AtomicUsize::new(0),
            paths: Mutex::new(Vec::new()),
        }
    }

    fn signed_out(refreshes: Vec<std::result::Result<(), AuthError>>) -> Self {
        let mut s = ScriptedSession::new(Vec::new(), refreshes);
        s.signed_in = false;
        s
    }

    fn posts(&self) -> usize {
        self.post_calls.load(Ordering::SeqCst)
    }

    fn refreshes(&self) -> usize {
        self.refresh_calls.load(Ordering::SeqCst)
    }
}

impl RelaySession for ScriptedSession {
    fn post_json(&self, path: &str, _body: &str) -> std::result::Result<String, AuthError> {
        self.post_calls.fetch_add(1, Ordering::SeqCst);
        self.paths.lock().expect("paths").push(path.to_string());
        self.posts
            .lock()
            .expect("posts")
            .pop_front()
            .unwrap_or(Err(AuthError::Network))
    }

    fn refresh(&self) -> std::result::Result<(), AuthError> {
        self.refresh_calls.fetch_add(1, Ordering::SeqCst);
        self.refreshes
            .lock()
            .expect("refreshes")
            .pop_front()
            .unwrap_or(Err(AuthError::NotSignedIn))
    }

    fn signed_in(&self) -> bool {
        self.signed_in
    }
}

fn post(s: &ScriptedSession) -> std::result::Result<String, RelayError> {
    let gate = SessionGate::new();
    relay::post_with_session(s, &gate, "github", RelayOp::Token, "{}")
        .map(|b| b.as_str().to_string())
}

#[test]
fn relay_refreshes_the_session_once_then_retries_once() {
    let s = ScriptedSession::new(
        vec![Err(AuthError::Unauthorized), Ok("{\"ok\":1}".into())],
        vec![Ok(())],
    );
    assert_eq!(post(&s), Ok("{\"ok\":1}".to_string()));
    assert_eq!((s.posts(), s.refreshes()), (2, 1));
    assert_eq!(
        s.paths.lock().expect("paths").as_slice(),
        [
            "/oauth/relay/v1/github/token",
            "/oauth/relay/v1/github/token"
        ]
    );
}

#[test]
fn relay_second_401_after_a_refresh_is_not_signed_in_and_never_loops() {
    let s = ScriptedSession::new(
        vec![Err(AuthError::Unauthorized), Err(AuthError::Unauthorized)],
        vec![Ok(())],
    );
    assert_eq!(post(&s), Err(RelayError::NotSignedIn));
    assert_eq!((s.posts(), s.refreshes()), (2, 1));
}

#[test]
fn relay_failed_session_refresh_sends_nothing_more_and_keeps_its_meaning() {
    for (refresh_err, want) in [
        (AuthError::NotSignedIn, RelayError::NotSignedIn),
        (AuthError::TokenExchange, RelayError::NotSignedIn),
        (AuthError::Custody, RelayError::Vault),
        (AuthError::Network, RelayError::Network),
    ] {
        let label = format!("{refresh_err:?}");
        let s = ScriptedSession::new(vec![Err(AuthError::NotSignedIn)], vec![Err(refresh_err)]);
        assert_eq!(post(&s), Err(want), "{label}");
        assert_eq!((s.posts(), s.refreshes()), (1, 1), "{label}");
    }
    assert_eq!(
        RelayError::Vault.into_conn(ConnError::TokenExchange),
        ConnError::Vault
    );
}

#[test]
fn relay_network_429_and_503_are_not_retried() {
    for (err, want) in [
        (AuthError::Network, RelayError::Network),
        (AuthError::Rejected(429), RelayError::RateLimited),
        (AuthError::Rejected(503), RelayError::NotConfigured),
        (AuthError::Rejected(502), RelayError::Rejected(502)),
    ] {
        let label = format!("{err:?}");
        let s = ScriptedSession::new(vec![Err(err)], vec![Ok(())]);
        assert_eq!(post(&s), Err(want), "{label}");
        assert_eq!((s.posts(), s.refreshes()), (1, 0), "{label}");
    }
}

#[test]
fn relay_refuses_a_provider_name_that_is_not_a_registry_name() {
    for bad in ["", "git/hub", "GitHub", "%2e%2e", "github/../x", "git hub"] {
        let s = ScriptedSession::new(vec![Ok("{}".into())], vec![]);
        let gate = SessionGate::new();
        let out = relay::post_with_session(&s, &gate, bad, RelayOp::Token, "{}");
        assert_eq!(out.err(), Some(RelayError::NotConfigured), "{bad:?}");
        assert_eq!(s.posts(), 0, "{bad:?}");
    }
}

/// Two relay calls that both meet an expired session refresh it once between them.
struct SharedExpiry {
    refreshed: std::sync::atomic::AtomicBool,
    first_posts: std::sync::Barrier,
    refresh_calls: AtomicUsize,
}

impl RelaySession for SharedExpiry {
    fn post_json(&self, _path: &str, _body: &str) -> std::result::Result<String, AuthError> {
        if self.refreshed.load(Ordering::SeqCst) {
            return Ok("{}".into());
        }
        // Both callers are inside their first POST before either sees the 401.
        self.first_posts.wait();
        Err(AuthError::Unauthorized)
    }

    fn refresh(&self) -> std::result::Result<(), AuthError> {
        self.refresh_calls.fetch_add(1, Ordering::SeqCst);
        self.refreshed.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn signed_in(&self) -> bool {
        true
    }
}

#[test]
fn concurrent_relay_calls_refresh_the_citrate_session_once() {
    let session = SharedExpiry {
        refreshed: std::sync::atomic::AtomicBool::new(false),
        first_posts: std::sync::Barrier::new(2),
        refresh_calls: AtomicUsize::new(0),
    };
    let gate = SessionGate::new();
    std::thread::scope(|scope| {
        let a = scope.spawn(|| {
            relay::post_with_session(&session, &gate, "github", RelayOp::Refresh, "{}").is_ok()
        });
        let b = scope.spawn(|| {
            relay::post_with_session(&session, &gate, "github", RelayOp::Refresh, "{}").is_ok()
        });
        assert!(a.join().expect("a"));
        assert!(b.join().expect("b"));
    });
    assert_eq!(session.refresh_calls.load(Ordering::SeqCst), 1);
}

#[test]
fn relay_ready_refreshes_a_missing_session_once_or_says_sign_in() {
    let gate = SessionGate::new();
    let live = ScriptedSession::new(vec![], vec![]);
    assert_eq!(relay::ensure_session(&live, &gate), Ok(()));
    assert_eq!(live.refreshes(), 0);

    let restorable = ScriptedSession::signed_out(vec![Ok(())]);
    assert_eq!(relay::ensure_session(&restorable, &gate), Ok(()));
    assert_eq!(restorable.refreshes(), 1);

    let gone = ScriptedSession::signed_out(vec![Err(AuthError::NotSignedIn)]);
    assert_eq!(
        relay::ensure_session(&gone, &gate),
        Err(RelayError::NotSignedIn)
    );
    let locked = ScriptedSession::signed_out(vec![Err(AuthError::Custody)]);
    assert_eq!(
        relay::ensure_session(&locked, &gate),
        Err(RelayError::Vault)
    );
    assert_eq!(gone.posts() + locked.posts(), 0);
}

fn json_keys(body: &str) -> BTreeSet<String> {
    let v: serde_json::Value = serde_json::from_str(body).expect("json body");
    v.as_object().expect("object").keys().cloned().collect()
}

#[test]
fn relay_bodies_carry_no_client_id_or_secret() {
    let token = relay::token_body(
        "the-code",
        "the-verifier",
        "http://127.0.0.1:53682/callback",
    )
    .expect("token body");
    let refresh = relay::refresh_body("FIXTURE-WP05-RT").expect("refresh body");
    let revoke = relay::revoke_body("FIXTURE-WP05-AT").expect("revoke body");
    let set = |k: &[&str]| k.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
    assert_eq!(
        json_keys(&token),
        set(&["code", "code_verifier", "redirect_uri"])
    );
    assert_eq!(json_keys(&refresh), set(&["refresh_token"]));
    assert_eq!(json_keys(&revoke), set(&["token"]));
    for body in [token.as_str(), refresh.as_str(), revoke.as_str()] {
        assert!(!body.contains("client_secret"), "{body}");
        assert!(!body.contains("client_id"), "{body}");
    }
}

#[test]
fn relay_bodies_with_escape_heavy_values_round_trip() {
    // Control characters escape to six bytes each; the up-front buffer covers the worst case.
    let nasty: String = "\u{1}\u{2}\"\\\u{1f}".repeat(40);
    let body = relay::refresh_body(&nasty).expect("refresh body");
    let v: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(v["refresh_token"].as_str(), Some(nasty.as_str()));
    assert!(body.len() <= nasty.len() * 6 + 128);
}

#[test]
fn connections_v2_ships_off() {
    // Kept by name for the test ratchet (Rule 2). The compiled flag ships on for 0.6.0 RC2
    // (connections_v2_ships_on); what this pins now is that switching v2 off still turns every
    // service off in a release plan, never falling back to a device-held secret.
    let off = ConnectionManager::for_tests(Box::new(NoNetwork), tmp("shipsoff").join("none"))
        .with_v2(false);
    assert!(ALL_SERVICES.iter().all(|s| !off.is_configured(*s)));
}

#[test]
fn connections_v2_ships_on() {
    // 0.6.0 RC2 (owner 2026-12-12, go day; the RC2 walkthrough is the runtime relay proof).
    // Turning it off again takes a deliberate edit here and in release/flags.json.
    assert!(std::hint::black_box(CONNECTIONS_V2));
}

#[test]
fn github_and_notion_report_configured_with_the_shipped_flag_and_slack_has_its_relay_row() {
    // Native GitHub and Notion: the release plan (no dev file) under the compiled flag is the relay,
    // with the public client id compiled in, on the relay's own provider row.
    let mgr = ConnectionManager::for_tests(Box::new(NoNetwork), tmp("shipped").join("none"))
        .with_v2(CONNECTIONS_V2);
    for (svc, provider, redirect) in [
        (Service::GitHub, "github", OAUTH_REDIRECT_URI),
        (Service::Notion, "notion", HOSTED_REDIRECT_URI),
    ] {
        assert!(mgr.is_configured(svc), "{svc:?} is configured");
        let setup = providers::setup_for(svc);
        assert_eq!(setup.provider, provider);
        assert_eq!(setup.mode, ClientMode::Relay);
        assert!(setup.client_id.is_some() && setup.configured, "{svc:?}");
        // The relay's registered redirect for this provider (citrate-identity
        // src/oauth-relay/providers.ts: github = the core loopback, notion = the hosted bounce).
        assert_eq!(svc.redirect_uri(), redirect, "{svc:?}");
    }
    assert_eq!(OAUTH_REDIRECT_URI, "http://127.0.0.1:8975/oauth/callback");
    assert_eq!(
        HOSTED_REDIRECT_URI,
        "https://auth.citrate.ai/oauth/callback"
    );
    assert_eq!(relay::RELAY_PATH_PREFIX, "/oauth/relay/v1");
    // Slack: not a native service; it is an MCP sign-in (gated by MCP_REMOTE_AUTH, not this flag)
    // through the relay's `slack` row, with the Slack Core app's public id compiled in and the
    // hosted bounce as its registered redirect.
    use crate::connections::mcp_auth::registration;
    assert_eq!(Service::from_id("slack"), None);
    let resource = url::Url::parse("https://mcp.slack.com").expect("url");
    let slack = registration::fixed_for("https://mcp.slack.com", &resource).expect("slack row");
    assert_eq!(slack.provider, "slack");
    assert!(slack.client_id.is_some_and(|id| !id.is_empty()));
    assert_eq!(slack.redirect_uri, HOSTED_REDIRECT_URI);
    assert_eq!(slack.reason, None);
}
