---
created: 2026-11-30
branch: feat/v60-l1-wp02-acp-adr
author: Larry Klosowski
status: active
acp_crate: 5.6.1
acp_schema: 1.22.0
acp_protocol: 1
---

# ACP host (citrate-acp-host)

Citrate Core is the Agent Client Protocol (ACP) **client**: it spawns a pinned coding agent as a
child process and speaks ACP with it over the child's stdio. The host is the workspace crate
`crates/citrate-acp-host` (planset 2026-11-07-v060, `lanes/L1_AGENT_RUNTIME.md` WP02 and WP03).
The decision record is the federation ADR `.agentile/adrs/ADR-2026-11-27-acp-host.md`.

The frontmatter values `acp_crate`, `acp_schema` and `acp_protocol` are checked by
`crates/citrate-acp-host/tests/pin_tests.rs::acp_schema_version_is_recorded`. Change them only in
the same PR that moves the pin.

## The pin

| What | Value | Checked by |
|---|---|---|
| SDK crate | `agent-client-protocol = "=5.6.1"` (crates.io) | `pin_tests.rs::acp_crate_is_exact_pin` (exactly one version in `Cargo.lock`) |
| SDK archive | sha256 `e2889673b9bc92e57857cb780f5431b684840c78a95a8edaa4afc00293d10dda` | `pin_tests.rs::acp_crate_checksum_is_the_reviewed_one` (Cargo.lock and `release/dep-intake.json`) |
| Schema crate | `agent-client-protocol-schema` 1.22.0 (the SDK pins it with `=`) | `pin_tests.rs::acp_schema_version_is_recorded` |
| Protocol version | 1 (`ProtocolVersion::LATEST`, sent in `initialize`) | `pin_tests.rs::protocol_version_is_stable_v1` |
| Features | defaults only: no `process`, no `stdio` (Core spawns the child itself) | `crates/citrate-acp-host/Cargo.toml` |

A second version of the SDK anywhere in the tree fails `acp_crate_is_exact_pin`, which runs in
`cargo test --workspace` on every PR. citrate-core has no cargo-deny configuration, so this test is
the ban.

The dependencies the SDK brought into `Cargo.lock` at intake are recorded in
`release/dep-intake.json` (row `L1-WP02/WP03`).

## Threading

`AcpHost::new` builds one tokio multi-thread runtime with two worker threads named `acp-host`
(`src/session.rs`). It is separate from Tauri's runtime, so a stalled agent never holds an app
thread. The SDK 5.6.1 transport (`ByteStreams`) and its handlers are `Send + 'static`, so a
current-thread runtime with a `LocalSet` (the planset's first proposal) is not needed.
`AcpHost::start` blocks until the session is ready or refused and must not be called from inside an
async runtime.

## Methods

What the host sends to the agent (it is the client):

| ACP method | Kind | Where |
|---|---|---|
| `initialize` | request | `session.rs` `drive`: protocol version, `clientInfo`, and client capabilities `fs.readTextFile: false`, `fs.writeTextFile: false`, `terminal: false` |
| `authenticate` | request | only when the session names a method id; a credential is never sent (`start` refuses an id the secret scan matches) |
| `session/new` | request | `cwd` = the session's worktree, `mcpServers` = what Core passes |
| `session/prompt` | request | one per member turn |
| `session/cancel` | notification | Stop |

What the host answers from the agent:

| ACP method | Kind | Where |
|---|---|---|
| `session/update` | notification | appended to the sequenced event log (`events.rs`), redacted |
| `session/request_permission` | request | answered from Core's policy (`permission.rs`), and the verdict is logged |

Not served yet: `fs/*` and `terminal/*` (L1-WP05; the host advertises neither capability until
then), `session/load` and `session/set_mode` (later L1 work packages).

## Process rules

- `process.rs`: the agent runs as the leader of its own process group (so a kill reaches its
  grandchildren) with a cleared environment holding exactly what the caller passes; loader
  variables are refused, as is an environment or argument list with a credential shape; every
  ACP frame Core writes to the agent is scanned for credentials first; the agent's stderr is kept
  in a bounded ring (64 KiB) that is never logged.
- `registry.rs`: nothing is spawned until the launch's files hash to their reviewed sha256
  (`release/agents.lock.json`).
- `session.rs`: `session/update` content and permission records are redacted before they enter
  the event log.

## Chat over ACP (L1-WP09)

A conversation whose provider kind is `"acp"` (`src/agent/acpProvider.ts`) runs through the
`agent_session_*` commands in `src-tauri/src/lanes/l1/acp_chat.rs`. The choice is made in
`src/shell/actions/l1/acpChat.ts`: only with the `ACP_CHAT` build flag on, in the desktop app,
when `agent_runtimes_list` reports the member's harness as runnable. Otherwise the chat keeps its
HTTP sidecar loop and the existing fallbacks.

| Command | What it does |
|---|---|
| `agent_runtimes_list` | Every `agents.lock.json` row with `runnable` and, when not, the reason (the harness picker). |
| `agent_session_new` | Starts the session: a route for this session only, the system prompt in the agent's home, a worktree in the granted default workspace. |
| `agent_session_prompt` | One member turn. A cloud session's turn starts only while remote sends are allowed. |
| `agent_session_cancel` | Stop: `session/cancel`, then the process group is killed after the grace. |
| `agent_session_events` | The event log after a sequence number (wait at most 25 s). |
| `agent_session_close` | Stops the agent, revokes the route, closes the worktree (kept, with its branch named, when it holds work). |

What runs in this build: the bundled Hermes only (`hermes --acp`, the externalBin built from the
`hermes-sidecar` commit in `release/components.json`; lock `delivery: "bundled"`). Its trust root
is the app bundle's signature, the same as the HTTP sidecar Core runs from that file. The launch
hashes the file when it is prepared and the host checks the hash again before the spawn. Every
other agent waits on its signed component (L1-WP13) and is listed with that reason.

Hermes takes its route only from the launch environment: `CITRATE_ROUTE_BASE_URL` and
`CITRATE_ROUTE_TOKEN` (from `launch_env`), `CITRATE_ROUTE_MODEL`, and the system prompt file named
by `CITRATE_HERMES_ACP_PROMPT_FILE`, written in its own home. Each session gets its own route (the
member's cloud model, or Core's llama-server with no key). The route is revoked when the session
closes and when the agent exits.

Permission requests are decided by the HIC engine (L1-WP06). A request the engine asks the member
about is shown in the chat on the Signature Ceremony's chainless card with the HIC banner. Only an
explicit Approve answers `allow_once`. Anything else is refused or `cancelled`, never an allow.
