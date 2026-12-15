// L6-WP20a: the connector bearer seam (`ConnectorBearers::bearer_for`). Rule 1: the relay, the
// provider and the MCP network are TEST seams here (scripted or refusing), never evidence that a
// real provider works; the vault runs headless over an in-memory keyring.

use super::bearer::{
    native_audiences, Bearer, BearerAudit, BearerRefusal, ConnectorBearers, Need, Readiness,
    ALL_REFUSALS, MAX_CALLER_LEN,
};
use crate::connections::mcp_auth::http::{McpHttp, Reply, Request};
use crate::connections::mcp_auth::store::{self, ClientRef, TokenRecord, RECORD_V};
use crate::connections::mcp_auth::token_source::McpTokens;
use crate::connections::mcp_auth::McpAuthError;
use crate::connections::oauth_client::relay::{RelayError, RelayOp, RelayTransport};
use crate::connections::{slot, ConnectionManager, Service, ALL_SERVICES};
use crate::custody::{CustodyError, CustodyVault, Keyring};
use crate::secret::SecretString;
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use zeroize::Zeroizing;

const PASS: &[u8] = b"correct horse battery staple";
/// Every fixture credential contains this, so one substring check covers them all.
const MARK: &str = "FIXTURE-WP20";
const GH: &str = "https://api.github.com/user/repos";
const FAR: u64 = 4_000_000_000;

#[derive(Default)]
struct MemKeyring(Mutex<HashMap<String, Vec<u8>>>);
impl Keyring for MemKeyring {
    fn get(&self, a: &str) -> Result<Option<Vec<u8>>, CustodyError> {
        Ok(self.0.lock().unwrap().get(a).cloned())
    }
    fn set(&self, a: &str, s: &[u8]) -> Result<(), CustodyError> {
        self.0.lock().unwrap().insert(a.to_string(), s.to_vec());
        Ok(())
    }
    fn delete(&self, a: &str) -> Result<(), CustodyError> {
        self.0.lock().unwrap().remove(a);
        Ok(())
    }
}

fn vault() -> CustodyVault {
    let n: u64 = rand::random();
    let p = std::env::temp_dir().join(format!("citrate-core-wp20-{}-{n:016x}", std::process::id()));
    let v = CustodyVault::new(Box::new(MemKeyring::default()), p, 30);
    v.init(&mut PASS.to_vec()).unwrap();
    v.unlock(&mut PASS.to_vec()).unwrap();
    v
}

/// A provider HTTP seam that fails the test if any request is made.
struct NoProvider;
impl crate::oidc::HttpClient for NoProvider {
    fn get(&self, url: &str, _b: Option<&str>) -> Result<String, crate::oidc::AuthError> {
        panic!("no provider request may be made here, got GET {url}")
    }
    fn post_form(&self, url: &str, _f: &[(&str, &str)]) -> Result<String, crate::oidc::AuthError> {
        panic!("no provider request may be made here, got POST {url}")
    }
}

/// An MCP network seam that fails the test if it is used.
struct NoMcpNet;
impl McpHttp for NoMcpNet {
    fn resolve(&self, host: &str, _p: u16, _d: Instant) -> Result<Vec<IpAddr>, McpAuthError> {
        panic!("no MCP resolution may happen here, got {host}")
    }
    fn send(
        &self,
        url: &url::Url,
        _p: &[IpAddr],
        _r: Request<'_>,
        _d: Instant,
    ) -> Result<Reply, McpAuthError> {
        panic!("no MCP request may be made here, got {url}")
    }
}

/// The relay side: records (provider, op) and answers from a script.
#[derive(Default)]
struct FakeRelay {
    calls: Mutex<Vec<(String, RelayOp)>>,
    answers: Mutex<VecDeque<Result<String, RelayError>>>,
}
impl FakeRelay {
    fn answering(answers: Vec<Result<String, RelayError>>) -> Self {
        FakeRelay {
            calls: Mutex::default(),
            answers: Mutex::new(answers.into()),
        }
    }
    fn count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}
