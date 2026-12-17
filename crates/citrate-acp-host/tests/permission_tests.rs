//! L1-WP06 host side: a policy may answer `session/request_permission` later (an approval card).
//! The peer is the real `acp-test-agent` over real stdio (tests/support/test_agent.rs).

use citrate_acp_host::permission::oneshot;
use citrate_acp_host::permission::{outcome, Answer, PermissionAsk, PermissionPolicy, Verdict};
use citrate_acp_host::registry::{sha256_file, AgentSpec};
use citrate_acp_host::{AcpHost, HostConfig, Session, SessionStart};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const AGENT: &str = env!("CARGO_BIN_EXE_acp-test-agent");

static AGENT_SHA256: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();

fn spec() -> AgentSpec {
    AgentSpec {
        id: "test".into(),
        command: PathBuf::from(AGENT),
        args: vec![],
        pinned_file: PathBuf::from(AGENT),
        sha256: *AGENT_SHA256
            .get_or_init(|| sha256_file(Path::new(AGENT)).expect("hash test agent")),
        runtime: None,
    }
}

/// Opens a card per ask and keeps its sender; what the test does with the sender is the member's
/// answer (or its absence).
struct Cards {
    open: Mutex<Vec<(PermissionAsk, oneshot::Sender<Verdict>)>>,
    ttl: Duration,
    /// 0.6.3 (AI-6): answer [`Answer::Parked`] (no deadline) instead of [`Answer::Later`].
    parked: bool,
}

impl Default for Cards {
    fn default() -> Self {
        Cards {
            open: Mutex::default(),
            ttl: Duration::from_secs(30),
            parked: false,
        }
    }
}

impl PermissionPolicy for Cards {
    fn decide(&self, _ask: &PermissionAsk) -> Verdict {
        Verdict::Deny("cards only".into())
    }
    fn answer(&self, ask: &PermissionAsk) -> Answer {
        let (tx, rx) = oneshot::channel();
        let mut open = self.open.lock().expect("cards");
        let card_id = format!("card-{}", open.len());
        open.push((ask.clone(), tx));
        if self.parked {
            return Answer::Parked {
                card_id,
                decided: rx,
            };
        }
        Answer::Later {
            card_id,
            decided: rx,
            expires_in: self.ttl,
        }
    }
}

fn host(policy: Arc<dyn PermissionPolicy>) -> AcpHost {
    AcpHost::new(HostConfig {
        client_name: "citrate-core-test".into(),
        client_version: "0.0.0".into(),
        scan: Arc::new(|s: &str| s.contains("sk-citrate-test-")),
        policy,
        tap: None,
        init_timeout: Duration::from_secs(20),
        cancel_grace: Duration::from_secs(3),
        route_env: None,
        kill_hold: None,
    })
    .expect("host")
}

fn start(h: &AcpHost, name: &str) -> Session {
    let d = std::env::temp_dir().join(format!("acp-perm-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp");
    h.start(SessionStart {
        spec: spec(),
        env: vec![],
        cwd: d,
        mcp_servers: vec![],
        authenticate: None,
        mode: None,
        abort: None,
    })
    .unwrap_or_else(|e| panic!("start: {}", e.reason))
}

fn text(t: &str) -> Vec<Value> {
    vec![json!({"type": "text", "text": t})]
}

fn last_chunk(s: &Session) -> String {
    s.events(0, Duration::ZERO)
        .0
        .into_iter()
        .filter(|e| e.kind == "message_chunk")
        .filter_map(|e| {
            e.body
                .pointer("/content/text")
                .and_then(Value::as_str)
                .map(String::from)
        })
        .next_back()
        .expect("an outcome chunk")
}

fn permission_events(s: &Session) -> Vec<Value> {
    s.events(0, Duration::ZERO)
        .0
        .into_iter()
        .filter(|e| e.kind == "permission")
        .map(|e| e.body)
        .collect()
}

/// Waits until `cards` holds an open card, then hands its sender to `f` on another thread.
fn answer_when_open(
    cards: Arc<Cards>,
    f: impl FnOnce(PermissionAsk, oneshot::Sender<Verdict>) + Send + 'static,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let t = Instant::now();
        loop {
            if let Some((ask, tx)) = cards.open.lock().expect("cards").pop() {
                return f(ask, tx);
            }
            assert!(t.elapsed() < Duration::from_secs(20), "no card opened");
            std::thread::sleep(Duration::from_millis(20));
        }
    })
}

