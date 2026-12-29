//! MINT-062: registering the device's membership commitment with identity. Red first: written
//! against the route contract (citrate-identity src/attestor/stark-routes.ts) before the module.
use super::*;
use crate::custody::{CustodyError, Keyring};
use crate::lanes::l0::membership_stark::SeedStore;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex as StdMutex;

const OURS: &str = "0x0000000100000002000000030000000400000005000000060000000700000008000000090000000a0000000b0000000c";
const OTHER: &str = "0x0000000d0000000e0000000f00000010000000110000001200000013000000140000001500000016000000170000000c";
const ATTESTOR: &str = "0x00000000000000000000000000000000000a7e57";

fn view_json(status: &str, commitment: &str, kyc: &str, extra: Value) -> String {
    let mut v = json!({
        "status": status,
        "commitment": commitment,
        "attestor": ATTESTOR,
        "scope": 1,
        "kycStatus": kyc,
        "kycExpiresAt": 1_900_000_000_000u64,
    });
    if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
        for (k, x) in e {
            o.insert(k.clone(), x.clone());
        }
    }
    v.to_string()
}

fn refused(status: u16, code: &str) -> CodedError {
    CodedError {
        error: AuthError::Rejected(status),
        code: Some(code.to_string()),
    }
}

/// Every sentence a member can see from this module, for the copy rules.
fn all_messages() -> Vec<String> {
    let mut out = vec![];
    for (status, code) in [
        (400, "invalid_commitment"),
        (400, "invalid_request"),
        (413, "body_too_large"),
        (403, "kyc_not_verified"),
        (403, "kyc_expired"),
        (403, "not_adult"),
        (403, "no_person"),
        (403, "person_revoked"),
        (403, "client_not_permitted"),
        (403, "membership_not_paid"),
        (403, "something_new"),
        (409, "commitment_in_use"),
        (409, "commitment_already_registered"),
        (409, "person_has_other_account"),
        (429, "too_many_requests"),
        (429, "rotate_too_soon"),
        (503, "stark_attestor_starting"),
        (503, "stark_attestor_unconfigured"),
        (503, "attestor_halted"),
        (503, "other"),
        (502, "chain_or_store_unavailable"),
        (500, "x"),
        (404, "route_not_found"),
    ] {
        out.push(register_error(refused(status, code), true));
        out.push(register_error(refused(status, code), false));
    }
    for e in [
        AuthError::NotSignedIn,
        AuthError::Unauthorized,
        AuthError::Network,
    ] {
        out.push(register_error(CodedError::bare(e), true));
    }
    for (s, k) in [
        ("queued", "verified"),
        ("committed", "verified"),
        ("committed", "kyc_expired"),
        ("committed", "no_person"),
        ("revoked", "person_revoked"),
    ] {
        out.push(
            read_view(&view_json(s, OURS, k, json!({"leafIndex": 4})), OURS)
                .expect("view")
                .message,
        );
    }
    out.push(
        read_view(&view_json("queued", OTHER, "verified", json!({})), OURS)
            .expect("view")
            .message,
    );
    if let Err(r) = status_coded(Some(OURS), |_| Err(refused(404, "route_not_found"))) {
        out.push(r.message);
    }
    out
}

// ------------------------------------------------------------------------------ the body

#[test]
fn the_body_is_the_commitment_and_nothing_else() {
    let body = register_body(OURS).expect("body");
    let v: Value = serde_json::from_str(&body).expect("json");
    let o = v.as_object().expect("object");
    assert_eq!(o.len(), 1, "one field: {body}");
    assert_eq!(o["commitment"], OURS);
    assert!(!body.contains("replace"), "never asks for a renewal");
    // Upper-case hex is sent canonical (identity lower-cases; the answer is compared either way).
    let up = format!("0x{}", OURS[2..].to_ascii_uppercase());
    assert_eq!(register_body(&up).expect("body"), body);
    for bad in [
        "",
        "0x",
        "0x12",
        &OURS[2..],
        &format!("{OURS}00"),
        &format!("0x{}", "zz".repeat(48)),
    ] {
        assert!(register_body(bad).is_err(), "{bad}");
    }
}

