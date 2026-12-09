//! L6-WP16b part 1 tests: the LinkedIn social assertion as the identity relay signs it
//! (citrate-identity L6-WP16a). Real RS256 signatures from the test keys kit's OIDC tests already
//! carry (read from that file, so no second copy of the key material exists in the tree).
//!
//! The file is read as text when the test runs, never with `include_str!`: rustc lists an
//! `include_str!` of a `.rs` file in the app's dep-info as a compiled source, and kit's K6 check
//! (`k6_compiled_sources_stay_in_the_scanned_trees`) refuses an app build that compiles a `.rs`
//! file from outside src-tauri/src. Nothing here is compiled from kit.

use super::*;
use jsonwebtoken::{encode, EncodingKey, Header};
use serde_json::{json, Value};
use std::sync::OnceLock;

const NOW: u64 = 1_800_000_000;
const STATE: &str = "st-0123456789abcdef-qqqqqqqqqqqqqqqq";

/// kit's OIDC test file (src-tauri's manifest dir is `<workspace>/src-tauri`).
fn kit_oidc_tests() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../kit/src/oidc_tests.rs");
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
    })
}

/// The string value of `const <name>: &str = "...";` in kit's OIDC tests.
fn kit_const(name: &str) -> String {
    let text = kit_oidc_tests();
    let start = text
        .find(&format!("const {name}: &str = \""))
        .unwrap_or_else(|| panic!("{name} in kit/src/oidc_tests.rs"))
        + format!("const {name}: &str = \"").len();
    let len = text[start..].find("\";").expect("end of const");
    text[start..start + len].to_string()
}

fn jwks() -> String {
    json!({"keys": [
        {"kty": "RSA", "alg": "RS256", "use": "sig", "kid": "other", "n": kit_const("TEST_RSA2_N"), "e": "AQAB"},
        {"kty": "RSA", "alg": "RS256", "use": "sig", "kid": "citrate-1", "n": kit_const("TEST_RSA1_N"), "e": "AQAB"}
    ]})
    .to_string()
}

fn claims() -> Value {
    json!({
        "iss": ISSUER, "aud": ASSERTION_AUD, "sub": "li-sub-123", "handle": "Ada Lovelace",
        "network": "linkedin", "state_hash": state_hash(STATE), "iat": NOW, "exp": NOW + 300
    })
}

fn sign_with(c: &Value, kid: Option<&str>, typ: Option<&str>, pem_const: &str) -> String {
    let mut h = Header::new(Algorithm::RS256);
    h.kid = kid.map(String::from);
    h.typ = typ.map(String::from);
    let key = EncodingKey::from_rsa_pem(kit_const(pem_const).as_bytes()).expect("test key");
    encode(&h, c, &key).expect("sign")
}

fn sign(c: &Value) -> String {
    sign_with(c, Some("citrate-1"), Some(ASSERTION_TYP), "TEST_RSA1_PEM")
}

fn with(k: &str, v: Value) -> Value {
    let mut c = claims();
    c[k] = v;
    c
}

fn refused(jws: &str) -> String {
    verify(jws, &jwks(), STATE, NOW).expect_err("refused")
}

#[test]
fn linkedin_assertion_verified_against_jwks() {
    let got = verify(&sign(&claims()), &jwks(), STATE, NOW).expect("verifies");
    assert_eq!(
        got,
        VerifiedAssertion {
            sub: "li-sub-123".into(),
            handle: "Ada Lovelace".into()
        }
    );
    assert_eq!(JWKS_URL, format!("{ISSUER}/jwks"));
}

#[test]
fn wrong_aud_refused() {
    for aud in [
        json!("citrate-core"),
        json!([ASSERTION_AUD, "attacker"]),
        json!([ASSERTION_AUD]),
    ] {
        refused(&sign(&with("aud", aud.clone())));
    }
}

#[test]
fn expired_refused() {
    let c = with("exp", json!(NOW - LEEWAY_S - 1));
    let mut c = c;
    c["iat"] = json!(NOW - LEEWAY_S - 200);
    assert!(refused(&sign(&c)).contains("expired"));
    // Inside the skew window it still verifies.
    let mut ok = claims();
    ok["iat"] = json!(NOW - 300);
    ok["exp"] = json!(NOW - 10);
    assert!(verify(&sign(&ok), &jwks(), STATE, NOW).is_ok());
}

#[test]
fn lifetime_over_five_minutes_or_future_iat_refused() {
    refused(&sign(&with("exp", json!(NOW + 301))));
    let mut c = claims();
    c["iat"] = json!(NOW + LEEWAY_S + 1);
    c["exp"] = json!(NOW + LEEWAY_S + 100);
    refused(&sign(&c));
    refused(&sign(&with("exp", json!(NOW))));
}

#[test]
fn state_hash_mismatch_refused() {
    assert!(refused(&sign(&with(
        "state_hash",
        json!(state_hash("another-state"))
    )))
    .contains("another link"));
    assert!(verify(&sign(&claims()), &jwks(), "another-state", NOW).is_err());
}

