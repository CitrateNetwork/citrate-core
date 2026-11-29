//! L6-WP18 (planset v060, lanes/L6 WP18): the sign-in record of each vendor ACP agent, for L1's
//! agent picker and its ACP `authenticate` driver, and for the Marketplace Agents tab (WP11a).
//!
//! A record says which method an agent signs in with and where that credential lives. It never
//! holds or returns a credential:
//! - `node_proxy_key`: the member's vendor key stays in core's keychain (`provider-key:<id>`, set
//!   in Settings › Models). Only its presence is asked, through [`Ctx::key_present`]
//!   (`ModelProxy::key_configured`, which wipes the value at once). The agent gets the proxy URL
//!   and a scoped route token from L1 (`agent_auth::launch_env`), never the key.
//! - `vendor_login`: the agent runs its own vendor sign-in (ChatGPT for Codex, Google for Gemini
//!   CLI) and writes it into its own home under core's app data (L1's `AgentHomes`). Core looks at
//!   that file's metadata only (`AgentHomes::home_status`); it never opens it.
//!
//! Methods are data in one table ([`AGENTS`]). A method the table does not offer for an agent is
//! listed with its reason (`unsupported`), never hidden; an agent outside the 0.6.0 agent set is
//! listed as `unsupported`.
//!
//! Data sources (Rule 7): the method table below (checked 2026-11-29 against L1's
//! `release/agents.lock.json` and the `agent_auth::LAYOUTS` table); keychain presence of
//! `provider-key:<vendor>`; vendor sign-in file presence in the agent's app-data home; the records
//! file `<app local data>/hermes/agent-signin.json` (`0600`), which holds a method and a time only.
//!
//! Removal signs the agent out through L1 (`agent_auth::sign_out_at`: its routes revoked, its own
//! home emptied, no other agent touched). It never touches the keychain: the key is the member's,
//! managed in Settings › Models.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::hermes::agent_auth::{self, AgentHomes, AgentId};
use crate::model_provider::Vendor;
use crate::model_proxy::ModelProxy;

