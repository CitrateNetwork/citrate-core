---
created: 2026-12-13T07:30:00Z
branch: feat/v60-l0-wp09g-acp-chat-on-061
author: Larry Klosowski (drafted by Claude Opus 5.5 for the owner and the security lead)
status: active (review packet; the signed record pins this file by commit and SHA-256)
---

# Sign-off packet: `ACP_CHAT` (Citrate Core 0.6.1, beta)

This is the packet the owner and the security lead review and sign. The build check
(`src-tauri/src/signoff.rs`, run by `flags_tests::flags_requiring_signoff_have_a_verified_record`)
lets `ACP_CHAT` be `true` only when `release/signoffs/ACP_CHAT.json` carries both EIP-191
signatures over this file's commit and SHA-256, by the two keys registered in
`release/signoffs/signers.json`. Signing says: "I reviewed this packet and the change it
describes, and I accept the behaviour and the residual risks listed here for 0.6.1."

## 1. What turns on

One switch, `// @flag ACP_CHAT` in `src-tauri/src/lanes/l1/acp_chat.rs` (row in
`release/flags.json`), lets the chat run a turn over the Agent Client Protocol host
(`crates/citrate-acp-host`) instead of the HTTP sidecar:

- **goose** (`goose-acp` 1.63.0) and **Codex** (`codex-acp` 2.14.1 on Core's bundled Node 22.23.5,
  with the Codex CLI 0.177.3) run over ACP when the member picks them as the chat's harness.
  Both ship in Core's macOS arm64 and Linux x86_64/arm64 bundles (#1708, #1713), pinned by sha256
  in `release/agents.lock.json` and `release/components.json`.
- **Hermes stays on the HTTP sidecar.** `HERMES_ACP_PARITY` is `false`, so Hermes, the default
  harness, never runs over ACP unless that flag flips in a later, separately reviewed change.
- **Windows is refused** with the reason "external agents run on Windows once the Windows agent
  sandbox (L2-WP09) lands".

0.6.1 ships this as **beta**. The packaged first-turn runs on macOS and Linux runners were not
done; the evidence is the live host runs below (section 6).

## 2. The owner's decisions this implements

- **F-2, L1-Q2** (0.6.0 planset): Core is an ACP host; external harnesses run over ACP.
- **2026-12-09**: ACP un-deferred into the 0.6.x line.
- **2026-12-12 (owner, relayed by the lead)**: 0.6.1 ships ACP on as beta without the packaged
  live runs; the owner and the cohort test it in the app and the audit follows. The owner
  accepted the three policy calls in CitrateNetwork/citrate-security#260: Codex and goose ask
  before acting; no egress proxy in 0.6.1; Codex adds about 165 MB compressed per platform.
- Still required by the owner: an independent review of every PR, and the HIC, approval and
  mode guards as merged.

## 3. How every agent action is gated

