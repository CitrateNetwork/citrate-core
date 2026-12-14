//! L7-WP15 RED tests (lanes/L7_NETWORKING.md section 4, `dns_tests.rs`): the agent's DNS records
//! land only in zones the member connected, and a record the agent did not create is never
//! deleted. Fixtures follow the Cloudflare API v4 shapes named in `mod.rs`.

use serde_json::json;

use super::dns::{
    is_managed, list_managed, parse_records, plan_cname, plan_delete, ConnectedZone, DnsError,
    ExistingRecord, MANAGED_MARKER,
};
use super::{is_cf_id, Method, API_BASE};

const ZONE_ID: &str = "023e105f4ecef8ad9ca31a8372d0c353";
const OTHER_ZONE_ID: &str = "9a7806061c88ada191ed06f989cc3dac";
const REC_ID: &str = "372e67954025e0ba6aaa6d586b9e0b59";

fn zones() -> Vec<ConnectedZone> {
    vec![ConnectedZone {
        id: ZONE_ID.into(),
        name: "example.org".into(),
    }]
}

fn ours(name: &str) -> ExistingRecord {
    ExistingRecord {
        id: REC_ID.into(),
        zone_id: ZONE_ID.into(),
        name: name.into(),
        comment: Some(format!("{MANAGED_MARKER} deploy=d-1")),
    }
}

#[test]
fn dns_writes_only_in_connected_zones() {
    let plan = plan_cname(
        &zones(),
        "app.example.org",
        "my-dapp.pages.dev",
        true,
        "d-1",
    )
    .expect("a name under a connected zone is planned");
    assert_eq!(plan.zone.id, ZONE_ID);
    assert_eq!(plan.request.method, Method::Post);
    assert_eq!(plan.request.path, format!("/zones/{ZONE_ID}/dns_records"));
    assert!(plan.request.url().starts_with(API_BASE));
    let body = plan.request.body.expect("a body");
    assert_eq!(body["type"], "CNAME");
    assert_eq!(body["name"], "app.example.org");
    assert_eq!(body["content"], "my-dapp.pages.dev");
    assert_eq!(body["proxied"], true);
    assert_eq!(body["ttl"], 1);
    assert!(is_managed(body["comment"].as_str()));

    // Not connected, a look-alike suffix, and the zone apex are all refused.
    for name in [
        "app.example.com",
        "app.notexample.org",
        "example.org.evil.net",
        "example.org",
    ] {
        assert!(
            matches!(
                plan_cname(&zones(), name, "my-dapp.pages.dev", true, "d-1"),
                Err(DnsError::NotInConnectedZone)
            ),
            "{name}"
        );
    }
    // No zones connected: nothing is planned.
    assert_eq!(
        plan_cname(&[], "app.example.org", "my-dapp.pages.dev", true, "d-1").map(|p| p.name),
        Err(DnsError::NotInConnectedZone)
    );
}

#[test]
fn names_are_normalized_and_bad_names_refused() {
    let plan = plan_cname(
        &zones(),
        "App.Example.ORG.",
        "My-Dapp.pages.dev.",
        false,
        "d-1",
    )
    .expect("case and a trailing dot are normalized");
    assert_eq!(plan.name, "app.example.org");
    assert_eq!(plan.target, "my-dapp.pages.dev");
    for name in [
        "*.example.org",
        "a b.example.org",
        "-a.example.org",
        "a..example.org",
        "",
        "app.example.org/x",
    ] {
        assert_eq!(
            plan_cname(&zones(), name, "my-dapp.pages.dev", true, "d-1").map(|p| p.name),
            Err(DnsError::BadName),
            "{name:?}"
        );
    }
    for target in [
        "",
        "localhost",
        "a b.pages.dev",
        "app.example.org",
        "x/../y.dev",
    ] {
        assert_eq!(
            plan_cname(&zones(), "app.example.org", target, true, "d-1").map(|p| p.name),
            Err(DnsError::BadTarget),
            "{target:?}"
        );
    }
    assert_eq!(
        plan_cname(
            &zones(),
            "app.example.org",
            "my-dapp.pages.dev",
            true,
            "bad id"
        )
        .map(|p| p.name),
        Err(DnsError::BadDeployId)
    );
}

