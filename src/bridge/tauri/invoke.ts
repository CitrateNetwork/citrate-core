// =====================================================================
// citrate-core — timeout-wrapped Tauri invoke (UI-hang guard)
//
// Every Tauri command in the app goes through THIS `invoke`, not the raw one, so a command that never
// resolves (a wedged daemon socket, a stalled RPC route, a hung sidecar) can never leave a surface
// stuck on an infinite spinner. On timeout the returned promise REJECTS with `InvokeTimeout`, so the
// caller's normal error path fires and the surface falls to its honest empty/error state (Rule 1).
//
// This is a BACKSTOP layered above the Rust-side deadlines (comms/cluster UDS read timeouts, the RPC
// ureq timeout): those bound the work at ~5-6s and return a real error first; this catches anything
// with no Rust-side bound (or a hung invoke bridge itself). The default is set comfortably above the
// Rust deadlines so a real, slightly-slow call still returns its true result/error rather than being
// pre-empted here. NOTE: rejecting does not cancel the underlying Rust work (Tauri has no cancel) —
// it unblocks the UI. An unanswered node mutation must not be sent a second time.
// =====================================================================
import { invoke as rawInvoke, type InvokeArgs } from "@tauri-apps/api/core";
import { nodeReplyLost } from "../nodeReply";

/** Default backstop deadline (ms). Above the Rust IPC (5s) / RPC (6s) bounds so those surface their
 *  own honest error first; this only fires for a command with no server-side bound. */
export const INVOKE_TIMEOUT_MS = 12_000;

/** Commands that are LEGITIMATELY long-running and must NOT be pre-empted: browser/loopback flows that
 *  wait on the human (OAuth logins can take minutes), large file work, and first-run bulk writes.
 *  Bounding these would break a real login or a model download. Everything else — the daemon reads,
 *  chain RPC, roster/list/status calls that caused the pinwheel — keeps the default deadline. */
const UNBOUNDED = new Set<string>([
  "auth_login", // OIDC loopback — waits for the user to authenticate in the browser
  "connection_start", // MCP OAuth loopback — waits for the browser
  "social_start", // X/Discord OAuth loopback — waits for the browser
  "kyc_start", // opens the KYC flow in the browser
  "membership_checkout", // opens the external checkout popup
  "model_download", // large, resumable download (drives its own progress)
  "model_verify", // SHA-256 over a multi-GB model file
  "model_serve_start", // spawns the llama-server sidecar
  "memory_ingest_docs", // first-run bulk docs preload
  "memory_seed_context", // first-run bulk memory writes
  "memory_import_knowledge", // HUP-S3.1: first-run knowledge-corpus import (drives its own progress events)
  "model_catalog_download", // HUP-S0.2: catalog GGUF download (drives its own progress events)
  "storage_add", // HUP-S0.2: adding a large file to IPFS
  "storage_retrieve", // HUP-S0.2: retrieving a large file from IPFS
  "storage_backup_export", // K4: copies + hashes every stored file (drives its own progress events)
  "storage_backup_verify", // K4: SHA-256 over every file in a backup folder
  "storage_backup_restore", // K4: verify, then copy + re-hash every file (drives its own progress events)
  "components_update", // HUP-S5.5: a signed component download (a browser build is hundreds of MB)
  "node_mcp_decide", // HUP-S4.2: an approved MCP transaction signs, broadcasts and polls its receipt (up to ~60s)
  "media_intake_put", // L4-WP18: hashes a picked file of any size, seals a copy up to 512 MB
  "media_intake_get", // L4-WP18: opens a sealed blob of up to 512 MB
  "media_pick", // L4-WP18e: the OS file picker opened from Rust waits on the member
  // L1-WP09: one ACP agent turn (Codex, goose, Hermes over ACP) answers at its stop reason, which a
  // real task reaches in minutes. It is bounded by Stop (agent_session_cancel: session/cancel, then
  // the agent's group is killed after the 5 s grace), by the agent's exit (the host ends the turn
  // within ~1 s) and by agent_session_close. Under the 12 s backstop the chat said "could not
  // answer" while the turn ran on, and the next send met "a turn is already running".
  "agent_session_prompt",
]);

/** The kit's bound on each HTTP call to the authority (kit oidc.rs `OIDC_HTTP_TIMEOUT`, 15 s). */
export const OIDC_HTTP_TIMEOUT_MS = 15_000;
/** HTTP calls one sign-out can make (kit oidc.rs `AuthManager::logout`): the discovery fetch that
 *  names the revocation endpoint, then the revoke. */
