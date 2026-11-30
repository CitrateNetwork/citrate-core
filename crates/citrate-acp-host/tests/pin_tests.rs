//! L1-WP02 pin tests: the ACP SDK is one exact release, and the protocol version is the stable one.

use std::path::Path;

fn read(rel: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

#[test]
fn acp_crate_is_exact_pin() {
    let manifest = read("Cargo.toml");
    assert!(
        manifest.contains("agent-client-protocol = \"=5.6.1\""),
        "the SDK must be pinned with = in Cargo.toml"
    );
    let lock = read("../../Cargo.lock");
    let versions: Vec<&str> = lock
        .split("[[package]]")
        .filter(|block| block.contains("\nname = \"agent-client-protocol\"\n"))
        .filter_map(|block| {
            block
                .lines()
                .find_map(|l| l.strip_prefix("version = \"")?.strip_suffix('"'))
        })
        .collect();
    assert_eq!(versions, vec![citrate_acp_host::pin::ACP_CRATE_VERSION]);
}

#[test]
fn acp_crate_checksum_is_the_reviewed_one() {
    let lock = read("../../Cargo.lock");
    let field = |block: &str, key: &str| -> Option<String> {
        block.lines().find_map(|l| {
            l.strip_prefix(key)?
                .strip_prefix(" = \"")?
                .strip_suffix('"')
                .map(str::to_owned)
        })
    };
    let rows: Vec<(Option<String>, Option<String>)> = lock
        .split("[[package]]")
        .filter(|block| block.contains("\nname = \"agent-client-protocol\"\n"))
        .map(|block| (field(block, "source"), field(block, "checksum")))
        .collect();
    assert_eq!(
        rows,
        vec![(
            Some(citrate_acp_host::pin::ACP_CRATE_SOURCE.to_owned()),
            Some(citrate_acp_host::pin::ACP_CRATE_SHA256.to_owned())
        )],
        "Cargo.lock must carry the reviewed crates.io source and sha256"
    );
    let intake = read("../../release/dep-intake.json");
    assert!(
        intake.contains(citrate_acp_host::pin::ACP_CRATE_SHA256),
        "the intake row records the same sha256"
    );
}

#[test]
fn protocol_version_is_stable_v1() {
    assert_eq!(citrate_acp_host::pin::protocol_version(), 1);
}

/// The `key: value` lines of a Markdown file's YAML frontmatter (the block between the first two
/// `---` lines).
fn frontmatter(doc: &str) -> Vec<(String, String)> {
    let mut lines = doc.lines();
    assert_eq!(
        lines.next(),
        Some("---"),
        "docs/ACP_HOST.md starts with frontmatter"
    );
    lines
        .take_while(|l| *l != "---")
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().trim_matches('"').to_owned()))
        .collect()
}

#[test]
fn acp_schema_version_is_recorded() {
    let doc = read("../../docs/ACP_HOST.md");
    let fm = frontmatter(&doc);
    let get = |k: &str| {
        fm.iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| panic!("docs/ACP_HOST.md frontmatter has no {k}"))
    };
    for k in ["created", "branch", "author", "status"] {
        get(k);
    }
    assert_eq!(get("acp_crate"), citrate_acp_host::pin::ACP_CRATE_VERSION);
    // The schema crate the SDK pins (=1.22.0 in its Cargo.toml), as Cargo.lock resolved it.
    let lock = read("../../Cargo.lock");
    let schema: Vec<&str> = lock
        .split("[[package]]")
        .filter(|b| b.contains("\nname = \"agent-client-protocol-schema\"\n"))
        .filter_map(|b| {
            b.lines()
                .find_map(|l| l.strip_prefix("version = \"")?.strip_suffix('"'))
        })
        .collect();
    assert_eq!(
        schema,
        vec![get("acp_schema").as_str()],
        "one schema crate, the recorded one"
    );
    assert_eq!(
        get("acp_protocol"),
        citrate_acp_host::pin::protocol_version().to_string()
    );
}
