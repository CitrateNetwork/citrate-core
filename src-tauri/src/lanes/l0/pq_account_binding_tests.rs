//! Tests for the member PQAccount's identity binding: the encoders reproduce citrate-identity's
//! own (`tests/fixtures/aa/pq-account-bind-v1.json`, generated from identity #96's account.ts and
//! config-v2.ts), and the GET/POST answers are read strictly.

use serde_json::Value;

use super::*;
use crate::lanes::l0::aa_client::AaStack;
use crate::lanes::l0::pq_member_account::{member_account, member_config, USER_SALT};
use crate::oidc::AuthError;

fn fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/aa/pq-account-bind-v1.json"
    ))
    .expect("fixture json")
}

fn hx(v: &Value) -> Vec<u8> {
    hex::decode(v.as_str().expect("hex string").trim_start_matches("0x")).expect("hex")
}

fn h20(v: &Value) -> [u8; 20] {
    hx(v).try_into().expect("20 bytes")
}

fn h32(v: &Value) -> [u8; 32] {
    hx(v).try_into().expect("32 bytes")
}

const PK_HASH: &str = "837ee9749c5976bf15efe169c04e7e8933966eac97dfbe95a89c125095cf27c9";
const COSIGNER: &str = "9858effd232b4033e47d90003d41ec34ecaeda94";

fn stack() -> AaStack {
    AaStack {
        chain_id: 40204,
        entry_point: [0xe0; 20],
        factory: [0xfa; 20],
        implementation: [0x1a; 20],
        paymaster: [0x9a; 20],
        bundler_url: "https://bundler.example/rpc".into(),
        sponsor_url: "https://bundler.example/paymaster".into(),
    }
}

fn fixture_account() -> crate::lanes::l0::pq_member_account::MemberAccount {
    let pk: [u8; 32] = hex::decode(PK_HASH).expect("hex").try_into().expect("32");
    let co: [u8; 20] = hex::decode(COSIGNER).expect("hex").try_into().expect("20");
    member_account(&stack(), pk, co).expect("account")
}

#[test]
fn the_config_and_account_match_identitys_encoders() {
    let f = fixture();
    assert!(
        f["newUserConfigCheck"].is_null(),
        "identity accepts the member config"
    );
    let a = fixture_account();
    assert_eq!(a.address, h20(&f["account"]));
    assert_eq!(config_abi(&a.config), hx(&f["config"]));
    assert_eq!(a.config.config_hash(), h32(&f["configHash"]));
    assert_eq!(a.factory_data, hx(&f["factoryData"]));
    assert_eq!(USER_SALT, h32(&f["userSalt"]));
    let pk: [u8; 32] = hex::decode(PK_HASH).expect("hex").try_into().expect("32");
    let co: [u8; 20] = hex::decode(COSIGNER).expect("hex").try_into().expect("20");
    assert_eq!(member_config(pk, co).expect("cfg"), a.config);
}

#[test]
fn the_binding_hash_and_its_erc1271_digest_match_identity() {
    let f = fixture();
    let a = fixture_account();
    let sub = f["sub"].as_str().expect("sub");
    let chain_id = f["chainId"].as_u64().expect("chainId");
    let expires_at = f["expiresAt"].as_u64().expect("expiresAt");
    let h = binding_hash(
        sub,
        &a.address,
        chain_id,
        &a.config.config_hash(),
        expires_at,
    );
    assert_eq!(h, h32(&f["bindingHash"]));
    assert_eq!(
        binding_digest(&a.address, chain_id, &h),
        h32(&f["erc1271Digest"])
    );
    // Every input is bound: another sub, chain, expiry or account gives another hash.
    assert_ne!(
        binding_hash(
            "other",
            &a.address,
            chain_id,
            &a.config.config_hash(),
            expires_at
        ),
        h
    );
    assert_ne!(
        binding_hash(sub, &a.address, 1, &a.config.config_hash(), expires_at),
        h
    );
    assert_ne!(
        binding_hash(
            sub,
            &a.address,
            chain_id,
            &a.config.config_hash(),
            expires_at + 1
        ),
        h
    );
    assert_ne!(
        binding_hash(sub, &[1; 20], chain_id, &a.config.config_hash(), expires_at),
        h
    );
}

#[test]
fn the_bind_request_is_identitys_body_shape() {
    let a = fixture_account();
    let body: Value =
        serde_json::from_str(&bind_body(&a, 1_796_900_000, &[0xab, 0xcd])).expect("json");
    let f = fixture();
    assert_eq!(body["config"], f["config"]);
    assert_eq!(body["userSalt"], f["userSalt"]);
    assert_eq!(body["expiresAt"], 1_796_900_000u64);
    assert_eq!(body["signature"], "0xabcd");
    assert_eq!(body.as_object().expect("object").len(), 4, "no other field");
}

fn answer(account: &str, chain_id: u64) -> String {
    serde_json::json!({
        "account": account,
        "configHash": "0x00",
        "chainId": chain_id,
        "factory": "0xfafafafafafafafafafafafafafafafafafafafa",
        "factoryData": "0x",
        "deployed": false,
        "warnings": ["no_guardians"],
    })
    .to_string()
}

