// =====================================================================
// citrate-core — TAURI ADAPTER · CORE-A1 · A1.3 + A1.4
//
// Invokes the Rust commands registered in src-tauri. Every op here calls a real
// command; a failure comes back as the command's error (Rule 1), never sim data
// dressed as live. The seam stubs that only threw `Unavailable` and that nothing
// called (chat.backend, membership.entitlement, commissary, comms) were removed
// in 0.5.4 along with their Rust commands.
// =====================================================================
import { invoke } from "./invoke";
import type {
  AppConfig,
  KeyringStatus,
  CustodyStatus,
  SlotInfo,
  AuthStatus,
  SignatureIntent,
  CeremonyView,
  Signature,
  BroadcastResult,
} from "../types";
import type {
  BridgeContract,
  ClaimResult,
  MemoryStatus,
  MemoryAssertReceipt,
  MemoryResult,
  MemoryNeighbor,
  DocsIngestReport,
  SeedFacts,
  SeedReport,
  AiProviderStatus,
  ChatConsent,
  GrantStatus,
  ActivationStatusView,
  ModelStatus,
  LocalModelOptions,
  NodeLogLine,
  OldNetworkDataView,
  NodeStatusView,
  ConnectionInfo,
  ChatRoute,
  ChatRouteStatus,
} from "../domains";
import { SignedTxExpired, authRefreshFailure } from "../types";
import { tauriImportKnowledge } from "./knowledge";

