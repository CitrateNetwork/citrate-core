//! L1-WP16b part a tests: the gateway audit log (lanes/L1 L1-WP16b). Red first: written before
//! `mcp_audit.rs`.

use super::*;
use std::collections::HashMap;

#[derive(Default)]
struct MemKeyring(Mutex<HashMap<String, String>>);

impl AiKeyring for MemKeyring {
    fn get(&self, account: &str) -> std::result::Result<Option<String>, crate::ai::AiError> {
        Ok(self.0.lock().expect("lock").get(account).cloned())
    }
    fn set(&self, account: &str, value: &str) -> std::result::Result<(), crate::ai::AiError> {
        self.0
            .lock()
            .expect("lock")
            .insert(account.to_string(), value.to_string());
        Ok(())
    }
    fn delete(&self, account: &str) -> std::result::Result<(), crate::ai::AiError> {
        self.0.lock().expect("lock").remove(account);
        Ok(())
    }
}

static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct Tmp(PathBuf);
impl Tmp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "core-mcp-audit-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&p);
        Tmp(p)
    }
    fn file(&self) -> PathBuf {
        self.0.join(AUDIT_FILE)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn call(log: &AuditLog, args: &[u8]) -> u64 {
    let b = log
        .begin(
            10,
            "s1",
            "node",
            "node__pin_add",
            "action",
            Verdict::Allow,
            args,
        )
        .expect("begin");
    log.end(11, b, "ok").expect("end");
    b
}

fn lines(t: &Tmp) -> Vec<String> {
    std::fs::read_to_string(t.file())
        .expect("read")
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn record_before_effect_and_after_outcome() {
    let t = Tmp::new();
    let k = MemKeyring::default();
    let log = AuditLog::open(&t.0, &k);
    let b = log
        .begin(
            10,
            "s1",
            "node",
            "node__pin_add",
            "action",
            Verdict::Ask,
            b"{}",
        )
        .expect("begin");
    // The begin record is on disk before the call runs.
    assert_eq!(lines(&t).len(), 1);
    let first: Line = serde_json::from_str(&lines(&t)[0]).expect("json");
    assert_eq!(first.record.phase, Phase::Begin);
    assert_eq!(first.record.verdict, Verdict::Ask);
    assert_eq!(first.record.prev_sha256, GENESIS_PREV);
    log.end(12, b, "declined").expect("end");
    let second: Line = serde_json::from_str(&lines(&t)[1]).expect("json");
    assert_eq!(second.record.phase, Phase::End);
    assert_eq!(second.record.begin_seq, Some(b));
    assert_eq!(second.record.outcome.as_deref(), Some("declined"));
    assert_eq!(second.record.tool, "node__pin_add");
    // The record's prev_sha256 equals the previous line's hash.
    assert_eq!(
        second.record.prev_sha256,
        sha256_hex(lines(&t)[0].as_bytes())
    );
    assert_eq!(verify(&t.file(), &k), Ok(2));
}

#[test]
fn chain_breaks_on_edit() {
    let t = Tmp::new();
    let k = MemKeyring::default();
    let log = AuditLog::open(&t.0, &k);
    for _ in 0..3 {
        call(&log, b"{}");
    }
    let mut l = lines(&t);
    // Line 3 is the second call's end record.
    assert!(l[3].contains("\"ok\""));
    l[3] = l[3].replace("\"ok\"", "\"error\"");
    std::fs::write(t.file(), l.join("\n") + "\n").expect("write");
    assert_eq!(
        verify(&t.file(), &k),
        Err(AuditError::Broken { first_bad_seq: 3 })
    );
    // An open log that does not verify refuses every write, so the gateway refuses the call.
    let reopened = AuditLog::open(&t.0, &k);
    assert_eq!(
        reopened.begin(20, "s1", "node", "t", "read", Verdict::Allow, b""),
        Err(AuditError::Broken { first_bad_seq: 3 })
    );
}

#[test]
fn removed_or_reordered_lines_break_the_chain() {
    let t = Tmp::new();
    let k = MemKeyring::default();
    let log = AuditLog::open(&t.0, &k);
    for _ in 0..2 {
        call(&log, b"{}");
    }
    let l = lines(&t);
    let removed = [l[0].clone(), l[2].clone(), l[3].clone()];
    std::fs::write(t.file(), removed.join("\n") + "\n").expect("write");
    assert_eq!(
        verify(&t.file(), &k),
        Err(AuditError::Broken { first_bad_seq: 1 })
    );
    let swapped = [l[0].clone(), l[2].clone(), l[1].clone(), l[3].clone()];
    std::fs::write(t.file(), swapped.join("\n") + "\n").expect("write");
    assert_eq!(
        verify(&t.file(), &k),
        Err(AuditError::Broken { first_bad_seq: 1 })
    );
}

#[test]
fn signature_verifies() {
    let t = Tmp::new();
    let k = MemKeyring::default();
    call(&AuditLog::open(&t.0, &k), b"{}");
    assert_eq!(verify(&t.file(), &k), Ok(2));
    // Under another key (another install's keyring) nothing verifies.
    let other = MemKeyring::default();
    assert_eq!(
        verify(&t.file(), &other),
        Err(AuditError::Broken { first_bad_seq: 0 })
    );
    // A record rewritten with a recomputed hash chain but no key fails on its MAC.
    let mut l: Line = serde_json::from_str(&lines(&t)[0]).expect("json");
    l.record.tool = "node__admin".into();
    std::fs::write(t.file(), serde_json::to_string(&l).expect("json") + "\n").expect("write");
    assert_eq!(
        verify(&t.file(), &k),
        Err(AuditError::Broken { first_bad_seq: 0 })
    );
}

#[test]
fn audit_unwritable_refuses_call() {
    let t = Tmp::new();
    let k = MemKeyring::default();
    let log = AuditLog::open(&t.0, &k);
    assert_eq!(log.refused(), None);
    // The log's file is replaced by a folder: no record can be written.
    std::fs::create_dir_all(t.file()).expect("mkdir");
    let r = log.begin(10, "s1", "node", "t", "action", Verdict::Allow, b"{}");
    assert!(matches!(r, Err(AuditError::Write(_))), "{r:?}");
    // And it stays refused: nothing can chain after a write that may be partial.
    assert!(log.refused().is_some());
    std::fs::remove_dir_all(t.file()).expect("rm");
    assert!(log
        .begin(11, "s1", "node", "t", "action", Verdict::Allow, b"{}")
        .is_err());
}

#[test]
fn args_stored_as_digest_only() {
    let t = Tmp::new();
    let k = MemKeyring::default();
    let args = br#"{"note":"VERY-PRIVATE-ARGUMENT-TEXT"}"#;
    call(&AuditLog::open(&t.0, &k), args);
    let text = std::fs::read_to_string(t.file()).expect("read");
    assert!(!text.contains("VERY-PRIVATE-ARGUMENT-TEXT"), "{text}");
    assert!(text.contains(&sha256_hex(args)));
    // A long outcome is cut, so no tool output fits.
    let log = AuditLog::open(&t.0, &k);
    let b = log
        .begin(1, "s", "node", "t", "read", Verdict::Allow, b"")
        .expect("begin");
    log.end(2, b, &"x".repeat(1000)).expect("end");
    let last: Line = serde_json::from_str(lines(&t).last().expect("line")).expect("json");
    assert_eq!(last.record.outcome.map(|o| o.len()), Some(OUTCOME_MAX));
}

#[test]
fn record_fields_are_a_closed_set() {
    let t = Tmp::new();
    let k = MemKeyring::default();
    call(&AuditLog::open(&t.0, &k), b"{}");
    let mut v: serde_json::Value = serde_json::from_str(&lines(&t)[0]).expect("json");
    v["record"]["result"] = serde_json::json!("tool output");
    assert!(serde_json::from_value::<Line>(v).is_err());
}

#[test]
fn end_without_begin_is_refused() {
    let t = Tmp::new();
    let k = MemKeyring::default();
    let log = AuditLog::open(&t.0, &k);
    assert_eq!(log.end(1, 7, "ok"), Err(AuditError::UnknownBegin(7)));
    let b = log
        .begin(1, "s", "node", "t", "read", Verdict::Deny, b"")
        .expect("begin");
    log.end(2, b, "denied").expect("end");
    assert_eq!(
        log.end(3, b, "ok"),
        Err(AuditError::UnknownBegin(b)),
        "one end per begin"
    );
}

#[test]
fn a_reopened_log_continues_the_chain() {
    let t = Tmp::new();
    let k = MemKeyring::default();
    call(&AuditLog::open(&t.0, &k), b"{}");
    let again = AuditLog::open(&t.0, &k);
    assert_eq!(call(&again, b"{}"), 2);
    assert_eq!(verify(&t.file(), &k), Ok(4));
}
