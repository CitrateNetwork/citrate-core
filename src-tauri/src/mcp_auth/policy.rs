//! Local tool policy for remote MCP servers (L6-WP06, owner brief 2026-11-28): write tools are
//! off by default, whatever scope the token carries. The MCP gateway (L1) asks [`decide`] before
//! offering or calling a tool; a member turns writes on per server (the server entry's
//! `allow_write_tools`, `mcp_servers.rs`, default `false`).
//!
//! A tool is a read only when a trusted source says so: the L6-WP07 matrix row whose pinned
//! endpoint covers the configured server URL (live anonymous `tools/list` for Gmail, Drive and
//! Hugging Face; the publisher's docs for Notion and Stripe). Listed reads are reads; anything
//! else (listed write, or not listed) is a write. The row is chosen from the configured server
//! URL, never from a name the caller or the server supplies.
//!
//! A server's own annotations are advisory: they can only make a tool stricter. `readOnlyHint`
//! never makes a read (the remote server wrote it, so it cannot vouch for itself), and
//! `destructiveHint: true` always makes a write. On a server outside the matrix every tool is a
//! write, available only once the member turns writes on for that server.

use url::Url;

use super::discovery::resource_covers;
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
    /// The row applies only to a configured server URL at or below it on the same origin.
    pub server: &'static str,
    pub reads: &'static [&'static str],
    pub writes: &'static [&'static str],
}

/// The providers whose tool names the matrix recorded.
pub(crate) const PROVIDER_TOOLS: &[ProviderTools] = &[
    ProviderTools {
        provider: "gmail",
        server: "https://gmailmcp.googleapis.com/mcp/v1",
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
        reads: &["hf_whoami", "hub_repo_search", "hub_repo_details", "hf_fs"],
        writes: &[],
    },
    ProviderTools {
        provider: "notion",
        server: "https://mcp.notion.com/mcp",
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

/// The matrix row for the configured server URL: the row whose pinned endpoint covers it (same
/// scheme, host and port; path at or below). `None` for any other server.
pub(crate) fn trusted_tools(server: &Url) -> Option<&'static ProviderTools> {
    PROVIDER_TOOLS.iter().find(|row| {
        Url::parse(row.server)
            .map(|pinned| resource_covers(&pinned, server))
            .unwrap_or(false)
    })
}

/// Classify `tool` on the configured server at `server`.
pub(crate) fn classify(server: &Url, tool: &str, hints: &ProbeHints) -> ToolClass {
    if hints.destructive_hint == Some(true) {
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
/// unavailable. A tool with no known requirement falls through to [`decide`], and a call the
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
