//! 0.6.3 (AI-6 notify half, owner D6) tests: which Hermes sessions have approval cards waiting.
//!
//! The sidecar answers are recorded in the shape citrate-agent-runtime #166 documents for
//! `GET /sessions` (`waitingForMember` per session); the transport is the manager's own control
//! seam, so the read path is the production one.

use super::*;
use crate::hermes::{ControlResp, HermesControl, HermesError, HermesManager};
use serde_json::json;
use std::sync::{Arc, Mutex};

#[test]
fn a_session_with_waiting_cards_is_listed_with_its_count() {
    let list = json!({"sessions": [
        {"id": "s1-ab", "model": "m", "busy": true, "lastSeq": 4, "pendingCoreCalls": [], "waitingForMember": 2},
        {"id": "s2-cd", "model": "m", "busy": false, "lastSeq": 9, "pendingCoreCalls": [], "waitingForMember": 0},
    ]});
    assert_eq!(
        waiting_from_list(&list),
        vec![HermesWaiting {
            session_id: "s1-ab".into(),
            waiting: 2
        }]
    );
}

#[test]
fn an_older_sidecar_without_the_count_lists_nothing() {
    // A sidecar before #166 has no `waitingForMember`: nothing is claimed to wait.
    let list = json!({"sessions": [{"id": "s1-ab", "busy": true, "pendingCoreCalls": ["c1"]}]});
    assert!(waiting_from_list(&list).is_empty());
}

#[test]
fn a_count_that_is_not_a_whole_number_is_left_out() {
    let list = json!({"sessions": [
        {"id": "a", "waitingForMember": -1},
        {"id": "b", "waitingForMember": 1.5},
        {"id": "c", "waitingForMember": "3"},
        {"id": "d", "waitingForMember": 1},
    ]});
    assert_eq!(
        waiting_from_list(&list)
            .into_iter()
            .map(|w| w.session_id)
            .collect::<Vec<_>>(),
        vec!["d".to_string()]
    );
}

#[test]
fn a_huge_count_is_capped() {
    let list = json!({"sessions": [
        {"id": "a", "waitingForMember": u64::MAX},
        {"id": "b", "waitingForMember": 500},
        {"id": "c", "waitingForMember": MAX_COUNT},
    ]});
    let got: Vec<u32> = waiting_from_list(&list).iter().map(|w| w.waiting).collect();
    assert_eq!(got, vec![MAX_COUNT, MAX_COUNT, MAX_COUNT]);
}

#[test]
fn a_session_id_that_is_not_a_plain_key_is_left_out() {
    let long = "x".repeat(MAX_ID_LEN + 1);
    let list = json!({"sessions": [
        {"id": "bad id <x>", "waitingForMember": 1},
        {"id": long, "waitingForMember": 1},
        {"id": "", "waitingForMember": 1},
        {"waitingForMember": 1},
        {"id": "ok_1.a:b-c", "waitingForMember": 1},
    ]});
    assert_eq!(
        waiting_from_list(&list)
            .into_iter()
            .map(|w| w.session_id)
            .collect::<Vec<_>>(),
        vec!["ok_1.a:b-c".to_string()]
    );
}

#[test]
fn at_most_max_sessions_are_listed() {
    let sessions: Vec<_> = (0..MAX_SESSIONS + 5)
        .map(|i| json!({"id": format!("s{i}"), "waitingForMember": 1}))
        .collect();
    assert_eq!(
        waiting_from_list(&json!({ "sessions": sessions })).len(),
        MAX_SESSIONS
    );
}

#[test]
fn a_list_without_sessions_lists_nothing() {
    assert!(waiting_from_list(&json!({})).is_empty());
    assert!(waiting_from_list(&json!({"sessions": "x"})).is_empty());
}

#[test]
fn the_wire_shape_is_camel_case() {
    let v = serde_json::to_value(HermesWaiting {
        session_id: "s1".into(),
        waiting: 3,
    })
    .expect("json");
    assert_eq!(v, json!({"sessionId": "s1", "waiting": 3}));
}

// ---- the read over the manager's control seam ---------------------------------------------------

struct Recorded {
    status: u16,
    body: String,
    gets: Mutex<Vec<String>>,
}
struct RecordedControl(Arc<Recorded>);
impl HermesControl for RecordedControl {
    fn get(&self, url: &str, _bearer: &str) -> Result<ControlResp, HermesError> {
        self.0.gets.lock().expect("lock").push(url.to_string());
        Ok(ControlResp {
            status: self.0.status,
            body: self.0.body.clone(),
        })
    }
    fn post(&self, _url: &str, _bearer: &str, _body: &str) -> Result<ControlResp, HermesError> {
        Err(HermesError::Transport("this read never posts".into()))
    }
}

fn mgr(status: u16, body: &str, token: bool) -> (HermesManager, Arc<Recorded>) {
    let rec = Arc::new(Recorded {
        status,
        body: body.to_string(),
        gets: Mutex::new(vec![]),
    });
    let dir = std::env::temp_dir().join(format!(
        "hwaiting-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::create_dir_all(&dir);
    let m = HermesManager::new(dir.join("bin"), dir.join("t"), dir.join("c"))
        .with_control(Box::new(RecordedControl(rec.clone())));
    if token {
        m.set_token_for_test("deadbeef");
    }
    (m, rec)
}

#[test]
fn the_read_asks_the_sidecar_session_list() {
    let body = json!({"sessions": [{"id": "s1", "waitingForMember": 1}]}).to_string();
    let (m, rec) = mgr(200, &body, true);
    assert_eq!(
        read(Some(&m)),
        Ok(vec![HermesWaiting {
            session_id: "s1".into(),
            waiting: 1
        }])
    );
    let gets = rec.gets.lock().expect("lock").clone();
    assert_eq!(gets.len(), 1);
    assert!(gets[0].ends_with("/sessions"), "{gets:?}");
}

#[test]
fn no_running_sidecar_means_nothing_waits() {
    assert_eq!(read(None), Ok(vec![]));
    // Started but with no bearer yet: the same.
    let (m, rec) = mgr(200, "{}", false);
    assert_eq!(read(Some(&m)), Ok(vec![]));
    assert!(rec.gets.lock().expect("lock").is_empty());
}

#[test]
fn a_sidecar_error_is_an_error_not_an_empty_list() {
    // The inbox keeps what it shows on an error; an empty answer would clear a waiting item.
    let (m, _) = mgr(503, "e-stopped", true);
    let e = read(Some(&m)).expect_err("non-2xx");
    assert!(e.contains("503"), "{e}");
    let (m, _) = mgr(200, "not json", true);
    assert!(read(Some(&m)).is_err());
}