/// The records file, in the Hermes data dir.
pub(crate) const RECORDS_FILE: &str = "agent-signin.json";
/// The records file is a few hundred bytes; anything larger is refused unread.
const MAX_RECORDS_BYTES: u64 = 64 * 1024;
const RECORDS_VERSION: u32 = 1;
/// Serializes every read-modify-write of the records file (commands run on the blocking pool, so
/// two starts at once would otherwise lose one record).
static RECORDS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn records_guard() -> std::sync::MutexGuard<'static, ()> {
    RECORDS_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Why Grok Build and Muse Code have no sign-in in this release. Provenance (kept out of member
/// copy): the owner's 2026-11-28 0.6.0 ACP set is Hermes, Codex, Claude Agent, Gemini CLI and
/// goose; Grok Build and Muse Code are conditional on a later decision, not dropped.
const NOT_IN_THIS_RELEASE: &str =
    "Sign-in for this agent is not available in this version of Core yet";

/// A proxy-key sign-in whose routed launch the runtime refuses today.
const PROXY_LAUNCH_NOT_READY: &str =
    "This version of Core cannot run this agent with your key; pick another method";

/// A removal whose cleanup did not finish.
const REMOVAL_UNFINISHED: &str = "Removing this sign-in did not finish; remove it again";

/// Why Claude subscription sign-in is not offered. Provenance (kept out of member copy): owner
/// answer L6-Q1, Anthropic API key only, pending the vendor's approval for third-party products.
const CLAUDE_LOGIN_NOT_OFFERED: &str =
    "Claude subscription sign-in is not available in Core; use an Anthropic API key in Settings › Models";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Method {
    VendorLogin,
    NodeProxyKey,
    Oauth,
}

impl Method {
    fn parse(s: &str) -> Option<Method> {
        match s {
            "vendor_login" => Some(Method::VendorLogin),
            "node_proxy_key" => Some(Method::NodeProxyKey),
            "oauth" => Some(Method::Oauth),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CredentialLocation {
    OsKeychain,
    AppDataVendorFile,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
    SignedIn,
    SignedOut,
    NeedsReview,
    Unsupported,
}

/// Which keychain key the `node_proxy_key` method needs.
#[derive(Debug, Clone, Copy)]
pub(crate) enum KeyNeed {
    One(Vendor),
    /// goose: any vendor the member configured.
    Any,
}

/// One agent's row in the method table.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AgentRow {
    /// The agent id in `release/agents.lock.json`.
    pub(crate) id: &'static str,
    /// `openai`, `anthropic`, `gemini`, `xai`, `meta` or `multi`.
    pub(crate) vendor: &'static str,
    /// The methods offered, in the order the picker shows them.
    pub(crate) offered: &'static [Method],
    /// Methods the vendor has that Core does not offer for this agent, with the reason.
    pub(crate) not_offered: &'static [(Method, &'static str)],
    pub(crate) key: KeyNeed,
    /// The vendor login's name in copy (`ChatGPT`, `Google`), for `vendor_login` agents.
    pub(crate) login_name: &'static str,
    /// Set when the whole agent has no sign-in in this release.
    pub(crate) unsupported: Option<&'static str>,
}

/// The method table (lanes/L6 WP18). `vendor_login` is offered only where L1's home layout knows
/// the vendor's sign-in file (`agent_auth::LAYOUTS`, `own_login`), so its presence can be shown.
pub(crate) const AGENTS: &[AgentRow] = &[
    AgentRow {
        id: "codex",
        vendor: "openai",
        offered: &[Method::VendorLogin, Method::NodeProxyKey],
        not_offered: &[],
        key: KeyNeed::One(Vendor::OpenAi),
        login_name: "ChatGPT",
        unsupported: None,
    },
    AgentRow {
        id: "claude",
        vendor: "anthropic",
        offered: &[Method::NodeProxyKey],
        not_offered: &[(Method::VendorLogin, CLAUDE_LOGIN_NOT_OFFERED)],
        key: KeyNeed::One(Vendor::Anthropic),
        login_name: "",
        unsupported: None,
    },
    AgentRow {
        id: "gemini",
        vendor: "gemini",
        offered: &[Method::VendorLogin, Method::NodeProxyKey],
        not_offered: &[],
        key: KeyNeed::One(Vendor::Gemini),
        login_name: "Google",
        unsupported: None,
    },
    AgentRow {
        id: "goose",
        vendor: "multi",
        offered: &[Method::NodeProxyKey],
        not_offered: &[],
        key: KeyNeed::Any,
        login_name: "",
        unsupported: None,
    },
    AgentRow {
        id: "grok",
        vendor: "xai",
        offered: &[],
        not_offered: &[
            (Method::Oauth, NOT_IN_THIS_RELEASE),
            (Method::NodeProxyKey, NOT_IN_THIS_RELEASE),
        ],
        key: KeyNeed::One(Vendor::Xai),
        login_name: "",
        unsupported: Some(NOT_IN_THIS_RELEASE),
    },
    AgentRow {
        id: "muse",
        vendor: "meta",
        offered: &[],
        not_offered: &[(Method::NodeProxyKey, NOT_IN_THIS_RELEASE)],
        key: KeyNeed::One(Vendor::Meta),
        login_name: "",
        unsupported: Some(NOT_IN_THIS_RELEASE),
    },
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UnsupportedMethod {
    pub(crate) method: Method,
    pub(crate) reason: String,
}

/// What the picker and the Agents tab show (lanes/L6 3.4 `AgentSignInView`, plus `unsupported`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentSignInView {
    pub(crate) agent_id: String,
    pub(crate) vendor: &'static str,
    pub(crate) methods: Vec<Method>,
    pub(crate) unsupported: Vec<UnsupportedMethod>,
    pub(crate) active: Option<Method>,
    pub(crate) credential_location: CredentialLocation,
    pub(crate) status: Status,
    pub(crate) note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    active: Method,
    set_at_ms: u64,
    /// Set (and saved) before a removal's cleanup starts, cleared with the record when it ends: a
    /// removal cut short is listed as unfinished, never as signed in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    removing: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Records {
    version: u32,
    agents: BTreeMap<String, Record>,
}

impl Default for Records {
    fn default() -> Records {
        Records {
            version: RECORDS_VERSION,
            agents: BTreeMap::new(),
        }
    }
}

/// Where the records live, the agents' homes, and the keychain presence question.
pub(crate) struct Ctx<'a> {
    pub(crate) records: &'a Path,
    pub(crate) homes: &'a AgentHomes,
    /// Whether `provider-key:<vendor>` is in the keychain. Presence only.
    pub(crate) key_present: &'a dyn Fn(Vendor) -> bool,
    /// Whether the in-process model proxy answered. When it did not, no key presence is known, so
    /// a proxy-key agent reads `needs_review` with a proxy note instead of a missing-key note.
    pub(crate) proxy_running: bool,
    /// Whether the runtime would launch this agent with a proxy route (L1
    /// `agent_runtime::check_route_served`): a proxy-key sign-in is usable only then.
    pub(crate) route_served: &'a dyn Fn(&str) -> Result<(), String>,
}