export function createTauriBridge(): Omit<BridgeContract, "mode"> {
  return {
    // ---- shell: open an external federation link (https only) in the browser ----
    shell: {
      async openExternal(url: string): Promise<void> {
        await invoke("open_external", { url });
      },
    },
    // ---- config: REAL round-trip through Rust (A1.4) ----
    config: {
      async read(): Promise<AppConfig> {
        return invoke<AppConfig>("config_read");
      },
      async write(patch: Partial<AppConfig>): Promise<AppConfig> {
        return invoke<AppConfig>("config_write", { patch });
      },
      async keyringStatus(): Promise<KeyringStatus> {
        return invoke<KeyringStatus>("config_keyring_status");
      },
    },

    // ---- custody: REAL invoke of the A2 vault commands ----
    // NOTE: there is deliberately no `get` here — no invoke command returns
    // secret bytes (ADV-8). Reading a secret is an in-process Rust API.
    custody: {
      async status(): Promise<CustodyStatus> {
        return invoke<CustodyStatus>("custody_status");
      },
      async init(passphrase: string): Promise<void> {
        await invoke("custody_init", { passphrase });
      },
      async unlock(passphrase: string): Promise<void> {
        await invoke("custody_unlock", { passphrase });
      },
      async ensureUnlocked(): Promise<CustodyStatus> {
        return invoke<CustodyStatus>("custody_ensure_unlocked");
      },
      async lock(): Promise<void> {
        await invoke("custody_lock");
        // V60 SVC-1 (review M2): a locked wallet leaves block production. The node, in the app or
        // in the background service, forgets the coinbase and follows until the wallet is used
        // again (the next node start or service handover resolves it afresh).
        await invoke("node_follow");
      },
      async listSlots(): Promise<SlotInfo[]> {
        return invoke<SlotInfo[]>("custody_list");
      },
    },

    // ---- auth: REAL OIDC loopback-PKCE (A3) ----
    // Every command returns claim-derived AuthStatus (or void) — no token ever
    // crosses this boundary (ADV-8). The refresh token lives in the A2 vault;
    // the access token stays in Rust memory.
    auth: {
      async status(): Promise<AuthStatus> {
        return invoke<AuthStatus>("auth_status");
      },
      async login(chooseBrowser = false): Promise<AuthStatus> {
        return invoke<AuthStatus>("auth_login", chooseBrowser ? { chooseBrowser: true } : undefined);
      },
      async cancelLogin(): Promise<boolean> {
        return invoke<boolean>("auth_login_cancel");
      },
      async userinfo(): Promise<AuthStatus> {
        return invoke<AuthStatus>("auth_userinfo");
      },
      async refresh(): Promise<AuthStatus> {
        try {
          return await invoke<AuthStatus>("auth_refresh");
        } catch (e) {
          // L0-WP29: auth_refresh returns a STRUCTURED error ({ kind, message }). The kind says
          // what the failure means (only "refused" is the authority declining the session); the
          // message text never decides.
          throw authRefreshFailure(e) ?? e;
        }
      },
      async logout(): Promise<void> {
        await invoke("auth_logout");
      },
      async kycStart(): Promise<void> {
        await invoke("kyc_start");
      },
    },
    // ---- signing: REAL invoke of the B1.2 SignatureCeremony ----
    // request → a decoded PENDING view (NO signature); approve → the signature
    // hex ONLY (never key/seed/entropy — I-2); reject → consumed, no signature.
    // The gated Rust signer is reachable only via sign_approve.
    signing: {
      async request(intent: SignatureIntent): Promise<CeremonyView> {
        return invoke<CeremonyView>("sign_request", { intent });
      },
      async approve(id: string, rawAck: boolean): Promise<Signature> {
        // Tauri maps snake_case Rust args from camelCase JS keys; `raw_ack`
        // arrives as `rawAck`.
        return invoke<Signature>("sign_approve", { id, rawAck });
      },
      async broadcast(id: string, rawAck: boolean): Promise<BroadcastResult> {
        // CORE-B1.4 — sign the real EIP-155 tx with the vault key + broadcast to
        // 40204, returning the real tx hash + block. Never returns key material.
        return invoke<BroadcastResult>("sign_and_broadcast", { id, rawAck });
      },
      // Join-8 — sign without sending (returns the tx hash), then send the signed tx.
      async prepare(id: string, rawAck: boolean): Promise<{ txHash: string }> {
        return invoke<{ txHash: string }>("sign_prepare", { id, rawAck });
      },
      async sendPrepared(id: string): Promise<BroadcastResult> {
        try {
          return await invoke<BroadcastResult>("sign_send_prepared", { id });
        } catch (e) {
          // sign_send_prepared returns a STRUCTURED error ({ code, message }). Only the
          // "signedTxExpired" code means nothing was sent; the message text never decides.
          if (e && typeof e === "object" && (e as { code?: unknown }).code === "signedTxExpired") {
            throw new SignedTxExpired(String((e as { message?: unknown }).message ?? "signed transaction expired"));
          }
          if (e instanceof Error) throw e;
          if (e && typeof e === "object" && "message" in e) throw new Error(String((e as { message: unknown }).message));
          throw new Error(String(e));
        }
      },
      async reject(id: string): Promise<void> {
        await invoke("sign_reject", { id });
      },
    },
    wallet: {
      // CORE — REAL balances: native liquid SALT via eth_getBalance + the real
      // claimable (ContributionAccounting) on 40204. Every field is a live read
      // (Rule 1). No self-stake: staking is through the validator bond (D-9).
      // claimableWei is null when the active book has no ContributionAccounting (not available on
      // this network): core read only the liquid balance.
      async balances(): Promise<{ liquid: number; claimable: number | null; address: string }> {
        const b = await invoke<{ liquidWei: string; claimableWei: string | null; address: string }>("wallet_balances");
        const toSalt = (wei: string) => Number(BigInt(wei)) / 1e18;
        return { liquid: toSalt(b.liquidWei), claimable: b.claimableWei == null ? null : toSalt(b.claimableWei), address: b.address };
      },
      // CORE item 4 — REAL indexed 40204 tx history from the CitrateScan `txlist`
      // endpoint (public, no-auth read via the Rust `wallet_activity` command;
      // data source: citrate-explorer /api/v1?module=account&action=txlist). Each
      // row is a real indexed tx (hash/kind/amount/ts + status/direction); a fresh
      // address / not-provisioned index honestly returns [] (never fabricated,
      // Rule 1). We surface the Activity shape the state model renders.
      async activity(): Promise<{ id: string; kind: string; amount: string; hash: string; ts: number; status: number | null; direction: string }[]> {
        const rows = await invoke<{ id: string; kind: string; amount: string; hash: string; ts: number; status: number | null; direction: string }[]>(
          "wallet_activity",
        );
        // Q-E.2 (C-5) — pass the receipt `status` (1 ok / 0 reverted / null pending)
        // and classified `direction` THROUGH the boundary. They used to be stripped
        // here, so a reverted tx rendered identically to a success; the Activity
        // table now marks a failed/pending tx from these real fields (Rule 1 — no
        // fabricated status, absent → honest "pending").
        return rows.map((r) => ({ id: r.id, kind: r.kind, amount: r.amount, hash: r.hash, ts: r.ts, status: r.status, direction: r.direction }));
      },
      // CORE (@rule8) — build a native SALT transfer as a PENDING ceremony and
      // return its decoded view. Signs NOTHING; the human approves via
      // signing.broadcast (B1.4 → real 40204 tx). `amountWei` (camelCase) maps to
      // the Rust `amount_wei` arg. Mirrors agent.claim's request→broadcast split.
      async send(to: string, amountWei: string): Promise<CeremonyView> {
        return invoke<CeremonyView>("wallet_send", { to, amountWei });
      },
      // Seamless device provisioning + first-run wallet mint (@rule8). Returns
      // ONLY the public address (never key/seed). Idempotent — the Rust command
      // short-circuits when already provisioned. This is what makes the vault
      // initialized+unlocked and a real EOA exist BEFORE linkRequest runs.
      async deviceId(): Promise<string> {
        return invoke<string>("device_id");
      },
      async ensureReady(): Promise<{ address: string; created: boolean }> {
        return invoke<{ address: string; created: boolean }>("wallet_ensure_ready");
      },
      // Bind this device's custody EOA to the Citrate identity. Signs NOTHING
      // here — the human approves the personal_sign ceremony, and only then is
      // the proof submitted to the authority.
      async linkRequest(): Promise<CeremonyView> {
        return invoke<CeremonyView>("wallet_link_request");
      },
      async linkApprove(id: string, rawAck: boolean): Promise<{ address: string; linked: boolean; canonical: boolean }> {
        return invoke<{ address: string; linked: boolean; canonical: boolean }>("wallet_link_approve", { id, rawAck });
      },
      async linkReject(id: string): Promise<void> {
        return invoke<void>("wallet_link_reject", { id });
      },
    },
    // ---- node: REAL citrate-node under the SidecarSupervisor (C1.1) ----
    // status returns the node's REAL sync state (height/peers from its local
    // JSON-RPC, state from the supervisor); start spawns the node with an
    // encrypted data dir (@rule8 keyring storage key); stop releases the
    // supervisor (no orphan). No secret ever crosses this boundary.
    node: {
      async status(): Promise<NodeStatusView> {
        return invoke("node_status");
      },
      async start() {
        await invoke("node_start");
      },
      async stop() {
        await invoke("node_stop");
      },
      // W1.3 — register the node as a validator (registerValidator{value:32k})
      // as a pending ceremony; returns the decoded view for human approval.
      async registerValidator() {
        return invoke<CeremonyView>("node_register_validator");
      },
      // Join-8 — the Activate-validator step's read (bond, membership, registry, sync, block time).
      async activationStatus(memberAddress: string, txHash?: string | null) {
        return invoke<ActivationStatusView>("validator_activation_status", { memberAddress, txHash: txHash ?? null });
      },
      async activationForget(txHash: string) {
        return invoke<boolean>("validator_activation_forget", { txHash });
      },
      async lastCrash() {
        return invoke<{ reason: string; atUnixMs: number } | null>("node_last_crash");
      },
      // #394: `pubkey` is the validator key to read (MemberBond.pubkey() for a deployed bond);
      // without it Rust reads the node's own proposer key.
      async validatorEarnings(pubkey?: string) {
        return invoke<{ totalWei: string; claimableWei: string; proposerPubkey: string }>(
          "node_validator_earnings",
          pubkey ? { pubkey } : undefined,
        );
      },
      // W1.x — arm the producer once synced (consensus-gated). The respawn mints
      // proposer.key, the validator identity the bond activation needs. Returns
      // whether it armed on this call (idempotent; false if already armed / not synced).
      async armMining() {
        return invoke<boolean>("node_arm_mining");
      },
      // Start the bundled kubo daemon (idempotent) — the node reaches it on :5001.
      async startIpfs() {
        await invoke("ipfs_start");
      },
      // Q-A.2/Q-B.2 — the REAL recent node log lines, streamed from the
      // supervised node's stdout+stderr ring (Rust `node_logs`). Live node
      // output in the packaged app; a stopped node returns [] honestly. No
      // fabricated template ever crosses this boundary (Rule 1).
      async logs() {
        return invoke<NodeLogLine[]>("node_logs");
      },
      // CORE-N3 follow-up: the node data dir's chain.<profile>.bak folders (chain_backup.rs).
      async oldNetworkData() {
        return invoke<OldNetworkDataView[]>("node_old_network_data");
      },
      async removeOldNetworkData(name: string, confirmedBytes: number) {
        return invoke<number>("node_remove_old_network_data", { name, confirmedBytes });
      },
    },
    // ---- model: the local Gemma download + verify + llama-server sidecar (BC-3) ----
    // status/download/verify drive the real BC-3.1 Rust commands (streamed +
    // resumable download, SHA-256 verify); serveStart spawns the BC-3.2
    // llama-server sidecar (fails closed unless the model is verified-Ready + the
    // binary is bundled). No secret ever crosses this boundary.
    model: {
      async status(): Promise<ModelStatus> {
        return invoke<ModelStatus>("model_status");
      },
      async download(model?: "default" | "small"): Promise<void> {
        if (model) await invoke("model_download", { model });
        else await invoke("model_download");
      },
      // Data source: the model_download_pause command (model.rs, the download's pause flag).
      async pause(): Promise<void> {
        await invoke<boolean>("model_download_pause");
      },
      // Data source: the model_local_options command (model.rs pins + statvfs on the models folder).
      async options(): Promise<LocalModelOptions> {
        return invoke<LocalModelOptions>("model_local_options");
      },
      async verify(): Promise<void> {
        await invoke("model_verify");
      },
      async serveStart(): Promise<void> {
        await invoke("model_serve_start");
      },
      // SCL-S7.5a: data source = the model_serve_stop command (serve.rs, the llama supervisor).
      async serveStop(): Promise<void> {
        await invoke("model_serve_stop");
      },
    },
    // ---- agent: the node-agent under the SidecarSupervisor (C1.2) ----
    // status returns the supervisor state + whether a bearer session exists
    // (never the token); start spawns the daemon with a per-session OsRng bearer
    // handed via a 0600 file; stop releases the supervisor + wipes the bearer.
    // Signature requests route through the ceremony (origin "agent:node-agent");
    // the node-agent holds no keys. No secret ever crosses this boundary.
    agent: {
      async status(): Promise<{ state: string; authed: boolean }> {
        return invoke("agent_status");
      },
      async start() {
        await invoke("agent_start");
      },
      async stop() {
        await invoke("agent_stop");
      },
      // CORE-C2 — the REAL claimable via ContributionAccounting.claimable(addr)
      // eth_call on 40204. Returns the single real claimable (wei) + its data
      // source; NO fabricated per-source breakdown (Rule 1). Requires the vault
      // unlocked (to read the wallet's public address; the key is never touched).
      async earnings(): Promise<{ claimableWei: string; walletAddress: string; contract: string } | null> {
        return invoke("agent_earnings");
      },
      // CORE-C2-F-1 (@rule8) — the REAL claim. Read the on-chain claimable; if 0,
      // return an honest "nothing to claim" (no ceremony, no tx). Otherwise invoke
      // `user_claim`, which bridges the real claimRewards() intent into a PENDING
      // ceremony (returned here). The human then approves it via signing.broadcast
      // (B1.4 → a real 40204 tx). No local balance mutation, no faked hash (Rule 1).
      //
      // C1-V review (#348): the pre-check reads the SAME source `user_claim` will claim from. For a
      // validator (the member's bond is a registry staker) that is ValidatorRegistry.rewardsOf(pubkey)
      // .claimableNow via node_validator_earnings; only a non-validator is checked against
      // ContributionAccounting. Checking ContributionAccounting for a validator told a member with
      // claimable validator rewards that there was nothing to claim.
      // #394: the bond claims for MemberBond.pubkey(), so the pre-check reads that key.
      async claim(opts?: { validator: boolean; pubkey?: string | null }): Promise<ClaimResult> {
        const claimableWei = opts?.validator
          ? (await invoke<{ totalWei: string; claimableWei: string; proposerPubkey: string }>("node_validator_earnings", opts.pubkey ? { pubkey: opts.pubkey } : undefined)).claimableWei
          : (await invoke<{ claimableWei: string; walletAddress: string; contract: string } | null>("agent_earnings"))?.claimableWei;
        // No claim contract in the active book: nothing to claim from on this network.
        if (claimableWei == null) throw new Error("Claiming is available in the next update.");
        if (BigInt(claimableWei) === 0n) {
          return { kind: "nothing", claimableWei };
        }
        const view = await invoke<CeremonyView>("user_claim");
        return { kind: "ceremony", view };
      },
    },
    // ---- memory: REAL mcp_serve daemon over its Unix socket (C3) ----
    memory: {
      async status() {
        return invoke<MemoryStatus>("memory_status");
      },
      async start() {
        await invoke("memory_start");
      },
      async stop() {
        await invoke("memory_stop");
      },
      // Durable personal-tenant write; the HIC-1 card in the chat gates the call.
      async assert(fact: string) {
        return invoke<MemoryAssertReceipt>("memory_assert", { fact });
      },
      async recall(tenant: string, budget?: number) {
        return invoke<MemoryResult>("memory_recall", { tenant, budget });
      },
      async search(tenant: string, query: string, budget?: number, opts?: { passages?: boolean }) {
        return invoke<MemoryResult>(
          "memory_search",
          opts?.passages ? { tenant, query, budget, passages: true } : { tenant, query, budget },
        );
      },
      async neighbors(tenant: string, idPrefix: string, budget?: number) {
        return invoke<MemoryNeighbor[]>("memory_neighbors", { tenant, idPrefix, budget });
      },
      async constellation(budget?: number) {
        return invoke<MemoryResult[]>("memory_constellation", { budget });
      },
      // W3.2 — idempotent first-run docs preload (gated in Rust).
      async ingestDocs() {
        return invoke<DocsIngestReport>("memory_ingest_docs");
      },
      // Seed the constellation tenants with real network/node/stake facts (gated + idempotent in Rust).
      async seedContext(facts: SeedFacts) {
        return invoke<SeedReport>("memory_seed_context", { facts });
      },
      // HUP-S3.1 — first-run knowledge-corpus import (verified + idempotent in Rust).
      importKnowledge(onProgress) {
        return tauriImportKnowledge(onProgress);
      },
    },
    // ---- chat: REAL OpenAI-compatible inference, key sealed in Rust (AI1) ----
    // @rule8: setProvider seals {baseURL,model,apiKey} in the OS keyring;
    // providerStatus returns metadata ONLY (never the key); infer reads the STORED
    // baseURL for the given id and POSTs /v1/chat/completions from Rust — the
    // webview picks WHICH provider, never the URL (exfil-binding). The demo/real
    // selection is done in the store, not here.
    chat: {
      async setProvider(providerId: string, baseURL: string, model: string, apiKey: string): Promise<void> {
        // camelCase JS keys map to the Rust snake_case args (base_url/api_key).
        await invoke("ai_set_provider", { providerId, baseUrl: baseURL, model, apiKey });
      },
      async providerStatus(): Promise<AiProviderStatus[]> {
        return invoke<AiProviderStatus[]>("ai_provider_status");
      },
      async clearProvider(providerId: string): Promise<void> {
        await invoke("ai_clear_provider", { providerId });
      },
      async infer(providerId: string, messagesJson: string, contextJson: string, consentId: string): Promise<string> {
        return invoke<string>("ai_chat", { providerId, messagesJson, contextJson, consentId });
      },
      // K2 — core mints the one-time consent for one held message (the remote send needs it).
      async consentPrepare(providerId: string, message: string): Promise<ChatConsent> {
        return invoke<ChatConsent>("chat_consent_prepare", { providerId, message });
      },
      // K2 — drop the consent of a held message the member did not send (core's in-memory book).
      async consentDrop(consentId: string): Promise<void> {
        await invoke("chat_consent_drop", { consentId });
      },
      // W3.3 — one agentic turn (tools attached; returns the assistant message
      // JSON with any tool_calls). The webview runs the loop; Rust holds the key.
      async inferTools(
        providerId: string,
        messagesJson: string,
        toolsJson: string,
        contextJson: string,
        consentId: string,
      ): Promise<string> {
        return invoke<string>("ai_chat_tools", { providerId, messagesJson, toolsJson, contextJson, consentId });
      },
      // BC-3.2 — REAL LOCAL inference. The webview supplies ONLY messages +
      // context; Rust derives the loopback endpoint from the serve manager's
      // port (the webview can never supply a URL/host — exfil-binding).
      async inferLocal(messagesJson: string, contextJson: string): Promise<string> {
        return invoke<string>("ai_chat_local", { messagesJson, contextJson });
      },
      async inferLocalTools(messagesJson: string, toolsJson: string, contextJson: string): Promise<string> {
        return invoke<string>("ai_chat_local_tools", { messagesJson, toolsJson, contextJson });
      },
      // BC-3.2 — the honest inference-routing state, computed in Rust from the
      // real model status + serve health + the gateway-key presence.
      async inferenceState(gatewayConfigured: boolean): Promise<string> {
        return invoke<string>("model_inference_state", { gatewayConfigured });
      },
      // K2 — the member's chat route, stored in Rust (chat_route.rs).
      async route(): Promise<ChatRouteStatus> {
        return invoke<ChatRouteStatus>("chat_route_get");
      },
      async setRoute(route: ChatRoute): Promise<ChatRouteStatus> {
        return invoke<ChatRouteStatus>("chat_route_set", { route });
      },
    },
    membership: {
      // CORE-D3.C — open the REAL core-membership checkout popup. Resolves once
      // the popup is opened; the money + grant are server-side. The store then
      // polls auth.userinfo() until the entitlement lands (no fabricated settle).
      async checkout(loginHint?: string): Promise<void> {
        await invoke("membership_checkout", { loginHint });
      },
      // C1-P — the live price, read in Rust from core-membership (rejects with no number on error).
      async price() {
        return invoke<import("../../data/membership").MembershipPrice>("membership_price");
      },
      // The grant signer's readiness from core-membership's public /api/health, read in Rust.
      async signerHealth() {
        return invoke<import("../domains").MembershipSignerHealth>("membership_signer_health");
      },
      // Enterprise · Contact us — POST a qualified lead server-side (reqwest→core-membership). Rejects
      // with the backend's honest message on a 400/503 (Rule 1); never a fabricated "received".
      async enterpriseLead(lead): Promise<void> {
        await invoke("membership_enterprise_lead", { lead });
      },
      // BC-1.3 (@rule8) — read the member's REAL on-chain grant status from 40204
      // (MembershipStakeVault.attributedStake/attributedShares + CitrateMemberSBT
      // .balanceOf). A PURE READ; signs nothing. S5 settles the grant leg ONLY from
      // this real read (never a fabricated settlement — Rule 1).
      async grantStatus(memberAddress: string): Promise<GrantStatus> {
        return invoke<GrantStatus>("membership_grant_status", { memberAddress });
      },
      // BC-5.3 — read the AUTHORITATIVE wholly-on-chain SBT emblem (isSubBound ->
      // tokenIdForSub(keccak256(sub)) -> tokenURI on CitrateMemberSBT/40204),
      // returning the decoded `data:image/svg+xml;base64,...` image data-URI, or
      // null honestly when the member has no SBT (Rule 1 — no fabricated art). A
      // PURE READ; signs nothing.
      async sbtArt(sub: string): Promise<string | null> {
        return invoke<string | null>("sbt_token_uri", { sub });
      },
    },

    // ---- connections: REAL W4 MCP OAuth (loopback-PKCE) ----
    // start runs the flow in the system browser + seals the token in the vault;
    // status/disconnect read/forget it. NO command returns a token (I-2).
    connections: {
      async status(): Promise<ConnectionInfo[]> {
        return invoke<ConnectionInfo[]>("connection_status");
      },
      async start(service: string): Promise<ConnectionInfo> {
        return invoke<ConnectionInfo>("connection_start", { service });
      },
      async disconnect(service: string): Promise<void> {
        await invoke("connection_disconnect", { service });
      },
    },
  };
}
