//! L1-WP26a: the app's binding of the connector tools ([`super::connector_tools`]).
//!
//! Tokens come from L6's seam (`lanes::l6::bearer`, `bearer_for`); the network is
//! [`super::connector_upstream::PinnedHttps`]; the decision is L2's HIC engine and the approval
//! cards ([`super::acp_permission::decide_tool`]); the audit line goes to the gateway's audit log
//! ([`super::mcp_audit`], `<app data>/agent/mcp-audit.jsonl`); the remote servers are the member's
//! enabled, signed-in entries of `mcp_servers.json`.
//!
//! Two doors reach the same [`ConnectorTools`]: the MCP gateway (ACP sessions: goose, Codex, and
//! Hermes over ACP) and the `gateway_connector_*` commands (the built-in agent's chat in the
//! webview). Neither hands a token to an agent process.

use super::acp_permission::{decide_tool, harness_of, ToolPre};
use super::connector_tools::{
    Approver, Ask, Audit, AuditVerdict, Caller, CardAnswer, ConnectorTools, Deps, NoToken, Pre,
    RemoteServer, Servers, Taint, Tokens, CHECK_WITHIN,
};
use super::connector_upstream::PinnedHttps;
use super::mcp_audit::{AuditLog, Verdict as LogVerdict};
use crate::lanes::l2::hic::action::{ActionClass, ActionCost, ActionRequest, ActionScope};
use crate::lanes::l6::bearer::{self, Need};
use crate::lanes::l6::connectors::{GatewayReport, GatewayServer};
use citrate_acp_host::permission::{oneshot, Verdict};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::Duration;
use tauri::Manager;
use zeroize::Zeroizing;

/// Whether connector tools are mounted on the gateway and served to the built-in agent. A plain
/// build constant until its `release/flags.json` row exists (requested as
/// `GATEWAY_CONNECTOR_TOOLS`); off, no agent sees a connector tool and the commands refuse.
pub(crate) const CONNECTOR_TOOLS_ON: bool = true;

/// The built-in agent's id, for a call that comes through the commands.
const HERMES: &str = "hermes";
/// How often a waiting call looks for the member's answer.
const CARD_POLL: Duration = Duration::from_millis(150);
/// The event the gateway sends when its background check of the remote servers' tool lists ended
/// (once per check), and again when a server answers after the check ended: payload
/// `{ connectorId: "mcp:<id>", connectorIds: ["mcp:<id>", ...] }`, `connectorId` being the first
/// of the rows that may read differently now. L6's bridge reads the Connections list again on it
/// (`src/bridge/tauri/l6.ts`, `GATEWAY_REPORT_EVENT`).
pub(crate) const REPORT_EVENT: &str = "l1:connector-report";

static TOOLS: OnceLock<Arc<ConnectorTools>> = OnceLock::new();
/// Sessions that received a connector result (outside content) in this run.
static READ_OUTSIDE: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

fn read_outside() -> std::sync::MutexGuard<'static, HashSet<String>> {
    READ_OUTSIDE.lock().unwrap_or_else(|e| e.into_inner())
}

struct AppTokens(tauri::AppHandle);

impl Tokens for AppTokens {
    fn bearer(
        &self,
        connector: &str,
        audience: &url::Url,
        scope: Option<&str>,
        caller: &str,
    ) -> Result<Zeroizing<String>, NoToken> {
        let need = Need {
            audience,
            scope,
            caller,
        };
        let refused = |r: bearer::BearerRefusal| NoToken {
            code: r.code(),
            message: r.member_message().to_string(),
        };
        match bearer::with_app(&self.0, |b| b.bearer_for(connector, &need)) {
            // Copied out once; the seam's own value is wiped when it drops here.
            Ok(Ok(b)) => Ok(Zeroizing::new(b.token.as_str().to_owned())),
            Ok(Err(r)) | Err(r) => Err(refused(r)),
        }
    }

    fn ready(&self, connector: &str) -> bool {
        matches!(bearer::with_app(&self.0, |b| b.ready(connector)), Ok(Ok(_)))
    }

    fn unauthorized(&self, connector: &str, www_authenticate: Option<&str>) {
        let _ = bearer::with_app(&self.0, |b| b.on_unauthorized(connector, www_authenticate));
    }
}

struct AppApprover;

