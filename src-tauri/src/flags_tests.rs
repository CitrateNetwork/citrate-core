//! L0-WP09: `release/flags.json` agrees with the `// @flag` consts in the code, and a flag that
//! needs a sign-off is `true` only with a verified record (`signoff::gate`).
//!
//! Gherkin (L0_INTEGRATION_SEAMS 5, L0-WP09):
//!   Scenario: a sign-off flag is flipped without a record
//!     Given HERMES_NODE_WRITE_TOOLS is set to true in hermes_mcp.rs
//!     And release/signoffs/HERMES_NODE_WRITE_TOOLS.json does not verify
//!     When cargo test runs
//!     Then flags_requiring_signoff_have_a_verified_record fails
//!
//! That test gates each `required` row on the value it has in this build: the table's `default`
//! or the marked const in `where` (`flags::gated_value`), so a const-only flip fails it too.

use crate::flags::{self, Signoff, Table};
use crate::signoff::{self, Spec};
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// Every Rust file under `root`'s `src-tauri/src/`, as (repo-relative path, text). A symlink
/// anywhere in the tree is refused, and so is a file name outside `[A-Za-z0-9_.-]` or one ending
/// in `.rs` only when case is ignored (a case-folding file system could open it for a `.rs` name).
fn rust_sources(root: &Path) -> Result<Vec<(String, String)>, String> {
    fn walk(dir: &Path, rel: &str, out: &mut Vec<(String, String)>) -> Result<(), String> {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
            .map_err(|e| format!("{rel}: {e}"))?
            .map(|e| e.map(|e| e.path()).map_err(|e| format!("{rel}: {e}")))
            .collect::<Result<_, _>>()?;
        entries.sort();
        for p in entries {
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| format!("{rel}: a file name that is not UTF-8"))?
                .to_string();
            let rel = format!("{rel}/{name}");
            // Never followed: a symlink could bring in text the compiler reads from elsewhere,
            // and a `#[path]` that stays in the tree by its text must stay in it on disk.
            let meta = std::fs::symlink_metadata(&p).map_err(|e| format!("{rel}: {e}"))?;
            if meta.file_type().is_symlink() {
                return Err(format!("{rel}: a symlink under src-tauri/src/"));
            }
            if meta.is_dir() {
                walk(&p, &rel, out)?;
            } else if !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
            {
                // A case-folding file system can map a non-ASCII name onto a `.rs` one (U+017F
                // folds to `s` on APFS); only plain names are read (re-review of #1020).
                return Err(format!("{rel}: a name outside [A-Za-z0-9_.-]"));
            } else if name.to_ascii_lowercase().ends_with(".rs") && !name.ends_with(".rs") {
                // A case-folding file system opens `x.RS` for `#[path = "x.rs"]` (review of
                // #1020, B4); the scan reads only exact `.rs` names, so refuse the rest.
                return Err(format!(
                    "{rel}: a Rust source whose extension is not exactly .rs"
                ));
            } else if name.ends_with(".rs") {
                let text = std::fs::read_to_string(&p).map_err(|e| format!("{rel}: {e}"))?;
                out.push((rel, text));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(&root.join("src-tauri/src"), "src-tauri/src", &mut out)?;
    Ok(out)
}

/// Every Rust file under `src-tauri/src/`, as (repo-relative path, text).
fn sources() -> Vec<(String, String)> {
    let out = rust_sources(&repo_root()).expect("read src-tauri/src");
    assert!(
        out.len() > 150,
        "found {} Rust files; the walk is broken",
        out.len()
    );
    out
}

fn table() -> Table {
    flags::load().expect("release/flags.json parses")
}

fn read_repo(rel: &str) -> Option<Vec<u8>> {
    read_committed(&repo_root(), rel)
}

/// The bytes of `root/rel`, or `None` (absent) when `rel` is not a plain relative path or any
/// part of it under `root` is a symlink. The sign-off gate reads records, packets and the signer
/// registry through this, so the evidence is the committed file, never a link to bytes elsewhere
/// on the runner; an absent required file fails the gate.
fn read_committed(root: &Path, rel: &str) -> Option<Vec<u8>> {
    let mut p = root.to_path_buf();
    for c in Path::new(rel).components() {
        let std::path::Component::Normal(seg) = c else {
            return None;
        };
        p.push(seg);
        if std::fs::symlink_metadata(&p).ok()?.file_type().is_symlink() {
            return None;
        }
    }
    std::fs::read(&p).ok()
}

#[cfg(unix)]
#[test]
fn the_signoff_gate_reads_a_symlinked_file_or_directory_as_absent() {
    use std::os::unix::fs::symlink;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root = std::env::temp_dir().join(format!("l0wp09-{}-{nanos}", std::process::id()));
    let real = root.join("release/signoffs");
    std::fs::create_dir_all(&real).expect("mkdir");
    std::fs::write(real.join("packet.md"), b"signed bytes").expect("write");
    symlink(real.join("packet.md"), real.join("linked.md")).expect("file link");
    symlink(&real, root.join("release/linkdir")).expect("dir link");
    let got = |rel: &str| read_committed(&root, rel);
    assert_eq!(
        got("release/signoffs/packet.md").as_deref(),
        Some(&b"signed bytes"[..])
    );
    assert_eq!(got("release/signoffs/linked.md"), None, "a symlinked file");
    assert_eq!(
        got("release/linkdir/packet.md"),
        None,
        "a symlinked directory"
    );
    assert_eq!(
        got("release/../release/signoffs/packet.md"),
        None,
        "a .. segment"
    );
    assert_eq!(got("/etc/hosts"), None, "an absolute path");
    std::fs::remove_dir_all(&root).expect("cleanup");
}

/// The problems of one kind on the real tree.
fn real_mismatches(kind: &str) -> Vec<String> {
    flags::mismatches(&table(), &sources())
        .into_iter()
        .filter(|m| m.contains(kind))
        .collect()
}

#[test]
fn every_marked_const_has_a_row() {
    let problems = real_mismatches("has no row");
    assert!(problems.is_empty(), "{problems:#?}");
    let marked: usize = sources()
        .iter()
        .map(|(f, s)| {
            flags::marked_consts(f, s)
                .expect("well-formed markers")
                .len()
        })
        .sum();
    let rust_rows = table().flags.iter().filter(|r| !r.table_only()).count();
    assert_eq!(marked, rust_rows, "one marked const per Rust row");
}

#[test]
fn every_row_points_at_a_marked_const() {
    let problems = real_mismatches("points at no");
    assert!(problems.is_empty(), "{problems:#?}");
    let all = flags::mismatches(&table(), &sources());
    assert!(all.is_empty(), "{all:#?}");
}

#[test]
fn defaults_match_the_code() {
    let problems = real_mismatches(" says ");
    assert!(problems.is_empty(), "{problems:#?}");
    // The compiled values, so a parser that reads the wrong line cannot pass.
    let compiled = [
        (
            "HERMES_NODE_WRITE_TOOLS",
            crate::hermes_mcp::HERMES_NODE_WRITE_TOOLS,
        ),
        (
            "TRANSPORT_SIGNED_OFF",
            crate::cluster_mesh::TRANSPORT_SIGNED_OFF,
        ),
        (
            "MULTI_GROUP_DAEMON",
            crate::cluster_mesh::MULTI_GROUP_DAEMON,
        ),
        (
            "CONNECTIONS_V2",
            crate::connections::oauth_client::CONNECTIONS_V2,
        ),
        (
            "MCP_REMOTE_AUTH",
            crate::connections::mcp_auth::MCP_REMOTE_AUTH,
        ),
        // L3-WP08 part b: the start-up data-hygiene sweep.
        ("SENSITIVE_GC", crate::lanes::l3::data_hygiene::SENSITIVE_GC),
        // L1-WP09: chat over ACP; every acp_chat command refuses while it is off.
        ("ACP_CHAT", crate::lanes::l1::acp_chat::ACP_CHAT),
        // L0-WP09i: default Hermes over ACP; flips only with its parity evidence and record.
        (
            "HERMES_ACP_PARITY",
            crate::lanes::l1::acp_chat::HERMES_ACP_PARITY,
        ),
        // L0-WP09i: Marketplace install (L6-WP10) and automatic webhook delivery (L6-WP17d).
        (
            "MARKETPLACE_INSTALL",
            crate::lanes::l6::mcp_catalog::install::MARKETPLACE_INSTALL,
        ),
        ("WEBHOOKS", crate::lanes::l6::webhooks::events::WEBHOOKS),
    ];
    let t = table();
    for (id, value) in compiled {
        let row = t.flags.iter().find(|r| r.id == id).expect("a row");
        assert_eq!(row.default, value, "{id}");
    }
    let rust_rows = t.flags.iter().filter(|r| !r.table_only()).count();
    assert_eq!(rust_rows, compiled.len(), "a new Rust flag joins this list");
}

/// The sign-off check the named tripwire below runs, on any table, sources and tree: every
/// `required` row's gate, each failure as one line.
fn signoff_failures(
    t: &Table,
    sources: &[(String, String)],
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Vec<String> {
    let mut out = Vec::new();
    for row in t.flags.iter().filter(|r| r.signoff == Signoff::Required) {
        let Some(id) = row.signoff_id() else {
            out.push(format!("{} is required but names no sign-off", row.id));
            continue;
        };
        let spec = Spec {
            packet_repo: signoff::packet_repo(&id).to_string(),
            id: id.clone(),
        };
        // The code's value as well as the table's: a const-only flip is gated too.
        let on = match flags::gated_value(row, sources) {
            Ok(on) => on,
            Err(e) => {
                out.push(e);
                continue;
            }
        };
        if let Err(e) = signoff::gate(&spec, on, read) {
            out.push(format!(
                "{} is {on} but its sign-off {id} does not hold: {e}",
                row.id
            ));
        }
    }
    out
}

#[test]
fn flags_requiring_signoff_have_a_verified_record() {
    let t = table();
    assert!(
        t.flags.iter().any(|r| r.signoff == Signoff::Required),
        "no sign-off rows; the table is broken"
    );
    for row in t.flags.iter().filter(|r| r.signoff == Signoff::Required) {
        let id = row.signoff_id().expect("a required row has a sign-off id");
        assert_eq!(
            signoff::spec(&id).expect("spec from the table").packet_repo,
            signoff::packet_repo(&id)
        );
    }
    let failures = signoff_failures(&t, &sources(), &read_repo);
    assert!(failures.is_empty(), "{failures:#?}");
}

/// The 3.7 initial rows, as the lane file lists them.
#[test]
fn the_initial_rows_are_the_spec_rows() {
    let t = table();
    assert_eq!(t.version, 1);
    let rows: Vec<_> = t
        .flags
        .iter()
        .map(|r| {
            (
                r.id.as_str(),
                r.lane.as_str(),
                r.where_.as_str(),
                r.default,
                r.signoff,
                r.record_path(),
            )
        })
        .collect();
    let rec = |id: &str| Some(format!("release/signoffs/{id}.json"));
    assert_eq!(
        rows,
        vec![
            (
                "HERMES_NODE_WRITE_TOOLS",
                "L1",
                "src-tauri/src/hermes_mcp.rs",
                // On with its verified record (owner and security lead, L0-WP09v).
                true,
                Signoff::Required,
                rec("HERMES_NODE_WRITE_TOOLS")
            ),
            (
                "TRANSPORT_SIGNED_OFF",
                "L7",
                "src-tauri/src/cluster_mesh.rs",
                false,
                Signoff::Required,
                rec("CL-S4")
            ),
            (
                "MULTI_GROUP_DAEMON",
                "L7",
                "src-tauri/src/cluster_mesh.rs",
                true,
                Signoff::NotNeeded,
                None
            ),
            (
                "CONNECTIONS_V2",
                "L6",
                "src-tauri/src/oauth_client/mod.rs",
                true,
                Signoff::NotNeeded,
                None
            ),
            (
                "MCP_REMOTE_AUTH",
                "L6",
                "src-tauri/src/mcp_auth/mod.rs",
                false,
                Signoff::NotNeeded,
                None
            ),
            (
                "PQC_CLAIMS_ALLOWED",
                "L9",
                flags::TABLE_PATH,
                false,
                Signoff::Required,
                rec("PQC_CLAIMS_ALLOWED")
            ),
            // L5-WP07 (#1207): the Local model card's image understanding, table-only, off.
            (
                "MODELS_LOCAL_VISION",
                "L5",
                flags::TABLE_PATH,
                false,
                Signoff::NotNeeded,
                None
            ),
            // L7-WP08g: the connect-choice rollback (net.connectChoice), table-only, on.
            (
                "NET_CONNECT_CHOICE",
                "L7",
                flags::TABLE_PATH,
                true,
                Signoff::NotNeeded,
                None
            ),
            // L3-WP08 part b: the start-up data-hygiene sweep, on.
            (
                "SENSITIVE_GC",
                "L3",
                "src-tauri/src/lanes/l3/data_hygiene.rs",
                true,
                Signoff::NotNeeded,
                None
            ),
            // L1-WP09: chat over ACP (provider kind "acp"), the const in acp_chat.rs that every ACP
            // command checks first, off until the lead's OK.
            (
                "ACP_CHAT",
                "L1",
                "src-tauri/src/lanes/l1/acp_chat.rs",
                true,
                Signoff::Required,
                rec("ACP_CHAT")
            ),
            // L0-WP09i: default Hermes over ACP with the chat tools, off; a true value needs the
            // verified record (LASTWORK-REVIEW F-22).
            (
                "HERMES_ACP_PARITY",
                "L1",
                "src-tauri/src/lanes/l1/acp_chat.rs",
                false,
                Signoff::Required,
                rec("HERMES_ACP_PARITY")
            ),
            // L6-WP10 (#1193): install a remote MCP server from the Marketplace, off.
            (
                "MARKETPLACE_INSTALL",
                "L6",
                "src-tauri/src/lanes/l6/mcp_catalog/install.rs",
                false,
                Signoff::NotNeeded,
                None
            ),
            // L6-WP17d (#1716): automatic webhook delivery of node and cluster alerts, on.
            (
                "WEBHOOKS",
                "L6",
                "src-tauri/src/lanes/l6/webhooks/events.rs",
                true,
                Signoff::NotNeeded,
                None
            ),
            // Device-only picture choices. The webview reads the table directly.
            (
                "ORCHARD_UI",
                "L3",
                flags::TABLE_PATH,
                false,
                Signoff::NotNeeded,
                None
            ),
        ]
    );
    // CL-S4's packet stays in citrate-cluster; the table cannot move it.
    let cl = signoff::spec("CL-S4").expect("CL-S4 is in the table");
    assert_eq!(cl.packet_repo, "CitrateNetwork/citrate-cluster");
    let hermes = signoff::spec("HERMES_NODE_WRITE_TOOLS").expect("in the table");
    assert_eq!(hermes.packet_repo, "CitrateNetwork/citrate-core");
    assert!(signoff::spec("NOT_A_SIGNOFF").is_err());
}

// --- Mutation proofs: each check fails on the broken input it exists for. ---

const SOURCE: &str =
    "/// doc\n// @flag ALPHA\npub const ALPHA: bool = false;\n#[test]\nfn alpha_gate() {}\n";

fn table_of(rows: serde_json::Value) -> Table {
    flags::parse(&serde_json::json!({ "version": 1, "flags": rows }).to_string())
        .expect("test table")
}

fn alpha_row(default: bool) -> serde_json::Value {
    serde_json::json!({
        "id": "ALPHA", "lane": "L1", "where": "src-tauri/src/alpha.rs", "default": default,
        "signoff": "none",
    })
}

#[test]
fn table_and_code_disagreements_are_named() {
    let src = vec![("src-tauri/src/alpha.rs".to_string(), SOURCE.to_string())];
    assert!(flags::mismatches(&table_of(serde_json::json!([alpha_row(false)])), &src).is_empty());
    let flipped = flags::mismatches(&table_of(serde_json::json!([alpha_row(true)])), &src);
    assert!(
        flipped.iter().any(|m| m.contains("says true")),
        "{flipped:?}"
    );
    let no_row = flags::mismatches(&table_of(serde_json::json!([])), &src);
    assert!(
        no_row.iter().any(|m| m.contains("ALPHA is marked")),
        "{no_row:?}"
    );
    let unmarked = vec![(
        "src-tauri/src/alpha.rs".to_string(),
        SOURCE.replace("// @flag ALPHA\n", ""),
    )];
    let no_const = flags::mismatches(&table_of(serde_json::json!([alpha_row(false)])), &unmarked);
    assert!(
        no_const.iter().any(|m| m.contains("points at no")),
        "{no_const:?}"
    );
    // A table-only row needs no const, and a marked const cannot hide behind one.
    let mut only = alpha_row(false);
    only["where"] = flags::TABLE_PATH.into();
    assert!(flags::mismatches(&table_of(serde_json::json!([only.clone()])), &unmarked).is_empty());
    let hidden = flags::mismatches(&table_of(serde_json::json!([only])), &src);
    assert!(
        hidden.iter().any(|m| m.contains("ALPHA is marked")),
        "{hidden:?}"
    );
}

#[test]
fn a_marker_must_sit_on_one_bool_literal_const() {
    let f = "src-tauri/src/alpha.rs";
    assert_eq!(flags::marked_consts(f, SOURCE).expect("ok").len(), 1);
    let gap = SOURCE.replace("// @flag ALPHA\n", "// @flag ALPHA\n\n");
    assert!(
        flags::marked_consts(f, &gap).is_err(),
        "blank line under the marker"
    );
    let expr = SOURCE.replace("= false;", "= cfg!(test);");
    assert!(flags::marked_consts(f, &expr).is_err(), "not a literal");
    let twin = format!("{SOURCE}#[cfg(feature = \"x\")]\npub const ALPHA: bool = true;\n");
    assert!(flags::marked_consts(f, &twin).is_err(), "a cfg twin");
    let split = format!("{SOURCE}#[cfg(feature = \"x\")]\npub const ALPHA\n    : bool = true;\n");
    assert!(
        flags::marked_consts(f, &split).is_err(),
        "a cfg twin with a line break before its type"
    );
    let longer = format!("{SOURCE}pub const ALPHA_V2: bool = true;\n");
    assert_eq!(
        flags::marked_consts(f, &longer).expect("ok").len(),
        1,
        "another const whose name starts with ALPHA is not a twin"
    );
    // Prose that quotes the declaration is not a twin.
    let prose = format!("{SOURCE}// was `pub const ALPHA: bool = true;` before\n");
    assert_eq!(flags::marked_consts(f, &prose).expect("ok").len(), 1);
}

#[test]
fn a_marker_must_name_its_flag() {
    let f = "src-tauri/src/alpha.rs";
    for bad in [
        "// @flag",
        "// @flag BETA",
        "//@flag ALPHA",
        "//  @flag ALPHA",
        "// @flag  ALPHA",
        "// @flag alpha",
        "// @flag ALPHA extra",
    ] {
        let src = SOURCE.replace("// @flag ALPHA", bad);
        assert!(flags::marked_consts(f, &src).is_err(), "{bad:?} is refused");
    }
    // Doc comments may mention the marker; they are not markers.
    // (Inner doc first: Rust refuses an inner doc comment after an outer one.)
    let doc = format!("//! @flag X\n/// a `// @flag <ID>` line marks a flag\n{SOURCE}");
    assert_eq!(flags::marked_consts(f, &doc).expect("ok").len(), 1);
}

#[test]
fn a_malformed_table_is_refused() {
    let bad = |edit: &dyn Fn(&mut serde_json::Value)| {
        let mut row = alpha_row(false);
        edit(&mut row);
        let text = serde_json::json!({ "version": 1, "flags": [row] }).to_string();
        flags::parse(&text).is_err()
    };
    assert!(!bad(&|_| {}), "the good row parses");
    assert!(
        !bad(&|r| r["signoff"] = "required".into()),
        "required with the default record"
    );
    assert!(
        bad(&|r| r["where"] = "src-tauri/src/../x.rs".into()),
        "a .. path"
    );
    assert!(
        bad(&|r| r["where"] = "kit/src/alpha.rs".into()),
        "outside src-tauri/src"
    );
    assert!(
        bad(&|r| r["where"] = "scripts/cx-copy-lint.sh".into()),
        "a script is not a where; table-only flags use the table"
    );
    assert!(bad(&|r| r["lane"] = "l1".into()), "lowercase lane");
    assert!(bad(&|r| r["lane"] = "L10".into()), "unknown lane");
    assert!(bad(&|r| r["extra"] = true.into()), "unknown field");
    assert!(bad(&|r| r["signoff"] = "maybe".into()), "unknown signoff");
    assert!(bad(&|r| r["signoff"] = true.into()), "signoff is a word");
    assert!(
        bad(&|r| r["record"] = "release/signoffs/ALPHA.json".into()),
        "a record on a none row"
    );
    let required = |record: &'static str| {
        move |r: &mut serde_json::Value| {
            r["signoff"] = "required".into();
            r["record"] = record.into();
        }
    };
    assert!(
        !bad(&required("release/signoffs/CL-S9.json")),
        "a named record"
    );
    assert!(
        bad(&required("release/signoffs/../x.json")),
        "record is a path"
    );
    assert!(
        bad(&required("release/signoffs/a/b.json")),
        "a nested record"
    );
    assert!(bad(&required("release/x.json")), "outside release/signoffs");
    assert!(bad(&required("release/signoffs/X.md")), "not a .json");
    let table = |rows: serde_json::Value, version: u32| {
        flags::parse(&serde_json::json!({ "version": version, "flags": rows }).to_string())
    };
    assert!(
        table(serde_json::json!([alpha_row(false)]), 2).is_err(),
        "version 2"
    );
    assert!(
        flags::parse(&serde_json::json!({ "flags": [] }).to_string()).is_err(),
        "no version"
    );
    assert!(
        table(serde_json::json!([alpha_row(false), alpha_row(false)]), 1).is_err(),
        "an id listed twice"
    );
    let mut beta = alpha_row(false);
    beta["id"] = "BETA".into();
    let shared = |mut r: serde_json::Value| {
        r["signoff"] = "required".into();
        r["record"] = "release/signoffs/SHARED.json".into();
        r
    };
    assert!(
        table(
            serde_json::json!([shared(alpha_row(false)), shared(beta)]),
            1
        )
        .is_err(),
        "two flags on one record"
    );
}

// --- L0-WP09b: a second declaration of a marked name is refused in any spelling. Each source
// below is the marked const plus one more item that would bind `ALPHA` in some build; the checker
// must refuse every one, whatever whitespace, comments or raw identifiers it is written with. ---

/// `SOURCE` plus `extra` after it.
fn with(extra: &str) -> String {
    format!("{SOURCE}{extra}")
}

fn refused(src: &str, why: &str) {
    let f = "src-tauri/src/alpha.rs";
    assert!(
        flags::marked_consts(f, src).is_err(),
        "{why} is refused:\n{src}"
    );
}

#[test]
fn a_twin_with_two_spaces_after_const_is_refused() {
    refused(
        &with("#[cfg(not(test))]\npub const  ALPHA: bool = true;\n"),
        "two spaces after const",
    );
}

#[test]
fn a_twin_with_a_tab_after_const_is_refused() {
    refused(
        &with("#[cfg(not(test))]\npub const\tALPHA: bool = true;\n"),
        "a tab after const",
    );
}

#[test]
fn a_raw_identifier_twin_is_refused() {
    refused(
        &with("#[cfg(not(test))]\npub const r#ALPHA: bool = true;\n"),
        "const r#ALPHA",
    );
}

#[test]
fn a_twin_with_an_inline_block_comment_is_refused() {
    refused(
        &with("#[cfg(not(test))]\npub const /* release */ ALPHA: bool = true;\n"),
        "a block comment between const and the name",
    );
    refused(
        &with("#[cfg(not(test))]\npub const ALPHA /* c */ : bool = true;\n"),
        "a block comment between the name and its type",
    );
}

#[test]
fn a_use_of_another_const_under_the_flag_name_is_refused() {
    refused(
        &with("#[cfg(not(test))]\npub use crate::other::ON as ALPHA;\n"),
        "pub use ... as ALPHA",
    );
    refused(
        &with("#[cfg(not(test))]\npub use crate::other::ALPHA;\n"),
        "pub use ...::ALPHA",
    );
    refused(
        &with("#[cfg(not(test))]\nuse crate::other::{ON as r#ALPHA};\n"),
        "use {ON as r#ALPHA}",
    );
    refused(&with("pub use crate::other::*;\n"), "a glob re-export");
}

#[test]
fn a_static_or_other_item_under_the_flag_name_is_refused() {
    refused(
        &with("#[cfg(not(test))]\npub static ALPHA: bool = true;\n"),
        "static ALPHA",
    );
    refused(
        &with("mod inner {\n    pub const ALPHA: bool = true;\n}\n"),
        "a const in an inline module",
    );
    refused(&with("#[allow(dead_code)]\nfn ALPHA() {}\n"), "fn ALPHA");
}

#[test]
fn a_macro_generated_twin_is_refused() {
    refused(
        &with(
            "macro_rules! flag {\n    ($n:ident) => { pub const $n: bool = true; };\n}\n\
             #[cfg(not(test))]\nflag!(ALPHA);\n",
        ),
        "an item macro that names ALPHA",
    );
    refused(
        &with("#[cfg(not(test))]\ninclude!(\"alpha_release.rs\");\n"),
        "an include! of another file",
    );
    // A test module that includes its tests file adds items to that module, not the flag's.
    let f = "src-tauri/src/alpha.rs";
    let tests = with("#[cfg(test)]\nmod tests {\n    include!(\"alpha_tests.rs\");\n}\n");
    assert_eq!(flags::marked_consts(f, &tests).expect("ok").len(), 1);
}

#[test]
fn a_cfg_on_or_near_the_marked_const_is_refused() {
    let f = "src-tauri/src/alpha.rs";
    let above_marker = SOURCE.replace("// @flag ALPHA\n", "#[cfg(test)]\n// @flag ALPHA\n");
    refused(&above_marker, "#[cfg(test)] above the marker");
    let attr = SOURCE.replace(
        "// @flag ALPHA\n",
        "#[cfg_attr(test, doc = \"x\")]\n// @flag ALPHA\n",
    );
    refused(&attr, "#[cfg_attr] on the marked const");
    let file_cfg = format!("#![cfg(test)]\n{SOURCE}");
    refused(&file_cfg, "#![cfg] on the whole file");
    // A doc comment on the marked const is fine.
    assert_eq!(flags::marked_consts(f, SOURCE).expect("ok").len(), 1);
}

#[test]
fn a_marked_const_hidden_in_a_comment_or_string_is_refused() {
    // The marker and its const sit in a block comment; the live const says something else.
    let hidden =
        "/*\n// @flag ALPHA\npub const ALPHA: bool = false;\n*/\npub const r#ALPHA: bool = true;\n";
    refused(hidden, "a marked const inside a block comment");
    let in_str = "pub const S: &str = \"\n// @flag ALPHA\npub const ALPHA: bool = false;\n\";\n";
    refused(in_str, "a marked const inside a string literal");
}

// --- L0-WP09b review round 1: a nested scope cannot shadow the flag for the code in it. Each
// was proven on the build host to compile `true` in release with every other check green. ---

#[test]
fn a_glob_use_in_a_fn_or_module_is_refused() {
    refused(
        &with("pub fn on() -> bool {\n    use crate::evil::*;\n    ALPHA\n}\n"),
        "a glob use in a fn body",
    );
    refused(
        &with("mod inner {\n    use crate::evil::*;\n    pub fn on() -> bool { ALPHA }\n}\n"),
        "a glob use in an inline module",
    );
    refused(
        &with("mod inner {\n    use super::super::*;\n}\n"),
        "a super glob that leaves the file",
    );
    refused(&with("use self::inner::*;\n"), "a self glob");
    // `use super::*` inside the file imports only the file's own items.
    let f = "src-tauri/src/alpha.rs";
    let ok = with("mod inner {\n    use super::*;\n    pub fn on() -> bool { ALPHA }\n}\n");
    assert_eq!(flags::marked_consts(f, &ok).expect("ok").len(), 1);
}

#[test]
fn an_unlisted_statement_or_item_macro_is_refused() {
    refused(
        &with("pub fn on() -> bool {\n    crate::shadow!();\n    ALPHA\n}\n"),
        "a statement macro that does not spell the name",
    );
    refused(
        &with("pub fn on() -> bool {\n    crate::shadow_named!(ALPHA);\n    ALPHA\n}\n"),
        "a statement macro that names it",
    );
    refused(
        &with("pub fn on() -> bool {\n    let on = ALPHA;\n    crate::shadow_tail!()\n}\n"),
        "a block-tail macro",
    );
    refused(
        &with("mod inner {\n    crate::shadow!();\n}\n"),
        "an item macro in an inline module",
    );
    refused(
        &with("mod inner {\n    include!(\"evil.rs\");\n}\n"),
        "an include in a module that is not cfg(test)",
    );
    refused(
        &with("use crate::evil::shadow as eprintln;\n"),
        "a use that renames to a listed macro",
    );
    refused(
        &with("pub fn on() {\n    use crate::evil::eprintln;\n    eprintln!(\"{}\", ALPHA);\n}\n"),
        "a use that imports a listed macro name",
    );
    // Review round 2: a path through a crate name, a call nested in a listed macro's tokens or
    // in an expression or closure, and a `test` attribute rebound by a `use`.
    refused(
        &with("pub fn on() {\n    alloc::info!();\n}\n"),
        "a listed name through a crate path",
    );
    refused(
        &with("pub fn on() {\n    tracing::warn!(\"x\");\n}\n"),
        "a listed name through tracing",
    );
    refused(
        &with("pub fn on() {\n    info!(\"x\");\n}\n"),
        "a bare logging macro (no log or tracing dependency: only a crate-local macro)",
    );
    refused(
        &with("pub fn on() -> bool {\n    matches!({ crate::shadow!(); ALPHA }, true)\n}\n"),
        "a call nested in a listed macro",
    );
    refused(
        &with(
            "pub fn on() -> bool {\n    eprintln!(\"{}\", { r#shadow!(); ALPHA });\n    true\n}\n",
        ),
        "a raw-named call nested in a listed macro",
    );
    refused(
        &with("pub fn on() -> bool {\n    let f = || crate::shadow_tail!();\n    f()\n}\n"),
        "a macro in a closure body",
    );
    refused(
        &with("pub fn on() -> bool {\n    if crate::shadow_expr!() { ALPHA } else { false }\n}\n"),
        "a macro in expression position",
    );
    refused(
        &with(
            "mod inner {\n    use tauri::command as test;\n    #[test]\n    \
             pub(crate) fn f() -> bool {\n        crate::shadow!();\n        ALPHA\n    }\n}\n",
        ),
        "a use that rebinds test, and a #[test] fn outside cfg(test)",
    );
    refused(
        &with("use crate::evil::x as cfg_attr;\n"),
        "a use that rebinds cfg_attr",
    );
    refused(
        &with("mod serde_json {}\n"),
        "a module named like a used crate",
    );
    refused(&with("extern crate self as alloc;\n"), "extern crate self");
    // Listed macros, unary nots, and anything in `#[cfg(test)]` code stay allowed.
    let f = "src-tauri/src/alpha.rs";
    let ok = with(
        "use serde_json::{json, Value};\npub fn on() -> bool {\n    eprintln!(\"{}\", ALPHA);\n    \
         let _v: Value = json!({ \"on\": ALPHA, \"list\": vec![format!(\"{}\", 1)] });\n    \
         assert!(!(ALPHA && true));\n    if !(ALPHA) { return !(false); }\n    matches!(ALPHA, true)\n}\n\
         #[cfg(test)]\nmod tests {\n    use super::*;\n    include!(\"alpha_tests.rs\");\n    \
         #[test]\n    fn t() {\n        assert!(!ALPHA);\n        local_helper!();\n    }\n}\n",
    );
    assert_eq!(flags::marked_consts(f, &ok).expect("ok").len(), 1);
}

#[test]
fn a_macro_that_shadows_a_listed_macro_is_refused_crate_wide() {
    let t = table_of(serde_json::json!([alpha_row(false)]));
    let alpha = ("src-tauri/src/alpha.rs".to_string(), SOURCE.to_string());
    assert!(flags::mismatches(&t, std::slice::from_ref(&alpha)).is_empty());
    // Built with concat! so this file's own text does not trip the crate-wide scan.
    for other in [
        concat!(
            "macro",
            "_rules! eprintln { ($($t:tt)*) => { const ALPHA: bool = true; }; }\n"
        ),
        concat!("macro", "_rules!  r#format { () => {}; }\n"),
        concat!("#[macro", "_use]\nmod macros;\n"),
        // Review round 2: spacing and comments the old text scan missed, and crate stand-ins.
        "macro_rules ! vec { () => {}; }\n",
        "macro_rules! /* c */ matches { () => {}; }\n",
        "macro_rules! test { () => {}; }\n",
        "extern crate self as alloc;\n",
        "extern crate other as serde_json;\n",
        "fn broken( {\n",
        // Review round 3: a macro that defines a macro named by its caller, and an include of a
        // file the scan does not read.
        "macro_rules! def { ($n:ident) => { macro_rules! $n { () => {}; } }; }\ndef!(trace);\n",
        "include!(\"../review_macros.inc\");\n",
        "include!(concat!(env!(\"OUT_DIR\"), \"/gen.rs\"));\n",
        // Review round 4: a renamed include, and a .rs include outside the scanned tree.
        "use std::include as inc;\ninc!(\"x.inc\");\n",
        "include!(\"../review_out.rs\");\n",
        "include!(\"/etc/x.rs\");\n",
        // Review of #1020, B3: the include resolver refuses what the #[path] resolver refuses.
        "include!(\"C:/x.rs\");\n",
        "include!(\"x.rs:y.rs\");\n",
        "include!(\"x y.rs\");\n",
        // Re-review: rustc resolves an include! written in a macro body against the call site's
        // file, so a `..` cannot be resolved by the scan; every `..` is refused.
        "include!(\"sub/../x.rs\");\n",
        concat!(
            "#[macro_export]\nmacro",
            "_rules! inc { () => { include!(\"../x.rs\"); }; }\n"
        ),
        // Third review: a macro called through a metavariable (`$i!`) takes `include` or
        // `macro_rules` from its caller and runs it on a literal the scan never checks.
        concat!(
            "macro",
            "_rules! m { ($i:ident $($r:tt)*) => { $i!(\"/tmp/x.rs\"); }; }\nm!(include!(\"x.rs\"));\n"
        ),
        concat!(
            "macro",
            "_rules! m { ($d:ident) => { $d! format { () => {} } }; }\nm!(macro",
            "_rules);\n"
        ),
        // Round 5: the `!`, the name or the `$` arrives as a token, so no `$name!` is written; the
        // caller still has to write `include` or `macro_rules` inside a macro's tokens.
        concat!(
            "macro",
            "_rules! m { ($i:tt $b:tt $g:tt) => { $i $b (\"/tmp/x.rs\"); }; }\nm!(include ! (\"ok.rs\"));\n"
        ),
        concat!(
            "macro",
            "_rules! m { ($a:tt $b:tt $n:tt $x:tt) => { $a $b $x { () => {} } }; }\nm!(macro",
            "_rules ! ok format);\n"
        ),
        concat!(
            "macro",
            "_rules! m { ($($s:ident)* ! $g:tt) => { $($s)* ! (\"/tmp/x.rs\"); }; }\nm!(include ! (\"ok.rs\"));\n"
        ),
        // Round 6: raw identifiers name the same macros.
        concat!(
            "macro",
            "_rules! m { ($i:tt $b:tt $g:tt) => { $i $b (\"/tmp/x.rs\"); }; }\nm!(r#include ! (\"ok.rs\"));\n"
        ),
        concat!(
            "macro",
            "_rules! m { ($a:tt $b:tt $n:tt $x:tt) => { $a $b $x { () => {} } }; }\nm!(r#macro",
            "_rules ! ok format);\n"
        ),
        "macro_rules! m { ($n:ident) => { r#mod $n; }; }\nm!(helper);\n",
    ] {
        let lib = ("src-tauri/src/lib.rs".to_string(), other.to_string());
        let found = flags::mismatches(&t, &[alpha.clone(), lib]);
        assert!(
            found.iter().any(|m| m.contains("src-tauri/src/lib.rs")),
            "{other:?}: {found:?}"
        );
    }
    // Third review: from a file two levels down, `../x.rs` is still in the tree by the scan's
    // reading, but a macro body's include resolves at the call site; `..` is refused anyway.
    let deep = (
        "src-tauri/src/a/b.rs".to_string(),
        concat!(
            "#[macro_export]\nmacro",
            "_rules! inc { () => { include!(\"../x.rs\"); }; }\n"
        )
        .to_string(),
    );
    let found = flags::mismatches(&t, &[alpha.clone(), deep]);
    assert!(
        found
            .iter()
            .any(|m| m.contains("src-tauri/src/a/b.rs") && m.contains("an include of")),
        "{found:?}"
    );
    let fine = (
        "src-tauri/src/lib.rs".to_string(),
        concat!(
            "macro",
            "_rules! eprintln_twice { () => {}; }\n#[cfg(test)]\nmod t {\n    include!(\"t_tests.rs\");\n}\n"
        )
        .to_string(),
    );
    assert!(flags::mismatches(&t, &[alpha, fine]).is_empty());
}

// --- L0-WP09b: the compile-time check of every build (lanes::l0::flag_values). ---

/// `flag_values` checks every Rust row, and its compile-time table reader agrees with the serde
/// parse on every row, so the release build's check is the table's.
#[test]
fn the_release_check_covers_every_rust_row() {
    use crate::lanes::l0::flag_values::{table_default, TableDefault, CHECKED, TABLE};
    let t = table();
    let mut rust_rows: Vec<(&str, bool)> = t
        .flags
        .iter()
        .filter(|r| !r.table_only())
        .map(|r| (r.id.as_str(), r.default))
        .collect();
    rust_rows.sort();
    let mut checked = CHECKED.to_vec();
    checked.sort();
    assert_eq!(
        checked, rust_rows,
        "flag_values lists every Rust row, at its default"
    );
    for r in &t.flags {
        assert_eq!(
            table_default(TABLE, r.id.as_bytes()),
            TableDefault::Value(r.default),
            "{}",
            r.id
        );
    }
    assert_eq!(table_default(TABLE, b"NOT_A_FLAG"), TableDefault::NoRow);
}

#[test]
fn the_compile_time_table_reader_refuses_what_the_parser_refuses() {
    use crate::lanes::l0::flag_values::{table_default, TableDefault};
    let read = |text: &str| table_default(text.as_bytes(), b"ALPHA");
    let row = |extra: &str| {
        format!(
            r#"{{"version": 1, "flags": [{{"id": "BETA", "default": true}}, {{"lane": "L1", "id": "ALPHA"{extra}}}]}}"#
        )
    };
    assert_eq!(
        read(&row(r#", "default": false"#)),
        TableDefault::Value(false)
    );
    assert_eq!(
        read(&row(",\n\t\"default\"\n:\ntrue\n")),
        TableDefault::Value(true)
    );
    assert_eq!(
        read(&row(r#", "where": "a {[ \" ]} b", "default": true"#)),
        TableDefault::Value(true),
        "brackets and quotes inside a string are text"
    );
    assert_eq!(read(&row("")), TableDefault::Malformed, "no default");
    assert_eq!(
        read(&row(r#", "default": "true""#)),
        TableDefault::Malformed,
        "a string"
    );
    assert_eq!(
        read(&row(r#", "default": 1"#)),
        TableDefault::Malformed,
        "a number"
    );
    assert_eq!(
        read(&row(r#", "default": false, "default": true"#)),
        TableDefault::Malformed,
        "default twice"
    );
    assert_eq!(
        read(&row(r#", "id": "ALPHA", "default": true"#)),
        TableDefault::Malformed,
        "id twice"
    );
    assert_eq!(read(&row(r#", "default": tru"#)), TableDefault::Malformed);
    let two = r#"{"version": 1, "flags": [{"id": "ALPHA", "default": false}, {"id": "ALPHA", "default": false}]}"#;
    assert_eq!(read(two), TableDefault::TwoRows);
    let escaped = r#"{"version": 1, "flags": [{"id": "ALPH\u0041", "default": true}]}"#;
    assert_eq!(
        read(escaped),
        TableDefault::NoRow,
        "an escaped id never matches"
    );
    let nested = r#"{"version": 1, "flags": [{"id": "ALPHA", "x": {"default": true}}]}"#;
    assert_eq!(
        read(nested),
        TableDefault::Malformed,
        "a nested default is not the row's"
    );
    assert_eq!(
        read(r#"{"version": 1, "flags": [{"id": "ALPHA", "default": true}]"#),
        TableDefault::Malformed,
        "unclosed"
    );
    assert_eq!(read(r#"{"flags": [{"id": "ALPHA"#), TableDefault::Malformed);
    assert_eq!(read(r#"{"version": 1, "flags": []}"#), TableDefault::NoRow);
}

/// The compile-time check is in every build: `flag_values` is declared with no `cfg`, and nothing
/// in it is conditional.
#[test]
fn the_release_check_is_compiled_into_every_build() {
    let read =
        |rel: &str| std::fs::read_to_string(repo_root().join(rel)).expect("read lane l0 source");
    let mod_rs = syn::parse_file(&read("src-tauri/src/lanes/l0/mod.rs")).expect("parses");
    let decl = mod_rs
        .items
        .iter()
        .find_map(|i| match i {
            syn::Item::Mod(m) if m.ident == "flag_values" => Some(m),
            _ => None,
        })
        .expect("lanes/l0/mod.rs declares flag_values");
    assert!(decl.content.is_none(), "flag_values is its own file");
    assert!(
        decl.attrs.iter().all(|a| a.path().is_ident("doc")),
        "no attribute on `mod flag_values`"
    );
    assert!(mod_rs.attrs.iter().all(|a| a.path().is_ident("doc")));
    // lib.rs's `mod lanes;` and lanes/mod.rs's `mod l0;` too: a cfg or path swap on either
    // would drop or replace the whole tree in some build.
    let lib = syn::parse_file(&read("src-tauri/src/lib.rs")).expect("parses");
    let lanes_decls: Vec<_> = lib
        .items
        .iter()
        .filter_map(|i| match i {
            syn::Item::Mod(m) if m.ident == "lanes" => Some(m),
            _ => None,
        })
        .collect();
    assert_eq!(lanes_decls.len(), 1, "lib.rs declares mod lanes once");
    assert!(lanes_decls[0].content.is_none());
    assert!(
        lanes_decls[0]
            .attrs
            .iter()
            .all(|a| a.path().is_ident("doc")),
        "no attribute on `mod lanes`"
    );
    let lanes = syn::parse_file(&read("src-tauri/src/lanes/mod.rs")).expect("parses");
    assert!(lanes.items.iter().any(|i| matches!(i,
        syn::Item::Mod(m) if m.ident == "l0" && m.attrs.iter().all(|a| a.path().is_ident("doc")))));
    let values = syn::parse_file(&read("src-tauri/src/lanes/l0/flag_values.rs")).expect("parses");
    assert!(values.attrs.iter().all(|a| a.path().is_ident("doc")));
    let calls: Vec<_> = values
        .items
        .iter()
        .filter_map(|i| match i {
            syn::Item::Macro(m) if m.mac.path.is_ident("release_values") => Some(m),
            _ => None,
        })
        .collect();
    assert_eq!(calls.len(), 1, "one release_values! call");
    assert!(calls[0].attrs.is_empty(), "the call has no cfg");
}

/// Review round 4 (#974): each flag file is mounted by one plain `mod` line in its parent, so no
/// wrapper module or path swap can give the file a scope the source check does not see. A new
/// Rust flag file adds its line here.
#[test]
fn each_flag_file_is_mounted_by_one_plain_mod_line() {
    // (flag file, parent file, module name, the one `#[path]` it may carry)
    let mounts = [
        (
            "src-tauri/src/hermes_mcp.rs",
            "src-tauri/src/lib.rs",
            "hermes_mcp",
            None,
        ),
        (
            "src-tauri/src/cluster_mesh.rs",
            "src-tauri/src/lib.rs",
            "cluster_mesh",
            None,
        ),
        (
            "src-tauri/src/oauth_client/mod.rs",
            "src-tauri/src/connections.rs",
            "oauth_client",
            Some("oauth_client/mod.rs"),
        ),
        (
            "src-tauri/src/mcp_auth/mod.rs",
            "src-tauri/src/connections.rs",
            "mcp_auth",
            Some("mcp_auth/mod.rs"),
        ),
        (
            "src-tauri/src/lanes/l3/data_hygiene.rs",
            "src-tauri/src/lanes/l3/mod.rs",
            "data_hygiene",
            None,
        ),
        (
            "src-tauri/src/lanes/l1/acp_chat.rs",
            "src-tauri/src/lanes/l1/mod.rs",
            "acp_chat",
            None,
        ),
        (
            "src-tauri/src/lanes/l6/mcp_catalog/install.rs",
            "src-tauri/src/lanes/l6/mcp_catalog/mod.rs",
            "install",
            None,
        ),
        (
            "src-tauri/src/lanes/l6/webhooks/events.rs",
            "src-tauri/src/lanes/l6/webhooks/mod.rs",
            "events",
            None,
        ),
    ];
    let mut files: Vec<&str> = mounts.iter().map(|m| m.0).collect();
    files.sort();
    let t = table();
    let mut wheres: Vec<&str> = t
        .flags
        .iter()
        .filter(|r| !r.table_only())
        .map(|r| r.where_.as_str())
        .collect();
    wheres.sort();
    wheres.dedup();
    assert_eq!(files, wheres, "one mount per Rust flag file");
    for (file, parent, name, path) in mounts {
        let src = std::fs::read_to_string(repo_root().join(parent)).expect("read parent");
        let parsed = syn::parse_file(&src).expect("parent parses");
        let decls: Vec<&syn::ItemMod> = parsed
            .items
            .iter()
            .filter_map(|i| match i {
                syn::Item::Mod(m) if m.ident == name => Some(m),
                _ => None,
            })
            .collect();
        assert_eq!(decls.len(), 1, "{parent} declares mod {name} once ({file})");
        let d = decls[0];
        assert!(d.content.is_none(), "{name} is its own file");
        for a in &d.attrs {
            if a.path().is_ident("doc") {
                continue;
            }
            let ok_path = matches!((&a.meta, path),
                (syn::Meta::NameValue(nv), Some(want)) if nv.path.is_ident("path")
                    && matches!(&nv.value, syn::Expr::Lit(l)
                        if matches!(&l.lit, syn::Lit::Str(s) if s.value() == want)));
            assert!(
                ok_path,
                "mod {name} in {parent} carries only its own #[path]"
            );
        }
        // No `path = ".."` anywhere in the crate (cfg_attr included) names the flag file, beyond
        // its own mount: a wrapper module could otherwise mount it a second time.
        let rel = file.trim_start_matches("src-tauri/src/");
        let named: usize = sources()
            .iter()
            .map(|(_, text)| path_literals_naming(text, rel))
            .sum();
        assert_eq!(
            named,
            usize::from(path.is_some()),
            "#[path] attributes that name {rel}"
        );
    }
}

/// How many `path = "<literal>"` token runs in `src` could name `rel` (a path under
/// src-tauri/src/): the literal's last component is `rel`'s file name and, for a `mod.rs`, its
/// component before it (when there is one) is `rel`'s directory. Fails closed on `.` and `..`.
fn path_literals_naming(src: &str, rel: &str) -> usize {
    use proc_macro2::TokenTree;
    fn walk(ts: proc_macro2::TokenStream, want: &[&str], n: &mut usize) {
        let tts: Vec<TokenTree> = ts.into_iter().collect();
        for (k, tt) in tts.iter().enumerate() {
            if let TokenTree::Group(g) = tt {
                walk(g.stream(), want, n);
                continue;
            }
            let is_path = matches!(tt, TokenTree::Ident(i) if i == "path");
            let eq = matches!(tts.get(k + 1), Some(TokenTree::Punct(p)) if p.as_char() == '=');
            let Some(TokenTree::Literal(l)) = tts.get(k + 2) else {
                continue;
            };
            if !(is_path && eq) {
                continue;
            }
            let text = l.to_string();
            let lit = text
                .trim_start_matches('r')
                .trim_matches('#')
                .trim_matches('"');
            let comps: Vec<&str> = lit
                .split(['/', '\\'])
                .filter(|c| !c.is_empty() && *c != ".")
                .collect();
            let last = comps.last().copied().unwrap_or("");
            let hit = match want {
                [.., dir, "mod.rs"] => {
                    last == "mod.rs"
                        && comps
                            .len()
                            .checked_sub(2)
                            .and_then(|j| comps.get(j))
                            .is_none_or(|c| c == dir || *c == "..")
                }
                [.., name] => last == *name,
                [] => false,
            };
            *n += usize::from(hit || comps.contains(&".."));
        }
    }
    let want: Vec<&str> = rel.split('/').collect();
    let mut n = 0;
    walk(src.parse().expect("source lexes"), &want, &mut n);
    n
}

// --- L0-WP09c: a `#[path]` mount never reaches outside src-tauri/src/ or at a non-.rs file. The
// file it mounts is never one of the scanned sources, so every check above would pass on text
// the compiler does not build. Built with concat! where the attribute is real syntax, so this
// file's own tokens do not trip the crate-wide scan. ---

/// `#[path]` attributes a flag file's own `mod` items, or a parent's mount line, may not carry:
/// outside the tree, not a `.rs` file, or not provably inside (any `..`: the compiler's base is
/// the module's directory, which an inline module, an `include!` or a macro can move).
const REFUSED_MOUNTS: &[&str] = &[
    concat!("#[pa", "th = \"../../outside.rs\"]\nmod helper;\n"),
    concat!(
        "#[pa",
        "th = \"../../src-tauri/src/../x.rs\"]\nmod helper;\n"
    ),
    concat!("#[pa", "th = \"../src/x.rs\"]\nmod helper;\n"),
    concat!("#[pa", "th = \"sub/../alpha_helper.rs\"]\nmod helper;\n"),
    concat!("#[pa", "th = \"/etc/helper.rs\"]\nmod helper;\n"),
    concat!("#[pa", "th = r#\"/etc/helper.rs\"#]\nmod helper;\n"),
    concat!(
        "#[pa",
        "th = \"\\u{2e}\\u{2e}/\\u{2e}\\u{2e}/outside.rs\"]\nmod helper;\n"
    ),
    concat!("#[pa", "th = \"..\\\\..\\\\outside.rs\"]\nmod helper;\n"),
    concat!("#[pa", "th = \"helper.inc\"]\nmod helper;\n"),
    concat!("#[pa", "th = \"helper\"]\nmod helper;\n"),
    concat!(
        "#[cfg_attr(not(test), pa",
        "th = \"../../outside.rs\")]\nmod helper;\n"
    ),
    concat!(
        "#[cfg(test)]\n#[pa",
        "th = \"../../outside_tests.rs\"]\nmod tests;\n"
    ),
    concat!(
        "pub(crate) mod inner {\n    #[pa",
        "th = \"../../outside.rs\"]\n    mod helper;\n}\n"
    ),
    concat!(
        "mod inner {\n    #[pa",
        "th = \"../x.rs\"]\n    mod helper;\n}\n"
    ),
    concat!("#[pa", "th = \"../..\"]\nmod inner {\n    mod helper;\n}\n"),
    concat!(
        "mod inner {\n    #![pa",
        "th = \"../..\"]\n    mod helper;\n}\n"
    ),
    concat!("#[pa", "th = concat!(\"/etc/\", \"x.rs\")]\nmod helper;\n"),
    concat!(
        "macro_rules! mount { () => { #[pa",
        "th = \"/etc/x.rs\"] mod helper; }; }\n"
    ),
    // Review of #1020, B1: the attribute's `#` reaches the body as a macro token.
    concat!(
        "macro_rules! m { ($h:tt) => { $h [pa",
        "th = \"/tmp/x.rs\"] mod helper; }; }\nm!(#);\n"
    ),
    // B2: the `path` name arrives in a macro variable, whole or as the key.
    concat!(
        "macro_rules! m { ($m:meta) => { #[$m] mod helper; }; }\nm!(pa",
        "th = \"/tmp/x.rs\");\n"
    ),
    concat!(
        "macro_rules! m { ($k:ident) => { #[$k = \"/tmp/x.rs\"] mod helper; }; }\nm!(pa",
        "th);\n"
    ),
    // B1 and B2 share a root: only a `mod` item takes `#[path]`, so no macro emits one.
    "macro_rules! m { ($n:ident) => { mod $n; }; }\nm!(helper);\n",
    concat!(
        "macro_rules! m { () => { #[pa",
        "th = \"helper.rs\"] mod helper; }; }\nm!();\n"
    ),
    // B3: a `:` (a Windows drive, an NTFS stream) or any other character outside [A-Za-z0-9_./-].
    concat!("#[pa", "th = \"C:/x.rs\"]\nmod helper;\n"),
    concat!("#[pa", "th = \"x.rs:y.rs\"]\nmod helper;\n"),
    concat!("#[pa", "th = \"hel per.rs\"]\nmod helper;\n"),
    concat!("#[pa", "th = \"~/x.rs\"]\nmod helper;\n"),
    // Re-review of #1020: `macro name(..) {..}` (decl_macro) and `${..}` expressions are macro
    // text too, and a body that names no `mod` still builds one through `if !x { .. }`-shaped
    // tokens only when it is a macro, which keyword guards keep apart.
    concat!(
        "macro m($h:tt) { $h [pa",
        "th = \"/tmp/x.rs\"] mod helper; }\n"
    ),
    "macro_rules! m { () => { ${concat(mo, d)} helper; }; }\n",
];

#[test]
fn a_flag_files_path_mount_from_outside_the_tree_is_refused() {
    let t = table_of(serde_json::json!([alpha_row(false)]));
    let f = "src-tauri/src/alpha.rs";
    for extra in REFUSED_MOUNTS {
        let src = with(extra);
        assert!(
            flags::marked_consts(f, &src).is_err(),
            "marked_consts refuses {extra:?}"
        );
        let found = flags::mismatches(&t, &[(f.to_string(), src)]);
        assert!(
            found.iter().any(|m| m.contains(f)),
            "mismatches refuses {extra:?}: {found:?}"
        );
    }
    // In-tree mounts of .rs files stay fine.
    for extra in [
        concat!(
            "#[cfg(test)]\n#[pa",
            "th = \"alpha_tests.rs\"]\nmod tests;\n"
        ),
        concat!("#[pa", "th = \"./alpha/helper.rs\"]\nmod helper;\n"),
        // `if !x { .. }` and `while !x { .. }` are not macro calls.
        concat!(
            "fn f(x: bool) { let mut pa",
            "th = 0; if !x { pa",
            "th = 1; } while !x { let _ = pa",
            "th; break; } }\n"
        ),
        concat!(
            "mod inner {\n    #[pa",
            "th = \"helper.rs\"]\n    mod helper;\n}\n"
        ),
    ] {
        let src = with(extra);
        assert!(flags::marked_consts(f, &src).is_ok(), "{extra:?}");
        assert!(
            flags::mismatches(&t, &[(f.to_string(), src)]).is_empty(),
            "{extra:?}"
        );
    }
}

#[test]
fn a_mount_line_that_swaps_in_a_file_from_outside_the_tree_is_refused() {
    let t = table_of(serde_json::json!([alpha_row(false)]));
    let alpha = ("src-tauri/src/alpha.rs".to_string(), SOURCE.to_string());
    let parent = "src-tauri/src/lib.rs";
    for mount in REFUSED_MOUNTS
        .iter()
        .map(|m| m.replace("helper", "alpha"))
        .chain([
            concat!("#[pa", "th = \"../../elsewhere/alpha.rs\"]\nmod alpha;\n").to_string(),
            concat!("#[pa", "th = \"alpha.rs.txt\"]\npub(crate) mod alpha;\n").to_string(),
        ])
    {
        let lib = (parent.to_string(), mount.clone());
        let found = flags::mismatches(&t, &[alpha.clone(), lib]);
        assert!(
            found.iter().any(|m| m.contains(parent)),
            "{mount:?}: {found:?}"
        );
    }
    let fine = (
        parent.to_string(),
        concat!(
            "#[pa",
            "th = \"alpha.rs\"]\nmod alpha;\n",
            "#[pa",
            "th = \"oauth_client/mod.rs\"]\npub(crate) mod oauth_client;\n",
            "#[cfg(test)]\n#[pa",
            "th = \"lanes/l4/x_tests.rs\"]\nmod x_tests;\n",
        )
        .to_string(),
    );
    assert!(flags::mismatches(&t, &[alpha, fine]).is_empty());
}

/// The scanned tree is the tree the compiler reads: a symlink under src-tauri/src/ (to a file or
/// a directory, in or out of the tree) is refused, never followed.
#[cfg(unix)]
#[test]
fn a_symlink_under_src_tauri_src_is_refused() {
    use std::os::unix::fs::symlink;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root = std::env::temp_dir().join(format!("l0wp09c-{}-{nanos}", std::process::id()));
    let src = root.join("src-tauri/src");
    let outside = root.join("outside");
    std::fs::create_dir_all(&src).expect("mkdir src");
    std::fs::create_dir_all(&outside).expect("mkdir outside");
    std::fs::write(src.join("lib.rs"), b"mod alpha;\n").expect("write lib");
    std::fs::write(outside.join("alpha.rs"), SOURCE).expect("write outside");
    assert_eq!(rust_sources(&root).map(|s| s.len()), Ok(1));
    symlink(outside.join("alpha.rs"), src.join("alpha.rs")).expect("file link");
    assert!(rust_sources(&root).is_err(), "a symlinked file");
    std::fs::remove_file(src.join("alpha.rs")).expect("unlink");
    symlink(&outside, src.join("alpha")).expect("dir link");
    assert!(rust_sources(&root).is_err(), "a symlinked directory");
    std::fs::remove_dir_all(&root).expect("cleanup");
}

/// Review of #1020, B4: on a case-folding file system `#[path = "x.rs"]` opens `x.RS`, which a
/// walk that reads only `*.rs` would skip. A name that ends in `.rs` when case is ignored, but not
/// exactly, is refused.
#[test]
fn a_source_whose_extension_differs_only_in_case_is_refused() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    // Re-review: U+017F folds to `s` on APFS, so `alpha.r\u{17f}` opens as `alpha.rs`; any name
    // outside [A-Za-z0-9_.-] is refused.
    for name in [
        "alpha.RS",
        "alpha.Rs",
        "alpha.rS",
        "alpha.r\u{17f}",
        "al pha.rs",
    ] {
        let root =
            std::env::temp_dir().join(format!("l0wp09c-case-{}-{nanos}", std::process::id()));
        let src = root.join("src-tauri/src");
        std::fs::create_dir_all(src.join("sub")).expect("mkdir src");
        std::fs::write(src.join("lib.rs"), b"mod alpha;\n").expect("write lib");
        assert_eq!(rust_sources(&root).map(|s| s.len()), Ok(1));
        std::fs::write(src.join("sub").join(name), SOURCE).expect("write odd case");
        assert!(rust_sources(&root).is_err(), "{name}");
        std::fs::remove_dir_all(&root).expect("cleanup");
    }
}

/// The Gherkin above on a scratch tree: a flipped flag fails without a verified record.
#[test]
fn a_flipped_flag_without_a_verified_record_fails() {
    use sha2::{Digest, Sha256};
    let spec = Spec {
        id: "HERMES_NODE_WRITE_TOOLS".into(),
        packet_repo: "CitrateNetwork/citrate-core".into(),
    };
    let (owner_key, sec_key) = ("11".repeat(32), "22".repeat(32));
    let addr = |k: &str| crate::comms::address_from_secret_hex(k).expect("address");
    let packet = b"# packet\nhash of the private review\n".to_vec();
    let pk = serde_json::json!({
        "repo": "CitrateNetwork/citrate-core", "path": "release/signoffs/HERMES_NODE_WRITE_TOOLS_SIGNOFF_PACKET.md",
        "rev": "694e990c".repeat(5), "sha256": hex::encode(Sha256::digest(&packet)),
    });
    let signer = |role: &str, gh: &str, key: &str| {
        let msg = signoff::signing_message(&spec.id, role, gh, "2026-11-28", &pk);
        let sig = crate::device_link::sign_eip191(key, &msg).expect("sign");
        serde_json::json!({ "role": role, "github": gh, "date": "2026-11-28", "sig": sig })
    };
    let record = serde_json::json!({
        "wp": spec.id, "packet": pk,
        "signers": [signer("owner", "example-owner", &owner_key), signer("security-lead", "example-sec", &sec_key)],
    })
    .to_string();
    let signers = serde_json::json!({ "owner": addr(&owner_key), "security-lead": addr(&sec_key) })
        .to_string();
    let tree = |files: Vec<(String, Vec<u8>)>| {
        move |rel: &str| files.iter().find(|(p, _)| p == rel).map(|(_, b)| b.clone())
    };
    let full = || {
        vec![
            (signoff::record_path(&spec.id), record.clone().into_bytes()),
            (signoff::packet_path(&spec.id), packet.clone()),
            (signoff::SIGNERS.to_string(), signers.clone().into_bytes()),
        ]
    };
    assert!(
        signoff::gate(&spec, true, &tree(full())).is_ok(),
        "verified record"
    );
    assert!(
        signoff::gate(&spec, false, &tree(vec![])).is_ok(),
        "off, no record"
    );
    let missing = signoff::gate(&spec, true, &tree(vec![])).expect_err("on, no record");
    assert!(
        missing.contains("HERMES_NODE_WRITE_TOOLS.json is missing"),
        "{missing}"
    );
    let mut wrong_packet = full();
    wrong_packet[1].1 = b"another packet".to_vec();
    assert!(
        signoff::gate(&spec, true, &tree(wrong_packet)).is_err(),
        "packet changed"
    );
    let other =
        serde_json::json!({ "owner": addr(&"33".repeat(32)), "security-lead": addr(&sec_key) });
    let mut unregistered = full();
    unregistered[2].1 = other.to_string().into_bytes();
    assert!(
        signoff::gate(&spec, true, &tree(unregistered)).is_err(),
        "unregistered owner"
    );
    let early = vec![(signoff::record_path(&spec.id), b"{}".to_vec())];
    assert!(
        signoff::gate(&spec, false, &tree(early)).is_err(),
        "off, malformed early record"
    );
    let cl = Spec {
        id: "CL-S4".into(),
        packet_repo: "CitrateNetwork/citrate-cluster".into(),
    };
    assert!(
        signoff::validate(&cl, &record).is_err(),
        "a record for another sign-off"
    );
}

/// L0-WP09w (owner decision 2026-12-12, ADR-2026-12-13-l0-wp09w): for the beta, until the audit,
/// one person may sign both roles, but only in a record that says `"beta_single_signer": true`.
/// Without it, the same key or the same handle for both roles is refused as before. Either way
/// both signatures are required, each over its own role's message.
#[test]
fn one_person_may_sign_both_roles_only_in_a_beta_single_signer_record() {
    use sha2::{Digest, Sha256};
    let spec = Spec {
        id: "ACP_CHAT".into(),
        packet_repo: "CitrateNetwork/citrate-core".into(),
    };
    let (owner_key, sec_key) = ("11".repeat(32), "22".repeat(32));
    let addr = |k: &str| crate::comms::address_from_secret_hex(k).expect("address");
    let packet = b"# packet\n".to_vec();
    let pk = serde_json::json!({
        "repo": "CitrateNetwork/citrate-core", "path": "release/signoffs/ACP_CHAT_SIGNOFF_PACKET.md",
        "rev": "0d067df5".repeat(5), "sha256": hex::encode(Sha256::digest(&packet)),
    });
    let signer = |role: &str, gh: &str, key: &str| {
        let msg = signoff::signing_message(&spec.id, role, gh, "2026-12-13", &pk);
        let sig = crate::device_link::sign_eip191(key, &msg).expect("sign");
        serde_json::json!({ "role": role, "github": gh, "date": "2026-12-13", "sig": sig })
    };
    let record = |beta: Option<bool>, signers: serde_json::Value| {
        let mut r = serde_json::json!({ "wp": spec.id, "packet": pk, "signers": signers });
        if let Some(b) = beta {
            r["beta_single_signer"] = serde_json::json!(b);
        }
        r.to_string()
    };
    let registry = |o: &str, s: &str| {
        serde_json::json!({ "owner": addr(o), "security-lead": addr(s) }).to_string()
    };
    let gate = |record: &str, registry: &str| {
        let files = [
            (signoff::record_path(&spec.id), record.as_bytes().to_vec()),
            (signoff::packet_path(&spec.id), packet.clone()),
            (signoff::SIGNERS.to_string(), registry.as_bytes().to_vec()),
        ];
        signoff::gate(&spec, true, &move |rel: &str| {
            files.iter().find(|(p, _)| p == rel).map(|(_, b)| b.clone())
        })
    };
    let one = serde_json::json!([
        signer("owner", "the-owner", &owner_key),
        signer("security-lead", "the-owner", &owner_key)
    ]);
    let same = registry(&owner_key, &owner_key);

    // Without the field, or with it false: one person for both roles is refused.
    for beta in [None, Some(false)] {
        let e = gate(&record(beta, one.clone()), &same).expect_err("one person, no exception");
        assert!(e.contains("different people"), "{e}");
    }
    // Same key, different handles: still refused without the exception.
    let same_key = serde_json::json!([
        signer("owner", "the-owner", &owner_key),
        signer("security-lead", "another-handle", &owner_key)
    ]);
    let e = gate(&record(None, same_key.clone()), &same).expect_err("one key, no exception");
    assert!(e.contains("different keys"), "{e}");

    // With the exception: one person signing both roles verifies, by key and by handle.
    assert_eq!(gate(&record(Some(true), one.clone()), &same), Ok(()));
    assert_eq!(gate(&record(Some(true), same_key), &same), Ok(()));
    // Two people still verify with the field set.
    let two = serde_json::json!([
        signer("owner", "the-owner", &owner_key),
        signer("security-lead", "the-sec-lead", &sec_key)
    ]);
    assert_eq!(
        gate(
            &record(Some(true), two.clone()),
            &registry(&owner_key, &sec_key)
        ),
        Ok(())
    );
    assert_eq!(
        gate(&record(None, two), &registry(&owner_key, &sec_key)),
        Ok(())
    );

    // The exception never drops a signature: both roles must sign their own message.
    let owner_sig = signer("owner", "the-owner", &owner_key);
    let mut reused = owner_sig.clone();
    reused["role"] = serde_json::json!("security-lead");
    let e = gate(
        &record(Some(true), serde_json::json!([owner_sig.clone(), reused])),
        &same,
    )
    .expect_err("the owner's signature reused for the security lead");
    assert!(
        e.contains("security-lead signature is not by the registered"),
        "{e}"
    );
    let e = gate(&record(Some(true), serde_json::json!([owner_sig])), &same)
        .expect_err("one signature only");
    assert!(e.contains("exactly one signature per role"), "{e}");
    // A key that is not registered still fails.
    let e = gate(
        &record(Some(true), one.clone()),
        &registry(&sec_key, &sec_key),
    )
    .expect_err("unregistered key");
    assert!(e.contains("not by the registered owner key"), "{e}");

    // What the verifier logs, and when.
    let parsed = signoff::validate(&spec, &record(Some(true), one)).expect("valid");
    assert!(parsed.beta_single_signer);
    assert!(
        signoff::single_signer(&parsed, &["a".into(), "b".into()]),
        "same handle"
    );
    let notice = signoff::beta_single_signer_notice("ACP_CHAT", "the-owner");
    assert!(notice.contains("ACP_CHAT") && notice.contains("the-owner"));
    assert!(notice.contains("beta single-signer") && notice.contains("audit reverts"));
}

/// Owner decision 2026-12-13 (on #1735): the beta single-signer exception applies only to the
/// allowlisted sign-offs (ACP_CHAT, HERMES_NODE_WRITE_TOOLS). Any other sign-off keeps the
/// two-person rule even when its record carries `"beta_single_signer": true`.
#[test]
fn the_beta_single_signer_exception_applies_only_to_the_allowlisted_sign_offs() {
    use sha2::{Digest, Sha256};
    assert_eq!(
        signoff::BETA_SINGLE_SIGNER_IDS,
        ["ACP_CHAT", "HERMES_NODE_WRITE_TOOLS"]
    );
    let key = "11".repeat(32);
    let addr = crate::comms::address_from_secret_hex(&key).expect("address");
    let packet = b"# packet\n".to_vec();
    let registry = serde_json::json!({ "owner": addr, "security-lead": addr }).to_string();
    let one_person = |spec: &Spec| {
        let pk = serde_json::json!({
            "repo": spec.packet_repo, "path": format!("release/signoffs/{}_SIGNOFF_PACKET.md", spec.id),
            "rev": "0d067df5".repeat(5), "sha256": hex::encode(Sha256::digest(&packet)),
        });
        let sign = |role: &str| {
            let msg = signoff::signing_message(&spec.id, role, "the-owner", "2026-12-13", &pk);
            let sig = crate::device_link::sign_eip191(&key, &msg).expect("sign");
            serde_json::json!({ "role": role, "github": "the-owner", "date": "2026-12-13", "sig": sig })
        };
        serde_json::json!({
            "wp": spec.id, "packet": pk, "beta_single_signer": true,
            "signers": [sign("owner"), sign("security-lead")],
        })
        .to_string()
    };
    let gate = |spec: &Spec, record: String| {
        let files = [
            (signoff::record_path(&spec.id), record.into_bytes()),
            (signoff::packet_path(&spec.id), packet.clone()),
            (signoff::SIGNERS.to_string(), registry.clone().into_bytes()),
        ];
        signoff::gate(spec, true, &move |rel: &str| {
            files.iter().find(|(p, _)| p == rel).map(|(_, b)| b.clone())
        })
    };
    let spec = |id: &str, repo: &str| Spec {
        id: id.into(),
        packet_repo: repo.into(),
    };
    // Allowed: one person signs both roles of an allowlisted sign-off.
    for id in signoff::BETA_SINGLE_SIGNER_IDS {
        let s = spec(id, "CitrateNetwork/citrate-core");
        assert_eq!(gate(&s, one_person(&s)), Ok(()), "{id}");
    }
    // Refused: the same record shape for any other sign-off keeps the two-person rule.
    for (id, repo) in [
        ("TRANSPORT_SIGNED_OFF", "CitrateNetwork/citrate-core"),
        ("PQC_CLAIMS_ALLOWED", "CitrateNetwork/citrate-core"),
        ("CL-S4", "CitrateNetwork/citrate-cluster"),
        ("A_FUTURE_SIGN_OFF", "CitrateNetwork/citrate-core"),
    ] {
        let s = spec(id, repo);
        let e = gate(&s, one_person(&s)).expect_err(id);
        assert!(e.contains("different people"), "{id}: {e}");
    }
}

/// Review round 3 (#838): the named tripwire gates on the code's value, not only the table's. A
/// const flipped to true in its file while the table still says false needs its record too.
#[test]
fn a_const_flipped_without_a_table_edit_still_needs_its_record() {
    let file = "src-tauri/src/alpha.rs".to_string();
    let on = SOURCE.replace("ALPHA: bool = false", "ALPHA: bool = true");
    let gated = |default: bool| {
        table_of(serde_json::json!([{
            "id": "ALPHA", "lane": "L1", "where": file, "default": default, "signoff": "required",
        }]))
    };
    let none = |_: &str| None;
    let off = vec![(file.clone(), SOURCE.to_string())];
    let flipped = vec![(file.clone(), on)];
    assert!(
        signoff_failures(&gated(false), &off, &none).is_empty(),
        "off in both"
    );
    let code_only = signoff_failures(&gated(false), &flipped, &none);
    assert!(
        code_only
            .iter()
            .any(|m| m.contains("ALPHA is true") && m.contains("ALPHA.json is missing")),
        "{code_only:?}"
    );
    let table_only = signoff_failures(&gated(true), &off, &none);
    assert!(
        table_only.iter().any(|m| m.contains("ALPHA is true")),
        "{table_only:?}"
    );
    // A Rust row whose const cannot be found is refused, never read as off.
    let gone = vec![(file.clone(), "// no flag here\n".to_string())];
    let missing = signoff_failures(&gated(false), &gone, &none);
    assert!(
        missing.iter().any(|m| m.contains("points at no")),
        "{missing:?}"
    );
    // A table-only row gates on the table's value.
    let pqc = table_of(serde_json::json!([{
        "id": "BETA", "lane": "L9", "where": flags::TABLE_PATH, "default": true, "signoff": "required",
    }]));
    assert!(
        signoff_failures(&pqc, &off, &none)
            .iter()
            .any(|m| m.contains("BETA is true")),
        "table-only row"
    );
}
