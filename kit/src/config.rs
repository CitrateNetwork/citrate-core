//! citrate-core — config domain (CORE-A1 · A1.4).
//!
//! The ONE genuinely-live bridge domain in A1: app config persisted to a real
//! on-disk Tauri store (`config.json` in the app data dir), plus an OS-keyring
//! status probe. Every later bridge domain copies this exact round-trip shape.
//!
//! Rule 1: no fabricated data. `config_read` returns real persisted values (or
//! documented defaults on first run); `config_keyring_status` reports the true
//! platform result of a keyring probe.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_store::StoreExt;

/// Persisted app config. Field names mirror the TS `AppConfig` and the
/// AppState fields the Settings surface reads/writes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AppConfig {
    pub net: String,
    pub rpc: String,
    #[serde(rename = "dataDir")]
    pub data_dir: String,
    #[serde(rename = "cpuCap")]
    pub cpu_cap: u32,
    pub autolock: u32,
    pub channel: String,
    pub telemetry: bool,
    // There is no signature-policy field (CLAUDE.md Rule 3: every signature goes through the
    // ceremony; the one exception is a budgeted web sign-in). A config.json written by 0.5.1 or
    // earlier may still hold `sigPolicy`: serde ignores the unknown key on read, and the next
    // write drops it.
    /// CORE-D3.C — the core-membership base URL. The S3 onboarding checkout
    /// opens `{core_membership_url}/checkout` in an in-app popup (the money +
    /// entitlement grant happen server-side). Overridable to a preview/prod
    /// domain. `#[serde(default)]` so a config.json persisted BEFORE this field
    /// existed still deserializes (it takes the prod default) — otherwise a
    /// pre-D3.C on-disk store would fail `config_read`.
    ///
    /// A stored value is read through the host pin ([`pinned_membership_url`]): one outside
    /// [`CORE_MEMBERSHIP_HOSTS`] reads back as the default.
    #[serde(
        rename = "coreMembershipUrl",
        default = "default_core_membership_url",
        deserialize_with = "pinned_membership_url"
    )]
    pub core_membership_url: String,
}

/// Deserialize a stored membership URL through the host pin: a value that fails
/// [`is_valid_core_membership_url`] reads back as the default.
fn pinned_membership_url<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let v = String::deserialize(d)?;
    Ok(if is_valid_core_membership_url(&v) {
        v
    } else {
        default_core_membership_url()
    })
}

/// The prod core-membership base URL default (also the serde backfill for a
/// pre-D3.C persisted config.json that lacks the field).
fn default_core_membership_url() -> String {
    // Canonical host: the OIDC redirect_uri + session + Stripe URLs all live on
    // membership.citrate.ai. Opening the checkout there directly (not the raw vercel
    // alias) keeps the app→browser handoff on ONE origin.
    "https://membership.citrate.ai".into()
}

/// CORE-B-004 — validate a `coreMembershipUrl` before it is persisted and, later,
/// loaded into an app-branded in-app checkout window titled "Citrate Membership".
///
/// The value drives the money step of the onboarding path (the popup where the
/// member enters card details), so an unvalidated field let the renderer (or any
/// same-user process writing `config.json`) point that window at attacker content
/// PERSISTENTLY. We require:
///   * the `https` scheme (never `http`/`file`/`javascript:` — mirrors
///     `shell::open_external` and `ai::validate_https_base_url`), and
///   * a host in [`CORE_MEMBERSHIP_HOSTS`], compared exactly. A `core-membership-*` pattern
///     would also match hosts anyone can register on Vercel (a project named
///     `core-membership-…` gets `<name>.vercel.app`), so previews are pinned by name too.
///
/// Any other value is rejected so `apply` keeps the previous (trusted) value
/// rather than persisting a hostile one. The OIDC authority uses the same
/// pin-don't-trust discipline (`oidc::AuthorityConfig::production`).
/// The membership hosts the app may open: production (the custom domain and the project's own
/// Vercel domain) and the preview alias of the project's `main` branch.
pub(crate) const CORE_MEMBERSHIP_HOSTS: &[&str] = &[
    "membership.citrate.ai",
    "core-membership.vercel.app",
    "core-membership-git-main-saulbuilds-projects.vercel.app",
];

