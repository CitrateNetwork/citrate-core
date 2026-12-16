//! L6-WP10: install an MCP server from the Marketplace (`mcp_install_stage`,
//! `mcp_install_approve`).
//!
//! Data source (Rule 7): the Marketplace catalog view ([`super::catalog_view_for`]: the verified
//! brand servers compiled into the app and the signed subregistry), the member's saved servers
//! (`mcp-servers.json`, through `mcp_servers::with_store`), and for a sign-in the custody vault slot
//! a reference names (`connection-mcp-<connectorId>`; nothing here reads it).
//!
//! Stage shows the member what would be saved and keeps it under a single-use stage id that
//! expires after `store_catalog::STAGE_TTL_SECS`, as the Store does. Approve (a member click) re-reads the
//! catalog, refuses an entry that changed, and saves a remote server DISABLED through
//! `mcp_servers::apply_save`, so the name rules, the URL rules and `MAX_SERVERS` hold as for a
//! hand-added server. Then the existing review and enable gate applies unchanged:
//! - a server that signs in (`auth: oauth`) stays "needs review"
//!   ([`crate::mcp_servers::SIGN_IN_THEN_REVIEW`]) until the member signs in and L1's agent
//!   gateway checks it with that sign-in; no enable without that check;
//! - every tool of every server is untrusted, a verified brand's included;
//! - write tools are off; the member turns them on in the editor.
//!
//! A package server (npm, PyPI, OCI) is never run or saved here: stage refuses it with
//! `use_editor`, and the member adds it by hand in the MCP editor.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use sha2::{Digest as _, Sha256};

use super::{normalize_url, McpCatalogEntry};
use crate::mcp_servers::{
    apply_save, is_reserved_name, views, AuthRef, Registry, SaveEffects, SecretStore, ServerInput,
    ServerView, MAX_SERVERS,
};
use crate::store_catalog::{is_stage_id, new_stage_id, Outcome, Refusal, STAGE_TTL_SECS};

/// The Marketplace install flag (lanes/L6 WP10). Off until a release build has a recorded install,
/// sign-in, review and enable (runtime-proven). Off: both commands refuse with `disabled` before
/// reading anything. Row in `release/flags.json` (L0-WP09i): lane L6, default false, sign-off none.
// @flag MARKETPLACE_INSTALL
pub(crate) const MARKETPLACE_INSTALL: bool = false;

/// Whether Marketplace install is on for this run. A debug build can turn it on with
/// `CITRATE_MARKETPLACE_INSTALL=1`; a release build reads only the compiled flag.
pub(crate) fn marketplace_install_enabled() -> bool {
    #[cfg(debug_assertions)]
    if std::env::var("CITRATE_MARKETPLACE_INSTALL").is_ok_and(|v| v == "1") {
        return true;
    }
    MARKETPLACE_INSTALL
}

/// At most this many stages are kept; staging another drops the oldest.
const MAX_STAGES: usize = 32;
const MAX_NAME: usize = 24;

fn refuse(code: &str, message: impl Into<String>) -> Refusal {
    Refusal {
        code: code.to_string(),
        message: message.into(),
    }
}

/// The install sheet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct McpInstallStaged {
    pub(crate) stage_id: String,
    pub(crate) entry: McpCatalogEntry,
    pub(crate) server_name: String,
    pub(crate) url: String,
    /// The connection a remote server signs in with, when it signs in.
    pub(crate) connector_id: Option<String>,
    /// Why the saved server cannot be checked yet (a server that signs in).
    pub(crate) review_note: Option<String>,
    /// Unix seconds after which the sheet must be staged again.
    pub(crate) expires_at: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct Staged {
    pub(crate) entry: McpCatalogEntry,
    pub(crate) server_name: String,
    pub(crate) created_at: u64,
}

/// Single-use stages, process memory only (a restart forgets every one).
#[derive(Debug, Default)]
pub(crate) struct Stages(HashMap<String, Staged>);

impl Stages {
    fn insert(&mut self, staged: Staged, now: u64) -> String {
        self.0
            .retain(|_, s| now < s.created_at.saturating_add(STAGE_TTL_SECS));
        while self.0.len() >= MAX_STAGES {
            let oldest = self
                .0
                .iter()
                .min_by_key(|(_, s)| s.created_at)
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => self.0.remove(&k),
                None => break,
            };
        }
        let id = new_stage_id();
        self.0.insert(id.clone(), staged);
        id
    }

    /// Take a stage: it is gone after this call, whatever follows.
    pub(crate) fn take(&mut self, stage_id: &str, now: u64) -> Result<Staged, Refusal> {
        let expired = || refuse("stage_expired", "This install sheet expired; open it again");
        if !is_stage_id(stage_id) {
            return Err(expired());
        }
        let s = self.0.remove(stage_id).ok_or_else(expired)?;
        if now >= s.created_at.saturating_add(STAGE_TTL_SECS) {
            return Err(expired());
        }
        Ok(s)
    }
}

