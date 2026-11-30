//! L7-WP15 RED tests (lanes/L7_NETWORKING.md section 4, `deploy_tests.rs`): a production deploy
//! asks the member at every HIC level, a preview inside the session's budget runs at HIC-3 with
//! no extra card, and the URL the member sees is the one Cloudflare answered with.

use serde_json::json;

use super::deploy::{
    floor, pages_target, parse_pages_deployment, plan_pages_deployment, plan_worker_upload,
    plan_workers_subdomain, worker_url, CfAction, DeployError, Target,
};
use super::Method;
use crate::lanes::l2::hic::engine::{AllowBasis, ApprovalRoute, DenyCode, Verdict};
use crate::lanes::l2::hic::level::HicLevel;

const ACCOUNT: &str = "023e105f4ecef8ad9ca31a8372d0c353";

/// Every kind of `Allow` the engine can answer at `level`.
fn allows(level: HicLevel) -> Vec<Verdict> {
    vec![
        Verdict::Allow {
            level,
            basis: AllowBasis::Sandbox,
        },
        Verdict::Allow {
            level,
            basis: AllowBasis::Envelope {
                id: "env-1".into(),
                remaining: 3,
            },
        },
        Verdict::Allow {
            level,
            basis: AllowBasis::ReadOnly,
        },
    ]
}

fn is_allow(v: &Verdict) -> bool {
    matches!(v, Verdict::Allow { .. })
}

#[test]
fn production_deploy_needs_approval_at_every_level() {
    for level in HicLevel::ALL {
        for engine in allows(level) {
            let out = floor(CfAction::Deploy(Target::Production), level, engine.clone());
            match out {
                Verdict::Ask { route, .. } => assert_eq!(route, ApprovalRoute::ControlDecision),
                other => panic!("{level:?} {engine:?}: production ran without a card: {other:?}"),
            }
        }
    }
    // The engine's own refusal stands (an observing or quarantined session deploys nothing).
    let deny = Verdict::Deny {
        code: DenyCode::ObserveOnly,
        reason: "observe".into(),
    };
    assert_eq!(
        floor(
            CfAction::Deploy(Target::Production),
            HicLevel::Observe,
            deny.clone()
        ),
        deny
    );
}

#[test]
fn preview_allowed_under_hic3_inside_budget() {
    // Inside the session's sandbox and budget the engine allows; L7 adds no card for a preview.
    let allow = Verdict::Allow {
        level: HicLevel::Sandboxed,
        basis: AllowBasis::Sandbox,
    };
    assert_eq!(
        floor(
            CfAction::Deploy(Target::Preview),
            HicLevel::Sandboxed,
            allow.clone()
        ),
        allow
    );
    // Over budget the engine asks, and the ask stands: L7 only ever tightens.
    let ask = Verdict::Ask {
        route: ApprovalRoute::ControlDecision,
        reason: "over budget".into(),
    };
    assert_eq!(
        floor(
            CfAction::Deploy(Target::Preview),
            HicLevel::Sandboxed,
            ask.clone()
        ),
        ask
    );
}

#[test]
fn the_floor_never_loosens_the_engine() {
    let actions = [
        CfAction::Deploy(Target::Preview),
        CfAction::Deploy(Target::Production),
        CfAction::DnsRecord {
            during_deploy: true,
        },
        CfAction::DnsRecord {
            during_deploy: false,
        },
    ];
    for level in HicLevel::ALL {
        for a in actions {
            let ask = Verdict::Ask {
                route: ApprovalRoute::SignatureCeremony,
                reason: "engine".into(),
            };
            assert_eq!(floor(a, level, ask.clone()), ask, "{a:?} {level:?}");
            let deny = Verdict::Deny {
                code: DenyCode::Quarantined,
                reason: "engine".into(),
            };
            assert_eq!(floor(a, level, deny.clone()), deny, "{a:?} {level:?}");
        }
    }
}

#[test]
fn dns_records_run_unasked_only_under_a_deploy_scoped_hic2_envelope() {
    let env = Verdict::Allow {
        level: HicLevel::Envelope,
        basis: AllowBasis::Envelope {
            id: "env-1".into(),
            remaining: 2,
        },
    };
    let during = CfAction::DnsRecord {
        during_deploy: true,
    };
    assert_eq!(floor(during, HicLevel::Envelope, env.clone()), env);
    // Outside a deploy, or under any other level's allow, each record is approved.
    assert!(!is_allow(&floor(
        CfAction::DnsRecord {
            during_deploy: false
        },
        HicLevel::Envelope,
        env
    )));
    for level in HicLevel::ALL {
        if level == HicLevel::Envelope {
            continue;
        }
        for engine in allows(level) {
            assert!(!is_allow(&floor(during, level, engine)), "{level:?}");
        }
    }
}

