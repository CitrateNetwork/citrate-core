// L5-WP04 (planset v060, L5 section 4, AR-E7.2, F-16): the licence gate and the download
// preflight. The licence is WP02's derivation over the Hugging Face card facts; acceptances live
// in `<models>/licenses.json`; an acceptance needs the single-use id of the sheet the member
// saw. Nothing here touches the network or a model file.

use super::model_caps::{Acceptance, HfModelInfo};
use super::model_license::{
    accept, disk_preflight, gated_note, is_accepted, license_key, license_of, offer,
    read_acceptances, require_accepted, LicenseAcceptance, ACCEPT_TTL_MS, DISK_MARGIN_BYTES,
    LICENSES_FILE,
};

const NOW: u64 = 1_764_400_000_000;
const C1: &str = "8903cb408c7df39cde2ed15fac397e6d7be92951";
const C2: &str = "2a8538c2e2d4687953a86c422c7c623cfd022880";

fn card(license: Option<&str>, name: Option<&str>, link: Option<&str>, gated: bool) -> HfModelInfo {
    HfModelInfo {
        repo: "acme/m-GGUF".into(),
        commit: Some(C1.into()),
        license: license.map(str::to_string),
        license_name: name.map(str::to_string),
        license_link: link.map(str::to_string),
        gated: Some(gated),
        ..HfModelInfo::default()
    }
}

fn tmp(tag: &str) -> std::path::PathBuf {
    let n: u64 = rand::random();
    let d = std::env::temp_dir().join(format!("citrate-core-license-{tag}-{n:016x}"));
    std::fs::create_dir_all(&d).expect("tmp dir");
    d
}

