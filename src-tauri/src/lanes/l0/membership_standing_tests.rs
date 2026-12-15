//! Tests for the member's own membership standing (L0-WP29, owner decision D4): identity's
//! answers are read strictly (an unknown answer is unknown, never a guess), every standing has
//! one plain sentence with a next step, and a sponsor `kyc_refused` is told as the member's own
//! reason with the sponsor's code kept in the details field only.

use std::cell::RefCell;

use serde_json::{json, Value};

use super::*;
use crate::lanes::l0::aa_client::{AaError, Service};
use crate::oidc::{AuthError, CodedError, CodedResult};
use crate::rpc::{RpcClient, RpcError, RpcTransport};

const ACCOUNT: [u8; 20] = [0xa1; 20];
const SBT: &str = "0xb35848ea81b1070849641d382b6052b486c7ad3c";

fn ok(v: Value) -> Result<String, AuthError> {
    Ok(v.to_string())
}

/// An answer as the coded read gives it, with no refusal code.
fn coded(got: Result<String, AuthError>) -> CodedResult<String> {
    got.map_err(CodedError::bare)
}

/// identity's refusal with its `{"error": code}`.
fn refused(status: u16, code: &str) -> CodedResult<String> {
    Err(CodedError {
        error: AuthError::Rejected(status),
        code: Some(code.to_string()),
    })
}

/// A verified member whose account is registered: every later test changes one thing.
fn verified() -> Facts {
    Facts {
        signed_in: true,
        kyc: Kyc::Verified,
        member_key: Some(true),
        account: Binding::Bound,
        deployed: Some(true),
        commitment: Commitment::Committed,
        minted: Some(true),
    }
}

fn code(f: &Facts, scope: Scope) -> Option<&'static str> {
    copy_for(f, scope).map(|c| c.code)
}

// ------------------------------------------------------------------------------ reading identity

#[test]
fn every_kyc_state_identity_names_is_read() {
    let cases = [
        ("not_started", Kyc::NotStarted),
        ("started", Kyc::Started),
        ("pending", Kyc::Pending),
        ("needs_review", Kyc::NeedsReview),
        ("rejected", Kyc::Rejected),
        ("revoked", Kyc::Revoked),
        ("kyc_expired", Kyc::Expired),
        ("not_adult", Kyc::NotAdult),
        ("no_person", Kyc::NoPerson),
        ("person_revoked", Kyc::PersonRevoked),
        ("verified", Kyc::Verified),
    ];
    for (wire, want) in cases {
        let (signed_in, kyc, account) = read_standing(ok(json!({ "kyc": wire })));
        assert!(signed_in);
        assert_eq!(kyc, want, "{wire}");
        assert_eq!(account, Binding::Unknown, "no account in the answer");
    }
}

#[test]
fn the_account_word_is_read_and_anything_else_is_unknown() {
    for (wire, want) in [
        ("bound", Binding::Bound),
        ("not_bound", Binding::NotBound),
        ("conflict", Binding::Conflict),
        ("something_new", Binding::Unknown),
    ] {
        let (_, kyc, account) = read_standing(ok(json!({ "kyc": "verified", "account": wire })));
        assert_eq!(kyc, Kyc::Verified);
        assert_eq!(account, want, "{wire}");
    }
}

#[test]
fn an_identity_service_without_the_route_is_unknown_never_a_guess() {
    // An older identity (404, 405), the route off (503), an outage, a body Core cannot read, a
    // state Core does not know: all unknown, and the member still counts as signed in.
    let answers = [
        Err(AuthError::Rejected(404)),
        Err(AuthError::Rejected(405)),
        Err(AuthError::Rejected(503)),
        Err(AuthError::Rejected(502)),
        Err(AuthError::Rejected(429)),
        Err(AuthError::Network),
        Err(AuthError::Unavailable),
        Ok("<html>not json</html>".to_string()),
        ok(json!({ "kyc": "a_state_from_the_future" })),
        ok(json!({ "status": "verified" })),
        ok(json!({ "kyc": 7 })),
    ];
    for got in answers {
        let shown = format!("{got:?}");
        let (signed_in, kyc, account) = read_standing(got);
        assert!(signed_in, "{shown}");
        assert_eq!(kyc, Kyc::Unknown, "{shown}");
        assert_eq!(account, Binding::Unknown, "{shown}");
    }
}