#[test]
fn pages_branch_decides_preview_or_production() {
    assert_eq!(pages_target(Some("preview-42"), "main"), Target::Preview);
    assert_eq!(pages_target(Some("main"), "main"), Target::Production);
    // No branch: the API deploys the production branch.
    assert_eq!(pages_target(None, "main"), Target::Production);

    let req = plan_pages_deployment(ACCOUNT, "my-dapp", Some("preview-42")).expect("planned");
    assert_eq!(req.method, Method::Post);
    assert_eq!(
        req.path,
        format!("/accounts/{ACCOUNT}/pages/projects/my-dapp/deployments")
    );
    assert_eq!(req.body, Some(json!({ "branch": "preview-42" })));
    assert_eq!(
        plan_pages_deployment("not-an-id", "my-dapp", None),
        Err(DeployError::BadAccount)
    );
    assert_eq!(
        plan_pages_deployment(ACCOUNT, "My_Dapp", None),
        Err(DeployError::BadName)
    );
    assert_eq!(
        plan_pages_deployment(ACCOUNT, "my-dapp", Some("a b")),
        Err(DeployError::BadBranch)
    );
}

#[test]
fn deploy_reports_the_real_url_from_the_api() {
    let body = json!({
        "success": true, "errors": [], "messages": [],
        "result": {
            "id": "f64788e9-fccd-4d4a-a28a-cb84f88f6",
            "url": "https://f64788e9.my-dapp.pages.dev",
            "environment": "preview",
            "aliases": ["https://preview-42.my-dapp.pages.dev"]
        }
    });
    let d = parse_pages_deployment(&body, Target::Preview).expect("parsed");
    assert_eq!(d.url, "https://f64788e9.my-dapp.pages.dev");
    assert_eq!(d.id, "f64788e9-fccd-4d4a-a28a-cb84f88f6");
    assert_eq!(d.target, Target::Preview);
    assert_eq!(
        d.aliases,
        vec!["https://preview-42.my-dapp.pages.dev".to_string()]
    );

    // Asked for a preview, Cloudflare says production: never reported as the preview it is not.
    assert_eq!(
        parse_pages_deployment(&body, Target::Production),
        Err(DeployError::TargetMismatch)
    );
    // A URL that is not https on pages.dev is not shown as the deploy's address.
    for url in [
        "http://f64788e9.my-dapp.pages.dev",
        "https://evil.example/pages.dev",
        "https://pages.dev.evil.example",
        "javascript:alert(1)",
    ] {
        let mut b = body.clone();
        b["result"]["url"] = json!(url);
        assert_eq!(
            parse_pages_deployment(&b, Target::Preview),
            Err(DeployError::BadUrl),
            "{url}"
        );
    }
    let refused = json!({ "success": false, "errors": [{ "code": 8000007, "message": "Project not found" }], "result": null });
    assert!(matches!(
        parse_pages_deployment(&refused, Target::Preview),
        Err(DeployError::Api(_))
    ));
}

#[test]
fn a_worker_url_is_built_from_the_accounts_workers_dev_subdomain() {
    let up = plan_worker_upload(ACCOUNT, "my-api").expect("planned");
    assert_eq!(up.method, Method::Put);
    assert_eq!(
        up.path,
        format!("/accounts/{ACCOUNT}/workers/scripts/my-api")
    );
    let sub = plan_workers_subdomain(ACCOUNT).expect("planned");
    assert_eq!(sub.method, Method::Get);
    assert_eq!(sub.path, format!("/accounts/{ACCOUNT}/workers/subdomain"));

    let body = json!({ "success": true, "errors": [], "result": { "subdomain": "orchard" } });
    assert_eq!(
        worker_url("my-api", &body),
        Ok("https://my-api.orchard.workers.dev".to_string())
    );
    let bad = json!({ "success": true, "errors": [], "result": { "subdomain": "x.evil" } });
    assert_eq!(worker_url("my-api", &bad), Err(DeployError::BadUrl));
    assert_eq!(
        plan_worker_upload(ACCOUNT, "../x"),
        Err(DeployError::BadName)
    );
}
