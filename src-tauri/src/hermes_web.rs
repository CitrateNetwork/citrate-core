//! HUP-S5.1 / S5.2 / S5.3: the member's web opt-ins for Hermes: its own browser (the managed
//! Chromium, `CITRATE_HERMES_BROWSER`), private search (`web_search` over a local SearXNG), page
//! reading (`read_url`, local readability by default, the Jina Reader only as an explicit choice),
//! and the opt-in TypeSafe Jev backend of the `decide()` slot.
//!
//! The tools themselves run in the Hermes sidecar (citrate-agent-runtime `agent-search`,
//! `agent-loop::decide`). Core owns the member's choices: it stores them in
//! `<app data>/hermes/web-settings.json` and turns them into the sidecar's environment when it
//! starts Hermes ([`sidecar_env`]). Changes apply the next time Hermes starts.
//!
//! **Defaults.** [`HermesWebSettings::default`] is everything off: no browser, no search tools,
//! local reading, no Jev. A member who has never saved these settings gets
//! [`HermesWebSettings::first_run`] instead: the same, with web search ON (owner decision
//! 2026-12-18, 0.6.4 SEARCH-064: web search must work for every member with no setup). Core then
//! installs SearXNG on this computer from pinned upstream parts (`searxng_setup.rs`) and Hermes
//! says "Setting up web search" until it is ready. A settings file the member saved keeps their
//! choice, including off.
//!
//! **The browser.** With the switch on, the sidecar offers the `browser_*` tools and runs a
//! headless Chromium with a fresh private profile. It prefers the managed Chromium installed by the
//! signed component updater (`chromium` component, HUP-S5.5): when that is installed, core passes
//! its executable as `CITRATE_BROWSER_CHROMIUM`. Until then the sidecar uses a Chrome already on
//! this computer, or reports "not installed". When the component updater's last verified
//! manifest has expired (`browserMayOpenWeb` is false), core also passes
//! `CITRATE_BROWSER_OPEN_WEB=0` with the managed Chromium, and the sidecar keeps that browser to
//! developer-allowed pages on this machine (HUP-S5.5). The rule follows the managed Chromium: with
//! none installed (every machine until the component key exists) nothing changes. Attaching to the member's own Chrome is never a
//! setting: it stays a per-session consent in the Browser pop-out.
//!
//! **Keys.** A Jina or TypeSafe key is a file the member chooses (absolute path, readable only by
//! them); core passes the path, never the key, and never reads or returns it. Moving these keys into
//! the custody vault is pending owner sign-off.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The settings file inside the Hermes data folder.
pub const SETTINGS_FILE: &str = "web-settings.json";
/// Most Jev origins a member can list.
pub const MAX_JEV_ORIGINS: usize = 32;

/// Every variable [`sidecar_env`] may emit. The manager drops anything else from an env source, so
/// these settings can never override the control bind, the bearer file, or the capsule folder.
pub const SIDECAR_ENV_KEYS: &[&str] = &[
    "CITRATE_HERMES_BROWSER",
    "CITRATE_BROWSER_CHROMIUM",
    "CITRATE_BROWSER_OPEN_WEB",
    "CITRATE_HERMES_SEARCH",
    "CITRATE_HERMES_SEARXNG",
    "CITRATE_HERMES_SEARXNG_DATA",
    "CITRATE_HERMES_SEARXNG_SETUP",
    "CITRATE_HERMES_READER",
    "CITRATE_HERMES_JINA_KEY_FILE",
    "CITRATE_HERMES_JEV",
    "CITRATE_HERMES_JEV_KEY_FILE",
    "CITRATE_HERMES_JEV_ORIGINS",
    "CITRATE_HERMES_JEV_NON_WEB",
    "CITRATE_HERMES_DECIDE_LOG",
];

/// Extra sidecar environment, computed at each start.
pub type EnvSource = Arc<dyn Fn() -> Vec<(String, String)> + Send + Sync>;

/// How `read_url` turns a page into text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReaderChoice {
    /// Fetch here and extract on this machine.
    #[default]
    Local,
    /// Send the URL to the Jina Reader (a third-party service).
    Jina,
}