#[test]
fn osi_licences_need_no_acceptance() {
    let dir = tmp("osi");
    for id in [
        "apache-2.0",
        "MIT",
        "bsd-2-clause",
        "bsd-3-clause",
        "cc-by-4.0",
    ] {
        let l = license_of(Some(&card(Some(id), None, None, false)));
        assert_eq!(l.acceptance, Acceptance::NotNeeded, "{id}");
        require_accepted(&dir, "acme/m-GGUF", C1, &l).expect("no sheet for an open licence");
    }
    // Gemma 4 at its pinned commit: Apache-2.0, not gated, so the onboarding path never sees a sheet.
    let gemma = license_of(Some(&card(Some("apache-2.0"), None, None, false)));
    assert_eq!(license_key(&gemma), "Apache-2.0");
    assert!(
        read_acceptances(&dir).is_empty(),
        "nothing is recorded for an open licence"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn other_and_unknown_need_acceptance() {
    let dir = tmp("other");
    let other = license_of(Some(&card(
        Some("other"),
        Some("acme-community"),
        Some("https://example.com/licence"),
        false,
    )));
    assert_eq!(other.acceptance, Acceptance::Needed);
    assert_eq!(license_key(&other), "acme-community");
    assert_eq!(other.url.as_deref(), Some("https://example.com/licence"));
    let err = require_accepted(&dir, "acme/m-GGUF", C1, &other).expect_err("refused");
    assert!(err.starts_with("LicenseNotAccepted:"), "{err}");
    assert!(
        err.contains("acme-community") && err.contains(&C1[..7]),
        "{err}"
    );
    // No card at all (a GitHub release, or a card without a licence): unknown, so needed.
    for l in [
        license_of(None),
        license_of(Some(&card(None, None, None, false))),
    ] {
        assert_eq!(l.acceptance, Acceptance::Needed);
        assert_eq!(license_key(&l), "unknown");
        assert!(require_accepted(&dir, "o/r", "v1", &l).is_err());
    }
    // A non-open SPDX id, and an open one on a gated repo, need acceptance too.
    for l in [
        license_of(Some(&card(Some("cc-by-nc-4.0"), None, None, false))),
        license_of(Some(&card(Some("llama3.2"), None, None, false))),
        license_of(Some(&card(Some("apache-2.0"), None, None, true))),
    ] {
        assert_eq!(l.acceptance, Acceptance::Needed, "{l:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn acceptance_is_bound_to_repo_commit_and_licence() {
    let dir = tmp("bound");
    let l = license_of(Some(&card(
        Some("other"),
        Some("acme-community"),
        None,
        false,
    )));
    let key = license_key(&l);
    let sheet = offer("acme/m-GGUF", C1, &key, NOW);
    let acc = accept(&dir, &sheet, "acme/m-GGUF", C1, &key, NOW + 1).expect("accepted");
    assert_eq!(
        acc,
        LicenseAcceptance {
            repo: "acme/m-GGUF".into(),
            commit: C1.into(),
            license_key: key.clone(),
            accepted_at_ms: NOW + 1,
        }
    );
    assert!(is_accepted(&dir, "acme/m-GGUF", C1, &key));
    require_accepted(&dir, "acme/m-GGUF", C1, &l).expect("now allowed");
    // Another commit, another repo or another licence is not covered by it.
    assert!(!is_accepted(&dir, "acme/m-GGUF", C2, &key));
    assert!(!is_accepted(&dir, "acme/other-GGUF", C1, &key));
    assert!(!is_accepted(&dir, "acme/m-GGUF", C1, "llama3.2"));
    assert!(require_accepted(&dir, "acme/m-GGUF", C2, &l).is_err());
    // It is on disk, in the camelCase shape, and survives a restart (a fresh read).
    let raw = std::fs::read_to_string(dir.join(LICENSES_FILE)).expect("file");
    assert!(
        raw.contains("\"licenseKey\":\"acme-community\"") && raw.contains("\"acceptedAtMs\""),
        "{raw}"
    );
    assert_eq!(read_acceptances(&dir), vec![acc.clone()]);
    // Accepting the same thing again records it once.
    let again = offer("acme/m-GGUF", C1, &key, NOW + 2);
    accept(&dir, &again, "acme/m-GGUF", C1, &key, NOW + 3).expect("again");
    assert_eq!(read_acceptances(&dir).len(), 1);
    // A corrupt or oversized file accepts nothing (fail closed), and is never trusted.
    std::fs::write(dir.join(LICENSES_FILE), b"{not json").expect("write");
    assert!(!is_accepted(&dir, "acme/m-GGUF", C1, &key));
    let big = format!(
        "[{}]",
        vec![r#"{"repo":"a/b","commit":"c","licenseKey":"k","acceptedAtMs":1}"#; 20_000].join(",")
    );
    std::fs::write(dir.join(LICENSES_FILE), big).expect("write");
    assert!(read_acceptances(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agent_cannot_accept() {
    let dir = tmp("agent");
    let key = "acme-community";
    // No sheet id, a made-up id, or an id for another repo, commit or licence: refused.
    assert!(accept(&dir, "", "acme/m-GGUF", C1, key, NOW).is_err());
    assert!(accept(
        &dir,
        "00112233445566778899aabbccddeeff",
        "acme/m-GGUF",
        C1,
        key,
        NOW
    )
    .is_err());
    let t = offer("acme/m-GGUF", C1, key, NOW);
    assert!(
        accept(&dir, &t, "acme/m-GGUF", C2, key, NOW).is_err(),
        "bound to the commit"
    );
    let t = offer("acme/m-GGUF", C1, key, NOW);
    assert!(
        accept(&dir, &t, "acme/m-GGUF", C1, "other", NOW).is_err(),
        "bound to the licence"
    );
    // Single use, and it expires.
    let t = offer("acme/m-GGUF", C1, key, NOW);
    accept(&dir, &t, "acme/m-GGUF", C1, key, NOW).expect("first use");
    assert!(
        accept(&dir, &t, "acme/m-GGUF", C1, key, NOW).is_err(),
        "single use"
    );
    let t = offer("acme/m-GGUF", C1, key, NOW);
    assert!(
        accept(&dir, &t, "acme/m-GGUF", C1, key, NOW + ACCEPT_TTL_MS).is_err(),
        "expired"
    );
    assert!(!is_accepted(&tmp("agent-none"), "acme/m-GGUF", C1, key));
    // No agent tool or MCP tool can reach it: the IPC is the member's sheet only.
    for (name, src) in [
        (
            "harness.ts",
            include_str!("../../../../src/agent/harness.ts"),
        ),
        (
            "knowledgeSearch.ts",
            include_str!("../../../../src/agent/knowledgeSearch.ts"),
        ),
        (
            "node_mcp_protocol.rs",
            include_str!("../../node_mcp_protocol.rs"),
        ),
        ("mem_mcp_bridge.rs", include_str!("../../mem_mcp_bridge.rs")),
    ] {
        assert!(
            !src.contains("license_accept") && !src.contains("licenseAccept"),
            "{name}"
        );
    }
    // The command is registered for the main window only (lane L5's permission set).
    let perms = include_str!("../../../permissions/l5-commands.toml");
    assert!(perms.contains("\"model_license_accept\""));
    assert!(include_str!("../../commands/l5.rs")
        .contains("lanes::l5::model_license::model_license_accept,"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gated_repo_without_token_explains_where_to_add_it() {
    let gated = license_of(Some(&card(Some("apache-2.0"), None, None, true)));
    let needs_token = crate::hf_auth::FetchError::Gated { token_sent: false }.to_string();
    assert_eq!(
        gated_note(&gated, false).as_deref(),
        Some(needs_token.as_str())
    );
    let with = gated_note(&gated, true).expect("a note");
    assert!(with.contains("connected Hugging Face token"), "{with}");
    let open = license_of(Some(&card(Some("apache-2.0"), None, None, false)));
    assert_eq!(gated_note(&open, false), None);
}

#[test]
fn disk_preflight_needs_the_file_plus_256_mib_before_any_byte() {
    assert_eq!(DISK_MARGIN_BYTES, 256 * 1024 * 1024);
    let size = 4_590_807_392;
    disk_preflight(Some(size + DISK_MARGIN_BYTES), size).expect("exactly enough");
    let err =
        disk_preflight(Some(size + DISK_MARGIN_BYTES - 1), size).expect_err("short by a byte");
    assert!(err.starts_with("DiskFull:"), "{err}");
    assert!(err.contains("4.9 GB") && err.contains("free"), "{err}");
    // An unknown free space is not a refusal (the download path still checks as it writes).
    disk_preflight(None, size).expect("unknown");
}

#[test]
fn gemma_license_file_names_the_pinned_revision() {
    let notice = include_str!("../../../licenses/gemma-4.LICENSE");
    let head: String = notice.lines().take(6).collect::<Vec<_>>().join("\n");
    for pin in [crate::model::DEFAULT_PIN, crate::model::SMALL_PIN] {
        assert!(head.contains(pin.hf_repo), "{}", pin.hf_repo);
        assert!(
            head.contains(pin.hf_revision),
            "the notice names {} at {}",
            pin.hf_repo,
            pin.hf_revision
        );
    }
    assert!(
        !notice.contains("b8093469224f83f5c38f691eb906c380e9e63114"),
        "the old revision is gone (E21)"
    );
}

#[test]
fn tripwire_the_catalog_download_gates_before_the_transport() {
    let src = include_str!("../../model_catalog.rs");
    let f = &src[src
        .find("pub async fn model_catalog_download(")
        .expect("fn")..];
    let f = &f[..f.find("\n}\n").expect("ends")];
    let gate = f.find("require_accepted(").expect("licence gate");
    let disk = f.find("disk_preflight(").expect("disk preflight");
    let transport = f.find("UreqModelTransport::new(").expect("transport");
    assert!(
        gate < transport && disk < transport,
        "licence and disk are checked before any request for bytes"
    );
}
