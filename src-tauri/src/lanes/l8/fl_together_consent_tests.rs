// L8-WP10a: the one consent. Written red-first against a module whose plan, apply and withdraw
// were stubs. The records are a fake `Records` that logs every write and take-back and can be told
// to fail one step; no app, no files.

use super::*;
use serde_json::{json, Value};

const NOW: u64 = 1_796_001_030;
const R1: &str = "0x1111111111111111111111111111111111111111111111111111111111111111";
const R2: &str = "0x2222222222222222222222222222222222222222222222222222222222222222";

fn entry(id: &str, title: &str) -> Value {
    json!({
        "roundId": id,
        "title": title,
        "kind": "open",
        "groupHash": null,
        "baseModelSha256": format!("0x{}", "aa".repeat(32)),
        "startAdapterSha256": format!("0x{}", "bb".repeat(32)),
        "dataClass": "conversations",
        "loraRank": 16,
        "minParticipants": 2,
        "opensAt": 1_796_000_000u64,
        "closesAt": 1_796_086_400u64,
        "leaseHours": 6,
        "frlClusterId": format!("0x{}", "cc".repeat(32)),
        "ordinal": 7,
        "configHash": format!("0x{}", "dd".repeat(32)),
        "terms": null,
    })
}

fn listed(entries: Vec<Value>) -> TogetherRounds {
    TogetherRounds::Listed {
        operator: "Citrate".into(),
        coordinator_url: "https://fl.citrate.example".into(),
        issued_at: NOW - 30,
        rounds: entries
            .into_iter()
            .map(|e| serde_json::from_value(e).expect("entry"))
            .collect(),
    }
}

fn catalogue() -> TogetherRounds {
    listed(vec![
        entry(R1, "Orchard builders"),
        entry(R2, "Field notes"),
    ])
}

fn choice(round: &str) -> TogetherChoice {
    TogetherChoice {
        round_id: round.into(),
        data: DataChoice::Conversations { max: 500 },
        share: ShareLevel::Light,
    }
}

#[derive(Default)]
struct Fake {
    log: Vec<String>,
    rounds: Vec<String>,
    fail: Option<Step>,
    fail_undo: Option<Step>,
    fail_remove: bool,
}

impl Records for Fake {
    fn has_round_consent(&self, round_id: &str) -> Result<bool, String> {
        Ok(self.rounds.iter().any(|r| r == round_id))
    }
    fn write(&mut self, step: Step, plan: &TogetherPlan) -> Result<(), String> {
        if self.fail == Some(step) {
            return Err(format!("{step:?} could not be written"));
        }
        if step == Step::RoundConsent {
            self.rounds.push(plan.round.round_id.clone());
        }
        self.log.push(format!("write {step:?}"));
        Ok(())
    }
    fn undo(&mut self, step: Step, plan: &TogetherPlan) -> Result<(), String> {
        if self.fail_undo == Some(step) {
            return Err("disk full".into());
        }
        if step == Step::RoundConsent {
            self.rounds.retain(|r| r != &plan.round.round_id);
        }
        self.log.push(format!("undo {step:?}"));
        Ok(())
    }
    fn remove_round_consent(&mut self, round_id: &str) -> Result<(), String> {
        if self.fail_remove {
            return Err("the consent file is locked".into());
        }
        self.rounds.retain(|r| r != round_id);
        self.log.push(format!("remove {round_id}"));
        Ok(())
    }
    fn stop_worker(&mut self, round_id: &str) -> Result<(), String> {
        self.log.push(format!("stop {round_id}"));
        Ok(())
    }
    fn delete_export(&mut self, round_id: &str) -> Result<(), String> {
        self.log.push(format!("delete {round_id}"));
        Ok(())
    }
}

