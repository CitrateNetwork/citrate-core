// L6-WP06 local tool policy tests (owner brief 2026-11-28: writes blocked by default, unknown
// tool treated as write; only the matrix row pinned to the configured server marks a read).

use super::policy::*;
use crate::mcp_servers::ProbeHints;
use url::Url;

fn hints(read_only: Option<bool>, destructive: Option<bool>) -> ProbeHints {
    ProbeHints {
        read_only_hint: read_only,
        destructive_hint: destructive,
        ..ProbeHints::default()
    }
}

fn url(s: &str) -> Url {
    Url::parse(s).expect("fixture URL")
}

const GMAIL: &str = "https://gmailmcp.googleapis.com/mcp/v1";
const DRIVE: &str = "https://drivemcp.googleapis.com/mcp/v1";
const NOTION: &str = "https://mcp.notion.com/mcp";
const STRIPE: &str = "https://mcp.stripe.com";
const HF: &str = "https://huggingface.co/mcp";
const UNLISTED: &str = "https://mcp.fixture-unlisted.example/mcp";

#[test]
fn writes_are_blocked_by_default_and_allowed_only_when_the_member_enables_them() {
    let none = ProbeHints::default();
    let gmail = url(GMAIL);
    assert_eq!(
        decide(&gmail, "send_message", &none, false),
        Decision::Blocked(WRITES_OFF)
    );
    assert_eq!(decide(&gmail, "send_message", &none, true), Decision::Allow);
    assert_eq!(
        decide(&url(STRIPE), "send_money", &none, false),
        Decision::Blocked(WRITES_OFF)
    );
    assert_eq!(
        decide(&gmail, "search_threads", &none, false),
        Decision::Allow
    );
    // A server that says a write tool is read-only does not get it past the matrix list.
    assert_eq!(
        decide(&gmail, "trash_message", &hints(Some(true), None), false),
        Decision::Blocked(WRITES_OFF)
    );
}

#[test]
fn an_unknown_tool_is_treated_as_a_write() {
    let none = ProbeHints::default();
    let notion = url(NOTION);
    // Listed provider, unlisted tool (even one annotated read-only).
    assert_eq!(
        classify(&notion, "notion-new-tool", &none),
        ToolClass::Write
    );
    assert_eq!(
        classify(&notion, "notion-new-tool", &hints(Some(true), Some(false))),
        ToolClass::Write
    );
    // A server without a list and without annotations.
    let other = url(UNLISTED);
    assert_eq!(classify(&other, "anything", &none), ToolClass::Write);
    assert_eq!(
        decide(&other, "anything", &none, false),
        Decision::Blocked(WRITES_OFF)
    );
}

#[test]
fn an_unverified_read_only_claim_cannot_authorize_a_call_with_writes_off() {
    // Codex P1 on #863: a server outside the matrix annotates a tool readOnlyHint: true. The
    // annotation is the server's own claim, so the tool stays a write and is blocked.
    let other = url(UNLISTED);
    let claims_read = hints(Some(true), Some(false));
    assert_eq!(
        classify(&other, "list_issues", &claims_read),
        ToolClass::Write
    );
    assert_eq!(
        decide(&other, "list_issues", &claims_read, false),
        Decision::Blocked(WRITES_OFF)
    );
    assert_eq!(
        decide_scoped(
            &other,
            "list_issues",
            &claims_read,
            false,
            &[],
            Some("read"),
            " "
        ),
        Decision::Blocked(WRITES_OFF)
    );
    // The member turning writes on for that server is the only way to allow it.
    assert_eq!(
        decide(&other, "list_issues", &claims_read, true),
        Decision::Allow
    );
}

