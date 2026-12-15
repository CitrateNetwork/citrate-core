---
created: 2026-12-14
branch: feat/v60-l6-wp20c-connections-surface
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (lanes/L6_CONNECTIONS_MARKETPLACE.md L6-WP14, L6-WP19; 0.6.2 scope inventory C-09, C-10, C-15)
---

# ADR 2026-12-14: the "Slack and Linear route to the Marketplace" test superseded by the one list

## Context

L6-WP14 (#1348) removed the disabled Slack and Linear placeholders from Settings › Connections.
Linear got a row that linked to Marketplace › MCP servers, and Slack got no row, because no
verified connector existed for it. The test `slack_and_linear_rows_route_to_marketplace_entries`
(src/surfaces/connectionsSaas.test.tsx) pinned both: the Linear link and its text, and that the
word "Slack" appears nowhere on the surface.

L6-WP20b and WP20c make Settings › Connections the one list of connections, read from core's
`connectors_list`. Core now offers the Slack and Linear MCP servers for sign-in, so each is a row
of that list with a real Sign in. A second way to reach Linear (the Marketplace link row) is what
the 0.6.2 scope inventory asks to remove (C-10: "one UI, not two"), and "Slack has no row" is now
the opposite of the rule. The old test cannot be kept under its name or its assertions.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down: the PR removes one vitest test and adds nine, and adds six Rust tests.

Removed test, and what replaces it:

- `slack_and_linear_rows_route_to_marketplace_entries` is replaced, in the same file, by
  `slack_and_linear_are_rows_of_the_one_list_with_no_placeholder`: both are rows core lists, with
  no placeholder, no disabled button and no Marketplace link row, and Sign in calls core with the
  row id only.
- The rest of the rule is in src/surfaces/connectionsOneList.test.tsx (seven tests): every row is
  a row core lists, nothing is offered for a service core does not list, a row leads with
  "Connected" only when the agent can use it, and a row that cannot start says why.

The other tests of connectionsSaas.test.tsx keep their names and assertions
(`marketplace_mcp_route_is_registered_by_l6`, `gmail_keeps_its_honest_placeholder_until_wp15`).

## Consequences

- Slack and Linear are reached in one place. With `MCP_REMOTE_AUTH` off (the shipped value) each
  row says sign-in is not turned on in this version and offers no button.
- The Marketplace › MCP servers tab still lists the Linear brand row; it is a catalog, not a
  second place to connect.
- Not runtime-proven: no sign-in to either server has been recorded in a packaged build.