export const AUTH_LOGOUT_HTTP_CALLS = 2;
/** What a sign-out may spend outside those calls: opening the vault (the system keychain can ask
 *  the member first) and erasing the sealed session. Not bounded by the kit; a keychain prompt left
 *  unanswered for longer than this still ends here as an `InvokeTimeout`. */
export const AUTH_LOGOUT_VAULT_ALLOWANCE_MS = 60_000;
/** AR-L0-WP29b: the deadline of `auth_logout`. Under the 12 s backstop a slow authority made the
 *  app report a failed sign-out while core went on and signed out. invoke.test.ts reads the two
 *  kit figures from kit/src/oidc.rs, so a change there fails the test until this follows. */
export const AUTH_LOGOUT_DEADLINE_MS = AUTH_LOGOUT_HTTP_CALLS * OIDC_HTTP_TIMEOUT_MS + AUTH_LOGOUT_VAULT_ALLOWANCE_MS;

// NodeManager::stop_inner can wait for Supervisor::stop (10 s), then Drop joins
// the monitor (45 s). The 30 s graceful stop runs inside that window. Arm and
// follow can both respawn the node. Leave room for a service reply (45 s socket
// timeout) without turning a hung call into an unbounded UI wait.
const NODE_TRANSITION_TIMEOUT_MS = 60_000;

/** HUP-S0.2 — commands that are long but BOUNDED Rust-side get a deadline just above that bound, so
 *  the Rust error (with its real cause) always arrives first and the UI never abandons a live turn. */
