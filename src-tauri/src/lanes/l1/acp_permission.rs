//! L1-WP06: an ACP agent's `session/request_permission`, decided by L2's HIC engine.
//!
//! Data sources (Rule 7): the agent's `RequestPermissionRequest` (tool kind, title, locations) as
//! `citrate_acp_host` reads it; the facts Core holds about the session (agent id, harness, the
//! session's worktree from `agent_runtime_ipc`, the sandbox launch record when one exists); L2's
//! level store `<app data>/agent/hic-levels.json` through `HicEngine`; core's HIC outbox
//! (`hic_records`), where the engine records every allow before it is returned.
//!
//! Rules:
//! - Core decides; the agent's offered options only express the decision (an allow is only ever
//!   `allow_once`, `citrate_acp_host::permission::outcome`).
//! - An `Ask` opens an approval card the member answers in the app ([`Cards`]). The card carries
//!   no approve action outside the app: the `hic://approval-requested` event only links to it.
//! - 0.6.3 (AI-6, owner D6): the agent's run is parked on that card with no deadline. It waits
//!   until the member answers, or until the session's agent exits or is stopped, which closes the
//!   session's cards ([`Cards::close_session`]) and answers the agent `cancelled`. A gateway
//!   connector card (L1-WP26a, [`decide_tool`]) is a live HTTP call whose client keeps its own
//!   time limit, so it still ends with the ceremony's pending TTL ([`CARD_TTL_MS`]).
//! - A request whose subject signs (a transaction, a deploy, a faucet call) is never answered from
//!   policy at any level: the engine routes it to the SignatureCeremony, which here is a card; the
//!   tool the agent then calls opens the ceremony itself.
//! - Anything Core cannot place (an unknown session, a path it cannot read cleanly, a full card
//!   list) is a deny.
//!
//! Rollback: install no policy ([`install`] is not called) and the host keeps
//! `DenyByDefault`, today's behavior.

use citrate_acp_host::permission::{oneshot, Answer, PermissionAsk, PermissionPolicy, Verdict};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use crate::lanes::l2::hic::action::{ActionClass, ActionCost, ActionRequest, ActionScope, Harness};
use crate::lanes::l2::hic::engine::{ApprovalRoute, Decision, HicEngine};
use crate::lanes::l2::hic::ipc::{approval_requested, HicApprovalRequested};

/// How long a gateway connector card stays open: the SignatureCeremony's pending TTL (the
/// approval inbox's too). An ACP permission card has no deadline (0.6.3 AI-6, owner D6).
pub const CARD_TTL_MS: u64 = crate::ceremony::PENDING_TTL_MS;
/// At most this many cards wait at once (the approval inbox's bound).
pub const MAX_OPEN_CARDS: usize = 16;
/// 0.6.3 (AI-6): at most this many cards wait at once for one session. A parked card has no
/// deadline, so without this one agent could hold every slot until the member answers.
pub const MAX_CARDS_PER_SESSION: usize = 4;

/// Node MCP and wallet calls that sign, whatever kind the agent gives the tool call.
const SIGNING_CALLS: &[&str] = &[
    "eth_sendtransaction",
    "eth_sendrawtransaction",
    "eth_sign",
    "eth_signtypeddata",
    "personal_sign",
];

/// What Core knows about a session (never what the agent says about itself). The session's
/// worktree reaches the engine through its policy source ([`WithWorktree`]).
#[derive(Clone, Debug)]
pub struct SessionFacts {
    pub agent_id: String,
    pub harness: Harness,
    /// From the session's sandbox launch record; false when none exists.
    pub in_sandbox: bool,
    /// Whether the session's context may hold untrusted content. Core does not track this for
    /// ACP sessions yet, so production says true.
    pub tainted: bool,
}

pub trait SessionFactsSource: Send + Sync {
    fn facts(&self, runtime_id: &str, acp_session_id: &str) -> Option<SessionFacts>;
}

/// Where an opened card is announced (the webview in production).
pub trait CardEvents: Send + Sync {
    fn opened(&self, ev: &HicApprovalRequested);
}

/// The harness an agents-lock id runs.
pub fn harness_of(agent_id: &str) -> Harness {
    match agent_id {
        "hermes" => Harness::Hermes,
        "codex" => Harness::Codex,
        "claude" => Harness::ClaudeAgent,
        "gemini" => Harness::GeminiCli,
        "goose" => Harness::Goose,
        "grok" => Harness::GrokBuild,
        "muse" => Harness::MuseCode,
        other => Harness::Other(other.to_string()),
    }
}

