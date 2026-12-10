// L8-WP03a: the signed round catalogue (`GET /v1/rounds`), read and verified. Written red-first.
//
// GOLDEN_ENV was produced by citrate-compute-pool's own coordinator code (main 88d128f,
// `OperatorSigner::sign` with the test key 0x..7001 that its fl_catalog tests use), so these tests
// pin byte-level agreement on canonical JSON, the EIP-191 digest and the signature with the
// server, not only with this module.

use super::*;
use k256::ecdsa::SigningKey;
use serde_json::json;

const OPERATOR: &str = "0x1f5a08c54ef5ae68f098eb056183d6e5ba266a85";
const ISSUED: u64 = 1_796_001_000;
/// r1007's chain id, which the golden list is signed for.
const CHAIN: u64 = 40204;
/// The coordinator's canonical JSON of the golden body, byte for byte.
const GOLDEN_CANON: &str = r#"{"chainId":40204,"issuedAt":1796001000,"rounds":[{"baseModelSha256":"0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","closesAt":1796086400,"configHash":"0xdddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd","dataClass":"conversations","frlClusterId":"0xcccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","groupHash":null,"kind":"open","leaseHours":6,"loraRank":16,"minParticipants":2,"opensAt":1796000000,"ordinal":7,"roundId":"0x1111111111111111111111111111111111111111111111111111111111111111","startAdapterSha256":"0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","terms":{"sha256":"0x0101010101010101010101010101010101010101010101010101010101010101","url":"https://citrate.ai/rounds/public-1/terms.pdf"},"title":"Field notes été \"q\" <b>"},{"baseModelSha256":"0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","closesAt":1796086400,"configHash":"0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff","dataClass":"field-notes","frlClusterId":"0xcccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","groupHash":"0xeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee","kind":"group","leaseHours":2,"loraRank":8,"minParticipants":3,"opensAt":1796000000,"ordinal":8,"roundId":"0x2222222222222222222222222222222222222222222222222222222222222222","startAdapterSha256":"0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","terms":null,"title":"Group round"}],"v":1}"#;
const GOLDEN_SIG: &str = "0xd61a544e73c57114da16c359a1295ae7f12ed6f9d90f3c664f37f0736ddbff486e09eca31f2556471fec3abca1e92dd0948947ab129d6357faa505606e8953f11c";

fn entry(id: &str, kind: &str, group: Option<&str>) -> Value {
    json!({
        "roundId": format!("0x{}", id.repeat(32)),
        "title": "Group round",
        "kind": kind,
        "groupHash": group,
        "baseModelSha256": format!("0x{}", "aa".repeat(32)),
        "startAdapterSha256": format!("0x{}", "bb".repeat(32)),
        "dataClass": "field-notes",
        "loraRank": 8,
        "minParticipants": 3,
        "opensAt": 1_796_000_000u64,
        "closesAt": 1_796_086_400u64,
        "leaseHours": 2,
        "frlClusterId": format!("0x{}", "cc".repeat(32)),
        "ordinal": 8,
        "configHash": format!("0x{}", "ff".repeat(32)),
        "terms": null,
    })
}

fn golden_body() -> Value {
    // The public round: open, with its published terms (a hash-pinned reference, no amounts).
    let mut e1 = entry("11", "open", None);
    e1["terms"] = json!({
        "url": "https://citrate.ai/rounds/public-1/terms.pdf",
        "sha256": format!("0x{}", "01".repeat(32)),
    });
    e1["title"] = json!("Field notes \u{e9}t\u{e9} \"q\" <b>");
    e1["dataClass"] = json!("conversations");
    e1["loraRank"] = json!(16);
    e1["minParticipants"] = json!(2);
    e1["leaseHours"] = json!(6);
    e1["ordinal"] = json!(7);
    e1["configHash"] = json!(format!("0x{}", "dd".repeat(32)));
    let e2 = entry("22", "group", Some(&format!("0x{}", "ee".repeat(32))));
    json!({"v": 1, "chainId": CHAIN, "rounds": [e1, e2], "issuedAt": ISSUED})
}

