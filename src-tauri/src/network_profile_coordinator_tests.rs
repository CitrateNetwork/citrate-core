// L0-WP01t (seam for L8-WP02, WP03b): the network's FL coordinator in the profile. The real value
// is an owner item (L8-WP25); until a profile publishes one the accessor says why, and nothing
// reads the field except through the accessor.

const ADDR: &str = "0x2655D9fbbe599e75ff6e53790f99ebc9a20c93bf";

/// The embedded profiles with `coordinator` spliced into the active profile (`null` = no key).
fn with_coordinator(coordinator: &str) -> NetworkProfile {
    let marker = "\"addressBook\": \"addresses/40204.json\"";
    let json = if coordinator == "null" {
        PROFILES_JSON.to_string()
    } else {
        PROFILES_JSON.replace(marker, &format!("\"flCoordinator\": {coordinator},\n{marker}"))
    };
    let (active, all) = parse(&json).expect("parses");
    all.into_iter().find(|p| p.id == active).expect("active")
}

#[test]
fn a_profile_without_a_coordinator_parses_as_none_with_the_pending_reason() {
    let p = with_coordinator("null");
    assert_eq!(p.fl_coordinator, None);
    assert_eq!(p.fl_coordinator(), Err(FL_COORDINATOR_PENDING.to_string()));
    assert_eq!(
        FL_COORDINATOR_PENDING,
        "coordinator not published for this network yet"
    );
    // Every embedded profile has none today (the value arrives with L8-WP25).
    for p in profiles().expect("profiles") {
        assert_eq!(p.fl_coordinator(), Err(FL_COORDINATOR_PENDING.to_string()), "{}", p.id);
    }
    assert_eq!(active_fl_coordinator(), Err(FL_COORDINATOR_PENDING.to_string()));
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
        let marker = "\"addressBook\": \"addresses/40204.json\"";
        let json = PROFILES_JSON.replace(marker, &format!("\"flCoordinator\": {bad},\n{marker}"));
        assert!(matches!(parse(&json), Err(ProfileError::Malformed(_))), "{bad}");
    }
    // Values that only look set are refused by the accessor.
    for (url, operator, address) in [
        ("http://c.example.org", "x", ADDR),
        ("https://", "x", ADDR),
        ("https://c.example.org", " ", ADDR),
        ("https://c.example.org", "x", "0x1234"),
        ("https://c.example.org", "x", "0x0000000000000000000000000000000000000000"),
    ] {
        let p = with_coordinator(&format!(
            r#"{{"url": "{url}", "operator": "{operator}", "operatorAddress": "{address}"}}"#
        ));
        assert!(p.fl_coordinator().is_err(), "{url} {operator:?} {address}");
    }
}

#[test]
fn the_accessor_is_the_only_exported_path() {
    let src = include_str!("network_profile.rs");
    let field = src
        .lines()
        .find(|l| l.trim_start().contains("fl_coordinator: Option<FlCoordinator>"))
        .expect("the field exists");
    assert!(
        !field.trim_start().starts_with("pub"),
        "the field stays private: {field}"
    );
    assert!(src.contains("pub fn fl_coordinator(&self) -> Result<FlCoordinator, String>"));
    assert!(src.contains("pub fn active_fl_coordinator() -> Result<FlCoordinator, String>"));
}
