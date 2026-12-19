---
created: 2026-12-18
branch: feat/064-fewer-prompts
author: Larry Klosowski
status: accepted (owner direction 2026-12-18 on 0.6.3 test feedback; WP-064 approvals quick wins)
planset: 0.6.4 sprint (citrate-core .agentile/sprints/active, WP-064 approvals); AUTONOMY-REVIEW 3.1 to 3.10
---

# ADR 2026-12-18: fewer prompts by default; money, keys, publishing and control still always ask

## Context

Owner, testing 0.6.3: "everything is too permissioned and it asks for a lot of things... it will
be hard for any new user to actually get going and do meaningful work if the agent is gonna ask
for permissions at every single thing even when told they have clear go aheads... loosen the
general scope so the harness can act agentically as intended."

What a new member got in 0.6.3:

- Setup preselected HIC-3 (`SETUP_PRESELECT = Sandboxed`). HIC-3 needs Core's sandbox and a
  worktree; the sandbox is not enforced on macOS or Linux, so the engine ran HIC-3 as HIC-1
  (`engine.rs` `level_in_force`). The recommended answer asked every time.
- "Auto for safe actions" ended silently after its hours (default 8) and the agent went back to
  asking, with no renewal while the member was working.
- An ACP card (Codex, goose, Claude) offered only "this one call". There was no way to say "go
  ahead for this session".
- Hermes's own `memory_assert` and `journal_append` asked every time, at every level, although both
  are local and can be undone.

## Decision

Change defaults and add go-aheads. **The engine's rules do not change** (`engine.rs` `evaluate`,
the taint rules, `shell_needs_sandbox`, the harness map). Every change below composes an envelope
or a level the engine already understands, prepared and confirmed by the member, recorded in the
HIC outbox, visible with an end time, and revocable at once.

1. **Setup default: HIC-2, "Auto for safe actions" over the workspace.** `SETUP_PRESELECT` is
   `Envelope`. Choosing it (the member still confirms; a preselect is never an answer, H-10) also
   grants the safe envelope over one folder, `~/Citrate Workspace`, which the setup card names.
   When that folder is not granted yet, Confirm creates and grants it through first run's own path
   (`workspace_default::ensure_workspace`, same checks: a real folder in the home, owned by the
   member, not writable by other users). The folder is granted first, then the envelope, then the
   level; a refusal before the level leaves the level unanswered.
2. **Existing members are not upgraded silently.** A setup card, "Fewer questions from your agent"
   (`auto-safe`), suggests the same thing once; it is dismissed with the checklist's own dismiss.
3. **The safe mode renews while in use.** On each chat turn (at most every 5 minutes) core renews
   the live "Auto for safe actions" envelope once less than half its hours are left, on the same
   folders and classes, checked against the write grants of now, in one recorded grant that names
   the envelope it replaces. It never turns a mode on, never revives an ended or revoked one, never
   renews a plan's, a card's or a session's envelope, and does nothing unless the default level is
   HIC-2. With no use for its hours it ends, and the panel and the card say so.
4. **"Allow for this session" on the ACP card.** Offered only for a local edit or read. Core finds
   the card's session and that session's folder itself (the webview sends no terms and no folder)
   and prepares that session's own envelope: `SAFE_CLASSES` in the folder, the safe mode's
   untrusted-content rule, at most 8 hours, and HIC-2 for that session only when it was at HIC-1
   (the card line says so). A HIC-2 or HIC-3 session keeps its level; a HIC-0 session is refused. The
   app's ACP policy source now reads a session's **own** envelope (never the default one). Commands
   outside Core's sandbox, deletes, the network and unknown tools still ask; a card a signature
   decides never offers it and core refuses it.
5. **No card for `memory_assert` and `journal_append` at HIC-2 or above**, unless the session read
   untrusted content (the sidecar's `hic: "required"`), and never when the level cannot be read.

## What still always asks, at every level, and why

- **Chain effects and key operations** go to the signature ceremony (`evaluate` routes
  `is_chain_effect` to `SignatureCeremony`; CLAUDE.md rule 3). A signature moves money or binds the
  member's identity; neither can be undone by Core, so no envelope may cover one.
- **Money**: model spend beyond the escalation cap, the faucet, any transfer. Spending is not
  undoable and an envelope's spend is 0 in every mode composed here.
- **Publishing and anything that leaves the computer**: push and pull requests (owner D12), the
  network, connected apps, messages sent as the member (`STILL_ASKS`). Once data leaves, it cannot
  be called back.
- **Control**: changes to grants, levels or envelopes (`is_member_control`, the control decision).
  An agent that could widen its own permissions would make every other limit advisory.

## Not decided here (owner sign-off; follow-up lane)

These would change the engine's rules and wait for the owner:

- Commands without Core's sandbox under "Auto for safe actions" (`LocalUndoable{shell_unsandboxed:
  true}`, relaxing `shell_needs_sandbox`, with the command classifier keeping push, data-sending
  curl and installs asking).
- Marking the Codex HIC-2 cell verified (`harness_map.rs`) so Codex starts workspace-write.
- Letting the default safe envelope cover ACP sessions, and how ACP taint is tracked (today every
  ACP session counts as tainted).

Until then the honest effect of this ADR on macOS and Linux is: fewer cards for Hermes's memory and
journal writes, and file edits in an ACP session's folder after one "Allow for this session". Most
Hermes terminal commands still ask, because Core's sandbox is not enforced there.

## Tests

Adapted, not removed: `store_tests::upgrade_from_059_starts_at_hic1` and
`ipc_tests` now pin the HIC-2 preselect. New: `autonomy_modes_tests` (setup folder scope, renewal
rules, session allowance), `acp_permission_tests::session_allow`, and the webview tests
`workspaceAuto.test.ts`, `controlLevel.test.tsx` (0.6.4 block), `autoSafe.test.tsx`,
`sessionAllowButton.test.tsx`, `approveAgentPermission.test.ts` (0.6.4 block),
`localWritesAtHic2.test.ts`, `autonomyModes.test.tsx` (renewal line).
