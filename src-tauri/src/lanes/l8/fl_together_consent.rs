//! Train together's one consent (L8-WP10a, AR-E11.1, F-18, D13: two consents become one).
//!
//! **The plan** ([`build_plan`]) is built in core from a round in the verified catalogue
//! (`fl_together::read_rounds`, `Listed`), the member's data choice and compute share. It names
//! what the card says, word for word ([`TogetherPlan::words`]), and its `consent_hash` is the
//! SHA-256 of the canonical JSON of everything the member approves. Building a plan writes
//! nothing.
//!
//! **Apply** ([`apply`]) runs only with the hash of the card the member approved, re-checks the
//! round against a fresh catalogue read (a changed base model, start adapter, config, data class
//! or lease, or a closed round, refuses and the member reviews again), then writes the records in a
//! fixed order: the data consent, then the compute share, then the per-round consent (D-29) last,
//! so the worker, which reads the per-round consent, never sees a round without its data and
//! share. A failed write takes back every earlier one, newest first (all or none); a failed take-
//! back is named so the member can remove it by hand.
//!
//! **Withdraw** ([`withdraw`]) lowers authority, so it needs no card: the per-round consent goes
//! first (the worker stops taking part at once), then the worker is stopped and the round's export
//! deleted. Every step is attempted and each failure is reported.
//!
//! The records sit behind [`Records`], so the order and the all-or-none rule are tested without an
//! app; the Tauri commands and their writers (`fl_rounds` consent file, the trajectory switch, the
//! sealed dataset consent, `fl-work/terms.sealed`) are WP10b. Nothing here reads or writes a
//! payout, a wallet or a key.

#![cfg_attr(not(test), allow(dead_code))]

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::fl_work::ShareLevel;
use crate::lanes::l8::fl_catalog::RoundCatalogEntry;
use crate::lanes::l8::fl_together::TogetherRounds;

/// A plan older than this is refused; the member reviews again.
pub const PLAN_TTL_SECS: u64 = 15 * 60;
/// The most verified conversations one round may read (fl_rounds' cap).
pub const MAX_CONVERSATIONS: u32 = 10_000;

/// The privacy sentence, identical to `src/fl/Matches.tsx` `PRIVACY_SENTENCE`.
pub const PRIVACY_SENTENCE: &str = "Model updates can reveal some information about the data they were trained on. Only the signed update leaves this machine.";
/// SEC6-03: who receives the update: the operator the verified round list names (the profile's
/// `flCoordinator.operator`). True whether or not the coordinator is behind Cloudflare.
pub fn recipients_sentence(operator: &str) -> String {
    format!("Your signed update goes to {operator}, which runs this round's coordinator. While {operator} serves it through Cloudflare, Cloudflare carries that connection.")
}
/// SEC6-03: who can download the result. Today the coordinator serves every accepted round's
/// merged result to anyone; when group results are limited to the group's roster (SEC6-02), the
/// group wording changes with it.
pub const PUBLISHED_SENTENCE: &str =
    "When the round is accepted, its merged result is published and anyone can download it.";
/// SEC6-03 / SEC6-05: Citrate's code seals updates and sweeps hourly while running once
/// 30 days have passed since round close (`delta_vault.rs`, `RETENTION_SECS`, compute-pool #69).
/// Other operators control their own retention; do not attribute Citrate's policy to them.
pub fn retention_sentence(operator: &str) -> String {
    if operator == "Citrate" {
        "Citrate's coordinator is configured to keep your update sealed and, while running, check hourly for deletion once 30 days have passed since the round closed.".into()
    } else {
        format!("{operator} is responsible for its coordinator's storage and deletion of your update. Citrate has not verified this operator's retention period; ask {operator} before joining.")
    }
}
/// SEC6-03 (last item): the join file binds the member's wallet to this computer's training key
/// (L8-WP05/WP11d), and the operator who builds the roster sees both.
pub fn link_sentence(operator: &str) -> String {
    format!(
        "Taking part links your wallet to this computer's training key, and {operator} sees both."
    )
}
/// The required dark payouts words (`src/fl/networkState.ts` `PAYOUTS_DARK`).
pub const PAYOUTS_DARK: &str = "Payouts open after the security review";

/// What the member's data is for this round.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum DataChoice {
    /// The member's verified Hermes conversations, at most `max`.
    Conversations { max: u32 },
    /// One version of a dataset in the sealed store.
    Dataset { dataset: String, version: u32 },
}

/// What the member picked in the three steps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TogetherChoice {
    pub round_id: String,
    pub data: DataChoice,
    pub share: ShareLevel,
}

/// The round as the member reviewed it: the fields a change to which needs a new review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewedRound {
    pub round_id: String,
    /// Who runs the coordinator, from the verified round list (`flCoordinator.operator`).
    pub operator: String,
    pub title: String,
    pub data_class: String,
    pub base_model_sha256: String,
    pub start_adapter_sha256: String,
    pub config_hash: String,
    pub lease_hours: u64,
    pub closes_at: u64,
}

