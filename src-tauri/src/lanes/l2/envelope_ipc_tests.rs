//! L2-WP05 part 3 RED list (`lanes/L2_HIC_SANDBOX_DEPLOY.md` section 3.2, WP05): the
//! `hic_envelope_*` commands' bodies. `grant_needs_prepare_then_confirm`,
//! `confirm_id_is_one_shot`, `confirm_after_the_window_is_refused`,
//! `prepare_refuses_terms_outside_the_grants`, `confirm_rechecks_the_grants_of_now`,
//! `faucet_terms_turn_the_faucet_on_through_the_envelope`, `consequences_name_the_faucet`,
//! `revoke_is_immediate_and_turns_the_faucet_off`, `list_shows_only_live_envelopes`,
//! `confirm_rechecks_the_cap_of_now`, `a_discarded_id_cannot_be_confirmed`.

use std::path::PathBuf;
use std::sync::Arc;

use super::envelope_faucet::FaucetLink;
use super::envelope_ipc::*;
use super::hic::envelope::{EnvelopeTerms, GrantedRoot};
use super::hic::envelope_store::EnvelopeStore;
use super::hic::store::ChangeRecorder;
use crate::faucet::{DecisionSink, FaucetStore};
use crate::provider_fixtures_tests::MemKeyring;

const NOW: u64 = 1_800_000_000_000;
const HOUR_MS: u64 = 3_600_000;
const WORK: &str = "/home/m/work";
const WALLET: &str = "0x00000000000000000000000000000000000000aa";

struct Accept;
impl ChangeRecorder for Accept {
    fn record(&self, _: crate::hic_records::HicEvent, _: u64) -> Result<(), String> {
        Ok(())
    }
}