#[test]
fn the_binding_is_read_strictly() {
    let a = fixture_account();
    let mine = "0xCf93287820ED36cbf31aF7E0f4285EC3b1768baD";
    assert_eq!(
        read_binding(Ok(answer(mine, 40204)), &a.address, 40204),
        Ok(BindState::Bound)
    );
    assert_eq!(
        read_binding(Err(AuthError::Rejected(404)), &a.address, 40204),
        Ok(BindState::Unbound)
    );

    let other = read_binding(
        Ok(answer("0x1111111111111111111111111111111111111111", 40204)),
        &a.address,
        40204,
    )
    .expect_err("another account");
    assert!(other.contains("another member account"), "{other}");
    assert!(
        read_binding(Ok(answer(mine, 1)), &a.address, 40204).is_err(),
        "another chain"
    );
    assert!(
        read_binding(Ok("{}".into()), &a.address, 40204).is_err(),
        "malformed"
    );
    assert!(read_binding(Ok("not json".into()), &a.address, 40204).is_err());

    let signed_out =
        read_binding(Err(AuthError::NotSignedIn), &a.address, 40204).expect_err("signed out");
    assert!(signed_out.contains("Sign in"), "{signed_out}");
    let expired =
        read_binding(Err(AuthError::Unauthorized), &a.address, 40204).expect_err("expired");
    assert!(expired.contains("Sign in"), "{expired}");
    let down = read_binding(Err(AuthError::Rejected(503)), &a.address, 40204).expect_err("down");
    assert!(down.contains("not available"), "{down}");
    assert!(read_binding(Err(AuthError::Network), &a.address, 40204).is_err());
}

#[test]
fn the_bind_answer_must_name_this_account_on_this_chain() {
    let a = fixture_account();
    check_bind_answer(
        &answer("0xcf93287820ed36cbf31af7e0f4285ec3b1768bad", 40204),
        &a.address,
        40204,
    )
    .expect("same account");
    assert!(check_bind_answer(
        &answer("0x1111111111111111111111111111111111111111", 40204),
        &a.address,
        40204
    )
    .is_err());
    assert!(check_bind_answer(
        &answer("0xcf93287820ed36cbf31af7e0f4285ec3b1768bad", 7),
        &a.address,
        40204
    )
    .is_err());
}

#[test]
fn bind_refusals_read_as_plain_causes() {
    for (e, want) in [
        (AuthError::Rejected(409), "another"),
        (AuthError::Rejected(422), "does not accept"),
        (AuthError::Rejected(401), "did not verify"),
        (AuthError::Rejected(400), "expired"),
        (AuthError::Rejected(403), "this app may not"),
        (AuthError::Rejected(429), "too many"),
        (AuthError::Rejected(503), "not available"),
        (AuthError::Unauthorized, "Sign in"),
        (AuthError::NotSignedIn, "Sign in"),
        (AuthError::Network, "could not reach"),
    ] {
        let dbg = format!("{e:?}");
        let text = bind_error(e);
        assert!(text.contains(want), "{dbg}: {text}");
        assert!(text.contains("nothing was proved or sent"), "{dbg}: {text}");
    }
}

// identity's MAX_BIND_TTL_SEC is 600; the member needs time to read and approve. Checked at
// compile time.
const _: () = assert!(BIND_TTL_SECS <= 600);
const _: () = assert!(BIND_TTL_SECS >= 120);

#[test]
fn the_bind_route_is_identitys() {
    assert_eq!(BIND_PATH, "/aa/pq-account");
}

// ------------------------------------------------------------------ a wallet sign-in's subject (0.6.2)

/// A wallet sign-in's subject is the member's checksummed address as text. The binding hash takes
/// the subject as the exact text identity issued: the 42 characters, not the 20 bytes they spell,
/// and not a lower-cased copy. The vector is shared with citrate-identity
/// (`test/pq-account/binding-subject.test.ts`), which pins the same two hashes.
#[test]
fn a_wallet_subject_is_hashed_as_the_text_identity_issued() {
    let f = fixture();
    let a = fixture_account();
    let chain_id = f["chainId"].as_u64().expect("chainId");
    let expires_at = f["expiresAt"].as_u64().expect("expiresAt");
    let hash = |sub: &str| {
        hex::encode(binding_hash(
            sub,
            &a.address,
            chain_id,
            &a.config.config_hash(),
            expires_at,
        ))
    };
    let sub = "0x52908400098527886E0F7030069857D2E4169EE7";
    assert_eq!(
        hash(sub),
        "09095327f7cf3071b7ba974a2abb16e767976819d0fcaad1dba05fa1109502c4"
    );
    // A case change is another subject, so Core passes the `sub` claim on untouched.
    assert_eq!(
        hash(&sub.to_lowercase()),
        "9c19d4e7cd290d927e6945c7896d4037007f32a8fb7442c1ef48f17bfb790e61"
    );
}