/// The member's choices. Every field defaults to off / local; see [`HermesWebSettings::first_run`]
/// for a member who has never saved them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HermesWebSettings {
    /// HUP-S5.1: offer the `browser_*` tools (Hermes's own headless browser). Off by default.
    pub browser_enabled: bool,
    /// Offer `web_search` + `read_url` to Hermes.
    pub search_enabled: bool,
    /// Absolute path of `searxng-run` (or its virtualenv). None = search reports "not installed".
    pub searxng_path: Option<String>,
    pub reader: ReaderChoice,
    /// Absolute path of a file holding a Jina API key (optional; the reader works without one).
    pub jina_key_file: Option<String>,
    /// Let the TypeSafe Jev backend answer `decide()` for the listed origins.
    pub jev_enabled: bool,
    /// Absolute path of a file holding the TypeSafe API key (Jev stays off without one).
    pub jev_key_file: Option<String>,
    /// `https://host[:port]` origins Jev may decide for.
    pub jev_origins: Vec<String>,
    /// Jev may also answer decisions with no web origin (routing, ranking).
    pub jev_non_web: bool,
}

impl HermesWebSettings {
    /// 0.6.4 (SEARCH-064): the settings of a member who has never saved any: web search on, with
    /// the SearXNG Core installs on this computer and local page reading. Everything else off.
    pub fn first_run() -> Self {
        Self::first_run_for(citrate_components::platform::Platform::current())
    }

    /// [`Self::first_run`] for a given kind of computer: web search is on only where Core can set
    /// SearXNG up (lead decision 3: not on Windows until the on-device workflow passes there).
    pub fn first_run_for(platform: Option<citrate_components::platform::Platform>) -> Self {
        HermesWebSettings {
            search_enabled: crate::searxng_setup::on_device_available(platform),
            ..HermesWebSettings::default()
        }
    }
}

/// Lead decision 3: why web search is hidden on this computer, if it is: Windows (until the
/// on-device workflow passes there) with no SearXNG of the member's own and none installed.
pub fn search_hidden(
    s: &HermesWebSettings,
    installed_searxng: Option<&Path>,
    platform: Option<citrate_components::platform::Platform>,
) -> Option<&'static str> {
    let windows = platform == Some(citrate_components::platform::Platform::WindowsX64);
    (windows && s.searxng_path.is_none() && installed_searxng.is_none())
        .then_some(crate::searxng_setup::NOT_ON_THIS_COMPUTER)
}

/// The settings a Hermes start uses: a saved "on" stays off while web search is hidden, so Hermes
/// is never offered a web_search that cannot work.
pub fn for_start(
    mut s: HermesWebSettings,
    installed_searxng: Option<&Path>,
    platform: Option<citrate_components::platform::Platform>,
) -> HermesWebSettings {
    if search_hidden(&s, installed_searxng, platform).is_some() {
        s.search_enabled = false;
    }
    s
}

/// The status with web search hidden for `why`: the search notices give way to that one sentence.
pub fn with_search_unavailable(mut st: HermesWebStatus, why: &str) -> HermesWebStatus {
    st.notices
        .retain(|n| !n.starts_with("Web search") && !n.contains("SearXNG"));
    st.notices.push(why.to_string());
    st.search_unavailable = Some(why.to_string());
    st.searxng_setup = None;
    st
}

/// What the Settings card shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HermesWebStatus {
    pub settings: HermesWebSettings,
    /// HUP-S5.1: the managed Chromium's executable when the signed `chromium` component is
    /// installed; `None` = not installed (the sidecar then looks for a Chrome on this computer).
    pub managed_chromium: Option<String>,
    /// The configured SearXNG program exists.
    pub searxng_found: bool,
    pub jina_key_file_found: bool,
    pub jev_key_file_found: bool,
    /// Plain statements of what leaves the machine, and what is off and why.
    pub notices: Vec<String>,
    /// Settings take effect when Hermes next starts (always true; stated so the UI says it).
    pub applies_on_restart: bool,
    /// A settings file that could not be read (the defaults are shown instead).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load_error: Option<String>,
    /// 0.6.4: what the on-device SearXNG setup is doing (`<components>/searxng-local/status.json`),
    /// when web search uses it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub searxng_setup: Option<citrate_components::searxng_local::SetupStatus>,
    /// Lead decision 3: set when web search is hidden on this computer, with the reason.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search_unavailable: Option<String>,
}