fn key(n: u64) -> SigningKey {
    let mut b = [0u8; 32];
    b[24..].copy_from_slice(&n.to_be_bytes());
    SigningKey::from_slice(&b).expect("test key")
}

/// Sign `body` the way the coordinator does (test helper; checked against GOLDEN_SIG below).
fn sign_with(body: &Value, k: &SigningKey) -> Value {
    let d = envelope_digest(body).expect("digest");
    let (sig, rec) = k.sign_prehash_recoverable(&d).expect("sign");
    let mut raw = sig.to_bytes().to_vec();
    raw.push(27 + rec.to_byte());
    let mut env = body.clone();
    env["sig"] = json!(format!("0x{}", hex::encode(raw)));
    // Hybrid: the coordinator's ML-DSA-65 half over the same body (test key).
    test_pq::add_pq_half(body, &mut env);
    env
}

fn signed(body: &Value) -> Vec<u8> {
    serde_json::to_vec(&sign_with(body, &key(0x7001))).expect("json")
}

fn verify(bytes: &[u8]) -> Result<Catalogue, CatalogueError> {
    verify_catalogue(bytes, OPERATOR, Some(test_pq::pub_hex()), CHAIN, ISSUED + 30, 0)
}

#[test]
fn test_signer_reproduces_the_coordinator_signature() {
    let env = sign_with(&golden_body(), &key(0x7001));
    assert_eq!(env["sig"], json!(GOLDEN_SIG));
}

#[test]
fn parses_v1_catalogue_exactly() {
    let mut env = golden_body();
    env["sig"] = json!(GOLDEN_SIG);
    test_pq::add_pq_half(&golden_body(), &mut env);
    let c = verify(&serde_json::to_vec(&env).expect("json")).expect("verified");
    assert_eq!(c.issued_at, ISSUED);
    assert_eq!(c.rounds.len(), 2);
    let r = &c.rounds[0];
    assert_eq!(r.round_id, format!("0x{}", "11".repeat(32)));
    assert_eq!(r.title, "Field notes \u{e9}t\u{e9} \"q\" <b>");
    assert_eq!(r.kind, RoundKind::Open);
    assert_eq!(r.group_hash, None);
    assert_eq!(
        (r.lora_rank, r.min_participants, r.lease_hours, r.ordinal),
        (16, 2, 6, 7)
    );
    assert_eq!(r.data_class, "conversations");
    assert_eq!(c.rounds[1].kind, RoundKind::Group);
    assert_eq!(
        c.rounds[1].group_hash.as_deref(),
        Some(&*format!("0x{}", "ee".repeat(32)))
    );
}

#[test]
fn canonical_json_matches_the_coordinator_bytes() {
    assert_eq!(
        canonical_json(&golden_body()).expect("canonical"),
        GOLDEN_CANON
    );
    assert!(
        canonical_json(&json!({"x": 1.5})).is_err(),
        "floats have no single spelling"
    );
}

#[test]
fn operator_address_any_case_and_is_validated() {
    let b = signed(&golden_body());
    assert!(verify_catalogue(
        &b,
        &OPERATOR.to_uppercase().replacen("0X", "0x", 1),
        Some(test_pq::pub_hex()),
        CHAIN,
        ISSUED,
        0
    )
    .is_ok());
    assert_eq!(
        verify_catalogue(&b, "0x1234", Some(test_pq::pub_hex()), CHAIN, ISSUED, 0).unwrap_err(),
        CatalogueError::BadOperator
    );
}

#[test]
fn bad_signature_lists_nothing() {
    // Tampered after signing: the signature recovers to some other address.
    let mut env = sign_with(&golden_body(), &key(0x7001));
    env["rounds"][0]["title"] = json!("Free money");
    let e = verify(&serde_json::to_vec(&env).unwrap()).unwrap_err();
    assert_eq!(e, CatalogueError::WrongSigner);
    assert_eq!(
        e.reason(),
        "the coordinator's list is not signed by Citrate's key for this network"
    );
    // Signed by a different key.
    let other = serde_json::to_vec(&sign_with(&golden_body(), &key(0x7002))).unwrap();
    assert_eq!(verify(&other).unwrap_err(), CatalogueError::WrongSigner);
}