/// Wait for the member's answer on an open card, until the card's end.
fn wait_card(mut decided: oneshot::Receiver<Verdict>, expires_at_ms: u64) -> CardAnswer {
    loop {
        match decided.try_recv() {
            Ok(Verdict::Allow(_)) => return CardAnswer::Allowed,
            Ok(Verdict::Deny(_)) => return CardAnswer::Declined,
            Ok(Verdict::Cancelled(_)) | Err(oneshot::error::TryRecvError::Closed) => {
                return CardAnswer::Expired
            }
            Err(oneshot::error::TryRecvError::Empty) => {
                // Dropping the receiver closes the card: a late answer finds no one.
                if crate::hic_records::now_ms() >= expires_at_ms {
                    return CardAnswer::Expired;
                }
                std::thread::sleep(CARD_POLL);
            }
        }
    }
}

/// The HIC request for one connector call. Core's own facts only: every agent session is treated
/// as holding untrusted content and as outside a sandbox, the engine's most careful reading.
fn action_request(caller: &Caller<'_>, ask: &Ask) -> ActionRequest {
    let seen_outside = read_outside().contains(caller.session);
    let summary = if seen_outside {
        format!("{} [this session has read outside content]", ask.summary)
    } else {
        ask.summary.clone()
    };
    ActionRequest {
        session_id: caller.session.to_string(),
        agent_id: caller.agent.to_string(),
        harness: harness_of(caller.agent),
        class: if ask.write {
            ActionClass::McpWrite
        } else {
            ActionClass::McpRead
        },
        scope: ActionScope {
            path: None,
            host: Some(ask.host.clone()),
            chain_id: None,
            tool: Some(format!("{}__{}", ask.server, ask.tool)),
        },
        cost: ActionCost::default(),
        tainted: true,
        in_sandbox: false,
        summary: crate::hic_records::fit(&summary, 300),
    }
}

impl Approver for AppApprover {
    fn decide(&self, caller: &Caller<'_>, ask: &Ask, force_card: bool) -> Pre {
        match decide_tool(&action_request(caller, ask), ask.detail.clone(), force_card) {
            ToolPre::Allow => Pre::Allow,
            ToolPre::Deny(reason) => Pre::Deny(reason),
            ToolPre::Card {
                decided,
                expires_at_ms,
            } => Pre::Card(Box::new(move || wait_card(decided, expires_at_ms))),
        }
    }
}

/// The gateway's audit log, opened at the first connector call (its key is read from the OS
/// keychain then, not at launch).
struct AppAudit {
    dir: std::path::PathBuf,
    log: OnceLock<AuditLog>,
}

impl AppAudit {
    fn log(&self) -> &AuditLog {
        self.log
            .get_or_init(|| AuditLog::open(&self.dir, &crate::ai::OsAiKeyring))
    }
}

impl Audit for AppAudit {
    fn begin(
        &self,
        caller: &Caller<'_>,
        server: &str,
        tool: &str,
        kind: &str,
        verdict: AuditVerdict,
        args: &[u8],
    ) -> Result<u64, String> {
        let verdict = match verdict {
            AuditVerdict::Allow => LogVerdict::Allow,
            AuditVerdict::Ask => LogVerdict::Ask,
            AuditVerdict::Deny => LogVerdict::Deny,
        };
        self.log()
            .begin(
                crate::hic_records::now_ms(),
                caller.session,
                server,
                tool,
                kind,
                verdict,
                args,
            )
            .map_err(|e| e.to_string())
    }

