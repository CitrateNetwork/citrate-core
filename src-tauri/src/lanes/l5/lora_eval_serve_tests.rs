//! L5-WP16b part 2 tests: the eval-only llama-server (lead decision 2026-11-30T08:31Z).
//! RED first: `lora_eval_serve` did not exist.

use super::lora_eval_serve::*;
use serde_json::json;
use sha2::Digest;

fn tmp() -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("l5-evalsrv-{:016x}", rand::random::<u64>()));
    std::fs::create_dir_all(&d).expect("tmp");
    d
}

#[test]
fn every_request_sets_the_adapter_scale_explicitly() {
    // --lora-init-without-apply is not honoured by b9438 or b10909 (LOG 2026-11-30 WP13 step 2),
    // so the base run must turn the adapter OFF in each request, never rely on a start flag.
    let msgs = json!([{"role": "user", "content": "hi"}]);
    let tools = json!([{"type": "function", "function": {"name": "x"}}]);
    let base = completion_body(&msgs, &tools, EvalSide::Base).expect("base");
    let cand = completion_body(&msgs, &tools, EvalSide::Candidate).expect("candidate");
    assert_eq!(base["lora"], json!([{"id": 0, "scale": 0.0}]));
    assert_eq!(cand["lora"], json!([{"id": 0, "scale": 1.0}]));
    for b in [&base, &cand] {
        assert_eq!(b["temperature"], json!(0.0));
        assert_eq!(b["seed"], json!(EVAL_SEED));
        assert_eq!(b["stream"], json!(false));
        assert_eq!(b["messages"], msgs);
        assert_eq!(b["tools"], tools);
    }
    // No tools: the field is left out, as the chat path does.
    let none = completion_body(&msgs, &json!([]), EvalSide::Base).expect("no tools");
    assert!(none.get("tools").is_none());
    assert!(
        completion_body(&json!([]), &tools, EvalSide::Base).is_err(),
        "no messages"
    );
    assert!(completion_body(&json!({}), &tools, EvalSide::Base).is_err());
    assert!(completion_body(&msgs, &json!("x"), EvalSide::Base).is_err());
}

#[test]
fn the_assistant_message_is_read_from_the_first_choice() {
    let reply = json!({"choices": [{"message": {"role": "assistant", "content": "ok",
        "tool_calls": [{"id": "c1", "type": "function", "function": {"name": "wallet_balance", "arguments": "{}"}}]}}]});
    let m = assistant_message(&reply).expect("message");
    assert_eq!(m["role"], json!("assistant"));
    assert_eq!(m["content"], json!("ok"));
    assert_eq!(
        m["tool_calls"][0]["function"]["name"],
        json!("wallet_balance")
    );
    let plain =
        assistant_message(&json!({"choices": [{"message": {"content": null}}]})).expect("plain");
    assert_eq!(plain["content"], json!(""));
    assert!(plain.get("tool_calls").is_none());
    assert!(assistant_message(&json!({"choices": []})).is_err());
    assert!(assistant_message(&json!({"error": {"message": "x"}})).is_err());
}

#[test]
fn both_servers_must_fit_or_chat_pauses() {
    let one = Some(4_000_000_000u64);
    // Chat not running: nothing to pause.
    assert_eq!(placement(false, None, None, 1), Placement::Beside);
    // Room for both servers and the adapter.
    assert_eq!(
        placement(true, Some(9_000_000_000), one, 50_000_000),
        Placement::Beside
    );
    // Not enough room, or unknown: never over-commit, pause chat for the run.
    assert_eq!(
        placement(true, Some(8_000_000_000), one, 50_000_000),
        Placement::PauseChat
    );
    assert_eq!(placement(true, None, one, 1), Placement::PauseChat);
    assert_eq!(
        placement(true, Some(u64::MAX), None, 1),
        Placement::PauseChat
    );
    assert_eq!(
        placement(true, Some(u64::MAX), Some(u64::MAX), u64::MAX),
        Placement::PauseChat,
        "no overflow"
    );
    assert!(Placement::PauseChat
        .note()
        .expect("note")
        .contains("chat pauses while the adapter is tested"));
    assert!(Placement::Beside.note().is_none());
}

#[test]
fn the_candidate_is_staged_as_a_copy_and_its_hash_checked() {
    let d = tmp();
    let src = d.join("member.gguf");
    let body = b"GGUF\x03\x00\x00\x00lora";
    std::fs::write(&src, body).expect("write");
    let sha = hex::encode(sha2::Sha256::digest(body));
    let run = d.join("run");
    let staged = stage_candidate(&src, &sha.to_ascii_uppercase(), &run).expect("staged");
    assert_eq!(staged, run.join("candidate.gguf"));
    assert_eq!(std::fs::read(&staged).expect("read"), body);
    // The member's file changes afterwards: the served copy does not.
    std::fs::write(&src, b"changed").expect("write");
    assert_eq!(std::fs::read(&staged).expect("read"), body);
    // A hash that does not match the file refuses and leaves nothing staged.
    let run2 = d.join("run2");
    assert!(stage_candidate(&src, &sha, &run2).is_err());
    assert!(!run2.join("candidate.gguf").exists());
    assert!(!run2.join("candidate.gguf.part").exists());
    assert!(stage_candidate(&src, "nothex", &d.join("run3")).is_err());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn sessions_are_one_at_a_time_and_ids_are_checked() {
    let s = EvalSessions::default();
    let id = s.reserve().expect("first");
    assert!(s.reserve().is_err(), "a second eval while one runs");
    assert!(s.check(id).is_ok());
    assert!(s.check(id + 1).is_err());
    s.release(id);
    let id2 = s.reserve().expect("again");
    assert_ne!(id, id2);
    assert!(s.check(id).is_err());
}

#[test]
fn the_eval_server_never_takes_the_chat_port() {
    let p = pick_eval_port(18_080).expect("port");
    assert_ne!(p, 18_080);
    assert!(p >= 1024);
}

#[test]
fn the_scorecard_model_name_is_the_served_file_stem() {
    let p = std::path::Path::new("/m/gemma-4-E4B-it-Q4_0.gguf");
    assert_eq!(model_name(p), "gemma-4-E4B-it-Q4_0");
    assert_eq!(
        model_name(std::path::Path::new("/m/raw-model")),
        "raw-model"
    );
}
