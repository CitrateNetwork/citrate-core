// L5-WP06 (planset v060, L5 section 3.1, AR-E7.2): the capability list over every reachable model.
// The sources are values here (GGUF headers from `gguf_fixture`, the served model, a connected
// provider's listed models, a registry entry); the command gathers the same facts from the models
// dir, `ServeState`, `providers_status` and the ModelRegistry read.

use super::gguf_fixture::{gemma4_mmproj, gemma4_weights};
use super::gguf_meta::read_from;
use super::model_caps::{CapState, ModelOrigin, ServedFacts};
use super::model_caps_ipc::{
    cloud_id, get, list, CapSources, CloudModelFacts, LocalModelFacts, CAPS_CHANGED_EVENT,
};
use crate::model_provider::{ProviderId, Vendor};
use crate::model_registry::RegistryModel;

const NOW: u64 = 1_764_400_000_000;
const GEMMA: &str = "gemma-4-E4B-it-Q4_0.gguf";

fn sources() -> CapSources {
    CapSources {
        as_of_ms: NOW,
        local: vec![
            LocalModelFacts {
                id: format!("local:{GEMMA}"),
                file: GEMMA.into(),
                gguf: read_from(&gemma4_weights()[..]),
                mmproj: None,
            },
            LocalModelFacts {
                id: "local:other-Q4_0.gguf".into(),
                file: "other-Q4_0.gguf".into(),
                gguf: read_from(&gemma4_weights()[..]),
                mmproj: None,
            },
        ],
        served: Some(ServedFacts {
            model_file: GEMMA.into(),
            ctx_size: 8192,
            mmproj: false,
        }),
        cloud: vec![CloudModelFacts {
            provider: ProviderId::Vendor(Vendor::OpenAi),
            model: "gpt-4.1".into(),
            listed: vec!["gpt-4.1".into()],
            connected: true,
        }],
        registry: vec![RegistryModel {
            id: "0xabc".into(),
            name: "Some model".into(),
            owner: "0x0000000000000000000000000000000000000001".into(),
            ipfs_cid: "bafy".into(),
        }],
    }
}

#[test]
fn list_covers_local_cloud_registry() {
    let all = list(&sources());
    let ids: Vec<(&str, ModelOrigin)> = all.iter().map(|c| (c.id.as_str(), c.origin)).collect();
    assert_eq!(
        ids,
        vec![
            ("local:gemma-4-E4B-it-Q4_0.gguf", ModelOrigin::Local),
            ("local:other-Q4_0.gguf", ModelOrigin::Local),
            ("cloud:openai:gpt-4.1", ModelOrigin::Cloud),
            ("registry:0xabc", ModelOrigin::Registry),
        ]
    );
    // The served Gemma: text usable, served context; vision is a header hint without a projector.
    let gemma = &all[0];
    assert_eq!(gemma.caps.text, CapState::Yes);
    assert!(gemma.usable.text, "served text is usable");
    assert!(
        !gemma.usable.vision,
        "no projector served: vision is not usable"
    );
    assert_eq!(gemma.context.served_tokens, Some(8192));
    // The same weights, not served: nothing is usable yet.
    assert!(!all[1].usable.text);
    assert_eq!(all[1].context.served_tokens, None);
    // The connected provider's listed model says text.
    assert_eq!(all[2].caps.text, CapState::Yes);
    // A registry entry stores a name, owner and CID only: no capability is claimed for it.
    assert!(all[3]
        .evidence
        .values()
        .all(|e| e.iter().all(|ev| !ev.detail.is_empty())));
    assert_eq!(all[3].caps.text, CapState::Unknown);
    assert_eq!(
        cloud_id(&ProviderId::Vendor(Vendor::OpenAi), "gpt-4.1"),
        "cloud:openai:gpt-4.1"
    );
}

#[test]
fn a_served_projector_makes_vision_usable() {
    let mut s = sources();
    s.local[0].mmproj = read_from(&gemma4_mmproj()[..]);
    s.served = Some(ServedFacts {
        model_file: GEMMA.into(),
        ctx_size: 8192,
        mmproj: true,
    });
    let gemma = get(&s, &format!("local:{GEMMA}")).expect("listed");
    assert_eq!(gemma.caps.vision, CapState::Yes);
    assert!(gemma.usable.vision);
}

#[test]
fn get_unknown_id_is_an_error() {
    let s = sources();
    for id in [
        "",
        "local:nope.gguf",
        "cloud:openai:none",
        "registry:0xdef",
        "bundled:x",
    ] {
        let err = get(&s, id).expect_err("unknown");
        assert!(err.contains("no model"), "{id}: {err}");
    }
    assert_eq!(
        get(&s, "registry:0xabc").expect("known").origin,
        ModelOrigin::Registry
    );
}

#[test]
fn event_fires_after_select_and_companion() {
    assert_eq!(CAPS_CHANGED_EVENT, "model://capabilities-changed");
    // Selecting a model changes what is served, so the catalog select emits the event once the
    // switch succeeded. (The companion download emits it in L5-WP07.)
    let src = include_str!("../../model_catalog.rs");
    let f = &src[src.find("pub fn model_catalog_select_sync(").expect("fn")..];
    let f = &f[..f.find("\n}\n").expect("ends")];
    let switched = f.find("select_model_with_projector(").expect("switch");
    let emitted = f.find("CAPS_CHANGED_EVENT").expect("event");
    assert!(switched < emitted, "the event follows a successful switch");
    // Both commands are registered for the main window.
    let perms = include_str!("../../../permissions/l5-commands.toml");
    let cmds = include_str!("../../commands/l5.rs");
    for c in ["model_capabilities_list", "model_capabilities_get"] {
        assert!(perms.contains(&format!("\"{c}\"")), "{c}");
        assert!(
            cmds.contains(&format!("lanes::l5::model_caps_ipc::{c},")),
            "{c}"
        );
    }
}