fn clean_path(p: Option<String>, what: &str) -> Result<Option<String>, String> {
    match p.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) if Path::new(&s).is_absolute() => Ok(Some(s)),
        Some(_) => Err(format!("{what} must be an absolute path")),
    }
}

/// `https://host[:port]`, lowercased, no path, query, fragment or userinfo.
fn normalize_https_origin(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    let rest = s
        .get(..8)
        .filter(|p| p.eq_ignore_ascii_case("https://"))
        .map(|_| &s[8..])
        .ok_or_else(|| format!("{s:?}: a Jev origin must start with https://"))?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.is_empty()
        || rest
            .chars()
            .any(|c| matches!(c, '/' | '?' | '#' | '@' | '\\') || c.is_whitespace())
    {
        return Err(format!(
            "{s:?}: a Jev origin is scheme and host only (https://host or https://host:port)"
        ));
    }
    Ok(format!("https://{}", rest.to_ascii_lowercase()))
}

/// Check and normalize settings before they are stored.
pub fn validate(s: HermesWebSettings) -> Result<HermesWebSettings, String> {
    let mut origins: Vec<String> = Vec::new();
    for o in &s.jev_origins {
        let n = normalize_https_origin(o)?;
        if !origins.contains(&n) {
            origins.push(n);
        }
    }
    if origins.len() > MAX_JEV_ORIGINS {
        return Err(format!("at most {MAX_JEV_ORIGINS} Jev origins"));
    }
    Ok(HermesWebSettings {
        searxng_path: clean_path(s.searxng_path, "the SearXNG path")?,
        jina_key_file: clean_path(s.jina_key_file, "the Jina key file")?,
        jev_key_file: clean_path(s.jev_key_file, "the TypeSafe key file")?,
        jev_origins: origins,
        ..s
    })
}

/// The stored settings; a missing file (a member who never saved them) is
/// [`HermesWebSettings::first_run`], a corrupt one is an error.
pub fn load(dir: &Path) -> Result<HermesWebSettings, String> {
    match std::fs::read_to_string(dir.join(SETTINGS_FILE)) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|_| "the web settings file is not valid; defaults are in use".to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HermesWebSettings::first_run()),
        Err(_) => Err("the web settings file could not be read; defaults are in use".into()),
    }
}

/// Store settings (written to a temp file, then renamed).
pub fn save(dir: &Path, s: &HermesWebSettings) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|_| "cannot create the Hermes data folder".to_string())?;
    let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!("{SETTINGS_FILE}.tmp"));
    std::fs::write(&tmp, text).map_err(|_| "cannot write the web settings".to_string())?;
    std::fs::rename(&tmp, dir.join(SETTINGS_FILE))
        .map_err(|_| "cannot write the web settings".to_string())
}

/// The sidecar environment for these settings, with no managed Chromium installed. The default
/// settings produce nothing.
#[cfg(test)]
pub fn sidecar_env(s: &HermesWebSettings, hermes_dir: &Path) -> Vec<(String, String)> {
    sidecar_env_with(s, hermes_dir, None)
}

/// The sidecar environment for these settings, with a managed Chromium whose updates are current
/// and no SearXNG component installed.
#[cfg(test)]
pub fn sidecar_env_with(
    s: &HermesWebSettings,
    hermes_dir: &Path,
    managed_chromium: Option<&Path>,
) -> Vec<(String, String)> {
    sidecar_env_managed(s, hermes_dir, managed_chromium, true, None)
}

