//! L1-WP23a (planset v060, lanes/L1_AGENT_RUNTIME.md WP23): the fuzz properties for the host's
//! untrusted-input parsers, run over the committed seed corpus on every `cargo test`. The same
//! property code drives the cargo-fuzz targets in `fuzz/fuzz_targets/` (shared through
//! `fuzz/props.rs`), so a corpus entry a fuzz run adds is checked here too once committed.

include!("../fuzz/props.rs");

use citrate_acp_host::events::{EventLog, EVENT_CAP};
use citrate_acp_host::permission::{outcome, Verdict};
use std::path::Path;

fn seeds(target: &str) -> Vec<(String, Vec<u8>)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fuzz/corpus")
        .join(target);
    let mut out: Vec<(String, Vec<u8>)> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .map(|e| {
            let p = e.expect("corpus entry").path();
            let bytes = std::fs::read(&p).expect("corpus file");
            (p.display().to_string(), bytes)
        })
        .collect();
    out.sort();
    assert!(out.len() >= 3, "{target} has a seed corpus");
    out
}

#[test]
fn permission_request_seeds_hold() {
    for (name, data) in seeds("permission_request") {
        eprintln!("seed {name}");
        check_permission_request(&data);
    }
}

#[test]
fn session_update_seeds_hold() {
    for (name, data) in seeds("session_update") {
        eprintln!("seed {name}");
        check_session_update(&data);
    }
}

#[test]
fn jsonrpc_frame_seeds_hold() {
    for (name, data) in seeds("jsonrpc_frame") {
        eprintln!("seed {name}");
        check_jsonrpc_frame(&data);
    }
}

#[test]
fn an_allow_is_once_and_a_deny_prefers_reject_once() {
    let opts = vec![
        ("always".to_string(), "allow_always".to_string()),
        ("once".to_string(), "allow_once".to_string()),
        ("never".to_string(), "reject_always".to_string()),
        ("no".to_string(), "reject_once".to_string()),
    ];
    let allow = outcome(&Verdict::Allow("ok".into()), &opts);
    assert_eq!(allow["optionId"], "once");
    let deny = outcome(&Verdict::Deny("no".into()), &opts);
    assert_eq!(deny["optionId"], "no");
    let only_always = vec![("always".to_string(), "allow_always".to_string())];
    assert_eq!(
        outcome(&Verdict::Allow("ok".into()), &only_always)["outcome"],
        "cancelled"
    );
}

#[test]
fn the_event_log_stays_bounded_and_in_order() {
    let log = EventLog::default();
    let update = serde_json::json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "x"}});
    for _ in 0..EVENT_CAP + 50 {
        log.push_update(update.clone());
    }
    let (evs, last) = log.after(0, std::time::Duration::ZERO);
    assert_eq!(evs.len(), EVENT_CAP, "older events fall off");
    assert_eq!(last, (EVENT_CAP + 50) as u64);
    assert!(
        evs.windows(2).all(|w| w[1].seq == w[0].seq + 1),
        "contiguous seq"
    );
    assert_eq!(evs[0].seq, 51);
}

/// L1-WP23c: the acp-fuzz nightly's session_update crash (2026-12-13, run 49071829295,
/// `crash-10b0f9cf72e5f120f5cb448684c062de4d23eab2`) was a `user_message_chunk` that carried its
/// own `role` (an object). The host already replaced it with `"user"`; the property, not the
/// mapper, was wrong. The input stays in the corpus, and the host's role wins over the agent's
/// on both chunk kinds.
#[test]
fn a_chunk_role_the_agent_sends_is_replaced_by_the_hosts() {
    let crash =
        include_bytes!("../fuzz/corpus/session_update/nightly-2026-12-13-crash-10b0f9cf.json");
    check_session_update(crash);
    let log = EventLog::default();
    let v: serde_json::Value = serde_json::from_slice(crash).expect("the crash input is JSON");
    assert!(v["role"].is_object());
    log.push_update(v);
    log.push_update(serde_json::json!({
        "sessionUpdate": "agent_message_chunk",
        "role": "user",
        "content": {"type": "text", "text": "x"},
    }));
    log.push_update(serde_json::json!({"sessionUpdate": "tool_call", "role": "agent"}));
    let (evs, _) = log.after(0, std::time::Duration::ZERO);
    assert_eq!(evs[0].body["role"], "user");
    assert_eq!(evs[1].body["role"], "agent");
    assert_eq!(evs[2].kind, "tool_call");
    assert_eq!(
        evs[2].body["role"], "agent",
        "passed through untouched, not added"
    );
}
