---
created: 2026-12-19
branch: feat/v60-l0-wp24z-version-064
author: Larry Klosowski (@SaulBuilds); written by Claude Opus 5.5 (lane RELEASE-064)
status: active
---

# Sprint 064: Citrate Core 0.6.4, fewer questions and a calmer screen

Release: 0.6.4. Base: main `709c31a9` (0.6.3, published as a required update on 2026-12-18).
This file is the truth for the sprint (Rule 4); chat is not. Work packages are referenced as
`WP-064-n` in PR bodies.

## Why

Owner test feedback on 0.6.3:
- the agent asks for permission at nearly every step, even inside a clear go-ahead, so a new member
  cannot get meaningful work done;
- the chat header and the browser controls crowd the chat;
- per-reply details (model, steps, sources) should be optional, with a Simple and an Advanced view
  of the same window;
- the whole screen scrolls past the app to a blank page, and the first window is too small;
- the daily SALT allowance belongs inside the wallet.

## Decisions

Owner (2026-12-18):
- **A1** Under Auto for safe actions and Allow for this session, ordinary terminal commands run
  without asking in the granted folders. Core reads each command first; a fixed list (push and PR
  creation, sending data out, package installs, sudo, writes or deletes outside the folders,
  screen or app control) still asks. After the agent reads untrusted content, commands ask again.
- **B1** Codex starts in workspace-write in its session folder at HIC-2.
- **C1** ACP sessions track untrusted content instead of always counting as untrusted, and the
  workspace envelope covers an ACP session working inside it.
