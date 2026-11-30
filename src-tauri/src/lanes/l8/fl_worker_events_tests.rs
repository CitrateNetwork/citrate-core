// L8-WP06a: the worker's events file read from a cursor, across truncation and a new run, with
// cut and foreign lines skipped. Written red-first.
//
// The lines are in the exact form citrate-compute-pool's `WorkerEventLog::emit` writes
// (`serde_json::to_vec(&WorkerEvent)` + '\n', camelCase, `leaseId`/`deltaHash` omitted when
// absent, as its `events.rs` tests assert).

use super::*;

const ROUND: &str = "0x1111111111111111111111111111111111111111111111111111111111111111";

fn line(seq: u64, kind: &str) -> String {
    let round = if kind == "registered" {
        "null".to_string()
    } else {
        format!("\"{ROUND}\"")
    };
    format!("{{\"seq\":{seq},\"at\":{},\"roundId\":{round},\"kind\":\"{kind}\",\"detail\":\"{kind} step\"}}\n", 1_796_000_000_000u64 + seq)
}

fn run(from: u64, kinds: &[&str]) -> String {
    kinds
        .iter()
        .enumerate()
        .map(|(i, k)| line(from + i as u64, k))
        .collect()
}

fn seqs(p: &EventsPage) -> Vec<u64> {
    p.events.iter().map(|e| e.seq).collect()
}

fn tmpfile(tag: &str) -> std::path::PathBuf {
    let mut r = [0u8; 8];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut r);
    let d = std::env::temp_dir().join(format!("l8-worker-events-{tag}-{}", hex::encode(r)));
    std::fs::create_dir_all(&d).unwrap();
    d.join("events.jsonl")
}

#[test]
fn worker_lines_parse_exactly() {
    let text = format!(
        "{}{}",
        line(1, "registered"),
        "{\"seq\":2,\"at\":5,\"roundId\":\"0xab\",\"kind\":\"submitted\",\"detail\":\"sent\",\"leaseId\":\"l-1\",\"deltaHash\":\"0xcd\"}\n"
    );
    let p = page_from_text(&text, false, 0);
    assert_eq!(seqs(&p), vec![1, 2]);
    assert_eq!(p.events[0].kind, WorkerEventKind::Registered);
    assert_eq!(p.events[0].round_id, None);
    assert_eq!(p.events[1].lease_id.as_deref(), Some("l-1"));
    assert_eq!(p.events[1].delta_hash.as_deref(), Some("0xcd"));
    // Serialized back in the TS shape.
    let v = serde_json::to_value(&p.events[1]).unwrap();
    assert_eq!(v["roundId"], "0xab");
    assert_eq!(v["kind"], "submitted");
    assert_eq!(p.next_seq, 2);
    assert!(!p.restarted);
}

#[test]
fn only_events_after_the_cursor() {
    let text = run(1, &["registered", "leased", "trained", "submitted"]);
    let p = page_from_text(&text, false, 2);
    assert_eq!(seqs(&p), vec![3, 4]);
    assert_eq!(p.next_seq, 4);
    let none = page_from_text(&text, false, 4);
    assert!(none.events.is_empty());
    assert_eq!(none.next_seq, 4);
}

#[test]
fn events_tail_survives_truncation() {
    let path = tmpfile("trunc");
    std::fs::write(&path, run(1, &["registered", "leased", "trained"])).unwrap();
    let first = read_events(&path, 0).unwrap();
    assert_eq!(first.next_seq, 3);
    // Core truncates the consumed lines while the worker runs; the worker continues at 4.
    std::fs::write(&path, run(4, &["submitted", "verified"])).unwrap();
    let after = read_events(&path, first.next_seq).unwrap();
    assert_eq!(seqs(&after), vec![4, 5]);
    assert!(!after.restarted);
    // A fresh run after core truncated the file to empty starts again at 1.
    std::fs::write(&path, run(1, &["registered", "leased"])).unwrap();
    let fresh = read_events(&path, after.next_seq).unwrap();
    assert!(fresh.restarted);
    assert_eq!(seqs(&fresh), vec![1, 2]);
    assert_eq!(fresh.next_seq, 2);
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}

