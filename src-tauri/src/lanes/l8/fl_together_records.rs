//! The real records behind Train together's one consent (L8-WP10b2, AR-E11.1, D13).
//!
//! [`AppRecords`] implements `fl_together_consent::Records` over the stores the separate consents
//! already use, so a together join is listed and revocable through each one as before
//! (`fl_round_consent_revoke`, `trajectories_consent_revoke`, `fl_dataset_consent_withdraw`):
//!
//! | step | record | take-back |
//! |---|---|---|
//! | data consent, conversations | `trajectory-settings.json` switched on (`fl_trajectories`) | the previous settings put back |
//! | data consent, dataset | the dataset's sealed round consent (`fl_datasets`), with the card's words | that round consent withdrawn |
//! | share | `fl-work/terms.sealed` as the share's preset, keeping the member's floor and data classes; no floor when none was set (lead decision 2026-11-30: no money value is written) | the previous terms put back, or removed when there were none |
//! | round consent (D-29) | the round added to `fl_consent.json`, which the worker reads | the round taken out of that file |
//!
//! Withdraw: the round leaves `fl_consent.json` first, then every dataset consent for the round is
//! withdrawn (which deletes its export), and a conversation export in the worker mount is deleted
//! when no consented round is left. When a join turned the conversations switch on, that is
//! remembered in [`RECORDING_FLAG_FILE`] with the rounds it serves, and the Stop that leaves none
//! of them turns the switch back off, unless the member changed the switch since (SEC6-04). The
//! device worker supervisor is L8-WP06 and is not in this build, so no worker process runs that
//! could be stopped; `stop_worker` says so in its result.
//! Nothing here reads or writes a payout, a wallet or a key.

#![cfg_attr(not(test), allow(dead_code))]

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::fl_datasets::DatasetStore;
use crate::fl_rounds::FlRounds;
use crate::fl_trajectories::{self, TrajectorySettings};
use crate::fl_work::{WorkStore, WorkerTerms};
use crate::lanes::l8::fl_share::preset;
use crate::lanes::l8::fl_together_consent::{DataChoice, Records, Step, TogetherPlan};

/// What `stop_worker` reports while the worker supervisor (L8-WP06) is not in the build.
pub const NO_WORKER_RUNS: &str =
    "the training worker is not part of this build, so no worker was running for this round";

/// SEC6-04: the file, next to the conversations switch, that remembers a Train together join
/// turned recording on (and for which rounds), so Stop can turn it back off after a restart.
pub const RECORDING_FLAG_FILE: &str = "fl-together-recording.json";

/// What [`RECORDING_FLAG_FILE`] holds: when the join switched recording on (the switch's own
/// `changed_at_ms`, so a later change by the member is seen) and the joined rounds it serves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RecordingFlag {
    turned_on_at_ms: u64,
    rounds: Vec<String>,
}

fn read_flag(dir: &Path) -> Result<Option<RecordingFlag>, String> {
    match std::fs::read_to_string(dir.join(RECORDING_FLAG_FILE)) {
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|_| "the Train together recording note is not valid".to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("the Train together recording note could not be read".into()),
    }
}

/// Write the flag (atomically, owner-only), or remove it for `None`.
fn write_flag(dir: &Path, flag: Option<&RecordingFlag>) -> Result<(), String> {
    let path = dir.join(RECORDING_FLAG_FILE);
    let Some(flag) = flag else {
        return match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err("the Train together recording note could not be removed".into()),
        };
    };
    let failed = || "the Train together recording note could not be written".to_string();
    std::fs::create_dir_all(dir).map_err(|_| failed())?;
    let text = serde_json::to_string(flag).map_err(|_| failed())?;
    let tmp = dir.join(format!("{RECORDING_FLAG_FILE}.tmp"));
    std::fs::write(&tmp, text).map_err(|_| failed())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))
            .map_err(|_| failed())?;
    }
    std::fs::rename(&tmp, &path).map_err(|_| failed())
}

