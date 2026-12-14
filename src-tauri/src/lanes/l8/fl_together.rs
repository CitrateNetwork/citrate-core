//! Train together: the rounds a member can join, read from the network's coordinator (L8-WP03b,
//! AR-E11.1/11.2). The public Citrate round is listed first.
//!
//! **Data sources** (Rule 7), in order:
//!
//! 1. the active network profile's `flCoordinator` (`network_profile::active_fl_coordinator`:
//!    URL, operator name, operator address) and its chain id (`network_profile::active_ready`);
//! 2. the coordinator's `GET /v1/rounds` over HTTPS, no redirects, capped at
//!    [`fl_catalog::MAX_CATALOGUE_BYTES`] + 1 bytes (so an oversized body is refused by size);
//! 3. [`fl_catalog::verify_catalogue`]: signed by that operator address, for that chain, fresh,
//!    and not older than the newest list this computer already accepted for the network;
//! 4. the replay floor, `<app data>/fl-together/catalogue-floor.json` (per profile id, only
//!    rises, owner-only).
//!
//! Only the profile's coordinator is read here: a coordinator URL the member typed (Settings,
//! `fl_rounds`) has no published operator key, so its list cannot be checked and is never shown
//! as a Train together round.
//!
//! **States** ([`TogetherRounds`]): the network publishes no coordinator yet (with the profile's
//! reason), the network is not ready, the coordinator is unreachable, its list is not trusted
//! (with the verifier's words), or the listed rounds. Listed rounds are open rounds first (the
//! public Citrate round is one), then cooperative, then group rounds, each by opening time.
//! Group rounds need the member's comms groups, which arrive through L4's seam with L8-WP13;
//! until then none is shown.
//!
//! A round's `terms` stays `None` until the owner publishes the round's terms; payouts are a
//! separate answer (`fl_payouts_status`). Nothing here reads or writes a payout, a wallet or
//! a key.

use std::path::PathBuf;
use std::time::Duration;

use serde::Serialize;

use crate::lanes::l8::fl_catalog::{
    self, rounds_for_member, verify_catalogue, RoundCatalogEntry, RoundKind,
};

/// The network profile's coordinator.
pub type Coordinator = crate::network_profile::FlCoordinator;

const FETCH_TIMEOUT: Duration = Duration::from_secs(10);
const FLOOR_DIR: &str = "fl-together";
const FLOOR_FILE: &str = "catalogue-floor.json";

/// What Train together can list right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum TogetherRounds {
    #[serde(rename_all = "camelCase")]
    NotPublished { reason: String },
    #[serde(rename_all = "camelCase")]
    NetworkNotReady { reason: String },
    #[serde(rename_all = "camelCase")]
    Unreachable { operator: String, reason: String },
    #[serde(rename_all = "camelCase")]
    NotTrusted { operator: String, reason: String },
    #[serde(rename_all = "camelCase")]
    Listed {
        operator: String,
        coordinator_url: String,
        issued_at: u64,
        rounds: Vec<RoundCatalogEntry>,
    },
}

/// The one HTTP read. A trait so the decision logic is testable without a network.
pub trait CatalogueHttp {
    /// `GET {base}/v1/rounds`, the body of a 2xx reply.
    fn get_rounds(&self, base: &str) -> Result<Vec<u8>, String>;
}

/// Production client: blocking ureq, no redirects, a short timeout, a capped body.
pub struct UreqCatalogueHttp;

impl CatalogueHttp for UreqCatalogueHttp {
    fn get_rounds(&self, base: &str) -> Result<Vec<u8>, String> {
        let url = format!("{}/v1/rounds", base.trim_end_matches('/'));
        let mut resp = ureq::get(&url)
            .config()
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(FETCH_TIMEOUT))
            .build()
            .call()
            .map_err(|e| format!("could not reach the coordinator ({e})"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "the coordinator answered HTTP {}",
                resp.status().as_u16()
            ));
        }
        resp.body_mut()
            .with_config()
            .limit(fl_catalog::MAX_CATALOGUE_BYTES as u64 + 1)
            .read_to_vec()
            .map_err(|e| format!("could not read the coordinator's list ({e})"))
    }
}

fn kind_rank(k: RoundKind) -> u8 {
    match k {
        RoundKind::Open => 0,
        RoundKind::Cooperative => 1,
        RoundKind::Group => 2,
    }
}