#[test]
fn a_missing_or_ended_session_is_signed_out() {
    for got in [Err(AuthError::NotSignedIn), Err(AuthError::Unauthorized)] {
        let (signed_in, kyc, _) = read_standing(got);
        assert!(!signed_in);
        assert_eq!(kyc, Kyc::Unknown);
    }
}

#[test]
fn the_commitment_answer_is_read_strictly() {
    assert_eq!(
        read_commitment(coded(ok(
            json!({ "status": "queued", "kycStatus": "verified" })
        ))),
        Commitment::Queued
    );
    assert_eq!(
        read_commitment(coded(ok(json!({ "status": "committed" })))),
        Commitment::Committed
    );
    assert_eq!(
        read_commitment(coded(ok(json!({ "status": "revoked" })))),
        Commitment::Revoked
    );
    assert_eq!(
        read_commitment(refused(404, NOT_FOUND_CODE)),
        Commitment::None
    );
    // The attestor off or starting (503), an outage, an unreadable answer: unknown, not "none".
    for got in [
        coded(Err(AuthError::Rejected(503))),
        coded(Err(AuthError::Rejected(502))),
        coded(Err(AuthError::Network)),
        coded(Ok("nope".to_string())),
        coded(ok(json!({ "status": "minted" }))),
    ] {
        assert_eq!(read_commitment(got), Commitment::Unknown);
    }
}

/// REV-SEND follow-up (#1811's rule, kept by #1785 on the registration card): a 404 that is not
/// identity's own `{"error":"not_found"}` (a proxy, an identity build without the route) says
/// nothing about the member's commitment, so the Wallet line must not say "register".
#[test]
fn a_404_that_is_not_identitys_own_is_not_no_commitment() {
    for got in [
        coded(Err(AuthError::Rejected(404))),
        refused(404, "route_not_found"),
        refused(404, "no_such_app"),
        // identity's own code on another status is not the "none registered" answer either.
        refused(410, NOT_FOUND_CODE),
    ] {
        assert_eq!(read_commitment(got), Commitment::Unknown);
    }
    assert_eq!(
        read_commitment(refused(404, NOT_FOUND_CODE)),
        Commitment::None
    );
}

#[test]
fn the_standing_path_names_this_devices_account_or_nothing() {
    assert_eq!(standing_path(None), "/membership/standing");
    assert_eq!(
        standing_path(Some(&ACCOUNT)),
        format!("/membership/standing/0x{}", "a1".repeat(20))
    );
    // No query string: the session call accepts a plain path only.
    assert!(!standing_path(Some(&ACCOUNT)).contains('?'));
}

// ------------------------------------------------------------------------------ the chain read

/// A chain that answers `balanceOf` with one word, or fails.
struct Sbt {
    answer: Option<String>,
    seen: RefCell<Vec<Value>>,
}

impl RpcTransport for Sbt {
    fn call(&self, body: Value) -> Result<Value, RpcError> {
        self.seen.borrow_mut().push(body.clone());
        match &self.answer {
            Some(a) => Ok(json!({ "jsonrpc": "2.0", "id": body["id"], "result": a })),
            None => Err(RpcError::Transport("down".into())),
        }
    }
}

fn minted_with(answer: Option<&str>) -> (Option<bool>, Vec<Value>) {
    let rpc = RpcClient::with_transport(Sbt {
        answer: answer.map(str::to_string),
        seen: RefCell::new(vec![]),
    });
    let out = read_minted(&rpc, SBT, &ACCOUNT);
    let seen = rpc.transport().seen.borrow().clone();
    (out, seen)
}

#[test]
fn minted_is_balance_of_the_member_account_on_the_membership_contract() {
    let (out, seen) = minted_with(Some(&format!("0x{:064x}", 1)));
    assert_eq!(out, Some(true));
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0]["method"], "eth_call");
    assert_eq!(seen[0]["params"][0]["to"], SBT);
    assert_eq!(
        seen[0]["params"][0]["data"],
        format!("0x70a08231{}{}", "00".repeat(12), "a1".repeat(20))
    );
    assert_eq!(minted_with(Some(&format!("0x{:064x}", 0))).0, Some(false));
}

