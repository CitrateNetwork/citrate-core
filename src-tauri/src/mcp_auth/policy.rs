//! Local tool policy for remote MCP servers (L6-WP06, owner brief 2026-11-28): write tools are
//! off by default, whatever scope the token carries. The MCP gateway (L1) asks [`decide`] before
//! offering or calling a tool; a member turns writes on per server (the server entry's
//! `allow_write_tools`, `mcp_servers.rs`, default `false`).
//!
//! A tool is a read only when a trusted source says so: the L6-WP07 matrix row whose pinned
//! endpoint is the configured server URL (live anonymous `tools/list` for Gmail, Drive and
//! Hugging Face; the publisher's docs for Notion and Stripe). Listed reads are reads; anything
//! else (listed write, or not listed) is a write. The row is chosen from the configured server
//! URL, never from a name the caller or the server supplies.
//!
//! A server's own annotations are advisory: they can only make a tool stricter. `readOnlyHint`
//! never makes a read (the remote server wrote it, so it cannot vouch for itself), while an
//! explicit `readOnlyHint: false` (the tool may modify state, MCP tool annotations) and
//! `destructiveHint: true` each always make a write. On a server outside the matrix every tool is a
//! write, available only once the member turns writes on for that server.

use url::Url;

use super::flow::split_scopes;
use crate::mcp_servers::ProbeHints;

/// Read or write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolClass {
    Read,
    Write,
}

/// Whether the gateway may offer and call a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    Allow,
    /// Blocked, with the reason the member sees.
    Blocked(&'static str),
}

/// The member-facing reason a write is blocked.
pub(crate) const WRITES_OFF: &str =
    "write tools are off for this server; turn on writes for it in Marketplace to allow them";

/// One provider's tool lists (matrix 2026-11-28).
pub(crate) struct ProviderTools {
    pub provider: &'static str,
    /// The provider's published MCP endpoint (checked 2026-11-28 against the publisher's docs).
    /// The row applies only to a configured server URL that is this endpoint ([`endpoint_is`]):
    /// a path below it or a query on it is another endpoint whose tools were never checked.
    pub server: &'static str,
    /// Other endpoints the publisher documents as serving the same tool contract, each matched
    /// the same exact way. None of the 2026-11-28 matrix rows documents one.
    pub variants: &'static [&'static str],
    pub reads: &'static [&'static str],
    pub writes: &'static [&'static str],
}

/// The providers whose tool names the matrix recorded.
pub(crate) const PROVIDER_TOOLS: &[ProviderTools] = &[
    ProviderTools {
        provider: "gmail",
        server: "https://gmailmcp.googleapis.com/mcp/v1",
        variants: &[],
        reads: &[
            "list_drafts",
            "get_draft",
            "get_thread",
            "get_message",
            "search_threads",
            "list_labels",
            "list_filters",
        ],
        writes: &[
            "create_draft",
            "update_draft",
            "send_message",
            "reply",
            "forward",
            "label_thread",
            "unlabel_thread",
            "apply_sensitive_thread_label",
            "trash_thread",
            "untrash_thread",
            "mark_thread_spam",
            "unmark_thread_spam",
            "label_message",
            "update_message_labels",
            "unlabel_message",
            "apply_sensitive_message_label",
            "trash_message",
            "untrash_message",
            "mark_message_spam",
            "unmark_message_spam",
            "create_label",
            "create_filter",
            "update_label",
        ],
    },
    ProviderTools {
        provider: "gdrive",
        server: "https://drivemcp.googleapis.com/mcp/v1",
        variants: &[],
        reads: &[
            "download_file_content",
            "get_file_metadata",
            "get_file_permissions",
            "get_shared_drive_metadata",
            "list_file_revisions",
            "list_recent_files",
            "list_shared_drives",
            "read_file_content",
            "search_files",
        ],
        writes: &[
            "copy_file",
            "create_file",
            "request_access",
            "trash_file",
            "update_file",
            "upload_file_revision",
        ],
    },
    ProviderTools {
        provider: "huggingface",
        server: "https://huggingface.co/mcp",
        variants: &[],
        reads: &["hf_whoami", "hub_repo_search", "hub_repo_details", "hf_fs"],
        writes: &[],
    },
    ProviderTools {
        provider: "notion",
        server: "https://mcp.notion.com/mcp",
        variants: &[],
        reads: &[
            "notion-search",
            "notion-connector-search",
            "notion-query-data-sources",
        ],
        writes: &[
            "notion-create-pages",
            "notion-update-page",
            "notion-create-comment",
            "notion-create-file-upload",
        ],
    },
    ProviderTools {
        provider: "stripe",
        server: "https://mcp.stripe.com",
        variants: &[],
        reads: &[
            "stripe_api_search",
            "stripe_api_details",
            "stripe_api_read",
            "get_stripe_account_info",
            "search_stripe_documentation",
            "get_balance_summary",
        ],
        writes: &[
            "stripe_api_write",
            "send_money",
            "transfer_money",
            "convert_currency",
            "setup_recipient",
            "atlas_company_formation",
        ],
    },
];