/// The sidecar environment for these settings; `managed_chromium` is the installed managed
/// Chromium's executable, passed only while the browser switch is on. `may_open_web` is the
/// component updater's open-web rule for it (HUP-S5.5): when false, the managed browser is kept
/// off the open web (`CITRATE_BROWSER_OPEN_WEB=0`). It is passed only together with the managed
/// Chromium, never for a system Chrome. `managed_searxng` is the installed SearXNG component's
/// `searxng-run`, used only while web search is on and the member has not named a SearXNG of
/// their own (theirs wins). Tests only since 0.6.4: the app calls [`sidecar_env_full`].
#[cfg(test)]
pub fn sidecar_env_managed(
    s: &HermesWebSettings,
    hermes_dir: &Path,
    managed_chromium: Option<&Path>,
    may_open_web: bool,
    managed_searxng: Option<&Path>,
) -> Vec<(String, String)> {
    sidecar_env_full(
        s,
        hermes_dir,
        managed_chromium,
        may_open_web,
        managed_searxng,
        None,
    )
}

/// [`sidecar_env_managed`] plus the on-device setup's status file (0.6.4): passed as
/// `CITRATE_HERMES_SEARXNG_SETUP` only together with a managed SearXNG path and never when the
/// member named their own, so Hermes can say "Setting up web search" while it installs.
pub fn sidecar_env_full(
    s: &HermesWebSettings,
    hermes_dir: &Path,
    managed_chromium: Option<&Path>,
    may_open_web: bool,
    managed_searxng: Option<&Path>,
    searxng_setup: Option<&Path>,
) -> Vec<(String, String)> {
    let mut env = Vec::new();
    let mut put = |k: &str, v: String| env.push((k.to_string(), v));
    if s.browser_enabled {
        put("CITRATE_HERMES_BROWSER", "1".into());
        if let Some(p) = managed_chromium.filter(|p| p.is_absolute()) {
            put("CITRATE_BROWSER_CHROMIUM", p.to_string_lossy().into_owned());
            if !may_open_web {
                put("CITRATE_BROWSER_OPEN_WEB", "0".into());
            }
        }
    }
    if s.search_enabled {
        put("CITRATE_HERMES_SEARCH", "1".into());
        if let Some(p) = &s.searxng_path {
            put("CITRATE_HERMES_SEARXNG", p.clone());
        } else if let Some(p) = managed_searxng.filter(|p| p.is_absolute()) {
            put("CITRATE_HERMES_SEARXNG", p.to_string_lossy().into_owned());
        }
        if s.searxng_path.is_none() {
            if let Some(f) = searxng_setup.filter(|f| f.is_absolute()) {
                put(
                    "CITRATE_HERMES_SEARXNG_SETUP",
                    f.to_string_lossy().into_owned(),
                );
            }
        }
        put(
            "CITRATE_HERMES_SEARXNG_DATA",
            hermes_dir.join("searxng").to_string_lossy().into_owned(),
        );
        if s.reader == ReaderChoice::Jina {
            put("CITRATE_HERMES_READER", "jina".into());
            if let Some(k) = &s.jina_key_file {
                put("CITRATE_HERMES_JINA_KEY_FILE", k.clone());
            }
        }
    }
    if s.jev_enabled {
        put("CITRATE_HERMES_JEV", "1".into());
        if let Some(k) = &s.jev_key_file {
            put("CITRATE_HERMES_JEV_KEY_FILE", k.clone());
        }
        if !s.jev_origins.is_empty() {
            put("CITRATE_HERMES_JEV_ORIGINS", s.jev_origins.join(","));
        }
        if s.jev_non_web {
            put("CITRATE_HERMES_JEV_NON_WEB", "1".into());
        }
    }
    // The content-free decision log is on only with search or Jev; its retention and rotation
    // are pending owner sign-off.
    if s.search_enabled || s.jev_enabled {
        put(
            "CITRATE_HERMES_DECIDE_LOG",
            hermes_dir
                .join("decisions.jsonl")
                .to_string_lossy()
                .into_owned(),
        );
    }
    env
}

fn file_exists(p: &Option<String>) -> bool {
    p.as_deref()
        .map(|p| Path::new(p).is_file())
        .unwrap_or(false)
}

