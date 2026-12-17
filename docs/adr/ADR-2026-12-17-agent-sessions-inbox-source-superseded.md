---
created: 2026-12-17
branch: feat/autonomy-063-park
author: Larry Klosowski
status: accepted
planset: 0.6.3 autonomy (AI-6, owner D6); review 6400591416 on #1879
---

# ADR 2026-12-17: the "agent-sessions" inbox source is superseded by "agent-cards"

## Context

0.6.2 (A-04, #1782) added the inbox source `agent-sessions`
(src/agent/sessions/inboxSource.ts): one sticky "waiting" item per side session with an approval
card open, read from the webview's session slice. The inbox only accepts waiting items from the
sources in `WAITING_SOURCES`, and `agent-sessions` was never on that list, so its items were
dropped and no OS notification was ever posted for them.

#1879 (AI-6) parks an agent's run on its approval card with no deadline, so the member must be
told. It adds the source `agent-cards`, read from Core's own open card list
(`acp_permission_cards`), which covers the main chat and every side session. Review 6400591416
found that with both sources registered, one card in a side session could raise two waiting items
and two notifications. The lead decided to remove `agent-sessions`.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down: this change removes two vitest tests and adds more (see the PR body).

Removed with the source file:

- `pushes one sticky waiting item per session with a card waiting, and clears it when answered`
  is replaced by the `agent-cards` tests in src/notify/agentCardsSource.test.ts (one waiting item
  per open card, cleared when the card closes, and the item passes the inbox checks and reaches the
  OS router).
- `is registered with the inbox under its own id` is replaced by
  `the_agent_sessions_source_is_no_longer_registered` (agent-cards is registered, agent-sessions
  is not) and by the pinned source list in src/notify/trainTogetherSource.test.ts.

## Consequences

- One card is one waiting item and at most one OS notification.
- The side-session panel still shows its own count of waiting cards; only the inbox source goes.
- Not runtime-proven: no packaged build has shown the notification yet.