#[test]
fn malformed_signatures_refused() {
    let env = sign_with(&golden_body(), &key(0x7001));
    let sig = env["sig"].as_str().unwrap().to_string();
    let with = |s: Value| {
        let mut e = env.clone();
        e["sig"] = s;
        verify(&serde_json::to_vec(&e).unwrap()).unwrap_err()
    };
    let mut no_sig = env.clone();
    no_sig.as_object_mut().unwrap().remove("sig");
    assert_eq!(
        verify(&serde_json::to_vec(&no_sig).unwrap()).unwrap_err(),
        CatalogueError::Unsigned
    );
    assert_eq!(with(json!(42)), CatalogueError::Unsigned);
    assert_eq!(
        with(json!(&sig[2..])),
        CatalogueError::BadSignature,
        "no 0x"
    );
    assert_eq!(
        with(json!(&sig[..sig.len() - 2])),
        CatalogueError::BadSignature,
        "64 bytes"
    );
    // v as a bare recovery id (0/1) is not the coordinator's wire form.
    let v = u8::from_str_radix(&sig[sig.len() - 2..], 16).unwrap();
    assert_eq!(
        with(json!(format!("{}{:02x}", &sig[..sig.len() - 2], v - 27))),
        CatalogueError::BadSignature
    );
    // The high-s twin of a valid signature (same signer) is refused: one spelling only.
    let raw = hex::decode(&sig[2..]).unwrap();
    let s = k256::ecdsa::Signature::from_slice(&raw[..64]).unwrap();
    let (r_, s_) = s.split_scalars();
    let high = k256::ecdsa::Signature::from_scalars(*r_, -*s_).unwrap();
    let mut twin = high.to_bytes().to_vec();
    twin.push(if v == 27 { 28 } else { 27 });
    assert_eq!(
        with(json!(format!("0x{}", hex::encode(twin)))),
        CatalogueError::BadSignature
    );
}

#[test]
fn unknown_fields_refused() {
    let mut b = golden_body();
    b["extra"] = json!(1);
    assert!(matches!(
        verify(&signed(&b)).unwrap_err(),
        CatalogueError::Shape(_)
    ));
    let mut b = golden_body();
    b["rounds"][1]["payout"] = json!("0x01");
    assert!(matches!(
        verify(&signed(&b)).unwrap_err(),
        CatalogueError::Shape(_)
    ));
}

#[test]
fn oversized_body_refused() {
    let big = vec![b' '; MAX_CATALOGUE_BYTES + 1];
    assert_eq!(verify(&big).unwrap_err(), CatalogueError::TooLarge);
    assert_eq!(verify(b"{not json").unwrap_err(), CatalogueError::NotJson);
    assert_eq!(verify(b"[]").unwrap_err(), CatalogueError::Unsigned);
}

#[test]
fn only_version_1_and_integers() {
    let mut b = golden_body();
    b["v"] = json!(2);
    assert_eq!(verify(&signed(&b)).unwrap_err(), CatalogueError::Version);
    // A float cannot be canonicalised, so it cannot be signed or checked.
    let mut env = sign_with(&golden_body(), &key(0x7001));
    env["rounds"][0]["loraRank"] = json!(16.0);
    assert!(matches!(
        verify(&serde_json::to_vec(&env).unwrap()).unwrap_err(),
        CatalogueError::NotCanonical(_)
    ));
}

#[test]
fn stale_or_future_catalogue_refused() {
    let b = signed(&golden_body());
    assert!(verify_catalogue(&b, OPERATOR, Some(test_pq::pub_hex()), CHAIN, ISSUED + MAX_AGE_SECS, 0).is_ok());
    assert_eq!(
        verify_catalogue(&b, OPERATOR, Some(test_pq::pub_hex()), CHAIN, ISSUED + MAX_AGE_SECS + 1, 0).unwrap_err(),
        CatalogueError::Stale
    );
    assert!(verify_catalogue(&b, OPERATOR, Some(test_pq::pub_hex()), CHAIN, ISSUED - MAX_FUTURE_SECS, 0).is_ok());
    assert_eq!(
        verify_catalogue(&b, OPERATOR, Some(test_pq::pub_hex()), CHAIN, ISSUED - MAX_FUTURE_SECS - 1, 0).unwrap_err(),
        CatalogueError::FromFuture
    );
    assert!(CatalogueError::Stale.reason().contains("clock"));
}

