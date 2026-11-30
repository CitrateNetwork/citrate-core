//! What the member's training worker did, read from its events file (L8-WP06a, AR-E11.2).
//!
//! **Data source.** The device worker in managed mode appends one JSON line per step to the
//! events file its config names (`eventsFile`, under `<app data>/fl-worker/`): citrate-compute-pool
//! `training-worker/src/events.rs` `WorkerEventLog`, L8-WP22. Each line is one [`WorkerEvent`]
//! (lane L8 3.1): `seq` rises by one per line, `at` is Unix milliseconds. The worker only
//! appends, with one `write` per line. A new worker process continues from the last `seq` left
//! in the file; core truncates the file to empty before it starts a worker for a fresh run, and
//! that run starts again at 1 with `registered`.
//!
//! **Reading.** Only the last [`MAX_TAIL_BYTES`] of the file are read, and at most
//! [`MAX_EVENTS`] events are returned, oldest first. A line that is not a complete event (a line
//! cut by the tail window, a line being written, a line with an unknown field or kind) is
//! skipped, never guessed at. Events after the caller's cursor (`since_seq`) are returned. If the
//! last event's `seq` is below the cursor, a new run started since the cursor was taken, so the
//! events of that run (from its last `registered`) are returned and the caller moves its cursor
//! back ([`EventsPage::restarted`]). The supervisor also sets the cursor to 0 itself when it
//! truncates the file and starts a fresh run, since a new run that already passed the old cursor
//! cannot be told apart from the old one here.
//!
//! The worker's text (`detail`) is shown to the member and may reach the agent, so control and
//! invisible characters are stripped (`fl_catalog::is_invisible`) and it is cut to
//! [`MAX_DETAIL_CHARS`]. The `fl_worker_events` command and the `fl://worker-event` emit come
//! with the supervisor (WP06b); until then nothing outside the tests calls this module, hence the
//! `dead_code` allowance below.

#![cfg_attr(not(test), allow(dead_code))]

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::fl_catalog::is_invisible;

/// Bytes read from the end of the events file.
pub const MAX_TAIL_BYTES: u64 = 256 * 1024;
/// Events returned by one read.
pub const MAX_EVENTS: usize = 500;
/// Longest `detail` shown (the worker writes at most 1024).
pub const MAX_DETAIL_CHARS: usize = 1024;

/// What happened, in the words core shows (`WorkerEventKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkerEventKind {
    Registered,
    Leased,
    Declined,
    Trained,
    Submitted,
    Verified,
    Rejected,
    Stopped,
}

/// One line of the events file (lane L8 3.1 `WorkerEvent`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkerEvent {
    pub seq: u64,
    pub at: u64,
    pub round_id: Option<String>,
    pub kind: WorkerEventKind,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta_hash: Option<String>,
}

/// One read of the events file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventsPage {
    pub events: Vec<WorkerEvent>,
    /// The cursor for the next read: the newest `seq` returned, or the caller's when none was.
    pub next_seq: u64,
    /// The file restarted at a lower `seq` than the cursor (a new run); `events` is that run's.
    pub restarted: bool,
}

fn clean(e: &mut WorkerEvent) {
    e.detail = e
        .detail
        .chars()
        .filter(|c| !c.is_control() && !is_invisible(*c))
        .take(MAX_DETAIL_CHARS)
        .collect();
}

/// The complete events in `text`, in file order. A cut first line (`cut_head`) and a last line
/// with no newline are dropped.
fn parse_lines(text: &str, cut_head: bool) -> Vec<WorkerEvent> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    // The piece after the last newline is a line still being written (or empty).
    lines.pop();
    if cut_head && !lines.is_empty() {
        lines.remove(0);
    }
    lines
        .into_iter()
        .filter_map(|l| serde_json::from_str::<WorkerEvent>(l).ok())
        .map(|mut e| {
            clean(&mut e);
            e
        })
        .collect()
}

/// The events after `since_seq` in `text` (see the module header).
pub fn page_from_text(text: &str, cut_head: bool, since_seq: u64) -> EventsPage {
    let all = parse_lines(text, cut_head);
    // The worker only appends, so the last line is its newest event.
    let newest = all.last().map(|e| e.seq);
    let (mut events, restarted) = if newest.is_some_and(|n| n < since_seq) {
        let start = all
            .iter()
            .rposition(|e| e.kind == WorkerEventKind::Registered)
            .unwrap_or(0);
        (all[start..].to_vec(), true)
    } else {
        (
            all.into_iter().filter(|e| e.seq > since_seq).collect(),
            false,
        )
    };
    if events.len() > MAX_EVENTS {
        events.drain(..events.len() - MAX_EVENTS);
    }
    let next_seq = match events.last() {
        Some(e) => e.seq,
        None if restarted => 0,
        None => since_seq,
    };
    EventsPage {
        events,
        next_seq,
        restarted,
    }
}

/// Read the events after `since_seq` from the events file at `path`. A missing file is no
/// events yet (the worker has not started).
pub fn read_events(path: &Path, since_seq: u64) -> Result<EventsPage, String> {
    let mut f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(page_from_text("", false, since_seq))
        }
        Err(e) => return Err(format!("the worker's events file cannot be read: {e}")),
    };
    let len = f
        .metadata()
        .map_err(|e| format!("the worker's events file cannot be read: {e}"))?
        .len();
    let start = len.saturating_sub(MAX_TAIL_BYTES);
    f.seek(SeekFrom::Start(start))
        .map_err(|e| format!("the worker's events file cannot be read: {e}"))?;
    let mut raw = Vec::new();
    f.take(MAX_TAIL_BYTES)
        .read_to_end(&mut raw)
        .map_err(|e| format!("the worker's events file cannot be read: {e}"))?;
    Ok(page_from_text(
        &String::from_utf8_lossy(&raw),
        start > 0,
        since_seq,
    ))
}

#[cfg(test)]
mod tests {
    include!("fl_worker_events_tests.rs");
}