#[test]
fn the_most_specific_connected_zone_wins_and_zone_ids_are_checked() {
    let mut z = zones();
    z.push(ConnectedZone {
        id: OTHER_ZONE_ID.into(),
        name: "dev.example.org".into(),
    });
    let plan =
        plan_cname(&z, "app.dev.example.org", "my-dapp.pages.dev", true, "d-1").expect("planned");
    assert_eq!(plan.zone.id, OTHER_ZONE_ID);

    let bad = vec![ConnectedZone {
        id: "../accounts".into(),
        name: "example.org".into(),
    }];
    assert_eq!(
        plan_cname(&bad, "app.example.org", "my-dapp.pages.dev", true, "d-1").map(|p| p.name),
        Err(DnsError::BadZone)
    );
    assert!(is_cf_id(ZONE_ID));
    assert!(!is_cf_id("023E105F4ECEF8AD9CA31A8372D0C353"));
}

#[test]
fn dns_never_deletes_records_it_did_not_create() {
    let req = plan_delete(&zones(), &ours("app.example.org")).expect("ours is deletable");
    assert_eq!(req.method, Method::Delete);
    assert_eq!(req.path, format!("/zones/{ZONE_ID}/dns_records/{REC_ID}"));
    assert_eq!(req.body, None);

    // No comment, someone else's comment, and a comment that only mentions the marker later on.
    for comment in [
        None,
        Some("www for the shop".to_string()),
        Some(format!("not {MANAGED_MARKER}")),
        Some(format!("{MANAGED_MARKER}x")),
    ] {
        let rec = ExistingRecord {
            comment: comment.clone(),
            ..ours("app.example.org")
        };
        assert_eq!(
            plan_delete(&zones(), &rec),
            Err(DnsError::NotOurs),
            "{comment:?}"
        );
    }
    // A marked record in a zone the member did not connect, or outside its zone, is refused too.
    let elsewhere = ExistingRecord {
        zone_id: OTHER_ZONE_ID.into(),
        ..ours("app.example.org")
    };
    assert_eq!(
        plan_delete(&zones(), &elsewhere),
        Err(DnsError::NotInConnectedZone)
    );
    assert_eq!(
        plan_delete(&zones(), &ours("app.example.com")),
        Err(DnsError::NotInConnectedZone)
    );
    let bad_id = ExistingRecord {
        id: "x/../../zones".into(),
        ..ours("app.example.org")
    };
    assert_eq!(plan_delete(&zones(), &bad_id), Err(DnsError::BadRecordId));
}

#[test]
fn listing_reads_only_marked_records() {
    let zone = &zones()[0];
    let req = list_managed(zone).expect("planned");
    assert_eq!(req.method, Method::Get);
    assert!(req
        .path
        .starts_with(&format!("/zones/{ZONE_ID}/dns_records?")));
    assert!(req.path.contains("comment.contains=citrate-core%3Amanaged"));

    let body = json!({
        "success": true, "errors": [], "messages": [],
        "result": [
            { "id": REC_ID, "name": "app.example.org", "type": "CNAME",
              "content": "my-dapp.pages.dev", "comment": format!("{MANAGED_MARKER} deploy=d-1") },
            { "id": "4ae8bc4e9c3c4d0b8d6e2c0f0e1a2b3c", "name": "www.example.org", "type": "CNAME",
              "content": "shop.example.net", "comment": null }
        ]
    });
    let recs = parse_records(zone, &body).expect("parsed");
    assert_eq!(recs.len(), 1, "only the record carrying the marker");
    assert_eq!(recs[0].id, REC_ID);
    assert_eq!(recs[0].zone_id, ZONE_ID);

    let refused = json!({ "success": false, "errors": [{ "code": 10000, "message": "Authentication error" }], "result": null });
    assert!(parse_records(zone, &refused).is_err());
}