#[test]
fn entry_fields_are_checked_even_when_signed() {
    let cases: Vec<(&str, Value)> = vec![
        ("roundId", json!("0x11")),
        ("baseModelSha256", json!("0xzz")),
        ("dataClass", json!("Bad Class")),
        ("dataClass", json!("-x")),
        ("loraRank", json!(0)),
        ("loraRank", json!(257)),
        ("closesAt", json!(1_796_000_000u64)),
        ("groupHash", json!(null)),
    ];
    for (field, v) in cases {
        let mut b = golden_body();
        b["rounds"][1][field] = v.clone();
        assert!(verify(&signed(&b)).is_err(), "{field} = {v} accepted");
    }
    let mut b = golden_body();
    b["rounds"][0]["groupHash"] = json!(format!("0x{}", "ee".repeat(32)));
    assert!(
        verify(&signed(&b)).is_err(),
        "a cooperative round with a groupHash"
    );
    let mut b = golden_body();
    let dup = b["rounds"][0].clone();
    b["rounds"].as_array_mut().unwrap().push(dup);
    assert!(verify(&signed(&b)).is_err(), "duplicate roundId");
}

#[test]
fn free_text_title_bounded_and_control_chars_stripped() {
    let mut b = golden_body();
    b["rounds"][0]["title"] = json!(format!(
        "  A\u{7}B\u{202e}C\u{200f}\u{200b}\u{feff}\u{2028}\n{}  ",
        "x".repeat(300)
    ));
    let c = verify(&signed(&b)).expect("verified");
    let t = &c.rounds[0].title;
    assert!(t.starts_with("ABC"), "{t:?}");
    assert_eq!(t.chars().count(), MAX_TITLE_CHARS);
    assert!(!t.chars().any(|ch| ch.is_control() || is_invisible(ch)));
    let mut b = golden_body();
    b["rounds"][0]["title"] = json!("\u{7}\u{202e} ");
    assert!(
        verify(&signed(&b)).is_err(),
        "a title with nothing left to show"
    );
}

#[test]
fn group_rounds_listed_only_for_member_groups() {
    let mls = "ab".repeat(32);
    let gh = crate::fl_market::group_hash(&mls).expect("hash");
    let mut b = golden_body();
    b["rounds"][1]["groupHash"] = json!(gh);
    let c = verify(&signed(&b)).expect("verified");
    let ids = |v: Vec<RoundCatalogEntry>| v.into_iter().map(|r| r.round_id).collect::<Vec<_>>();
    let coop = format!("0x{}", "11".repeat(32));
    let group = format!("0x{}", "22".repeat(32));
    assert_eq!(ids(rounds_for_member(&c, &[], ISSUED)), vec![coop.clone()]);
    assert_eq!(
        ids(rounds_for_member(&c, &["cd".repeat(32)], ISSUED)),
        vec![coop.clone()]
    );
    assert_eq!(
        ids(rounds_for_member(&c, std::slice::from_ref(&mls), ISSUED)),
        vec![coop.clone(), group.clone()]
    );
    // The raw group id is not its hash: a member cannot match by listing the hash itself.
    assert_eq!(
        ids(rounds_for_member(&c, &[gh[2..].to_string()], ISSUED)),
        vec![coop]
    );
}

/// Property, enumerated (256 seeded cases, a fixed xorshift stream): canonical JSON is a fixed
/// point of parse-then-canonicalise, and does not depend on the order keys were written in.
#[test]
fn catalogue_roundtrip_canonical_json() {
    let mut x: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for case in 0..256 {
        let mut b = golden_body();
        b["rounds"][0]["title"] = json!(format!("t{}\u{e9}\\{}", next() % 1000, next() % 7));
        b["rounds"][1]["ordinal"] = json!(next() % 1_000_000);
        let c = canonical_json(&b).expect("canonical");
        let back: Value = serde_json::from_str(&c).expect("parses");
        assert_eq!(canonical_json(&back).expect("again"), c, "case {case}");
        let mut keys: Vec<(String, Value)> = b.as_object().unwrap().clone().into_iter().collect();
        keys.reverse();
        let shuffled = Value::Object(keys.into_iter().collect());
        assert_eq!(
            canonical_json(&shuffled).expect("shuffled"),
            c,
            "case {case}"
        );
        let env = sign_with(&b, &key(0x7001));
        assert!(
            verify(&serde_json::to_vec(&env).unwrap()).is_ok(),
            "case {case}"
        );
    }
}

