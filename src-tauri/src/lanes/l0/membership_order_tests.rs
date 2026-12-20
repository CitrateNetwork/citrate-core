use super::*;

fn ok(status: u16, body: &str) -> Result<(u16, String), AuthError> {
    Ok((status, body.to_string()))
}

#[test]
fn an_order_carries_only_its_state_and_issuance_state() {
    let body = r#"{"orderId":"ORD-1","orderState":"paid","tier":"commercial.kyc",
        "issuance":{"state":"waiting_for_kyc","label":"Paid. Verify your ID to start producing and earning"},
        "coverageStart":null}"#;
    let o = parse_order(ok(200, body));
    assert_eq!(o.kind, "order");
    assert_eq!(o.order_state.as_deref(), Some("paid"));
    assert_eq!(o.issuance_state.as_deref(), Some("waiting_for_kyc"));
    let wire = serde_json::to_string(&o).unwrap();
    assert!(!wire.contains("ORD-1") && !wire.contains("label") && !wire.contains("Paid."));
}

#[test]
fn an_order_without_issuance_has_no_issuance_state() {
    let o = parse_order(ok(200, r#"{"orderState":"active","issuance":null}"#));
    assert_eq!(
        (o.kind, o.order_state.as_deref(), o.issuance_state),
        ("order", Some("active"), None)
    );
}

#[test]
fn no_order_is_none() {
    let o = parse_order(ok(204, ""));
    assert_eq!(o.kind, "none");
    assert_eq!(o.detail, None);
}

#[test]
fn every_failure_is_unread_never_not_paid() {
    for answer in [
        ok(401, ""),
        ok(500, "oops"),
        ok(302, ""),
        ok(200, "not json"),
        ok(200, r#"{"orderState":"Paid!"}"#),
        ok(200, r#"{"orderState":""}"#),
        ok(200, r#"{}"#),
        Err(AuthError::NotSignedIn),
        Err(AuthError::Unauthorized),
        Err(AuthError::Rejected(400)),
        Err(AuthError::Network),
        Err(AuthError::Unavailable),
    ] {
        let o = parse_order(answer.clone());
        assert_eq!(o.kind, "unread", "{answer:?}");
        assert_eq!(o.order_state, None);
        assert!(o.detail.is_some());
    }
}

#[test]
fn a_state_word_is_short_lowercase_and_underscores() {
    let o = parse_order(ok(
        200,
        &format!(
            r#"{{"orderState":"paid","issuance":{{"state":"{}"}}}}"#,
            "a".repeat(41)
        ),
    ));
    assert_eq!(o.issuance_state, None);
    let o = parse_order(ok(
        200,
        r#"{"orderState":"paid","issuance":{"state":"in progress"}}"#,
    ));
    assert_eq!(o.issuance_state, None);
}