#[test]
fn the_matrix_row_is_chosen_by_the_configured_server_url_not_by_a_name() {
    let none = ProbeHints::default();
    // A server elsewhere that reuses a matrix tool name gets no read classification.
    for lookalike in [
        "https://gmailmcp.googleapis.com.fixture-evil.example/mcp/v1",
        "https://fixture-evil.example/gmailmcp.googleapis.com/mcp/v1",
        "http://gmailmcp.googleapis.com/mcp/v1",
        "https://gmailmcp.googleapis.com:8443/mcp/v1",
        "https://gmailmcp.googleapis.com/mcp/v10",
        "https://gmailmcp.googleapis.com/other",
        "https://huggingface.co/mcpx",
    ] {
        let u = url(lookalike);
        assert!(trusted_tools(&u).is_none(), "{lookalike} matched a row");
        assert_eq!(
            decide(&u, "search_threads", &none, false),
            Decision::Blocked(WRITES_OFF),
            "{lookalike}"
        );
    }
    // The pinned endpoint picks its own row. A root endpoint parses to the path "/", so
    // `https://mcp.stripe.com` and `https://mcp.stripe.com/` are one URL.
    assert_eq!(
        trusted_tools(&url(GMAIL)).map(|r| r.provider),
        Some("gmail")
    );
    assert_eq!(
        trusted_tools(&url("https://mcp.stripe.com/")).map(|r| r.provider),
        Some("stripe")
    );
}

/// A trailing slash is another HTTP path: the provider may route it to another tool contract,
/// and the matrix only knows the exact path it was read from. An unlisted slash variant gets no
/// row and so no read exemption (Codex review of #863 at 580c820d, P2).
#[test]
fn an_unlisted_trailing_slash_path_gets_no_read_exemption() {
    let none = ProbeHints::default();
    for slashed in [
        "https://gmailmcp.googleapis.com/mcp/v1/",
        "https://drivemcp.googleapis.com/mcp/v1/",
        "https://huggingface.co/mcp/",
        "https://mcp.notion.com/mcp/",
    ] {
        let u = url(slashed);
        assert!(trusted_tools(&u).is_none(), "{slashed} matched a row");
        assert_eq!(
            decide(&u, "search_threads", &none, false),
            Decision::Blocked(WRITES_OFF),
            "{slashed}"
        );
    }
    // The other direction too: a pinned path with a slash does not cover the bare path.
    let pinned = url("https://example.test/mcp/");
    assert!(!endpoint_is(&pinned, &url("https://example.test/mcp")));
    assert!(endpoint_is(&pinned, &url("https://example.test/mcp/")));
}

#[test]
fn a_read_listed_for_one_provider_is_not_a_read_elsewhere() {
    let none = ProbeHints::default();
    // A read listed for one provider is not a read on another provider's server.
    assert_eq!(
        classify(&url(NOTION), "search_threads", &none),
        ToolClass::Write
    );
}

#[test]
fn destructive_always_wins_over_the_matrix() {
    assert_eq!(
        classify(&url(DRIVE), "read_file_content", &hints(None, Some(true))),
        ToolClass::Write
    );
    assert_eq!(
        classify(&url(HF), "hub_repo_search", &ProbeHints::default()),
        ToolClass::Read
    );
    // An explicit readOnlyHint: false says the tool may modify state: a write, even when the
    // matrix lists it as a read.
    assert_eq!(
        classify(&url(HF), "hub_repo_search", &hints(Some(false), None)),
        ToolClass::Write
    );
    assert_eq!(
        decide(
            &url(HF),
            "hub_repo_search",
            &hints(Some(false), None),
            false
        ),
        Decision::Blocked(WRITES_OFF)
    );
    // readOnlyHint: true never makes a read of a tool the matrix does not list as one.
    assert_eq!(
        classify(&url(HF), "not_a_listed_tool", &hints(Some(true), None)),
        ToolClass::Write
    );
    assert_eq!(
        classify(&url(HF), "hub_repo_search", &hints(Some(true), None)),
        ToolClass::Read
    );
}

#[test]
fn the_matrix_lists_are_disjoint_and_unique_per_provider() {
    let mut seen = std::collections::HashSet::new();
    let mut servers = std::collections::HashSet::new();
    for row in PROVIDER_TOOLS {
        assert!(seen.insert(row.provider), "{} listed twice", row.provider);
        assert!(servers.insert(row.server), "{} listed twice", row.server);
        let pinned = Url::parse(row.server).expect("pinned endpoint parses");
        assert_eq!(pinned.scheme(), "https", "{}", row.server);
        assert_eq!(
            trusted_tools(&pinned).map(|r| r.provider),
            Some(row.provider),
            "{} resolves to its own row",
            row.server
        );
        for r in row.reads {
            assert!(!row.writes.contains(r), "{}: {r} is both", row.provider);
        }
    }
}