impl RelayTransport for FakeRelay {
    fn post(
        &self,
        provider: &str,
        op: RelayOp,
        _body: &str,
    ) -> Result<Zeroizing<String>, RelayError> {
        self.calls.lock().unwrap().push((provider.to_string(), op));
        self.answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| panic!("the relay was called more often than scripted"))
            .map(Zeroizing::new)
    }
    fn ready(&self) -> Result<(), RelayError> {
        Ok(())
    }
}

type Notices = Arc<Mutex<Vec<(String, String)>>>;
type Audits = Arc<Mutex<Vec<String>>>;

/// Everything a test binds the seam over.
struct Rig {
    conns: ConnectionManager,
    mcp: McpTokens,
    vault: CustodyVault,
    notices: Notices,
    audits: Audits,
}

fn rig_with(v2: bool) -> Rig {
    let notices: Notices = Arc::default();
    let sink = notices.clone();
    let n: u64 = rand::random();
    Rig {
        conns: ConnectionManager::for_tests(
            Box::new(NoProvider),
            std::env::temp_dir().join(format!("citrate-core-wp20-nodev-{n:016x}/oauth.dev.json")),
        )
        .with_v2(v2),
        mcp: McpTokens::new(
            Box::new(NoMcpNet),
            Box::new(move |id: &str, reason: &str| {
                sink.lock()
                    .unwrap()
                    .push((id.to_string(), reason.to_string()));
            }),
        ),
        vault: vault(),
        notices,
        audits: Arc::default(),
    }
}

fn rig() -> Rig {
    rig_with(true)
}

impl Rig {
    /// Run `f` over the seam bound to this rig, with `relay` and remote MCP sign-in `mcp_on`.
    fn with<T>(
        &self,
        relay: Option<&dyn RelayTransport>,
        mcp_on: bool,
        f: impl FnOnce(&ConnectorBearers<'_>) -> T,
    ) -> T {
        let audits = self.audits.clone();
        let audit = move |rec: &BearerAudit<'_>| {
            audits
                .lock()
                .unwrap()
                .push(format!("{} | {rec:?}", rec.line()));
        };
        f(&ConnectorBearers {
            conns: &self.conns,
            mcp: &self.mcp,
            vault: &self.vault,
            relay,
            mcp_on,
            audit: &audit,
        })
    }

    fn ask(
        &self,
        connector: &str,
        audience: &str,
        scope: Option<&str>,
    ) -> Result<Bearer, BearerRefusal> {
        self.ask_via(None, connector, audience, scope)
    }

    fn ask_via(
        &self,
        relay: Option<&dyn RelayTransport>,
        connector: &str,
        audience: &str,
        scope: Option<&str>,
    ) -> Result<Bearer, BearerRefusal> {
        let audience = url::Url::parse(audience).expect("test audience parses");
        self.with(relay, true, |b| {
            b.bearer_for(
                connector,
                &Need {
                    audience: &audience,
                    scope,
                    caller: "gw:test-session",
                },
            )
        })
    }

    fn ready(&self, connector: &str) -> Result<Readiness, BearerRefusal> {
        self.with(None, true, |b| b.ready(connector))
    }

    fn seal(&self, service: Service, rec: serde_json::Value) {
        let mut bytes = serde_json::to_vec(&rec).unwrap();
        self.vault.put(&slot(service), &mut bytes).unwrap();
    }

    fn sealed(&self, service: Service) -> serde_json::Value {
        serde_json::from_slice(&self.vault.custody_get(&slot(service)).expect("slot")).unwrap()
    }

    fn audit_lines(&self) -> Vec<String> {
        self.audits.lock().unwrap().clone()
    }
}

fn record(
    scope: Option<&str>,
    expires_at: Option<u64>,
    refresh: Option<&str>,
) -> serde_json::Value {
    serde_json::json!({
        "access_token": "FIXTURE-WP20-AT",
        "refresh_token": refresh,
        "token_type": "bearer",
        "scope": scope,
        "expires_at": expires_at,
        "connected_at": 1_700_000_000u64,
    })
}