impl ReviewedRound {
    fn of(e: &RoundCatalogEntry, operator: &str) -> Self {
        Self {
            round_id: e.round_id.to_ascii_lowercase(),
            operator: operator.to_string(),
            title: e.title.clone(),
            data_class: e.data_class.clone(),
            base_model_sha256: e.base_model_sha256.to_ascii_lowercase(),
            start_adapter_sha256: e.start_adapter_sha256.to_ascii_lowercase(),
            config_hash: e.config_hash.to_ascii_lowercase(),
            lease_hours: e.lease_hours,
            closes_at: e.closes_at,
        }
    }
}

/// The plan the one card shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TogetherPlan {
    pub round: ReviewedRound,
    pub data: DataChoice,
    pub share: ShareLevel,
    /// The card's words, in order; the member agrees to exactly these.
    pub words: Vec<String>,
    pub created_at: u64,
    /// SHA-256 (0x hex) of the canonical JSON of round, data, share and words.
    pub consent_hash: String,
}

/// One record apply writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The dataset's consent record, or the conversations training switch turned on.
    DataConsent,
    /// The compute share (`fl-work/terms.sealed`).
    Share,
    /// The per-round consent the worker reads (D-29).
    RoundConsent,
}

/// The order apply writes in; take-backs run in reverse.
pub const STEPS: [Step; 3] = [Step::DataConsent, Step::Share, Step::RoundConsent];

/// The records apply and withdraw change. A writer keeps what it needs to take a write back.
pub trait Records {
    /// Is there a live per-round consent for `round_id` on this device?
    fn has_round_consent(&self, round_id: &str) -> Result<bool, String>;
    fn write(&mut self, step: Step, plan: &TogetherPlan) -> Result<(), String>;
    /// Take back a write this apply made.
    fn undo(&mut self, step: Step, plan: &TogetherPlan) -> Result<(), String>;
    fn remove_round_consent(&mut self, round_id: &str) -> Result<(), String>;
    fn stop_worker(&mut self, round_id: &str) -> Result<(), String>;
    fn delete_export(&mut self, round_id: &str) -> Result<(), String>;
}

/// What an apply returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TogetherReceipt {
    pub round_id: String,
    pub consent_hash: String,
    /// True only when the worker is installed; the scheduler then starts it in the share's hours.
    pub training_scheduled: bool,
    pub note: String,
}

fn round_words(r: &ReviewedRound) -> String {
    format!("Round: {} ({} data).", r.title, r.data_class)
}

fn data_words(d: &DataChoice) -> String {
    match d {
        DataChoice::Conversations { max } => format!(
            "What is read: up to {max} of your verified Hermes conversations, only turns every workflow check passed, already redacted on this computer. This turns training on conversations on."
        ),
        DataChoice::Dataset { dataset, version } => {
            format!("What is read: version {version} of your dataset {dataset}, and nothing else.")
        }
    }
}

fn share_words(s: ShareLevel) -> &'static str {
    match s {
        ShareLevel::Light => "Computer time: Light, 23:00 to 07:00, on mains power only.",
        ShareLevel::Balanced => {
            "Computer time: Balanced, only while this computer is idle, at most 6 hours a day, on mains power only."
        }
        ShareLevel::Full => "Computer time: Full, any time, on mains power only.",
    }
}

/// The card's words, in order.
pub fn plan_words(r: &ReviewedRound, d: &DataChoice, s: ShareLevel) -> Vec<String> {
    vec![
        round_words(r),
        data_words(d),
        "It stays on this computer.".into(),
        PRIVACY_SENTENCE.into(),
        recipients_sentence(&r.operator),
        PUBLISHED_SENTENCE.into(),
        retention_sentence(&r.operator),
        link_sentence(&r.operator),
        share_words(s).into(),
        "Stop at any time from Train together. Stopping removes your consent for this round at once, stops the training and deletes this round's copy of the data. An update already sent cannot be recalled.".into(),
        format!("{PAYOUTS_DARK}."),
    ]
}

/// SHA-256 (0x hex) of the canonical JSON of what the member approves.
pub fn consent_hash(r: &ReviewedRound, d: &DataChoice, s: ShareLevel, words: &[String]) -> String {
    let v = serde_json::json!({ "round": r, "data": d, "share": s, "words": words });
    // serde_json's map is ordered by key (no preserve_order feature), so this is canonical.
    let bytes = serde_json::to_vec(&v).unwrap_or_default();
    format!("0x{}", hex::encode(Sha256::digest(bytes)))
}

/// The operator a listed round list names ("" when the list is not listed; `find` refuses then).
fn operator_of(rounds: &TogetherRounds) -> &str {
    match rounds {
        TogetherRounds::Listed { operator, .. } => operator,
        _ => "",
    }
}

fn find<'a>(rounds: &'a TogetherRounds, round_id: &str) -> Result<&'a RoundCatalogEntry, String> {
    match rounds {
        TogetherRounds::Listed { rounds, .. } => rounds
            .iter()
            .find(|e| e.round_id.eq_ignore_ascii_case(round_id.trim()))
            .ok_or_else(|| "that round is not in this network's round list".to_string()),
        _ => Err(
            "this network's round list could not be read and checked, so nothing can be joined"
                .into(),
        ),
    }
}

