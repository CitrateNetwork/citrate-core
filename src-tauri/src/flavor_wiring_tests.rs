// The devnet QA flavour (kit/src/flavor.rs) reaches every place the app derives a location or a
// network endpoint from. Run both flavours:
//   cargo test -p citrate-core --lib flavor_wiring
//   cargo test -p citrate-core --lib --features devnet-flavor flavor_wiring
use citrate_core_kit::flavor;

#[test]
fn app_identifiers_come_from_the_flavour() {
    assert_eq!(
        crate::CUSTODY_KEYRING_SERVICE,
        flavor::CUSTODY_KEYRING_SERVICE
    );
    assert_eq!(crate::ai::KEYRING_SERVICE, flavor::KEYRING_SERVICE);
    assert_eq!(crate::mcp_servers::KEYRING_SERVICE, flavor::KEYRING_SERVICE);
    assert_eq!(crate::local_data::BUNDLE_ID, flavor::APP_IDENTIFIER);
    assert_eq!(crate::local_data::LEGACY_SERVICE, flavor::KEYRING_SERVICE);
    assert_eq!(
        crate::lanes::l0::svc::APP_IDENTIFIER,
        flavor::APP_IDENTIFIER
    );
    assert_eq!(crate::rpc::CITRATE_RPC_URL, flavor::CHAIN_RPC_URL);
}

/// Lines that may spell the release identifier: deny-prefix guards (the devnet id starts with
/// the release one, so they cover both flavours) and the base tauri.conf.json identity test.
const ALLOWED: &[(&str, &str)] = &[
    (
        "grant_deny.rs",
        "(\"Citrate app data\", \"ai.citrate.core\"),",
    ),
    ("fl_datasets.rs", ".starts_with(\"ai.citrate.core\"),"),
    (
        "lib.rs",
        "assert_eq!(conf[\"identifier\"], \"ai.citrate.core\");",
    ),
];

/// No app source outside the flavour spells an identifier or the public RPC as a literal; a
/// literal would keep pointing a devnet build at the release app's data or at production.
#[test]
fn no_app_source_hardcodes_an_identifier_outside_the_flavour() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut stack = vec![dir];
    let mut offenders = Vec::new();
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_string();
            if !name.ends_with(".rs") || name.ends_with("_tests.rs") {
                continue;
            }
            let Ok(src) = std::fs::read_to_string(&p) else {
                continue;
            };
            for (i, line) in src.lines().enumerate() {
                // A whole-line comment is not code; a trailing comment is checked with the line
                // (splitting at `//` would cut every URL literal at its scheme).
                if line.trim_start().starts_with("//") {
                    continue;
                }
                let code = line;
                let hit = code.contains("\"ai.citrate.core")
                    || code.contains("\"https://rpc.citrate.ai\"");
                let allowed = ALLOWED.iter().any(|(f, l)| name == *f && line.trim() == *l);
                if hit && !allowed {
                    offenders.push(format!("{}:{}: {}", p.display(), i + 1, line.trim()));
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "identifier literals outside the flavour:\n{}",
        offenders.join("\n")
    );
}

/// The devnet overlay config (`--config src-tauri/tauri.devnet.conf.json`) names the flavour's
/// identifier, a product name that says devnet, its own deep-link scheme, and no update feed:
/// a devnet build must never be offered (or install) a release update.
#[test]
fn the_devnet_overlay_config_is_a_separate_app_with_no_update_feed() {
    let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.devnet.conf.json"))
        .expect("tauri.devnet.conf.json is JSON");
    assert_eq!(conf["identifier"], "ai.citrate.core.devnet");
    let name = conf["productName"].as_str().unwrap_or_default();
    assert!(
        name.contains("Devnet"),
        "productName {name:?} must say Devnet"
    );
    let schemes = &conf["plugins"]["deep-link"]["desktop"]["schemes"];
    assert_eq!(schemes, &serde_json::json!(["citrate-devnet"]));
    let endpoints = conf["plugins"]["updater"]["endpoints"]
        .as_array()
        .expect("updater.endpoints is set (an empty list overrides the release feed)");
    assert!(
        endpoints.is_empty(),
        "the devnet build must not poll an update feed: {endpoints:?}"
    );
    assert_eq!(conf["bundle"]["createUpdaterArtifacts"], false);
    let csp = conf["app"]["security"]["csp"].as_str().unwrap_or_default();
    assert!(
        csp.contains("http://127.0.0.1:18545"),
        "the webview must be allowed to read the devnet RPC tunnel"
    );
    assert!(
        !csp.contains("https://rpc.citrate.ai"),
        "the devnet webview must not reach the production RPC"
    );
    // The base config stays the release app.
    let base: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json is JSON");
    assert_ne!(base["identifier"], conf["identifier"]);
}

/// Configs that are not bundle overlays but identity overlays: a JSON merge patch (RFC 7396, how
/// `tauri build --config` applies it) laid over whatever bundle config the build already uses.
/// They carry no bundle content of their own, so a test that checks what a bundle ships judges
/// such a file as built: merged over the base `tauri.conf.json` (`as_built`). Never a release
/// config: `upgrade_updater_feed_tests` refuses any release path that names one.
pub(crate) const IDENTITY_OVERLAYS: &[&str] = &["tauri.devnet.conf.json"];

