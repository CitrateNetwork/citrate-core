// 0.6.0 L6-WP05: OAuth client v2 tests (lanes/L6 WP05 RED list, plus the lead's additions:
// long tokens, OAuth state, declined consent, refresh, revoke, and no credential in an IPC
// payload or a log line). The provider and the relay are test seams (Rule 1: a TEST seam, never
// a live socket presented as real); the vault runs headless over an in-memory keyring; the
// listener tests use a real loopback socket on an OS-assigned port.
//
// L6-WP05 stack, part 1: the compiled provider registry and the relay client only. The connect
// flow, refresh and revoke tests arrive with the code that uses them.

use super::relay::{self, RelayOp};
use super::*;

// ---------------------------------------------------------------------------
// 05a: registry, dev file, relay exchange
// ---------------------------------------------------------------------------

#[test]
fn release_build_ignores_dev_file() {
    // The registry and the relay client never read a file or the dev-file variable.
    for (name, file) in [
        ("providers.rs", include_str!("providers.rs")),
        ("relay.rs", include_str!("relay.rs")),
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
fn not_configured_reason_names_the_missing_registration() {
    for (id, provider, name) in [
        ("notion", "notion", "Notion"),
        ("gdrive", "google", "Google"),
        ("gsheets", "google", "Google"),
        ("gcal", "google", "Google"),
        ("hf", "huggingface", "Hugging Face"),
    ] {
        let s = provider_setup(id).expect(id);
        assert_eq!(s.provider, provider);
        assert!(!s.configured, "{id}");
        assert_eq!(s.client_id, None, "{id}");
        let reason = s.reason.expect("a reason");
        assert!(reason.contains(name), "{id}: {reason}");
        assert!(reason.contains("CONNECTIONS_RUNBOOK"), "{id}: {reason}");
        assert!(!reason.contains('\u{2014}'), "no em-dash: {reason}");
    }
    assert!(provider_setup("github").and_then(|s| s.reason).is_none());
    assert!(provider_setup("slack").is_none());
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

// ---------------------------------------------------------------------------
// 05a review: the session rule of the relay client (refresh once, retry once)
// ---------------------------------------------------------------------------

use crate::connections::ConnError;
use crate::oidc::AuthError;
use relay::{RelayError, RelaySession, SessionGate};
use std::collections::{BTreeSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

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
fn connections_v2_ships_off() {
    // Turning the flag on takes a deliberate edit here, after a recorded release-build connect.
    assert!(!std::hint::black_box(CONNECTIONS_V2));
}