#[test]
fn plain_words_exact_strings() {
    let p = build_plan(&catalogue(), &choice(R1), NOW).expect("plan");
    assert_eq!(
        p.words,
        vec![
            "Round: Orchard builders (conversations data).",
            "What is read: up to 500 of your verified Hermes conversations, only turns every workflow check passed, already redacted on this computer. This turns training on conversations on.",
            "It stays on this computer.",
            "Model updates can reveal some information about the data they were trained on. Only the signed update leaves this machine.",
            "Your signed update goes to Citrate, which runs this round's coordinator. While Citrate serves it through Cloudflare, Cloudflare carries that connection.",
            "When the round is accepted, its merged result is published and anyone can download it.",
            "Citrate's coordinator is configured to keep your update sealed and, while running, check hourly for deletion once 30 days have passed since the round closed.",
            "Taking part links your wallet to this computer's training key, and Citrate sees both.",
            "Computer time: Light, 23:00 to 07:00, on mains power only.",
            "Stop at any time from Train together. Stopping removes your consent for this round at once, stops the training and deletes this round's copy of the data. An update already sent cannot be recalled.",
            "Payouts open after the security review.",
        ]
    );
    // Copy rules: no amount next to the token name, no projections, no em dash.
    let all = p.words.join(" ");
    assert!(
        !all.contains("SALT") && !all.contains("earn") && !all.contains('\u{2014}'),
        "{all}"
    );
}

#[test]
fn privacy_sentence_equals_the_webview_constant() {
    let ts = include_str!("../../../../src/fl/Matches.tsx");
    assert!(
        ts.contains(&format!(
            "export const PRIVACY_SENTENCE = \"{PRIVACY_SENTENCE}\";"
        )),
        "Matches.tsx PRIVACY_SENTENCE and the Rust copy differ"
    );
    let nw = include_str!("../../../../src/fl/networkState.ts");
    assert!(nw.contains(&format!("export const PAYOUTS_DARK = \"{PAYOUTS_DARK}\";")));
}

#[test]
fn building_a_plan_writes_nothing_and_its_hash_covers_every_choice() {
    let a = build_plan(&catalogue(), &choice(R1), NOW).expect("plan");
    let mut c = choice(R1);
    c.share = ShareLevel::Full;
    let b = build_plan(&catalogue(), &c, NOW).expect("plan");
    let mut d = choice(R1);
    d.data = DataChoice::Conversations { max: 501 };
    let e = build_plan(&catalogue(), &d, NOW).expect("plan");
    assert!(a.consent_hash.starts_with("0x") && a.consent_hash.len() == 66);
    assert_ne!(a.consent_hash, b.consent_hash);
    assert_ne!(a.consent_hash, e.consent_hash);
    assert_eq!(
        a.consent_hash,
        build_plan(&catalogue(), &choice(R1), NOW + 5)
            .expect("plan")
            .consent_hash
    );
}

#[test]
fn a_plan_needs_a_listed_open_round_and_a_valid_data_choice() {
    assert!(build_plan(
        &TogetherRounds::NotPublished { reason: "x".into() },
        &choice(R1),
        NOW
    )
    .is_err());
    let missing = format!("0x{}", "99".repeat(32));
    assert!(build_plan(&catalogue(), &choice(&missing), NOW).is_err());
    assert!(build_plan(&catalogue(), &choice(R1), 1_796_086_400)
        .expect_err("closed")
        .contains("closed"));
    let mut c = choice(R1);
    c.data = DataChoice::Conversations { max: 0 };
    assert!(build_plan(&catalogue(), &c, NOW).is_err());
    c.data = DataChoice::Dataset {
        dataset: "../etc".into(),
        version: 1,
    };
    assert!(build_plan(&catalogue(), &c, NOW).is_err());
}

#[test]
fn apply_requires_matching_consent_hash() {
    let p = build_plan(&catalogue(), &choice(R1), NOW).expect("plan");
    let mut r = Fake::default();
    let e = apply(
        &p,
        &format!("0x{}", "00".repeat(32)),
        &catalogue(),
        &mut r,
        false,
        NOW,
    )
    .expect_err("wrong hash");
    assert!(e.contains("does not match"), "{e}");
    let mut tampered = p.clone();
    tampered.words[2] = "It is uploaded.".into();
    let e = apply(&tampered, &p.consent_hash, &catalogue(), &mut r, false, NOW)
        .expect_err("tampered words");
    assert!(e.contains("does not match"), "{e}");
    assert!(r.log.is_empty(), "nothing written: {:?}", r.log);
}