#[test]
fn a_chain_that_does_not_answer_is_not_read_never_not_minted() {
    assert_eq!(minted_with(None).0, None);
    assert_eq!(minted_with(Some("0x")).0, None);
}

// ------------------------------------------------------------------------------ the one mapping

#[test]
fn each_kyc_standing_has_its_own_sentence_and_next_step_in_both_scopes() {
    let cases = [
        (Kyc::NotStarted, "kyc_not_started", "not been verified"),
        (Kyc::Started, "kyc_started", "not finished"),
        (Kyc::Pending, "kyc_pending", "being checked"),
        (Kyc::NeedsReview, "kyc_needs_review", "still in review"),
        (Kyc::Rejected, "kyc_rejected", "not accepted"),
        (Kyc::Revoked, "kyc_revoked", "withdrawn"),
        (Kyc::Expired, "kyc_expired", "expired"),
        (Kyc::NotAdult, "kyc_not_adult", "date of birth"),
        (Kyc::NoPerson, "kyc_no_person", "one person check"),
        (
            Kyc::PersonRevoked,
            "kyc_person_revoked",
            "one person record",
        ),
    ];
    let mut seen = std::collections::HashSet::new();
    for (kyc, want_code, phrase) in cases {
        for scope in [Scope::Sponsor, Scope::Membership] {
            let c = copy_for(&Facts { kyc, ..verified() }, scope).expect("a sentence");
            assert_eq!(c.code, want_code);
            assert!(c.text.contains(phrase), "{want_code} says {phrase}");
            assert!(
                c.next.is_some_and(|n| !n.is_empty()),
                "{want_code} has a next step"
            );
            assert!(!c.ok);
        }
        assert!(seen.insert(want_code), "{want_code} is used once");
    }
}

#[test]
fn the_next_step_for_a_fixable_verification_is_to_verify_again() {
    for kyc in [Kyc::Rejected, Kyc::Expired, Kyc::NotAdult, Kyc::NoPerson] {
        let c = copy_for(&Facts { kyc, ..verified() }, Scope::Sponsor).expect("a sentence");
        assert!(c.next.is_some_and(|n| n.starts_with("Verify again")));
    }
    let c = copy_for(
        &Facts {
            kyc: Kyc::Rejected,
            ..verified()
        },
        Scope::Sponsor,
    )
    .expect("copy");
    assert!(c.next.is_some_and(|n| n.contains("readable document")));
    // In review: nothing for the member to do, and the sentence says so.
    let c = copy_for(
        &Facts {
            kyc: Kyc::NeedsReview,
            ..verified()
        },
        Scope::Sponsor,
    )
    .expect("copy");
    assert!(c
        .next
        .is_some_and(|n| n.contains("do not need to do anything")));
}

#[test]
fn signed_out_comes_first() {
    let f = Facts {
        signed_in: false,
        ..Facts::UNREAD
    };
    assert_eq!(code(&f, Scope::Sponsor), Some("signed_out"));
    assert_eq!(code(&f, Scope::Membership), Some("signed_out"));
}

#[test]
fn an_unknown_standing_has_no_sentence_so_the_caller_keeps_the_generic_one() {
    assert_eq!(copy_for(&Facts::UNREAD, Scope::Sponsor), None);
    assert_eq!(copy_for(&Facts::UNREAD, Scope::Membership), None);
    // Verified, but identity did not say whether the account is registered.
    let f = Facts {
        account: Binding::Unknown,
        ..verified()
    };
    assert_eq!(copy_for(&f, Scope::Sponsor), None);
}

#[test]
fn for_a_sponsor_refusal_a_verified_member_is_told_about_the_account() {
    let no_key = Facts {
        member_key: Some(false),
        account: Binding::Unknown,
        ..verified()
    };
    assert_eq!(code(&no_key, Scope::Sponsor), Some("no_member_account"));
    let unbound = Facts {
        account: Binding::NotBound,
        ..verified()
    };
    assert_eq!(code(&unbound, Scope::Sponsor), Some("account_not_bound"));
    let conflict = Facts {
        account: Binding::Conflict,
        ..verified()
    };
    assert_eq!(code(&conflict, Scope::Sponsor), Some("account_conflict"));
    // Verified and registered, and still refused: Core says what identity shows and to retry.
    // It does not invent a reason.
    assert_eq!(code(&verified(), Scope::Sponsor), Some("standing_current"));
}

