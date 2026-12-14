---
created: 2026-12-14
branch: feat/v60-l0-wp09j-mcp-remote-auth-on
author: Larry Klosowski
status: proposed (prepared flip; not to merge before the record below exists)
planset: 2026-11-07-v060 (lanes/L6_CONNECTIONS_MARKETPLACE.md L6-WP06; 0.6.2 scope inventory C-03, F-02)
---

# ADR 2026-12-14: `MCP_REMOTE_AUTH` on, and the "refused while the flag is off" test superseded

## Context

L6-WP06 built sign-in to remote MCP servers (discovery, client registration, PKCE S256, state,
resource and issuer checks, exchange, sealed token) behind the `MCP_REMOTE_AUTH` const, off. Its
doc comment gives the condition for turning it on: a release build has a recorded connect through
L1's gateway. The test `connect_is_refused_while_the_flag_is_off`
(src-tauri/src/mcp_auth/flow_tests.rs) pins `MCP_REMOTE_AUTH == false`.

Until 0.6.2 nothing could meet that condition: the flow had no command and no screen, and the
gateway mounted no connection's server. L6-WP20a (the bearer seam), L6-WP20b (`connector_sign_in`
and the Sign in action) and the gateway's connector pass-through (lane L1) change that. A release
build with the flag off still cannot sign in, so the record has to come from a build of this
branch.

The row in `release/flags.json` has sign-off `none`: no signed record file gates it. What gates it
is the recorded run below.

## Decision

Turn `MCP_REMOTE_AUTH` on, in this PR only, and merge it only when all of these are true:

1. L6-WP20a and L6-WP20b are on main, and L1's gateway mounts a signed-in server's tools through
   `bearer_for`.
2. A release-candidate build of this branch has one recorded run, by the owner or QA with a real
   vendor account, for at least one relay client (Slack, Asana, HubSpot or GitHub) and one CIMD
   client (Linear or Notion): Sign in from Settings > Connections, the row reads Connected, an
   agent calls one read tool of that server with its approval, Disconnect, and the row reads Not
   connected. The record (date, build, vendor, what was seen; no token, no account name) is added
   to docs/CONNECTIONS_RUNBOOK.md.
3. The release lead says go on this PR.

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down; the PR removes one Rust test and adds three.

Removed test, and what replaces it (same file):

- `connect_is_refused_while_the_flag_is_off` is replaced by:
  - `remote_mcp_sign_in_is_on_in_this_build`: `const { assert!(MCP_REMOTE_AUTH) }`, so turning it
    back off fails at compile time, and `mcp_remote_auth_enabled()` is true whatever the
    environment;
  - `connect_with_a_locked_vault_stops_before_any_network_call`;
  - `connect_with_a_bad_connector_id_stops_before_any_network_call`.

## Consequences

- With the flag on, each working-set MCP row in Settings > Connections offers Sign in, and a saved
  server with a sign-in reference can be signed in to.
- Signing in never turns a server on: it is saved off and needs the review step.
- If the recorded run fails for a vendor, that vendor's row is fixed or withdrawn before this
  merges; the flag is not merged "on" with a known-broken row.
- Not runtime-proven. This ADR moves to `accepted` in the commit that adds the record.
