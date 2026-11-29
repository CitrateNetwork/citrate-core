---
created: 2026-11-29
branch: feat/v60-l0-wp01lq-adr-chain-touch-judge
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (lanes/LQ_NON_REGRESSION_GUARD.md LQ-WP04, LQ-WP19 part 2)
---

# ADR 2026-11-29: lq / chain-touch is judged from the default branch (pull_request_target)

## Context

`lq / chain-touch` ran on `pull_request` and `pull_request_review`. For both events, GitHub runs the
PR's own copy of the workflow. The script and map already came from the default branch tip (#989),
but a PR could still edit the workflow itself so that the check posted green. With PR reviews off
(owner policy 2026-11-29), nothing stopped that. LQ-WP19 part 1 (#1023, `lq / workflow-guard`)
refuses such an edit without the `lq-workflow-change` label. Part 2 removes the reason the edit
matters: the judge's definition comes from the default branch.

## Decision

- `lq-chain-touch.yml` runs on `pull_request_target` (same types) and `merge_group`.
  - The checkout is the trusted tip: the default branch, or the queue's `base_sha`.
  - The judged commit (the PR head, or the group commit) is fetched by sha into `refs/lq/judged` and
    read only as git objects. The script refuses a judged commit that is no longer the PR head.
  - No PR code is checked out, installed or run in that workflow.
- The head's `--self-test` moves to `lq-chain-touch-selftest.yml` (`pull_request`, `contents: read`,
  no token use). It judges nothing.
- `pull_request_review` is removed, because it runs the PR's copy of the workflow. Reviews are read
  from the API at run time, so after a consensus review the check is re-run: `gh run rerun <id>`, or
  any label, edit or push event.

## Tests superseded (the `lq / ratchet` removed-test axis)

Axis: removed tests. No count axis goes down; the PR adds more tests than it renames.

- `runs on PRs, label changes, reviews and the merge queue, never pull_request_target` is replaced
  by four stricter tests:
  - `runs on pull_request_target (label changes, edits) and the merge queue; no pull_request or
    pull_request_review trigger`
  - `checks out the trusted tip only and fetches the judged commit by sha (no PR code is checked out
    or run)`
  - `the head's --self-test runs in its own pull_request workflow with contents: read only`
  - `the script reads pull_request_target events and refuses a judged commit that is not the PR
    head`
- `the enforcement job runs no code from the PR head; the self-test runs in its own job` keeps its
  name. It now finds the self-test job in `lq-chain-touch-selftest.yml`.
- `judges a merge group only for the default branch, against the group's parent` keeps its name. The
  parent is now `refs/lq/judged^1`.

## Consequences

- The new trigger takes effect only once this is on main. On its own PR the check runs main's
  current `pull_request` definition.
- A review alone no longer re-runs the check, so an approver (or the lane) re-runs it.
- Not closed here (owner items, from the #1023 security review):
  - A run from another base branch's definition can still post a same-named check on a head.
  - A Checks API post from a push workflow can do the same.
  - Closing both needs a ruleset "required workflow" pinned to main, or a GitHub App check.
- The `lq / chain-agreement` verdict stays on `pull_request` until its main-defined judge lands
  (LQ-WP19 part 2c).
