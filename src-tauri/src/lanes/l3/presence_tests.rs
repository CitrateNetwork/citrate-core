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
        let os = Scripted::new(&[Presence::Verified, Presence::Verified, Presence::Denied]);
        let passkey = Scripted::new(&[]);
        assert_eq!(gate_approval(kind, &os, &passkey), Ok(()));
        assert_eq!(gate_approval(kind, &os, &passkey), Ok(()));
        assert_eq!(
            gate_approval(kind, &os, &passkey),
            Err(ApprovalRefused::PresenceDenied)
        );
        assert_eq!(os.calls.get(), 3);
        assert_eq!(passkey.calls.get(), 0, "an OS answer never falls back");
        assert!(os.asked.borrow().iter().all(|r| r == approval_reason(kind)));
    }
}

#[test]
fn without_os_presence_a_fresh_passkey_assertion_is_the_presence() {
    // Linux, or a machine with no device password: one passkey prompt per approval.
    let os = Scripted::new(&[Presence::Unavailable; 4]);
    let passkey = Scripted::new(&[
        Presence::Verified,
        Presence::Verified,
        Presence::Denied,
        Presence::Unavailable,
    ]);
    let tx = IntentKind::Transaction;
    assert_eq!(gate_approval(tx, &os, &passkey), Ok(()));
    assert_eq!(
        gate_approval(tx, &os, &passkey),
        Ok(()),
        "a second approval asks again"
    );
    assert_eq!(
        gate_approval(tx, &os, &passkey),
        Err(ApprovalRefused::PresenceDenied)
    );
    assert_eq!(
        gate_approval(tx, &os, &passkey),
        Err(ApprovalRefused::PresenceUnavailable)
    );
    assert_eq!((os.calls.get(), passkey.calls.get()), (4, 4));
}

#[test]
fn this_build_knows_its_platform() {
    let p = Platform::current();
    let expected = if cfg!(target_os = "macos") {
        Platform::MacOs
    } else if cfg!(target_os = "windows") {
        Platform::Windows
    } else {
        Platform::Linux
    };
    assert_eq!(p, expected);
    let default = resume_policy(p, false);
    match p {
        Platform::MacOs | Platform::Windows => assert_eq!(default, ResumePolicy::Presence),
        Platform::Linux => assert_eq!(default, ResumePolicy::PasskeySignIn),
    }
}

#[test]
fn message_signatures_are_not_money_path() {
    let check = Scripted::new(&[]);
    assert_eq!(
        gate_approval(IntentKind::PersonalSign, &check, &check),
        Ok(())
    );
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