pub(crate) fn is_valid_core_membership_url(candidate: &str) -> bool {
    let Ok(parsed) = url::Url::parse(candidate) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    match parsed.host_str() {
        Some(host) => CORE_MEMBERSHIP_HOSTS.contains(&host),
        None => false,
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        AppConfig {
            net: "testnet".into(),
            rpc: "local".into(),
            data_dir: "~/.citrate/core".into(),
            cpu_cap: 50,
            autolock: 30,
            channel: "stable".into(),
            telemetry: false,
            core_membership_url: default_core_membership_url(),
        }
    }
}

/// A sparse patch — only the fields the caller is changing. Matches
/// `Partial<AppConfig>` on the TS side.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AppConfigPatch {
    pub net: Option<String>,
    pub rpc: Option<String>,
    #[serde(rename = "dataDir")]
    pub data_dir: Option<String>,
    #[serde(rename = "cpuCap")]
    pub cpu_cap: Option<u32>,
    pub autolock: Option<u32>,
    pub channel: Option<String>,
    pub telemetry: Option<bool>,
    #[serde(rename = "coreMembershipUrl")]
    pub core_membership_url: Option<String>,
}

impl AppConfig {
    /// Apply a sparse patch, returning the merged config.
    pub fn apply(mut self, p: AppConfigPatch) -> Self {
        if let Some(v) = p.net {
            self.net = v;
        }
        if let Some(v) = p.rpc {
            self.rpc = v;
        }
        if let Some(v) = p.data_dir {
            self.data_dir = v;
        }
        if let Some(v) = p.cpu_cap {
            self.cpu_cap = v;
        }
        if let Some(v) = p.autolock {
            self.autolock = v;
        }
        if let Some(v) = p.channel {
            self.channel = v;
        }
        if let Some(v) = p.telemetry {
            self.telemetry = v;
        }
        if let Some(v) = p.core_membership_url {
            // CORE-B-004: only accept an https URL on the core-membership allowlist.
            // A rejected value leaves the previous (trusted) URL in place rather
            // than persisting attacker-controlled checkout content.
            if is_valid_core_membership_url(&v) {
                self.core_membership_url = v;
            }
        }
        self
    }

    /// CORE-D3.C — the full S3 checkout URL (`{core_membership_url}/checkout`)
    /// the popup navigates to. Trims a trailing slash on the base so we never
    /// emit a doubled `//checkout`.
    pub fn checkout_url(&self) -> String {
        format!("{}/checkout", self.membership_base())
    }

    /// The enterprise-lead capture endpoint (`{core_membership_url}/api/enterprise/lead`) — where the
    /// step-3 "Enterprise · Contact us" form POSTs a qualified sales lead. Same base as checkout.
    pub fn enterprise_lead_url(&self) -> String {
        format!("{}/api/enterprise/lead", self.membership_base())
    }

    /// C1-P — the public membership price route (`{core_membership_url}/api/membership/price`) the
    /// app reads the membership price from. Same pinned base as checkout.
    pub fn membership_price_url(&self) -> String {
        format!("{}/api/membership/price", self.membership_base())
    }

    /// core-membership's public health route (`{core_membership_url}/api/health`), which reports
    /// the grant signer's readiness (core-membership#86). Same pinned base as checkout.
    pub fn membership_health_url(&self) -> String {
        format!("{}/api/health", self.membership_base())
    }

    /// CORE-ONBOARD-064: the pinned membership base (`https://<pinned host>`), for the order read
    /// (`oidc::AuthManager::get_membership_order`, which pins it again). Same base as checkout.
    pub fn membership_origin(&self) -> String {
        self.membership_base()
    }

    /// The membership base every membership URL is built from (trailing slash trimmed). It is
    /// pinned again here, so a value that reached the struct any other way is never used.
    fn membership_base(&self) -> String {
        if is_valid_core_membership_url(&self.core_membership_url) {
            self.core_membership_url.trim_end_matches('/').to_string()
        } else {
            default_core_membership_url()
        }
    }
}

