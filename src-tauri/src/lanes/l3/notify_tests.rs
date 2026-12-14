//! L3-WP13 parts a and b: the notification core and the OS plugin (lanes/L3 section L3-WP13).
//! Requests are checked and cleaned before anything could reach the OS; the decision says why a
//! notification would not show; the member's choices live in one JSON file written atomically.

use super::*;
use std::path::PathBuf;

fn req(title: &str, body: &str, route: &str) -> NotifyRequest {
    NotifyRequest {
        category: NotifyCategory::AgentTask,
        title: title.to_string(),
        body: body.to_string(),
        route: route.to_string(),
        item_id: "agent:task-1".to_string(),
    }
}

fn scratch(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("l3-notify-{name}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn request_rejects_route_outside_allowlist() {
    for bad in [
        "https://example.org",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "../settings",
        "/agent/chat",
        "agent//chat",
        "Agent/Chat",
        "wallet?x=1",
        "unknown-place/tab",
        "",
        &"agent/".repeat(20),
    ] {
        assert!(validate_route(bad).is_err(), "{bad:?} must be refused");
        assert!(
            matches!(
                check_request(&req("Done", "Body", bad)),
                Err(NotifyOutcome::Rejected { .. })
            ),
            "{bad:?}"
        );
    }
    for good in [
        "agent/chat",
        "inbox",
        "groups/chat",
        "node/status",
        "settings/notifications",
        "marketplace/mcp",
        "hermes/chat",
    ] {
        assert_eq!(validate_route(good).as_deref(), Ok(good), "{good}");
    }
}

#[test]
fn title_and_body_capped_and_control_chars_stripped() {
    let r = check_request(&req(
        "Task\u{0007} done\nnow\u{202E}gpj.exe",
        &format!("{}\r\n\tend", "x".repeat(400)),
        "agent/chat",
    ))
    .expect("valid after cleaning");
    assert_eq!(r.title, "Task done now gpj.exe");
    assert!(!r.title.chars().any(|c| c.is_control()));
    assert!(r.title.chars().count() <= TITLE_MAX);
    assert!(r.body.chars().count() <= BODY_MAX);
    assert!(r.body.ends_with('\u{2026}'), "a cut body says it was cut");
    assert!(!r.body.contains('\n') && !r.body.contains('\t'));
    let long_title = check_request(&req(&"t".repeat(200), "b", "inbox")).expect("valid");
    assert_eq!(long_title.title.chars().count(), TITLE_MAX);
    // Nothing left after cleaning is refused, not shown blank.
    assert!(matches!(
        check_request(&req("\u{0001}\u{200B} ", "b", "inbox")),
        Err(NotifyOutcome::Rejected { .. })
    ));
    // The item id is a plain source-scoped key.
    let mut bad_id = req("t", "b", "inbox");
    bad_id.item_id = "agent:<script>".to_string();
    assert!(matches!(
        check_request(&bad_id),
        Err(NotifyOutcome::Rejected { .. })
    ));
}

#[test]
fn no_action_buttons_ever() {
    // The module has no way to attach an action (approve, sign, reply) to a notification: no
    // builder call, no field. A notification only ever opens the app on its route.
    let src = include_str!("notify.rs");
    for needle in [
        ".action(",
        "action_type",
        "actions:",
        "ActionType",
        "register_action_types",
    ] {
        assert!(
            !src.contains(needle),
            "notify.rs must not contain {needle:?}"
        );
    }
    let json = serde_json::to_value(req("t", "b", "inbox")).expect("serializes");
    let mut keys: Vec<&str> = json
        .as_object()
        .map(|o| o.keys().map(String::as_str).collect())
        .unwrap_or_default();
    keys.sort_unstable();
    assert_eq!(keys, vec!["body", "category", "itemId", "route", "title"]);
}

#[test]
fn suppressed_when_window_focused() {
    let prefs = NotifyPrefs::default();
    let r = check_request(&req("Done", "Body", "agent/chat")).expect("valid");
    assert_eq!(
        decide(&prefs, NotifyPermission::Granted, true, &r),
        NotifyOutcome::SuppressedFocused
    );
    assert_eq!(
        decide(&prefs, NotifyPermission::Granted, false, &r),
        NotifyOutcome::Shown
    );
}

#[test]
fn permission_denied_outcome() {
    let prefs = NotifyPrefs::default();
    let r = check_request(&req("Done", "Body", "agent/chat")).expect("valid");
    assert_eq!(
        decide(&prefs, NotifyPermission::Denied, false, &r),
        NotifyOutcome::PermissionDenied
    );
    // Never asked is not granted: nothing is shown and nothing prompts from here.
    assert_eq!(
        decide(&prefs, NotifyPermission::NotAsked, false, &r),
        NotifyOutcome::PermissionDenied
    );
    assert_eq!(
        decide(&prefs, NotifyPermission::Unsupported, false, &r),
        NotifyOutcome::Unsupported
    );
}

#[test]
fn category_off_and_master_switch() {
    let r = check_request(&req("Done", "Body", "agent/chat")).expect("valid");
    let mut prefs = NotifyPrefs::default();
    prefs.categories.insert(NotifyCategory::AgentTask, false);
    assert_eq!(
        decide(&prefs, NotifyPermission::Granted, false, &r),
        NotifyOutcome::CategoryOff
    );
    let off = NotifyPrefs {
        enabled: false,
        ..Default::default()
    };
    assert_eq!(
        decide(&off, NotifyPermission::Granted, false, &r),
        NotifyOutcome::CategoryOff
    );
    // A category missing from a saved file counts as on (the default for every category).
    let mut sparse = NotifyPrefs::default();
    sparse.categories.clear();
    assert_eq!(
        decide(&sparse, NotifyPermission::Granted, false, &r),
        NotifyOutcome::Shown
    );
}

#[test]
fn prefs_roundtrip_atomic() {
    let dir = scratch("roundtrip");
    assert_eq!(
        load_prefs(&dir).expect("missing file is the default"),
        NotifyPrefs::default()
    );
    let mut p = NotifyPrefs {
        enabled: false,
        quiet_hours: QuietHours {
            enabled: true,
            start: "22:30".into(),
            end: "06:45".into(),
        },
        agent_pings_per_hour: 7,
        ..Default::default()
    };
    p.categories.insert(NotifyCategory::Mention, false);
    let saved = save_prefs(&dir, p.clone()).expect("saves");
    assert_eq!(saved, p);
    assert_eq!(load_prefs(&dir).expect("reads back"), p);
    // Written through atomic_file::replace: no temp file is left beside it.
    let names: Vec<String> = std::fs::read_dir(&dir)
        .expect("dir")
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect();
    assert_eq!(names, vec![PREFS_FILE.to_string()]);
    // A damaged file is an error the member sees, never a silent reset to defaults.
    std::fs::write(dir.join(PREFS_FILE), b"{not json").expect("write");
    assert!(load_prefs(&dir).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn prefs_set_checks_quiet_hours_and_ping_cap() {
    let dir = scratch("checks");
    let mut p = NotifyPrefs::default();
    p.quiet_hours.start = "25:00".into();
    assert!(save_prefs(&dir, p).is_err());
    let mut p = NotifyPrefs::default();
    p.quiet_hours.end = "7am".into();
    assert!(save_prefs(&dir, p).is_err());
    let p = NotifyPrefs {
        agent_pings_per_hour: 40,
        ..Default::default()
    };
    assert_eq!(
        save_prefs(&dir, p).expect("clamped").agent_pings_per_hour,
        AGENT_PINGS_MAX
    );
    let defaults = NotifyPrefs::default();
    assert_eq!(defaults.agent_pings_per_hour, 4);
    assert_eq!(
        defaults.quiet_hours,
        QuietHours {
            enabled: false,
            start: "22:00".into(),
            end: "07:00".into()
        }
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn os_permission_maps_the_plugin_state() {
    // Part b: the OS permission comes from tauri-plugin-notification. A prompt the OS has not
    // shown yet (with or without a rationale) is NotAsked: never granted until the member allows.
    use tauri_plugin_notification::PermissionState;
    assert_eq!(
        permission_from(PermissionState::Granted),
        NotifyPermission::Granted
    );
    assert_eq!(
        permission_from(PermissionState::Denied),
        NotifyPermission::Denied
    );
    assert_eq!(
        permission_from(PermissionState::Prompt),
        NotifyPermission::NotAsked
    );
    assert_eq!(
        permission_from(PermissionState::PromptWithRationale),
        NotifyPermission::NotAsked
    );
    let r = check_request(&req("Done", "Body", "agent/chat")).expect("valid");
    assert_eq!(
        decide(
            &NotifyPrefs::default(),
            permission_from(PermissionState::Granted),
            false,
            &r
        ),
        NotifyOutcome::Shown
    );
    assert_eq!(
        decide(
            &NotifyPrefs::default(),
            permission_from(PermissionState::Prompt),
            false,
            &r
        ),
        NotifyOutcome::PermissionDenied
    );
}

#[test]
fn a_shown_notification_is_remembered_for_the_click() {
    // macOS and Windows focus the app on a click; core keeps the last shown item so the inbox can
    // open it when the window gains focus within 30 s (L3-WP13 step 4). Older posts are forgotten.
    let r = check_request(&req("Done", "Body", "agent/chat")).expect("valid");
    remember_posted(&r, 1_000);
    assert_eq!(
        posted_for_click(1_000 + 29_000).map(|p| p.route),
        Some("agent/chat".to_string())
    );
    remember_posted(&r, 1_000);
    assert_eq!(posted_for_click(1_000 + 31_000), None);
}

#[test]
fn frozen_wire_shapes() {
    // lanes/L3 section 3.1: serde camelCase; other lanes code against these.
    let prefs = serde_json::to_value(NotifyPrefs::default()).expect("serializes");
    assert_eq!(prefs["agentPingsPerHour"], 4);
    assert_eq!(prefs["quietHours"]["start"], "22:00");
    assert_eq!(prefs["categories"]["agentPing"], true);
    assert_eq!(
        serde_json::to_value(NotifyOutcome::QueuedQuietHours).expect("s"),
        serde_json::json!({ "kind": "queuedQuietHours" })
    );
    assert_eq!(
        serde_json::to_value(NotifyOutcome::Rejected { reason: "r".into() }).expect("s"),
        serde_json::json!({ "kind": "rejected", "reason": "r" })
    );
    assert_eq!(
        serde_json::to_value(NotifyPermission::NotAsked).expect("s"),
        serde_json::json!("notAsked")
    );
}

// ---- L3-WP14c: waiting items reach the OS, coalesced (lanes/L3 WP14 "an approval is waiting") ----

#[test]
fn waiting_ids_are_plain_and_bounded() {
    assert_eq!(
        waiting_ids(&["approvals:a1".to_string(), "approvals:a1".to_string()])
            .expect("plain")
            .len(),
        1
    );
    assert!(waiting_ids(&[]).expect("empty is a set").is_empty());
    for bad in ["", "approvals:a b", "approvals:<x>", &"a".repeat(129)] {
        assert!(waiting_ids(&[bad.to_string()]).is_err(), "{bad:?}");
    }
    let many: Vec<String> = (0..=MAX_WAITING_IDS)
        .map(|i| format!("approvals:{i}"))
        .collect();
    assert!(waiting_ids(&many).is_err());
    assert!(waiting_ids(&many[..MAX_WAITING_IDS]).is_ok());
}

#[test]
fn waiting_set_posts_once_per_growth_and_names_no_item() {
    let mut c = crate::lanes::l3::notify_router::WaitingCoalescer::default();
    let a = vec!["approvals:shell-7".to_string()];
    let r = waiting_request(&mut c, &a)
        .expect("valid")
        .expect("the set grew");
    assert_eq!(r.route, "inbox");
    assert!(!r.title.contains("shell-7") && !r.body.contains("shell-7"));
    // The request passes the same check every notification does.
    assert!(check_request(&r).is_ok());
    assert!(waiting_request(&mut c, &a).expect("valid").is_none());
    assert!(waiting_request(&mut c, &[]).expect("valid").is_none());
    assert!(waiting_request(&mut c, &a).expect("valid").is_some());
    // A refused list changes nothing.
    assert!(waiting_request(&mut c, &["bad id".to_string()]).is_err());
    assert!(waiting_request(&mut c, &a).expect("valid").is_none());
}