/// The decision, from its inputs. `floor` is this network's replay floor; it rises to an
/// accepted list's `issuedAt` and never moves for a refused one.
pub fn read_rounds(
    http: &dyn CatalogueHttp,
    coordinator: Result<Coordinator, String>,
    chain_id: Result<u64, String>,
    floor: &mut u64,
    member_group_ids: &[String],
    now: u64,
) -> TogetherRounds {
    let c = match coordinator {
        Ok(c) => c,
        Err(reason) => return TogetherRounds::NotPublished { reason },
    };
    let chain_id = match chain_id {
        Ok(id) => id,
        Err(reason) => return TogetherRounds::NetworkNotReady { reason },
    };
    let body = match http.get_rounds(&c.url) {
        Ok(b) => b,
        Err(reason) => {
            return TogetherRounds::Unreachable {
                operator: c.operator,
                reason,
            }
        }
    };
    let cat = match verify_catalogue(
        &body,
        &c.operator_address,
        c.operator_mldsa_pub.as_deref(),
        chain_id,
        now,
        *floor,
    ) {
        Ok(cat) => cat,
        Err(e) => {
            return TogetherRounds::NotTrusted {
                operator: c.operator,
                reason: e.reason(),
            }
        }
    };
    *floor = (*floor).max(cat.issued_at);
    let mut rounds = rounds_for_member(&cat, member_group_ids, now);
    rounds.sort_by(|a, b| {
        (kind_rank(a.kind), a.opens_at, &a.round_id).cmp(&(
            kind_rank(b.kind),
            b.opens_at,
            &b.round_id,
        ))
    });
    TogetherRounds::Listed {
        operator: c.operator,
        coordinator_url: c.url,
        issued_at: cat.issued_at,
        rounds,
    }
}

/// The replay floor per network profile id: `{"<profile id>": issuedAt, ...}`.
pub struct FloorFile {
    path: PathBuf,
}

impl FloorFile {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    fn load(&self) -> std::collections::BTreeMap<String, u64> {
        std::fs::read(&self.path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// The floor for `profile`, 0 when none is saved or the file does not parse (the 1 h
    /// freshness window still bounds replay then).
    pub fn get(&self, profile: &str) -> u64 {
        self.load().get(profile).copied().unwrap_or(0)
    }

    /// Raise `profile`'s floor to `issued_at` (never lower it), written atomically, owner-only.
    pub fn raise(&self, profile: &str, issued_at: u64) -> Result<(), String> {
        let mut m = self.load();
        let e = m.entry(profile.to_string()).or_insert(0);
        if *e >= issued_at && self.path.exists() {
            return Ok(());
        }
        *e = (*e).max(issued_at);
        let dir = self
            .path
            .parent()
            .ok_or("the floor file has no folder")?
            .to_path_buf();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec(&m).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("json.tmp");
        {
            use std::io::Write;
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                o.mode(0o600);
            }
            let mut f = o.open(&tmp).map_err(|e| e.to_string())?;
            f.write_all(&bytes).map_err(|e| e.to_string())?;
            f.sync_all().map_err(|e| e.to_string())?;
        }
        std::fs::rename(&tmp, &self.path).map_err(|e| e.to_string())
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// **fl_together_rounds**: the rounds Train together lists, public round first, or why none.
/// Data source: the active profile's flCoordinator and chain id, the coordinator's signed
/// GET /v1/rounds (verified by fl_catalog), and the replay floor in
/// <app data>/fl-together/catalogue-floor.json.
#[tauri::command]
pub async fn fl_together_rounds(app: tauri::AppHandle) -> Result<TogetherRounds, String> {
    tauri::async_runtime::spawn_blocking(move || read_active(&app))
        .await
        .map_err(|_| "the round read stopped unexpectedly".to_string())?
}

/// The active network's verified round list, read now (blocking). Train together's plan and
/// apply (WP10b) read it the same way as the list the member sees.
pub(crate) fn read_active(app: &tauri::AppHandle) -> Result<TogetherRounds, String> {
    use tauri::Manager;
    let floor_path = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join(FLOOR_DIR)
        .join(FLOOR_FILE);
    {
        let profile = crate::network_profile::active_id()
            .map_err(|e| e.to_string())?
            .to_string();
        let floor_file = FloorFile::new(floor_path);
        let mut floor = floor_file.get(&profile);
        let before = floor;
        let r = read_rounds(
            &UreqCatalogueHttp,
            crate::network_profile::active_fl_coordinator(),
            crate::network_profile::active_ready()
                .map(|n| n.chain_id)
                .map_err(|e| e.to_string()),
            &mut floor,
            &[],
            now_secs(),
        );
        if floor > before {
            floor_file.raise(&profile, floor)?;
        }
        Ok(r)
    }
}

#[cfg(test)]
mod tests {
    include!("fl_together_tests.rs");
}