#[test]
fn the_wallet_line_walks_the_way_to_a_membership_in_order() {
    let m = Scope::Membership;
    let base = Facts {
        minted: Some(false),
        ..verified()
    };
    // Registration with Citrate comes before the member account.
    let f = Facts {
        commitment: Commitment::None,
        member_key: Some(false),
        account: Binding::Unknown,
        ..base
    };
    assert_eq!(code(&f, m), Some("no_commitment"));
    let f = Facts {
        commitment: Commitment::Queued,
        ..base
    };
    assert_eq!(code(&f, m), Some("commitment_queued"));
    let f = Facts {
        commitment: Commitment::Revoked,
        ..base
    };
    assert_eq!(code(&f, m), Some("commitment_revoked"));
    // Then the account: none on this device, not registered, registered twice.
    let f = Facts {
        member_key: Some(false),
        account: Binding::Unknown,
        ..base
    };
    assert_eq!(code(&f, m), Some("no_member_account"));
    let f = Facts {
        account: Binding::NotBound,
        ..base
    };
    assert_eq!(code(&f, m), Some("account_not_bound"));
    let f = Facts {
        account: Binding::Conflict,
        ..base
    };
    assert_eq!(code(&f, m), Some("account_conflict"));
    // Then the network: not deployed, not minted, minted.
    let f = Facts {
        deployed: Some(false),
        ..base
    };
    assert_eq!(code(&f, m), Some("account_not_deployed"));
    assert_eq!(code(&base, m), Some("not_minted"));
    let c = copy_for(&verified(), m).expect("copy");
    assert_eq!(c.code, "member");
    assert!(c.ok);
    assert_eq!(c.next, None);
}

#[test]
fn the_wallet_line_says_nothing_it_did_not_read() {
    let m = Scope::Membership;
    // The chain was not read: Core does not say "not minted".
    let f = Facts {
        deployed: None,
        minted: None,
        ..verified()
    };
    assert_eq!(copy_for(&f, m), None);
    let f = Facts {
        deployed: Some(true),
        minted: None,
        ..verified()
    };
    assert_eq!(copy_for(&f, m), None);
    // The registration was not read (the attestor is off): Core does not say "mint".
    let f = Facts {
        commitment: Commitment::Unknown,
        minted: Some(false),
        ..verified()
    };
    assert_eq!(copy_for(&f, m), None);
    // A minted member whose verification expired is told about the verification.
    let f = Facts {
        kyc: Kyc::Expired,
        ..verified()
    };
    assert_eq!(code(&f, m), Some("kyc_expired"));
}

