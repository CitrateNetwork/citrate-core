---
created: 2026-12-19
branch: feat/064-approve-engine
author: Larry Klosowski
status: accepted (owner decisions A1, B1, C1, signed off in chat 2026-12-18; WP-064 approvals engine)
planset: 0.6.4 sprint (citrate-core .agentile/sprints/active, WP-064 approvals); builds on ADR-2026-12-18-fewer-prompts
supersedes: in part D2, D4, HGW-1, and the 0.6.3 rule (#1887, #1913) that a command outside Core's sandbox asks under every envelope
---

# ADR 2026-12-19: under "Auto for safe actions" the agent runs ordinary commands; what always asked still asks

## Context

ADR-2026-12-18-fewer-prompts changed defaults and left the engine's rules alone. Testing showed the
largest source of prompts was untouched: every terminal command outside Core's sandbox asked, and
Core's sandbox is not enforced on macOS or Linux today, so every command asked. Codex launched
read-only at every level (its HIC-2 cell was unverified), and every ACP session counted as having
read untrusted content, always, so no envelope could cover a Codex or goose command.

On 2026-12-18 the owner signed off three decisions:

- **A1.** Under "Auto for safe actions", ordinary terminal commands run without Core's sandbox
  inside the workspace envelope's folders. The command classifier keeps asking for git push and
  PR creation, commands that send data out (curl or wget POST and uploads, scp, rsync to a remote,
  nc), package installs (npm, pip, cargo, brew, apt install, a download piped to a shell), sudo,
  deletes or writes outside the granted folders, and screen or app control. Hermes cards also get
  "Allow for this session".
- **B1.** Codex's HIC-2 harness cell is verified, so Codex starts workspace-write in its session
  folder under a safe envelope, after one acceptance run on a build host passes.
- **C1.** ACP sessions are no longer always tainted. Taint is tracked for real: a web fetch or a
  read of a tool's output Core cannot vouch for marks the session. The workspace envelope covers
  ACP sessions whose folder is inside it.

Unchanged, and pinned by tests: signing, money, keys, wallet sends, publishing, connector writes
and messages, grant and level changes, and the STILL_ASKS list always ask, at every level.

## Decision

1. **A new untrusted-content rule, `SafeCommands`** (stored `safe_commands`), used by "Auto for
   safe actions" and by "Allow for this session" (ACP and Hermes). Before the session reads
   untrusted content, a command outside Core's sandbox runs under it only when all of these hold:
   - Core read the whole command itself (`command_check`), found nothing on the owner's list, and
     could place every file it writes;
   - every file it writes is inside the envelope's folders (judged as a write, strictly);
   - the request carries `command_checked`, which only Core's request builders set.

   After the session reads untrusted content, `SafeCommands` behaves exactly as the 0.6.3
   local-undoable rule: edits it can undo, and commands only inside Core's sandbox.
   `Strict`, `LocalUndoable` and `Waived` envelopes keep the 0.6.3 sandbox rule unchanged, and a
   renewal keeps the rule an envelope was granted with, so an envelope granted before 0.6.4 is
   never widened without the member confirming again.

2. **The check moves into the envelope store's `consume`**, the one place that knows the
   envelope's rule, before any use is counted. A command that asks counts nothing.

3. **A command Core cannot read asks.** An inline script for another interpreter (`python -c`,
   `node -e`, `osascript`), a path with `~`, `$`, a backtick or `..`, or a bare `cd` makes the
   reading opaque, and an opaque command is never checked.

4. **Taint is tracked (C1).** The ACP host keeps a sticky per-session flag, set when a tool call
   of kind `fetch` or of a kind outside the local kinds arrives. Core adds its own marks
   (`hic::taint`): a fetch permission ask, a command that reads from the network, a connected
   app's tool result. Hermes's own taint record is added to, never subtracted from. A mark lasts
   for the session.

5. **The workspace envelope covers ACP sessions whose folder is inside it (C1)**
   (`envelope_for_workdir`); a session's own envelope still wins.

6. **Codex at HIC-2 is verified (B1)**, so it launches `workspace-write` in its session folder.
   The acceptance run: the pinned Codex 0.177.3 with codex-acp 2.14.1 on Node 22.23.5, driven
   through Core's ACP host with Core's HIC-2 configuration on build host 2, 2026-12-19. All four
   scenarios passed: the mode was set and kept; a write inside the folder ran with no ask; a write
   outside was blocked, and when escalated a deny left no file and an allow wrote it; a plain
   network call was blocked, and when escalated a deny reached nothing and an allow reached the
   server. Evidence archive sha256
   `85aac6561b88ea5f3f86f4147f3b4b597bcccdce236fdde197390f563466a4b2` (kept with the lane's
   handover). Not run: apply_patch writes, macOS, non-root Linux, the full app.

7. **Hermes's command card offers "Allow for this session"**, prepared by Core from the held
   command in Hermes's own list (`hic_hermes_session_allow_prepare`); the webview sends only ids.

## Follow-up decisions (lead, 2026-12-19, on the lane's questions)

8. **A command that runs a file changed during the session asks (1a).** Core records when it
   opens each session (`hic::edits`). A command that runs a script, a package manager's
   `package.json` and the scripts it names, a Makefile, the `build.rs` and `Cargo.toml` files
   under the folder for `cargo`, and similar build definitions, is checked only while each of
   those files is older than the session's start and is not written by the same command. When
   the session's start is not known, such a command asks. Changes by the member during the
   session also count, which only ever asks more. Not covered: source files a build compiles
   and a test run executes; those are the member's project, and the owner's A1 keeps builds and
   tests running.
9. **Codex starts with its plugins feature off (2a).** Core's Codex config carries
   `[features] plugins = false` at every level, so a launch no longer downloads Codex's curated
   plugins at start-up. Checked on build host 2 with the pinned Codex 0.177.3: with the feature on
   its home gained about 120 MB under `.tmp/plugins`; with it off, nothing.
10. **Acceptance on macOS and non-root Linux before release (3a)**, on a hosted GitHub macOS
    runner and as a non-root user on a build host. Evidence goes in the lane handover.
11. **Hardening of the command reading and the Hermes session folder**, from review. The details
    are kept privately with the security team.
12. **Codex on Linux without its sandbox starts read-only (lead decision (a), after 3a).** The
    non-root acceptance run on Ubuntu 24.04 showed that Codex's own sandbox cannot start for an
    ordinary user when unprivileged user namespaces are restricted (the stock setting there). It
    failed closed. Core now reads those kernel settings and, when they restrict, probes the
    system's bubblewrap once per run; if Codex cannot sandbox, its HIC-2 launch falls back to the
    HIC-1 cell (read-only) and the opened line says why in one plain sentence. macOS passed all
    scenarios on a hosted runner.
13. **A file's change time counts too (review).** On unix the changed-file rule in item 8 uses the
    later of the file's modification and change times.

## Tests renamed or changed on purpose (ratchet-adr)

| Before | After | Why |
|---|---|---|
| `a_command_outside_the_sandbox_asks_under_every_stored_envelope` | `a_command_outside_the_sandbox_asks_unless_the_safe_rule_and_cores_check_let_it_run` | A1: no longer every envelope |
| `only_hermes_at_hic1_is_verified_until_the_spike` | `hermes_at_hic1_and_codex_at_hic2_are_the_verified_cells` | B1 |
| `the_default_safe_envelope_does_not_cover_acp_sessions` | `the_default_safe_envelope_covers_an_acp_session_whose_folder_is_inside_it` | C1 |
| Codex launch tests expecting read-only at HIC-2 | expect workspace-write at HIC-2 only | B1 |
| Safe-mode tests expecting the stored `local_undoable` rule | expect `safe_commands`; a renewal keeps the granted rule | A1 |
| `is offered only for local reads and edits` (`offersSessionAllow` pinned `execute` to false; from #1931) | `is offered for local reads, edits and commands`: `execute` offers it, deletes, the network, unknown tools and signing still do not | A1: Core reads and checks each command, so a session allow covers ordinary commands too |
| `commands_deletes_the_network_unknown_tools_and_signing_never_offer_it` (ACP card) | `deletes_the_network_unknown_tools_and_signing_never_offer_it`, plus a command card that offers it | A1 |

## Consequences

- Fewer prompts: under "Auto for safe actions" builds, tests, local git and file work in the
  member's folders run without asking for Hermes, Codex and goose.
- What protects the member from instructions hidden in fetched content is now the real taint
  record plus the command reading, instead of a sandbox that is not enforced on macOS or Linux.
  The threat analysis is kept privately with the security team.
- Signing, money, keys, wallet sends, publishing, connector writes and messages, grant and level
  changes, and STILL_ASKS are unchanged and keep their tests.