fn refusal(out: Result<Bearer, BearerRefusal>) -> BearerRefusal {
    match out {
        Ok(_) => panic!("expected a refusal, got a bearer"),
        Err(e) => e,
    }
}

// ------------------------------------------------------------------ native: issue

#[test]
fn a_connected_native_connector_gets_its_sealed_token_for_its_own_api() {
    let rig = rig();
    rig.seal(Service::GitHub, record(Some("repo,read:org"), None, None));
    let b = rig.ask("native:github", GH, Some("repo")).expect("issued");
    assert_eq!(b.token.as_str(), "FIXTURE-WP20-AT");
    assert_eq!(b.expires_at, None);
    assert!(!b.refreshed);
    assert_eq!(rig.ready("native:github"), Ok(Readiness::Ready));
    // One audit record: who, where (host only), what scope, the outcome. Never the token.
    let lines = rig.audit_lines();
    assert_eq!(lines.len(), 1);
    assert!(lines[0].starts_with(
        "connector_bearer: connector=native:github host=api.github.com scope=repo \
         caller=gw:test-session outcome=issued refreshed=false"
    ));
    assert!(!lines[0].contains(MARK));
    assert!(!lines[0].contains("/user/repos"));
    assert!(!format!("{b:?}").contains(MARK));
}

#[test]
fn every_agent_usable_native_connector_answers_only_under_its_audience() {
    let rig = rig();
    let cases: [(Service, &str, &str); 5] = [
        (
            Service::GitHub,
            "native:github",
            "https://api.github.com/repos/a/b/issues?state=open",
        ),
        (
            Service::Notion,
            "native:notion",
            "https://api.notion.com/v1/search",
        ),
        (
            Service::GoogleDrive,
            "native:gdrive",
            "https://www.googleapis.com/drive/v3/files?q=x",
        ),
        (
            Service::GoogleSheets,
            "native:gsheets",
            "https://sheets.googleapis.com/v4/spreadsheets/abc/values/A1",
        ),
        (
            Service::GoogleCalendar,
            "native:gcal",
            "https://www.googleapis.com/calendar/v3/calendars/primary/events",
        ),
    ];
    for (service, id, ok) in cases {
        rig.seal(service, record(None, Some(FAR), None));
        assert!(rig.ask(id, ok, None).is_ok(), "{id} {ok}");
        for bad in [
            "https://example.com/",
            "https://api.github.com.evil.example/user",
            "https://evil.example/https://api.github.com/",
            "https://www.googleapis.com/drive/v3evil/files",
            "https://www.googleapis.com/gmail/v1/users/me/messages",
            "https://www.googleapis.com/calendar/v30/calendars",
            "https://api.notion.com/v2/search",
            "https://sheets.googleapis.com/v4/spreadsheetsX",
            "https://uploads.github.com/repos/a/b/releases",
        ] {
            assert_eq!(
                refusal(rig.ask(id, bad, None)),
                BearerRefusal::AudienceMismatch,
                "{id} must not answer for {bad}"
            );
        }
    }
}

#[test]
fn an_audience_that_is_not_plain_https_is_a_bad_request() {
    let rig = rig();
    rig.seal(Service::GitHub, record(Some("repo"), None, None));
    for bad in [
        "http://api.github.com/user",
        "https://user@api.github.com/user",
        "https://user:pw@api.github.com/user",
        "https://api.github.com/user#frag",
    ] {
        assert_eq!(
            refusal(rig.ask("native:github", bad, None)),
            BearerRefusal::BadRequest,
            "{bad}"
        );
    }
}

#[test]
fn the_audience_is_checked_before_the_vault_is_read() {
    let rig = rig();
    rig.seal(Service::GitHub, record(Some("repo"), None, None));
    rig.vault.lock();
    assert_eq!(
        refusal(rig.ask("native:github", "https://example.com/", None)),
        BearerRefusal::AudienceMismatch
    );
    assert_eq!(
        refusal(rig.ask("native:github", GH, None)),
        BearerRefusal::VaultLocked
    );
    assert_eq!(rig.ready("native:github"), Err(BearerRefusal::VaultLocked));
}

