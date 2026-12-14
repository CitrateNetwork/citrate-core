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
No count axis goes down: the test is not deleted, and core#1771 adds 16 tests.

Renamed test (old name, then new name):

- `src/components/agentChatHicSlot.test.tsx`
  - old: no_identity_slot_until_l1_wp20
  - new: identity_slot_holds_the_agent_chip (asserts the slot is rendered and holds the chip)

## Carried from core#1758 while it is not on main

core#1771 is built on core#1758 (its branch is merged in), so until core#1758 is on main the diff
of core#1771 against main also holds that PR's eleven renames. `lq / ratchet` asks one record to
name every removed test in the diff, so they are repeated here. They are core#1758's, decided and
explained in `ADR-2026-12-14-chat-newest-at-bottom-test-renames.md`; this record adds nothing to
them. Same axis: removed tests. Old name, then new name:

- `src/components/chatLayout.test.ts`
  - old: shouldFollowTop_within_40px_of_top
  - new: shouldFollow_within_80px_of_bottom
- `src/surfaces/groups/groupOrder.test.tsx`
  - old: composer_precedes_thread_in_dom
  - new: composer_follows_thread_in_dom
  - old: newest_message_first_after_composer
  - new: newest_message_last_above_composer
  - old: load_older_reveals_next_page
  - new: load_older_reveals_next_page_above_and_keeps_the_readers_place
  - old: new_message_while_reading_older_shows_pill_not_jump
  - new: new_message_while_reading_older_shows_jump_with_count_not_a_yank
  - old: at_the_top_a_new_message_shows_in_place_without_a_pill
  - new: near_the_bottom_a_new_message_is_followed_without_a_control
  - old: your_own_message_while_reading_older_brings_the_view_to_the_top
  - new: your_own_message_while_reading_older_brings_the_view_to_the_bottom
  - old: switching_groups_opens_the_next_group_at_the_top
  - new: switching_groups_opens_the_next_group_at_the_bottom
  - old: pill_scrolls_to_top_smooth_or_instant_under_reduced_motion
  - new: jump_scrolls_to_bottom_smooth_or_instant_under_reduced_motion
- `src/surfaces/groups/groupThreadView.test.ts`
  - old: newest_first_top_level
  - new: newest_last_top_level
- `src/surfaces/groupsHonesty.test.tsx`
  - old: empty_state_has_composer_first_when_group_selected
  - new: empty_state_has_composer_last_when_group_selected

## Consequences

- The empty slot has no test left, on purpose: it no longer ships.
- A later change that removes the chip from the chat header fails the renamed test.
