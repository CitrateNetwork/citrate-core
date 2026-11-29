---
created: 2026-11-29
branch: feat/v60-l0-wp01lq-adr-chain-touch-judge
author: Larry Klosowski
status: proposed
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
    read only as git objects.
  - Stale heads: on `pull_request_target` the script reads the PR's live head with
    `GET /repos/{repo}/pulls/{n}` at run time and refuses a judged commit that is not that
    `head.sha`. The event payload's `head.sha` is not enough: `refs/lq/judged` is fetched from that
    same field, so comparing the two can never fail (review of #1075, finding 2). Until #1075 makes
    the live-head comparison and tests it with a stale event against a moved head, this ADR does not
    claim stale heads are refused.
  - No PR code is checked out, installed or run in that workflow.
- The head's `--self-test` moves to `lq-chain-touch-selftest.yml` (`pull_request`, `contents: read`,
  no token use). It judges nothing.
- `pull_request_review` is removed, because it runs the PR's copy of the workflow. Reviews are read
  from the API at run time, so after a consensus review the check is re-run: `gh run rerun <id>`, or
  any label, edit or push event.

## Evidence: a pull_request_target check attaches to the PR head

`lq / workflow-guard` (#1023) is a `pull_request_target` workflow in this repo and a required check
on main since 2026-11-29T20:34Z. Its check runs attach to the PR head sha, not the base:

- On #1022's head 03479277, run 46307194614 failed at 20:33:50Z, before the authorizing label. Run
  46307298561 passed at 20:35:01Z, after it. The latest run on that sha counted, and #1022 merged
  through the queue with the check required (merge 0d76cf0f).
- On #1119's head 175a91fa, run 46313804896 passed.
- Across 55 head shas the workflow has judged, the main tip carries only the `merge_group` run's
  check, never a PR's.
- A new push is a new sha, so an earlier run does not count for it.

Two PRs that share one head sha share its check runs. That is the duplicate-name residual already
listed under Consequences.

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

## Precondition: how a `pull_request_target` check attaches (not yet evidenced)

This repo has never run a `pull_request_target` workflow. For that event `GITHUB_SHA` and
`GITHUB_REF` are the base branch's, so it is not yet shown that the `lq / chain-touch` check run
lands on the PR head (review of #1075, finding 1). This ADR stays `proposed`, and #1075 stays a
draft, until a throwaway workflow on this repo (or a scratch repo with the same ruleset: the check
required by name, plus a merge queue) shows the following, with the run ids recorded here:

- (a) the `pull_request_target` check run's `head_sha` is the PR head;
- (b) it satisfies the required check for that PR only: a red run on PR B is not hidden by a green
  run on PR A at the same base;
- (c) after a new push, the old run no longer counts.

If (a) fails, the trusted job posts its verdict on the PR head through the API instead (a check
run with `checks: write`, or a commit status with `statuses: write`) under a distinct name, and that
name becomes the required check. This ADR is then amended to say so.

Evidence: none recorded yet.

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
- `lq / chain-touch self-test` is not a required check, so a head that breaks its own matcher can
  still merge. The default branch's copy judges every PR either way.
- Org ruleset 28352698 (LQ workflows required from main): a workflow on `pull_request_target` must
  not be in it (lead finding 2026-11-29). The ruleset's copy suppresses the repo's own run, and
  rulesets do not fire on `labeled`, so label authorization never re-runs.
  `lq-workflow-guard.yml` was removed for that reason. When this decision lands,
  `lq-chain-touch.yml` leaves the ruleset too, because it reads labels (`chain-touch`,
  `consensus-review`). `lq-tripwires.yml` and, after its compare pin, `lq-ratchet.yml` stay.