impl Ctx<'_> {
    fn key_ok(&self, need: KeyNeed) -> bool {
        match need {
            KeyNeed::One(v) => (self.key_present)(v),
            KeyNeed::Any => Vendor::ALL.into_iter().any(|v| (self.key_present)(v)),
        }
    }
}

fn row(id: &str) -> Result<&'static AgentRow, String> {
    AGENTS
        .iter()
        .find(|r| r.id == id)
        .ok_or_else(|| format!("\"{}\" has no sign-in record", id.escape_debug()))
}

/// `id` checked against L1's reviewed agent lock, then against the method table.
fn known(id: &str) -> Result<(AgentId, &'static AgentRow), String> {
    let aid = agent_auth::locked_agent(id).map_err(String::from)?;
    Ok((aid, row(id)?))
}

fn vendor_name(need: KeyNeed) -> &'static str {
    match need {
        KeyNeed::One(Vendor::OpenAi) => "OpenAI",
        KeyNeed::One(Vendor::Anthropic) => "Anthropic",
        KeyNeed::One(Vendor::Gemini) => "Gemini",
        KeyNeed::One(Vendor::Xai) => "xAI",
        KeyNeed::One(Vendor::DeepSeek) => "DeepSeek",
        KeyNeed::One(Vendor::Meta) => "Meta",
        KeyNeed::Any => "model provider",
    }
}

fn load(path: &Path) -> Result<Records, String> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Records::default()),
        Err(e) => return Err(format!("Agent sign-in records unreadable: {e}")),
    };
    if !meta.is_file() || meta.len() > MAX_RECORDS_BYTES {
        return Err("Agent sign-in records refused: not a plain file of the expected size".into());
    }
    let bytes =
        std::fs::read(path).map_err(|e| format!("Agent sign-in records unreadable: {e}"))?;
    // The parse error is not echoed: an invalid-type error quotes the file's value.
    let r: Records = serde_json::from_slice(&bytes).map_err(|_| {
        "Agent sign-in records do not parse; remove the file to reset the records".to_string()
    })?;
    if r.version != RECORDS_VERSION {
        return Err(format!(
            "Agent sign-in records version {} is not {RECORDS_VERSION}",
            r.version
        ));
    }
    Ok(r)
}

fn save(path: &Path, r: &Records) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Agent sign-in records: {e}"))?;
    }
    let bytes = serde_json::to_vec_pretty(r).map_err(|e| format!("Agent sign-in records: {e}"))?;
    crate::hermes_mcp::write_private(path, &bytes)
        .map_err(|e| format!("Agent sign-in records not saved: {e}"))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn view(ctx: &Ctx<'_>, aid: &AgentId, row: &AgentRow, rec: Option<&Record>) -> AgentSignInView {
    let mut v = AgentSignInView {
        agent_id: row.id.to_string(),
        vendor: row.vendor,
        methods: row.offered.to_vec(),
        unsupported: row
            .not_offered
            .iter()
            .map(|&(method, reason)| UnsupportedMethod {
                method,
                reason: reason.to_string(),
            })
            .collect(),
        active: None,
        credential_location: CredentialLocation::None,
        status: Status::SignedOut,
        note: None,
    };
    if let Some(reason) = row.unsupported {
        v.methods.clear();
        v.status = Status::Unsupported;
        v.note = Some(reason.to_string());
        return v;
    }
    let Some(rec) = rec else {
        return v;
    };
    v.active = Some(rec.active);
    if rec.removing {
        v.status = Status::NeedsReview;
        v.note = Some(REMOVAL_UNFINISHED.into());
        return v;
    }
    if !row.offered.contains(&rec.active) {
        v.status = Status::NeedsReview;
        v.note = Some("The recorded sign-in method is no longer offered; pick another".into());
        return v;
    }
    let own_login = ctx.homes.home_status(aid).own_login_present;
    match rec.active {
        Method::NodeProxyKey => {
            v.credential_location = CredentialLocation::OsKeychain;
            if !ctx.proxy_running {
                v.status = Status::NeedsReview;
                v.note = Some(
                    "The node's model proxy is not running, so the key cannot be checked; restart Core"
                        .into(),
                );
            } else if own_login == Some(true) {
                // A vendor sign-in left in the home from an earlier vendor_login: the agent may
                // still use it, so the record alone does not say which credential it signs in with.
                v.status = Status::NeedsReview;
                v.note = Some(format!(
                    "This agent's own {} sign-in is still in its folder and it may use that \
                     instead of your key; remove the sign-in, then pick the key again",
                    row.login_name
                ));
            } else if (ctx.route_served)(row.id).is_err() {
                v.status = Status::NeedsReview;
                v.note = Some(PROXY_LAUNCH_NOT_READY.into());
            } else if ctx.key_ok(row.key) {
                v.status = Status::SignedIn;
                v.note = Some(format!(
                    "Uses your {} key through the node's model proxy; the key stays in the OS keychain",
                    vendor_name(row.key)
                ));
            } else {
                v.status = Status::NeedsReview;
                v.note = Some(format!(
                    "No {} key in Settings › Models; add it again or pick another method",
                    vendor_name(row.key)
                ));
            }
        }
        // Unreachable today (no row offers `oauth`, and an unoffered record returns above). The
        // spec keeps an OAuth credential in the OS keychain, so it is reported there.
        Method::Oauth => {
            v.credential_location = CredentialLocation::OsKeychain;
            v.status = Status::NeedsReview;
            v.note = Some("This sign-in method is not available in this version of Core".into());
        }
        Method::VendorLogin => {
            v.credential_location = CredentialLocation::AppDataVendorFile;
            let kept = "kept in this agent's own folder in Core's app data";
            match own_login {
                Some(true) => {
                    v.status = Status::SignedIn;
                    v.note = Some(format!("Signed in with {}; {kept}", row.login_name));
                }
                Some(false) => {
                    v.note = Some(format!(
                        "Sign in with {} runs in the agent; it will be {kept}",
                        row.login_name
                    ));
                }
                None => {
                    v.status = Status::NeedsReview;
                    v.note = Some("Core does not know where this agent keeps its sign-in".into());
                }
            }
        }
    }
    v
}

