---
created: 2026-11-29
branch: feat/v60-l0-wp01s-hic-record-kinds
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (lanes/L0_INTEGRATION_SEAMS.md L0 seams; lanes/L2_HIC_SANDBOX_DEPLOY.md L2-WP03, L2-WP04)
---

# ADR 2026-11-29: the HIC engine's "outbox refuses the new kinds" tests superseded

## Context

Before #1006, the outbox validator (`hic_records::validate`, L0) did not accept the HIC engine's
record kinds, so the engine and the level store failed closed. Two L2 tests pinned that interim
state, and their names said so. #1038 adds `hic.decision`, `hic.level_changed` and
`hic.quarantine` to the validator, after the sidecar half (citrate-agent-runtime #117) is pinned.
The two tests now state something false. They are replaced by stricter tests, which run through
the real outbox and verify the hash chain.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down; the PR adds more tests than it renames.

Removed tests, and what replaces each:

- `todays_outbox_refuses_the_new_kind_so_lowering_fails_closed`
  (src-tauri/src/lanes/l2/hic/store_tests.rs) is replaced by
  `the_outbox_records_a_lowering_a_setup_answer_and_a_quarantine`. It runs a lowering, a setup
  answer and a stop-all through the real outbox. It asserts the levels, and that the recorded
  kinds, read back through the chain-verified `records()`, are `hic.level_changed`,
  `hic.level_changed` and `hic.quarantine`.
- `h8_the_outbox_refuses_the_new_kinds_so_allow_fails_closed`
  (src-tauri/src/lanes/l2/hic/engine_tests.rs) is replaced by
  `h8_the_outbox_records_each_allow_before_it_is_returned`. It asserts the engine returns `Allow`
  only with one `hic.decision` record in the real outbox, and that every engine event validates.

Fail-closed behavior is still pinned where it belongs: a record that cannot be written still
denies (`RecordFailed`, the engine's recorder tests), and the outbox still refuses past its bound
(`too_many_unexported_records_fail_closed`, `reads_never_starve_grant_records`).

## Consequences

- The L2 store and engine record their decisions once #1038 and the hermes 7b8d06ff pin are in.
- New tests in the same PR also bound the recorded reads: `MAX_UNEXPORTED_READS`, with the oldest
  waiting read dropped. They count toward the test total, not toward this axis.
