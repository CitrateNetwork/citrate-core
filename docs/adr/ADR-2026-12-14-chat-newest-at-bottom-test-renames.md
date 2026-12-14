---
created: 2026-12-14
branch: fix/062-chat-scroll-bottom
author: Larry Klosowski
status: proposed (accepted when the lead merges core#1758)
planset: 0.6.2 (owner ask 2026-12-13: chat text at the bottom again; design review section 5)
---

# ADR 2026-12-14: tests renamed when the chats went back to newest at the bottom

## Context

Owner ask, 2026-12-13, for 0.6.2: in the app's chats the newest message is at the bottom, the
composer is pinned under it, the view follows the newest post, and a control jumps to the bottom.
core#1758 reverses the Groups thread (it read newest first, with the composer on top, since
L4-WP02) and puts every chat transcript on one shared follow hook.

Eleven tests had names that state the old layout ("composer precedes thread", "newest first",
"to the top", "pill"). Each was converted to assert the new layout with the same or greater
strength. Keeping the old names over the new assertions would make the names false, so the tests
were renamed to say what they now check. `lq / ratchet` counts a rename as the removal of the old
name; this ADR records each one.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down: vitest goes up (9183 tests at the head of core#1758 in CI, 0 failed), and
no test is deleted. Each test below is the same test under a new name, in the same file, with its
assertion converted to the bottom-anchored layout.

Renamed tests (old name, then new name):

- `src/components/chatLayout.test.ts`
  - old: shouldFollowTop_within_40px_of_top
  - new: shouldFollow_within_80px_of_bottom (the helper `shouldFollowTop` is removed with the
    newest-at-the-top layout; no caller is left)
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

The three L4 characterization tests kept their names (`char_thread_renders_oldest_first`,
`char_composer_below_thread`, `char_follow_within_40px`); their replaced pins are recorded in
`ci/characterization.d/l4.json` under `replaced`.

## Consequences

- The old layout has no test left, on purpose: it no longer ships.
- A later change that moves the composer or the order again will fail the renamed tests, and
  needs its own record.