/// Store file name inside the app data dir. This is the real on-disk file the
/// round-trip proof reads back after restart.
const STORE_FILE: &str = "config.json";
const CONFIG_KEY: &str = "app";

/// Load the persisted config from the on-disk store, or defaults on first run.
fn load_config<R: Runtime>(app: &AppHandle<R>) -> Result<AppConfig, String> {
    let store = app.store(STORE_FILE).map_err(|e| e.to_string())?;
    match store.get(CONFIG_KEY) {
        Some(v) => serde_json::from_value(v).map_err(|e| e.to_string()),
        None => Ok(AppConfig::default()),
    }
}

/// Persist the config to the on-disk store (flushed immediately).
fn save_config<R: Runtime>(app: &AppHandle<R>, cfg: &AppConfig) -> Result<(), String> {
    let store = app.store(STORE_FILE).map_err(|e| e.to_string())?;
    let val = serde_json::to_value(cfg).map_err(|e| e.to_string())?;
    store.set(CONFIG_KEY, val);
    store.save().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn config_read<R: Runtime>(app_h: tauri::AppHandle<R>) -> Result<AppConfig, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || config_read_sync(app_h.clone())).await
}

/// Blocking body of [`config_read`]; reached only through [`crate::blocking::off_main`].
pub fn config_read_sync<R: Runtime>(app: AppHandle<R>) -> Result<AppConfig, String> {
    load_config(&app)
}

#[tauri::command]
pub async fn config_write<R: Runtime>(
    app_h: tauri::AppHandle<R>,
    patch: AppConfigPatch,
) -> Result<AppConfig, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || config_write_sync(app_h.clone(), patch)).await
}

/// Blocking body of [`config_write`]; reached only through [`crate::blocking::off_main`].
pub fn config_write_sync<R: Runtime>(
    app: AppHandle<R>,
    patch: AppConfigPatch,
) -> Result<AppConfig, String> {
    let autolock_changed = patch.autolock.is_some();
    let merged = load_config(&app)?.apply(patch);
    save_config(&app, &merged)?;
    // Settings that apply at once, with no restart: the open vault's auto-lock window.
    let custody = app.try_state::<crate::custody::CustodyState>();
    apply_live_settings(
        autolock_changed,
        &merged,
        custody.as_ref().map(|s| &s.inner().0),
    );
    Ok(merged)
}

/// Apply the saved settings that take effect live. The auto-lock window of the running vault
/// follows `config.autolock` as soon as it is saved (the vault reads the window at each
/// unlocked check, so a shorter window can lock a session that is already past it).
pub fn apply_live_settings(
    autolock_changed: bool,
    cfg: &AppConfig,
    vault: Option<&crate::custody::CustodyVault>,
) {
    if autolock_changed {
        if let Some(v) = vault {
            v.set_autolock_mins(cfg.autolock);
        }
    }
}

/// OS-keyring availability. Probes the real platform keyring with a benign
/// read of a well-known probe entry. "available" means the keyring backend is
/// reachable; "unavailable" means it is not (e.g. no secret service on a
/// headless Linux box). Never fabricated.
#[tauri::command]
pub async fn config_keyring_status() -> std::result::Result<String, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || Ok(config_keyring_status_sync())).await
}

