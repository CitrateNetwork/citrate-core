// Telemetry WP-T.3 — scrub tests, against fixtures with PLANTED secrets. Pure, no network.
use super::*;

#[test]
fn scrub_replaces_home_with_tilde() {
    let out = scrub("reading /Users/alice/Library/Application Support/ai.citrate.core/x", "/Users/alice");
    assert!(out.contains("~/Library/Application Support/ai.citrate.core/x"), "got: {out}");
    assert!(!out.contains("/Users/alice"), "home path leaked: {out}");
}

#[test]
fn scrub_redacts_0x_addresses_and_hashes() {
    let addr = "0x2655d9fbbe599e75ff6e53790f99ebc9a20c93bf"; // 40 hex
    let hash = "0x98e0d72f1c3b4a5e6d7f8091a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f90123"; // 64 hex
    let out = scrub(&format!("from {addr} tx {hash} done"), "");
    assert!(!out.contains("2655d9fb"), "address leaked: {out}");
    assert!(!out.contains("98e0d72f"), "hash leaked: {out}");
    assert!(out.contains("0x<redacted>"), "expected redaction marker: {out}");
    // A short 0x value (not an address) is left alone.
    assert_eq!(scrub("gas 0x4331ed1f", ""), "gas 0x4331ed1f");
}

#[test]
fn scrub_redacts_emails() {
    let out = scrub("member mbell@protonmail.com hit an error", "");
    assert!(!out.contains("mbell@protonmail.com"), "email leaked: {out}");
    assert!(out.contains("<redacted>"), "got: {out}");
    // surrounding words are preserved
    assert!(out.contains("member") && out.contains("hit an error"), "over-scrubbed: {out}");
}

#[test]
fn scrub_redacts_bearer_and_secret_tokens() {
    let out = scrub("auth Bearer eyJhbGciOiJIUzI1NiJ9.payload.sig and key sk-live_ABCDEF123456", "");
    assert!(!out.contains("eyJhbGciOiJIUzI1NiJ9"), "JWT leaked: {out}");
    assert!(!out.contains("sk-live_ABCDEF123456"), "secret key leaked: {out}");
    assert!(out.contains("<redacted>"));
}

#[test]
fn scrub_is_idempotent_and_keeps_benign_text() {
    let benign = "node started at height 12345, 4 peers, epoch 176";
    assert_eq!(scrub(benign, "/Users/x"), benign, "benign text must pass through unchanged");
    let once = scrub("0x2655d9fbbe599e75ff6e53790f99ebc9a20c93bf @ /Users/x", "/Users/x");
    assert_eq!(scrub(&once, "/Users/x"), once, "scrub is idempotent");
}

#[test]
fn build_bundle_scrubs_every_field_and_keeps_the_id() {
    let b = build_bundle(
        "rpt_deadbeef".into(),
        "0.2.7",
        "macos",
        "panic at ~/x: boom 0x2655d9fbbe599e75ff6e53790f99ebc9a20c93bf",
        "crash from mbell@protonmail.com",
        &["render error at /Users/alice/app".to_string()],
        "/Users/alice",
    );
    assert_eq!(b.report_id, "rpt_deadbeef");
    assert_eq!(b.app_version, "0.2.7");
    assert!(b.crash_tail.contains("0x<redacted>"), "crash not scrubbed: {}", b.crash_tail);
    assert!(!b.node_log_tail.contains("mbell@protonmail.com"), "email leaked in node tail");
    assert!(b.ui_errors[0].contains("~/app"), "home not scrubbed in ui error: {}", b.ui_errors[0]);
}