1. **Launch policy** (`lanes/l2/hic/harness_map.rs`, #1724). Each launch reads the member's HIC
   level. Unverified cells and the missing L2 sandbox (`in_sandbox = false`) fall back to the
   HIC-1 cell at every level, so:
   - **Codex**: `approval_policy = "on-request"`, `sandbox_mode = "read-only"`, ACP session mode
     `read-only`, at every level in 0.6.1. Core writes Codex's `config.toml` itself at each launch
     (`[analytics] enabled = false`, Core's model route) and refuses a foreign `CODEX_HOME`.
     Only `read-only` and `workspace-write` are allowed modes; never `agent` or
     `agent-full-access`.
   - **goose**: Core forces and checks `GOOSE_MODE=approve`, with the keyring and telemetry off
     and Core's model route as goose's provider.
2. **Mode lock** (#1724). Core sends `session/set_mode` right after `session/new` and refuses the
   session if the agent does not offer or accept the mode.
3. **Mode-violation guard** (#1726, deterministic tests #1727). If the agent reports
   `current_mode_update` to any other mode, the host marks the session violated before it kills
   the agent: every later notification is dropped, every pending or later permission request is
   answered cancelled without reaching the HIC policy, open approval cards are withdrawn, and the
   member sees why the session ended. The webview stops applying the turn at the same point.
4. **The member.** Every `session/request_permission` goes through Core's HIC permission engine
   and becomes an approval card; a deny or a timeout runs nothing.
5. **Core MCP gateway.** The agent reaches Core's own tools only through the gateway, whose
   tokens are read-only: no node write tools over ACP.

## 4. Threat notes and residual risk accepted for 0.6.1

- **No OS sandbox on macOS and Linux.** goose's shell, once the member approves a call, runs as
  the member. Codex applies its own sandbox (`read-only`). The L2-WP09 sandbox is not in 0.6.1.
- **No egress proxy.** Both agents reach the network directly with the member's rights (owner
  call 2).
- **`setsid` escape.** The kill on a mode violation goes to the agent's process group. A child
  that left the group survives it, with no ACP connection left. Closes with L2-WP09.
- **Prompt injection.** A hostile file or web page can steer the agent to request a harmful
  action; containment is the member's card (and Codex's read-only sandbox). Residual risk: a
  member who approves without reading.
- **Supply chain.** All bundled bytes are upstream releases pinned by sha256, with provenance
  checked in the vetting records (citrate-security#260, `VET-AGT-2026-12-12-goose`,
  `VET-AGT-2026-12-12-codex`). Node runs with `allow-jit` only on the `agent-node` binary
  (`entitlements-node.plist`).
- **Size.** Codex adds about 165 MB compressed per platform (owner call 3).

## 5. Tests

- `crates/citrate-acp-host`: the mode lock, the mode-violation guard (removing the notification
  guard or the permission guard fails 5/5 in #1727), the permission engine.
- `lanes/l1/acp_chat_tests.rs`: the bundled launch table agrees with `agents.lock.json`; Windows
  refusal; Hermes is never ACP by default while `HERMES_ACP_PARITY` is false.
- `harness_map` tests: Codex is `read-only` at all four levels; a non-allowlisted mode is refused.
- `agent_runtime_ipc` tests: Codex `config.toml` and `GOOSE_MODE` are written and checked.
- webview vitest: `acpProvider` stops after a mode violation (no tokens, no card).
- `flags_tests`: this record.

## 6. Evidence (live host runs, not the packaged app)

Build host 2, with a scripted OpenAI-compatible stub model (test-only, never shipped):

- goose: asks before writing; deny leaves no file; allow writes it; mode `approve`.
- Codex through Core's ACP host at #1724's head: `mode_set` `read-only`; an escalation asks; deny
  leaves no file; allow writes it; a plain write is blocked.
- Evidence tarballs: sha256 `f8c794bf…` (first run) and
  `9d6ff7efc88b374137278e0ef7b714b35cce73b6d6495d9b60214dce168455e5` (re-run after #1724).

Not done: the packaged first turn on macOS and Linux runners, and an HIC card in the packaged
app. The owner and the cohort test these in the beta.

## 7. How to sign

1. Register both addresses in `release/signoffs/signers.json`, exactly:
   `{ "owner": "0x<owner address>", "security-lead": "0x<security lead address>" }`. They must
   be different keys, and the two GitHub handles must differ (`signoff::validate`).
2. Each signer makes an EIP-191 `personal_sign` signature (65 bytes) over this exact text,
   eight lines joined by `\n`, no trailing newline (`signoff::signing_message`):

   ```
   citrate-core ACP_CHAT sign-off v1
   role: <owner | security-lead>
   github: <the signer's GitHub handle>
   date: <YYYY-MM-DD>
   repo: CitrateNetwork/citrate-core
   path: release/signoffs/ACP_CHAT_SIGNOFF_PACKET.md
   rev: <the 40-hex commit that last changed this file>
   sha256: <SHA-256 of this file at that commit>
   ```

3. Commit `release/signoffs/ACP_CHAT.json` with both signatures (shape in `signoff::Record`).
   `cargo test flags_tests` then passes with the flag on.
