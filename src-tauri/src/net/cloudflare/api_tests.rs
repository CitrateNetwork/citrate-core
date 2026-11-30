//! L7-WP13 RED tests (lanes/L7_NETWORKING.md, `net/cloudflare/api_tests.rs`): the token never
//! leaves the Authorization header, every call goes to the pinned API base, the permissions are
//! the listed minimum, and a token Cloudflare refuses is "not configured" after one call.

use std::sync::Mutex;

use serde_json::json;

use super::api::{
    api_url, CfApiToken, CfClient, CfError, CfReply, CfTransport, LiveCf, API_HOST, MAX_BODY,
    MAX_ROWS, TIMEOUT, TOKEN_PERMISSIONS,
};
use super::{ApiRequest, Method, API_BASE};
use crate::secret::SecretString;

const TOKEN: &str = "Zk3vQ9tLwX2mN8bR4cY7hJ1pD6sF0gA5eK2uT9iO";
const ACCOUNT: &str = "023e105f4ecef8ad9ca31a8372d0c353";
const ZONE: &str = "372e67954025e0ba6aaa6d586b9e0b59";

fn token() -> CfApiToken {
    CfApiToken::parse(SecretString::new(TOKEN.to_string())).expect("a well-formed token")
}

/// One recorded call: method, URL, Authorization value, body.
type Call = (Method, String, String, Option<String>);

/// A scripted Cloudflare: answers in order, records every call.
struct Scripted {
    answers: Mutex<Vec<(u16, serde_json::Value)>>,
    calls: Mutex<Vec<Call>>,
}

impl Scripted {
    fn new(answers: Vec<(u16, serde_json::Value)>) -> Self {
        Scripted {
            answers: Mutex::new(answers.into_iter().rev().collect()),
            calls: Mutex::new(Vec::new()),
        }
    }
    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }
}

impl CfTransport for Scripted {
    fn send(
        &self,
        method: Method,
        url: &url::Url,
        authorization: &str,
        body: Option<&str>,
    ) -> Result<CfReply, CfError> {
        self.calls.lock().unwrap().push((
            method,
            url.to_string(),
            authorization.to_string(),
            body.map(str::to_string),
        ));
        let (status, v) = self.answers.lock().unwrap().pop().ok_or(CfError::Network)?;
        Ok(CfReply {
            status,
            body: zeroize::Zeroizing::new(v.to_string()),
        })
    }
}

fn ok(result: serde_json::Value) -> (u16, serde_json::Value) {
    (
        200,
        json!({"success": true, "errors": [], "messages": [], "result": result}),
    )
}

fn verify_active() -> (u16, serde_json::Value) {
    ok(json!({"id": "f267e341f3dd4697bd3b9f71dd96247f", "status": "active"}))
}

#[test]
fn token_never_in_argv_env_logs_or_ui() {
    let t = token();
    assert!(!format!("{t:?}").contains(TOKEN), "Debug of the token");
    let cf = Scripted::new(vec![
        verify_active(),
        ok(json!([{"id": ACCOUNT, "name": "Member account"}])),
        ok(json!([{"id": ZONE, "name": "example.org", "account": {"id": ACCOUNT}}])),
    ]);
    let client = CfClient::new(&cf, &t);
    assert!(
        !format!("{client:?}").contains(TOKEN),
        "Debug of the client"
    );
    let status = client.status().expect("connected");
    // The UI gets the status: it names accounts and zones and never the token.
    let ui = serde_json::to_string(&status).unwrap();
    assert!(!ui.contains(TOKEN), "status JSON: {ui}");
    assert!(ui.contains("example.org") && ui.contains("Member account"));
    // The token goes only into the Authorization header, never into a URL or a body.
    for (_, url, auth, body) in cf.calls() {
        assert_eq!(auth, format!("Bearer {TOKEN}"));
        assert!(!url.contains(TOKEN));
        assert!(body.is_none_or(|b| !b.contains(TOKEN)));
    }
    // A refusal carries no token either.
    let bad = CfApiToken::parse(SecretString::new(format!("{TOKEN}\r\nX-Evil: 1")));
    assert_eq!(bad.unwrap_err(), CfError::BadToken);
    let e = format!("{:?}", CfError::BadToken);
    assert!(!e.contains(TOKEN));
    // No process is spawned and nothing is put in the environment: the client is in-process HTTP.
    let src = include_str!("api.rs");
    for needle in ["Command::new", "set_var", "std::env::"] {
        assert!(!src.contains(needle), "api.rs must not use {needle}");
    }
}

