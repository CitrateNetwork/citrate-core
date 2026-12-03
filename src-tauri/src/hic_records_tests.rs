//! HUP-S2.6 (core): the HIC outbox, its export to the sidecar's `POST /records/core`, and the
//! events core records.
//!
//! BDD map (US-7.2 AC1, "local decision records for every HIC-1/2 event"):
//! - The outbox is hash-chained and tamper-evident: `appends_chain_and_a_tampered_line_fails_closed`.
//! - Export copies every record once, in order, in the sidecar's wire form, and keeps the cursor on
//!   a failure: `export_sends_each_record_once_and_keeps_the_cursor_on_failure`.
//! - Bounds (pending owner sign-off): `too_many_unexported_records_fail_closed`,
//!   `compaction_keeps_the_chain_verifiable`.
//! - The rules match the sidecar's: `validation_matches_the_sidecar_rules`.
//! - Event mapping: `escalation_spend_is_hic2_inside_the_budget_and_hic1_when_confirmed`,
//!   `approval_cards_are_the_only_webview_kinds`.

use super::*;
use std::sync::Mutex as StdMutex;

struct FakeLink {
    posts: StdMutex<Vec<(String, serde_json::Value)>>,
    status: StdMutex<u16>,
}

impl FakeLink {
    fn new(status: u16) -> Self {
        FakeLink {
            posts: StdMutex::new(Vec::new()),
            status: StdMutex::new(status),
        }
    }
    fn sent_ids(&self) -> Vec<u64> {
        self.posts
            .lock()
            .unwrap()
            .iter()
            .flat_map(|(_, b)| {
                b["records"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| r["recordId"].as_u64().unwrap())
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

impl SidecarLink for FakeLink {
    fn get(&self, _path: &str) -> Result<(u16, String), String> {
        Err("unused".into())
    }
    fn post(&self, path: &str, body: &str) -> Result<(u16, String), String> {
        self.posts
            .lock()
            .unwrap()
            .push((path.to_string(), serde_json::from_str(body).unwrap()));
        let s = *self.status.lock().unwrap();
        Ok((
            s,
            r#"{"error":"the records could not be written"}"#.to_string(),
        ))
    }
}

/// A fresh folder, removed when dropped.
struct TempDir(std::path::PathBuf);
impl TempDir {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn tempdir() -> TempDir {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let p = std::env::temp_dir().join(format!(
        "core-hic-outbox-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    TempDir(p)
}

fn outbox() -> (TempDir, HicOutbox) {
    let d = tempdir();
    let o = HicOutbox::new(d.path().join(OUTBOX_DIR));
    (d, o)
}

#[test]
fn appends_chain_and_a_tampered_line_fails_closed() {
    let (_d, o) = outbox();
    let a = o
        .append(
            grant_added("/home/m/proj", &["g-1".into(), "g-2".into()]),
            10,
        )
        .unwrap();
    let b = o.append(grant_revoked("g-1"), 11).unwrap();
    assert_eq!((a.record_id, b.record_id), (1, 2));
    assert_eq!(a.prev_hash, GENESIS);
    assert_eq!(b.prev_hash, a.hash);
    assert_eq!(o.records().unwrap().len(), 2);

    // Edit the first record's subject on disk: the chain no longer verifies, and the outbox
    // takes and exports nothing.
    let file = o.dir().join("outbox.jsonl");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replacen("/home/m/proj", "/home/m/other", 1)).unwrap();
    assert!(o.records().unwrap_err().contains("broken"));
    assert!(o.append(grant_reset(), 12).is_err());
    let link = FakeLink::new(200);
    assert!(o.export(&link).is_err());
    assert!(link.posts.lock().unwrap().is_empty());
}

#[test]
fn export_sends_each_record_once_and_keeps_the_cursor_on_failure() {
    let (_d, o) = outbox();
    for i in 0..150u64 {
        o.append(grant_revoked(&format!("g-{i}")), 100 + i).unwrap();
    }
    // The sidecar refuses: nothing advances.
    let bad = FakeLink::new(500);
    assert!(o.export(&bad).unwrap_err().contains("could not be written"));
    assert_eq!(o.exported().unwrap(), 0);
    // No records folder on the sidecar: not configured, nothing advances.
    let off = FakeLink::new(404);
    assert_eq!(o.export(&off).unwrap(), ExportResult::NotConfigured);
    assert_eq!(o.exported().unwrap(), 0);

    let ok = FakeLink::new(200);
    assert_eq!(o.export(&ok).unwrap(), ExportResult::Exported(150));
    assert_eq!(ok.sent_ids(), (1..=150).collect::<Vec<_>>());
    let posts = ok.posts.lock().unwrap().clone();
    assert_eq!(posts.len(), 2, "batches of {EXPORT_BATCH}");
    assert!(posts.iter().all(|(p, _)| p == "/records/core"));
    let first = &posts[0].1["records"][0];
    assert_eq!(first["kind"], "grant.revoked");
    assert_eq!(first["decision"], "approved");
    assert_eq!(first["outcome"], "completed");
    assert_eq!(first["atMs"], 100);
    assert_eq!(first["hash"], o.records().unwrap()[0].hash);
    assert_eq!(o.exported().unwrap(), 150);

    // Nothing new: nothing sent. One more: only it.
    let again = FakeLink::new(200);
    assert_eq!(o.export(&again).unwrap(), ExportResult::Exported(0));
    o.append(grant_reset(), 999).unwrap();
    assert_eq!(o.export(&again).unwrap(), ExportResult::Exported(1));
    assert_eq!(again.sent_ids(), vec![151]);
}

#[test]
fn too_many_unexported_records_fail_closed() {
    let d = tempdir();
    let o = HicOutbox::new(d.path().join(OUTBOX_DIR)).with_bounds(3, 100);
    for i in 0..3 {
        o.append(grant_revoked(&format!("g-{i}")), i).unwrap();
    }
    assert!(o.check_writable().is_err());
    assert!(o.append(grant_reset(), 9).unwrap_err().contains("waiting"));
    o.export(&FakeLink::new(200)).unwrap();
    o.check_writable().unwrap();
    assert_eq!(o.append(grant_reset(), 10).unwrap().record_id, 4);
}

#[test]
fn compaction_keeps_the_chain_verifiable() {
    let d = tempdir();
    let o = HicOutbox::new(d.path().join(OUTBOX_DIR)).with_bounds(1_000, 5);
    for i in 0..12u64 {
        o.append(grant_revoked(&format!("g-{i}")), i).unwrap();
    }
    o.export(&FakeLink::new(200)).unwrap();
    let kept = o.records().unwrap();
    assert_eq!(kept.len(), 5);
    assert_eq!(kept[0].record_id, 8);
    // The chain continues from the base line.
    let next = o.append(grant_reset(), 50).unwrap();
    assert_eq!(next.record_id, 13);
    assert_eq!(next.prev_hash, kept[4].hash);
    assert_eq!(o.records().unwrap().len(), 6);
    let link = FakeLink::new(200);
    o.export(&link).unwrap();
    assert_eq!(link.sent_ids(), vec![13]);
}

#[test]
fn validation_matches_the_sidecar_rules() {
    let mut ev = grant_revoked("g-1");
    ev.decision = "auto_within_budget".into();
    assert!(
        validate(&ev).is_err(),
        "HIC-2 is only an escalation within budget"
    );
    let mut ev = grant_revoked("g-1");
    ev.decision = "denied".into();
    assert!(
        validate(&ev).is_err(),
        "a grant change is the member's approval"
    );
    let mut ev = grant_revoked("g-1");
    ev.kind = "wallet.sweep".into();
    assert!(validate(&ev).is_err());
    let ev = card_event("agent.tool_approval", "denied", "fs_write", "").unwrap();
    assert_eq!(ev.outcome, None);
    let mut bad = ev.clone();
    bad.outcome = Some("completed".into());
    assert!(validate(&bad).is_err(), "a denial has no outcome");
    let mut bad = ev;
    bad.evidence.push(HicEvidence {
        kind: "x".into(),
        uri: "y".into(),
        digest: Some("0x12".into()),
    });
    assert!(validate(&bad).is_err());
    // A refused event is never stored.
    let (_d, o) = outbox();
    let mut ev = grant_reset();
    ev.kind = "nope".into();
    assert!(o.append(ev, 1).is_err());
    assert!(o.records().unwrap().is_empty());
}

fn spend(mode: crate::escalation::Mode, outcome: &str) -> crate::escalation::SpendRecord {
    crate::escalation::SpendRecord {
        escalation_id: "esc-1".into(),
        endpoint_id: "ep-1".into(),
        destination: "api.provider.example".into(),
        quoted_micros: 2_000,
        charged_micros: 1_500,
        mode,
        outcome: outcome.into(),
        usage_reported: true,
        exceeded_quote: false,
        at_ms: 5,
    }
}

#[test]
fn escalation_spend_is_hic2_inside_the_budget_and_hic1_when_confirmed() {
    use crate::escalation::Mode;
    let e = escalation_spent(&spend(Mode::Budget, "answered"));
    assert_eq!(
        (e.decision.as_str(), e.outcome.as_deref()),
        ("auto_within_budget", Some("completed"))
    );
    validate(&e).unwrap();
    let e = escalation_spent(&spend(Mode::Confirmed, "not_sent"));
    assert_eq!(
        (e.decision.as_str(), e.outcome.as_deref()),
        ("approved", Some("failed"))
    );
    let e = escalation_spent(&spend(Mode::Confirmed, "failed"));
    assert_eq!(e.outcome.as_deref(), Some("outcome_unknown"));
    assert!(e.subject.contains("esc-1"));
}

#[test]
fn approval_cards_are_the_only_webview_kinds() {
    for kind in [
        "grant.revoked",
        "escalation.spend",
        "grant.full_access_confirmed",
    ] {
        assert!(card_event(kind, "approved", "x", "y").is_err(), "{kind}");
    }
    assert!(card_event("ceremony.approval", "auto_within_budget", "x", "").is_err());
    let ev = card_event("ceremony.approval", "approved", "Send 1 SALT", "").unwrap();
    assert!(ev.reason.contains("approval card"));
    assert!(card_event("ceremony.approval", "approved", "", "").is_err());
}

#[test]
fn the_record_command_is_async_off_main_and_only_in_the_main_window_acl() {
    let src = include_str!("hic_records.rs");
    assert!(src.contains("pub async fn hic_record_decision"));
    assert!(src.contains("crate::blocking::off_main"));
    let acl = crate::commands::acl_source();
    assert!(acl.contains("\"hic_record_decision\""));
    let lib = crate::commands::registry_source();
    assert!(lib.contains("hic_records::hic_record_decision"));
    let popout = include_str!("../capabilities/popout.json");
    assert!(
        !popout.contains("hic_record_decision"),
        "pop-outs stay least-privilege"
    );
}

#[test]
fn long_and_multibyte_subjects_still_make_valid_records() {
    let root = format!("/home/m/{}", "é".repeat(400));
    let ev = grant_added(&root, &["g-1".into()]);
    assert!(ev.subject.len() <= 300);
    validate(&ev).unwrap();
    let ev = card_event(
        "ceremony.approval",
        "approved",
        &"ü".repeat(300),
        &"\u{7}x".repeat(300),
    )
    .unwrap();
    assert!(ev.subject.len() <= 300 && ev.reason.len() <= 400);
    assert!(!ev.reason.contains('\u{7}'));
    let (_d, o) = outbox();
    o.append(grant_revoked(&"g".repeat(500)), 1).unwrap();
}

/// 0.5.4: the Records view reads the outbox back newest first, capped, and a broken chain is an
/// error rather than a shorter list.
#[test]
fn recent_reads_newest_first_capped_and_fails_closed_on_a_broken_chain() {
    let (_d, o) = outbox();
    assert!(
        o.recent(10).unwrap().is_empty(),
        "an empty outbox is an empty list"
    );
    o.append(grant_added("/home/m/a", &["g-1".into()]), 10)
        .unwrap();
    o.append(grant_revoked("g-1"), 11).unwrap();
    o.append(grant_reset(), 12).unwrap();
    let r = o.recent(2).unwrap();
    assert_eq!(
        r.iter().map(|x| x.record_id).collect::<Vec<_>>(),
        vec![3, 2]
    );
    assert_eq!(r[0].event.kind, "grant.reset");
    let file = o.dir().join("outbox.jsonl");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replacen("/home/m/a", "/home/m/b", 1)).unwrap();
    assert!(o.recent(10).unwrap_err().contains("broken"));
}

// ---- #1006 (L0 seam for L2-WP04): the HIC engine's record kinds ----

fn hic_event(kind: &str, decision: &str, outcome: Option<&str>) -> HicEvent {
    HicEvent {
        kind: kind.to_string(),
        decision: decision.to_string(),
        subject: "session s1".to_string(),
        reason: "HIC-2: inside the sandbox and the session worktree".to_string(),
        outcome: outcome.map(str::to_string),
        outcome_detail: None,
        evidence: Vec::new(),
    }
}

#[test]
fn the_hic_engine_kinds_validate_with_their_decisions_only() {
    for d in [
        "auto_read_only",
        "auto_within_budget",
        "auto_in_sandbox",
        "approved",
    ] {
        validate(&hic_event("hic.decision", d, None)).unwrap_or_else(|e| panic!("{d}: {e}"));
    }
    validate(&hic_event("hic.decision", "denied", None)).expect("a denial");
    validate(&hic_event(
        "hic.level_changed",
        "approved",
        Some("completed"),
    ))
    .expect("a level change");
    validate(&hic_event("hic.quarantine", "approved", Some("completed"))).expect("a quarantine");
    // A level change and a quarantine are Core's own, recorded as approved; nothing else.
    for kind in ["hic.level_changed", "hic.quarantine"] {
        for d in [
            "denied",
            "auto_read_only",
            "auto_within_budget",
            "auto_in_sandbox",
        ] {
            assert!(validate(&hic_event(kind, d, None)).is_err(), "{kind} {d}");
        }
    }
    // The engine's automatic bases belong to hic.decision only.
    for d in ["auto_read_only", "auto_in_sandbox"] {
        let mut ev = grant_revoked("g-1");
        ev.decision = d.into();
        assert!(validate(&ev).is_err(), "grant.revoked {d}");
        let mut ev = hic_event("escalation.spend", d, None);
        ev.outcome = None;
        assert!(validate(&ev).is_err(), "escalation.spend {d}");
    }
    // The shared rules still hold: a denial has no outcome, and an unknown spelling is refused.
    assert!(validate(&hic_event("hic.decision", "denied", Some("completed"))).is_err());
    assert!(validate(&hic_event("hic.Decision", "auto_read_only", None)).is_err());
    assert!(validate(&hic_event("hic.decision", "auto_read_only ", None)).is_err());
}

#[test]
fn the_outbox_stores_and_exports_the_hic_engine_kinds() {
    let (_d, o) = outbox();
    o.append(hic_event("hic.decision", "auto_in_sandbox", None), 1)
        .expect("decision");
    o.append(
        hic_event("hic.level_changed", "approved", Some("completed")),
        2,
    )
    .expect("level");
    o.append(
        hic_event("hic.quarantine", "approved", Some("completed")),
        3,
    )
    .expect("quarantine");
    let link = FakeLink::new(200);
    assert_eq!(o.export(&link), Ok(ExportResult::Exported(3)));
    assert_eq!(link.sent_ids(), vec![1, 2, 3]);
}

#[test]
fn the_webview_cannot_write_the_hic_engine_kinds() {
    for kind in ["hic.decision", "hic.level_changed", "hic.quarantine"] {
        for d in ["approved", "auto_read_only", "auto_in_sandbox"] {
            assert!(card_event(kind, d, "x", "y").is_err(), "{kind} {d}");
        }
    }
}

// ---- L0-WP01t: the HIC-2 envelope records (L0 seam for L2-WP05, #1155 / #1161) ----
// The member grants or revokes an envelope (approved); each use inside one is recorded before the
// effect runs (auto_within_budget). The pinned sidecar (citrate-agent-runtime 7b8d06ff, #117) takes
// the same kinds and decisions in `kind_rule`.

#[test]
fn the_envelope_kinds_validate_with_their_decisions_only() {
    validate(&hic_event(
        "hic.envelope_granted",
        "approved",
        Some("completed"),
    ))
    .expect("a grant");
    validate(&hic_event(
        "hic.envelope_revoked",
        "approved",
        Some("completed"),
    ))
    .expect("a revoke");
    validate(&hic_event("hic.envelope_used", "auto_within_budget", None)).expect("a use");
    for kind in ["hic.envelope_granted", "hic.envelope_revoked"] {
        for d in [
            "denied",
            "auto_read_only",
            "auto_within_budget",
            "auto_in_sandbox",
        ] {
            assert!(validate(&hic_event(kind, d, None)).is_err(), "{kind} {d}");
        }
    }
    // A use is never the member's own answer, and never a read or a sandbox basis.
    for d in ["approved", "denied", "auto_read_only", "auto_in_sandbox"] {
        assert!(
            validate(&hic_event("hic.envelope_used", d, None)).is_err(),
            "hic.envelope_used {d}"
        );
    }
    assert!(validate(&hic_event("hic.envelope_grant", "approved", None)).is_err());
    assert!(validate(&hic_event("hic.Envelope_used", "auto_within_budget", None)).is_err());
}

#[test]
fn the_outbox_stores_and_exports_the_envelope_kinds_and_never_drops_a_use() {
    let (_d, o) = outbox();
    let o = o.with_read_cap(1);
    o.append(
        hic_event("hic.envelope_granted", "approved", Some("completed")),
        1,
    )
    .expect("grant");
    for n in 0..3 {
        o.append(
            hic_event("hic.envelope_used", "auto_within_budget", None),
            2 + n,
        )
        .expect("use");
    }
    o.append(
        hic_event("hic.envelope_revoked", "approved", Some("completed")),
        9,
    )
    .expect("revoke");
    // The read cap drops only recorded reads; every use stays.
    assert_eq!(o.records().expect("verifies").len(), 5);
    let link = FakeLink::new(200);
    assert_eq!(o.export(&link), Ok(ExportResult::Exported(5)));
    assert_eq!(link.sent_ids(), vec![1, 2, 3, 4, 5]);
}

#[test]
fn the_webview_cannot_write_the_envelope_kinds() {
    for kind in [
        "hic.envelope_granted",
        "hic.envelope_revoked",
        "hic.envelope_used",
    ] {
        for d in ["approved", "auto_within_budget"] {
            assert!(card_event(kind, d, "x", "y").is_err(), "{kind} {d}");
        }
    }
}

// ---- #1038 outbox bound for recorded reads (owner 2026-11-29, L0 with L2) ----
// Every HIC-0 read the engine allows is recorded (hic.decision, auto_read_only). Reads must never
// crowd out the records that hold a member's decisions: at most MAX_UNEXPORTED_READS reads wait
// for export, and past that the OLDEST waiting read is dropped. No other record is ever dropped.

fn read_event(n: u64) -> HicEvent {
    let mut ev = hic_event("hic.decision", "auto_read_only", None);
    ev.subject = format!("FsRead in session s1 by codex: read {n}");
    ev
}

fn kinds_and_subjects(o: &HicOutbox) -> Vec<(u64, String, String)> {
    o.records()
        .expect("the chain verifies")
        .into_iter()
        .map(|r| (r.record_id, r.event.decision, r.event.subject))
        .collect()
}

#[test]
fn past_the_read_cap_the_oldest_waiting_read_is_dropped_and_grants_stay() {
    let (_d, o) = outbox();
    let o = o.with_read_cap(3);
    o.append(grant_revoked("g-1"), 1).expect("grant");
    for n in 1..=3 {
        o.append(read_event(n), 1 + n).expect("read");
    }
    o.append(grant_reset(), 10).expect("grant");
    o.append(read_event(4), 11)
        .expect("a fourth read drops the oldest");
    let got = kinds_and_subjects(&o);
    let subjects: Vec<&str> = got.iter().map(|(_, _, s)| s.as_str()).collect();
    assert!(
        !subjects.iter().any(|s| s.ends_with("read 1")),
        "{subjects:?}"
    );
    for n in 2..=4 {
        assert!(
            subjects.iter().any(|s| s.ends_with(&format!("read {n}"))),
            "{subjects:?}"
        );
    }
    // Both grant records stay; ids only grow (the dropped read leaves a gap), and the chain verifies.
    assert_eq!(got.iter().filter(|(_, d, _)| d == "approved").count(), 2);
    let ids: Vec<u64> = got.iter().map(|(id, _, _)| *id).collect();
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "{ids:?}");
    assert_eq!(ids, vec![1, 3, 4, 5, 6], "the new read takes the next id");
    let link = FakeLink::new(200);
    assert_eq!(o.export(&link), Ok(ExportResult::Exported(5)));
    assert_eq!(link.sent_ids(), vec![1, 3, 4, 5, 6]);
}

#[test]
fn an_exported_read_is_never_dropped() {
    let (_d, o) = outbox();
    let o = o.with_read_cap(2);
    o.append(read_event(1), 1).expect("read");
    o.export(&FakeLink::new(200)).expect("export");
    for n in 2..=4 {
        o.append(read_event(n), n).expect("read");
    }
    let subjects: Vec<String> = kinds_and_subjects(&o)
        .into_iter()
        .map(|(_, _, s)| s)
        .collect();
    assert!(
        subjects[0].ends_with("read 1"),
        "exported records are already anchored: {subjects:?}"
    );
    assert!(
        !subjects.iter().any(|s| s.ends_with("read 2")),
        "{subjects:?}"
    );
    assert_eq!(subjects.len(), 3);
}

#[test]
fn reads_never_starve_grant_records() {
    let (_d, o) = outbox();
    let o = o.with_bounds(5, RETAIN_EXPORTED).with_read_cap(2);
    for n in 1..=50 {
        o.append(read_event(n), n)
            .expect("reads keep being recorded");
    }
    for _ in 0..3 {
        o.append(grant_reset(), 100)
            .expect("a grant change still records");
    }
    // The bound still holds for the member's own records, fail closed.
    assert!(o.append(grant_reset(), 101).is_err());
    assert!(o.check_writable().is_err());
    // A read at the cap replaces the oldest waiting read, so it still fits.
    o.append(read_event(51), 102)
        .expect("the oldest read makes room");
    assert!(o.append(grant_reset(), 103).is_err());
    // With no waiting read to drop, a read is refused like any record (the engine denies it).
    let (_d2, full) = outbox();
    let full = full.with_bounds(3, RETAIN_EXPORTED).with_read_cap(2);
    for _ in 0..3 {
        full.append(grant_reset(), 1).expect("grant");
    }
    assert!(full.append(read_event(1), 2).is_err());
}

#[test]
fn the_read_cap_is_a_published_bound() {
    const { assert!(MAX_UNEXPORTED_READS == 1_000) };
    const { assert!(MAX_UNEXPORTED_READS < MAX_UNEXPORTED / 2) };
}
