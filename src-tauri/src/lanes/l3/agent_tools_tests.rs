//! 0.6.0 L3-WP14 part b: the `notify_member` agent tool (L3 handler; L1 registers it, L1 04:54Z
//! proposal agreed). Red first: written before `agent_tools.rs`.
use super::*;
use crate::lanes::l3::notify::{NotifyOutcome, NotifyPermission, NotifyPrefs};
use crate::lanes::l3::notify_router::AgentLimiter;
use serde_json::json;

const NOW: u64 = 1_796_000_000_000; // a UTC time; quiet hours default to off-hours below
const NOON_UTC: u64 = 1_796_040_000_000 - (1_796_040_000_000 % 86_400_000) + 12 * 3_600_000;

fn prefs() -> NotifyPrefs {
    let mut p = NotifyPrefs::default();
    p.enabled = true;
    p
}

#[test]
fn the_tool_schema_is_the_frozen_one() {
    assert_eq!(L3_AGENT_TOOLS.len(), 1);
    let t = &L3_AGENT_TOOLS[0];
    assert_eq!(t.name, "notify_member");
    let s = (t.input_schema)();
    assert_eq!(s["type"], "object");
    assert_eq!(s["additionalProperties"], false);
    assert_eq!(s["required"], json!(["title", "body"]));
    assert_eq!(s["properties"]["title"]["maxLength"], 64);
    assert_eq!(s["properties"]["body"]["maxLength"], 180);
    assert_eq!(s["properties"]["route"]["type"], "string");
}

#[test]
fn arguments_are_strict() {
    assert!(parse_notify_args(&json!({"title": "Done", "body": "Your build passed"})).is_ok());
    assert!(parse_notify_args(&json!({"title": "Done", "body": "b", "route": "inbox"})).is_ok());
    for bad in [
        json!(null),
        json!([]),
        json!({"title": "Done"}),
        json!({"body": "b"}),
        json!({"title": 1, "body": "b"}),
        json!({"title": "t", "body": "b", "route": 3}),
        json!({"title": "t", "body": "b", "url": "https://x.invalid"}),
        json!({"title": "t".repeat(65), "body": "b"}),
        json!({"title": "t", "body": "b".repeat(181)}),
    ] {
        assert!(parse_notify_args(&bad).is_err(), "{bad}");
    }
    // Caps count characters, not bytes.
    assert!(parse_notify_args(&json!({"title": "é".repeat(64), "body": "b"})).is_ok());
}

#[test]
fn a_ping_is_routed_and_attributed_and_the_inbox_gets_it() {
    let mut lim = AgentLimiter::default();
    let (out, req) = handle_notify_member(
        &prefs(),
        NotifyPermission::Unsupported,
        false,
        &mut lim,
        NOON_UTC,
        0,
        "Okra",
        &json!({"title": "Done", "body": "Your build passed"}),
    );
    let req = req.expect("the inbox keeps it");
    assert!(req.title.starts_with("Okra says: "), "{}", req.title);
    assert_eq!(req.route, "agent/chat");
    assert_eq!(
        out["outcome"]["kind"], "unsupported",
        "no OS notification in this build: said, not faked"
    );
}

#[test]
fn quiet_hours_and_the_hourly_limit_hold_pings() {
    let mut p = prefs();
    p.quiet_hours.enabled = true;
    p.quiet_hours.start = "22:00".into();
    p.quiet_hours.end = "07:00".into();
    let mut lim = AgentLimiter::default();
    let late = NOON_UTC + 11 * 3_600_000; // 23:00 UTC
    let (out, req) = handle_notify_member(
        &p,
        NotifyPermission::Granted,
        false,
        &mut lim,
        late,
        0,
        "Okra",
        &json!({"title": "t", "body": "b"}),
    );
    assert_eq!(out["outcome"]["kind"], "queuedQuietHours");
    assert!(req.is_some());
    // The same instant is noon at UTC-11: not quiet.
    let (out, _) = handle_notify_member(
        &p,
        NotifyPermission::Granted,
        false,
        &mut lim,
        late,
        -11 * 3600,
        "Okra",
        &json!({"title": "t", "body": "b"}),
    );
    assert_ne!(out["outcome"]["kind"], "queuedQuietHours");

    let mut p = prefs();
    p.agent_pings_per_hour = 2;
    let mut lim = AgentLimiter::default();
    let kinds: Vec<String> = (0..4)
        .map(|i| {
            let (o, _) = handle_notify_member(
                &p,
                NotifyPermission::Granted,
                false,
                &mut lim,
                NOON_UTC + i,
                0,
                "Okra",
                &json!({"title": "t", "body": "b"}),
            );
            o["outcome"]["kind"].as_str().unwrap().to_string()
        })
        .collect();
    assert_eq!(
        kinds.iter().filter(|k| *k == "rateLimited").count(),
        2,
        "{kinds:?}"
    );
}

#[test]
fn a_refused_call_reaches_neither_the_os_nor_the_inbox() {
    let mut lim = AgentLimiter::default();
    let (out, req) = handle_notify_member(
        &prefs(),
        NotifyPermission::Granted,
        false,
        &mut lim,
        NOW,
        0,
        "Okra",
        &json!({"title": "t", "body": "b", "route": "node/services"}),
    );
    assert_eq!(out["outcome"]["kind"], "rejected");
    assert!(req.is_none());
    let (out, req) = handle_notify_member(
        &prefs(),
        NotifyPermission::Granted,
        false,
        &mut lim,
        NOW,
        0,
        "Okra",
        &json!({"title": "t"}),
    );
    assert_eq!(out["outcome"]["kind"], "rejected");
    assert!(req.is_none());
}

#[test]
fn the_utc_offset_is_bounded() {
    assert_eq!(clamp_offset_minutes(60), 3600);
    assert_eq!(clamp_offset_minutes(-330), -19800);
    assert_eq!(clamp_offset_minutes(10_000), 14 * 3600);
    assert_eq!(clamp_offset_minutes(-10_000), -14 * 3600);
}