/// Whether the tool call's title names a call that signs: a node MCP tool of kind signature or
/// budgeted (matched as the end of a word, so `mcp__citrate__node__tx_propose` counts), or a
/// wallet signing method.
pub fn names_signing_call(title: &str) -> bool {
    use crate::node_mcp_tools::{all_tools, ToolKind};
    let lower = title.to_ascii_lowercase();
    lower
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .any(|w| {
            SIGNING_CALLS.contains(&w)
                || all_tools().any(|t| {
                    matches!(t.kind, ToolKind::Signature | ToolKind::Budgeted)
                        && (w == t.name || w.ends_with(&format!("_{}", t.name)))
                })
        })
}

/// 0.6.3 (HERMES-CODEX): a read-only task is default deny. Its ask passes on to the HIC engine
/// only when it is a plain read: `class_of` is `FsRead` with the kind compared in lower case
/// (`Read`, `SEARCH`), which a title naming a signing call never is. Every other kind (`fetch`,
/// `other`, `switch_mode`, an unknown kind, none) is refused here, before the engine or a card.
pub fn read_only_refusal(ask: &PermissionAsk) -> Option<String> {
    let kind = ask
        .tool_kind
        .as_deref()
        .map(|k| k.trim().to_ascii_lowercase());
    let mut plain = ask.clone();
    plain.tool_kind = kind.clone();
    if class_of(&plain) == ActionClass::FsRead {
        return None;
    }
    let what = kind
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| "unnamed".into());
    Some(format!(
        "this task is read-only: the member allowed Codex to read only, and this action ({what}) is not a read"
    ))
}

/// The HIC class of an ACP tool call. Unknown kinds are judged as an MCP write (they ask).
pub fn class_of(ask: &PermissionAsk) -> ActionClass {
    if ask.title.as_deref().is_some_and(names_signing_call) {
        return ActionClass::ChainTxPropose;
    }
    match ask.tool_kind.as_deref() {
        Some("read" | "search" | "think") => ActionClass::FsRead,
        Some("edit" | "move") => ActionClass::FsWrite,
        Some("delete") => ActionClass::FsDelete,
        Some("execute") => ActionClass::ShellExec,
        Some("fetch") => ActionClass::NetEgress,
        _ => ActionClass::McpWrite,
    }
}

/// A location as the engine must see it: symlinks resolved. A path that does not exist yet is
/// its resolved parent plus its name. A relative or unresolvable path stays as written, which the
/// engine refuses as outside scope.
pub fn canonical_location(p: &str) -> PathBuf {
    let raw = PathBuf::from(p);
    if !raw.is_absolute() {
        return raw;
    }
    if let Ok(c) = std::fs::canonicalize(&raw) {
        return c;
    }
    match (raw.parent(), raw.file_name()) {
        (Some(parent), Some(name)) => match std::fs::canonicalize(parent) {
            Ok(c) => c.join(name),
            Err(_) => raw,
        },
        _ => raw,
    }
}

/// One engine request per location (one with no path when the call names none).
pub fn requests(ask: &PermissionAsk, key: &str, facts: &SessionFacts) -> Vec<ActionRequest> {
    let class = class_of(ask);
    let summary = crate::hic_records::fit(
        &format!(
            "{}: {}",
            facts.agent_id,
            ask.title.as_deref().unwrap_or("a tool call")
        ),
        300,
    );
    let base = |path: Option<PathBuf>| ActionRequest {
        session_id: key.to_string(),
        agent_id: facts.agent_id.clone(),
        harness: facts.harness.clone(),
        class,
        scope: ActionScope {
            path,
            host: None,
            chain_id: None,
            tool: ask.tool_kind.clone(),
        },
        cost: ActionCost::default(),
        tainted: facts.tainted,
        in_sandbox: facts.in_sandbox,
        summary: summary.clone(),
    };
    if ask.locations.is_empty() {
        return vec![base(None)];
    }
    ask.locations
        .iter()
        .map(|l| base(Some(canonical_location(l))))
        .collect()
}

