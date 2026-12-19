---
created: 2026-12-18
branch: feat/064-declutter
author: Larry Klosowski
status: proposed (accepted when the lead merges the 0.6.4 declutter PR)
planset: 0.6.4 (lane UX-DECLUTTER-064, owner feedback on 0.6.3: the header and chat controls crowd the window)
---

# ADR 2026-12-18: the shell header's HIC pill is removed, and one header test is renamed

## Context

Owner feedback on 0.6.3: the badges, toggles and routers in the header and above the chat crowd
the window; one dropdown should hold them without clogging the viewport. On the Agent place the
control level was shown twice: the shell header's HIC pill (`src/shell/ShellHeaderHicPill.tsx`)
and the chat header's HIC control (`src/agent/hicChatControl.tsx`, the chat's `hicSlot`). Both
read the same source (core's `hic_level_get`) and both open Settings, Agent.

The 0.6.4 declutter keeps one: the chat's HIC control, now inside the chat header's "⋯" menu
(`src/components/ChatHeaderMenu.tsx`). It is the richer of the two (it names what the level
means, says when the level could not be read, and hosts the runtime profile sign-off). The shell
header's pill is deleted with its test file. The sync chip and the setup pill move from the
header row into the account menu.

`lq / ratchet` counts a removed or renamed test as a removal; this ADR records each one.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down: the PR adds more tests than it removes.

Removed with `src/shell/ShellHeaderHicPill.test.tsx` (the component no longer ships):

- hic_pill_only_on_agent_place
- one_click_opens_the_control_that_records_the_change
- quarantined_reads_hic_x_and_an_unreadable_level_shows_nothing_invented

What still covers the behaviour: `src/agent/hicChatControl.test.tsx` (the level read, the click
to Settings, Agent, the unreadable case) and `src/components/chatHeaderMenu.test.tsx` (the control
sits in the menu and stays mounted while the menu is closed). `src/shell/ShellHeader.test.tsx`
header_row_keeps_only_the_bell_and_the_account_menu asserts no HIC pill is in the header.

Renamed in `src/shell/ShellHeader.test.tsx` (old name, then new name):

- old: header_shows_the_sync_chip_opening_node_status
- new: account_menu_shows_the_sync_chip_opening_node_status (the chip opens Node status from the
  account menu)

## Consequences

- The control level shows in one place on the Agent place: the chat's "⋯" menu. Other Agent
  pages (Setup, Work) no longer show the level in the header; Settings, Agent shows and changes it.
- A later change that puts a second HIC display back in the header fails
  header_row_keeps_only_the_bell_and_the_account_menu.
