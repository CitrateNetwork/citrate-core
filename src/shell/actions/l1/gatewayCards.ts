// L1-WP26a: the member's approval card for a gateway connector tool call.
//
// Core opens the card (src-tauri/src/lanes/l1/acp_permission.rs `decide_tool`) when an agent, over
// ACP or in the built-in chat, calls a connector tool that writes, or a read the member's HIC
// policy asks about. Core decoded the call: the card's rows are core's (connector, tool, kind,
// where it is sent, each argument), never the agent's description. When core could not decode
// the arguments the card shows them raw, says so, and allowing takes a second, explicit
// acknowledgement that core checks again (`rawAck`).
//
// Data source (Rule 7): `bridge.acp.permissionCards` (core's open card list) and the
// `hic://approval-requested` event. An ACP permission card (no `detail`) is the chat's own
// (src/agent/acpProvider.ts) and is left alone here.
import type { ApprovalCardOpen } from "../../../bridge/lanes/l1";
import type { CerSpec } from "../../state";

export interface GatewayCardDeps {
  cards: () => Promise<ApprovalCardOpen[]>;
  decide: (cardId: string, allow: boolean, rawAck?: boolean) => Promise<void>;
  /** The member's decision on one ceremony card: "approved" or anything else. */
  ask: (spec: CerSpec) => Promise<string>;
  notify: (line: string) => void;
}

export const RAW_TITLE = "Cannot decode this call: raw data shown";
export const RAW_ACK_TITLE = "Acknowledge raw data";
export const FIRST_READ_TITLE = "Let this agent read from a connector";
/** The label of the row core adds to a first-read card (connector_tools.rs `gated`). */
export const FIRST_READ_ROW = "Asks";

/** The card the member reads for one gateway tool call. */
export function gatewayCardSpec(c: ApprovalCardOpen): CerSpec {
  const d = c.detail;
  const raw = d?.requiresRawAck === true;
  const rows = (d?.rows ?? []).map(([k, v]) => ({ k, v }));
  // Core adds an "Asks" row only to a first-read card. An argument can never carry that label:
  // core labels every argument row "Argument: <name>".
  const firstRead = rows.some((r) => r.k === FIRST_READ_ROW);
  if (raw) rows.push({ k: "Arguments (raw, not decoded)", v: d?.raw ?? "" });
  rows.push({ k: "Allows", v: firstRead ? "this read, and this agent's later reads from this connector in this session" : "this one call only" });
  return {
    origin: "agent gateway",
    requester: c.sessionId,
    title: raw ? RAW_TITLE : firstRead ? FIRST_READ_TITLE : "Approve a connector action",
    chainless: true,
    rows: [],
    cost: "none, no chain transaction",
    sponsor: "explicit decision required",
    sponsorColor: "var(--tx-3)",
    card: { kind: "fields", tool: "connector", summary: c.summary, rows },
    hic: { reason: raw ? "Core could not decode this call's arguments. Read the raw data before you decide." : firstRead ? "An agent's first read from a connector asks you once per session" : "Every connector write asks you first" },
  } as CerSpec;
}

/** The second, explicit step for a call whose arguments core could not decode. */
export function rawAckSpec(c: ApprovalCardOpen): CerSpec {
  return {
    origin: "agent gateway",
    requester: c.sessionId,
    title: RAW_ACK_TITLE,
    chainless: true,
    rows: [],
    cost: "none, no chain transaction",
    sponsor: "explicit decision required",
    sponsorColor: "var(--tx-3)",
    card: {
      kind: "fields",
      tool: "connector",
      summary: "I understand this call's arguments are raw data that Core could not decode",
      rows: [
        { k: "Request", v: c.summary },
        { k: "Approving means", v: "you read the raw arguments and allow this one call as it is" },
      ],
    },
    hic: { reason: "Core cannot show what these arguments do" },
  } as CerSpec;
}

/** Ask the member about one card and send the answer to core. Never allows without a click. */
export async function decideGatewayCard(c: ApprovalCardOpen, deps: GatewayCardDeps): Promise<void> {
  const raw = c.detail?.requiresRawAck === true;
  let allow = false;
  try {
    allow = (await deps.ask(gatewayCardSpec(c))) === "approved";
    if (allow && raw) allow = (await deps.ask(rawAckSpec(c))) === "approved";
  } catch {
    allow = false;
  }
  try {
    await deps.decide(c.cardId, allow, allow && raw ? true : undefined);
  } catch (e) {
    // Expired or decided meanwhile: core already answered the agent, and never with an allow.
    deps.notify(`The approval was not recorded: ${e instanceof Error ? e.message : String(e)}`);
  }
}

/**
 * Show every open gateway card once. Cards are shown one after another (the ceremony queue), each
 * decided by its own click. Returns the function to call when core says a card opened.
 */
export function gatewayCardWatcher(deps: GatewayCardDeps): () => Promise<void> {
  const shown = new Set<string>();
  return async () => {
    let open: ApprovalCardOpen[];
    try {
      open = await deps.cards();
    } catch {
      return;
    }
    for (const c of open) {
      if (!c.detail || shown.has(c.cardId)) continue;
      shown.add(c.cardId);
      void decideGatewayCard(c, deps);
    }
  };
}