#[test]
fn apply_writes_data_then_share_then_the_round_consent_last() {
    let p = build_plan(&catalogue(), &choice(R1), NOW).expect("plan");
    let mut r = Fake::default();
    let rec = apply(&p, &p.consent_hash, &catalogue(), &mut r, false, NOW + 60).expect("applied");
    assert_eq!(
        r.log,
        vec!["write DataConsent", "write Share", "write RoundConsent"]
    );
    assert_eq!(rec.round_id, R1);
    assert!(!rec.training_scheduled);
}

#[test]
fn apply_writes_all_records_or_none() {
    for fail in STEPS {
        let p = build_plan(&catalogue(), &choice(R1), NOW).expect("plan");
        let mut r = Fake {
            fail: Some(fail),
            ..Fake::default()
        };
        let e = apply(&p, &p.consent_hash, &catalogue(), &mut r, false, NOW)
            .expect_err("a write fails");
        assert!(e.contains("nothing was changed"), "{fail:?}: {e}");
        assert!(r.rounds.is_empty(), "{fail:?}: no round consent left");
        let writes = r.log.iter().filter(|l| l.starts_with("write")).count();
        let undos: Vec<&String> = r.log.iter().filter(|l| l.starts_with("undo")).collect();
        assert_eq!(
            writes,
            undos.len(),
            "{fail:?}: every write taken back: {:?}",
            r.log
        );
    }
    // Take-backs run newest first.
    let p = build_plan(&catalogue(), &choice(R1), NOW).expect("plan");
    let mut r = Fake {
        fail: Some(Step::RoundConsent),
        ..Fake::default()
    };
    let _ = apply(&p, &p.consent_hash, &catalogue(), &mut r, false, NOW);
    assert_eq!(
        r.log,
        vec![
            "write DataConsent",
            "write Share",
            "undo Share",
            "undo DataConsent"
        ]
    );
}

#[test]
fn a_take_back_that_fails_is_named() {
    let p = build_plan(&catalogue(), &choice(R1), NOW).expect("plan");
    let mut r = Fake {
        fail: Some(Step::RoundConsent),
        fail_undo: Some(Step::DataConsent),
        ..Fake::default()
    };
    let e = apply(&p, &p.consent_hash, &catalogue(), &mut r, false, NOW).expect_err("fails");
    assert!(
        e.contains("removing by hand") && e.contains("DataConsent"),
        "{e}"
    );
}

#[test]
fn apply_refuses_stale_or_changed_plan() {
    let p = build_plan(&catalogue(), &choice(R1), NOW).expect("plan");
    let mut r = Fake::default();
    let e = apply(
        &p,
        &p.consent_hash,
        &catalogue(),
        &mut r,
        false,
        NOW + PLAN_TTL_SECS + 1,
    )
    .expect_err("stale");
    assert!(e.contains("15 minutes"), "{e}");
    for (field, value) in [
        ("baseModelSha256", json!(format!("0x{}", "ab".repeat(32)))),
        (
            "startAdapterSha256",
            json!(format!("0x{}", "ab".repeat(32))),
        ),
        ("configHash", json!(format!("0x{}", "ab".repeat(32)))),
        ("dataClass", json!("field-notes")),
        ("leaseHours", json!(12)),
        ("closesAt", json!(1_796_090_000u64)),
    ] {
        let mut e1 = entry(R1, "Orchard builders");
        e1[field] = value;
        let fresh = listed(vec![e1]);
        let e = apply(&p, &p.consent_hash, &fresh, &mut r, false, NOW).expect_err(field);
        assert!(e.contains("changed since you reviewed"), "{field}: {e}");
    }
    let gone = listed(vec![entry(R2, "Field notes")]);
    assert!(apply(&p, &p.consent_hash, &gone, &mut r, false, NOW).is_err());
    let unread = TogetherRounds::Unreachable {
        operator: "Citrate".into(),
        reason: "timeout".into(),
    };
    assert!(apply(&p, &p.consent_hash, &unread, &mut r, false, NOW).is_err());
    assert!(r.log.is_empty(), "nothing written: {:?}", r.log);
}