/// The decisions for every location, as one: any deny denies, then a ceremony ask wins over a
/// control ask, and only all allows allow.
pub fn combine(ds: Vec<Decision>) -> Decision {
    let mut ask: Option<Decision> = None;
    let mut allow: Option<Decision> = None;
    for d in ds {
        match d {
            Decision::Deny { .. } => return d,
            Decision::Ask { route, .. } => {
                let replace = match &ask {
                    None => true,
                    Some(Decision::Ask { route: r, .. }) => {
                        *r == ApprovalRoute::ControlDecision
                            && route == ApprovalRoute::SignatureCeremony
                    }
                    Some(_) => false,
                };
                if replace {
                    ask = Some(d);
                }
            }
            Decision::Allow { .. } => {
                allow.get_or_insert(d);
            }
        }
    }
    ask.or(allow).unwrap_or(Decision::Deny {
        code: crate::lanes::l2::hic::engine::DenyCode::OutsideScope,
        reason: "nothing to decide".into(),
    })
}

struct Pending {
    tx: oneshot::Sender<Verdict>,
    view: CardView,
}

/// An open card, as the app lists it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CardView {
    pub card_id: String,
    pub session_id: String,
    pub route: &'static str,
    pub summary: String,
    /// When the card ends unanswered; `None` for a parked ACP permission card, which waits for
    /// the member with no deadline (0.6.3 AI-6, owner D6).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<u64>,
    /// When the card opened (0.6.3 AI-6): how long the run has waited.
    pub opened_at_ms: u64,
    /// L1-WP26a: the decoded call of a gateway tool card (connector, tool, kind, where it goes,
    /// each argument), or its raw arguments with `requiresRawAck`. Absent on an ACP permission
    /// card, whose request carries no arguments Core can vouch for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<super::connector_tools::CardDetail>,
}

/// Why an allow on a card whose arguments could not be decoded is refused without the
/// acknowledgement. The card stays open.
pub const RAW_ACK_NEEDED: &str =
    "this request's arguments could not be decoded; acknowledge the raw data to allow it";

/// The open approval cards. Each is decided at most once; an expired card cannot be decided.
#[derive(Default)]
pub struct Cards {
    open: Mutex<HashMap<String, Pending>>,
}

impl Cards {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Pending>> {
        self.open.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn sweep(open: &mut HashMap<String, Pending>, now_ms: u64) {
        open.retain(|_, p| !expired(&p.view, now_ms) && !p.tx.is_closed());
    }

    /// 0.6.3 (AI-6): close every card of session `session_id` (its agent exited or was stopped).
    /// Each waiting agent request is answered `cancelled`; a later answer finds no card. Returns
    /// how many closed.
    pub fn close_session(&self, session_id: &str) -> usize {
        let mut open = self.lock();
        let ids: Vec<String> = open
            .iter()
            .filter(|(_, p)| p.view.session_id == session_id)
            .map(|(id, _)| id.clone())
            .collect();
        for id in &ids {
            if let Some(p) = open.remove(id) {
                let _ = p.tx.send(Verdict::Cancelled(
                    "the session ended before the member answered".into(),
                ));
            }
        }
        ids.len()
    }

    fn open_card(&self, view: CardView, now_ms: u64) -> Result<oneshot::Receiver<Verdict>, String> {
        let mut open = self.lock();
        Self::sweep(&mut open, now_ms);
        if open.contains_key(&view.card_id) {
            return Err("this request already has an open card".into());
        }
        if open.len() >= MAX_OPEN_CARDS {
            return Err(format!("{MAX_OPEN_CARDS} approval cards are already open"));
        }
        let mine = open
            .values()
            .filter(|p| p.view.session_id == view.session_id)
            .count();
        if mine >= MAX_CARDS_PER_SESSION {
            return Err(format!(
                "this session already has {MAX_CARDS_PER_SESSION} approval cards waiting for the member"
            ));
        }
        let (tx, rx) = oneshot::channel();
        open.insert(view.card_id.clone(), Pending { tx, view });
        Ok(rx)
    }

    /// The member's answer. Refused for a card that is unknown, already decided or expired.
    #[cfg(test)]
    pub fn decide(&self, card_id: &str, allow: bool, now_ms: u64) -> Result<(), String> {
        self.decide_acked(card_id, allow, false, now_ms)
    }