struct Decisions;
impl DecisionSink for Decisions {
    fn check_writable(&self) -> Result<(), String> {
        Ok(())
    }
    fn record(&self, _: crate::hic_records::HicEvent) -> Result<u64, String> {
        Ok(1)
    }
}

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir() -> Dir {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let d = std::env::temp_dir().join(format!(
        "citrate-envelope-ipc-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&d).expect("tempdir");
    Dir(d)
}

fn stores(d: &Dir) -> (EnvelopeStore, FaucetStore) {
    (
        EnvelopeStore::open(d.0.join("agent"), Arc::new(MemKeyring::default())),
        FaucetStore::new(Some(d.0.join("faucet.json"))),
    )
}

fn grants() -> Vec<GrantedRoot> {
    vec![GrantedRoot {
        root: PathBuf::from(WORK),
        write: true,
    }]
}

fn terms(faucet: bool) -> EnvelopeTerms {
    let mut classes = vec!["FsWrite".to_string(), "ShellExec".to_string()];
    if faucet {
        classes.push("FaucetRequest".into());
    }
    EnvelopeTerms {
        action_classes: classes,
        scope_roots: vec![format!("{WORK}/lemon")],
        max_ops: 50,
        max_wall_ms: HOUR_MS,
        expires_at_ms: NOW + HOUR_MS,
        model_spend_micro_usd: 0,
        faucet,
    }
}

fn link(store: &FaucetStore) -> FaucetLink<'_> {
    FaucetLink {
        store,
        decisions: &Decisions,
        wallet: WALLET,
    }
}

#[test]
fn grant_needs_prepare_then_confirm() {
    let d = dir();
    let (env, _f) = stores(&d);
    let c = grant_prepare(&env, &terms(false), None, &grants(), 0, NOW).expect("prepared");
    assert_eq!(c.expires_at_ms, NOW + CONFIRM_WINDOW_MS);
    assert!(c.session_id.is_none());
    assert!(
        env.list(NOW).expect("list").is_empty(),
        "nothing is granted by a prepare"
    );
    let e = grant_confirm(&env, &c.id, &grants(), 0, NOW + 1, &Accept, None).expect("granted");
    assert_eq!(e.max_ops, 50);
    assert_eq!(list(&env, NOW + 2).expect("list"), vec![e]);
}

#[test]
fn confirm_id_is_one_shot() {
    let d = dir();
    let (env, _f) = stores(&d);
    let c = grant_prepare(&env, &terms(false), Some("s1"), &grants(), 0, NOW).expect("prepared");
    grant_confirm(&env, &c.id, &grants(), 0, NOW + 1, &Accept, None).expect("granted");
    let err =
        grant_confirm(&env, &c.id, &grants(), 0, NOW + 2, &Accept, None).expect_err("used once");
    assert!(err.contains("confirm"), "{err}");
    assert!(grant_confirm(&env, "not-an-id", &grants(), 0, NOW, &Accept, None).is_err());
}

#[test]
fn confirm_after_the_window_is_refused() {
    let d = dir();
    let (env, _f) = stores(&d);
    let c = grant_prepare(&env, &terms(false), None, &grants(), 0, NOW).expect("prepared");
    let late = NOW + CONFIRM_WINDOW_MS;
    assert!(grant_confirm(&env, &c.id, &grants(), 0, late, &Accept, None).is_err());
    assert!(env.list(late).expect("list").is_empty());
    // A refused late confirm also uses up the id.
    assert!(grant_confirm(&env, &c.id, &grants(), 0, NOW + 1, &Accept, None).is_err());
}

#[test]
fn prepare_refuses_terms_outside_the_grants() {
    let d = dir();
    let (env, _f) = stores(&d);
    let mut t = terms(false);
    t.scope_roots = vec!["/etc".into()];
    let err = grant_prepare(&env, &t, None, &grants(), 0, NOW).expect_err("outside");
    assert!(err.contains("/etc"), "{err}");
    let mut chain = terms(false);
    chain.action_classes.push("Publish40204".into());
    assert!(grant_prepare(&env, &chain, None, &grants(), 0, NOW).is_err());
    assert!(
        grant_prepare(&env, &terms(false), Some("../x"), &grants(), 0, NOW).is_err(),
        "a malformed session id is refused"
    );
}

#[test]
fn confirm_rechecks_the_grants_of_now() {
    let d = dir();
    let (env, _f) = stores(&d);
    let c = grant_prepare(&env, &terms(false), None, &grants(), 0, NOW).expect("prepared");
    // The folder grant was revoked between prepare and confirm.
    assert!(grant_confirm(&env, &c.id, &[], 0, NOW + 1, &Accept, None).is_err());
    assert!(env.list(NOW + 2).expect("list").is_empty());
}

#[test]
fn faucet_terms_turn_the_faucet_on_through_the_envelope() {
    let d = dir();
    let (env, faucet) = stores(&d);
    let c = grant_prepare(&env, &terms(true), None, &grants(), 0, NOW).expect("prepared");
    let e = grant_confirm(
        &env,
        &c.id,
        &grants(),
        0,
        NOW + 1,
        &Accept,
        Some(link(&faucet)),
    )
    .expect("granted");
    assert!(e.faucet);
    let b = faucet.load().expect("load").budget.expect("on");
    assert_eq!(
        (b.wallet.as_str(), b.until_ms),
        (WALLET, Some(NOW + HOUR_MS))
    );
    // Without the member's wallet the faucet envelope is refused, nothing is granted.
    let d2 = dir();
    let (env2, _f2) = stores(&d2);
    let c2 = grant_prepare(&env2, &terms(true), None, &grants(), 0, NOW).expect("prepared");
    assert!(grant_confirm(&env2, &c2.id, &grants(), 0, NOW + 1, &Accept, None).is_err());
    assert!(env2.list(NOW + 2).expect("list").is_empty());
}

#[test]
fn consequences_name_the_faucet() {
    let d = dir();
    let (env, _f) = stores(&d);
    let with = grant_prepare(&env, &terms(true), None, &grants(), 0, NOW).expect("prepared");
    assert!(
        with.consequences.iter().any(|l| l.contains("faucet")),
        "{:?}",
        with.consequences
    );
    let without = grant_prepare(&env, &terms(false), None, &grants(), 0, NOW).expect("prepared");
    assert!(!without.consequences.iter().any(|l| l.contains("faucet")));
    assert!(without
        .consequences
        .iter()
        .any(|l| l.contains("50 operations")));
    for l in with.consequences.iter().chain(&without.consequences) {
        assert!(!l.contains('\u{2014}'), "no em dash: {l}");
    }
}

#[test]
fn revoke_is_immediate_and_turns_the_faucet_off() {
    let d = dir();
    let (env, faucet) = stores(&d);
    let c = grant_prepare(&env, &terms(true), None, &grants(), 0, NOW).expect("prepared");
    let e = grant_confirm(
        &env,
        &c.id,
        &grants(),
        0,
        NOW + 1,
        &Accept,
        Some(link(&faucet)),
    )
    .expect("granted");
    let left = revoke(&env, &e.id, NOW + 2, &Accept, Some(link(&faucet))).expect("revoked");
    assert!(left.is_empty());
    assert!(faucet.load().expect("load").budget.is_none());
    assert!(list(&env, NOW + 3).expect("list").is_empty());
}

#[test]
fn list_shows_only_live_envelopes() {
    let d = dir();
    let (env, _f) = stores(&d);
    let c = grant_prepare(&env, &terms(false), None, &grants(), 0, NOW).expect("prepared");
    grant_confirm(&env, &c.id, &grants(), 0, NOW + 1, &Accept, None).expect("granted");
    assert_eq!(list(&env, NOW + 2).expect("list").len(), 1);
    assert!(list(&env, NOW + HOUR_MS).expect("list").is_empty());
}

#[test]
fn confirm_rechecks_the_cap_of_now() {
    let d = dir();
    let (env, _f) = stores(&d);
    let mut t = terms(false);
    t.action_classes.push("ModelSpend".into());
    t.model_spend_micro_usd = 500;
    let c = grant_prepare(&env, &t, None, &grants(), 1_000, NOW).expect("prepared");
    // The member lowered the escalation daily cap below the envelope's spend meanwhile.
    assert!(grant_confirm(&env, &c.id, &grants(), 100, NOW + 1, &Accept, None).is_err());
    assert!(env.list(NOW + 2).expect("list").is_empty());
}

#[test]
fn a_discarded_id_cannot_be_confirmed() {
    let d = dir();
    let (env, _f) = stores(&d);
    let c = grant_prepare(&env, &terms(false), None, &grants(), 0, NOW).expect("prepared");
    discard(&c.id);
    assert!(grant_confirm(&env, &c.id, &grants(), 0, NOW + 1, &Accept, None).is_err());
    assert!(env.list(NOW + 2).expect("list").is_empty());
}