/// `agent_signin_list`: one view per agent in the method table, in table order.
pub(crate) fn list(ctx: &Ctx<'_>) -> Result<Vec<AgentSignInView>, String> {
    let recs = load(ctx.records)?;
    AGENTS
        .iter()
        .map(|row| {
            let (aid, row) = known(row.id)?;
            Ok(view(ctx, &aid, row, recs.agents.get(row.id)))
        })
        .collect()
}

/// `agent_signin_start`: record the method an agent signs in with. A proxy-key method needs the
/// vendor key present; a vendor login gets the agent's own home ready for the agent to write its
/// sign-in into (the login itself runs in the agent, through L1's ACP `authenticate`).
pub(crate) fn start(ctx: &Ctx<'_>, id: &str, method: &str) -> Result<AgentSignInView, String> {
    let (aid, row) = known(id)?;
    let m = Method::parse(method)
        .ok_or_else(|| format!("\"{}\" is not a sign-in method", method.escape_debug()))?;
    if let Some(reason) = row.unsupported {
        return Err(format!("unsupported: {reason}"));
    }
    if !row.offered.contains(&m) {
        let reason = row
            .not_offered
            .iter()
            .find(|(n, _)| *n == m)
            .map_or("not offered for this agent", |(_, r)| *r);
        return Err(format!("unsupported: {reason}"));
    }
    match m {
        Method::NodeProxyKey => {
            if !ctx.proxy_running {
                return Err(
                    "The node's model proxy is not running; restart Core and try again".into(),
                );
            }
            if (ctx.route_served)(row.id).is_err() {
                return Err(PROXY_LAUNCH_NOT_READY.into());
            }
            if !ctx.key_ok(row.key) {
                return Err(format!(
                    "Add your {} key in Settings › Models first",
                    vendor_name(row.key)
                ));
            }
        }
        Method::VendorLogin => {
            ctx.homes.ensure_home(&aid).map_err(String::from)?;
        }
        Method::Oauth => return Err("unsupported: not offered for this agent".into()),
    }
    let _guard = records_guard();
    let mut recs = load(ctx.records)?;
    recs.agents.insert(
        row.id.to_string(),
        Record {
            active: m,
            set_at_ms: now_ms(),
            removing: false,
        },
    );
    save(ctx.records, &recs)?;
    Ok(view(ctx, &aid, row, recs.agents.get(row.id)))
}

