// L8-WP10b2b: core keeps the plan; the webview's hash finds it once.
use super::*;
use crate::lanes::l8::fl_together_consent::{DataChoice, ReviewedRound};
use crate::fl_work::ShareLevel;

fn plan(hash: &str) -> TogetherPlan {
    TogetherPlan {
        round: ReviewedRound {
            round_id: "0x".to_string() + &"11".repeat(32),
            operator: "Citrate".into(),
            title: "Orchard builders".into(),
            data_class: "conversations".into(),
            base_model_sha256: String::new(),
            start_adapter_sha256: String::new(),
            config_hash: String::new(),
            lease_hours: 1,
            closes_at: 2,
        },
        data: DataChoice::Conversations { max: 1 },
        share: ShareLevel::Light,
        words: vec![],
        created_at: 1,
        consent_hash: hash.into(),
    }
}

#[test]
fn a_plan_is_found_by_its_hash_once() {
    let p = Plans::default();
    p.remember(plan("0xaa"));
    assert!(p.take("0xbb").is_none());
    assert_eq!(p.take(" 0xAA ").map(|q| q.consent_hash), Some("0xaa".into()));
    assert!(p.take("0xaa").is_none(), "one approval applies a plan at most once");
}

#[test]
fn core_keeps_at_most_max_plans_and_drops_the_oldest() {
    let p = Plans::default();
    for i in 0..(MAX_PLANS + 2) {
        p.remember(plan(&format!("0x{i:02x}")));
    }
    assert!(p.take("0x00").is_none());
    assert!(p.take("0x01").is_none());
    assert!(p.take(&format!("0x{:02x}", MAX_PLANS + 1)).is_some());
}

#[test]
fn a_receipt_never_says_training_is_scheduled_in_this_build() {
    const { assert!(!WORKER_INSTALLED) };
}

#[test]
fn the_three_commands_are_registered_and_allowed() {
    let reg = include_str!("../../commands/l8.rs");
    let perm = include_str!("../../../permissions/l8-commands.toml");
    for c in ["fl_together_plan", "fl_together_consent_apply", "fl_together_withdraw"] {
        assert!(reg.contains(&format!("lanes::l8::fl_together_commands::{c},")), "{c}");
        assert!(perm.contains(&format!("\"{c}\"")), "{c}");
    }
}