#[test]
fn a_tool_needing_a_scope_that_was_not_granted_is_unavailable() {
    let none = ProbeHints::default();
    let gmail = url(GMAIL);
    // Needs a scope the grant lacks: unavailable, even with writes on.
    assert_eq!(
        decide_scoped(
            &gmail,
            "send_message",
            &none,
            true,
            &["write"],
            Some("read"),
            " "
        ),
        Decision::Blocked(SCOPE_NOT_GRANTED)
    );
    // Needs only granted scopes, or nothing known: the normal decision.
    assert_eq!(
        decide_scoped(
            &gmail,
            "search_threads",
            &none,
            false,
            &["read"],
            Some("read"),
            " "
        ),
        Decision::Allow
    );
    assert_eq!(
        decide_scoped(&url(UNLISTED), "x", &none, false, &[], Some("read"), " "),
        Decision::Blocked(WRITES_OFF)
    );
    // A grant carrying every required scope, split on the provider's separator, never blocks
    // on scope. A comma-joined grant from a space-separated provider is one scope token.
    assert_eq!(
        decide_scoped(
            &gmail,
            "search_threads",
            &none,
            false,
            &["gmail.readonly", "gmail.metadata"],
            Some("gmail.metadata,gmail.readonly"),
            ","
        ),
        Decision::Allow
    );
    assert_eq!(
        decide_scoped(
            &gmail,
            "search_threads",
            &none,
            false,
            &["gmail.readonly", "gmail.metadata"],
            Some("gmail.metadata gmail.readonly"),
            " "
        ),
        Decision::Allow
    );
    assert_eq!(
        decide_scoped(
            &gmail,
            "search_threads",
            &none,
            false,
            &["gmail.readonly", "gmail.metadata"],
            Some("gmail.metadata,gmail.readonly"),
            " "
        ),
        Decision::Blocked(SCOPE_NOT_GRANTED)
    );
}

#[test]
fn a_required_scope_that_was_never_requested_blocks_the_tool() {
    // Codex P2 on #863: the connector requested and was granted only "read", so the sealed
    // record's missing_scopes is empty. A tool that needs "write" (never requested) is still
    // unavailable, because the check is against the grant, not against missing_scopes.
    let none = ProbeHints::default();
    let gmail = url(GMAIL);
    assert_eq!(
        decide_scoped(
            &gmail,
            "send_message",
            &none,
            true,
            &["write"],
            Some("read"),
            " "
        ),
        Decision::Blocked(SCOPE_NOT_GRANTED)
    );
    // A scope name that only contains a granted one as a substring is not granted.
    assert_eq!(
        decide_scoped(
            &gmail,
            "search_threads",
            &none,
            false,
            &["gmail.read"],
            Some("gmail.readonly"),
            " "
        ),
        Decision::Blocked(SCOPE_NOT_GRANTED)
    );
    // No stated grant: a known requirement cannot be shown to be met.
    assert_eq!(
        decide_scoped(&gmail, "search_threads", &none, false, &["read"], None, " "),
        Decision::Blocked(SCOPE_NOT_GRANTED)
    );
    // No known requirement and no stated grant: the normal decision.
    assert_eq!(
        decide_scoped(&gmail, "search_threads", &none, false, &[], None, " "),
        Decision::Allow
    );
}