/// `agent_signin_remove`: sign the agent out through L1 (its routes revoked, its own home emptied
/// when it has one), then drop its record. The keychain is never touched.
///
/// Emptying the home is L1's sign-out: for every agent with a home, including a proxy-key agent
/// such as Claude Agent after a launch, the whole home goes (its settings and sessions too), not
/// only a credential. The Agents tab copy (WP11a) must say so.
///
/// The records file is read, and the record marked `removing` and saved, before anything is
/// signed out: a records file that does not load or save refuses the removal with nothing
/// changed, and a removal cut short after that is listed as unfinished until a retry ends it.
///
/// Only a home that is genuinely absent (some level of `agents/<id>/home` not there, every level
/// above it a real folder) skips L1's sign-out; the agent's sessions are still closed and its
/// routes revoked. Any other home, a symlink or a file at any level included, goes through
/// `sign_out_at`, which refuses what it cannot open safely, so the removal fails instead of
/// answering signed out.
pub(crate) fn remove(
    ctx: &Ctx<'_>,
    proxy: Option<&ModelProxy>,
    id: &str,
) -> Result<AgentSignInView, String> {
    let (aid, row) = known(id)?;
    let _guard = records_guard();
    let mut recs = load(ctx.records)?;
    if let Some(rec) = recs.agents.get_mut(row.id) {
        if !rec.removing {
            rec.removing = true;
            save(ctx.records, &recs)?;
        }
    }
    if home_absent(ctx.homes, &aid)? {
        let (_, _closing) = crate::hermes::agent_runtime::close_agent(aid.as_str());
        agent_auth::revoke_agent_routes(proxy, &aid);
    } else {
        agent_auth::sign_out_at(ctx.homes, proxy, row.id).map_err(String::from)?;
    }
    if recs.agents.remove(row.id).is_some() {
        save(ctx.records, &recs)?;
    }
    Ok(view(ctx, &aid, row, None))
}

/// Whether the agent's home is genuinely absent: walking `agents`, `<id>`, `home` below core's app
/// data, some level is not there and every level before it is a real folder (metadata only, no
/// link followed at that level). A link or a non-folder at any level is not absent; a metadata
/// error other than "not found" is an error.
fn home_absent(homes: &AgentHomes, aid: &AgentId) -> Result<bool, String> {
    let home = homes.home(aid);
    let agent_dir = homes.agent_dir(aid);
    let Some(agents) = agent_dir.parent() else {
        return Ok(false);
    };
    for level in [agents, agent_dir.as_path(), home.as_path()] {
        match std::fs::symlink_metadata(level) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => return Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(true),
            Err(e) => return Err(format!("This agent's folder cannot be checked: {e}")),
        }
    }
    Ok(false)
}

fn with_app<T: Send + 'static>(
    app: tauri::AppHandle,
    f: impl FnOnce(&Ctx<'_>, Option<&ModelProxy>) -> Result<T, String> + Send + 'static,
) -> impl std::future::Future<Output = Result<T, String>> {
    crate::blocking::off_main(move || {
        use tauri::Manager;
        let records = crate::mcp_servers::hermes_dir(&app)?.join(RECORDS_FILE);
        let homes = AgentHomes::new(&app.path().app_data_dir().map_err(|e| e.to_string())?);
        let proxy = crate::ai::proxy_for_app(&app).ok();
        let present = |v: Vendor| {
            proxy
                .as_deref()
                .is_some_and(|p| p.key_configured(&crate::model_provider::ProviderId::Vendor(v)))
        };
        f(
            &Ctx {
                records: &records,
                homes: &homes,
                key_present: &present,
                proxy_running: proxy.is_some(),
                route_served: &crate::hermes::agent_runtime::check_route_served,
            },
            proxy.as_deref(),
        )
    })
}

/// `agent_signin_list`.
/// Data source: the method table, keychain presence of `provider-key:<vendor>`, vendor sign-in
/// file presence in each agent's home, the records file, and L1's routed-launch check.
#[tauri::command]
pub(crate) async fn agent_signin_list(
    app: tauri::AppHandle,
) -> Result<Vec<AgentSignInView>, String> {
    with_app(app, |ctx, _| list(ctx)).await
}

/// `agent_signin_start { agentId, method }`. Writes the records file and, for a vendor login,
/// the agent's empty home.
/// Data source: as `agent_signin_list`.
#[tauri::command]
pub(crate) async fn agent_signin_start(
    app: tauri::AppHandle,
    agent_id: String,
    method: String,
) -> Result<AgentSignInView, String> {
    with_app(app, move |ctx, _| start(ctx, &agent_id, &method)).await
}

/// `agent_signin_remove { agentId }`. Revokes the agent's routes and signs it out through L1.
/// Data source: as `agent_signin_list`, plus the in-process model proxy and L1's ACP host.
#[tauri::command]
pub(crate) async fn agent_signin_remove(
    app: tauri::AppHandle,
    agent_id: String,
) -> Result<AgentSignInView, String> {
    with_app(app, move |ctx, proxy| remove(ctx, proxy, &agent_id)).await
}