fn same_round(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// The stores one apply or withdraw changes, and what it needs to take its own writes back.
pub struct AppRecords<'a> {
    pub fl: &'a FlRounds,
    pub hermes_dir: PathBuf,
    pub datasets: &'a DatasetStore<'a>,
    pub work: &'a WorkStore<'a>,
    /// `<app data>/fl-worker/mount`.
    pub mount: PathBuf,
    pub now_ms: u64,
    prev_trajectories: Option<TrajectorySettings>,
    prev_terms: Option<Option<WorkerTerms>>,
    prev_flag: Option<Option<RecordingFlag>>,
    /// Notes for the receipt (e.g. that no worker ran to stop).
    pub notes: Vec<String>,
}

impl<'a> AppRecords<'a> {
    pub fn new(
        fl: &'a FlRounds,
        hermes_dir: PathBuf,
        datasets: &'a DatasetStore<'a>,
        work: &'a WorkStore<'a>,
        mount: PathBuf,
        now_ms: u64,
    ) -> Self {
        Self {
            fl,
            hermes_dir,
            datasets,
            work,
            mount,
            now_ms,
            prev_trajectories: None,
            prev_terms: None,
            prev_flag: None,
            notes: Vec::new(),
        }
    }

    /// The dataset consent's statement: what is read, in the card's words, and the hash of the
    /// whole card the member approved (the dataset store caps a statement at 512 characters, and
    /// the hash binds every word of the card).
    fn statement(plan: &TogetherPlan) -> String {
        let read = plan.words.get(1).map(String::as_str).unwrap_or_default();
        format!(
            "{read} Approved on the Train together card {}.",
            plan.consent_hash
        )
    }
}

impl AppRecords<'_> {
    /// SEC6-04: `round_id` no longer needs recording. When a join turned the switch on and no
    /// round it serves is still consented, turn it off, unless the member changed it since.
    fn release_recording(&self, round_id: &str, consented: &[String]) -> Result<(), String> {
        let Some(mut f) = read_flag(&self.hermes_dir)? else {
            return Ok(());
        };
        f.rounds
            .retain(|r| !same_round(r, round_id) && consented.iter().any(|c| same_round(c, r)));
        if !f.rounds.is_empty() {
            return write_flag(&self.hermes_dir, Some(&f));
        }
        let now = fl_trajectories::load(&self.hermes_dir)?;
        if now.enabled && now.changed_at_ms == Some(f.turned_on_at_ms) {
            let off = TrajectorySettings {
                enabled: false,
                changed_at_ms: Some(self.now_ms),
            };
            fl_trajectories::save(&self.hermes_dir, &off)
                .map_err(|e| format!("recording on conversations was not turned off: {e}"))?;
        }
        write_flag(&self.hermes_dir, None)
    }
}

