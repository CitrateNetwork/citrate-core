---
created: 2026-11-29
branch: docs/adr-2026-11-29-lq-judge-tests-superseded
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (lanes/LQ_NON_REGRESSION_GUARD.md LQ-WP04, LQ-WP07)
---

# ADR 2026-11-29: lq judge workflow-shape tests superseded by stricter ones

## Context

`lq / chain-touch` used the PR's own base as the judge, and fell back to the PR's copy of the
script when that base had none. `lq / chain-agreement` failed every stacked PR, and fell back to
the head's scripts when the default branch had none (#868 P3s). The LQ hardening PR
(`feat/v60-lq-wp04d-default-branch-judge`) makes the default branch tip the judge for every event,
with no head-copy fallback. A stacked PR's agreement check becomes skipped with a stated reason, so
it is never green. Three tests pinned the old shape, and their names now state something false.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down; the PR adds more tests than it renames.

Removed tests, and what replaces each:

- `a pull_request to another base branch fails the scope` (scripts/ci/lq/chain-agreement.test.mjs)
  is replaced by `a pull_request to another base branch is skipped with a reason, never run and
  never green`. A stacked PR is now skipped with a stated reason instead of failing red, and never
  succeeds. It is also replaced by `the judging scripts never come from the head: missing on the
  default branch fails the scope`.
- `runs the base commit's copy of the check script` (scripts/ci/lq/chain-touch.test.mjs) is
  replaced by `runs the default branch tip's copy of the check script, for every event` and `has
  no head-copy fallback: a script missing on the default branch fails closed`.
- `judges a PR by the base branch tip (the script takes the merge-base for the diff itself)`
  (scripts/ci/lq/chain-touch.test.mjs) is replaced by `compares a PR with the default branch tip,
  never the PR's chosen base (the script takes the merge-base)` and `judges a merge group only for
  the default branch, against the group's parent`.

The old names describe the behavior being removed (a PR-chosen base as judge, a red check on
stacked PRs). So the names change, rather than the old names being kept with the new assertions.

## Consequences

On that PR, `lq / ratchet` needs the `ratchet-adr` label and this file's path,
`docs/adr/ADR-2026-11-29-lq-judge-tests-superseded.md`, in the PR body. Every guarantee the old
tests checked still holds and is now stricter: the judging script never comes from the head, and
neither workflow judges with a base the PR chose.
