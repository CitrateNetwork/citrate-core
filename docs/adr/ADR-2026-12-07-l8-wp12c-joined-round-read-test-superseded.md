---
created: 2026-12-07
branch: feat/v60-l8-wp12c-joined-round-states
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (lanes/L8_TRAIN_TOGETHER.md L8-WP12, live round view from named sources)
---

# ADR 2026-12-07: the joined-round read test that expected the fallback superseded

## Context

`src/fl/TogetherLiveRound.tsx` showed the route's empty-state fallback when the joined-round list
could not be read, so a read failure looked the same as "no joined round". An independent review
(2026-12-03) asked for truthful states: a read failure is an error with its reason, never the
empty state. L8-WP12c (#1571) makes that change, so the test that pinned the old behaviour is
replaced by stricter ones.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down: one test is removed and five are added in the same file
(`src/fl/togetherLiveRound.test.tsx`).

Removed test, and what replaces it:

- `a failed read of the joined rounds shows the fallback, never an invented round` is replaced by
  `a failed joined-round list read shows an error, not the empty-round fallback`. It still asserts
  that no round is invented, and now asserts the error state with its reason instead of the
  fallback. The added tests cover a rejected overview, partial and all-failed details, an account
  switch or sign-out during a read, and neutral empty copy.

## Consequences

A read failure can no longer be shown as "no joined rounds". A change that brings the old fallback
back on a failed read fails the replacement test.