/// The name the server is saved under: a brand row's id, else the entry's name in the form's
/// characters; `-2`..`-9` is added when it is reserved or another server uses it.
fn server_name(entry: &McpCatalogEntry, reg: &Registry) -> Result<String, Refusal> {
    let base = match entry.entry_id.strip_prefix("brand:") {
        Some(id) => id.to_string(),
        None => {
            let mut n = String::new();
            for c in entry.name.chars().map(|c| c.to_ascii_lowercase()) {
                if c.is_ascii_lowercase() || c.is_ascii_digit() {
                    n.push(c);
                } else if !n.is_empty() && !n.ends_with('-') {
                    n.push('-');
                }
            }
            n.truncate(MAX_NAME);
            let n = n.trim_end_matches('-').to_string();
            if n.is_empty() {
                "mcp-server".to_string()
            } else {
                n
            }
        }
    };
    let free = |n: &str| !is_reserved_name(n) && !reg.servers.iter().any(|s| s.name == n);
    if free(&base) {
        return Ok(base);
    }
    for i in 2..=9 {
        let mut b = base.clone();
        b.truncate(MAX_NAME - 2);
        let n = format!("{}-{i}", b.trim_end_matches('-'));
        if free(&n) {
            return Ok(n);
        }
    }
    Err(refuse(
        "install_failed",
        "No free server name for this entry; rename or remove a server first",
    ))
}

/// The connection a remote entry signs in with (L6-WP10c). A brand row keeps its brand id: one
/// pinned URL per brand, and the GitHub migration looks for `github`. Any other row gets its name
/// in connection-id characters plus the first 8 hex digits of SHA-256 over its canonical URL, so
/// two entries under one name at different URLs never share a vault slot, and a reinstall at the
/// same URL finds its own sign-in again.
fn connector_id(entry: &McpCatalogEntry, url: &str) -> String {
    if let Some(id) = entry.entry_id.strip_prefix("brand:") {
        return id.to_string();
    }
    let mut n: String = entry
        .name
        .chars()
        .map(|c| c.to_ascii_lowercase())
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                c
            } else {
                '-'
            }
        })
        .collect();
    n.truncate(MAX_NAME);
    let n = n.trim_matches('-');
    let digest = Sha256::digest(normalize_url(url).as_bytes());
    let short = hex::encode(&digest[..4]);
    if n.is_empty() {
        format!("mcp-{short}")
    } else {
        format!("{n}-{short}")
    }
}

/// The form a remote entry is saved with, or why it is not.
fn plan(entry: &McpCatalogEntry, reg: &Registry) -> Result<ServerInput, Refusal> {
    let Some(url) = entry.remote_url.clone() else {
        return Err(refuse(
            "use_editor",
            "A package server is added by hand in Settings > MCP servers; the Marketplace installs remote servers",
        ));
    };
    let target = normalize_url(&url);
    let saved = reg
        .servers
        .iter()
        .any(|s| s.url.as_deref().map(normalize_url).as_deref() == Some(target.as_str()));
    if saved {
        return Err(refuse(
            "already_installed",
            format!("{} is already in your MCP servers", entry.name),
        ));
    }
    if reg.servers.len() >= MAX_SERVERS {
        return Err(refuse(
            "install_failed",
            format!("At most {MAX_SERVERS} MCP servers; remove one first"),
        ));
    }
    let name = server_name(entry, reg)?;
    // `unknown` (a signed row no pinned row vouches for) is saved without a reference: if the
    // server needs a sign-in, its check fails and it stays off.
    let auth = if entry.auth == "oauth" {
        let made = AuthRef::for_url(&connector_id(entry, &url), &url);
        Some(made.ok_or_else(|| refuse("install_failed", "This entry's URL is not valid"))?)
    } else {
        None
    };
    Ok(ServerInput {
        name,
        transport: "http".to_string(),
        command: None,
        args: Vec::new(),
        cwd: None,
        url: Some(url),
        env: Vec::new(),
        // Write tools stay off whatever the entry says; the member turns them on per server.
        allow_write_tools: false,
        previous_name: None,
        auth,
    })
}

/// Stage `entry` against the saved servers `reg`. Saves nothing and runs nothing.
pub(crate) fn stage(
    stages: &mut Stages,
    entry: &McpCatalogEntry,
    reg: &Registry,
    now: u64,
) -> Result<McpInstallStaged, Refusal> {
    let input = plan(entry, reg)?;
    let connector_id = input.auth.map(|a| a.connector_id);
    let review_note = connector_id
        .as_ref()
        .map(|_| crate::mcp_servers::SIGN_IN_THEN_REVIEW.to_string());
    let stage_id = stages.insert(
        Staged {
            entry: entry.clone(),
            server_name: input.name.clone(),
            created_at: now,
        },
        now,
    );
    Ok(McpInstallStaged {
        stage_id,
        entry: entry.clone(),
        server_name: input.name,
        url: input.url.unwrap_or_default(),
        connector_id,
        review_note,
        expires_at: now.saturating_add(STAGE_TTL_SECS),
    })
}

