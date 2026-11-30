//! L3-WP03 part a: the presence policy (lanes/L3 L3-WP03). Pure: the OS prompt is a scripted
//! test double that counts its prompts.

use super::*;
use std::cell::{Cell, RefCell};

/// Answers each prompt from a script and records every reason it was asked with.
struct Scripted {
    answers: RefCell<Vec<Presence>>,
    asked: RefCell<Vec<String>>,
    calls: Cell<usize>,
}

impl Scripted {
    fn new(answers: &[Presence]) -> Self {
        Scripted {
            answers: RefCell::new(answers.iter().rev().copied().collect()),
            asked: RefCell::new(Vec::new()),
            calls: Cell::new(0),
        }
    }
}

impl PresenceCheck for Scripted {
    fn ask(&self, reason: &str) -> Presence {
        self.calls.set(self.calls.get() + 1);
        self.asked.borrow_mut().push(reason.to_string());
        self.answers
            .borrow_mut()
            .pop()
            .expect("asked more often than scripted")
    }
}

#[test]
fn presence_required_before_refresh_read() {
    for platform in [Platform::MacOs, Platform::Windows] {
        let policy = resume_policy(platform, true);
        assert_eq!(
            policy,
            ResumePolicy::Presence,
            "{platform:?} ignores the Linux opt-in"
        );
        let check = Scripted::new(&[Presence::Verified]);
        assert_eq!(gate_resume(policy, &check), ResumeDecision::ReadRefresh);
        assert_eq!(check.calls.get(), 1);
        assert_eq!(check.asked.borrow()[0], RESUME_REASON);
    }
}

#[test]
fn presence_denied_keeps_signed_out() {
    for answer in [Presence::Denied, Presence::Unavailable] {
        let check = Scripted::new(&[answer]);
        assert_eq!(
            gate_resume(ResumePolicy::Presence, &check),
            ResumeDecision::SignIn,
            "{answer:?} never reads the refresh token"
        );
    }
}

#[test]
fn linux_without_presence_api_uses_policy_from_q2() {
    // Default: a passkey sign-in each launch, no prompt and no refresh read.
    let policy = resume_policy(Platform::Linux, false);
    assert_eq!(policy, ResumePolicy::PasskeySignIn);
    let check = Scripted::new(&[]);
    assert_eq!(gate_resume(policy, &check), ResumeDecision::SignIn);
    // Opt-in: the weaker silent keyring resume.
    let policy = resume_policy(Platform::Linux, true);
    assert_eq!(policy, ResumePolicy::KeyringResume);
    assert_eq!(gate_resume(policy, &check), ResumeDecision::ReadRefresh);
    assert_eq!(
        check.calls.get(),
        0,
        "Linux never shows a prompt it cannot back"
    );
}

#[test]
fn money_path_approve_requires_fresh_presence() {
    for kind in [IntentKind::Transaction, IntentKind::TypedData] {
        // Three approvals in a row: three prompts, no window, no cached answer.
        let check = Scripted::new(&[Presence::Verified, Presence::Verified, Presence::Denied]);
        assert_eq!(gate_approval(kind, &check), Ok(()));
        assert_eq!(gate_approval(kind, &check), Ok(()));
        assert_eq!(
            gate_approval(kind, &check),
            Err(ApprovalRefused::PresenceDenied)
        );
        assert_eq!(check.calls.get(), 3);
        assert!(check.asked.borrow().iter().all(|r| r == APPROVAL_REASON));
    }
    let check = Scripted::new(&[Presence::Unavailable]);
    assert_eq!(
        gate_approval(IntentKind::Transaction, &check),
        Err(ApprovalRefused::PresenceUnavailable)
    );
}

#[test]
fn message_signatures_are_not_money_path() {
    let check = Scripted::new(&[]);
    assert_eq!(gate_approval(IntentKind::PersonalSign, &check), Ok(()));
    assert_eq!(check.calls.get(), 0);
}

#[test]
fn refusals_say_nothing_was_signed() {
    for r in [
        ApprovalRefused::PresenceDenied,
        ApprovalRefused::PresenceUnavailable,
    ] {
        let text = r.to_string();
        assert!(text.contains("nothing was signed"), "{text}");
        assert!(!text.contains('\u{2014}'), "no em dash: {text}");
    }
}
