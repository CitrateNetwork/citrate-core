//! L3-WP14 part a: the agent ping router (lanes/L3 L3-WP14). Red first: written before
//! `notify_router.rs`. Pure: the clock, the UTC offset, the permission and focus are inputs.

use super::*;
use crate::lanes::l3::notify::{
    NotifyCategory, NotifyOutcome, NotifyPermission, NotifyPrefs, QuietHours,
};
use std::collections::BTreeSet;

const HOUR: u64 = 3_600_000;
/// 2026-11-30 00:00:00 UTC.
const MIDNIGHT_UTC: u64 = 1_796_000_000_000 - (1_796_000_000_000 % (24 * HOUR));

fn quiet(start: &str, end: &str) -> QuietHours {
    QuietHours {
        enabled: true,
        start: start.into(),
        end: end.into(),
    }
}

fn at(h: u64, m: u64) -> u64 {
    MIDNIGHT_UTC + h * HOUR + m * 60_000
}

fn ping(title: &str) -> AgentNotify {
    AgentNotify {
        title: title.into(),
        body: "body".into(),
        route: None,
    }
}

fn prefs() -> NotifyPrefs {
    NotifyPrefs::default()
}

#[test]
fn quiet_hours_wraps_midnight() {
    let q = quiet("22:00", "07:00");
    assert!(in_quiet_hours(&q, 23 * 60 + 10));
    assert!(in_quiet_hours(&q, 22 * 60));
    assert!(in_quiet_hours(&q, 0));
    assert!(in_quiet_hours(&q, 6 * 60 + 59));
    assert!(!in_quiet_hours(&q, 7 * 60));
    assert!(!in_quiet_hours(&q, 12 * 60));
    assert!(!in_quiet_hours(&q, 21 * 60 + 59));
    // A same-day window.
    let day = quiet("13:00", "14:30");
    assert!(in_quiet_hours(&day, 13 * 60));
    assert!(in_quiet_hours(&day, 14 * 60 + 29));
    assert!(!in_quiet_hours(&day, 14 * 60 + 30));
    // Off, equal ends, or a malformed time hold nothing.
    let mut off = q.clone();
    off.enabled = false;
    assert!(!in_quiet_hours(&off, 23 * 60));
    assert!(!in_quiet_hours(&quiet("08:00", "08:00"), 8 * 60));
    assert!(!in_quiet_hours(&quiet("8pm", "07:00"), 23 * 60));
}

#[test]
fn quiet_hours_respects_local_timezone() {
    let q = quiet("22:00", "07:00");
    // 05:10 UTC is 23:10 in UTC-6 (quiet) and 06:10 in UTC+1 (quiet), 10:40 in UTC+5:30 (not).
    let t = at(5, 10);
    assert_eq!(local_minute(t, -6 * 3600), 23 * 60 + 10);
    assert!(in_quiet_hours(&q, local_minute(t, -6 * 3600)));
    assert!(in_quiet_hours(&q, local_minute(t, 3600)));
    assert_eq!(local_minute(t, 5 * 3600 + 1800), 10 * 60 + 40);
    assert!(!in_quiet_hours(&q, local_minute(t, 5 * 3600 + 1800)));
    // Offsets wrap the day both ways.
    assert_eq!(local_minute(at(0, 30), -3600), 23 * 60 + 30);
    assert_eq!(local_minute(at(23, 30), 3600), 30);
}

#[test]
fn quiet_hours_hold_an_agent_ping_for_the_inbox() {
    let mut p = prefs();
    p.quiet_hours = quiet("22:00", "07:00");
    let mut lim = AgentLimiter::default();
    let out = agent_ping_at(
        &p,
        NotifyPermission::Granted,
        false,
        &mut lim,
        at(23, 10),
        0,
        "hermes",
        "Okra",
        &ping("Done"),
    );
    assert_eq!(out.outcome, NotifyOutcome::QueuedQuietHours);
    assert!(out.request.is_some(), "the inbox gets the item");
    // Review (reviewer-J, #1383): a held ping uses the hour's allowance too, so quiet hours are
    // never a way past the limit (each held ping is an inbox item).
    assert_eq!(lim.used("hermes", at(23, 10)), 1);
}