#[test]
fn a_card_answered_allow_selects_allow_once_and_names_the_card() {
    let cards = Arc::new(Cards::default());
    let h = host(cards.clone());
    let s = start(&h, "allow");
    let member = answer_when_open(cards, |ask, tx| {
        assert_eq!(
            ask.runtime_id, "test",
            "the host names the agent, not the request"
        );
        let _ = tx.send(Verdict::Allow("the member allowed it".into()));
    });
    assert_eq!(
        s.prompt(text("permission edit")).expect("prompt"),
        "end_turn"
    );
    member.join().expect("member");
    let out = last_chunk(&s);
    assert!(out.contains("\"allow\""), "{out}");
    assert!(
        !out.contains("allow-always"),
        "an allow is only ever allow_once: {out}"
    );
    let evs = permission_events(&s);
    assert_eq!(evs.len(), 2, "{evs:?}");
    assert_eq!(evs[0]["verdict"], "pending");
    assert_eq!(evs[0]["hicCardId"], "card-0");
    assert_eq!(evs[1]["verdict"], "allow");
    assert_eq!(evs[1]["hicCardId"], "card-0");
}

#[test]
fn a_card_that_closes_unanswered_answers_cancelled() {
    let cards = Arc::new(Cards::default());
    let h = host(cards.clone());
    let s = start(&h, "drop");
    let member = answer_when_open(cards, |_ask, tx| drop(tx));
    assert_eq!(
        s.prompt(text("permission execute")).expect("prompt"),
        "end_turn"
    );
    member.join().expect("member");
    let out = last_chunk(&s);
    assert!(out.contains("cancelled"), "{out}");
    assert!(!out.contains("allow"), "{out}");
    let evs = permission_events(&s);
    assert_eq!(evs.last().expect("event")["verdict"], "cancelled");
}

#[test]
fn a_card_answered_cancelled_never_selects_an_option() {
    let cards = Arc::new(Cards::default());
    let h = host(cards.clone());
    let s = start(&h, "expire");
    let member = answer_when_open(cards, |_ask, tx| {
        let _ = tx.send(Verdict::Cancelled("expired".into()));
    });
    assert_eq!(
        s.prompt(text("permission delete")).expect("prompt"),
        "end_turn"
    );
    member.join().expect("member");
    assert!(last_chunk(&s).contains("cancelled"));
}

#[test]
fn an_unanswered_card_expires_cancelled_and_a_late_answer_finds_no_one() {
    let cards = Arc::new(Cards {
        ttl: Duration::from_millis(300),
        ..Cards::default()
    });
    let h = host(cards.clone());
    let s = start(&h, "ttl");
    let (late_tx, late_rx) = std::sync::mpsc::channel();
    let member = answer_when_open(cards, move |_ask, tx| {
        std::thread::sleep(Duration::from_millis(900));
        let _ = late_tx.send(tx.send(Verdict::Allow("too late".into())).is_err());
    });
    let t = Instant::now();
    assert_eq!(
        s.prompt(text("permission edit")).expect("prompt"),
        "end_turn"
    );
    assert!(t.elapsed() < Duration::from_secs(10));
    let out = last_chunk(&s);
    assert!(out.contains("cancelled") && !out.contains("allow"), "{out}");
    member.join().expect("member");
    assert!(
        late_rx.recv().expect("late"),
        "the late allow had no receiver"
    );
    let evs = permission_events(&s);
    assert_eq!(
        evs.last().expect("event")["reason"],
        "the approval card expired"
    );
}

