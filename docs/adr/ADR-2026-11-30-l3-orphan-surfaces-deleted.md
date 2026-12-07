---
created: 2026-11-30
branch: feat/v60-l3-wp12-orphans
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (lanes/L3_SHELL_ONBOARDING_NAV_NOTIFY.md L3-WP12, AR-E13.1, D10)
---

# ADR 2026-11-30: the unrouted Train, People and Comms surfaces are deleted, their tests are superseded

## Context

`src/surfaces/Train.tsx`, `People.tsx` and `Comms.tsx` were exported from `src/surfaces/index.ts` but
no route rendered them: `PlaceView.tsx` sends `groups/train` to `RoundsRoute` (src/fl), the People
directory lives in Groups › Members, and the old `comms` route opens the Groups Alerts board. The
Comms copy said "New mentions fire an OS notification", which nothing in the app did. The L3-WP00
suites L3-NAV and L3-NOTIFY name L3-WP12 in `supersededBy` (`ci/characterization.d/l3.json`).

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back"). No
count axis goes down: the PR removes 7 tests and adds 9.

Train's helpers `missingRoundLedgers`, `ROUND_SETTLEMENT_WIRED` and `groupRoundsLive` move unchanged
to `src/fl/roundLedgers.ts`; their V11 test in `src/surfaces/truthNotRunning.test.tsx` keeps its name
and its five assertions, re-pointed to the new module.

Removed tests and what replaces each:

- `src/surfaces/truthNotRunning.test.tsx`:
  - `Train shows 'Group rounds not live yet' and never reads the ledger` is replaced by
    `the group rounds card shows 'Group rounds not live yet' with both ledgers deployed, and never
    reads training status`: the same rule on the card Groups › Train together and the group chat
    actually show (`GroupRoundsCard`), with the shipped book, both ledgers deployed, the
    not-live title, no "does not list" copy, no live PatronageLedger read, and no training status
    read. The suite still runs 20 cases.
- `src/surfaces/peopleNavigatorHonesty.test.tsx` (deleted with People), its five cases ported to
  `src/surfaces/groups/groupMembersHonesty.test.tsx` against `GroupMembers`:
  - `badges my real role per group and summarizes managed vs total` is replaced by
    `badges each member's real role from the roster and counts the people`.
  - `offers the 'Where I'm admin' filter only when you manage a group` is replaced by
    `offers manage actions only in a group you manage`.
  - `shows '—' for a group whose role hasn't loaded — never a fabricated role` is replaced by
    `shows no role before the roster loads, never a fabricated one` (negative control kept: no
    roster table and no member row before the roster lands).
  - `honest empty state when you're in no groups` keeps its name.
  - `each group offers a one-click jump to the group and its cluster` is replaced by
    `each group offers a one-click jump back to its chat` (Members has no cluster jump; the cluster
    view moved to Node › Machines).
- Suite L3-NOTIFY (`src/shell/actions/l3/characterization/notify.characterization.test.ts`):
  - `comms_copy_claims_os_notification` (which pinned the false copy on purpose) is replaced by
    `comms_surface_and_its_os_notification_claim_are_gone`: Comms.tsx is absent, no source renders
    `<Comms`, no source says "fire an OS notification", and the barrel no longer names Comms.

Added: `src/notify/noFalseOsClaim.test.ts` (`no_source_claims_os_notification_unless_plugin_registered`
and the matcher's own check), red on main (the Comms copy matches), green here.

`PINGS` leaves `src/data/seed.ts`: only Comms read it.

## Consequences

The People role navigator (groups you run, the "Where I'm admin" filter, the per-group cluster jump)
goes with the surface; it was unreachable. Its pure helpers (`groupsNavigator.ts`) and their tests
stay, since Groups uses them. Revert restores all three surfaces.

## Tripwire registry (lq / tripwires)

The five `peopleNavigatorHonesty.test.tsx` cases are registered tripwires, so their entries stay in
`.agentile/coverage/tripwires.json` with `replaced_by` set to the matching
`groups/groupMembersHonesty.test.tsx` case, and each replacement has its own entry. The evidence for
each edge is one throwaway commit on branch `test/l0-wp08c-tripwire-mutants` (never merged) that
weakens `GroupMembers.tsx` so that exactly that replacement fails (vitest output in the commit message):
role chips all read "member" (6bfdcca2), manage actions as if I owned every group (e900b083), an unread
roster drawn from the group's cached members (15df660e), the no-groups note without "not in a group
yet" (e33e37a1), Back to chat going to `groups` (f387c593). The manage-actions mutant first survived
the port, because the only row it checked as a plain member was the owner's; the case now also checks
a fellow member's row (43bc078a). The PR carries the `tripwire-replace` label.