#[test]
fn an_older_list_than_one_already_accepted_is_refused() {
    let b = signed(&golden_body());
    assert!(
        verify_catalogue(&b, OPERATOR, Some(test_pq::pub_hex()), CHAIN, ISSUED, ISSUED).is_ok(),
        "the same list again"
    );
    let e = verify_catalogue(&b, OPERATOR, Some(test_pq::pub_hex()), CHAIN, ISSUED, ISSUED + 1).unwrap_err();
    assert_eq!(e, CatalogueError::Older);
    assert!(e.reason().contains("older list"));
}

#[test]
fn closed_rounds_are_not_shown() {
    let c = verify(&signed(&golden_body())).expect("verified");
    let all = format!("0x{}", "11".repeat(32));
    let closes = c.rounds[0].closes_at;
    assert_eq!(rounds_for_member(&c, &[], closes - 1).len(), 1);
    assert!(rounds_for_member(&c, &[], closes)
        .iter()
        .all(|r| r.round_id != all));
}

#[test]
fn every_hash_is_lowercased() {
    let mut b = golden_body();
    for f in [
        "roundId",
        "baseModelSha256",
        "startAdapterSha256",
        "frlClusterId",
        "configHash",
        "groupHash",
    ] {
        let v = b["rounds"][1][f].as_str().unwrap().to_string();
        b["rounds"][1][f] = json!(format!("0x{}", v[2..].to_ascii_uppercase()));
    }
    let r = &verify(&signed(&b)).expect("verified").rounds[1];
    for h in [
        &r.round_id,
        &r.base_model_sha256,
        &r.start_adapter_sha256,
        &r.frl_cluster_id,
        &r.config_hash,
    ] {
        assert_eq!(*h, h.to_ascii_lowercase());
    }
    assert_eq!(
        r.group_hash.clone().unwrap(),
        format!("0x{}", "ee".repeat(32))
    );
}

fn shown(title: &str) -> Option<String> {
    let mut b = golden_body();
    b["rounds"][0]["title"] = json!(title);
    verify(&signed(&b)).ok().map(|c| c.rounds[0].title.clone())
}

#[test]
fn invisible_characters_and_mark_floods_are_not_shown() {
    // Tag characters (hidden text), soft hyphen, variation selector, grapheme joiner, Hangul and
    // Mongolian fillers, an interlinear annotation anchor.
    let hidden = "A\u{e0049}\u{e0047}\u{e004e}B\u{ad}C\u{fe0f}D\u{34f}E\u{3164}F\u{180e}G\u{fff9}H";
    assert_eq!(shown(hidden).as_deref(), Some("ABCDEFGH"));
    // A title of marks alone, or of fillers alone, has nothing to show.
    assert_eq!(shown(&"\u{301}".repeat(120)), None);
    assert_eq!(shown("\u{3164}\u{115f} \u{ad}"), None);
    // Leading marks dropped; at most MAX_MARKS on a letter.
    assert_eq!(
        shown("\u{301}\u{301}e\u{301}\u{302}\u{303}\u{304}x").as_deref(),
        Some("e\u{301}\u{302}x")
    );
}

#[test]
fn truncation_keeps_a_letter_with_its_marks() {
    // 119 letters, then an e with an accent: the e and its accent go together or not at all.
    let t = format!("{}e\u{301}tail", "x".repeat(119));
    let out = shown(&t).expect("shown");
    assert_eq!(out, "x".repeat(119));
    let t = format!("{}e\u{301}", "x".repeat(118));
    assert_eq!(shown(&t).expect("shown"), t);
}