#[test]
fn a_token_with_any_other_character_is_refused() {
    for raw in [
        String::new(),
        "short".to_string(),
        format!(" {TOKEN}"),
        format!("{TOKEN}\n"),
        format!("{TOKEN}=="),
        "a".repeat(200),
    ] {
        assert_eq!(
            CfApiToken::parse(SecretString::new(raw)).unwrap_err(),
            CfError::BadToken
        );
    }
}

#[test]
fn scopes_requested_are_the_listed_minimum() {
    let names: Vec<&str> = TOKEN_PERMISSIONS.iter().map(|(n, _)| *n).collect();
    assert_eq!(
        names,
        [
            "Zone / Zone / Read",
            "Zone / DNS / Edit",
            "Account / Cloudflare Pages / Edit",
            "Account / Workers Scripts / Edit",
            "Account / Cloudflare Tunnel / Edit",
            "Account / Access: Apps and Policies / Edit",
        ]
    );
    for (name, why) in TOKEN_PERMISSIONS {
        assert!(
            !name.starts_with("User /"),
            "no user-level permission: {name}"
        );
        for broad in [
            "API Tokens",
            "Memberships",
            "Billing",
            "Account Settings",
            "All ",
        ] {
            assert!(!name.contains(broad), "{name}");
        }
        assert!(
            why.starts_with("WP1"),
            "each permission names the WP that needs it: {why}"
        );
    }
}

#[test]
fn verify_failure_is_not_configured_not_an_error_loop() {
    // HTTP 401 / 403.
    for status in [401u16, 403] {
        let cf = Scripted::new(vec![(status, json!({"success": false}))]);
        let t = token();
        assert_eq!(
            CfClient::new(&cf, &t).status().unwrap_err(),
            CfError::NotConfigured
        );
        assert_eq!(cf.calls().len(), 1, "one call, no retry");
    }
    // A v4 refusal for the token itself (1000 invalid token).
    let cf = Scripted::new(vec![(
        400,
        json!({"success": false, "errors": [{"code": 1000, "message": "Invalid API Token"}]}),
    )]);
    let t = token();
    assert_eq!(
        CfClient::new(&cf, &t).status().unwrap_err(),
        CfError::NotConfigured
    );
    assert_eq!(cf.calls().len(), 1);
    // A disabled or expired token.
    for state in ["disabled", "expired"] {
        let cf = Scripted::new(vec![ok(json!({"id": "x", "status": state}))]);
        let t = token();
        assert_eq!(
            CfClient::new(&cf, &t).status().unwrap_err(),
            CfError::NotConfigured
        );
        assert_eq!(
            cf.calls().len(),
            1,
            "accounts and zones are not read after a refusal"
        );
    }
}

#[test]
fn api_base_is_pinned_to_api_cloudflare_com() {
    assert_eq!(API_BASE, "https://api.cloudflare.com/client/v4");
    assert_eq!(API_HOST, "api.cloudflare.com");
    let u = api_url("/zones?status=active").unwrap();
    assert_eq!(u.host_str(), Some(API_HOST));
    assert!(u.as_str().starts_with(API_BASE));
    for bad in [
        "zones",
        "//evil.example/x",
        "/../../evil",
        "/zones/../user",
        "@evil.example/",
        "/x@evil.example",
        "/zones#frag",
        "/zones\\..\\x",
        "/zones /x",
        "/zones\n",
    ] {
        assert_eq!(api_url(bad).unwrap_err(), CfError::BadPath, "{bad:?}");
    }
    // A planned call with a bad path is refused before anything is sent.
    let cf = Scripted::new(vec![]);
    let t = token();
    let req = ApiRequest {
        method: Method::Get,
        path: "//evil.example/".into(),
        body: None,
    };
    assert_eq!(
        CfClient::new(&cf, &t).send(&req).unwrap_err(),
        CfError::BadPath
    );
    assert!(cf.calls().is_empty());
}

