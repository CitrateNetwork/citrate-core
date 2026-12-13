---
created: 2026-12-12
branch: feat/v60-l0-wp09v-hermes-node-write-tools
author: Larry Klosowski
status: proposed (lands with the signed record; 0.6.1)
planset: 2026-11-07-v060 (D-5, L1-Q1, F-27; lanes/L1_AGENT_RUNTIME.md WP18)
---

# ADR 2026-12-12: the "Hermes node write tools are off" tests superseded by the signed flag

## Context

Four tests pinned `HERMES_NODE_WRITE_TOOLS == false` and Hermes's read-only connect token. With the
owner's decisions D-5, L1-Q1 and F-27 and the owner and security-lead record
`release/signoffs/HERMES_NODE_WRITE_TOOLS.json`, the flag is `true`, so their assertions are the
opposite of the rule and cannot be kept under their names.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down; the PR removes four tests by rename and adds eight `l0_wp09v_*` tests.

Removed tests, and what replaces each:

- `lq_ch8_hermes_gets_a_read_only_token` (CH-8) → `lq_ch8_hermes_token_scope_follows_the_signed_flag`:
  the token is read-only exactly when the flag is off; with it on, a full token.
- `char_hermes_node_write_tools_off` (L6-CH-2) → `char_hermes_node_write_tools_follow_the_signed_flag`:
  the node entry's `allow_write_tools` equals the flag.
- `node_renders_the_stdio_shim_with_its_own_token_read_only` → `node_renders_the_stdio_shim_with_its_own_token`:
  the entry allows write tools; the other entries never do.
- `hermes_token_over_http_is_read_only_whatever_the_client_asks` →
  `hermes_token_over_http_without_the_hic_gate_queues_no_write`: a server built without the HIC
  gate still refuses every Hermes write before anything is queued.

The member-approval properties are pinned by the new `l0_wp09v_*` tests in
`src-tauri/src/lanes/l1/node_write_gate_tests.rs` (no write without the member's card at any
level, faucet_request included; a declined card refuses; HIC-0 and quarantine queue nothing).

## Consequences

Hermes's built-in node entry offers write tools; each is gated by HIC and approved by the member.