/// Every sentence and next step the mapping can produce.
fn all_copy() -> Vec<StandingCopy> {
    let kycs = [
        Kyc::NotStarted,
        Kyc::Started,
        Kyc::Pending,
        Kyc::NeedsReview,
        Kyc::Rejected,
        Kyc::Revoked,
        Kyc::Expired,
        Kyc::NotAdult,
        Kyc::NoPerson,
        Kyc::PersonRevoked,
        Kyc::Verified,
        Kyc::Unknown,
    ];
    let bindings = [
        Binding::Bound,
        Binding::NotBound,
        Binding::Conflict,
        Binding::Unknown,
    ];
    let commitments = [
        Commitment::None,
        Commitment::Queued,
        Commitment::Committed,
        Commitment::Revoked,
        Commitment::Unknown,
    ];
    let tri = [None, Some(false), Some(true)];
    let mut out: Vec<StandingCopy> = vec![];
    for signed_in in [false, true] {
        for kyc in kycs {
            for account in bindings {
                for commitment in commitments {
                    for member_key in tri {
                        for deployed in tri {
                            for minted in tri {
                                let f = Facts {
                                    signed_in,
                                    kyc,
                                    member_key,
                                    account,
                                    deployed,
                                    commitment,
                                    minted,
                                };
                                for scope in [Scope::Sponsor, Scope::Membership] {
                                    if let Some(c) = copy_for(&f, scope) {
                                        if !out.iter().any(|o| o.code == c.code) {
                                            out.push(c);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

#[test]
fn the_mapping_covers_every_standing_with_one_code_each() {
    let mut codes: Vec<&str> = all_copy().iter().map(|c| c.code).collect();
    codes.sort_unstable();
    assert_eq!(
        codes,
        vec![
            "account_conflict",
            "account_not_bound",
            "account_not_deployed",
            "commitment_queued",
            "commitment_revoked",
            "kyc_expired",
            "kyc_needs_review",
            "kyc_no_person",
            "kyc_not_adult",
            "kyc_not_started",
            "kyc_pending",
            "kyc_person_revoked",
            "kyc_rejected",
            "kyc_revoked",
            "kyc_started",
            "member",
            "no_commitment",
            "no_member_account",
            "not_minted",
            "signed_out",
            "standing_current",
        ]
    );
}

#[test]
fn the_copy_is_plain_no_dashes_no_codes_no_reward_words() {
    let banned = [
        "reward", "earn", "bonus", "payout", "airdrop", "profit", "kyc_", "sponsor:", "-32", "403",
        "404", "HTTP",
    ];
    for c in all_copy() {
        for text in [Some(c.text), c.next].into_iter().flatten() {
            assert!(
                !text.contains('\u{2014}') && !text.contains('\u{2013}'),
                "{text}"
            );
            assert!(!text.contains(" - ") && !text.contains("--"), "{text}");
            assert!(text.ends_with('.'), "a full sentence: {text}");
            assert!(
                !text.contains('(') || text.contains("(Wallet, Identity)"),
                "{text}"
            );
            let lower = text.to_lowercase();
            for word in banned {
                assert!(!lower.contains(&word.to_lowercase()), "{word} in: {text}");
            }
        }
        // Only the finished state is ok, and only it has no next step.
        assert_eq!(c.ok, c.code == "member");
        assert_eq!(c.next.is_none(), c.ok, "{}", c.code);
    }
}

// ------------------------------------------------------------------------------ refusals

fn kyc_refused() -> AaError {
    AaError::Rpc {
        service: Service::Sponsor,
        code: -32001,
        message: "kyc_refused".into(),
        retry_after_sec: None,
    }
}

#[test]
fn only_the_sponsors_kyc_code_is_a_kyc_refusal() {
    assert!(is_kyc_refusal(Some("sponsor: -32001 kyc_refused")));
    assert!(is_kyc_refusal(Some(&kyc_refused().detail())));
    assert!(!is_kyc_refusal(None));
    assert!(!is_kyc_refusal(Some("sponsor: -32001 paymaster_paused")));
    assert!(!is_kyc_refusal(Some(
        "sponsor: -32001 not_kyc_refused_at_all"
    )));
    // The bundler's gate saying the same word is not the sponsor's member rule.
    assert!(!is_kyc_refusal(Some("bundler: -32001 kyc_refused")));
    assert!(!is_kyc_refusal(Some("sponsor: unreachable: kyc_refusedx")));
}

#[test]
fn a_kyc_refused_send_reads_as_the_members_own_reason_with_the_code_in_details_only() {
    let generic = CallRefusal {
        message: "Citrate's sponsor pays for this only for a member whose identity check (KYC) is current. Nothing was signed or sent.".into(),
        detail: Some("sponsor: -32001 kyc_refused".into()),
    };
    let cases = [
        (Kyc::NeedsReview, "still in review"),
        (Kyc::Rejected, "readable document"),
        (Kyc::Expired, "has expired"),
        (Kyc::NoPerson, "one person check"),
        (Kyc::NotAdult, "date of birth"),
    ];
    for (kyc, phrase) in cases {
        let r = explain_call_refusal(generic.clone(), || Facts { kyc, ..verified() });
        assert!(r.message.contains(phrase), "the sentence says {phrase}");
        assert!(r.message.ends_with("Nothing was signed or sent."));
        assert_eq!(r.message.matches("Nothing was signed or sent").count(), 1);
        for raw in ["kyc_refused", "-32001", "sponsor:"] {
            assert!(!r.message.contains(raw), "{raw} is in the sentence");
        }
        assert_eq!(r.detail.as_deref(), Some("sponsor: -32001 kyc_refused"));
    }
    // An account that is not registered is told so, not told about KYC.
    let r = explain_call_refusal(generic.clone(), || Facts {
        account: Binding::NotBound,
        ..verified()
    });
    assert!(r
        .message
        .contains("not registered with your Citrate identity"));
    assert!(!r.message.contains("KYC"));
}

#[test]
fn an_older_identity_leaves_the_generic_sentence_as_it_was() {
    let generic = CallRefusal {
        message: "generic. Nothing was signed or sent.".into(),
        detail: Some("sponsor: -32001 kyc_refused".into()),
    };
    let (_, kyc, account) = read_standing(Err(AuthError::Rejected(404)));
    let r = explain_call_refusal(generic.clone(), || Facts {
        kyc,
        account,
        ..Facts::UNREAD
    });
    assert_eq!(r, generic);
}

#[test]
fn identity_is_not_asked_for_any_other_refusal() {
    let other = CallRefusal {
        message: "the sponsor is paused. Nothing was signed or sent.".into(),
        detail: Some("sponsor: -32001 paymaster_paused".into()),
    };
    let plain = CallRefusal::from("your member account holds 0 wei. Nothing was signed or sent.");
    for r in [other, plain] {
        let out = explain_call_refusal(r.clone(), || panic!("identity was asked"));
        assert_eq!(out, r);
    }
}

#[test]
fn a_kyc_refused_mint_reads_as_the_members_own_reason_and_the_code_is_kept_aside() {
    let e = OpRefusal::Service(kyc_refused());
    let r = explain_mint_refusal(e, || Facts {
        kyc: Kyc::NoPerson,
        ..verified()
    });
    assert!(r.message.contains("one person check"));
    assert!(r.message.ends_with("Nothing was signed or sent."));
    for raw in ["kyc_refused", "-32001", "sponsor:", "("] {
        assert!(!r.message.contains(raw), "{raw} is in the sentence");
    }
    assert_eq!(r.detail.as_deref(), Some("sponsor: -32001 kyc_refused"));
}

#[test]
fn a_mint_refusal_core_cannot_explain_is_the_refusal_it_was() {
    // Standing unknown (an older identity): the mint's own refusal (AR-L0-WP09x), sentence and
    // details as the mint card already shows them.
    let e = OpRefusal::Service(kyc_refused());
    let r = explain_mint_refusal(e.clone(), || Facts::UNREAD);
    assert_eq!(r, CallRefusal::from(e));
    assert_eq!(r.detail.as_deref(), Some("sponsor: -32001 kyc_refused"));
    // Any other refusal: identity is not asked.
    let other = OpRefusal::Other("this mint needs too much gas".into());
    let r = explain_mint_refusal(other, || panic!("identity was asked"));
    assert_eq!(
        r,
        CallRefusal::from("this mint needs too much gas. Nothing was signed or sent.")
    );
}

// ------------------------------------------------------------------------------ the view

#[test]
fn the_view_carries_the_sentence_the_facts_and_the_code_apart() {
    let f = Facts {
        kyc: Kyc::NeedsReview,
        ..verified()
    };
    let v = serde_json::to_value(view_of(f, Some("sponsor: -32001 kyc_refused".into())))
        .expect("serializes");
    assert_eq!(v["applies"], true);
    assert_eq!(v["copy"]["code"], "kyc_needs_review");
    assert_eq!(v["copy"]["ok"], false);
    assert!(v["copy"]["text"]
        .as_str()
        .is_some_and(|t| t.contains("in review")));
    assert!(v["copy"]["next"].is_string());
    assert_eq!(v["facts"]["kyc"], "needs_review");
    assert_eq!(v["facts"]["signedIn"], true);
    assert_eq!(v["facts"]["memberKey"], true);
    assert_eq!(v["facts"]["account"], "bound");
    assert_eq!(v["facts"]["commitment"], "committed");
    assert_eq!(v["detail"], "sponsor: -32001 kyc_refused");
    // The sentence never holds the code.
    assert!(!v["copy"].to_string().contains("kyc_refused"));
    // Unknown: no sentence at all, so the surface shows nothing.
    let v = serde_json::to_value(view_of(Facts::UNREAD, None)).expect("serializes");
    assert_eq!(v["copy"], Value::Null);
    assert_eq!(v["facts"]["kyc"], "unknown");
    assert_eq!(v["facts"]["minted"], Value::Null);
}