#[test]
fn connect_reads_the_accounts_and_zones_the_token_can_manage() {
    let cf = Scripted::new(vec![
        verify_active(),
        ok(json!([
            {"id": ACCOUNT, "name": "Member\u{7} account"},
            {"id": "not-an-id", "name": "dropped"}
        ])),
        ok(json!([
            {"id": ZONE, "name": "example.org", "account": {"id": ACCOUNT}},
            {"id": ZONE, "name": "Bad Name.org", "account": {"id": ACCOUNT}},
            {"id": "x", "name": "example.net", "account": {"id": ACCOUNT}}
        ])),
    ]);
    let t = token();
    let s = CfClient::new(&cf, &t).status().unwrap();
    assert!(s.connected);
    assert_eq!(s.accounts.len(), 1);
    assert_eq!(
        s.accounts[0].name, "Member account",
        "control characters dropped"
    );
    assert_eq!(s.zones.len(), 1);
    assert_eq!(s.zones[0].connected().name, "example.org");
    let calls = cf.calls();
    assert_eq!(calls.len(), 3);
    assert!(calls.iter().all(|(m, _, _, _)| *m == Method::Get));
    assert_eq!(calls[0].1, format!("{API_BASE}/user/tokens/verify"));
    assert_eq!(
        calls[1].1,
        format!("{API_BASE}/accounts?per_page={MAX_ROWS}")
    );
    assert_eq!(
        calls[2].1,
        format!("{API_BASE}/zones?status=active&per_page={MAX_ROWS}")
    );
}

#[test]
fn a_list_answer_is_read_up_to_one_page() {
    let many: Vec<serde_json::Value> = (0..MAX_ROWS + 20)
        .map(|_| json!({"id": ACCOUNT, "name": "a"}))
        .collect();
    let cf = Scripted::new(vec![ok(json!(many))]);
    let t = token();
    assert_eq!(CfClient::new(&cf, &t).accounts().unwrap().len(), MAX_ROWS);
}

#[test]
fn a_planned_call_sends_its_json_body_and_returns_the_answer() {
    let cf = Scripted::new(vec![ok(json!({"id": "rec"}))]);
    let t = token();
    let req = ApiRequest {
        method: Method::Post,
        path: format!("/zones/{ZONE}/dns_records"),
        body: Some(json!({"type": "CNAME"})),
    };
    let v = CfClient::new(&cf, &t).send(&req).unwrap();
    assert_eq!(v["result"]["id"], "rec");
    let calls = cf.calls();
    assert_eq!(calls[0].0, Method::Post);
    assert_eq!(calls[0].3.as_deref(), Some(r#"{"type":"CNAME"}"#));
    // A body that is not JSON is malformed, not a panic.
    let cf_raw = RawBody(Mutex::new(Some("<html>".into())));
    assert!(matches!(
        CfClient::new(&cf_raw, &t).send(&req).unwrap_err(),
        CfError::Malformed(_)
    ));
}

/// Answers once with a raw (non-JSON) body.
struct RawBody(Mutex<Option<String>>);

impl CfTransport for RawBody {
    fn send(&self, _: Method, _: &url::Url, _: &str, _: Option<&str>) -> Result<CfReply, CfError> {
        let b = self.0.lock().unwrap().take().ok_or(CfError::Network)?;
        Ok(CfReply {
            status: 200,
            body: zeroize::Zeroizing::new(b),
        })
    }
}

#[test]
fn the_live_transport_is_bounded_and_refuses_any_other_host_before_connecting() {
    assert_eq!(MAX_BODY, 256 * 1024);
    assert!(TIMEOUT <= std::time::Duration::from_secs(15));
    // No network: the host check runs before any connection is made.
    for other in [
        "https://example.com/client/v4/zones",
        "http://api.cloudflare.com/client/v4/zones",
    ] {
        let url = url::Url::parse(other).unwrap();
        assert_eq!(
            LiveCf.send(Method::Get, &url, "Bearer x", None).err(),
            Some(CfError::BadPath),
            "{other}"
        );
    }
}
