---
created: 2026-11-30
branch: feat/v60-l0-wp01t-hic-envelope-kinds
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (lanes/L0_INTEGRATION_SEAMS.md L0 seams; lanes/L2_HIC_SANDBOX_DEPLOY.md L2-WP05)
---

# ADR 2026-11-30: the "outbox refuses the envelope kinds" test superseded

## Context

L2-WP05 part 1 (#1155) records each HIC-2 envelope grant and revoke as `hic.envelope_granted` and
`hic.envelope_revoked` (`approved`), and fails closed while core's outbox validator
(`hic_records::validate`, L0) refuses them. One L2 test pinned that interim state, and its name
said so. L0-WP01t adds the two kinds, and `hic.envelope_used` (`auto_within_budget`) for part 2,
with the same rows the pinned sidecar already applies (citrate-agent-runtime 7b8d06ff, #117).
The test now states something false. It is replaced by a stricter test through the real outbox.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down; the PR adds more tests than it renames.

Removed test, and what replaces it:

- `todays_outbox_refuses_the_envelope_kinds_so_grant_fails_closed`
  (src-tauri/src/lanes/l2/hic/envelope_store_tests.rs) is replaced by
  `the_outbox_records_an_envelope_grant_and_its_revoke`. It grants through the real outbox,
  asserts the envelope is in force, revokes it, and asserts the chain-verified `records()` hold
  exactly `hic.envelope_granted` and `hic.envelope_revoked`, both `approved`.
- `todays_outbox_refuses_the_used_kind_so_use_fails_closed` (same file; L2-WP05 part 2, #1161,
  reached main before this seam) is replaced by `the_outbox_records_an_envelope_use_before_it_counts`.
  It consumes a granted envelope through the real outbox, asserts exactly one operation is counted,
  and asserts the chain-verified `records()` hold exactly one `hic.envelope_used`,
  `auto_within_budget`.

Fail-closed behavior is still pinned where it belongs: a grant whose record fails is refused and
leaves no file (`invalid_terms_and_unrecorded_grants_leave_nothing` in the same file), and the outbox
still refuses past its bound.

## Consequences

- An HIC-2 envelope can be granted and revoked once this and the hermes 7b8d06ff pin are in.
- L2-WP05 part 2 (#1161, write-ahead use) landed first, so this seam flips its
  `todays_outbox_refuses_the_used_kind_so_use_fails_closed` too (above).