#[test]
fn a_restart_returns_only_the_newest_run() {
    // Two runs left in one file (the first run's lines were not truncated), cursor from run one.
    let text = format!(
        "{}{}",
        run(7, &["leased", "stopped"]),
        run(1, &["registered"])
    );
    let p = page_from_text(&text, false, 8);
    assert!(p.restarted);
    assert_eq!(seqs(&p), vec![1]);
    let empty = page_from_text("", false, 8);
    assert!(!empty.restarted);
    assert_eq!(empty.next_seq, 8);
}

#[test]
fn cut_partial_and_foreign_lines_are_skipped() {
    let full = run(1, &["registered", "leased", "trained"]);
    // A line still being written (no newline yet) is not read.
    let writing = format!("{full}{{\"seq\":4,\"at\":1,\"roundId\":null,\"kin");
    assert_eq!(seqs(&page_from_text(&writing, false, 0)), vec![1, 2, 3]);
    // Even a last line that is whole JSON is held until its newline arrives.
    let no_newline = full.trim_end_matches('\n');
    assert_eq!(seqs(&page_from_text(no_newline, false, 0)), vec![1, 2]);
    // The tail window cut the first line.
    let cut = &full[10..];
    assert_eq!(seqs(&page_from_text(cut, true, 0)), vec![2, 3]);
    // Unknown fields or kinds are not this worker's events.
    let foreign = format!(
        "{full}{{\"seq\":4,\"at\":1,\"roundId\":null,\"kind\":\"paid\",\"detail\":\"x\"}}\n{{\"seq\":5,\"at\":1,\"roundId\":null,\"kind\":\"leased\",\"detail\":\"x\",\"amount\":9}}\n"
    );
    assert_eq!(seqs(&page_from_text(&foreign, false, 0)), vec![1, 2, 3]);
}

#[test]
fn detail_is_cleaned_and_capped() {
    let long = "a".repeat(MAX_DETAIL_CHARS + 50);
    let text = format!(
        "{{\"seq\":1,\"at\":1,\"roundId\":null,\"kind\":\"declined\",\"detail\":\"on battery\\u202e\\u0007 now\"}}\n{{\"seq\":2,\"at\":1,\"roundId\":null,\"kind\":\"declined\",\"detail\":\"{long}\"}}\n"
    );
    let p = page_from_text(&text, false, 0);
    assert_eq!(p.events[0].detail, "on battery now");
    assert_eq!(p.events[1].detail.chars().count(), MAX_DETAIL_CHARS);
}

#[test]
fn reads_are_bounded() {
    let kinds: Vec<&str> = std::iter::once("registered")
        .chain(std::iter::repeat("leased").take(MAX_EVENTS + 20))
        .collect();
    let p = page_from_text(&run(1, &kinds), false, 0);
    assert_eq!(p.events.len(), MAX_EVENTS);
    assert_eq!(p.events.last().unwrap().seq, (MAX_EVENTS + 21) as u64);
    assert_eq!(p.next_seq, (MAX_EVENTS + 21) as u64);
    // Only the file's tail is read: a large file still parses its newest lines.
    let path = tmpfile("tail");
    let big: Vec<&str> = std::iter::repeat("leased").take(6000).collect();
    std::fs::write(&path, run(1, &big)).unwrap();
    assert!(std::fs::metadata(&path).unwrap().len() > MAX_TAIL_BYTES);
    let tail = read_events(&path, 5990).unwrap();
    assert_eq!(seqs(&tail), (5991..=6000).collect::<Vec<u64>>());
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}

#[test]
fn a_missing_file_is_no_events_yet() {
    let p = read_events(Path::new("/nonexistent/l8-worker-events/events.jsonl"), 3).unwrap();
    assert!(p.events.is_empty());
    assert_eq!(p.next_seq, 3);
}