/// The status the Settings card renders, with no managed Chromium installed.
#[cfg(test)]
pub fn status_for(s: HermesWebSettings, load_error: Option<String>) -> HermesWebStatus {
    status_with(s, load_error, None)
}

/// The status the Settings card renders, with a managed Chromium whose updates are current and no
/// SearXNG component installed.
#[cfg(test)]
pub fn status_with(
    s: HermesWebSettings,
    load_error: Option<String>,
    managed_chromium: Option<&Path>,
) -> HermesWebStatus {
    status_managed(s, load_error, managed_chromium, true, None)
}

/// The status the Settings card renders. `may_open_web` is the component updater's open-web rule
/// for the managed Chromium (HUP-S5.5); `managed_searxng` is the installed SearXNG component.
/// Tests only since 0.6.4: the app calls [`status_full`].
#[cfg(test)]
pub fn status_managed(
    s: HermesWebSettings,
    load_error: Option<String>,
    managed_chromium: Option<&Path>,
    may_open_web: bool,
    managed_searxng: Option<&Path>,
) -> HermesWebStatus {
    status_full(
        s,
        load_error,
        managed_chromium,
        may_open_web,
        managed_searxng,
        None,
    )
}

/// [`status_managed`] with the on-device SearXNG setup (0.6.4): `setup` is its last status when
/// web search uses (or will use) the SearXNG Core installs on this computer.
pub fn status_full(
    s: HermesWebSettings,
    load_error: Option<String>,
    managed_chromium: Option<&Path>,
    may_open_web: bool,
    managed_searxng: Option<&Path>,
    setup: Option<citrate_components::searxng_local::SetupStatus>,
) -> HermesWebStatus {
    use citrate_components::searxng_local::SetupState;
    let mut notices = Vec::new();
    if s.browser_enabled {
        notices.push(match managed_chromium {
            Some(_) => "Hermes's browser is on. It uses the managed Chromium with a fresh private profile each time, never your own browser profile.".to_string(),
            None => "Hermes's browser is on. The managed Chromium is not installed yet (it comes with the signed component updater), so Hermes uses a Chrome already on this computer with a fresh private profile, or says it is not installed.".to_string(),
        });
        if managed_chromium.is_some() && !may_open_web {
            notices.push(
                "The managed Chromium's security updates are not current (the last signed component manifest has expired), so Hermes's browser stays off the open web until the component updater checks again. Pages on this machine that a developer allowed still open.".to_string(),
            );
        }
        notices.push(
            "Pages Hermes opens are treated as untrusted: after it reads one, every click, entry or new address needs your approval. Attaching to your own Chrome is asked for each session in the Browser pop-out.".to_string(),
        );
    }
    let member_searxng = file_exists(&s.searxng_path)
        || s.searxng_path
            .as_deref()
            .map(|p| Path::new(p).join("bin").join("searxng-run").is_file())
            .unwrap_or(false);
    let uses_managed_searxng = s.searxng_path.is_none() && managed_searxng.is_some();
    let searxng_found = member_searxng || uses_managed_searxng;
    let setup = setup.filter(|_| s.search_enabled && s.searxng_path.is_none());
    if s.search_enabled {
        let setting_up = !searxng_found
            && setup.as_ref().is_some_and(|st| {
                matches!(
                    st.state,
                    SetupState::Installing | SetupState::Failed | SetupState::Unsupported
                )
            });
        if uses_managed_searxng {
            notices.push(
                "Web search uses the installed private search component (SearXNG), set up on this computer from its upstream sources. It runs on this computer only.".to_string(),
            );
        } else if setting_up {
            if let Some(st) = &setup {
                notices.push(match st.state {
                    SetupState::Installing => "Web search is being set up: Core is installing a private search program (SearXNG) on this computer from its upstream sources. This takes about a minute.".to_string(),
                    _ => st.detail.clone(),
                });
            }
        } else if !searxng_found {
            notices.push(
                "Web search is on, but no SearXNG program was found at the configured path, so web_search will say it is not installed. Reading a known URL still works.".to_string(),
            );
        }
        notices.push(
            "SearXNG runs on this machine and forwards each query to the search engines it is configured for.".to_string(),
        );
        if s.reader == ReaderChoice::Jina {
            notices.push(
                "Pages are read by the Jina Reader, a third-party service: every URL Hermes reads is sent to r.jina.ai.".to_string(),
            );
        }
    }
    let jev_key_file_found = file_exists(&s.jev_key_file);
    if s.jev_enabled {
        if jev_key_file_found {
            notices.push(format!(
                "Fast decisions for {} origin(s){} are sent to TypeSafe (Jev), a third-party service, with the page snapshot. Never for a site with a session cookie or in attach mode.",
                s.jev_origins.len(),
                if s.jev_non_web { " and for non-web choices" } else { "" }
            ));
        } else {
            notices.push(
                "Jev (TypeSafe) is on, but no key file was found, so it stays off and every decision stays local.".to_string(),
            );
        }
    }
    HermesWebStatus {
        managed_chromium: managed_chromium.map(|p| p.to_string_lossy().into_owned()),
        searxng_found,
        jina_key_file_found: file_exists(&s.jina_key_file),
        jev_key_file_found,
        notices,
        applies_on_restart: true,
        load_error,
        searxng_setup: setup,
        search_unavailable: None,
        settings: s,
    }
}

