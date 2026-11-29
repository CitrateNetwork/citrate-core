---
created: 2026-11-29
branch: feat/v60-l3-wp07-coach-copy
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (lanes/L3_SHELL_ONBOARDING_NAV_NOTIFY.md L3-WP07, AR-E4.6, F-11)
---

# ADR 2026-11-29: the first-run coach is retired, its tests are superseded

## Context

The first-run coach (`Coach` in `src/shell/Chrome.tsx`, steps `COACH_STEPS` in `src/data/seed.ts`)
was a four-step overlay shown after onboarding. Its Groups step said "Start a Group, you already
have a model running" whatever `modelState` was, including when the member skipped the model or it
was still downloading (AR-E4.6). The L3-WP00 characterization suite L3-COACH pinned that false copy
on purpose, naming L3-WP07 as the work package allowed to change it
(`ci/characterization.d/l3.json`, `supersededBy`).

The setup cards (L3-WP04 framework, L3-WP05 card set A) now carry what the coach pointed at, each
from its own data source: the Groups step is the `join-group` card (comms roster read), the vitals
step is the `node-synced` card (local node RPC). The agent-chat step and the Commissary step were
descriptions with no action of their own; the Agent and Marketplace places say the same on screen,
so those two steps are deleted, not moved.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back"). No
count axis goes down: the PR removes 5 tests and adds 5 (3 card tests, 1 characterization test,
1 renamed truth test).

Removed tests and what replaces each:

- `src/shell/coachIa.test.tsx` (deleted with the coach):
  - `includes a Groups step` is replaced by `join_group_card_routes_to_groups`
    (`src/setup/cards/joinGroup.test.ts`): the join-group card exists and opens Groups.
  - `the Groups step carries a CTA that navigates to the Groups surface` is replaced by the same
    test, which also checks the card's action has a label.
  - `ties the group to the running model (a model is up by S6.5)` is replaced by
    `join_group_copy_mentions_model_only_when_ready`. The old test asserted the false copy.
- Suite L3-COACH (`src/shell/actions/l3/characterization/coach.characterization.test.tsx`):
  - `coach_groups_step_claims_model_running` is replaced by
    `no_first_run_copy_claims_model_running_unless_ready` (`joinGroup.test.ts`), a source scan
    over `src/setup/**` and `src/data/seed.ts`.
  - `coach_shows_only_after_onboarding_with_no_ceremony_queued` is replaced by
    `no_coach_overlay_mounts` in the same suite: there is no overlay left to show.
- `src/surfaces/truthNotRunning.test.tsx`:
  - `the first-run coach does not describe finality or earnings as live` is renamed
    `the first-run setup cards do not describe finality or earnings as live`, with the same three
    assertions over the registered setup cards' copy.

The old names would state something that no longer exists (a coach), so the names change rather
than the assertions being kept under a misleading name.

`AppState.coach` and `coachDone` stay in state and stay persisted, so a later migration
(L3-WP01b) can read them; nothing renders from them now.

## Consequences

`lq / ratchet` reads the `ratchet-adr` label and this file's path in the PR body. Suite L3-COACH
keeps its id and file; its `tests` and `pins` entries in `ci/characterization.d/l3.json` change in
the same PR. The gate-order pin (`network_compat_gate_mounts_after_body`, suite L3-GATES) drops the
`<Coach>` mount from its expected order; every other mount keeps its place.