/// RFC 7396 JSON merge patch: objects merge key by key, `null` removes a key, anything else
/// (arrays included) replaces the target's value.
pub(crate) fn merge_patch(target: &mut serde_json::Value, patch: &serde_json::Value) {
    let Some(patch) = patch.as_object() else {
        *target = patch.clone();
        return;
    };
    if !target.is_object() {
        *target = serde_json::Value::Object(serde_json::Map::new());
    }
    if let Some(obj) = target.as_object_mut() {
        for (k, v) in patch {
            if v.is_null() {
                obj.remove(k);
            } else {
                merge_patch(obj.entry(k.clone()).or_insert(serde_json::Value::Null), v);
            }
        }
    }
}

/// The config `file` (a `src-tauri/tauri*.conf.json` name) as a build sees it: an identity
/// overlay merged over the base `tauri.conf.json`; any other config as it is on disk.
pub(crate) fn as_built(file: &str, json: serde_json::Value) -> serde_json::Value {
    if !IDENTITY_OVERLAYS.contains(&file) {
        return json;
    }
    let mut base: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json is JSON");
    merge_patch(&mut base, &json);
    base
}

/// An identity overlay changes who the app is, never what it ships: under `bundle` it may only
/// turn updater artifacts off, so laid over any bundle overlay (lite, node, linux, windows) it
/// keeps that overlay's resources, sidecars and targets.
#[test]
fn identity_overlays_carry_no_bundle_content() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for file in IDENTITY_OVERLAYS {
        let text =
            std::fs::read_to_string(dir.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        let v: serde_json::Value =
            serde_json::from_str(&text).unwrap_or_else(|e| panic!("{file}: {e}"));
        let bundle = v["bundle"].as_object().cloned().unwrap_or_default();
        let keys: Vec<&str> = bundle.keys().map(String::as_str).collect();
        assert_eq!(keys, vec!["createUpdaterArtifacts"], "{file}: bundle keys");
        assert_eq!(bundle["createUpdaterArtifacts"], false, "{file}");
        // As built, it ships exactly the base config's bundle.
        let base: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json"))
            .expect("tauri.conf.json is JSON");
        let built = as_built(file, v.clone());
        for k in ["resources", "externalBin", "targets"] {
            assert_eq!(
                built["bundle"][k], base["bundle"][k],
                "{file}: bundle.{k} as built"
            );
        }
        assert_ne!(
            built["identifier"], base["identifier"],
            "{file}: identifier"
        );
    }
}

#[test]
fn merge_patch_follows_rfc_7396() {
    let mut t = serde_json::json!({"a": {"b": 1, "c": [1, 2]}, "d": "x", "e": 5});
    merge_patch(
        &mut t,
        &serde_json::json!({"a": {"c": [3], "n": {"m": true}}, "d": null, "f": "new"}),
    );
    assert_eq!(
        t,
        serde_json::json!({"a": {"b": 1, "c": [3], "n": {"m": true}}, "e": 5, "f": "new"})
    );
    // A file that is not an identity overlay is judged as it is.
    let raw = serde_json::json!({"bundle": {}});
    assert_eq!(as_built("tauri.bundle-lite.conf.json", raw.clone()), raw);
    // Mutation: an identity overlay that added a resources list would replace the base's.
    let mut base = serde_json::json!({"bundle": {"resources": ["capsules/a/*", "skills/*"]}});
    merge_patch(&mut base, &serde_json::json!({"bundle": {"resources": []}}));
    assert_eq!(base["bundle"]["resources"], serde_json::json!([]));
}

/// A profile whose endpoints are the loopback devnet tunnel.
fn loopback_profile_json() -> String {
    let mut v: serde_json::Value =
        serde_json::from_str(crate::network_profile::PROFILES_JSON_FOR_TESTS)
            .expect("profiles.json");
    let mut p = v["profiles"][v["active"].as_str().unwrap_or_default()].clone();
    p["rpcUrl"] = "http://127.0.0.1:18545".into();
    p["explorerUrl"] = "http://127.0.0.1:18545".into();
    p["faucetUrl"] = "http://127.0.0.1:18545".into();
    v["profiles"]["loopback-test"] = p;
    v["active"] = "loopback-test".into();
    v.to_string()
}

/// The release app only ever talks https to a network; a devnet build may name the loopback
/// tunnel (http://127.0.0.1:<port>) and nothing else in plain http.
#[test]
fn plain_http_endpoints_are_loopback_only_and_devnet_only() {
    let json = loopback_profile_json();
    let ready = crate::network_profile::ready_active_from_json_for_tests(&json);
    if flavor::IS_DEVNET {
        let net = ready.expect("a devnet build accepts its loopback tunnel");
        assert_eq!(net.rpc_url, "http://127.0.0.1:18545");
    } else {
        let e = ready.expect_err("a release build refuses plain http");
        assert!(e.to_string().contains("rpcUrl"), "{e}");
    }
    // Plain http to anything but loopback is refused in every flavour.
    let remote = json.replace("http://127.0.0.1:18545", "http://rpc.example.org");
    assert!(crate::network_profile::ready_active_from_json_for_tests(&remote).is_err());
    let lookalike = json.replace(
        "http://127.0.0.1:18545",
        "http://127.0.0.1.example.org:18545",
    );
    assert!(crate::network_profile::ready_active_from_json_for_tests(&lookalike).is_err());
}