/// Whether the configured server URL `configured` is the pinned endpoint `pinned`: same scheme,
/// host and effective port (the `url` crate drops a scheme's default port), and the same path
/// once one trailing slash is removed from each. A configured URL with a query, a fragment or
/// user info is never a pinned endpoint, and neither is a path below or beside it. This is
/// stricter than OAuth resource coverage (`discovery::resource_covers`), which lets a token
/// serve a path below its resource: a token may, but a tool list is only known for the endpoint
/// it was read from.
pub(crate) fn endpoint_is(pinned: &Url, configured: &Url) -> bool {
    fn path(u: &Url) -> &str {
        let p = u.path();
        p.strip_suffix('/').unwrap_or(p)
    }
    configured.query().is_none()
        && configured.fragment().is_none()
        && configured.username().is_empty()
        && configured.password().is_none()
        && pinned.scheme() == configured.scheme()
        && pinned.host_str().is_some()
        && pinned.host_str() == configured.host_str()
        && pinned.port_or_known_default() == configured.port_or_known_default()
        && path(pinned) == path(configured)
}

/// The row in `table` whose pinned endpoint or listed variant is the configured server URL.
pub(crate) fn row_for<'a>(table: &'a [ProviderTools], server: &Url) -> Option<&'a ProviderTools> {
    table.iter().find(|row| {
        std::iter::once(row.server)
            .chain(row.variants.iter().copied())
            .any(|pinned| {
                Url::parse(pinned)
                    .map(|pinned| endpoint_is(&pinned, server))
                    .unwrap_or(false)
            })
    })
}

/// The matrix row for the configured server URL ([`row_for`] over [`PROVIDER_TOOLS`]). `None`
/// for any other server, including a path below or a query on a pinned endpoint.
pub(crate) fn trusted_tools(server: &Url) -> Option<&'static ProviderTools> {
    row_for(PROVIDER_TOOLS, server)
}

/// Classify `tool` on the configured server at `server`. The server's own annotations only
/// make it stricter: `readOnlyHint: false` (it may modify state) or `destructiveHint: true` is a
/// write whatever the matrix says.
pub(crate) fn classify(server: &Url, tool: &str, hints: &ProbeHints) -> ToolClass {
    if hints.destructive_hint == Some(true) || hints.read_only_hint == Some(false) {
        return ToolClass::Write;
    }
    match trusted_tools(server) {
        Some(row) if row.reads.contains(&tool) && !row.writes.contains(&tool) => ToolClass::Read,
        _ => ToolClass::Write,
    }
}

/// Whether the gateway may offer and call `tool`. `writes_enabled` is the member's per-server
/// switch; the token's scope plays no part.
pub(crate) fn decide(
    server: &Url,
    tool: &str,
    hints: &ProbeHints,
    writes_enabled: bool,
) -> Decision {
    match classify(server, tool, hints) {
        ToolClass::Read => Decision::Allow,
        ToolClass::Write if writes_enabled => Decision::Allow,
        ToolClass::Write => Decision::Blocked(WRITES_OFF),
    }
}

/// The member-facing reason a tool is unavailable on a limited connector.
pub(crate) const SCOPE_NOT_GRANTED: &str =
    "this tool needs a permission you did not grant; reconnect the server to grant it";

/// [`decide`] with the tool's known scope requirement (lead decision 2026-11-28): a tool that
/// needs a scope the token does not carry is unavailable, whatever else applies. `required` is
/// the tool's scopes as the gateway knows them (a publisher's tool-to-scope list); `granted` is
/// the sealed record's `scope`, the scopes the server granted. A required scope is checked
/// against that grant, so a scope that was never requested blocks as surely as one that was
/// denied (the record's `missing_scopes` only explains a partial consent to the member). When the
/// server did not state its grant, a known requirement cannot be shown to be met and the tool is
/// unavailable: an unknown grant stays fail-closed here. The exchange is where an omitted grant
/// is resolved: a token response without `scope` means the requested scopes were granted
/// (RFC 6749 section 5.1), and the sealed record carries those requested scopes (PR #861), so a
/// record sealed by that exchange reaches this check with its grant stated. A tool with no known requirement falls through to [`decide`], and a call the
/// server then refuses with `insufficient_scope` goes to the step-up notice. `scope_sep` is the
/// provider's scope separator for that record (`token_source::scope_sep_of`: a comma for Slack,
/// a space otherwise).
pub(crate) fn decide_scoped(
    server: &Url,
    tool: &str,
    hints: &ProbeHints,
    writes_enabled: bool,
    required: &[&str],
    granted: Option<&str>,
    scope_sep: &str,
) -> Decision {
    if !required.is_empty() {
        let have = granted
            .map(|g| split_scopes(g, scope_sep))
            .unwrap_or_default();
        if required.iter().any(|r| !have.contains(r)) {
            return Decision::Blocked(SCOPE_NOT_GRANTED);
        }
    }
    decide(server, tool, hints, writes_enabled)
}
