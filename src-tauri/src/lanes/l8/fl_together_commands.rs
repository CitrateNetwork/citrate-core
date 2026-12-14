//! Train together's one-consent commands (L8-WP10b2b, AR-E11.1, D13).
//!
//! - **fl_together_plan** builds the card from the verified round list read now, the member's
//!   data choice and share. The plan stays in core (a short in-memory list); the webview gets the
//!   card's words and its `consentHash` and sends back only that hash.
//! - **fl_together_consent_apply** takes the approved hash, finds core's own plan, reads the round
//!   list again and writes the records all or none (`fl_together_consent::apply` over
//!   `fl_together_records::AppRecords`). Call it only from the core-rendered card's approve.
//! - **fl_together_withdraw** lowers authority, so it needs no card.
//!
//! Data sources: the active profile's coordinator (`fl_together::read_active`), and the stores in
//! `fl_together_records`. The device worker is not in this build (WP06), so a receipt never says
//! training is scheduled. Nothing here reads or writes a payout, a wallet or a key.

use std::collections::VecDeque;
use std::sync::Mutex;

use serde::Serialize;

use crate::lanes::l8::fl_together_consent::{
    apply, build_plan, withdraw, TogetherChoice, TogetherPlan, TogetherReceipt, Withdrawn,
};
use crate::lanes::l8::fl_together_records::AppRecords;

/// The most plans core keeps; older ones are dropped (each lives 15 minutes anyway).
pub const MAX_PLANS: usize = 16;
/// The signed device worker is not bundled in this build (L8-WP06/WP24).
pub const WORKER_INSTALLED: bool = false;

/// Core's plans, newest last.
#[derive(Default)]
pub struct Plans(Mutex<VecDeque<TogetherPlan>>);

impl Plans {
    pub fn remember(&self, p: TogetherPlan) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        g.retain(|q| q.consent_hash != p.consent_hash);
        g.push_back(p);
        while g.len() > MAX_PLANS {
            g.pop_front();
        }
    }

    /// The plan with this hash, taken out so one approval applies it at most once.
    pub fn take(&self, hash: &str) -> Option<TogetherPlan> {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let h = hash.trim();
        let i = g
            .iter()
            .position(|p| p.consent_hash.eq_ignore_ascii_case(h))?;
        g.remove(i)
    }
}

static PLANS: std::sync::LazyLock<Plans> = std::sync::LazyLock::new(Plans::default);

/// What withdraw returns to the webview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WithdrawReceipt {
    #[serde(flatten)]
    pub withdrawn: Withdrawn,
    pub notes: Vec<String>,
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Run `f` with the real records for this app.
fn with_records<T>(
    app: &tauri::AppHandle,
    f: impl FnOnce(&mut AppRecords<'_>) -> T,
) -> Result<T, String> {
    let fl = tauri::Manager::try_state::<crate::fl_rounds::FlRounds>(app)
        .ok_or_else(|| "internal: managed state unavailable".to_string())?;
    let keyring = crate::custody::OsKeyring::legacy();
    let mount = crate::fl_datasets::worker_mount_dir(app)?;
    let datasets =
        crate::fl_datasets::DatasetStore::new(crate::fl_datasets::datasets_dir(app)?, &keyring)
            .with_worker_mount(mount.clone());
    let work = crate::fl_work::WorkStore::new(crate::fl_work::work_dir(app)?, &keyring);
    let mut r = AppRecords::new(
        &fl,
        crate::fl_trajectories::hermes_dir(app)?,
        &datasets,
        &work,
        mount,
        now_secs().saturating_mul(1000),
    );
    Ok(f(&mut r))
}

/// **fl_together_plan**: the one card for `choice`. Writes nothing.
/// Data source: the verified round list read now from the active profile's coordinator
/// (`fl_together::read_active`); the plan is kept only in core's in-memory `PLANS`.
#[tauri::command]
pub async fn fl_together_plan(
    app: tauri::AppHandle,
    choice: TogetherChoice,
) -> Result<TogetherPlan, String> {
    crate::blocking::off_main(move || {
        let rounds = crate::lanes::l8::fl_together::read_active(&app)?;
        let plan = build_plan(&rounds, &choice, now_secs())?;
        PLANS.remember(plan.clone());
        Ok(plan)
    })
    .await
}

/// **fl_together_consent_apply**: write the approved card's records, all or none. Only the
/// core-rendered card's approve calls this, with the hash of the card it showed.
/// Data source: core's in-memory `PLANS` (the card's plan by hash), the verified round list read
/// again from the active profile's coordinator (`fl_together::read_active`), and the record stores
/// in `fl_together_records::AppRecords` (trajectory settings, sealed dataset consents,
/// `fl-work/terms.sealed`, `fl_consent.json`).
#[tauri::command]
pub async fn fl_together_consent_apply(
    app: tauri::AppHandle,
    consent_hash: String,
) -> Result<TogetherReceipt, String> {
    crate::blocking::off_main(move || {
        let plan = PLANS.take(&consent_hash).ok_or_else(|| {
            "no card with that hash on this device; review and approve the card again".to_string()
        })?;
        let fresh = crate::lanes::l8::fl_together::read_active(&app)?;
        let now = now_secs();
        with_records(&app, |r| {
            apply(&plan, &consent_hash, &fresh, r, WORKER_INSTALLED, now)
        })?
    })
    .await
}

/// **fl_together_withdraw**: stop taking part in a round. No card: it lowers authority.
/// Data source: the record stores in `fl_together_records::AppRecords` (`fl_consent.json`, the
/// sealed dataset consents and their exports, the worker mount, the recording flag file).
#[tauri::command]
pub async fn fl_together_withdraw(
    app: tauri::AppHandle,
    round_id: String,
) -> Result<WithdrawReceipt, String> {
    crate::blocking::off_main(move || {
        with_records(&app, |r| {
            let withdrawn = withdraw(&round_id, r);
            WithdrawReceipt {
                withdrawn,
                notes: std::mem::take(&mut r.notes),
            }
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    include!("fl_together_commands_tests.rs");
}