    fn end(&self, begin_seq: u64, outcome: &str) -> Result<(), String> {
        self.log()
            .end(crate::hic_records::now_ms(), begin_seq, outcome)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

struct AppServers(tauri::AppHandle);

impl Servers for AppServers {
    fn remote(&self) -> Result<Vec<RemoteServer>, String> {
        // Remote MCP sign-in off: no remote server has a token to be called with.
        if !crate::connections::mcp_auth::mcp_remote_auth_enabled() {
            return Ok(Vec::new());
        }
        let dir = self
            .0
            .path()
            .app_local_data_dir()
            .map_err(|e| e.to_string())?
            .join("hermes");
        let reg = crate::mcp_servers::os_store(dir).load()?;
        Ok(crate::mcp_servers::enabled_servers(&reg)
            .filter_map(|s| {
                // Only a server whose sign-in was made for its current address.
                let (connector_id, _resource) = crate::mcp_servers::sign_in_for(s)?;
                let url = url::Url::parse(s.url.as_deref()?).ok()?;
                Some(RemoteServer {
                    name: s.name.clone(),
                    connector_id: connector_id.to_string(),
                    url,
                    writes_enabled: s.allow_write_tools,
                })
            })
            .collect())
    }
}

struct AppTaint;

impl Taint for AppTaint {
    fn mark(&self, session: &str) {
        let mut set = read_outside();
        // Bounded: the gateway holds at most 64 sessions; an old run's keys are dropped first.
        if set.len() >= 256 {
            set.clear();
        }
        set.insert(session.to_string());
    }
}

/// Build the app's connector tools once (`hooks::setup`). `None` when the build has them off or
/// the app's data folder cannot be read; then no agent sees a connector tool.
pub(crate) fn install(app: &tauri::AppHandle) -> Option<Arc<ConnectorTools>> {
    if !CONNECTOR_TOOLS_ON {
        return None;
    }
    if let Some(t) = TOOLS.get() {
        return Some(t.clone());
    }
    let dir = app.path().app_local_data_dir().ok()?.join("agent");
    std::fs::create_dir_all(&dir).ok()?;
    let tools = Arc::new(ConnectorTools::new(Deps {
        tokens: Arc::new(AppTokens(app.clone())),
        upstream: Arc::new(PinnedHttps),
        approver: Arc::new(AppApprover),
        // A log that does not verify refuses every write, so no connector call runs unrecorded.
        audit: Arc::new(AppAudit {
            dir,
            log: OnceLock::new(),
        }),
        servers: Arc::new(AppServers(app.clone())),
        taint: Arc::new(AppTaint),
    }));
    // L6 says when a connector was connected, disconnected or changed: the lists are read again.
    let on_change = tools.clone();
    tauri::Listener::listen_any(app, "l6:connectors-changed", move |_| on_change.forget());
    Some(TOOLS.get_or_init(|| tools).clone())
}

/// L6's gateway report (lanes/L6 section 3.6), read by `connectors_list`: whether the gateway
/// serves connector tools and what it knows of each connector. Never waits on the network: a
/// remote server whose tool list is not known yet reads as being checked, and one that could not
/// be read says what Core saw. Those servers are then asked in the background, side by side, each
/// for at most [`CHECK_WITHIN`]; [`REPORT_EVENT`] says which rows the check ended for.
pub(crate) fn connector_report(app: &tauri::AppHandle) -> GatewayReport {
    let Some(tools) = install(app) else {
        return GatewayReport {
            running: false,
            reason: Some("connector tools are off in this build".to_string()),
            servers: Vec::new(),
        };
    };
    let servers = tools
        .report()
        .into_iter()
        .map(|r| GatewayServer {
            connector_id: Some(r.connector_id),
            live: r.live,
            tool_count: r.tool_count,
            error: r.error,
        })
        .collect();
    // Nothing waits on this thread. A check that cannot start leaves each row as it reads, and
    // the next read of the list tries again.
    let app = app.clone();
    let _ = std::thread::Builder::new()
        .name("gw-report".into())
        .spawn(move || {
            let late_app = app.clone();
            let asked = tools.check_due(CHECK_WITHIN, move |id: &str| {
                emit_report(&late_app, &[id.to_string()])
            });
            emit_report(&app, &asked);
        });
    GatewayReport {
        running: true,
        reason: None,
        servers,
    }
}

/// Say on [`REPORT_EVENT`] that the rows of connector ids `ids` may read differently now. Nothing
/// is sent for no rows.
fn emit_report(app: &tauri::AppHandle, ids: &[String]) {
    let rows: Vec<String> = ids.iter().map(|id| format!("mcp:{id}")).collect();
    let Some(first) = rows.first() else {
        return;
    };
    let changed = serde_json::json!({ "connectorId": first, "connectorIds": rows });
    let _ = tauri::Emitter::emit(app, REPORT_EVENT, changed);
}

/// The session a built-in agent chat is decided and recorded under.
pub(crate) fn hermes_session_key(session_id: &str) -> Result<String, String> {
    let ok = !session_id.is_empty()
        && session_id.len() <= 64
        && session_id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'));
    if !ok {
        return Err("the chat session id is malformed".into());
    }
    Ok(format!("{HERMES}:{session_id}"))
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|_| "the connector call stopped before it answered".to_string())?
}

/// **gateway_connector_tools**: the connector tools the built-in agent may call in chat
/// `session_id`, as MCP tool entries (`<server>__<tool>`), the same list an ACP session gets.
/// Data source: the compiled native catalog and each enabled remote server's own `tools/list`.
#[tauri::command]
pub async fn gateway_connector_tools(
    app: tauri::AppHandle,
    session_id: String,
) -> Result<Vec<Value>, String> {
    let key = hermes_session_key(&session_id)?;
    blocking(move || {
        let tools = install(&app).ok_or("connector tools are off in this build")?;
        Ok(tools.list(&Caller {
            session: &key,
            agent: HERMES,
        }))
    })
    .await
}

/// **gateway_connector_call**: run one connector tool for the built-in agent's chat `session_id`,
/// through the same decision, approval card, audit line and untrusted-result handling as an ACP
/// session's call. Answers an MCP tool result. The token never reaches the webview.
/// Data source: the provider's API or the member's remote MCP server, through L6's bearer seam.
#[tauri::command]
pub async fn gateway_connector_call(
    app: tauri::AppHandle,
    session_id: String,
    name: String,
    arguments: Value,
) -> Result<Value, String> {
    let key = hermes_session_key(&session_id)?;
    blocking(move || {
        let tools = install(&app).ok_or("connector tools are off in this build")?;
        tools
            .call(
                &Caller {
                    session: &key,
                    agent: HERMES,
                },
                &name,
                &arguments,
            )
            .ok_or_else(|| "unknown connector tool".to_string())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_session_key_is_the_agent_and_a_plain_id() {
        assert_eq!(
            hermes_session_key("s-1_a.b").as_deref(),
            Ok("hermes:s-1_a.b")
        );
        for bad in ["", "a b", "a:b", "a/b", "a\n", &"x".repeat(65)] {
            assert!(hermes_session_key(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_connector_request_is_decided_as_an_mcp_read_or_write_on_cores_own_facts() {
        let detail = super::super::connector_tools::card_detail(
            "native:github",
            "github",
            "create_issue",
            true,
            "api.github.com",
            &serde_json::json!({"title": "t"}),
        );
        let ask = Ask {
            write: true,
            connector: "native:github".into(),
            server: "github".into(),
            tool: "create_issue".into(),
            host: "api.github.com".into(),
            summary: "goose: Create an issue (github)".into(),
            detail,
        };
        let caller = Caller {
            session: "goose:wp26a-facts",
            agent: "goose",
        };
        let r = action_request(&caller, &ask);
        assert_eq!(r.class, ActionClass::McpWrite);
        assert_eq!(r.scope.host.as_deref(), Some("api.github.com"));
        assert_eq!(r.scope.tool.as_deref(), Some("github__create_issue"));
        assert!(r.tainted && !r.in_sandbox);
        assert!(!r.summary.contains("outside content"));
        // Once the session received a connector result, the member is told on the next card.
        AppTaint.mark("goose:wp26a-facts");
        assert!(action_request(&caller, &ask)
            .summary
            .ends_with("[this session has read outside content]"));
        let read = Ask {
            write: false,
            ..ask
        };
        assert_eq!(action_request(&caller, &read).class, ActionClass::McpRead);
    }

    /// CONN-FIX: the report L6's `connectors_list` reads answers from what the gateway knows and
    /// checks the rest in the background, then says so on `l1:connector-report`; it has its caller
    /// now, so it carries no dead-code allowance.
    #[test]
    fn the_report_seam_never_waits_and_checks_in_the_background() {
        let src = include_str!("connector_app.rs");
        let at = src
            .find("pub(crate) fn connector_report(")
            .expect("the seam");
        let end = src[at..].find("\n}\n").expect("its end") + at;
        let body = &src[at..end];
        let before = &src[src[..at].rfind("\n}\n").expect("the item before")..at];
        assert!(!before.contains("allow(dead_code)"), "{before}");
        assert!(!before.contains("in its own PR"), "{before}");
        assert!(body.contains(".report()"), "answers from what is known");
        assert!(body.contains("check_due(CHECK_WITHIN,"), "checks the rest");
        assert!(
            body.contains("emit_report(&"),
            "one event per check, and one per late answer"
        );
        assert!(body.contains("spawn("), "in the background");
        let emit = &src[src.find("fn emit_report(").expect("the one sender")..];
        let emit = &emit[..emit.find("\n}\n").expect("its end")];
        assert!(emit.contains("REPORT_EVENT"), "and says when a check ended");
    }

    #[test]
    fn a_card_that_is_answered_closed_or_past_its_end_gives_one_plain_answer() {
        let far = crate::hic_records::now_ms() + 60_000;
        let (tx, rx) = oneshot::channel();
        tx.send(Verdict::Allow("ok".into())).ok();
        assert_eq!(wait_card(rx, far), CardAnswer::Allowed);
        let (tx, rx) = oneshot::channel();
        tx.send(Verdict::Deny("no".into())).ok();
        assert_eq!(wait_card(rx, far), CardAnswer::Declined);
        let (tx, rx) = oneshot::channel::<Verdict>();
        drop(tx);
        assert_eq!(wait_card(rx, far), CardAnswer::Expired);
        let (_tx, rx) = oneshot::channel::<Verdict>();
        assert_eq!(wait_card(rx, 0), CardAnswer::Expired);
    }
}