#[test]
fn non_latin_marks_and_format_characters_are_capped_or_stripped() {
    assert_eq!(
        shown(&format!("A{}", "\u{64b}".repeat(50))).map(|t| t.chars().count()),
        Some(3)
    );
    assert_eq!(
        shown(&format!("A{}", "\u{5b4}".repeat(50))).map(|t| t.chars().count()),
        Some(3)
    );
    assert_eq!(
        shown(&format!("A{}", "\u{489}".repeat(20))).map(|t| t.chars().count()),
        Some(3)
    );
    assert_eq!(shown(&"\u{64b}".repeat(120)), None);
    assert_eq!(
        shown("Ok\u{600}\u{6dd}\u{70f}\u{8e2}\u{13430}\u{13437}").as_deref(),
        Some("Ok")
    );
    assert_eq!(
        shown("\u{2800}\u{2800}"),
        None,
        "braille blank shows nothing"
    );
}

// ---- WP03c: the chain the list is signed for, and the round terms reference ----

#[test]
fn a_list_for_another_chain_is_refused() {
    let b = signed(&golden_body());
    let e = verify_catalogue(&b, OPERATOR, Some(test_pq::pub_hex()), 1, ISSUED, 0).unwrap_err();
    assert_eq!(e, CatalogueError::OtherChain);
    assert_eq!(e.reason(), "the coordinator's list is for another network");
    // A list without a chainId is not this version's shape.
    let mut body = golden_body();
    body.as_object_mut().unwrap().remove("chainId");
    assert!(matches!(
        verify(&signed(&body)).unwrap_err(),
        CatalogueError::Shape(_)
    ));
}

#[test]
fn published_terms_are_read_and_unpublished_terms_are_none() {
    let c = verify(&signed(&golden_body())).expect("verified");
    assert_eq!(c.chain_id, CHAIN);
    let t = c.rounds[0]
        .terms
        .as_ref()
        .expect("the public round's terms are published");
    assert_eq!(t.url, "https://citrate.ai/rounds/public-1/terms.pdf");
    assert_eq!(t.sha256, format!("0x{}", "01".repeat(32)));
    assert_eq!(c.rounds[1].terms, None, "null: terms not published yet");
    let mut b = golden_body();
    b["rounds"][0]["terms"]["sha256"] = json!(format!("0x{}", "AB".repeat(32)));
    let c = verify(&signed(&b)).expect("verified");
    assert_eq!(
        c.rounds[0].terms.as_ref().unwrap().sha256,
        format!("0x{}", "ab".repeat(32))
    );
}

#[test]
fn terms_beyond_a_reference_are_refused_even_when_signed() {
    for (field, v) in [
        ("url", json!("http://citrate.ai/t.pdf")),
        ("url", json!("https://user:pw@citrate.ai/t")),
        ("url", json!("https:///t")),
        ("url", json!("https://citrate.ai/a b")),
        (
            "url",
            json!(format!("https://citrate.ai/{}", "a".repeat(600))),
        ),
        ("sha256", json!("0x1234")),
        ("amount", json!("100")),
    ] {
        let mut b = golden_body();
        b["rounds"][0]["terms"][field] = v.clone();
        assert!(verify(&signed(&b)).is_err(), "terms.{field} = {v} accepted");
    }
}

/// Shared terms-URL vector (the same list is in citrate-compute-pool fl_catalog_tests.rs and
/// citrate-core lanes/l8/fl_catalog_tests.rs): `true` is accepted by both sides.
const TERMS_URL_CASES: &[(&str, bool)] = &[
    ("https://citrate.ai/rounds/public-1/terms.pdf", true),
    ("https://terms.citrate.ai/r/1?v=2", true),
    ("http://citrate.ai/t.pdf", false),
    ("https://", false),
    ("https:///t", false),
    ("https://:443/x", false),
    ("https://u@citrate.ai/t", false),
    ("https://user:pw@citrate.ai/t", false),
    ("https://good.example\\.evil.example/terms", false),
    ("https://good.example%2F@evil.example/t", false),
    ("https://citrate.ai/a%20b", false),
    ("https://citrate.ai:8443/t", false),
    ("https://citrate.ai:443/t", false),
    ("https://Citrate.ai/t", false),
    ("https://citrate.ai", false),
    ("https://citrate.ai/a b", false),
    ("https://citrate.ai/t\u{7}", false),
    ("https://citr\u{e4}te.ai/t", false),
];