/// An env source over a settings getter, with no managed Chromium (tests use a closure).
#[cfg(test)]
pub fn env_source_from(
    get: impl Fn() -> HermesWebSettings + Send + Sync + 'static,
    hermes_dir: PathBuf,
) -> EnvSource {
    Arc::new(move || sidecar_env(&get(), &hermes_dir))
}

/// The production env source: the stored settings at each start (a corrupt file = defaults),
/// and the managed Chromium and SearXNG as installed in `components_root` at that moment.
pub fn file_env_source(hermes_dir: PathBuf, components_root: Option<PathBuf>) -> EnvSource {
    Arc::new(move || {
        let s = load(&hermes_dir).unwrap_or_default();
        let signed = components_root
            .as_deref()
            .and_then(crate::components::managed_searxng);
        let s = for_start(
            s,
            signed.as_deref(),
            citrate_components::platform::Platform::current(),
        );
        let managed = match (&components_root, s.browser_enabled) {
            (Some(root), true) => crate::components::managed_browser_now(root),
            _ => None,
        };
        let (searxng, setup) = match (&components_root, s.search_enabled, &s.searxng_path) {
            (Some(root), true, None) => searxng_for_start(root),
            (Some(root), true, Some(_)) => (crate::components::managed_searxng(root), None),
            _ => (None, None),
        };
        sidecar_env_full(
            &s,
            &hermes_dir,
            managed.as_ref().map(|m| m.exe.as_path()),
            managed.as_ref().map(|m| m.may_open_web).unwrap_or(true),
            searxng.as_deref(),
            setup.as_deref(),
        )
    })
}

/// 0.6.4: the SearXNG for a Hermes start when the member named none: the signed component if
/// installed, else the one Core installs on this computer. Not installed yet: Hermes gets the path
/// it will have and the setup status file, and setup starts in the background now.
fn searxng_for_start(root: &Path) -> (Option<PathBuf>, Option<PathBuf>) {
    if let Some(p) = crate::components::managed_searxng(root) {
        return (Some(p), None);
    }
    use crate::searxng_setup::Program;
    match crate::searxng_setup::program(root, citrate_components::platform::Platform::current()) {
        Program::Ready(p) => {
            // A newer pin than the installed one installs beside it; this one serves meanwhile.
            crate::searxng_setup::ensure_started(root);
            (Some(p), None)
        }
        Program::Pending { expected, status } => {
            crate::searxng_setup::ensure_started(root);
            (Some(expected), Some(status))
        }
        Program::Unavailable(_) => {
            // Writes the "unsupported" status, so Hermes can say why.
            crate::searxng_setup::ensure_started(root);
            let status = crate::searxng_setup::local_dir(root)
                .join(citrate_components::searxng_local::STATUS_FILE);
            (None, Some(status))
        }
    }
}