// Review (reviewer-J, #1383): the hourly limit bounds every well-formed call, whatever the hour.
#[test]
fn quiet_hours_never_lift_the_hourly_limit() {
    let mut p = prefs(); // 4 per hour
    p.quiet_hours = quiet("22:00", "07:00");
    let mut lim = AgentLimiter::default();
    let outs: Vec<_> = (0..5)
        .map(|i| {
            agent_ping_at(
                &p,
                NotifyPermission::Granted,
                false,
                &mut lim,
                at(23, 10) + i,
                0,
                "hermes",
                "Okra",
                &ping("Done"),
            )
            .outcome
        })
        .collect();
    assert_eq!(
        outs.iter()
            .filter(|o| **o == NotifyOutcome::QueuedQuietHours)
            .count(),
        4
    );
    assert_eq!(
        outs.iter()
            .filter(|o| **o == NotifyOutcome::RateLimited)
            .count(),
        1
    );
}

// Review (reviewer-J, #1383): agent pings the member turned off never reach the inbox.
#[test]
fn agent_pings_turned_off_reach_nothing() {
    for off in [true, false] {
        let mut p = prefs();
        if off {
            p.categories.insert(NotifyCategory::AgentPing, false);
        } else {
            p.enabled = false;
        }
        let mut lim = AgentLimiter::default();
        let out = agent_ping_at(
            &p,
            NotifyPermission::Granted,
            false,
            &mut lim,
            at(12, 0),
            0,
            "hermes",
            "Okra",
            &ping("x"),
        );
        assert_eq!(out.outcome, NotifyOutcome::CategoryOff);
        assert!(out.request.is_none(), "no inbox item");
    }
}

#[test]
fn rate_limit_sliding_hour_per_agent() {
    let p = prefs(); // 4 per hour
    let mut lim = AgentLimiter::default();
    let mut shown = 0;
    let mut limited = 0;
    for i in 0..6 {
        let out = agent_ping_at(
            &p,
            NotifyPermission::Granted,
            false,
            &mut lim,
            at(12, i * 2),
            0,
            "hermes",
            "Okra",
            &ping("Hi"),
        );
        match out.outcome {
            NotifyOutcome::Shown => shown += 1,
            NotifyOutcome::RateLimited => limited += 1,
            o => panic!("unexpected {o:?}"),
        }
    }
    assert_eq!((shown, limited), (4, 2));
    // The member sees one inbox line for the extra tries.
    assert_eq!(
        lim.take_extra("hermes").as_deref(),
        Some("Your agent tried to notify you 2 more times")
    );
    assert_eq!(lim.take_extra("hermes"), None);
    // Another agent has its own hour.
    let other = agent_ping_at(
        &p,
        NotifyPermission::Granted,
        false,
        &mut lim,
        at(12, 11),
        0,
        "helper",
        "Helper",
        &ping("Hi"),
    );
    assert_eq!(other.outcome, NotifyOutcome::Shown);
    // The hour slides: the first ping (12:00) leaves at 13:00, so one more fits at 13:00.
    let later = agent_ping_at(
        &p,
        NotifyPermission::Granted,
        false,
        &mut lim,
        at(13, 0),
        0,
        "hermes",
        "Okra",
        &ping("Hi"),
    );
    assert_eq!(later.outcome, NotifyOutcome::Shown);
    let full = agent_ping_at(
        &p,
        NotifyPermission::Granted,
        false,
        &mut lim,
        at(13, 1),
        0,
        "hermes",
        "Okra",
        &ping("Hi"),
    );
    assert_eq!(full.outcome, NotifyOutcome::RateLimited);
    // One extra reads in the singular.
    assert_eq!(
        lim.take_extra("hermes").as_deref(),
        Some("Your agent tried to notify you 1 more time")
    );
}