#[test]
fn terms_urls_follow_the_shared_vector() {
    for (u, ok) in TERMS_URL_CASES {
        assert_eq!(valid_terms_url(u), *ok, "{u:?}");
    }
}


// ---- Hybrid catalogue signatures (L0-WP02k seam for L8; lead decision 2026-12-09) ----

#[test]
fn both_halves_are_required() {
    let env = sign_with(&golden_body(), &key(0x7001));
    let ok = serde_json::to_vec(&env).unwrap();
    assert!(verify_catalogue(&ok, OPERATOR, Some(test_pq::pub_hex()), CHAIN, ISSUED + 30, 0).is_ok());
    // No pinned ML-DSA key on the profile: fail closed.
    assert_eq!(verify_catalogue(&ok, OPERATOR, None, CHAIN, ISSUED + 30, 0).unwrap_err(), CatalogueError::NoPqKey);
    // A malformed pinned key: fail closed.
    assert_eq!(verify_catalogue(&ok, OPERATOR, Some("0x1234"), CHAIN, ISSUED + 30, 0).unwrap_err(), CatalogueError::NoPqKey);
    // The classical half alone is refused.
    let mut classical_only = env.clone();
    classical_only.as_object_mut().unwrap().remove("sigMldsa65");
    let b = serde_json::to_vec(&classical_only).unwrap();
    assert_eq!(verify_catalogue(&b, OPERATOR, Some(test_pq::pub_hex()), CHAIN, ISSUED + 30, 0).unwrap_err(), CatalogueError::PqUnsigned);
    // Another ML-DSA key's signature, or a flipped byte, is refused.
    let mut other = golden_body();
    other["sig"] = env["sig"].clone();
    test_pq::add_pq_half_with(&golden_body(), &mut other, [0x99u8; 32]);
    let b = serde_json::to_vec(&other).unwrap();
    assert_eq!(verify_catalogue(&b, OPERATOR, Some(test_pq::pub_hex()), CHAIN, ISSUED + 30, 0).unwrap_err(), CatalogueError::BadPqSignature);
    let mut flipped = env.clone();
    let s = flipped["sigMldsa65"].as_str().unwrap().to_string();
    let last = if s.ends_with('0') { '1' } else { '0' };
    flipped["sigMldsa65"] = json!(format!("{}{}", &s[..s.len() - 1], last));
    let b = serde_json::to_vec(&flipped).unwrap();
    assert_eq!(verify_catalogue(&b, OPERATOR, Some(test_pq::pub_hex()), CHAIN, ISSUED + 30, 0).unwrap_err(), CatalogueError::BadPqSignature);
    // The ML-DSA half alone (no classical) is refused too.
    let mut pq_only = env;
    pq_only.as_object_mut().unwrap().remove("sig");
    let b = serde_json::to_vec(&pq_only).unwrap();
    assert_eq!(verify_catalogue(&b, OPERATOR, Some(test_pq::pub_hex()), CHAIN, ISSUED + 30, 0).unwrap_err(), CatalogueError::Unsigned);
}

/// The envelope citrate-compute-pool's coordinator signs (its `write_core_golden`, test keys)
/// verifies here byte for byte: both repos agree on the body, the digest and the ML-DSA context.
#[test]
fn the_coordinators_golden_envelope_verifies() {
    let g: Value = serde_json::from_str(include_str!("../../../../fixtures/fl/fl-catalogue-hybrid-golden.json")).unwrap();
    let body = serde_json::to_vec(&g["envelope"]).unwrap();
    let op = g["operatorAddress"].as_str().unwrap();
    let pk = g["operatorMldsaPub"].as_str().unwrap();
    let issued = g["envelope"]["issuedAt"].as_u64().unwrap();
    let c = verify_catalogue(&body, op, Some(pk), 40204, issued + 30, 0).expect("golden verifies");
    assert_eq!(c.rounds.len(), 0);
    assert_eq!(verify_catalogue(&body, op, Some(test_pq::pub_hex()), 40204, issued + 30, 0).unwrap_err(), CatalogueError::BadPqSignature);
}