#[test]
fn a_descendant_path_or_query_variant_does_not_inherit_read_classification() {
    // Codex P2 on #863 (round 2): the matrix names specific endpoints. A path below one, or the
    // same path with a query, is an endpoint whose tool contract was never checked.
    let none = ProbeHints::default();
    for (variant, tool) in [
        ("https://mcp.stripe.com/v1/other", "stripe_api_read"),
        (
            "https://mcp.stripe.com/fixture-tenant/mcp",
            "get_balance_summary",
        ),
        ("https://mcp.stripe.com/?fixture=1", "stripe_api_read"),
        ("https://mcp.stripe.com?fixture=1", "stripe_api_read"),
        (
            "https://gmailmcp.googleapis.com/mcp/v1/extra",
            "search_threads",
        ),
        (
            "https://gmailmcp.googleapis.com/mcp/v1?alt=fixture",
            "search_threads",
        ),
        (
            "https://gmailmcp.googleapis.com/mcp/v1/?alt=fixture",
            "search_threads",
        ),
        ("https://huggingface.co/mcp?login", "hub_repo_search"),
        ("https://huggingface.co/mcp/fixture", "hub_repo_search"),
        ("https://mcp.notion.com/mcp/sse", "notion-search"),
        ("https://mcp.notion.com/mcp#fixture", "notion-search"),
        ("https://fixture-user@mcp.notion.com/mcp", "notion-search"),
        ("https://mcp.notion.com/mcp//", "notion-search"),
    ] {
        let u = url(variant);
        assert!(trusted_tools(&u).is_none(), "{variant} matched a row");
        assert_eq!(classify(&u, tool, &none), ToolClass::Write, "{variant}");
        assert_eq!(
            decide(&u, tool, &none, false),
            Decision::Blocked(WRITES_OFF),
            "{variant}"
        );
    }
}

#[test]
fn the_exact_endpoint_and_its_default_port_keep_read_classification() {
    let none = ProbeHints::default();
    for (exact, provider, tool) in [
        (GMAIL, "gmail", "search_threads"),
        (
            "https://gmailmcp.googleapis.com:443/mcp/v1",
            "gmail",
            "search_threads",
        ),
        (DRIVE, "gdrive", "search_files"),
        (HF, "huggingface", "hub_repo_search"),
        (
            "https://HuggingFace.co/mcp",
            "huggingface",
            "hub_repo_search",
        ),
        (NOTION, "notion", "notion-search"),
        (STRIPE, "stripe", "stripe_api_read"),
        ("https://mcp.stripe.com:443/", "stripe", "stripe_api_read"),
    ] {
        let u = url(exact);
        assert_eq!(
            trusted_tools(&u).map(|r| r.provider),
            Some(provider),
            "{exact}"
        );
        assert_eq!(classify(&u, tool, &none), ToolClass::Read, "{exact}");
        assert_eq!(decide(&u, tool, &none, false), Decision::Allow, "{exact}");
    }
}

#[test]
fn a_listed_variant_endpoint_shares_its_rows_classification() {
    // A publisher-documented variant serving the same tool contract is listed on the row and
    // matched as exactly as the pinned endpoint; a path below the variant is not.
    const TABLE: &[ProviderTools] = &[ProviderTools {
        provider: "fixture",
        server: "https://mcp.fixture-provider.example/mcp",
        variants: &["https://mcp.fixture-provider.example/mcp/readonly"],
        reads: &["fixture_read"],
        writes: &["fixture_write"],
    }];
    for hit in [
        "https://mcp.fixture-provider.example/mcp",
        "https://mcp.fixture-provider.example/mcp/readonly",
    ] {
        assert_eq!(
            row_for(TABLE, &url(hit)).map(|r| r.provider),
            Some("fixture"),
            "{hit}"
        );
    }
    for miss in [
        // A trailing slash is another path unless it is listed itself.
        "https://mcp.fixture-provider.example/mcp/readonly/",
        "https://mcp.fixture-provider.example/mcp/readonly/x",
        "https://mcp.fixture-provider.example/mcp/readonly?x=1",
        "https://mcp.fixture-provider.example/mcp/other",
        "https://mcp.fixture-provider.example:8443/mcp/readonly",
        "http://mcp.fixture-provider.example/mcp/readonly",
    ] {
        assert!(row_for(TABLE, &url(miss)).is_none(), "{miss} matched");
    }
}

#[test]
fn every_listed_variant_is_https_and_resolves_to_its_own_row() {
    for row in PROVIDER_TOOLS {
        for v in row.variants {
            let pinned = Url::parse(v).expect("variant parses");
            assert_eq!(pinned.scheme(), "https", "{v}");
            assert!(pinned.query().is_none(), "{v} carries a query");
            assert_eq!(
                trusted_tools(&pinned).map(|r| r.provider),
                Some(row.provider),
                "{v}"
            );
        }
    }
}