    /// [`Self::decide`] with the raw acknowledgement (L1-WP26a): a card whose arguments could not
    /// be decoded is allowed only with `raw_ack`. Without it the allow is refused and the card
    /// stays open; a refusal needs no acknowledgement.
    pub fn decide_acked(
        &self,
        card_id: &str,
        allow: bool,
        raw_ack: bool,
        now_ms: u64,
    ) -> Result<(), String> {
        let mut open = self.lock();
        let needs_ack = open
            .get(card_id)
            .is_some_and(|p| p.view.detail.as_ref().is_some_and(|d| d.requires_raw_ack));
        if allow && needs_ack && !raw_ack {
            return Err(RAW_ACK_NEEDED.into());
        }
        let p = open
            .remove(card_id)
            .ok_or("no open card with this id (decided, expired or unknown)")?;
        drop(open);
        if expired(&p.view, now_ms) {
            return Err("this card has expired".into());
        }
        let v = if allow {
            Verdict::Allow("the member allowed it".into())
        } else {
            Verdict::Deny("the member refused it".into())
        };
        p.tx.send(v)
            .map_err(|_| "this card has expired".to_string())
    }

    pub fn list(&self, now_ms: u64) -> Vec<CardView> {
        let mut open = self.lock();
        Self::sweep(&mut open, now_ms);
        let mut v: Vec<CardView> = open.values().map(|p| p.view.clone()).collect();
        v.sort_by(|a, b| (a.opened_at_ms, &a.card_id).cmp(&(b.opened_at_ms, &b.card_id)));
        v
    }
}

/// Whether card `view` has ended unanswered at `now_ms`. A parked card never does.
fn expired(view: &CardView, now_ms: u64) -> bool {
    view.expires_at_ms.is_some_and(|end| now_ms >= end)
}

/// The policy the ACP host asks.
pub struct HicPermissionPolicy {
    pub engine: HicEngine,
    pub sessions: Box<dyn SessionFactsSource>,
    pub cards: Arc<Cards>,
    pub events: Box<dyn CardEvents>,
    pub clock: fn() -> u64,
}

impl PermissionPolicy for HicPermissionPolicy {
    fn decide(&self, _ask: &PermissionAsk) -> Verdict {
        Verdict::Deny("a card cannot be opened here".into())
    }

    fn answer(&self, ask: &PermissionAsk) -> Answer {
        let now = (self.clock)();
        let Some(facts) = self.sessions.facts(&ask.runtime_id, &ask.session_id) else {
            return Answer::Now(Verdict::Deny("Core does not know this session".into()));
        };
        let key = format!("{}:{}", ask.runtime_id, ask.session_id);
        // 0.6.3 (HERMES-CODEX): a read-only task's write asks are refused here, before the engine
        // or any card: the member chose read-only on the task's own card.
        if super::acp_chat::is_read_only_session(&key) {
            if let Some(why) = read_only_refusal(ask) {
                return Answer::Now(Verdict::Deny(why));
            }
        }
        let reqs = requests(ask, &key, &facts);
        let summary = reqs.first().map(|r| r.summary.clone()).unwrap_or_default();
        let decision = combine(reqs.iter().map(|r| self.engine.decide(r, now)).collect());
        match decision {
            Decision::Allow {
                level, record_id, ..
            } => Answer::Now(Verdict::Allow(format!(
                "allowed at {} (record {record_id})",
                level.as_str()
            ))),
            Decision::Deny { reason, .. } => Answer::Now(Verdict::Deny(reason)),
            Decision::Ask {
                approval_id,
                route,
                reason,
            } => {
                let ev = match approval_requested(&approval_id, &key, route, &summary) {
                    Ok(ev) => ev,
                    Err(e) => return Answer::Now(Verdict::Deny(e)),
                };
                // 0.6.3 (AI-6, owner D6): the run is parked on the card with no deadline.
                let view = CardView {
                    card_id: approval_id.clone(),
                    session_id: key,
                    route: ev.route,
                    summary: format!("{summary} ({reason})"),
                    expires_at_ms: None,
                    opened_at_ms: now,
                    detail: None,
                };
                match self.cards.open_card(view, now) {
                    Ok(decided) => {
                        self.events.opened(&ev);
                        Answer::Parked {
                            card_id: approval_id,
                            decided,
                        }
                    }
                    Err(e) => Answer::Now(Verdict::Deny(e)),
                }
            }
        }
    }
}

/// The app's policy once [`install`] ran; until then every request is denied.
static INSTALLED: OnceLock<HicPermissionPolicy> = OnceLock::new();
/// The app's open cards (shared with the commands).
static CARDS: LazyLock<Arc<Cards>> = LazyLock::new(Default::default);

pub fn cards() -> Arc<Cards> {
    CARDS.clone()
}

/// What the host config hands the ACP host: the installed policy, or a deny.
pub struct AppPolicy;

impl PermissionPolicy for AppPolicy {
    fn decide(&self, ask: &PermissionAsk) -> Verdict {
        citrate_acp_host::permission::DenyByDefault.decide(ask)
    }
    fn answer(&self, ask: &PermissionAsk) -> Answer {
        match INSTALLED.get() {
            Some(p) => p.answer(ask),
            None => Answer::Now(self.decide(ask)),
        }
    }
}

struct LiveSessions;

impl SessionFactsSource for LiveSessions {
    fn facts(&self, runtime_id: &str, acp_session_id: &str) -> Option<SessionFacts> {
        let key = format!("{runtime_id}:{acp_session_id}");
        crate::hermes::agent_runtime::session(&key)?;
        Some(SessionFacts {
            agent_id: runtime_id.to_string(),
            harness: harness_of(runtime_id),
            // No ACP launch writes a sandbox launch record yet (L2-WP09 wiring), so no ACP session
            // is in a sandbox and none runs above HIC-1 (the engine caps it).
            in_sandbox: false,
            tainted: true,
        })
    }
}

struct AppCardEvents<R: tauri::Runtime>(tauri::AppHandle<R>);

impl<R: tauri::Runtime> CardEvents for AppCardEvents<R> {
    fn opened(&self, ev: &HicApprovalRequested) {
        use tauri::Emitter;
        let _ = self
            .0
            .emit(crate::lanes::l2::hic::ipc::EVENT_APPROVAL_REQUESTED, ev);
    }
}

/// A policy source that adds the session's worktree to the level store's answer.
struct WithWorktree(crate::lanes::l2::hic::store::LevelStore);

impl crate::lanes::l2::hic::engine::PolicySource for WithWorktree {
    fn policy(
        &self,
        session_id: &str,
        now_ms: u64,
    ) -> crate::lanes::l2::hic::engine::SessionPolicy {
        let mut p = self.0.policy(session_id, now_ms);
        p.worktree = crate::hermes::agent_runtime::session_worktree(session_id)
            .and_then(|w| std::fs::canonicalize(w).ok());
        p
    }

