---
created: 2026-12-14
branch: feat/062-acp-shell-1-harness-picker
author: Larry Klosowski
status: proposed (accepted when the lead merges core#1771)
planset: 0.6.2 (lane ACP-SHELL, scope inventory row A-02: the agent harness picker is reachable)
---

# ADR 2026-12-14: one test renamed when the chat header's identity slot was filled

## Context

The chat header has had an identity slot since L4-WP15. Nothing passed it, and one test pinned
that: the slot is absent until the agent identity work fills it. core#1771 fills it: the Dashboard
passes the agent identity chip (the agent's name and harness, a button that opens the picker).

The test's name states the old state ("no identity slot until l1 wp20"). Keeping that name over
an assertion that the slot is present would make the name false, so the test was renamed to say
what it now checks. `lq / ratchet` counts a rename as the removal of the old name; this ADR
records it.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down: the test is not deleted, and core#1771 adds 23 tests.

Renamed test (old name, then new name):

- `src/components/agentChatHicSlot.test.tsx`
  - old: no_identity_slot_until_l1_wp20
  - new: identity_slot_holds_the_agent_chip (asserts the slot is rendered and holds the chip)

## Consequences

- The empty slot has no test left, on purpose: it no longer ships.
- A later change that removes the chip from the chat header fails the renamed test.