- Daily SALT ships in 0.6.4 turned off; it goes live after 0.6.4 when the owner configures and
  deploys the identity side (citrate-identity #121). The card says so until then.

Unchanged at every level: signing, money, keys, wallet sends, publishing, connector writes and
messages, grant and level changes.

## Work packages

| WP | Scope | PR | State (2026-12-19) |
|---|---|---|---|
| WP-064-1 | Window and scroll: the page never scrolls past the app; the main window opens at 1440x960 (minimum 1024x700), centred, fitted to 90% of a smaller screen | core #1927 | open, approved |
| WP-064-2 | Declutter: one chat menu holds the chat's tools; a Simple view (default) and an Advanced view of the same chat; sync and setup move into the account menu | core #1928 | open, approved |
| WP-064-3 | Daily SALT card in the Wallet; the classic faucet paths are retired and point to it | core #1929, citrate-identity #121 (merged) | core open, approved; identity merged, inert until the owner sets it up |
| WP-064-4 | Upgrade test pins: acceptance "to" = the published 0.6.3; Windows update in place from 0.6.3 | core #1930, core #1933 | open, approved |
| WP-064-5 | Fewer prompts, quick wins: setup starts at Auto for safe actions in the Citrate Workspace folder, it renews while in use, Allow for this session on agent cards, fewer memory and journal cards at HIC-2 | core #1931 | open, approved |
| WP-064-6 | Approval engine policy (owner decisions A1, B1, C1), lane APPROVE-ENGINE-064 | TBD (stacked on #1931) | in progress |
| WP-064-7 | On-device web search: Core sets up SearXNG from pinned sources the first time Hermes needs it | core #1932, citrate-agent-runtime #170, core #1943 | Core installer merged in #1932. Live installer workflow tracked in #1943. |
| WP-064-8 | Agent runtime re-pin: hermes-sidecar built from citrate-agent-runtime main after #171 (wasmtime 50.0.5) and #170 (SearXNG setup support); federation manifest first (Rule 12) | citrate-agent-runtime #171 (merged, c02ac6a5); core pin PR TBD | waits on runtime #170 |
| WP-064-9 | Version 0.6.4 and the notes draft (lands last) | this PR | draft |
| WP-064-10 | Windows update in place from a running 0.6.3: the installer also stops the llama-server CPU tiers running from `llama\` (rc.1 release-windows 50509669040 failed both update jobs) | core PR from lane WIN-STOP-064 | open |
| WP-064-11 | Member token made and kept current automatically (MEMBER-TOKEN-064, owner 2026-12-20 KYC optional): `membership_auto_step` registers, proves on device and has identity's attestor relay the mint (citrate-identity #127, citrate-bundler #41); monthly re-proof scheduler (R9; the chain size rule blocks the relayed re-proof until a chain release) | this PR | open |

## Method

Red, then green, then review, per WP. Builds and tests run only on the build hosts, in a fresh
folder under a slot lock, deleted after. No mocks or TODOs in production paths. No `.unwrap()` in
GUI `src/` or in `src-tauri/src` outside tests. HIC names only.

## Data sources (Rule 7)

| Surface | Data source |
|---|---|
| Main window size and fit | `src-tauri/tauri.conf.json` window block; the current monitor work area at start-up |
| Simple or Advanced chat view | the persisted shell store slice for the chat view |
| Daily SALT card | citrate-identity `GET` and `POST /faucet/starter` with the member session (fields `period`, `nextEligibleAt`); identity Postgres `faucet_starter_*` |
| Retired classic faucet | none: no remote call is made |
| Upgrade test pins | the published 0.6.3 feed and its stage record (`SHA256SUMS`, `STAGE.json`) |
| Default workspace envelope and its renewal | the sealed envelope store, written only by the HIC prepare and confirm IPC |
| Allow for this session | the open control card's session and that session's workdir, resolved in Core |
| Command check under the safe mode | Core's command classifier and the HIC engine verdict for each write target |
| On-device search | pinned upstream URLs, sha256 and sizes compiled into the app; PyPI wheels under `files.pythonhosted.org` only |
| Hermes sidecar bytes | `src-tauri/runtime-deps.sha256` pins, built by `sidecar-pins.yml` and `release-windows.yml` |

## Exit criteria

- Every WP above is merged with host or hosted test evidence, or recorded here as not done with why.
- Test counts for touched suites go up, never down (Rule 2); a renamed or removed test has its ADR.
- The approval engine change keeps signing, money, keys, publishing and permission changes asking
  at every level (tests enforce it).
- The 0.6.4 feed notes list only merged work, in plain words, and claims are stated as
  implemented, wired or runtime-proven, exactly.

## Daily log

- 2026-12-30: Core #1765 / PR #2077 adds two platform-neutral supervisor tests:
  repeated startup failure and bounded crash history. [Run 52673935565](https://github.com/CitrateNetwork/citrate-core/actions/runs/52673935565)
  reported 58 passes on Windows (was 56) and 95 on macOS (was 93), zero failures or
  ignored tests on either. Updating the exact-count checks requires an L0/LQ workflow change.
  The Windows live recovery test is separate and opt-in. No release gate is waived.

- 2026-12-19: sprint file opened with the version PR. WP-064-1, 2, 3, 4, 5 and 7 have PRs open and
  approved; citrate-agent-runtime #171 merged (c02ac6a5); citrate-identity #121 merged.
- 2026-12-19: rc.1 Windows update in place from 0.6.3 failed (run 50509669040, both images): the
  installer did not finish while 0.6.3's `llama\llama-server-haswell.exe` ran. WP-064-10 opened
  (lane WIN-STOP-064); cause inferred from the run's process list and the hook's stop list.

- 2026-12-28 (Pacific), WP-064-7 / L0-WP33, Core #1943. After the refresh from main,
  [run 52446718997](https://github.com/CitrateNetwork/citrate-core/actions/runs/52446718997)
  passed 16 unit tests and one live install on each of macOS arm64, Linux x64 and Linux arm64.
  Windows remains tracked by #1938. The workflow reads the pinned upstream packages, verifies
  their digests and checks the local health endpoint on disposable runners.
- The same head's dependency audit flagged RUSTSEC-2026-0724 in the existing Linux D-Bus
  dependency. The L0 dependency update in #1943 moves zbus to 5.19.1 and records the zcheapstr
  intake. The Linux consumers are notifications, the opener and single-instance handling.
  The before/after audit on RustSec revision 48840953 went from one blocking advisory to zero
  with the existing exceptions unchanged. The four app licence scans use dca74fb1. All 103
  intake, inventory and notices tests passed locally. No changes to Chain, durable data formats,
  key custody, transaction or update verification. Final checks and review belong to the PR head.
- The lockfile change also ran Linux acceptance. [Job 162257818458](https://github.com/CitrateNetwork/citrate-core/actions/runs/52451306128/job/162257818458)
  rejected the previous 0.6.9 target because the published feed serves 0.6.10.
  The Linux upgrade fixtures now start at 0.6.9 and target 0.6.10. The public feed
  matches the final release record (SHA-256 21c9931cc46a…). The pinned dual-signature
  check passed for all six platform entries. All four staged Linux files passed the
  harness digest and updater signature checks. The live pin check and 11 pin tests
  passed. This changes only test data. The feed, deployment, updater keys and
  Windows workflow are unchanged.
