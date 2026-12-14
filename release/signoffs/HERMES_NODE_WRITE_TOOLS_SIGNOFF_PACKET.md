---
created: 2026-12-12T20:00:00Z
updated: 2026-12-13 (faucet_request card, D-5; beta single signer, #1735; final for signing)
branch: feat/v60-l0-wp09v-hermes-node-write-tools
author: Larry Klosowski (drafted by Claude Opus 5.5 for the owner and the security lead)
status: active (review packet; the signed record pins this file by commit and SHA-256)
---

# Sign-off packet: `HERMES_NODE_WRITE_TOOLS` (Citrate Core 0.6.1)

This is the packet the owner and the security lead review and sign. The build check
(`src-tauri/src/signoff.rs`, run by `flags_tests::flags_requiring_signoff_have_a_verified_record`)
lets `HERMES_NODE_WRITE_TOOLS` be `true` only when `release/signoffs/HERMES_NODE_WRITE_TOOLS.json`
carries both EIP-191 signatures (role `owner` and role `security-lead`) over this file's commit and
SHA-256, each by the key registered for that role in `release/signoffs/signers.json`. Signing says: "I reviewed this packet and the change it describes,
and I accept the behaviour and the residual risks listed here for 0.6.1."

## 1. What turns on

One switch, `HERMES_NODE_WRITE_TOOLS` in `src-tauri/src/hermes_mcp.rs`, drives two things:

- Hermes's allowlist entry for the node's own MCP server (`hermes/mcp.json`, `node` entry) says
  `allow_write_tools: true`, so the sidecar offers Hermes the node's write tools.
- The connect token core mints for Hermes (label `Hermes (built-in)`, reserved, in memory only,
  renewed at each start) is a full token instead of a read-only one.

The same change builds the app's node MCP server with the L1 HIC write gate
(`NodeMcpState::with_write_gate` in `node_mcp::build_node_mcp_state`). Before this change the gate
existed (#1377, #1387) but the app never installed it, so the server would have refused every
Hermes write ("the HIC gate for Hermes is not available in this build").

## 2. The owner's decisions this implements

From the 0.6.0 planset (citrate-federation, branch `plan/v60-agentic-cohort`, fed#688,
`.agentile/planset/2026-11-07-v060/`, rev `de14576a3a39ec32f70e8143cc512d8ac2c3a3e0`):

- **D-5** (10_OWNER_QUESTIONS.md): "Node write tools propose-only, from HIC-1. deploy_propose,
  tx_propose, faucet_request at HIC-1 and above; each proposal still goes through the ceremony;
  HIC-0 stays read-only."
- **L1-Q1** (10_OWNER_QUESTIONS.md): "All of them (pin_add, cluster_join, cluster_share,
  invite_create, invite_revoke, plus deploy, tx, faucet). Owner: the agent should have as many
  tools as any foundational coding and work agent; start looser, and members restrict or
  unrestrict writes and deploys in settings (F-27)."
- **F-27** (08_OWNER_FEEDBACK_2026-11-26.md): "Agents start loose: every node write tool is
  available (propose-only into the ceremony for chain effects), setup preselects HIC-3 in the
  workspace, and members tighten writes and deploys in settings."
- Owner sign-off relayed by the lead 2026-11-30 ~05:00Z ("SIGNED OFF all Hermes node write tools,
  still HIC-gated"), recorded in #1377. On 2026-12-12 the owner moved it to 0.6.1 and asked for a card on faucet_request too (D-5).

## 3. The write tools and what each one does

| Tool | Kind | What happens when Hermes calls it |
|---|---|---|
| `tx_propose` | Signature | Opens a SignatureCeremony for a transaction from the member's wallet. Nothing is signed or sent unless the member approves it in the ceremony. |
| `deploy_propose` | Signature | Refused at once unless the D-4 deploy gate is READY for exactly these bytes; otherwise opens a contract-creation SignatureCeremony. Nothing is signed or sent without the member. |
| `pin_add` | Action | Queues an approval card to pin a CID on this node (local pin, no bond, no transaction). Runs only after the member approves. |
| `anchor_propose` | Action | Queues an approval card to run the decision-record anchor pass now; after approval each closed day still gets its own card before anything is signed. |
| `cluster_join` | Action | Queues an approval card to join a group's cluster mesh. |
| `cluster_share` | Action | Queues an approval card to announce a pinned file to a group's cluster. |
| `invite_create` | Action | Queues an approval card to create a one-time invite link; whoever opens it asks to join and the member approves or declines that separately. The approved result gives Hermes the link. |
| `invite_revoke` | Action | Queues an approval card to revoke an outstanding invite. |
| `hermes_session_send`, `hermes_session_stop` | Action | Queue an approval card to send text to, or stop, a Hermes session. |
| `faucet_request` | Budgeted | Queues an approval card (D-5). After the member approves, it asks the Citrate faucet for deploy gas for the member's own wallet only, only while the member's faucet grant in Settings is on, only when the balance is short for a READY deploy, at most once per 24 hours (`faucet_tests`). A declined card sends nothing. A member's own MCP client (not Hermes) still calls the faucet at once under the same rules. |

## 4. How every write is gated

In order, for a call made with Hermes's token (`node_mcp_protocol::tools_call`):

1. **Token scope.** A read-only token is refused every write before anything else. With the flag
   on, Hermes's token is a full token; the ACP gateway's tokens stay read-only whatever the flag
   says (`mcp_gateway_tests::write_tools_absent_and_refused`).
2. **HIC gate** (`lanes/l1/node_write_gate.rs`, over the L2 engine's matrix and the member's level
   store `<app data>/agent/hic-levels.json`). HIC-0 (observe) or a quarantine refuses the call with
   "Nothing was queued". A level store that cannot be read counts as HIC-1; one that cannot be
   opened refuses every write. Any other answer, including an HIC-2 envelope or HIC-3 sandbox that
   would allow, goes on to step 3: the gate never spends an envelope operation and never records
   an automatic allow.
3. **The member.** Signature tools open the SignatureCeremony; Action tools and `faucet_request`
   become a request in the node server's approval inbox, shown in the app with the token's label. Only the app's
   `node_mcp_decide` command, on the member's click, approves; a decline closes the ceremony and
   runs nothing. Requests expire after 15 minutes; at most 16 are pending.
4. **Sidecar card.** Once a Hermes session has read MCP output (always untrusted), the sidecar also
   asks the member on its own MCP approval card before an effectful call is even sent.

An approved `faucet_request` then also runs under the faucet's own rules (section 3).

## 5. Threat notes

- **Prompt injection drives Hermes to propose a harmful transaction or deploy.** Contained by the
  ceremony: the member sees the decoded action, cost and destination (raw data needs an explicit
  acknowledgement) and signs or declines. Residual risk: a member who approves without reading.
- **Card flooding.** At most 16 pending requests; a flood is refused before any ceremony opens
  (`node_mcp_tests::a_flood_of_writes_is_capped_before_any_ceremony_opens`).
- **Impersonation on a card.** The `Hermes (built-in)` label is reserved; members cannot issue a
  token with it, and the card's origin strips control and bidi characters.
- **Token theft.** Hermes's token is in memory only (hash), renewed at each start, and its
  plaintext reaches the sidecar only through the 0600 `hermes/mcp.json`. A local process that can
  read that file can propose writes as Hermes; every write still needs the member's card (or, for
  the faucet, the member's grant). The server binds loopback only.
- **Invite links reach the agent.** An approved `invite_create` returns the link to Hermes, which
  could pass it on. Opening a link only asks to join; the member approves each join separately.
- **Data leaving the machine.** `pin_add` and `cluster_share` send a file's CID to other machines
  of a group, only after the member approves the card.
- **Faucet.** A card per call, then the faucet's rules (section 3). Worst case after an approval:
  one faucet drip of deploy gas per 24 hours to the member's own wallet while the member's grant
  is on. No member funds move.
- **Level scope.** Hermes's token names no chat session, so the gate judges every Hermes write at
  the member's **default** level (session id `hermes-node-mcp`). A per-session level or a
  quarantine set on one Hermes chat is not seen by this gate; HIC-0 as the default refuses every
  write, and the member's card is still required at every level.
- **Taint.** The gate always treats Hermes as tainted, so an HIC-2 envelope never stands in for the
  member here (a taint only turns an allow into an ask).

## 6. Tests

New (`src-tauri/src/lanes/l1/node_write_gate_tests.rs`, server built the way the app builds it,
Hermes's own token, the caller the HTTP transport builds from it):

- `l0_wp09v_hermes_gets_a_full_token_and_is_offered_every_write_tool`
- `l0_wp09v_no_hermes_write_runs_without_the_members_approval_at_any_level` (HIC-1, no answer,
  unreadable store, HIC-2, HIC-3: every write tool, faucet_request included, only becomes a
  pending request; the two signature tools open their ceremony and nothing is signed; no faucet
  call)
- `l0_wp09v_a_declined_card_refuses_the_write_and_nothing_can_run_it_after` (decline, then approve,
  start and finish are all refused; Hermes's `request_status` says `rejected`)
- `l0_wp09v_hic_0_or_a_quarantine_refuses_every_hermes_write_before_anything_is_queued`
- `l0_wp09v_a_level_store_that_cannot_be_opened_refuses_every_write`
- `l0_wp09v_hermes_faucet_request_waits_for_the_members_card_and_a_decline_sends_nothing`
- `l0_wp09v_other_clients_keep_the_faucet_grant_as_their_consent`
- `l0_wp09v_the_server_judges_hermes_as_tainted_at_the_default_level`

Kept and still green: the L1-WP18a gate matrix (`node_write_gate_tests`), the L0-WP10p seam
(`node_mcp_hermes_tests`: no gate wired refuses, a refusal queues nothing, a pass still waits for
the card), the node MCP write-path tests (`node_mcp_tests`), the faucet rules (`faucet_tests`),
CH-8 (`lq_ch8_node_mcp_scope`, its first test now pins "the token scope follows the flag"), L6-CH-2
(`char_hermes_node_write_tools_follow_the_signed_flag`), and `flags_tests`.

## 7. Not covered, for the record

- **One signer for the beta.** Owner decision (2026-12-12/13, #1735, ADR-2026-12-13-l0-wp09w):
  the owner is also the security lead for this sign-off, under the beta single-signer exception,
  which is allowlisted to `ACP_CHAT` and `HERMES_NODE_WRITE_TOOLS` only. Both roles are signed
  by the owner (GitHub `SaulBuilds`) with one dedicated key, the 1Password item "citrate-core
  release sign-off", address `0x8f4f62af3be9c013dfe13891efc4656146aa9053`, registered for both
  roles in `signers.json`. No second person reviews this change before the beta; the audit
  reverts the exception, and this record must then be re-signed by two people.

- **ACP chat.** Hermes over ACP (`ACP_CHAT`) reaches the node through the MCP gateway, whose tokens
  are read-only. With `ACP_CHAT` on, Hermes in an ACP chat has no node write tools; only the
  default (non-ACP) Hermes chat does.
- **40204 publish** (L2-WP16, #1281) and L2's `contract_compile` / `deploy_gate_run` are not in the
  node MCP catalog in this build, so this record does not expose them.
- **Runtime proof.** The behaviour is proven by tests on the server code. A walkthrough in the
  packaged app (Hermes proposes a transaction, the member declines and then approves one) is
  still to be recorded.

## 8. How to sign

1. `release/signoffs/signers.json` registers the key for each role. For this beta sign-off both
   roles are `0x8f4f62af3be9c013dfe13891efc4656146aa9053` (section 7); outside the
   single-signer exception they must be different keys.
2. Each signer makes an EIP-191 `personal_sign` signature (65 bytes, low-s) over this exact text,
   eight lines joined by `\n`, no trailing newline (`signoff::signing_message`):

   ```
   citrate-core HERMES_NODE_WRITE_TOOLS sign-off v1
   role: <owner | security-lead>
   github: SaulBuilds
   date: <YYYY-MM-DD>
   repo: CitrateNetwork/citrate-core
   path: release/signoffs/HERMES_NODE_WRITE_TOOLS_SIGNOFF_PACKET.md
   rev: <the 40-hex commit that last changed this file>
   sha256: <SHA-256 of this file at that commit>
   ```

3. Commit `release/signoffs/HERMES_NODE_WRITE_TOOLS.json` with both signatures and
   `"beta_single_signer": true` (shape in `signoff::Record`; without that field the two GitHub
   handles and keys must differ). `cargo test flags_tests` then passes with the flag on.