// 0.6.3 (AI-6, owner D6): a parked card has no deadline. The member answers long after a short
// card would have expired, and the allow still reaches the agent.
#[test]
fn a_parked_card_waits_past_any_deadline_and_the_late_answer_is_delivered() {
    let cards = Arc::new(Cards {
        ttl: Duration::from_millis(300),
        parked: true,
        ..Cards::default()
    });
    let h = host(cards.clone());
    let s = start(&h, "parked");
    let member = answer_when_open(cards, |_ask, tx| {
        std::thread::sleep(Duration::from_millis(1500));
        tx.send(Verdict::Allow("the member came back".into()))
            .expect("the parked card is still waiting");
    });
    assert_eq!(
        s.prompt(text("permission edit")).expect("prompt"),
        "end_turn"
    );
    member.join().expect("member");
    let out = last_chunk(&s);
    assert!(out.contains("\"allow\""), "{out}");
    let evs = permission_events(&s);
    assert_eq!(evs.len(), 2, "{evs:?}");
    assert_eq!(evs[0]["verdict"], "pending");
    assert_eq!(evs[1]["verdict"], "allow");
    assert_eq!(evs[1]["hicCardId"], "card-0");
}

// 0.6.3 (AI-6): a parked card that Core closes (its session ended) answers cancelled, never an
// allow.
#[test]
fn a_parked_card_closed_by_core_answers_cancelled() {
    let cards = Arc::new(Cards {
        parked: true,
        ..Cards::default()
    });
    let h = host(cards.clone());
    let s = start(&h, "parked-close");
    let member = answer_when_open(cards, |_ask, tx| {
        std::thread::sleep(Duration::from_millis(500));
        drop(tx);
    });
    assert_eq!(
        s.prompt(text("permission execute")).expect("prompt"),
        "end_turn"
    );
    member.join().expect("member");
    let out = last_chunk(&s);
    assert!(out.contains("cancelled") && !out.contains("allow"), "{out}");
    let evs = permission_events(&s);
    assert_eq!(
        evs.last().expect("event")["reason"],
        "the approval card closed without an answer"
    );
}

#[test]
fn cancelled_maps_to_the_cancelled_outcome_whatever_is_offered() {
    let opts = vec![
        ("a".to_string(), "allow_once".to_string()),
        ("r".to_string(), "reject_once".to_string()),
    ];
    assert_eq!(
        outcome(&Verdict::Cancelled("x".into()), &opts),
        json!({"outcome": "cancelled"})
    );
}

#[test]
fn an_option_id_offered_under_two_kinds_is_never_selected() {
    let shared = vec![
        ("x".to_string(), "allow_always".to_string()),
        ("x".to_string(), "allow_once".to_string()),
        ("r".to_string(), "reject_once".to_string()),
    ];
    for v in [
        Verdict::Allow("a".into()),
        Verdict::Deny("d".into()),
        Verdict::Cancelled("c".into()),
    ] {
        assert_eq!(
            outcome(&v, &shared),
            json!({"outcome": "cancelled"}),
            "{v:?}"
        );
    }
    let reject_shared = vec![
        ("a".to_string(), "allow_once".to_string()),
        ("r".to_string(), "reject_once".to_string()),
        ("r".to_string(), "allow_always".to_string()),
    ];
    assert_eq!(
        outcome(&Verdict::Deny("d".into()), &reject_shared),
        json!({"outcome": "cancelled"})
    );
}

#[test]
fn locations_are_read_and_runtime_id_is_never_taken_from_the_request() {
    let ask = PermissionAsk::from_request(&json!({
        "sessionId": "s", "runtimeId": "spoofed",
        "toolCall": {"toolCallId": "t", "kind": "move",
                     "locations": [{"path": "/w/a.txt"}, {"path": "/w/b.txt", "line": 3}, {"line": 1}]},
        "options": []
    }));
    assert_eq!(ask.locations, vec!["/w/a.txt", "/w/b.txt"]);
    assert_eq!(ask.runtime_id, "");
}
