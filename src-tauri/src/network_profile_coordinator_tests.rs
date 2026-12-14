// L0-WP01t (seam for L8-WP02, WP03b): the network's FL coordinator in the profile. The real value
// is an owner item (L8-WP25); until a profile publishes one the accessor says why, and nothing
// reads the field except through the accessor.

const ADDR: &str = "0x2655D9fbbe599e75ff6e53790f99ebc9a20c93bf";

/// The embedded profiles JSON with `"flCoordinator": <coordinator>` (raw JSON text, spliced as
/// is, so a malformed value reaches the parser) in every profile that names the 40204 address
/// book, replacing any it already has (the shipped TOK1B profile publishes one); `None` = no key.
fn coordinator_profiles_json(coordinator: Option<&str>) -> String {
    const SLOT: &str = "\"__fl_coordinator_slot__\"";
    let mut v: serde_json::Value = serde_json::from_str(PROFILES_JSON).expect("embedded profiles");
    for (_, p) in v["profiles"].as_object_mut().expect("profiles").iter_mut() {
        if p["addressBook"] == "addresses/40204.json" {
            let p = p.as_object_mut().expect("profile");
            p.remove("flCoordinator");
            if coordinator.is_some() {
                p.insert("flCoordinator".into(), serde_json::json!("__fl_coordinator_slot__"));
            }
        }
    }
    let text = serde_json::to_string_pretty(&v).expect("serializes");
    match coordinator {
        Some(c) => text.replace(SLOT, c),
        None => text,
    }
}

fn with_coordinator_json(coordinator: Option<&str>) -> NetworkProfile {
    let json = coordinator_profiles_json(coordinator);
    let (active, all) = parse(&json).expect("parses");
    all.into_iter().find(|p| p.id == active).expect("active")
}

fn with_coordinator(coordinator: &str) -> NetworkProfile {
    with_coordinator_json(Some(coordinator))
}

#[test]
fn a_profile_without_a_coordinator_parses_as_none_with_the_pending_reason() {
    let p = with_coordinator_json(None);
    assert_eq!(p.fl_coordinator, None);
    // An explicit null reads the same as no key.
    assert_eq!(with_coordinator("null").fl_coordinator, None);
    assert_eq!(p.fl_coordinator(), Err(FL_COORDINATOR_PENDING.to_string()));
    assert_eq!(
        FL_COORDINATOR_PENDING,
        "coordinator not published for this network yet"
    );
    // The shipped TOK1B soak profile (genesis-2026-12, the active one) publishes the FL
    // coordinator with its ML-DSA-65 catalogue key (the H8a pq-keygen output, go-day 2026-12-11:
    // keccak256 0x6dfff23c...44b2, the coordinator unit's OPERATOR_MLDSA_PUB_KECCAK); every other
    // embedded profile has none.
    let raw: serde_json::Value = serde_json::from_str(PROFILES_JSON).expect("profiles");
    let key = raw["profiles"]["genesis-2026-12"]["flCoordinator"]["operatorMldsaPub"]
        .as_str()
        .expect("the soak profile pins the catalogue key")
        .to_string();
    assert_eq!(key.len(), 2 + 2 * 1952);
    let key_bytes = hex::decode(&key[2..]).expect("hex key");
    assert_eq!(
        format!("0x{}", hex::encode(<sha3::Keccak256 as sha3::Digest>::digest(&key_bytes))),
        "0x6dfff23cd72ef24afaba1aab9f33e9e6db76eceabc0e87f6341f18213ca044b2"
    );
    let soak = FlCoordinator {
        url: "https://fl.citrate.ai".into(),
        operator: "Citrate".into(),
        operator_address: "0xd76a68a7d491fde6404b5f2ce596382f146b398c".into(),
        operator_mldsa_pub: Some(key),
    };
    for p in profiles().expect("profiles") {
        if p.id == "genesis-2026-12" {
            assert_eq!(p.fl_coordinator(), Ok(soak.clone()), "{}", p.id);
        } else {
            assert_eq!(p.fl_coordinator(), Err(FL_COORDINATOR_PENDING.to_string()), "{}", p.id);
        }
    }
    assert_eq!(active_fl_coordinator(), Ok(soak));
    // It is not a network value: a profile without it is still ready.
    assert!(p.ready().is_ok());
}

#[test]
fn a_present_coordinator_round_trips() {
    let p = with_coordinator(&format!(
        r#"{{"url": "https://coordinator.example.org/fl", "operator": "Citrate Inc.", "operatorAddress": "{ADDR}"}}"#
    ));
    let c = p.fl_coordinator().expect("published");
    assert_eq!(c.url, "https://coordinator.example.org/fl");
    assert_eq!(c.operator, "Citrate Inc.");
    assert_eq!(c.operator_address, ADDR.to_ascii_lowercase());
}