#[test]
fn consent_stays_per_round() {
    let mut r = Fake::default();
    for id in [R1, R2] {
        let p = build_plan(&catalogue(), &choice(id), NOW).expect("plan");
        apply(&p, &p.consent_hash, &catalogue(), &mut r, false, NOW).expect("applied");
    }
    assert_eq!(r.rounds, vec![R1.to_string(), R2.to_string()]);
    let p = build_plan(&catalogue(), &choice(R1), NOW).expect("plan");
    let e = apply(&p, &p.consent_hash, &catalogue(), &mut r, false, NOW).expect_err("joined");
    assert!(e.contains("already joined"), "{e}");
    let w = withdraw(R1, &mut r);
    assert!(w.problems.is_empty());
    assert_eq!(
        r.rounds,
        vec![R2.to_string()],
        "withdrawing one round leaves the other"
    );
}

#[test]
fn withdraw_removes_round_consent_first_then_stops_the_worker_and_deletes_the_export() {
    let mut r = Fake {
        rounds: vec![R1.to_string()],
        ..Fake::default()
    };
    let w = withdraw(&R1.to_uppercase().replace("0X", "0x"), &mut r);
    assert_eq!(
        r.log,
        vec![
            format!("remove {R1}"),
            format!("stop {R1}"),
            format!("delete {R1}")
        ]
    );
    assert!(w.problems.is_empty());
    let mut r = Fake {
        rounds: vec![R1.to_string()],
        fail_remove: true,
        ..Fake::default()
    };
    let w = withdraw(R1, &mut r);
    assert_eq!(
        w.problems.len(),
        1,
        "every step is still attempted: {:?}",
        r.log
    );
    assert!(r.log.contains(&format!("stop {R1}")) && r.log.contains(&format!("delete {R1}")));
}

#[test]
fn receipt_says_training_scheduled_only_when_worker_installed() {
    let p = build_plan(&catalogue(), &choice(R1), NOW).expect("plan");
    let off = apply(
        &p,
        &p.consent_hash,
        &catalogue(),
        &mut Fake::default(),
        false,
        NOW,
    )
    .expect("applied");
    assert!(!off.training_scheduled);
    assert!(
        off.note.contains("once the training worker is installed"),
        "{}",
        off.note
    );
    let on = apply(
        &p,
        &p.consent_hash,
        &catalogue(),
        &mut Fake::default(),
        true,
        NOW,
    )
    .expect("applied");
    assert!(on.training_scheduled);
    assert!(on.note.contains("in your computer time"), "{}", on.note);
}

#[test]
fn conversations_choice_turns_switch_on_only_inside_the_card() {
    // The conversations switch is the DataConsent write: a plan alone never makes it; the card's
    // apply does, first, and a failed apply takes it back.
    let p = build_plan(&catalogue(), &choice(R1), NOW).expect("plan");
    assert!(p.words[1].contains("This turns training on conversations on."));
    let mut r = Fake {
        fail: Some(Step::Share),
        ..Fake::default()
    };
    let _ = apply(&p, &p.consent_hash, &catalogue(), &mut r, false, NOW);
    assert_eq!(r.log, vec!["write DataConsent", "undo DataConsent"]);
    let mut d = choice(R1);
    d.data = DataChoice::Dataset {
        dataset: "ds-0123456789abcdef".into(),
        version: 2,
    };
    let p = build_plan(&catalogue(), &d, NOW).expect("plan");
    assert!(!p
        .words
        .join(" ")
        .contains("turns training on conversations on"));
}