const LONG: Record<string, number> = {
  // AR-L0-WP29b: a sign-out revokes at the authority before it returns (see above).
  auth_logout: AUTH_LOGOUT_DEADLINE_MS,
  // D-12 invites: each group-daemon call is bounded at 5 s Rust-side (plus a ≤ 3 s connect).
  // Create reads the group name; revoke and decline read the inbox, then answer each requester;
  // approve adds, then (after an error) reads the roster; requests and my-requests make one or
  // two calls per open invite / request.
  group_invite_create: 20_000,
  group_invite_revoke: 30_000,
  group_invite_decline: 20_000,
  group_invite_approve: 20_000,
  group_invite_check: 20_000,
  group_invite_request: 20_000,
  group_invite_requests: 45_000,
  group_invite_my_requests: 45_000,
  // One non-streaming model turn. Local: Rust bounds it at AI_REQUEST_TIMEOUT (300 s). Remote (D-11):
  // a core model proxy call, bounded at provider_egress::CALL_TIMEOUT (600 s); setting a preset
  // tests its key live through the same transport.
  ai_chat: 630_000,
  ai_chat_tools: 630_000,
  ai_set_provider: 630_000,
  ai_chat_local: 330_000,
  ai_chat_local_tools: 330_000,
  // Loopback control calls to the Hermes sidecar: Rust bounds them at HERMES_CONTROL_TIMEOUT (30 s).
  hermes_start: 45_000,
  hermes_status: 45_000,
  hermes_skills: 45_000,
  hermes_run_skill: 45_000,
  hermes_pending_approvals: 45_000,
  hermes_bridge_pending: 45_000,
  hermes_resolve: 45_000,
  hermes_resolve_outcome_unknown: 45_000,
  hermes_stop: 45_000,
  // The terminal-commands switch restarts a running Hermes: a stop (~10 s grace) plus a start.
  hermes_terminal_set: 60_000,
  // HUP-S1.1c: session calls; events is a long-poll capped at 20 s Rust-side.
  hermes_session_open: 45_000,
  hermes_session_open_cloud: 45_000,
  // The scheduled-daemon open and the close are the same loopback control calls (30 s bound).
  hermes_session_open_unattended: 45_000,
  hermes_session_close: 45_000,
  // L1-WP09: starting an ACP agent blocks until it answers initialize and session/new, bounded
  // Rust-side at host_config().init_timeout (90 s), after its worktree is placed. A first start
  // (Codex: the bundled agent-node runs its entry script) can pass 12 s; a session that opens after
  // the UI gave up is never closed.
  agent_session_new: 120_000,
  // L1-WP09: the ACP events long-poll is capped Rust-side at acp_chat::MAX_EVENTS_WAIT_MS (25 s).
  agent_session_events: 30_000,
  // D-11 (P-8): two calls to Devin's API through the proxy (GET /self then POST /sessions; the
  // session then its messages), each bounded at provider_egress::CALL_TIMEOUT (600 s).
  delegation_approve: 1_230_000,
  delegation_status: 1_230_000,
  // HUP-S8.2: pairing tries up to 6 address hints at 2.5 s each, then a 5 s exchange (Rust-bounded).
  fleet_pair_join: 30_000,
  hermes_session_send: 45_000,
  hermes_session_events: 45_000,
  hermes_session_tool_result: 45_000,
  hermes_session_stop: 45_000,
  // #691: a steering message for the running turn (loopback control bound).
  hermes_session_steer: 45_000,
  // HUP-S2.2: the held shell_run commands and the member's decision (loopback control bound).
  hermes_shell_pending: 45_000,
  hermes_shell_decide: 45_000,
  hermes_mcp_pending: 45_000,
  hermes_mcp_decide: 45_000,
  // HUP-S1.4: interviewer tracks + briefs (same loopback control bound).
  hermes_tracks: 45_000,
  hermes_brief_create: 45_000,
  hermes_brief_check: 45_000,
  // HUP-S2.1: a grant change is sent to each open Hermes conversation (at most 8, each a 30 s
  // loopback call Rust-side) before the command returns.
  agent_grants_add_folder: 270_000,
  agent_grants_revoke: 270_000,
  agent_grants_full_access_confirm: 270_000,
  agent_grants_reset: 270_000,
  // HUP-S10.1: one image generation; Rust bounds it at 600 s (local server) / 300 s (provider).
  media_generate_image: 630_000,
  // HUP-S10.2: Google API calls; Rust bounds each at the 15 s HTTP timeout.
  gsheets_read: 20_000,
  gsheets_append: 20_000,
  gcal_list: 20_000,
  gcal_create: 20_000,
  hermes_personas: 45_000,
  hermes_persona_check: 45_000,
  hermes_workflows: 45_000,
  // HUP-S3.3: starting a track workflow is one loopback control call (the run is polled after).
  hermes_track_workflow_run: 45_000,
  // HUP-S1.9: the sidecar's worker report (same loopback control bound).
  hermes_workers: 45_000,
  hermes_decide_stats: 45_000,
  // HUP-S4.4: the MCP dry-run check (probe bounded at 20 s in the sidecar, control call at 30 s).
  mcp_server_review: 45_000,
  mcp_servers_runtime: 45_000,
  // HUP-S0.1b: signing broadcast polls up to 60 s for the receipt (30 × 2 s, Rust-side).
  sign_and_broadcast: 75_000,
  // PQ-SEND / SEND-FIX (LASTWORK F-11): a member-account operation talks to the sponsor (30 s per
  // call) and the bundler (60 s per call) inside one command. The 12 s backstop would report
  // "timed out" for a prepare that is still running, and for a submit that core goes on to send:
  // the member would be told it failed and send again. Each deadline sits above the Rust bounds.
  // SEND-FIX2 S4: the account read also settles earlier calls (bounded at 20 s in Rust, plus the
  // check in flight: a receipt read 10, two chain reads 12), and a prepare's Rust bounds sum to
  // about 280 s on a slow day (entry points 60, stub 30, estimate 60, sign 30, about eight chain
  // reads at 6, the same settling). Each deadline keeps real headroom over that sum.
  pq_call_account: 75_000, // chain reads (code, balance) 12, settling earlier calls up to 42
  pq_call_prepare: 360_000, // about 280 s of Rust bounds, 80 s of headroom
  pq_call_submit: 90_000, // eth_sendUserOperation (60)
  pq_call_status: 20_000, // one receipt read (10)
  // GUARDIANS-064: status and check read the account (code + ten views) and each guardian's account
  // (code + four views), at most 36 sequential chain reads, each one round trip to the checked RPC.
  // Prepare adds the same guardian reads to the pq_call_prepare bounds (about 280 s).
  pq_guardians_status: 120_000,
  pq_guardians_check: 120_000,
  pq_guardians_prepare: 480_000,
  pq_guardians_stop_recovery_prepare: 360_000,
  // The membership mint and the account binding use the same services; the mint also proves.
  membership_pq_account: 30_000,
  membership_pq_bind_prepare: 60_000,
  membership_pq_bind_submit: 90_000,
  membership_pq_mint_prepare: 630_000, // STARK proof, then the same sponsor and bundler calls
  membership_pq_mint_submit: 90_000,
  // L0-WP36: enrollment status reads about six chain values (6 s each) and opens the member key;
  // the next call adds the node binary's ML-DSA key and proof (a one-shot process, seconds).
  node_enroll_status: 60_000,
  node_enroll_next_call: 120_000,
  membership_pq_mint_status: 20_000,
  // L0-WP29: two identity reads (the member's session) and two chain reads, each bounded in Rust.
  membership_standing: 45_000,
  // MEMBER-TOKEN-064: one automatic step; the longest is a STARK proof plus identity's relay
  // answer (OIDC_HTTP_TIMEOUT 15 s) after the same reads as the mint prepare.
  membership_auto_step: 660_000,
  // Join-8: the send half of sign_prepare + sign_send_prepared polls the same 60 s receipt budget.
  sign_send_prepared: 75_000,
  // Join-8: the activation read is bounded Rust-side by READ_BUDGET (30 s) plus one RPC (6 s).
  validator_activation_status: 45_000,
  // K4: three sequential eth_calls (BOND, REWARD, ROUNDS), each bounded by the RPC timeout.
  storage_pin_params: 25_000,
  // MINT-062 follow-up: one identity call each, bounded Rust-side at OIDC_HTTP_TIMEOUT (15 s). The
  // 12 s backstop would cut a slow registration off while it may still be recorded.
  membership_stark_register: 20_000,
  membership_stark_registration: 20_000,
  // Start can send two service requests (coinbase, then Start). Follow may clear
  // the foreground manager first, then clear the service over its socket.
  node_start: 100_000,
  node_arm_mining: NODE_TRANSITION_TIMEOUT_MS,
  node_stop: NODE_TRANSITION_TIMEOUT_MS,
  node_follow: 110_000,
  // Other supervised daemons retain their existing shutdown deadlines.
  memory_stop: 20_000,
  model_serve_stop: 20_000,
  agent_stop: 20_000,
};