/// The fields of an entry that decide what is saved; anything else (the installed flag) may move.
fn same_install(a: &McpCatalogEntry, b: &McpCatalogEntry) -> bool {
    a.entry_id == b.entry_id
        && a.remote_url == b.remote_url
        && a.packages == b.packages
        && a.auth == b.auth
        && a.trust == b.trust
}

/// Save the staged entry DISABLED in `reg` (the caller commits the file). `current` is the
/// catalog as it reads now: an entry that left it or changed is refused.
pub(crate) fn approve(
    staged: Staged,
    current: &[McpCatalogEntry],
    reg: &mut Registry,
    secrets: &dyn SecretStore,
) -> Result<(ServerView, SaveEffects), Refusal> {
    let changed = || {
        refuse(
            "changed",
            "This entry changed since the install sheet opened; open it again",
        )
    };
    let now_entry = current
        .iter()
        .find(|e| e.entry_id == staged.entry.entry_id)
        .ok_or_else(changed)?;
    if !same_install(now_entry, &staged.entry) {
        return Err(changed());
    }
    let input = plan(now_entry, reg)?;
    if input.name != staged.server_name {
        return Err(changed());
    }
    let name = input.name.clone();
    let effects = apply_save(reg, input, secrets).map_err(|errs| {
        let text: Vec<String> = errs.into_iter().map(|e| e.message).collect();
        refuse("install_failed", text.join("; "))
    })?;
    let view = views(reg)
        .into_iter()
        .find(|v| v.name == name)
        .ok_or_else(|| refuse("install_failed", "The saved server is missing"))?;
    Ok((view, effects))
}

fn stages() -> &'static Mutex<Stages> {
    static S: OnceLock<Mutex<Stages>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(Stages::default()))
}

fn now_secs() -> u64 {
    super::subregistry::now_secs()
}

fn disabled() -> Refusal {
    refuse(
        "disabled",
        "Installing from the Marketplace is not turned on in this version; add the server in Settings > MCP servers",
    )
}

async fn current_entries(app: &tauri::AppHandle) -> Vec<McpCatalogEntry> {
    let installed = super::saved_urls_for(app).await;
    super::catalog_view_for(app, &installed).await.entries
}

/// **mcp_install_stage**: the install sheet for one Marketplace entry.
/// Data source: the Marketplace catalog view (pinned brand list and signed subregistry) and the
/// saved MCP servers (`mcp-servers.json`); saves nothing and runs nothing.
#[tauri::command]
pub(crate) async fn mcp_install_stage(
    app: tauri::AppHandle,
    entry_id: String,
) -> Result<Outcome<McpInstallStaged>, String> {
    if !marketplace_install_enabled() {
        return Ok(Err(disabled()).into());
    }
    let entries = current_entries(&app).await;
    let Some(entry) = entries.into_iter().find(|e| e.entry_id == entry_id) else {
        return Ok(Err(refuse("not_listed", "That entry is not in the Marketplace")).into());
    };
    crate::blocking::off_main(move || {
        crate::mcp_servers::with_store(&app, |st| {
            let reg = st.load()?;
            let mut s = stages().lock().unwrap_or_else(|e| e.into_inner());
            Ok(stage(&mut s, &entry, &reg, now_secs()).into())
        })
    })
    .await
}

/// **mcp_install_approve**: the member approved the sheet: save the server turned off.
/// Data source: the single-use stage from `mcp_install_stage`, the catalog view re-read now, and
/// `mcp-servers.json` (written through `mcp_servers::apply_save`); runs nothing.
#[tauri::command]
pub(crate) async fn mcp_install_approve(
    app: tauri::AppHandle,
    stage_id: String,
) -> Result<Outcome<ServerView>, String> {
    if !marketplace_install_enabled() {
        return Ok(Err(disabled()).into());
    }
    let taken = stages()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take(&stage_id, now_secs());
    let staged = match taken {
        Ok(s) => s,
        Err(r) => return Ok(Err(r).into()),
    };
    let current = current_entries(&app).await;
    crate::blocking::off_main(move || {
        crate::mcp_servers::with_store(&app, |st| {
            let mut reg = st.load()?;
            match approve(staged, &current, &mut reg, st.secrets()) {
                Ok((view, effects)) => {
                    st.commit(&reg, &effects)?;
                    Ok(Ok(view).into())
                }
                Err(r) => Ok(Err(r).into()),
            }
        })
    })
    .await
}
