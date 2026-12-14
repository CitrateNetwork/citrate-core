// Tests for `flavor` (included from flavor.rs). Run both flavours:
//   cargo test -p citrate-core-kit flavor
//   cargo test -p citrate-core-kit --features devnet-flavor flavor
use super::*;

const RELEASE_ID: &str = "ai.citrate.core";
const RELEASE_CUSTODY: &str = "ai.citrate.core.custody";
const RELEASE_RPC: &str = "https://rpc.citrate.ai";

#[test]
#[cfg(not(feature = "devnet-flavor"))]
fn release_flavour_keeps_the_shipped_identifiers() {
    const { assert!(!IS_DEVNET) };
    assert_eq!(APP_IDENTIFIER, RELEASE_ID);
    assert_eq!(KEYRING_SERVICE, RELEASE_ID);
    assert_eq!(CUSTODY_KEYRING_SERVICE, RELEASE_CUSTODY);
    assert_eq!(CHAIN_RPC_URL, RELEASE_RPC);
}

#[test]
#[cfg(feature = "devnet-flavor")]
fn devnet_flavour_shares_no_identifier_with_the_release_app() {
    const { assert!(IS_DEVNET) };
    for (what, v) in [
        ("APP_IDENTIFIER", APP_IDENTIFIER),
        ("KEYRING_SERVICE", KEYRING_SERVICE),
        ("CUSTODY_KEYRING_SERVICE", CUSTODY_KEYRING_SERVICE),
    ] {
        assert_ne!(v, RELEASE_ID, "{what} is the release app's");
        assert_ne!(
            v, RELEASE_CUSTODY,
            "{what} is the release app's custody service"
        );
        assert!(v.contains(".devnet"), "{what} {v:?} does not say devnet");
        // agent-guard, grant_deny and fl_datasets deny any path component starting with the
        // release id; the devnet id must start with it so its data stays denied too.
        assert!(
            v.starts_with(RELEASE_ID),
            "{what} {v:?} escapes the ai.citrate.core deny prefix"
        );
    }
    assert_ne!(CHAIN_RPC_URL, RELEASE_RPC);
    assert!(
        CHAIN_RPC_URL.starts_with("http://127.0.0.1:"),
        "the devnet RPC must be the loopback tunnel, got {CHAIN_RPC_URL}"
    );
}

#[test]
fn custody_service_is_never_the_general_service() {
    assert_ne!(CUSTODY_KEYRING_SERVICE, KEYRING_SERVICE);
    assert!(CUSTODY_KEYRING_SERVICE.starts_with(KEYRING_SERVICE));
}

#[test]
fn kit_paths_take_their_identifiers_from_the_flavour() {
    assert_eq!(crate::rpc::CITRATE_RPC_URL, CHAIN_RPC_URL);
    assert_eq!(crate::custody::OsKeyring::LEGACY_SERVICE, KEYRING_SERVICE);
}

/// No kit source outside this module spells an app identifier or the public RPC as a literal:
/// a literal would keep pointing at the release app's data in a devnet build.
#[test]
fn no_kit_source_hardcodes_an_identifier_outside_flavor_rs() {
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
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            if !name.ends_with(".rs") || name.ends_with("_tests.rs") || name == "flavor.rs" {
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
                if code.contains("\"ai.citrate.core") || code.contains("\"https://rpc.citrate.ai\"")
                {
                    offenders.push(format!("{}:{}: {}", p.display(), i + 1, line.trim()));
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "identifier literals outside flavor.rs:\n{}",
        offenders.join("\n")
    );
}