#[derive(Default)]
struct MemKeyring {
    store: StdMutex<HashMap<String, Vec<u8>>>,
}

impl Keyring for MemKeyring {
    fn get(&self, account: &str) -> std::result::Result<Option<Vec<u8>>, CustodyError> {
        Ok(self.store.lock().expect("lock").get(account).cloned())
    }
    fn set(&self, account: &str, secret: &[u8]) -> std::result::Result<(), CustodyError> {
        self.store
            .lock()
            .expect("lock")
            .insert(account.to_string(), secret.to_vec());
        Ok(())
    }
    fn delete(&self, account: &str) -> std::result::Result<(), CustodyError> {
        self.store.lock().expect("lock").remove(account);
        Ok(())
    }
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("stark-register-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("dir");
    d
}

/// The device secret never leaves: with a real sealed identity, the one request the
/// registration makes carries exactly the public commitment, and no encoding of the seed.
#[test]
fn the_device_secret_never_leaves_only_the_commitment_is_sent() {
    let dir = tmp("secret");
    let keyring = MemKeyring::default();
    let store = SeedStore::new(dir.join("membership"), &keyring);
    store.create().expect("identity");
    let commitment = store.view().expect("view").commitment.expect("commitment");
    let seed = store.open().expect("open").expect("seed");
    let raw = *seed.expose_for_sealing();
    drop(seed);
    let encodings = [
        hex::encode(raw),
        hex::encode(raw).to_uppercase(),
        format!("{:?}", raw.to_vec()),
        serde_json::to_string(&raw.to_vec()).expect("json"),
    ];

    let mut sent: Vec<(String, String)> = vec![];
    let answer = view_json("queued", &commitment, "verified", json!({}));
    let view = register_with(Some(&commitment), |path, body| {
        sent.push((path.to_string(), body.to_string()));
        Ok(answer.clone())
    })
    .expect("registered");
    assert_eq!(view.state, RegistrationState::Queued);
    assert_eq!(sent.len(), 1, "one request");
    assert_eq!(sent[0].0, COMMITMENT_PATH);
    let v: Value = serde_json::from_str(&sent[0].1).expect("json");
    assert_eq!(
        v,
        json!({ "commitment": commitment }),
        "only the commitment"
    );
    for e in &encodings {
        assert!(!sent[0].1.contains(e.as_str()), "the seed was sent");
        let wire = serde_json::to_string(&view).expect("json");
        assert!(!wire.contains(e.as_str()), "the seed reached the webview");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Source check: the two commands take only the app handle, return the public view, and reach
/// the seed only through the public identity view (never `open`).
#[test]
fn the_commands_take_no_argument_and_read_only_the_public_view() {
    let src = include_str!("membership_stark_register.rs");
    let mut n = 0;
    for chunk in src.split("#[tauri::command]").skip(1) {
        n += 1;
        let sig = &chunk[..chunk.find('{').expect("body")];
        let flat: String = sig.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(
            flat.contains("(app:tauri::AppHandle)") || flat.contains("(app:tauri::AppHandle,)"),
            "a command takes more than the app handle: {sig}"
        );
        // The refusal carries the member's sentence and whether the card should stop asking.
        assert!(
            sig.contains("Result<RegistrationView, RegistrationRefusal>"),
            "{sig}"
        );
        let body = &chunk[chunk.find('{').expect("body")..];
        let body = &body[..body.find("\n}\n").expect("end")];
        assert!(
            body.contains("membership_stark::identity_with_app"),
            "{body}"
        );
        for bad in ["open(", "expose_for_sealing", "secret()", "MemberSeed"] {
            assert!(!body.contains(bad), "a command touches {bad}");
        }
    }
    assert_eq!(n, 2, "register and registration");
    let ms = include_str!("membership_stark.rs");
    let helper = &ms[ms.find("pub(crate) fn identity_with_app").expect("helper")..];
    let helper = &helper[..helper.find("\n}\n").expect("end")];
    assert!(helper.contains("s.view()"), "{helper}");
}

#[test]
fn the_commands_are_registered_and_permitted() {
    let registry = crate::commands::registry_source();
    let acl = crate::commands::acl_source();
    for c in ["membership_stark_register", "membership_stark_registration"] {
        assert!(
            registry.contains(&format!("membership_stark_register::{c}")),
            "{c} is not registered"
        );
        assert!(acl.contains(&format!("\"{c}\"")), "{c} is not permitted");
    }
}

// ------------------------------------------------------------------------------ 2xx answers

#[test]
fn queued_is_registered_but_not_ready_to_mint() {
    let v = register_with(Some(OURS), |_, _| {
        Ok(view_json("queued", OURS, "verified", json!({})))
    })
    .expect("ok");
    assert_eq!(v.state, RegistrationState::Queued);
    assert!(!v.mint_ready);
    assert_eq!(v.attestor.as_deref(), Some(ATTESTOR));
    assert_eq!(v.kyc_status.as_deref(), Some("verified"));
    assert_eq!(v.kyc_expires_at, Some(1_900_000_000_000));
    assert!(v.message.contains("waiting to be added"), "{}", v.message);
}

#[test]
fn committed_with_a_current_verification_is_ready_to_mint() {
    let extra = json!({"leafIndex": 7, "root": "0x01", "siblings": ["0x02"], "pathIndex": 7});
    let v = register_with(Some(OURS), |_, _| {
        Ok(view_json(
            "committed",
            &OURS.to_ascii_uppercase().replacen("0X", "0x", 1),
            "verified",
            extra.clone(),
        ))
    })
    .expect("ok");
    assert_eq!(v.state, RegistrationState::Committed);
    assert!(v.mint_ready);
    assert_eq!(v.leaf_index, Some(7));
    assert!(v.message.contains("member 7"), "{}", v.message);
    assert!(
        v.message.contains("prove membership and prepare the mint"),
        "{}",
        v.message
    );
    // The path is not passed to the webview: the mint rebuilds the tree from the chain.
    let wire = serde_json::to_string(&v).expect("json");
    assert!(!wire.contains("siblings"), "{wire}");
}

#[test]
fn committed_without_a_current_verification_is_not_ready() {
    for (k, says) in [
        ("kyc_expired", "expired"),
        ("no_person", "one-person check"),
        ("person_revoked", "no longer active"),
        ("kyc_not_verified", "not verified"),
        ("not_adult", "verified adult"),
    ] {
        let v = read_view(
            &view_json("committed", OURS, k, json!({"leafIndex": 3})),
            OURS,
        )
        .expect("ok");
        assert_eq!(v.state, RegistrationState::Committed, "{k}");
        assert!(!v.mint_ready, "{k}");
        assert!(
            v.message.contains("needs a current verification"),
            "{k}: {}",
            v.message
        );
        assert!(v.message.contains(says), "{k}: {}", v.message);
    }
    // An unknown standing is not taken as verified.
    let v = read_view(&view_json("committed", OURS, "maybe", json!({})), OURS).expect("ok");
    assert!(!v.mint_ready);
    assert_eq!(v.kyc_status, None);
}

#[test]
fn revoked_says_so() {
    let v = read_view(
        &view_json("revoked", OURS, "person_revoked", json!({})),
        OURS,
    )
    .expect("ok");
    assert_eq!(v.state, RegistrationState::Revoked);
    assert!(!v.mint_ready);
    assert!(
        v.message.contains("removed from the member tree"),
        "{}",
        v.message
    );
}

#[test]
fn a_post_answer_for_another_commitment_is_refused() {
    let e = register_with(Some(OURS), |_, _| {
        Ok(view_json(
            "committed",
            OTHER,
            "verified",
            json!({"leafIndex": 1}),
        ))
    })
    .expect_err("another commitment");
    assert!(e.contains("different membership identity"), "{e}");
}

#[test]
fn a_malformed_answer_is_refused() {
    for body in [
        "not json".to_string(),
        "{}".to_string(),
        json!({"status": "queued", "commitment": "0x12", "attestor": ATTESTOR}).to_string(),
        json!({"status": "minted", "commitment": OURS, "attestor": ATTESTOR}).to_string(),
        json!({"status": "queued", "commitment": OURS}).to_string(),
        json!({"status": "committed", "commitment": OURS, "attestor": "0x12", "kycStatus": "verified"}).to_string(),
    ] {
        let e = register_with(Some(OURS), |_, _| Ok(body.clone())).expect_err("malformed");
        assert!(e.contains("does not understand"), "{body}: {e}");
    }
}

#[test]
fn no_identity_on_this_device_sends_nothing() {
    let mut called = false;
    let e = register_with(None, |_, _| {
        called = true;
        Ok(String::new())
    })
    .expect_err("no identity");
    assert!(!called);
    assert!(e.contains("Create your membership identity"), "{e}");
    let v = status_with(None, |_| {
        called = true;
        Ok(String::new())
    })
    .expect("none");
    assert!(!called);
    assert_eq!(v.state, RegistrationState::None);
}

// ------------------------------------------------------------------------------ refusals

#[test]
fn every_refusal_has_its_own_remedy() {
    let cases: [(CodedError, &str); 25] = [
        (
            CodedError::bare(AuthError::NotSignedIn),
            "Sign in to your Citrate identity first",
        ),
        (
            CodedError::bare(AuthError::Unauthorized),
            "sign-in has expired",
        ),
        (
            CodedError::bare(AuthError::Network),
            "could not reach Citrate's identity service",
        ),
        (refused(400, "invalid_commitment"), "well formed"),
        (refused(400, "invalid_request"), "well formed"),
        (refused(413, "body_too_large"), "well formed"),
        (refused(403, "kyc_not_verified"), "not verified yet"),
        (refused(403, "kyc_expired"), "has expired"),
        (refused(403, "not_adult"), "verified adult"),
        (refused(403, "no_person"), "one-person check"),
        (refused(403, "person_revoked"), "no longer active"),
        (refused(403, "client_not_permitted"), "Update Citrate Core"),
        (refused(403, "membership_not_paid"), "paid membership"),
        (
            refused(403, "new_code"),
            "verification is complete and current",
        ),
        (refused(409, "commitment_in_use"), "already in use"),
        (
            refused(409, "commitment_already_registered"),
            "from another device or an earlier install",
        ),
        (
            refused(409, "person_has_other_account"),
            "another Citrate account",
        ),
        (refused(429, "too_many_requests"), "Wait an hour"),
        (refused(429, "rotate_too_soon"), "changed recently"),
        (refused(503, "stark_attestor_starting"), "starting up"),
        (refused(503, "stark_attestor_unconfigured"), "not open"),
        (refused(503, "attestor_halted"), "paused"),
        (
            CodedError::bare(AuthError::Rejected(503)),
            "not available right now",
        ),
        (
            refused(502, "chain_or_store_unavailable"),
            "trying again is safe",
        ),
        (refused(500, "boom"), "answered 500"),
    ];
    for (err, says) in cases {
        let label = format!("{err:?}");
        let e = register_with(Some(OURS), move |_, _| Err(err)).expect_err("refused");
        assert!(e.contains(says), "{label}: {e}");
        let network = label.contains("Network");
        let retry = label.contains("502");
        if !network && !retry {
            assert!(e.ends_with("Nothing was registered."), "{label}: {e}");
        }
    }
}

#[test]
fn a_status_read_maps_404_to_not_registered_and_another_commitment_to_elsewhere() {
    let mut asked = vec![];
    let v = status_with(Some(OURS), |p| {
        asked.push(p.to_string());
        // identity's own answer for "no commitment for this member".
        Err(refused(404, "not_found"))
    })
    .expect("none");
    assert_eq!(asked, vec![COMMITMENT_PATH.to_string()]);
    assert_eq!(v.state, RegistrationState::None);
    assert!(!v.mint_ready);

    let v = status_with(Some(OURS), |_| {
        Ok(view_json(
            "committed",
            OTHER,
            "verified",
            json!({"leafIndex": 2}),
        ))
    })
    .expect("elsewhere");
    assert_eq!(v.state, RegistrationState::Elsewhere);
    assert!(!v.mint_ready, "never mint against another device's leaf");
    assert!(v.message.contains("another device"), "{}", v.message);

    let v = status_with(Some(OURS), |_| {
        Ok(view_json(
            "committed",
            OURS,
            "verified",
            json!({"leafIndex": 2}),
        ))
    })
    .expect("on chain");
    assert!(v.mint_ready);

    let e = status_with(Some(OURS), |_| Err(refused(503, "stark_attestor_starting")))
        .expect_err("starting");
    assert!(e.contains("starting up"), "{e}");
    assert!(
        !e.contains("Nothing was registered"),
        "a read registers nothing either way: {e}"
    );
}

// ------------------------------------------------------------------------------ copy rules

/// Member copy: no em or en dashes, no token or reward language, no claim of what a later
/// release does.
#[test]
fn the_member_copy_follows_the_writing_rules() {
    for m in all_messages() {
        assert!(
            !m.contains('\u{2014}') && !m.contains('\u{2013}'),
            "dash: {m}"
        );
        let lower = m.to_lowercase();
        for bad in [
            "token",
            "reward",
            "salt",
            "earn",
            "airdrop",
            "yield",
            "dogfood",
            "will be able",
        ] {
            assert!(!lower.contains(bad), "{bad}: {m}");
        }
    }
}

#[test]
fn a_rate_limited_status_read_does_not_talk_about_registering() {
    // identity limits status reads (120 per member per hour) apart from registrations (6). A
    // limited READ sent nothing, so its sentence must not say a registration was refused.
    let read = register_error(refused(429, "too_many_requests"), false);
    assert!(
        read.contains("asked Citrate about your registration"),
        "{read}"
    );
    assert!(read.contains("nothing needs to be redone"), "{read}");
    assert!(!read.contains("Nothing was registered"), "{read}");
    let posted = register_error(refused(429, "too_many_requests"), true);
    assert!(
        posted.contains("Too many registration requests"),
        "{posted}"
    );
    assert!(posted.contains("Nothing was registered"), "{posted}");
    // Through the status path, as the card's poll sees it.
    let got = status_with(Some(OURS), |_| Err(refused(429, "too_many_requests")));
    assert_eq!(got, Err(read));
}

// ------------------------------------------------------------------------------ 0.6.2 follow-up

/// M4: "not registered" is only identity's own 404. A 404 from anything else (a proxy, a build
/// without the route) says nothing about the member, so the card must not offer Register on it.
#[test]
fn only_identitys_own_404_means_not_registered() {
    let none = status_with(Some(OURS), |_| Err(refused(404, NOT_FOUND_CODE))).expect("none");
    assert_eq!(none.state, RegistrationState::None);
    assert_eq!(none.message, "Not registered with Citrate yet.");

    for other in [
        CodedError::bare(AuthError::Rejected(404)),
        refused(404, "route_not_found"),
        refused(404, "no_such_app"),
    ] {
        let got = status_coded(Some(OURS), |_| Err(other));
        let r = got.expect_err("a 404 that is not identity's own is not a standing");
        assert!(
            r.message.contains("could not read your registration"),
            "{}",
            r.message
        );
        assert!(
            r.message.contains("Nothing on this device changed"),
            "{}",
            r.message
        );
        assert!(!r.message.contains("Not registered"), "{}", r.message);
        // It may pass (a deploy in progress): the poll goes on.
        assert_eq!(r.stop, None);
    }
    // With no identity on this device nothing is asked and nothing is registered.
    let mut asked = 0;
    let v = status_coded(None, |_| {
        asked += 1;
        Err(CodedError::bare(AuthError::Network))
    })
    .expect("none");
    assert_eq!((asked, v.state), (0, RegistrationState::None));
    // A registration posted to a route that is not there has its own sentence.
    let posted = register_error(CodedError::bare(AuthError::Rejected(404)), true);
    assert!(posted.contains("could not find"), "{posted}");
    assert!(posted.contains("Nothing was registered"), "{posted}");
}

/// M2: a refusal that asking again cannot change says so in a machine field, so the card's poll
/// stops on it; one that may pass by itself does not.
#[test]
fn a_refusal_says_whether_asking_again_can_change_it() {
    let stops: [(CodedError, Stop); 7] = [
        (CodedError::bare(AuthError::Unauthorized), Stop::SignIn),
        (CodedError::bare(AuthError::NotSignedIn), Stop::SignIn),
        (refused(401, "invalid_token"), Stop::SignIn),
        (refused(429, "too_many_requests"), Stop::RateLimit),
        (refused(429, "rotate_too_soon"), Stop::RateLimit),
        (refused(403, "client_not_permitted"), Stop::NotPermitted),
        (refused(403, "membership_not_paid"), Stop::NotPaid),
    ];
    for (e, want) in stops {
        assert_eq!(stop_of(&e), Some(want), "{e:?}");
    }
    for e in [
        CodedError::bare(AuthError::Network),
        refused(502, "chain_or_store_unavailable"),
        refused(503, "stark_attestor_starting"),
        refused(500, "x"),
        refused(403, "kyc_expired"),
        refused(404, "not_found"),
    ] {
        assert_eq!(stop_of(&e), None, "{e:?}");
    }
    // Through the status path, as the card's poll sees it: the sentence and the field together.
    let r = status_coded(Some(OURS), |_| {
        Err(CodedError::bare(AuthError::Unauthorized))
    })
    .expect_err("refused");
    assert_eq!(r.stop, Some(Stop::SignIn));
    assert!(r.message.contains("Sign in again"), "{}", r.message);
    let r =
        status_coded(Some(OURS), |_| Err(refused(429, "too_many_requests"))).expect_err("refused");
    assert_eq!(r.stop, Some(Stop::RateLimit));
    assert!(
        r.message.contains("Check again in an hour"),
        "{}",
        r.message
    );
    // And through the register path.
    let r = register_coded(Some(OURS), |_, _| Err(refused(429, "too_many_requests")))
        .expect_err("refused");
    assert_eq!(r.stop, Some(Stop::RateLimit));
    assert!(
        r.message.contains("Nothing was registered"),
        "{}",
        r.message
    );
    // A malformed answer is not a reason to stop.
    let r = status_coded(Some(OURS), |_| Ok("{}".into())).expect_err("malformed");
    assert_eq!(r.stop, None);
}

/// The wire shape the card reads (`toRegistrationError` in src/identity/starkRegister.ts).
#[test]
fn a_refusal_reaches_the_card_as_a_sentence_and_a_stop_word() {
    let r = register_refusal(CodedError::bare(AuthError::Unauthorized), false);
    assert_eq!(
        serde_json::to_value(&r).expect("json"),
        json!({
            "message": "Your Citrate sign-in has expired. Sign in again, then try again.",
            "stop": "sign-in"
        })
    );
    let r = register_refusal(refused(429, "too_many_requests"), false);
    assert_eq!(
        serde_json::to_value(&r).expect("json")["stop"],
        "rate-limit"
    );
    let r = register_refusal(refused(403, "client_not_permitted"), true);
    assert_eq!(
        serde_json::to_value(&r).expect("json")["stop"],
        "not-permitted"
    );
    let r = register_refusal(refused(403, "membership_not_paid"), true);
    assert_eq!(serde_json::to_value(&r).expect("json")["stop"], "not-paid");
    let r = RegistrationRefusal::from("internal: managed state unavailable".to_string());
    assert_eq!(serde_json::to_value(&r).expect("json")["stop"], Value::Null);
    // The old and the coded paths say the same sentence.
    assert_eq!(
        status_with(Some(OURS), |_| Err(refused(503, "attestor_halted"))).expect_err("old"),
        status_coded(Some(OURS), |_| Err(refused(503, "attestor_halted")))
            .expect_err("coded")
            .message
    );
}
