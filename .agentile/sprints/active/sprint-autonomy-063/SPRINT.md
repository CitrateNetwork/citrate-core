---
created: 2026-12-17
branch: feat/autonomy-063-profiles
author: Larry Klosowski (lane AUTONOMY-IMPL; Claude Opus 5.5)
status: active
---

# Sprint autonomy-063: runtime permission profiles, pause instead of decline, autonomy modes

Release: 0.6.3. Spec: the AUTONOMY-REVIEW report (lead-062, Parts 1 to 4), written read-only
against `origin/main` `f4bd0090`. This file is the truth for the sprint (Rule 4); chat is not.

## Decisions (final, logged by the lead 2026-12-17T19:00Z)

Owner:
- **D1** Full autonomy still asks for four things: signing, moving money, keys, and the agent
  widening its own permissions. Messaging other people as the member is off unless ticked at each
  activation.
- **D3** Full autonomy lasts 2 h by default, 8 h at most, with a visible countdown and renewal.
- **D4** Core answers Codex and goose permission requests from the signed profile. Never their own
  full-access modes (Codex `agent-full-access` / `danger-full-access`, goose `auto`; goose
  `smart_approve` is excluded too, its classifier is not a member decision).
- **D6** An unanswered approval pauses the run and notifies the member. No decline after 300 s.

Lead (spec recommendations): D2 (after taint, undoable local edits keep running in mode 2; modes
3 and 4 run what the envelope covers), D5 (scheduled runs never get Full autonomy), D7 (an approved
envelope is cloud consent for that run; Local model only wins), D8 (allowlist egress proxy for
installs), D9 (ask each time until a profile is signed), D10 (goose stays in `approve`; core answers
in-folder asks without a card), D11 (Codex may reach registries, not github.com), D12 (push and PR
always ask), D13 (sign-off is an HIC-1 confirm, recorded and anchored nightly), D14 (goose shell
allowed in its folder with a warning until the sandbox lands). Also: fix the goose
`GOOSE_MODE=chat` alias, set Codex `approvals_reviewer = "user"`.

## Work packages (value order)

| WP | Scope | PR | State |
|---|---|---|---|
| AI-1 | Launch configuration fixes: Codex `approvals_reviewer = "user"` in every cell; `INITIAL_AGENT_MODE` equal to the cell's ACP mode so codex-acp never starts in its own `agent` mode; goose HIC-0 cell `approve` (the `chat` alias is retired in goose 1.63.0); goose HIC-2 and HIC-3 cells never `smart_approve` or `auto`; goose `permission.yaml` rewritten by Core at every routed launch (HIC-0: write, edit and shell never allowed; other levels: nothing pre-allowed) | 1 | PR open (see daily log) |
| AI-2 | Runtime permission profiles, store and IPC: default profiles (Codex "Coding in a repo", goose "Long tasks", Hermes "Everyday and projects", any other runtime "Ask each time" only); `runtime-profiles.json` sealed, append-only versions with terms hash; prepare and confirm with a one-shot id inside 120 s; a record written before the profile takes effect; an unreadable file counts as no profile | 2 | planned |
| AI-3 | Sign-off screen on first use (`agent_session_new` for a runtime with no profile) and the change screen; plain-language copy from spec 4.7 | 2 or 3 | planned |
| AI-4 | Core answers ACP permission asks from the signed profile: a per-session envelope compiled from the profile, the D2 taint rule in the engine, goose in-folder write and shell (D10, D14), Codex in-worktree edits; signing, keys, grant and level changes, push and PR still ask | 3 | planned |
| AI-5 | Codex profile launch: `permission-profile:citrate-coding` mode, `[permissions.citrate-coding]` with the D11 network allowlist and the session worktree, `background_terminal_max_timeout`; goose `GOOSE_MAX_TURNS`, `GOOSE_DEFAULT_EXTENSION_TIMEOUT` | 3 | planned; needs the spec 4.4 spike on network `mode` and proxy before the cell is marked verified (RP-7) |
| AI-6 | Pause and notify instead of the 300 s decline (D6): core ACP and gateway cards park until answered or the session ends, with a notification linking the card; the sidecar's own 300 s timeouts (citrate-agent-runtime) are a cross-repo follow-up | 4 | planned |
| AI-7 | Modes: member-visible switch (Ask each time / Auto for safe actions / Approve the plan / Full autonomy), HIC-2 envelope granting from a screen, Full autonomy with warnings, banner and countdown, "Done without asking" log, one-click off | 5 | planned |
| AI-8 | Gap tools: test and build runs in granted folders, longer shell with background jobs, git branch and commit (push and PR ask), poll a job until done | 6 | planned; most of it lives in the Hermes sidecar (citrate-agent-runtime) |

Follow-up noted for #1872 (`codex_task`): its read-only and write handling should read from the
signed Codex profile once both exist.

## Method

Red, then green, then an adversarial check, per WP. BDD scenarios come from spec 3.9 and 4.8.
Builds and tests run only on the build hosts, in a fresh folder under a slot lock, deleted after.
HIC names only. No mocks or TODOs in production paths. No `.unwrap()` in `src-tauri/src` outside
tests.

## Data sources (Rule 7)

| Surface | Data source |
|---|---|
| Launch policy per harness and level | `lanes/l2/hic/harness_map.rs` cells (reviewed in code), checked against codex-acp 2.14.1 `AgentMode.ts`, Codex 0.177.3 `config.schema.json`, goose 1.63.0 `goose_mode.rs` and `config/permission.rs` |
| goose permission file | Core-written `<agent home>/<GOOSE_ROOT_DIR>/config/permission.yaml` (goose reads `<GOOSE_PATH_ROOT>/config/permission.yaml`) |
| Profile store | `<app data>/agent/runtime-profiles.json`, written only by the profile confirm IPC |
| Default profile terms | compiled in Core per runtime id, never from the runtime |
| Answers to ACP asks | `acp_permission.rs` engine decision over the session's profile envelope |
| Audit entries | the HIC outbox (`hic_records`) and the nightly anchor |

## Exit criteria

- Every WP above is either merged with host test evidence, or recorded here as not done with why.
- `cargo test` counts for the touched modules go up, never down; vitest counts for touched suites
  go up.
- No profile, mode or cell ever names Codex `agent-full-access` or `danger-full-access`, goose
  `auto` or `smart_approve` (a test enforces it).
- Signing, moving money, keys and self-widening ask in every mode (tests enforce it).
- Claims are stated as implemented, wired or runtime-proven, exactly.

## Daily log

- 2026-12-17: sprint opened; AI-1 started on `feat/autonomy-063-profiles`.
- 2026-12-17: AI-1 red proven on host 1 (cells reverted: 4 harness_map tests fail). AI-2
  (`feat/autonomy-063-profile-store`) and AI-3 (`feat/autonomy-063-signoff`, stacked on AI-2)
  committed; AI-3 vitest 186 files / 1841 tests green and tsc clean on host 2, 4 of 4 mutants
  killed. AI-4 (`feat/autonomy-063-acp-answers`, stacked on AI-2) written; host run queued.
  Finding: goose 1.63.0 permission asks carry no kind and no location, only `rawInput`; AI-4 adds
  `raw_input` to the ACP host's `PermissionAsk`. AI-5 to AI-8 not started this session (see the
  lane handover).