/// PBA-L7b-014: `telemetry_send` re-scrubs in Rust — a bundle the webview tampered with (PII
/// re-inserted after review) is scrubbed again, and a non-bundle payload is refused outright.
#[test]
fn pba_l7b_014_send_path_rescrubs_and_rejects_foreign_json() {
    // Assembled at runtime so the fixture is not a secret-scanner hit (it is a fake token).
    let fake_tok = ["sk", "_live_", "abcdefghijklmnop"].concat();
    let tampered = serde_json::json!({
        "reportId": "rpt_0123456789abcdef01234567",
        "appVersion": "0.2.9",
        "os": "macos",
        "crashTail": "panic at /Users/alice/x.rs from alice@example.com key 0x4a86659BDab24dc444C72fbbaD4cd83491820E40",
        "nodeLogTail": "",
        "uiErrors": [format!("Bearer {fake_tok}")]
    })
    .to_string();
    let out = rescrub_bundle_json(&tampered, "/Users/alice").expect("a bundle-shaped payload is accepted");
    assert!(!out.contains("/Users/alice"), "{out}");
    assert!(!out.contains("alice@example.com"), "{out}");
    assert!(!out.contains("4a86659BDab24dc444C72fbbaD4cd83491820E40"), "{out}");
    assert!(!out.contains(&fake_tok), "{out}");
    // Anything that is not exactly the reviewed bundle shape is refused (no verbatim egress).
    for bad in [
        r#"{"anything":"else"}"#.to_string(),
        "not json".to_string(),
        serde_json::json!({"reportId":"rpt_00","appVersion":"","os":"","crashTail":"","nodeLogTail":"","uiErrors":[],"extra":"smuggled"}).to_string(),
        serde_json::json!({"reportId":"member-wallet-0xabc","appVersion":"","os":"","crashTail":"","nodeLogTail":"","uiErrors":[]}).to_string(),
        "x".repeat(300 * 1024),
    ] {
        assert!(rescrub_bundle_json(&bad, "/Users/alice").is_err(), "must refuse: {}", &bad[..bad.len().min(80)]);
    }
    // An honest, already-scrubbed bundle round-trips unchanged (scrub is idempotent).
    let honest = build_bundle("rpt_ab".into(), "0.2.9", "macos", "ok", "", &[], "/Users/alice");
    let j = serde_json::to_string(&honest).unwrap();
    assert_eq!(rescrub_bundle_json(&j, "/Users/alice").unwrap(), j);
}

/// PBA-L7b-014 wiring: the one egress command re-scrubs before it posts, and posts only the
/// re-scrubbed value (never the raw webview string).
#[test]
fn pba_l7b_014_telemetry_send_posts_only_the_rescrubbed_bundle() {
    let src = include_str!("telemetry.rs");
    let start = src.find("pub async fn telemetry_send(").expect("command exists");
    let body = &src[start..];
    let body = &body[..body.find("\n}\n").unwrap_or(body.len())];
    let rescrub = body.find("rescrub_bundle_json(&bundle_json").expect("send must re-scrub");
    // HUP-S10.5 moved the POST into `post_report` (so the offline probe can drive it); the
    // command must hand it only the re-scrubbed value, to the pinned URL.
    let post = body
        .find("post_report(TELEMETRY_INGEST_URL, &clean)")
        .expect("send must post the re-scrubbed value to the pinned URL");
    assert!(rescrub < post);
    assert!(
        !body.contains("post_report(TELEMETRY_INGEST_URL, &bundle_json"),
        "never post the raw webview JSON"
    );
    assert!(!body.contains(".send(&bundle_json)"), "never post the raw webview JSON");
    // `post_report` sends exactly the string it is given and nothing else.
    let pstart = src.find("pub(crate) fn post_report(").expect("post_report exists");
    let pbody = &src[pstart..];
    let pbody = &pbody[..pbody.find("\n}\n").unwrap_or(pbody.len())];
    assert!(pbody.contains(".send(clean)"), "post_report must send its argument verbatim");
}