#[test]
fn a_malformed_coordinator_is_refused() {
    // An unknown key or a missing one does not parse (a typo never drops a value).
    for bad in [
        format!(r#"{{"url": "https://c.example.org", "operator": "x", "operatorAddress": "{ADDR}", "extra": 1}}"#),
        r#"{"url": "https://c.example.org", "operator": "x"}"#.to_string(),
    ] {
        let json = coordinator_profiles_json(Some(&bad));
        assert!(matches!(parse(&json), Err(ProfileError::Malformed(_))), "{bad}");
    }
    // Values that only look set are refused by the accessor, naming the field.
    for (url, operator, address, field) in [
        ("http://c.example.org", "x", ADDR, "url"),
        ("https://", "x", ADDR, "url"),
        ("https://@c.example.org", "x", ADDR, "url"),
        ("https://user:pw@c.example.org", "x", ADDR, "url"),
        ("https://c.example.org:99999", "x", ADDR, "url"),
        ("https://:443", "x", ADDR, "url"),
        ("https://c.example.org/?q=1", "x", ADDR, "url"),
        ("https://c.example.org/#f", "x", ADDR, "url"),
        ("https://c.example.org/\\u0000", "x", ADDR, "url"),
        ("https://c.example.org\\\\x", "x", ADDR, "url"),
        ("https://ex\\u00e4mple.org", "x", ADDR, "url"),
        ("https://c.example.org", " ", ADDR, "operator"),
        ("https://c.example.org", "Citrate\\u202e Inc.", ADDR, "operator"),
        ("https://c.example.org", "Citrate\\u0007", ADDR, "operator"),
        ("https://c.example.org", "x", "0x1234", "operatorAddress"),
        ("https://c.example.org", "x", "0x0000000000000000000000000000000000000000", "operatorAddress"),
    ] {
        let p = with_coordinator(&format!(
            r#"{{"url": "{url}", "operator": "{operator}", "operatorAddress": "{address}"}}"#
        ));
        let err = p.fl_coordinator().expect_err(url);
        assert!(err.contains(&format!("flCoordinator.{field}")), "{url} {operator:?} {address}: {err}");
    }
}

#[test]
fn the_accessor_is_the_only_exported_path() {
    let src = include_str!("network_profile.rs");
    // The field inside `pub struct NetworkProfile { .. }` (not the private raw struct's).
    let start = src.find("pub struct NetworkProfile {").expect("the struct");
    let body = &src[start..start + src[start..].find("\n}").expect("its end")];
    let fields: Vec<&str> = body
        .lines()
        .filter(|l| l.contains("fl_coordinator:"))
        .collect();
    assert_eq!(fields.len(), 1, "{fields:?}");
    assert!(
        !fields[0].trim_start().starts_with("pub"),
        "the field stays private: {}",
        fields[0]
    );
    assert!(src.contains("pub fn fl_coordinator(&self) -> Result<FlCoordinator, String>"));
    assert!(src.contains("pub fn active_fl_coordinator() -> Result<FlCoordinator, String>"));
}

// ---- L0-WP02k (seam for L8): the coordinator's pinned ML-DSA-65 catalogue key (hybrid catalogue
// signing, lead decision 2026-12-09). Optional in the JSON so today's profiles parse; the L8
// verifier fails closed while it is absent.

fn pq_hex(byte: u8, len: usize) -> String {
    format!("0x{}", format!("{byte:02x}").repeat(len))
}

#[test]
fn the_ml_dsa_catalogue_key_is_optional_checked_and_lowercased() {
    let c = with_coordinator(&format!(
        r#"{{"url": "https://c.example.org", "operator": "x", "operatorAddress": "{ADDR}"}}"#
    ))
    .fl_coordinator()
    .expect("published without the key");
    assert_eq!(c.operator_mldsa_pub, None);
    let upper = pq_hex(0xab, 1952).to_uppercase().replacen("0X", "0x", 1);
    let c = with_coordinator(&format!(
        r#"{{"url": "https://c.example.org", "operator": "x", "operatorAddress": "{ADDR}", "operatorMldsaPub": "{upper}"}}"#
    ))
    .fl_coordinator()
    .expect("published with the key");
    assert_eq!(c.operator_mldsa_pub.as_deref(), Some(pq_hex(0xab, 1952).as_str()));
    for bad in [pq_hex(0xab, 1951), pq_hex(0xab, 1953), "0xzz".to_string(), "ab".repeat(1952), String::new()] {
        let e = with_coordinator(&format!(
            r#"{{"url": "https://c.example.org", "operator": "x", "operatorAddress": "{ADDR}", "operatorMldsaPub": "{bad}"}}"#
        ))
        .fl_coordinator()
        .expect_err("refused");
        assert!(e.contains("operatorMldsaPub"), "{e}");
    }
}