    /// The level store's envelope use (L2-WP05), unchanged: the worktree is only added to the
    /// policy, never to an envelope.
    fn consume_envelope(
        &self,
        req: &crate::lanes::l2::hic::action::ActionRequest,
        envelope_id: &str,
        caps: &crate::lanes::l2::hic::envelope::SpendCaps,
        now_ms: u64,
    ) -> Result<u32, String> {
        self.0.consume_envelope(req, envelope_id, caps, now_ms)
    }
}

/// The app's HIC outbox as the engine's recorder.
struct Outbox(&'static crate::hic_records::HicOutbox);

impl crate::lanes::l2::hic::engine::DecisionRecorder for Outbox {
    fn record_allow(
        &self,
        req: &ActionRequest,
        level: crate::lanes::l2::hic::level::HicLevel,
        basis: &crate::lanes::l2::hic::engine::AllowBasis,
        now_ms: u64,
    ) -> Result<String, String> {
        self.0.record_allow(req, level, basis, now_ms)
    }
}

/// Installs the app's policy (L1's start-up hook). Called once; a second call changes nothing.
pub fn install<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<(), String> {
    let store = crate::lanes::l2::hic::store::LevelStore::for_app(app)?;
    let outbox = Outbox(crate::hic_records::outbox_for_app(app)?);
    let _ = FORCED_SOURCE.set(WithWorktree(store.clone()));
    let _ = INSTALLED.set(HicPermissionPolicy {
        engine: HicEngine::new(Box::new(WithWorktree(store)), Box::new(outbox)),
        sessions: Box::new(LiveSessions),
        cards: cards(),
        events: Box::new(AppCardEvents(app.clone())),
        clock: crate::hic_records::now_ms,
    });
    Ok(())
}

/// **acp_permission_cards**: the open approval cards of ACP sessions.
/// Data source: the in-memory card list ([`Cards`]).
#[tauri::command]
pub fn acp_permission_cards() -> Vec<CardView> {
    cards().list(crate::hic_records::now_ms())
}

/// **acp_permission_decide**: the member's answer on one card, once. `raw_ack` is the member's
/// acknowledgement of raw data, needed to allow a card whose `detail.requiresRawAck` is set.
/// Data source: the in-memory card list ([`Cards`]).
#[tauri::command]
pub fn acp_permission_decide(
    card_id: String,
    allow: bool,
    raw_ack: Option<bool>,
) -> Result<(), String> {
    cards().decide_acked(
        &card_id,
        allow,
        raw_ack == Some(true),
        crate::hic_records::now_ms(),
    )
}

/// L1-WP26a: the HIC decision for one gateway tool call, before it runs.
pub(crate) enum ToolPre {
    /// The member's policy allows it, and its record is written.
    Allow,
    /// A card is open; the member's answer arrives here. `expires_at_ms` is the card's end.
    Card {
        decided: oneshot::Receiver<Verdict>,
        expires_at_ms: u64,
    },
    Deny(String),
}

/// Why a card that Core opens on its own rule is open (every connector write, and another
/// harness's first read of a connector in a session).
pub(crate) const FORCED_REASON: &str = "this call always asks";

/// The policy source a forced card is planned from: the same level store the engine reads.
static FORCED_SOURCE: OnceLock<WithWorktree> = OnceLock::new();

/// What a forced card needs from the member's policy.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Forced {
    Deny(String),
    Card {
        approval_id: String,
        route: ApprovalRoute,
        reason: String,
    },
}

/// Plan a card that opens whatever the matrix says, from the matrix alone. The engine is not
/// asked to decide, so no allow record is written and no envelope use is spent for a call the
/// member may still decline: a refusal stays a refusal, the matrix's own ask keeps its route and
/// reason, and where the matrix would allow, the card says [`FORCED_REASON`].
pub(crate) fn forced_plan(
    source: &dyn crate::lanes::l2::hic::engine::PolicySource,
    req: &ActionRequest,
    now_ms: u64,
) -> Forced {
    use crate::lanes::l2::hic::engine::{approval_id, evaluate, Verdict as Matrix};
    let card = |route, reason| Forced::Card {
        approval_id: approval_id(req, now_ms),
        route,
        reason,
    };
    match evaluate(&source.policy(&req.session_id, now_ms), req, now_ms) {
        Matrix::Deny { reason, .. } => Forced::Deny(reason),
        Matrix::Ask { route, reason } => card(route, reason),
        Matrix::Allow { .. } => card(ApprovalRoute::ControlDecision, FORCED_REASON.to_string()),
    }
}

/// L1-WP26a: decide one gateway tool call with the installed HIC engine and, when it asks or
/// `force_card` is set (every connector write, a first connector read), open the member's card
/// with `detail` on it. A forced card is planned by [`forced_plan`], so the engine records no
/// allow for it. With no policy installed nothing runs.
pub(crate) fn decide_tool(
    req: &ActionRequest,
    detail: super::connector_tools::CardDetail,
    force_card: bool,
) -> ToolPre {
    let Some(p) = INSTALLED.get() else {
        return ToolPre::Deny("no HIC policy is installed, so no connector tool runs".into());
    };
    let now = (p.clock)();
    let (approval_id, route, reason) = if force_card {
        let Some(source) = FORCED_SOURCE.get() else {
            return ToolPre::Deny("no HIC policy is installed, so no connector tool runs".into());
        };
        match forced_plan(source, req, now) {
            Forced::Deny(reason) => return ToolPre::Deny(reason),
            Forced::Card {
                approval_id,
                route,
                reason,
            } => (approval_id, route, reason),
        }
    } else {
        match p.engine.decide(req, now) {
            Decision::Deny { reason, .. } => return ToolPre::Deny(reason),
            Decision::Allow { .. } => return ToolPre::Allow,
            Decision::Ask {
                approval_id,
                route,
                reason,
            } => (approval_id, route, reason),
        }
    };
    let ev = match approval_requested(&approval_id, &req.session_id, route, &req.summary) {
        Ok(ev) => ev,
        Err(e) => return ToolPre::Deny(e),
    };
    let expires_at_ms = now.saturating_add(CARD_TTL_MS);
    let view = CardView {
        card_id: approval_id,
        session_id: req.session_id.clone(),
        route: ev.route,
        summary: format!("{} ({reason})", req.summary),
        expires_at_ms: Some(expires_at_ms),
        opened_at_ms: now,
        detail: Some(detail),
    };
    match p.cards.open_card(view, now) {
        Ok(decided) => {
            p.events.opened(&ev);
            ToolPre::Card {
                decided,
                expires_at_ms,
            }
        }
        Err(e) => ToolPre::Deny(e),
    }
}

#[cfg(test)]
#[path = "acp_permission_tests.rs"]
mod tests;