// ------------------------------------------------------------------ native: scope

#[test]
fn a_scope_that_was_not_granted_is_refused() {
    let rig = rig();
    rig.seal(Service::GitHub, record(Some("repo,read:org"), None, None));
    assert!(rig.ask("native:github", GH, Some("read:org")).is_ok());
    assert!(rig.ask("native:github", GH, None).is_ok());
    for missing in ["admin:org", "rep", "repo,read:org", "read", ""] {
        assert_eq!(
            refusal(rig.ask("native:github", GH, Some(missing))),
            BearerRefusal::ScopeNotGranted,
            "{missing:?}"
        );
    }
    // Google seals its scopes space separated, as full URLs.
    rig.seal(
        Service::GoogleDrive,
        record(
            Some("openid https://www.googleapis.com/auth/drive.readonly"),
            Some(FAR),
            None,
        ),
    );
    let drive = "https://www.googleapis.com/drive/v3/files";
    assert!(rig
        .ask(
            "native:gdrive",
            drive,
            Some("https://www.googleapis.com/auth/drive.readonly")
        )
        .is_ok());
    assert_eq!(
        refusal(rig.ask(
            "native:gdrive",
            drive,
            Some("https://www.googleapis.com/auth/drive")
        )),
        BearerRefusal::ScopeNotGranted
    );
    // Notion seals no scope string: only "any scope" passes.
    rig.seal(Service::Notion, record(None, None, None));
    let notion = "https://api.notion.com/v1/search";
    assert!(rig.ask("native:notion", notion, None).is_ok());
    assert_eq!(
        refusal(rig.ask("native:notion", notion, Some("read_content"))),
        BearerRefusal::ScopeNotGranted
    );
}

// ------------------------------------------------------------------ native: refusals

#[test]
fn unknown_unusable_disabled_and_unconnected_connectors_are_told_apart() {
    let rig = rig();
    for unknown in [
        "github",
        "native:nope",
        "mcp:Bad_ID",
        "social:linkedin",
        "",
        "native:",
    ] {
        assert_eq!(
            refusal(rig.ask(unknown, GH, None)),
            BearerRefusal::UnknownConnector,
            "{unknown:?}"
        );
        assert_eq!(rig.ready(unknown), Err(BearerRefusal::UnknownConnector));
    }
    // Hugging Face is model-download auth, never an agent credential, connected or not.
    rig.seal(Service::HuggingFace, record(Some("read-repos"), None, None));
    assert_eq!(
        refusal(rig.ask("native:hf", "https://huggingface.co/api/models", None)),
        BearerRefusal::NotAgentUsable
    );
    assert_eq!(rig.ready("native:hf"), Err(BearerRefusal::NotAgentUsable));
    assert_eq!(
        refusal(rig.ask("native:github", GH, None)),
        BearerRefusal::NotConnected
    );
    assert_eq!(rig.ready("native:github"), Err(BearerRefusal::NotConnected));
    // A sealed record with a blank token is not a connection.
    rig.seal(
        Service::Notion,
        serde_json::json!({ "access_token": "", "connected_at": 1 }),
    );
    assert_eq!(rig.ready("native:notion"), Err(BearerRefusal::NotConnected));
    // The provider registry off (connections v2 off): nothing is issued, even from a sealed slot.
    let off = rig_with(false);
    off.seal(Service::GitHub, record(Some("repo"), None, None));
    assert_eq!(
        refusal(off.ask("native:github", GH, None)),
        BearerRefusal::Disabled
    );
    assert_eq!(off.ready("native:github"), Err(BearerRefusal::Disabled));
}