fn check_data(d: &DataChoice) -> Result<(), String> {
    match d {
        DataChoice::Conversations { max } if (1..=MAX_CONVERSATIONS).contains(max) => Ok(()),
        DataChoice::Conversations { .. } => Err(format!(
            "conversations must be a whole number from 1 to {MAX_CONVERSATIONS}"
        )),
        DataChoice::Dataset { dataset, version }
            if crate::fl_datasets::valid_dataset_id(dataset) && *version >= 1 =>
        {
            Ok(())
        }
        DataChoice::Dataset { .. } => {
            Err("name a dataset on this device and one of its versions".into())
        }
    }
}

/// The plan for `choice`, from the verified catalogue. Writes nothing.
pub fn build_plan(
    rounds: &TogetherRounds,
    choice: &TogetherChoice,
    now: u64,
) -> Result<TogetherPlan, String> {
    let e = find(rounds, &choice.round_id)?;
    if e.closes_at <= now {
        return Err("that round has closed".into());
    }
    check_data(&choice.data)?;
    let round = ReviewedRound::of(e, operator_of(rounds));
    let words = plan_words(&round, &choice.data, choice.share);
    let consent_hash = consent_hash(&round, &choice.data, choice.share, &words);
    Ok(TogetherPlan {
        round,
        data: choice.data.clone(),
        share: choice.share,
        words,
        created_at: now,
        consent_hash,
    })
}

/// Write the plan's records, all or none, after the member approved the card whose hash is
/// `approved_hash`. `fresh` is a catalogue read made now; `worker_installed` says whether the
/// signed worker component is on this computer.
pub fn apply(
    plan: &TogetherPlan,
    approved_hash: &str,
    fresh: &TogetherRounds,
    records: &mut dyn Records,
    worker_installed: bool,
    now: u64,
) -> Result<TogetherReceipt, String> {
    let again = "review and approve the card again";
    if !approved_hash
        .trim()
        .eq_ignore_ascii_case(&plan.consent_hash)
        || consent_hash(&plan.round, &plan.data, plan.share, &plan.words) != plan.consent_hash
    {
        return Err(format!(
            "the approved card does not match this plan; {again}"
        ));
    }
    if now.saturating_sub(plan.created_at) > PLAN_TTL_SECS {
        return Err(format!("this plan is more than 15 minutes old; {again}"));
    }
    let e = find(fresh, &plan.round.round_id).map_err(|why| format!("{why} now; {again}"))?;
    let now_round = ReviewedRound::of(e, operator_of(fresh));
    if e.closes_at <= now {
        return Err("that round has closed".into());
    }
    let changed = ReviewedRound {
        title: plan.round.title.clone(),
        ..now_round
    } != plan.round;
    if changed {
        return Err(format!("the round changed since you reviewed it; {again}"));
    }
    if records.has_round_consent(&plan.round.round_id)? {
        return Err(format!("you already joined round {}", plan.round.title));
    }
    let mut done: Vec<Step> = Vec::new();
    for step in STEPS {
        if let Err(e) = records.write(step, plan) {
            let mut stuck = Vec::new();
            for d in done.iter().rev() {
                if let Err(u) = records.undo(*d, plan) {
                    stuck.push(format!("{d:?} ({u})"));
                }
            }
            return Err(if stuck.is_empty() {
                format!("nothing was changed: {e}")
            } else {
                format!(
                    "{e}; these could not be taken back and need removing by hand: {}",
                    stuck.join(", ")
                )
            });
        }
        done.push(step);
    }
    let note = if worker_installed {
        format!(
            "You joined {}. Training runs in your computer time; only the signed model update leaves this computer.",
            plan.round.title
        )
    } else {
        format!(
            "You joined {}. Training starts once the training worker is installed on this computer; until then nothing is trained.",
            plan.round.title
        )
    };
    Ok(TogetherReceipt {
        round_id: plan.round.round_id.clone(),
        consent_hash: plan.consent_hash.clone(),
        training_scheduled: worker_installed,
        note,
    })
}

/// What a withdraw did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Withdrawn {
    pub round_id: String,
    /// Every step that failed, in the member's words; empty when all three were done.
    pub problems: Vec<String>,
}

/// Stop taking part in `round_id`: no card (it lowers authority). The per-round consent goes first.
pub fn withdraw(round_id: &str, records: &mut dyn Records) -> Withdrawn {
    let rid = round_id.trim().to_ascii_lowercase();
    let mut problems = Vec::new();
    if let Err(e) = records.remove_round_consent(&rid) {
        problems.push(format!("the round consent was not removed: {e}"));
    }
    if let Err(e) = records.stop_worker(&rid) {
        problems.push(format!("the training worker was not stopped: {e}"));
    }
    if let Err(e) = records.delete_export(&rid) {
        problems.push(format!(
            "this round's copy of the data was not deleted: {e}"
        ));
    }
    Withdrawn {
        round_id: rid,
        problems,
    }
}

#[cfg(test)]
mod tests {
    include!("fl_together_consent_tests.rs");
}
