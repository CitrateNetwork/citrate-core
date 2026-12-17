---
created: 2026-12-17
branch: feat/autonomy-063-park
author: Larry Klosowski (lane AUTONOMY-IMPL-2; Claude Opus 5.5)
status: active
---

# Sprint autonomy-063, second lane: work log

Companion to `SPRINT.md` in this folder (it lands with #1873; this file is separate so the two PRs
never touch the same lines). Decisions, method and exit criteria are in `SPRINT.md`; this file
records the second lane's work packages and evidence.

## AI-6: pause and notify instead of the decline (owner D6)

Branch `feat/autonomy-063-park`, from `origin/main` `b99ed395`.

What changes:

- An ACP agent's permission ask that needs the member is parked with no deadline
  (`citrate_acp_host::permission::Answer::Parked`). Before, Core's card ended after the ceremony's
  pending TTL (15 minutes, `ceremony::PENDING_TTL_MS`) and the agent was answered `cancelled`.
- The card closes, and the agent is answered `cancelled`, when the session's agent exits on its
  own, at `agent_session_close`, or at stop-all (`Cards::close_session`, run from the session's
  exit hook in `agent_runtime_ipc.rs`).
- Core's open card list is an inbox source (`agent-cards`), so a waiting card is a sticky
  "Waiting on you" item and the OS router posts one notification when the waiting set grows (only
  when the window is not in front, the member allowed notifications, and outside quiet hours).
- The card says the run waits for the member.

Deliberately unchanged, with why:

- Gateway connector cards (L1-WP26a) and `chat__*` tool calls (`chat_tools.rs` `CALL_WAIT`, 300 s)
  are live MCP HTTP calls from the agent's own MCP client, which keeps its own time limit; parking
  them in Core would hold a thread for a call the client has already given up on. They keep their
  limits.
- The node MCP approval inbox (`node_mcp_approvals::REQUEST_TTL_MS`) serves external MCP clients
  that poll a request id; its TTL and the characterization tests that pin it are unchanged.
- The Hermes sidecar's own 300 s waits (`ACTION_APPROVAL_TIMEOUT`, `MCP_APPROVAL_TIMEOUT`, the
  `shell_run` approval and the core-call deadline) live in citrate-agent-runtime: a cross-repo
  follow-up.

Data sources (Rule 7): the agent's `session/request_permission` (ACP host); Core's in-memory card
list (`acp_permission::Cards`, read by `acp_permission_cards`); the session's exit hook (ACP host);
the inbox's waiting set and `notify_waiting` (`<app local data>/notify/prefs.json`, the OS
permission, window focus).

Ratchet: no test is renamed or removed. Three existing tests change what they assert, because they
pinned the old 15 minute limit on ACP cards: `hic1_always_cards` and
`hic1_maps_allow_always_to_once` now assert a parked card with no deadline, and
`expired_request_answers_cancelled` now checks a card that has a deadline (a gateway connector
card), since an ACP card no longer has one. The lead signs off on this.

## Daily log

- 2026-12-17: AI-6 written and opened as #1879 (label `seam`). Host 1: citrate-acp-host
  permission_tests 9 passed (2 new), every host test file green; core `lanes::l1::acp_permission`
  19 passed (3 new); wider core filter 540 passed; 5 of 5 Rust mutants killed; clippy clean on
  both crates. Host 2: vitest 63 files / 542 tests, 5 of 5 TypeScript mutants killed, tsc clean.
  Not run: a real agent exit with a parked card (the exit hook is wired, only `close_session` is
  unit-tested); the OS notification on screen.
- 2026-12-17: not started this session: AI-5, AI-7, AI-8, the #1872 follow-up, the sidecar half of
  AI-6 (citrate-agent-runtime). Design notes in the lane handover (AUTONOMY-IMPL-2).
- 2026-12-17: review 6400591416 (Matr0xshka) on #1879 addressed. Stop (`agent_session_cancel`,
  through `stop_session_turn`) closes the session's cards as cancelled; the main chat passes the
  turn's abort signal to the card; at most 4 waiting cards per session (fails closed); the
  0.6.2 `agent-sessions` inbox source removed (lead decision, ADR
  2026-12-17-agent-sessions-inbox-source-superseded); a gateway card in the inbox says when it
  ends. Merged main (#1872). Host 1: `lanes::l1::acp_permission` 25 passed, wider core 557
  passed, host crate green, 4 of 4 Rust mutants killed, clippy clean, rustfmt applied. Host 2:
  vitest 169 files / 1708 tests in src/notify, src/shell/actions/l1, src/agent, src/bridge;
  5 of 5 TypeScript mutants killed; tsc clean.