/// The managed Chromium (with its open-web rule), the SearXNG installed now (the signed component,
/// else the one Core installed on this computer; `None` each when not installed) and the
/// on-device setup's last status.
type ManagedNow = (
    Option<crate::components::ManagedBrowser>,
    Option<PathBuf>,
    Option<citrate_components::searxng_local::SetupStatus>,
);

fn managed_now(app: &tauri::AppHandle) -> ManagedNow {
    match crate::components::components_root(app) {
        Ok(r) => {
            let signed = crate::components::managed_searxng(&r);
            let on_device = match crate::searxng_setup::program(
                &r,
                citrate_components::platform::Platform::current(),
            ) {
                crate::searxng_setup::Program::Ready(p) => Some(p),
                _ => None,
            };
            let setup = if signed.is_none() {
                crate::searxng_setup::status(&r)
            } else {
                None
            };
            (
                crate::components::managed_browser_now(&r),
                signed.or(on_device),
                setup,
            )
        }
        Err(_) => (None, None, None),
    }
}

/// Lead decision 3, applied to what Settings and the Controls row show on this computer.
fn hidden_where_needed(st: HermesWebStatus, installed_searxng: Option<&Path>) -> HermesWebStatus {
    match search_hidden(
        &st.settings,
        installed_searxng,
        citrate_components::platform::Platform::current(),
    ) {
        Some(why) => with_search_unavailable(st, why),
        None => st,
    }
}

fn hermes_dir<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<PathBuf, String> {
    use tauri::Manager;
    app.path()
        .app_local_data_dir()
        .map(|d| d.join("hermes"))
        .map_err(|e| e.to_string())
}

/// **hermes_web_settings_get**: the member's web opt-ins and what they mean.
#[tauri::command]
pub async fn hermes_web_settings_get(app: tauri::AppHandle) -> Result<HermesWebStatus, String> {
    crate::blocking::off_main(move || {
        let dir = hermes_dir(&app)?;
        let (managed, searxng, setup) = managed_now(&app);
        let exe = managed.as_ref().map(|m| m.exe.as_path());
        let open = managed.as_ref().map(|m| m.may_open_web).unwrap_or(true);
        let x = searxng.as_deref();
        let st = match load(&dir) {
            Ok(s) => status_full(s, None, exe, open, x, setup),
            Err(e) => status_full(HermesWebSettings::default(), Some(e), exe, open, x, setup),
        };
        Ok(hidden_where_needed(st, x))
    })
    .await
}

/// **hermes_web_settings_set**: validate and store the member's web opt-ins. They apply the next
/// time Hermes starts.
#[tauri::command]
pub async fn hermes_web_settings_set(
    app: tauri::AppHandle,
    settings: HermesWebSettings,
) -> Result<HermesWebStatus, String> {
    crate::blocking::off_main(move || {
        let dir = hermes_dir(&app)?;
        let s = validate(settings)?;
        save(&dir, &s)?;
        // 0.6.4: turning web search on (with no SearXNG of the member's own) starts the on-device
        // setup now, so it is usually ready before Hermes next starts.
        let platform = citrate_components::platform::Platform::current();
        if s.search_enabled
            && s.searxng_path.is_none()
            && crate::searxng_setup::on_device_available(platform)
        {
            if let Ok(root) = crate::components::components_root(&app) {
                if crate::components::managed_searxng(&root).is_none() {
                    crate::searxng_setup::ensure_started(&root);
                }
            }
        }
        let (managed, searxng, setup) = managed_now(&app);
        let st = status_full(
            s,
            None,
            managed.as_ref().map(|m| m.exe.as_path()),
            managed.as_ref().map(|m| m.may_open_web).unwrap_or(true),
            searxng.as_deref(),
            setup,
        );
        Ok(hidden_where_needed(st, searxng.as_deref()))
    })
    .await
}

#[cfg(test)]
mod tests {
    include!("hermes_web_tests.rs");
}