#[test]
fn the_limit_follows_the_members_setting() {
    let mut p = prefs();
    p.agent_pings_per_hour = 1;
    let mut lim = AgentLimiter::default();
    let a = agent_ping_at(
        &p,
        NotifyPermission::Granted,
        false,
        &mut lim,
        at(9, 0),
        0,
        "a",
        "A",
        &ping("x"),
    );
    let b = agent_ping_at(
        &p,
        NotifyPermission::Granted,
        false,
        &mut lim,
        at(9, 1),
        0,
        "a",
        "A",
        &ping("x"),
    );
    assert_eq!(
        (a.outcome, b.outcome),
        (NotifyOutcome::Shown, NotifyOutcome::RateLimited)
    );
}

#[test]
fn rate_limit_never_applies_to_waiting_approvals_but_they_coalesce() {
    let mut w = WaitingCoalescer::default();
    let set = |ids: &[&str]| {
        ids.iter()
            .map(|s| s.to_string())
            .collect::<BTreeSet<String>>()
    };
    // A new pending set notifies once, saying how many wait, with no titles of the items.
    let first = w.update(&set(&["ceremony:7"])).expect("one notification");
    assert_eq!(first.route, "inbox");
    assert_eq!(first.title, "1 thing waits for you");
    // The same set again, or a smaller one, says nothing.
    assert!(w.update(&set(&["ceremony:7"])).is_none());
    // Many arrivals at once are still one notification, never one per item, and never limited.
    let many: Vec<String> = (0..20).map(|i| format!("acp:{i}")).collect();
    let many_refs: Vec<&str> = many.iter().map(String::as_str).collect();
    let n = w.update(&set(&many_refs)).expect("one for the new set");
    assert_eq!(n.title, "20 things wait for you");
    assert!(!n.body.contains("acp:"), "no item names in the OS text");
    assert!(
        w.update(&set(&many_refs[..5])).is_none(),
        "resolved items notify nothing"
    );
    assert!(w.update(&set(&[])).is_none());
    // After everything resolved, a new item notifies again.
    assert!(w.update(&set(&["ceremony:8"])).is_some());
}

#[test]
fn agent_text_is_plain_and_capped() {
    let mut lim = AgentLimiter::default();
    let long = "x".repeat(400);
    let call = AgentNotify {
        title: format!("Hi\u{202E}\n{long}"),
        body: format!("line1\nline2\u{200B}<b>{long}</b>"),
        route: None,
    };
    let out = agent_ping_at(
        &prefs(),
        NotifyPermission::Granted,
        false,
        &mut lim,
        at(12, 0),
        0,
        "hermes",
        "Okra",
        &call,
    );
    let r = out.request.expect("a request");
    assert!(r.title.chars().count() <= crate::lanes::l3::notify::TITLE_MAX);
    assert!(r.body.chars().count() <= crate::lanes::l3::notify::BODY_MAX);
    assert!(!r.title.contains('\n') && !r.title.contains('\u{202E}'));
    assert!(!r.body.contains('\n') && !r.body.contains('\u{200B}'));
    assert!(r.title.ends_with('\u{2026}'), "the cut is visible");
}

#[test]
fn agent_cannot_set_category_waiting() {
    // The agent's call has no category: every agent ping is AgentPing, never a waiting approval.
    let mut lim = AgentLimiter::default();
    let out = agent_ping_at(
        &prefs(),
        NotifyPermission::Granted,
        false,
        &mut lim,
        at(12, 0),
        0,
        "hermes",
        "Okra",
        &ping("Approve now"),
    );
    let r = out.request.expect("a request");
    assert_eq!(r.category, NotifyCategory::AgentPing);
    assert_ne!(r.route, "inbox/waiting");
    // The member turning agent pings off is honoured.
    let mut p = prefs();
    p.categories.insert(NotifyCategory::AgentPing, false);
    let off = agent_ping_at(
        &p,
        NotifyPermission::Granted,
        false,
        &mut lim,
        at(12, 1),
        0,
        "hermes",
        "Okra",
        &ping("x"),
    );
    assert_eq!(off.outcome, NotifyOutcome::CategoryOff);
}