#[test]
fn a_malformed_caller_is_refused_and_never_echoed() {
    let rig = rig();
    rig.seal(Service::GitHub, record(Some("repo"), None, None));
    let audience = url::Url::parse(GH).unwrap();
    let long = "a".repeat(MAX_CALLER_LEN + 1);
    for caller in [
        "",
        "gw session",
        "gw:\nforged outcome=issued",
        long.as_str(),
        "gw:é",
    ] {
        let out = rig.with(None, true, |b| {
            b.bearer_for(
                "native:github",
                &Need {
                    audience: &audience,
                    scope: None,
                    caller,
                },
            )
        });
        assert_eq!(refusal(out), BearerRefusal::BadRequest, "{caller:?}");
    }
    for line in rig.audit_lines() {
        assert!(
            line.contains("caller=invalid outcome=bad_request"),
            "{line}"
        );
        assert!(!line.contains("forged"));
    }
    // A connector id that is not in one of the two forms is not echoed either.
    let _ = rig.ask("native:github\noutcome=issued", GH, None);
    assert!(rig
        .audit_lines()
        .last()
        .unwrap()
        .contains("connector=unknown "));
}

// ------------------------------------------------------------------ native: refresh

#[test]
fn an_expired_token_is_refreshed_once_through_the_relay() {
    let rig = rig();
    rig.seal(
        Service::GoogleSheets,
        record(Some("s"), Some(1), Some("FIXTURE-WP20-RT-OLD")),
    );
    assert_eq!(rig.ready("native:gsheets"), Ok(Readiness::RefreshDue));
    let relay = FakeRelay::answering(vec![Ok(
        r#"{"access_token":"FIXTURE-WP20-AT-NEW","expires_in":3600,"refresh_token":"FIXTURE-WP20-RT-NEW"}"#
            .to_string(),
    )]);
    let url = "https://sheets.googleapis.com/v4/spreadsheets/abc";
    let b = rig
        .ask_via(Some(&relay), "native:gsheets", url, Some("s"))
        .expect("refreshed");
    assert_eq!(b.token.as_str(), "FIXTURE-WP20-AT-NEW");
    assert!(b.refreshed);
    assert!(b.expires_at.is_some_and(|e| e > 1));
    assert_eq!(
        *relay.calls.lock().unwrap(),
        vec![("google".to_string(), RelayOp::Refresh)]
    );
    // The rotated refresh token replaced the old one; the scope and first connect time stay.
    let rec = rig.sealed(Service::GoogleSheets);
    assert_eq!(rec["refresh_token"], "FIXTURE-WP20-RT-NEW");
    assert_eq!(rec["scope"], "s");
    assert_eq!(rec["connected_at"], 1_700_000_000u64);
    assert_eq!(rig.ready("native:gsheets"), Ok(Readiness::Ready));
    // A valid token is returned again without another relay call.
    let again = rig
        .ask_via(Some(&relay), "native:gsheets", url, None)
        .expect("still valid");
    assert!(!again.refreshed);
    assert_eq!(relay.count(), 1);
    let lines = rig.audit_lines();
    assert!(lines[0].contains("outcome=issued refreshed=true"));
    assert!(lines[1].contains("outcome=issued refreshed=false"));
    assert!(lines.iter().all(|l| !l.contains(MARK)));
}

#[test]
fn an_expired_token_with_nothing_to_refresh_with_asks_for_a_reconnect_once() {
    let rig = rig();
    rig.seal(Service::GoogleCalendar, record(Some("s"), Some(1), None));
    assert_eq!(rig.ready("native:gcal"), Err(BearerRefusal::ReauthRequired));
    let url = "https://www.googleapis.com/calendar/v3/calendars/primary/events";
    for _ in 0..3 {
        assert_eq!(
            refusal(rig.ask("native:gcal", url, None)),
            BearerRefusal::ReauthRequired
        );
    }
    assert_eq!(
        *rig.notices.lock().unwrap(),
        vec![("native:gcal".to_string(), "expired".to_string())],
        "the member is told once per sealed record"
    );
}