/// Blocking body of [`config_keyring_status`]; reached only through [`crate::blocking::off_main`].
pub fn config_keyring_status_sync() -> String {
    match keyring::Entry::new(crate::flavor::KEYRING_SERVICE, "keyring-probe") {
        Ok(entry) => match entry.get_password() {
            // Reachable and either has or lacks the probe entry — both mean the
            // backend is available.
            Ok(_) => "available".into(),
            Err(keyring::Error::NoEntry) => "available".into(),
            // Any other error means the backend could not be reached.
            Err(_) => "unavailable".into(),
        },
        Err(_) => "unavailable".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Defaults must match the TS `DEFAULT_APP_CONFIG` contract exactly.
    #[test]
    fn default_config_matches_contract() {
        let d = AppConfig::default();
        assert_eq!(d.net, "testnet");
        assert_eq!(d.rpc, "local");
        assert_eq!(d.data_dir, "~/.citrate/core");
        assert_eq!(d.cpu_cap, 50);
        assert_eq!(d.autolock, 30);
        assert_eq!(d.channel, "stable");
        assert!(!d.telemetry);
        // CORE-D3.C — the core-membership base URL default (prod). PHONEPAY moved this to the
        // canonical host membership.citrate.ai (not the raw vercel domain).
        assert_eq!(d.core_membership_url, "https://membership.citrate.ai");
    }

    /// CORE-D3.C — the checkout URL is `{coreMembershipUrl}/checkout`, and an
    /// override base (e.g. a preview domain, trailing slash tolerated) is
    /// honored without doubling the slash.
    #[test]
    fn checkout_url_derives_from_base_and_is_overridable() {
        assert_eq!(
            AppConfig::default().checkout_url(),
            "https://membership.citrate.ai/checkout"
        );
        let preview = AppConfig::default().apply(AppConfigPatch {
            core_membership_url: Some(
                "https://core-membership-git-main-saulbuilds-projects.vercel.app/".into(),
            ),
            ..Default::default()
        });
        // Trailing slash on the base does not produce a doubled `//checkout`.
        assert_eq!(
            preview.checkout_url(),
            "https://core-membership-git-main-saulbuilds-projects.vercel.app/checkout"
        );
    }

    /// CORE-D3.C — a config.json persisted BEFORE this field existed (no
    /// `coreMembershipUrl` key) must still deserialize, backfilling the prod
    /// default. Otherwise `config_read` would fail on an existing user's store.
    #[test]
    fn pre_d3c_config_backfills_core_membership_url() {
        let legacy = serde_json::json!({
            "net": "testnet",
            "rpc": "local",
            "dataDir": "~/.citrate/core",
            "cpuCap": 50,
            "autolock": 30,
            "channel": "stable",
            "telemetry": false,
            "sigPolicy": "hitl"
        });
        let cfg: AppConfig = serde_json::from_value(legacy).unwrap();
        assert_eq!(cfg.core_membership_url, "https://membership.citrate.ai");
    }

    /// A sparse patch merges over defaults — the round-trip merge logic the
    /// `config_write` command relies on (A1.4). Proven without a live app
    /// handle so it runs headless.
    #[test]
    fn patch_merges_over_defaults() {
        let patch = AppConfigPatch {
            net: Some("local".into()),
            telemetry: Some(true),
            autolock: Some(15),
            ..Default::default()
        };
        let merged = AppConfig::default().apply(patch);
        assert_eq!(merged.net, "local");
        assert!(merged.telemetry);
        assert_eq!(merged.autolock, 15);
        // untouched fields keep their defaults
        assert_eq!(merged.rpc, "local");
        assert_eq!(merged.channel, "stable");
    }

    /// The config JSON must (de)serialize with the camelCase keys the TS bridge
    /// sends/expects — this is the wire contract across the invoke boundary.
    #[test]
    fn config_serde_uses_camelcase_wire_keys() {
        let cfg = AppConfig::default();
        let json = serde_json::to_value(&cfg).unwrap();
        assert!(json.get("dataDir").is_some());
        assert!(json.get("cpuCap").is_some());
        assert!(json.get("coreMembershipUrl").is_some());
        // round-trips back to an equal value
        let back: AppConfig = serde_json::from_value(json).unwrap();
        assert_eq!(back, cfg);
    }

    /// CORE-B-004 tripwire: a hostile `coreMembershipUrl` patch (non-https scheme,
    /// or an off-allowlist host) must be REJECTED — `apply` keeps the previous
    /// trusted value rather than persisting attacker checkout content. Before the
    /// fix, `apply` assigned the field unchecked and these would all take effect.
    #[test]
    fn hostile_core_membership_url_is_rejected_and_previous_kept() {
        let base = AppConfig::default();
        let prev = base.core_membership_url.clone();
        for hostile in [
            "http://core-membership.vercel.app", // cleartext
            "https://core-membershlp.example",   // look-alike host
            "https://evil.example/checkout",     // arbitrary host
            "file:///etc/passwd",                // file scheme
            "javascript:alert(1)",               // js scheme
            "https://attacker.core-membership.vercel.app.evil.com", // suffix trick
            "not a url",
        ] {
            let merged = base.clone().apply(AppConfigPatch {
                core_membership_url: Some(hostile.to_string()),
                ..Default::default()
            });
            assert_eq!(
                merged.core_membership_url, prev,
                "hostile url {hostile:?} must be rejected, previous value kept"
            );
        }
    }

    /// Only the exact membership hosts are accepted. A host anyone can register on Vercel by naming
    /// a project `core-membership-…` (a per-deployment URL, another team's branch alias, a look-alike
    /// with our team slug in the name) is refused, and the previous value kept.
    #[test]
    fn registrable_vercel_hosts_are_rejected() {
        let prev = AppConfig::default().core_membership_url;
        for hostile in [
            "https://core-membership-preview.vercel.app",
            "https://core-membership-evil.vercel.app",
            "https://core-membership-git-main-citrate.vercel.app",
            "https://core-membership-git-main-attacker.vercel.app",
            "https://core-membership-x-saulbuilds-projects.vercel.app",
            "https://core-membership-6afvzy0qh-saulbuilds-projects.vercel.app",
            "https://core-membership.vercel.app.evil.com",
            "https://membership.citrate.ai.evil.com",
            "https://evil-membership.citrate.ai",
        ] {
            let merged = AppConfig::default().apply(AppConfigPatch {
                core_membership_url: Some(hostile.to_string()),
                ..Default::default()
            });
            assert_eq!(
                merged.core_membership_url, prev,
                "{hostile:?} must be rejected"
            );
        }
    }

    /// CORE-B-004: legitimate prod + Vercel preview hosts are still accepted, and
    /// the derived checkout URL always starts with `https://`.
    #[test]
    fn allowlisted_core_membership_urls_are_accepted_and_checkout_is_https() {
        for ok in [
            "https://membership.citrate.ai",
            "https://core-membership.vercel.app",
            "https://core-membership-git-main-saulbuilds-projects.vercel.app",
        ] {
            let merged = AppConfig::default().apply(AppConfigPatch {
                core_membership_url: Some(ok.to_string()),
                ..Default::default()
            });
            assert_eq!(
                merged.core_membership_url, ok,
                "allowlisted url {ok:?} accepted"
            );
            assert!(
                merged.checkout_url().starts_with("https://"),
                "checkout url must always be https"
            );
        }
    }

    /// A membership URL already in config.json (stored by an earlier build, or edited on disk) goes
    /// through the same host pin when it is loaded and when it is used: an unpinned host reads back
    /// as the default, and no membership URL is ever built from it.
    #[test]
    fn a_stored_unpinned_membership_url_is_never_used() {
        let stored = serde_json::json!({
            "net": "testnet",
            "rpc": "local",
            "dataDir": "~/.citrate/core",
            "cpuCap": 50,
            "autolock": 30,
            "channel": "stable",
            "telemetry": false,
            "coreMembershipUrl": "https://core-membership-evil.vercel.app"
        });
        let cfg: AppConfig = serde_json::from_value(stored).unwrap();
        assert_eq!(
            cfg.core_membership_url, "https://membership.citrate.ai",
            "loaded value"
        );
        assert_eq!(cfg.checkout_url(), "https://membership.citrate.ai/checkout");
        assert_eq!(
            cfg.enterprise_lead_url(),
            "https://membership.citrate.ai/api/enterprise/lead"
        );
        // A value set in code without `apply` is pinned at use too.
        let direct = AppConfig {
            core_membership_url: "http://core-membership.vercel.app".into(),
            ..AppConfig::default()
        };
        assert_eq!(
            direct.checkout_url(),
            "https://membership.citrate.ai/checkout"
        );
        assert_eq!(
            direct.enterprise_lead_url(),
            "https://membership.citrate.ai/api/enterprise/lead"
        );
        assert_eq!(
            direct.membership_price_url(),
            "https://membership.citrate.ai/api/membership/price"
        );
        assert_eq!(
            direct.membership_health_url(),
            "https://membership.citrate.ai/api/health"
        );
        // A pinned stored value is kept.
        let mut stored_ok = serde_json::to_value(AppConfig::default()).unwrap();
        stored_ok["coreMembershipUrl"] = "https://core-membership.vercel.app/".into();
        let ok: AppConfig = serde_json::from_value(stored_ok).unwrap();
        assert_eq!(
            ok.checkout_url(),
            "https://core-membership.vercel.app/checkout"
        );
    }

    /// Tripwire: every membership URL is built through `membership_base` (which pins the host), and
    /// no code outside `config.rs` reads the stored field directly.
    #[test]
    fn every_membership_url_goes_through_the_host_pin() {
        let src = include_str!("config.rs");
        let prod = &src[..src.find("#[cfg(test)]").expect("tests")];
        // Outside `apply` (which writes a value it has pinned) and `membership_base` (which pins it
        // again), nothing reads the stored field.
        let body_of = |sig: &str| {
            let at = prod.find(sig).expect(sig);
            let rest = &prod[at..];
            at..at + rest.find("\n    }\n").expect("end")
        };
        let allowed = [body_of("pub fn apply("), body_of("fn membership_base(")];
        let mut at = 0;
        while let Some(i) = prod[at..].find("self.core_membership_url") {
            let pos = at + i;
            assert!(
                allowed.iter().any(|r| r.contains(&pos)),
                "the stored membership URL is read outside apply/membership_base at byte {pos}"
            );
            at = pos + 1;
        }
        let base = &prod[prod.find("fn membership_base(").expect("membership_base")..];
        let base = &base[..base.find("\n    }\n").expect("end")];
        assert!(
            base.contains("is_valid_core_membership_url("),
            "the base must pin the host"
        );
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        for dir in [manifest.join("src"), manifest.join("../src-tauri/src")] {
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                let p = e.path();
                let name = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                if !name.ends_with(".rs") || name.ends_with("_tests.rs") || name == "config.rs" {
                    continue;
                }
                let text = std::fs::read_to_string(&p).unwrap_or_default();
                let prod = text.split("#[cfg(test)]").next().unwrap_or("");
                assert!(
                    !prod.contains(".core_membership_url"),
                    "{name} reads the stored membership URL directly; use checkout_url / enterprise_lead_url"
                );
            }
        }
    }

    /// Rule 3: every signature goes through the ceremony; the one exception is a budgeted web
    /// sign-in (`request_siwe_budgeted`). There is no signature-policy setting, so a value an older
    /// build stored in config.json (`"sigPolicy": "allow"`, or anything else) is dropped on read
    /// and never written back, and a patch that carries one changes nothing.
    #[test]
    fn stored_signature_policy_is_dropped_and_never_written_back() {
        for v in [
            serde_json::json!("allow"),
            serde_json::json!("hitl"),
            serde_json::json!("ALLOW"),
            serde_json::json!(""),
            serde_json::json!(true),
            serde_json::json!({"allow": ["*"]}),
        ] {
            let legacy = serde_json::json!({
                "net": "testnet",
                "rpc": "local",
                "dataDir": "~/.citrate/core",
                "cpuCap": 50,
                "autolock": 15,
                "channel": "stable",
                "telemetry": false,
                "sigPolicy": v,
                "coreMembershipUrl": "https://membership.citrate.ai"
            });
            let cfg: AppConfig = serde_json::from_value(legacy).unwrap_or_else(|e| {
                panic!("a stored sigPolicy {v} must not break config_read: {e}")
            });
            // The rest of the stored config still loads.
            assert_eq!(cfg.autolock, 15);
            let out = serde_json::to_value(&cfg).unwrap_or_else(|e| panic!("serialize: {e}"));
            assert!(
                out.get("sigPolicy").is_none(),
                "a stored sigPolicy {v} must not be written back: {out}"
            );
        }
        let patch: AppConfigPatch =
            serde_json::from_value(serde_json::json!({ "sigPolicy": "allow" }))
                .unwrap_or_else(|e| panic!("a patch with sigPolicy must still parse: {e}"));
        let merged = AppConfig::default().apply(patch);
        let out = serde_json::to_value(&merged).unwrap_or_else(|e| panic!("serialize: {e}"));
        assert!(
            out.get("sigPolicy").is_none(),
            "a sigPolicy patch must change nothing: {out}"
        );
    }
}