/// SEC6-03 (lead decision 2026-11-30), part 1: the card names who receives the update, who can
/// download the result, and that Stop cannot recall what was already sent. Retention and the
/// wallet-device link follow with the 30-day deletion (SEC6-05) and enrollment (WP05).
#[test]
fn card_names_recipients_publication_and_no_recall() {
    let p = build_plan(&catalogue(), &choice(R1), NOW).expect("plan");
    let at = |s: &str| {
        p.words
            .iter()
            .position(|w| w == s)
            .unwrap_or_else(|| panic!("missing: {s}\n{:#?}", p.words))
    };
    let privacy = at(PRIVACY_SENTENCE);
    let to = at(&recipients_sentence("Citrate"));
    let published = at(PUBLISHED_SENTENCE);
    assert!(privacy < to && to < published, "{:#?}", p.words);
    assert!(recipients_sentence("Citrate").contains("Cloudflare"));
    let stop = p
        .words
        .iter()
        .find(|w| w.starts_with("Stop at any time"))
        .expect("stop words");
    assert!(
        stop.ends_with("An update already sent cannot be recalled."),
        "{stop}"
    );
    let all = p.words.join(" ");
    assert!(
        !all.contains('\u{2014}')
            && !all.to_lowercase().contains("reward")
            && !all.contains("SALT"),
        "{all}"
    );
}

/// R2 on #1468: the recipient is the operator the plan's round list names (the profile's
/// flCoordinator), never a fixed name; a changed operator needs a new review.
#[test]
fn the_recipient_is_the_listed_operator() {
    let mut other = catalogue();
    if let TogetherRounds::Listed { operator, .. } = &mut other {
        *operator = "Orchard Lab".into();
    }
    let p = build_plan(&other, &choice(R1), NOW).expect("plan");
    assert!(
        p.words.contains(&recipients_sentence("Orchard Lab")),
        "{:#?}",
        p.words
    );
    assert!(
        !p.words.contains(&recipients_sentence("Citrate")),
        "{:#?}",
        p.words
    );
    assert!(
        p.words.contains(&retention_sentence("Orchard Lab")),
        "{:#?}",
        p.words
    );
    assert_eq!(p.round.operator, "Orchard Lab");
    let mut r = Fake::default();
    let e =
        apply(&p, &p.consent_hash, &catalogue(), &mut r, false, NOW).expect_err("operator changed");
    assert!(e.contains("changed"), "{e}");
}

/// SEC6-03 part 2 / SEC6-05: the card places the verified Citrate code's hourly
/// retention sweep after publication, and never assigns that policy to another operator.
#[test]
fn card_names_the_coordinators_retention_after_publication() {
    let p = build_plan(&catalogue(), &choice(R1), NOW).expect("plan");
    let at = |s: &str| p.words.iter().position(|w| w == s);
    let published = at(PUBLISHED_SENTENCE).expect("published");
    let kept = at(&retention_sentence("Citrate")).expect("retention words");
    assert_eq!(kept, published + 1, "{:#?}", p.words);
    assert_eq!(
        retention_sentence("Orchard Lab"),
        "Orchard Lab is responsible for its coordinator's storage and deletion of your update. Citrate has not verified this operator's retention period; ask Orchard Lab before joining."
    );
    assert!(retention_sentence("Citrate").contains("check hourly"));
    assert!(retention_sentence("Citrate").contains("once 30 days have passed"));
}

/// SEC6-03 (last item): the card says that taking part links the member's wallet to this
/// computer's training key (the join file's binding, L8-WP05/WP11d), and that the operator sees both.
#[test]
fn card_names_the_wallet_and_device_key_link() {
    let p = build_plan(&catalogue(), &choice(R1), NOW).expect("plan");
    let kept = p
        .words
        .iter()
        .position(|w| *w == retention_sentence("Citrate"))
        .expect("retention");
    assert_eq!(p.words[kept + 1], link_sentence("Citrate"), "{:#?}", p.words);
    assert!(link_sentence("Orchard Lab").ends_with("Orchard Lab sees both."));
}