#[test]
fn a_refresh_that_cannot_reach_the_relay_changes_nothing() {
    let rig = rig();
    let sealed = record(Some("s"), Some(1), Some("FIXTURE-WP20-RT-OLD"));
    rig.seal(Service::GoogleDrive, sealed.clone());
    let url = "https://www.googleapis.com/drive/v3/files";
    for (answer, want) in [
        (RelayError::Network, BearerRefusal::Network),
        (RelayError::RateLimited, BearerRefusal::RateLimited),
        (RelayError::NotSignedIn, BearerRefusal::NotSignedIn),
    ] {
        let relay = FakeRelay::answering(vec![Err(answer)]);
        assert_eq!(
            refusal(rig.ask_via(Some(&relay), "native:gdrive", url, None)),
            want
        );
        assert_eq!(relay.count(), 1, "one attempt per call, never a loop");
        assert_eq!(rig.sealed(Service::GoogleDrive), sealed);
    }
    // No relay session at all (signed out of Citrate).
    assert_eq!(
        refusal(rig.ask("native:gdrive", url, None)),
        BearerRefusal::NotSignedIn
    );
    assert!(BearerRefusal::Network.retryable());
    assert!(BearerRefusal::RateLimited.retryable());
    assert!(!BearerRefusal::NotSignedIn.retryable());
    assert!(rig.notices.lock().unwrap().is_empty());
}

#[test]
fn a_refused_refresh_token_is_forgotten_and_the_member_asked_once() {
    let rig = rig();
    rig.seal(
        Service::GoogleDrive,
        record(Some("s"), Some(1), Some("FIXTURE-WP20-RT-DEAD")),
    );
    let url = "https://www.googleapis.com/drive/v3/files";
    let relay = FakeRelay::answering(vec![Err(RelayError::Rejected(400))]);
    assert_eq!(
        refusal(rig.ask_via(Some(&relay), "native:gdrive", url, None)),
        BearerRefusal::ReauthRequired
    );
    assert!(rig.sealed(Service::GoogleDrive)["refresh_token"].is_null());
    // Later calls never send it again (the scripted relay would panic on a second call).
    assert_eq!(
        refusal(rig.ask_via(Some(&relay), "native:gdrive", url, None)),
        BearerRefusal::ReauthRequired
    );
    assert_eq!(relay.count(), 1);
    assert_eq!(rig.notices.lock().unwrap().len(), 1);
    assert_eq!(
        rig.ready("native:gdrive"),
        Err(BearerRefusal::ReauthRequired)
    );
}

// ------------------------------------------------------------------ native: 401 and revoke