/// Mutation hardening (cargo-mutants on rescrub_bundle_json): exact size bound and a strict
/// `rpt_<1..=64 hex>` report id.
#[test]
fn pba_l7b_014_rescrub_bounds_are_exact() {
    let make = |id: &str, pad: usize| {
        serde_json::json!({
            "reportId": id, "appVersion": "0.2.9", "os": "macos",
            "crashTail": "x".repeat(pad), "nodeLogTail": "", "uiErrors": []
        })
        .to_string()
    };
    let base = make("rpt_ab", 0).len();
    let exact = make("rpt_ab", MAX_BUNDLE_BYTES - base);
    assert_eq!(exact.len(), MAX_BUNDLE_BYTES);
    assert!(rescrub_bundle_json(&exact, "/Users/a").is_ok(), "exactly at the cap is accepted");
    let over = make("rpt_ab", MAX_BUNDLE_BYTES - base + 1);
    assert!(rescrub_bundle_json(&over, "/Users/a").is_err(), "one byte over is refused");
    let big = make("rpt_ab", MAX_BUNDLE_BYTES);
    assert!(rescrub_bundle_json(&big, "/Users/a").is_err());
    for bad_id in ["rpt_", "rpt_zz", "rpt_0g", "xpt_ab"] {
        assert!(rescrub_bundle_json(&make(bad_id, 0), "/Users/a").is_err(), "{bad_id}");
    }
    let long = format!("rpt_{}", "a".repeat(65));
    assert!(rescrub_bundle_json(&make(&long, 0), "/Users/a").is_err());
    let max = format!("rpt_{}", "a".repeat(64));
    assert!(rescrub_bundle_json(&make(&max, 0), "/Users/a").is_ok());
}

/// 0.5.2 Join — the funnel field. Only allowlisted step ids survive, once each, in path order:
/// a step id is the whole event (no invite code, group, address, email or time rides along).
#[test]
fn join_steps_are_allowlisted_deduped_and_in_path_order() {
    let b = build_bundle("rpt_ab".into(), "0.5.2", "macos", "", "", &[], "/Users/a").with_join_steps(&[
        "wallet".to_string(),
        "sign_in".to_string(),
        "wallet".to_string(),
        "citrate://join/AB12CD".to_string(),
        "0x2655d9fbbe599e75ff6e53790f99ebc9a20c93bf".to_string(),
        "me@example.com".to_string(),
    ]);
    assert_eq!(b.join_steps, vec!["sign_in".to_string(), "wallet".to_string()]);
    assert_eq!(JOIN_STEPS.len(), 11);
    let plain = build_bundle("rpt_ab".into(), "0.5.2", "macos", "", "", &[], "/Users/a");
    assert!(plain.join_steps.is_empty(), "no steps unless the caller passes them");
}

/// 0.5.2 Join — the send path re-validates the funnel field too: an unknown or repeated step id
/// is refused (never forwarded), an honest one round-trips, and a pre-funnel bundle still parses.
#[test]
fn rescrub_refuses_foreign_join_steps() {
    let make = |steps: serde_json::Value| {
        serde_json::json!({
            "reportId": "rpt_ab", "appVersion": "0.5.2", "os": "macos",
            "crashTail": "", "nodeLogTail": "", "uiErrors": [], "joinSteps": steps
        })
        .to_string()
    };
    for bad in [
        serde_json::json!(["sign_in", "group:42"]),
        serde_json::json!(["AB12CD"]),
        serde_json::json!(["kyc", "kyc"]),
        serde_json::json!([{"step": "kyc", "at": 1}]),
    ] {
        assert!(rescrub_bundle_json(&make(bad.clone()), "/Users/a").is_err(), "must refuse {bad}");
    }
    let ok = make(serde_json::json!(["arrive", "open_app", "join_group"]));
    let back: serde_json::Value =
        serde_json::from_str(&rescrub_bundle_json(&ok, "/Users/a").unwrap()).unwrap();
    assert_eq!(back, serde_json::from_str::<serde_json::Value>(&ok).unwrap());
    let legacy = serde_json::json!({
        "reportId": "rpt_ab", "appVersion": "0.5.1", "os": "macos",
        "crashTail": "", "nodeLogTail": "", "uiErrors": []
    })
    .to_string();
    let out = rescrub_bundle_json(&legacy, "/Users/a").expect("a pre-funnel bundle still parses");
    assert!(out.contains("\"joinSteps\":[]"), "{out}");
}