#[test]
fn wrong_type_kid_issuer_network_or_key_refused() {
    let c = claims();
    refused(&sign_with(
        &c,
        Some("citrate-1"),
        Some("JWT"),
        "TEST_RSA1_PEM",
    ));
    refused(&sign_with(&c, Some("citrate-1"), None, "TEST_RSA1_PEM"));
    refused(&sign_with(&c, None, Some(ASSERTION_TYP), "TEST_RSA1_PEM"));
    refused(&sign_with(
        &c,
        Some("unknown"),
        Some(ASSERTION_TYP),
        "TEST_RSA1_PEM",
    ));
    // Signed by another key under the published kid.
    refused(&sign_with(
        &c,
        Some("citrate-1"),
        Some(ASSERTION_TYP),
        "TEST_RSA2_PEM",
    ));
    refused(&sign(&with("iss", json!("https://evil.example"))));
    refused(&sign(&with("network", json!("x"))));
    refused(&sign(&with("handle", json!("  "))));
    refused(&sign(&with("handle", json!("a\u{0007}b"))));
    refused(&sign(&with("sub", json!(""))));
}

#[test]
fn alg_none_and_tampered_payload_refused() {
    let jws = sign(&claims());
    let parts: Vec<&str> = jws.split('.').collect();
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let none =
        b64.encode(json!({"alg": "none", "typ": ASSERTION_TYP, "kid": "citrate-1"}).to_string());
    refused(&format!("{none}.{}.", parts[1]));
    let forged = b64.encode(with("handle", json!("Someone Else")).to_string());
    refused(&format!("{}.{forged}.{}", parts[0], parts[2]));
}

#[test]
fn a_kid_published_twice_is_refused() {
    let dup = json!({"keys": [
        {"kty": "RSA", "kid": "citrate-1", "n": kit_const("TEST_RSA2_N"), "e": "AQAB"},
        {"kty": "RSA", "kid": "citrate-1", "n": kit_const("TEST_RSA1_N"), "e": "AQAB"}
    ]})
    .to_string();
    assert!(verify(&sign(&claims()), &dup, STATE, NOW).is_err());
}

#[test]
fn unsigned_handle_query_refused() {
    let q = |pairs: &[(&str, &str)]| {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect::<Vec<_>>()
    };
    assert!(
        assertion_from_query(&q(&[("state", STATE), ("handle", "Ada"), ("sub", "s")])).is_err()
    );
    assert!(assertion_from_query(&q(&[
        ("state", STATE),
        ("assertion", "a.b.c"),
        ("handle", "Ada")
    ]))
    .is_err());
    assert!(assertion_from_query(&q(&[
        ("state", STATE),
        ("assertion", "a"),
        ("assertion", "b")
    ]))
    .is_err());
    assert!(assertion_from_query(&q(&[("state", STATE), ("assertion", "")])).is_err());
    assert_eq!(
        assertion_from_query(&q(&[("state", STATE), ("assertion", "a.b.c")])).as_deref(),
        Ok("a.b.c")
    );
}

// ---- Part 2: the relay flow around the verifier (start URL, callback query to handle) ----

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter()
        .map(|(k, x)| (k.to_string(), x.to_string()))
        .collect()
}

#[test]
fn relay_start_names_the_fixed_loopback_and_the_state() {
    let u = url::Url::parse(&relay_start_url(STATE)).expect("a URL");
    assert_eq!(u.scheme(), "https");
    assert_eq!(u.host_str(), Some("auth.citrate.ai"));
    assert_eq!(u.path(), "/oauth/linkedin/start");
    let q: Vec<(String, String)> = u
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(
        q,
        pairs(&[
            ("state", STATE),
            ("rd", crate::connections::OAUTH_REDIRECT_URI)
        ])
    );
}

#[test]
fn callback_with_a_verified_assertion_gives_the_handle() {
    let jws = sign(&claims());
    let q = pairs(&[("state", STATE), ("assertion", &jws)]);
    assert_eq!(
        handle_from_callback(&q, &jwks(), STATE, NOW).as_deref(),
        Ok("Ada Lovelace")
    );
}

#[test]
fn callback_error_links_nothing_and_is_not_echoed() {
    let e = handle_from_callback(
        &pairs(&[("state", STATE), ("error", "access_denied")]),
        &jwks(),
        STATE,
        NOW,
    )
    .unwrap_err();
    assert!(e.contains("declined"), "{e}");
    let e = handle_from_callback(
        &pairs(&[("state", STATE), ("error", "<b>server_error</b>")]),
        &jwks(),
        STATE,
        NOW,
    )
    .unwrap_err();
    assert!(e.contains("could not complete") && !e.contains('<'), "{e}");
    // An error beside a good assertion still links nothing.
    let jws = sign(&claims());
    let q = pairs(&[
        ("state", STATE),
        ("error", "server_error"),
        ("assertion", &jws),
    ]);
    assert!(handle_from_callback(&q, &jwks(), STATE, NOW).is_err());
}

#[test]
fn callback_unsigned_handle_refused_beside_a_good_assertion() {
    let jws = sign(&claims());
    let q = pairs(&[("state", STATE), ("assertion", &jws), ("handle", "mallory")]);
    let e = handle_from_callback(&q, &jwks(), STATE, NOW).unwrap_err();
    assert!(e.contains("unsigned"), "{e}");
}

#[test]
fn callback_state_must_be_this_links_once() {
    let jws = sign(&claims());
    let other = "st-another-link-000000000000000000";
    for q in [
        pairs(&[("assertion", &jws)]),
        pairs(&[("state", other), ("assertion", &jws)]),
        pairs(&[("state", STATE), ("state", STATE), ("assertion", &jws)]),
    ] {
        assert!(handle_from_callback(&q, &jwks(), STATE, NOW).is_err());
    }
    // A good assertion for this state, checked against another link's state, is refused too.
    let q = pairs(&[("state", other), ("assertion", &jws)]);
    assert!(handle_from_callback(&q, &jwks(), other, NOW).is_err());
}