/** The deadline (ms) applied to `command`; `Infinity` means never pre-empted. */
export function deadlineFor(command: string, timeoutMs: number = INVOKE_TIMEOUT_MS): number {
  if (UNBOUNDED.has(command) || !Number.isFinite(timeoutMs)) return Infinity;
  return LONG[command] ?? timeoutMs;
}

/** Thrown when a command exceeds its deadline. Distinct type so callers/telemetry can tell a timeout
 *  from a real command error. */
export class InvokeTimeout extends Error {
  constructor(
    public readonly command: string,
    public readonly ms: number,
  ) {
    super(`command "${command}" timed out after ${ms}ms`);
    this.name = "InvokeTimeout";
  }
}

// These commands take no arguments. A webview timeout cannot cancel Rust, and a
// socket timeout cannot cancel the service. Share one result and retain an unknown
// outcome for the session. Reads, explicit Stop during Arm, and vault lock still work.
const nodeMutations = new Set(["node_start", "node_stop", "node_arm_mining", "node_follow"]);
const nodeCalls = new Map<string, Promise<unknown>>();

/** Drop-in replacement for `@tauri-apps/api/core`'s `invoke`, with a hard deadline. Pass a custom
 *  `timeoutMs` for a command that is legitimately long-running (e.g. a model download drives its own
 *  progress and should not be bounded here). */
export function invoke<T>(command: string, args?: InvokeArgs, timeoutMs: number = INVOKE_TIMEOUT_MS): Promise<T> {
  const pending = nodeCalls.get(command);
  if (pending) return pending as Promise<T>;
  // Preserve call arity: forward the no-args form as `invoke(cmd)` (not `invoke(cmd, undefined)`), so
  // the underlying call is byte-identical to a direct invoke (and the contract tests still match).
  const call = args === undefined ? rawInvoke<T>(command) : rawInvoke<T>(command, args);
  // Long-running-by-design commands run unbounded (a deadline here would break a real login/download).
  const ms = deadlineFor(command, timeoutMs);
  if (!Number.isFinite(ms)) return call;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const deadline = new Promise<never>((_resolve, reject) => {
    timer = setTimeout(() => reject(new InvokeTimeout(command, ms)), ms);
  });
  const answer = Promise.race([call, deadline]).finally(() => {
    if (timer !== undefined) clearTimeout(timer);
  }) as Promise<T>;
  if (nodeMutations.has(command)) {
    nodeCalls.set(command, answer);
    void answer.then(
      () => nodeCalls.delete(command),
      (error: unknown) => { if (!nodeReplyLost(error)) nodeCalls.delete(command); },
    );
  }
  return answer;
}