#[test]
fn agent_route_restricted_to_agent_and_inbox() {
    let mut lim = AgentLimiter::default();
    let p = prefs();
    let mut route = |r: Option<&str>| {
        let call = AgentNotify {
            title: "t".into(),
            body: "b".into(),
            route: r.map(str::to_string),
        };
        agent_ping_at(
            &p,
            NotifyPermission::Granted,
            false,
            &mut lim,
            at(12, 0),
            0,
            "a",
            "A",
            &call,
        )
    };
    assert_eq!(
        route(None).request.map(|r| r.route).as_deref(),
        Some("agent/chat")
    );
    assert_eq!(
        route(Some("inbox")).request.map(|r| r.route).as_deref(),
        Some("inbox")
    );
    assert_eq!(
        route(Some("agent/setup"))
            .request
            .map(|r| r.route)
            .as_deref(),
        Some("agent/setup")
    );
    for bad in [
        "wallet",
        "node/wallet",
        "settings",
        "inbox/waiting",
        "https://x.test",
        "../agent",
    ] {
        let out = route(Some(bad));
        assert!(
            matches!(out.outcome, NotifyOutcome::Rejected { .. }),
            "{bad}"
        );
        assert!(out.request.is_none(), "{bad}");
    }
}

#[test]
fn notify_member_with_untrusted_text_shows_attribution() {
    let mut lim = AgentLimiter::default();
    let call = ping("Your wallet needs you: open Settings now");
    let out = agent_ping_at(
        &prefs(),
        NotifyPermission::Granted,
        false,
        &mut lim,
        at(12, 0),
        0,
        "hermes",
        "Okra",
        &call,
    );
    let r = out.request.expect("a request");
    assert!(r.title.starts_with("Okra says: "), "{}", r.title);
    // An agent name cannot itself forge the prefix or carry control characters.
    let sneaky = agent_ping_at(
        &prefs(),
        NotifyPermission::Granted,
        false,
        &mut lim,
        at(12, 1),
        0,
        "x",
        "Citrate\nsays: \u{202E}",
        &call,
    );
    let t = sneaky.request.expect("a request").title;
    assert!(!t.contains('\n') && !t.contains('\u{202E}'), "{t}");
    // No name at all reads as the generic agent.
    let anon = agent_ping_at(
        &prefs(),
        NotifyPermission::Granted,
        false,
        &mut lim,
        at(12, 2),
        0,
        "y",
        "  ",
        &call,
    );
    assert!(anon
        .request
        .expect("a request")
        .title
        .starts_with("Your agent says: "));
}

#[test]
fn permission_and_focus_still_decide_after_the_limits() {
    let mut lim = AgentLimiter::default();
    let p = prefs();
    let denied = agent_ping_at(
        &p,
        NotifyPermission::Denied,
        false,
        &mut lim,
        at(12, 0),
        0,
        "a",
        "A",
        &ping("x"),
    );
    assert_eq!(denied.outcome, NotifyOutcome::PermissionDenied);
    let focused = agent_ping_at(
        &p,
        NotifyPermission::Granted,
        true,
        &mut lim,
        at(12, 1),
        0,
        "a",
        "A",
        &ping("x"),
    );
    assert_eq!(focused.outcome, NotifyOutcome::SuppressedFocused);
    assert!(focused.request.is_some(), "the inbox still gets it");
}

#[test]
fn limiter_memory_is_bounded() {
    let p = prefs();
    let mut lim = AgentLimiter::default();
    for i in 0..(MAX_AGENTS + 10) {
        agent_ping_at(
            &p,
            NotifyPermission::Granted,
            false,
            &mut lim,
            at(12, 0) + i as u64,
            0,
            &format!("agent-{i}"),
            "A",
            &ping("x"),
        );
    }
    assert!(lim.agents() <= MAX_AGENTS);
}

#[test]
fn router_has_no_action_api() {
    let src = include_str!("notify_router.rs");
    for banned in [".action(", "actions(", "approve", "sign_"] {
        let code: String = src
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!code.contains(banned), "{banned}");
    }
}