#[test]
fn an_upstream_401_marks_the_token_so_it_is_not_sent_again() {
    // A token with no stated expiry and no refresh token (a GitHub OAuth App token): once the
    // provider refuses it, the connector asks for a reconnect.
    let rig = rig();
    rig.seal(Service::GitHub, record(Some("repo"), None, None));
    assert!(rig.ask("native:github", GH, None).is_ok());
    rig.with(None, true, |b| b.on_unauthorized("native:github", None));
    assert_eq!(
        refusal(rig.ask("native:github", GH, None)),
        BearerRefusal::ReauthRequired
    );
    assert_eq!(
        rig.ready("native:github"),
        Err(BearerRefusal::ReauthRequired)
    );

    // With a refresh token sealed, the next use refreshes once.
    rig.seal(
        Service::GoogleDrive,
        record(Some("s"), Some(FAR), Some("FIXTURE-WP20-RT")),
    );
    rig.with(None, true, |b| {
        b.on_unauthorized(
            "native:gdrive",
            Some(r#"Bearer realm="https://accounts.google.com/", error="invalid_token""#),
        );
    });
    assert_eq!(rig.ready("native:gdrive"), Ok(Readiness::RefreshDue));
    let relay = FakeRelay::answering(vec![Ok(
        r#"{"access_token":"FIXTURE-WP20-AT-NEW","expires_in":3600}"#.to_string(),
    )]);
    let b = rig
        .ask_via(
            Some(&relay),
            "native:gdrive",
            "https://www.googleapis.com/drive/v3/files",
            None,
        )
        .expect("refreshed after the 401");
    assert_eq!(b.token.as_str(), "FIXTURE-WP20-AT-NEW");
    assert!(b.refreshed);
}

#[test]
fn a_401_that_asks_for_more_scope_leaves_the_token_alone() {
    let rig = rig();
    rig.seal(Service::GitHub, record(Some("repo"), None, None));
    rig.with(None, true, |b| {
        b.on_unauthorized(
            "native:github",
            Some(r#"Bearer error="insufficient_scope", scope="admin:org""#),
        );
        // An id that names nothing, and one that is never agent-usable, are ignored.
        b.on_unauthorized("native:nope", None);
        b.on_unauthorized("native:hf", None);
    });
    assert!(rig.ask("native:github", GH, None).is_ok());
}

#[test]
fn after_a_disconnect_the_connector_answers_not_connected() {
    let rig = rig();
    rig.seal(Service::Notion, record(None, None, None));
    let url = "https://api.notion.com/v1/search";
    assert!(rig.ask("native:notion", url, None).is_ok());
    rig.conns
        .disconnect_with(Service::Notion, &rig.vault, None)
        .expect("cleared");
    assert_eq!(
        refusal(rig.ask("native:notion", url, None)),
        BearerRefusal::NotConnected
    );
    assert_eq!(rig.ready("native:notion"), Err(BearerRefusal::NotConnected));
}

// ------------------------------------------------------------------ remote MCP

const LINEAR: &str = "https://mcp.linear.app/mcp";

fn mcp_record(expires_at: Option<u64>, scope: Option<&str>, missing: &[&str]) -> TokenRecord {
    TokenRecord {
        v: RECORD_V,
        connector_id: "linear".to_string(),
        resource: LINEAR.to_string(),
        issuer: "https://mcp.linear.app".to_string(),
        token_endpoint: "https://mcp.linear.app/token".to_string(),
        revocation_endpoint: None,
        client: ClientRef {
            kind: "cimd".to_string(),
            client_id: "https://citrate.ai/oauth/client/citrate-core.json".to_string(),
            provider: None,
            redirect_uri: "http://127.0.0.1:8975/oauth/callback".to_string(),
        },
        access_token: SecretString::new("FIXTURE-WP20-MCP-AT".to_string()),
        refresh_token: None,
        scope: scope.map(str::to_string),
        expires_at,
        connected_at: 1_700_000_000,
        needs_refresh: false,
        missing_scopes: missing.iter().map(|s| (*s).to_string()).collect(),
    }
}

#[test]
fn a_remote_connector_answers_only_for_its_sealed_resource() {
    let rig = rig();
    store::write(
        &rig.vault,
        &mcp_record(Some(FAR), Some("read write"), &["admin"]),
    )
    .unwrap();
    let b = rig
        .ask(
            "mcp:linear",
            "https://mcp.linear.app/mcp/readonly",
            Some("read"),
        )
        .expect("issued");
    assert_eq!(b.token.as_str(), "FIXTURE-WP20-MCP-AT");
    assert_eq!(b.expires_at, Some(FAR));
    assert!(!b.refreshed);
    assert_eq!(rig.ready("mcp:linear"), Ok(Readiness::Ready));
    for bad in [
        "https://mcp.linear.app/other",
        "https://mcp.linear.app.evil.example/mcp",
        "https://mcp.notion.com/mcp",
    ] {
        assert_eq!(
            refusal(rig.ask("mcp:linear", bad, None)),
            BearerRefusal::AudienceMismatch,
            "{bad}"
        );
    }
    // A scope the server did not grant, and one that was never asked for.
    for scope in ["admin", "delete"] {
        assert_eq!(
            refusal(rig.ask("mcp:linear", LINEAR, Some(scope))),
            BearerRefusal::ScopeNotGranted
        );
    }
    assert_eq!(
        refusal(rig.ask("mcp:slack", "https://mcp.slack.com/", None)),
        BearerRefusal::NotConnected
    );
    assert!(rig.audit_lines().iter().all(|l| !l.contains(MARK)));
}

#[test]
fn remote_connectors_are_disabled_while_remote_sign_in_is_off() {
    let rig = rig();
    store::write(&rig.vault, &mcp_record(Some(FAR), None, &[])).unwrap();
    let audience = url::Url::parse(LINEAR).unwrap();
    let need = Need {
        audience: &audience,
        scope: None,
        caller: "gw:s",
    };
    rig.with(None, false, |b| {
        assert_eq!(
            refusal(b.bearer_for("mcp:linear", &need)),
            BearerRefusal::Disabled
        );
        assert_eq!(b.ready("mcp:linear"), Err(BearerRefusal::Disabled));
    });
}

#[test]
fn an_expired_remote_token_with_no_refresh_token_asks_for_a_reconnect() {
    let rig = rig();
    store::write(&rig.vault, &mcp_record(Some(1), None, &[])).unwrap();
    assert_eq!(rig.ready("mcp:linear"), Err(BearerRefusal::ReauthRequired));
    assert_eq!(
        refusal(rig.ask("mcp:linear", LINEAR, None)),
        BearerRefusal::ReauthRequired
    );
    assert_eq!(rig.notices.lock().unwrap().len(), 1);
    // A revoke clears the slot whatever the server says; after it: not connected.
    rig.mcp.revoke(&rig.vault, None, "linear").expect("revoked");
    assert_eq!(
        refusal(rig.ask("mcp:linear", LINEAR, None)),
        BearerRefusal::NotConnected
    );
}

// ------------------------------------------------------------------ the contract itself

#[test]
fn every_refusal_has_one_stable_word_and_a_plain_sentence() {
    let mut codes: Vec<&str> = ALL_REFUSALS.iter().map(|r| r.code()).collect();
    codes.sort_unstable();
    codes.dedup();
    assert_eq!(codes.len(), ALL_REFUSALS.len(), "codes are unique");
    for r in ALL_REFUSALS {
        let code = r.code();
        assert!(
            code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'),
            "{code}"
        );
        assert_ne!(code, "issued");
        let msg = r.member_message();
        assert!(msg.ends_with('.'), "{msg}");
        assert!(
            !msg.contains('\u{2014}') && !msg.contains('\u{2013}'),
            "{msg}"
        );
        assert_eq!(r.to_string(), msg);
    }
}

#[test]
fn the_audience_table_is_https_and_covers_every_service() {
    for service in ALL_SERVICES {
        for base in native_audiences(service) {
            let u = url::Url::parse(base).expect("an audience parses");
            assert_eq!(u.scheme(), "https");
            assert!(u.query().is_none() && u.fragment().is_none());
        }
    }
    assert!(native_audiences(Service::HuggingFace).is_empty());
}

#[test]
fn the_seam_is_never_a_command_and_a_bearer_is_never_serialized_or_cloned() {
    let src = include_str!("bearer.rs");
    for line in src.lines() {
        let t = line.trim_start();
        assert!(!t.starts_with("#[tauri::command"), "{line}");
        if t.starts_with("#[derive(") {
            assert!(!t.contains("Serialize"), "{line}");
        }
    }
    // `Bearer` carries no derive at all: its only trait impl is the redacting `Debug`.
    let at = src.find("pub(crate) struct Bearer {").expect("the struct");
    let doc = src[..at]
        .rfind("/// A bearer for one upstream request.")
        .expect("its doc comment");
    assert!(!src[doc..at].contains("#[derive"));
}

#[test]
fn readiness_and_issue_never_touch_the_network_for_a_valid_token() {
    // `NoProvider`, `NoMcpNet` and a relay with an empty script all panic when used.
    let rig = rig();
    let relay = FakeRelay::default();
    rig.seal(Service::GitHub, record(Some("repo"), None, None));
    rig.seal(
        Service::GoogleDrive,
        record(Some("s"), Some(1), Some("FIXTURE-WP20-RT")),
    );
    store::write(&rig.vault, &mcp_record(Some(FAR), None, &[])).unwrap();
    assert!(rig.ask_via(Some(&relay), "native:github", GH, None).is_ok());
    assert!(rig
        .ask_via(Some(&relay), "mcp:linear", LINEAR, None)
        .is_ok());
    // `ready` on a connector whose refresh is due reports it and sends nothing.
    assert_eq!(rig.ready("native:gdrive"), Ok(Readiness::RefreshDue));
    assert_eq!(relay.count(), 0);
}