impl Records for AppRecords<'_> {
    fn has_round_consent(&self, round_id: &str) -> Result<bool, String> {
        Ok(self
            .fl
            .consented_rounds()?
            .iter()
            .any(|r| r.trim().eq_ignore_ascii_case(round_id.trim())))
    }

    fn write(&mut self, step: Step, plan: &TogetherPlan) -> Result<(), String> {
        let rid = &plan.round.round_id;
        match (step, &plan.data) {
            (Step::DataConsent, DataChoice::Conversations { .. }) => {
                let prev = fl_trajectories::load(&self.hermes_dir)?;
                let flag = read_flag(&self.hermes_dir)?;
                if !prev.enabled {
                    let on = TrajectorySettings {
                        enabled: true,
                        changed_at_ms: Some(self.now_ms),
                    };
                    fl_trajectories::save(&self.hermes_dir, &on)?;
                    let mine = RecordingFlag {
                        turned_on_at_ms: self.now_ms,
                        rounds: vec![rid.trim().to_ascii_lowercase()],
                    };
                    if let Err(e) = write_flag(&self.hermes_dir, Some(&mine)) {
                        // Put the switch back; the apply then has nothing else of this step to undo.
                        let _ = fl_trajectories::save(&self.hermes_dir, &prev);
                        return Err(e);
                    }
                } else if let Some(f) = flag
                    .as_ref()
                    .filter(|f| prev.changed_at_ms == Some(f.turned_on_at_ms))
                {
                    // Recording is on because an earlier join turned it on: this round joins it.
                    let mut f = f.clone();
                    if !f.rounds.iter().any(|r| same_round(r, rid)) {
                        f.rounds.push(rid.trim().to_ascii_lowercase());
                    }
                    write_flag(&self.hermes_dir, Some(&f))?;
                }
                self.prev_flag = Some(flag);
                self.prev_trajectories = Some(prev);
                Ok(())
            }
            (Step::DataConsent, DataChoice::Dataset { dataset, .. }) => self
                .datasets
                .round_consent_grant(dataset, rid, &Self::statement(plan), self.now_ms)
                .map(|_| ()),
            (Step::Share, _) => {
                let prev = self.work.terms()?;
                let (floor, classes) = match &prev {
                    Some(t) => (t.floor_salt_per_unit.clone(), t.data_classes.clone()),
                    None => (None, Vec::new()),
                };
                self.work
                    .save_terms(preset(plan.share, floor.as_deref(), classes), self.now_ms)?;
                self.prev_terms = Some(prev);
                Ok(())
            }
            (Step::RoundConsent, _) => self.fl.grant_round_consent(rid),
        }
    }

    fn undo(&mut self, step: Step, plan: &TogetherPlan) -> Result<(), String> {
        let rid = &plan.round.round_id;
        match (step, &plan.data) {
            (Step::DataConsent, DataChoice::Conversations { .. }) => {
                let switch = match self.prev_trajectories.take() {
                    Some(prev) => fl_trajectories::save(&self.hermes_dir, &prev),
                    None => Ok(()),
                };
                let flag = match self.prev_flag.take() {
                    Some(prev) => write_flag(&self.hermes_dir, prev.as_ref()),
                    None => Ok(()),
                };
                switch.and(flag)
            }
            (Step::DataConsent, DataChoice::Dataset { dataset, .. }) => self
                .datasets
                .round_consent_withdraw(dataset, rid, self.now_ms)
                .map(|_| ()),
            (Step::Share, _) => match self.prev_terms.take() {
                Some(Some(t)) => self.work.save_terms(t, self.now_ms).map(|_| ()),
                Some(None) => self.work.clear_terms(),
                None => Ok(()),
            },
            (Step::RoundConsent, _) => self.fl.take_back_round_consent(rid),
        }
    }

    fn remove_round_consent(&mut self, round_id: &str) -> Result<(), String> {
        self.fl.revoke_consent(round_id, self.now_ms)
    }

    fn stop_worker(&mut self, _round_id: &str) -> Result<(), String> {
        self.notes.push(NO_WORKER_RUNS.into());
        Ok(())
    }

    fn delete_export(&mut self, round_id: &str) -> Result<(), String> {
        let rid = round_id.trim().to_ascii_lowercase();
        let mut problems = Vec::new();
        for d in self.datasets.list()?.datasets {
            let live = self
                .datasets
                .round_consents(&d.id)?
                .iter()
                .any(|r| r.round.eq_ignore_ascii_case(&rid) && r.withdrawn_at_ms.is_none());
            if live {
                if let Err(e) = self
                    .datasets
                    .round_consent_withdraw(&d.id, &rid, self.now_ms)
                {
                    problems.push(format!("{}: {e}", d.id));
                }
            }
        }
        let consented = self.fl.consented_rounds()?;
        if consented.is_empty() {
            if let Err(e) = crate::fl_datasets::delete_conversation_export(&self.mount) {
                problems.push(e);
            }
        }
        if let Err(e) = self.release_recording(&rid, &consented) {
            problems.push(e);
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }
}

#[cfg(test)]
mod tests {
    include!("fl_together_records_tests.rs");
}