/// 0.5.2 Join — the disclosure lists the same step ids the Rust allowlist accepts.
#[test]
fn join_steps_match_the_consent_disclosure() {
    let t: serde_json::Value =
        serde_json::from_str(include_str!("../../src/privacy/telemetry-fields.json")).expect("parses");
    let listed: Vec<String> = t["joinSteps"]
        .as_array()
        .expect("joinSteps listed")
        .iter()
        .map(|s| s.as_str().expect("str").to_string())
        .collect();
    let rust: Vec<String> = JOIN_STEPS.iter().map(|s| s.to_string()).collect();
    assert_eq!(listed, rust);
}

// L0-WP01p (issue #1016, seam for L1-WP16a part 2): the Core MCP gateway's per-session bearer
// (`cgw_` + 64 hex) is redacted wherever Core scrubs key shapes, like the model proxy's `cmp_`
// route token, and it is still not a vendor key shape (the ACP host's outbound scan must pass it).
fn gateway_bearer() -> String {
    format!("{}{}", crate::lanes::l1::mcp_gateway::BEARER_PREFIX, "a1".repeat(32))
}

#[test]
fn key_prefixes_hold_the_gateway_bearer_prefix_and_vendor_prefixes_do_not() {
    let p = crate::lanes::l1::mcp_gateway::BEARER_PREFIX;
    assert!(KEY_PREFIXES.contains(&p), "redaction must know the gateway bearer prefix {p}");
    assert!(!VENDOR_KEY_PREFIXES.contains(&p), "{p} is Core's own bearer, not a vendor key");
}

#[test]
fn a_gateway_bearer_is_a_key_shape_but_not_a_vendor_key_shape() {
    let b = gateway_bearer();
    for line in [
        format!("Bearer {b}"),
        format!("token={b}"),
        format!("{{\"name\":\"Authorization\",\"value\":\"{b}\"}}"),
    ] {
        let red = redact_key_shapes(&line);
        assert!(!red.contains(&b), "bearer survived redact_key_shapes: {red}");
        assert!(red.contains("<redacted>"), "{red}");
        assert!(has_key_shape(&line), "{line}");
        assert!(!has_vendor_key_shape(&line), "the gateway bearer is not a vendor key: {line}");
    }
    // A short `cgw_` word is not a bearer: the 12-character floor holds as for every prefix.
    assert_eq!(redact_key_shapes("cgw_short"), "cgw_short");
}

#[test]
fn the_diagnostics_bundle_drops_a_gateway_bearer() {
    let b = gateway_bearer();
    let crash = format!("session/new mcpServers headers={{\"value\":\"{b}\"}}\nauth={b}");
    let bundle = build_bundle(
        "rpt_0c9e".into(),
        "0.6.0",
        "macos",
        &crash,
        &format!("gateway said {b}"),
        &[format!("ui: {b}")],
        "/Users/someone",
    );
    let json = serde_json::to_string(&bundle).expect("serializes");
    assert!(!json.contains(&b), "the bundle leaked a gateway bearer: {json}");
    // The re-scrub of a bundle the webview sends back drops it too.
    let re = rescrub_bundle_json(&json.replace("<redacted>", &b), "/Users/someone")
        .expect("a reviewed bundle re-scrubs");
    assert!(!re.contains(&b), "the re-scrub leaked a gateway bearer: {re}");
    // The sidecar-log bundle scrubs it and its final tripwire refuses a survivor.
    let line = format!("acp frame value={b}");
    assert!(!crate::sidecar_logs::bundle_scrub(&line, "/Users/someone").contains(&b));
    assert!(crate::sidecar_logs::bundle_tripwire(&line).is_err());
}
