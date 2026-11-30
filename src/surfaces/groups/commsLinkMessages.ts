// L4-WP08c: the group identity link as a group control message (`\u0001clink1:` + the frozen
// `CommsLinkPayload`, L4 section 3.1), and the order a thread ingests control messages in: every
// link first, then the social bindings, so a binding sent from a linked group identity finds its
// link (social.rs resolves the sender through it, WP08b).
//
// Data source (Rule 7): group messages from the relay, whose `sender` the comms daemon
// authenticated inside MLS. Nothing is trusted here: Rust (comms_link_ingest, social ingest)
// verifies every payload against that sender and stores only what verifies.
import { SOCIAL_BINDING_MSG_PREFIX } from "../../bridge/domains";
import type { CommsLinkPayload } from "../../bridge/lanes/l4";
import { COMMS_LINK_MSG_PREFIX, COMMS_UNLINK_MSG_PREFIX } from "../groupControlMessages";

const KEYS = ["wallet", "comms", "chainId", "nonce", "issuedAtMs", "signature"] as const;

const frozen = (p: CommsLinkPayload) =>
  JSON.stringify({ wallet: p.wallet, comms: p.comms, chainId: p.chainId, nonce: p.nonce, issuedAtMs: p.issuedAtMs, signature: p.signature });

/** The control message carrying this member's link. */
export function commsLinkMessage(p: CommsLinkPayload): string {
  return COMMS_LINK_MSG_PREFIX + frozen(p);
}

/** The control message carrying this member's signed unlink (L4-WP08d). */
export function commsUnlinkMessage(p: CommsLinkPayload): string {
  return COMMS_UNLINK_MSG_PREFIX + frozen(p);
}

/** The payload of a `clink1` message in exactly the frozen shape, or null. */
export function parseCommsLinkMessage(body: string): CommsLinkPayload | null {
  return parseWith(COMMS_LINK_MSG_PREFIX, body);
}

/** The payload of a `cunlink1` message in exactly the frozen shape, or null. */
export function parseCommsUnlinkMessage(body: string): CommsLinkPayload | null {
  return parseWith(COMMS_UNLINK_MSG_PREFIX, body);
}

function parseWith(prefix: string, body: string): CommsLinkPayload | null {
  if (!body.startsWith(prefix)) return null;
  let v: unknown;
  try {
    v = JSON.parse(body.slice(prefix.length));
  } catch {
    return null;
  }
  if (!v || typeof v !== "object" || Array.isArray(v)) return null;
  const o = v as Record<string, unknown>;
  if (Object.keys(o).length !== KEYS.length || !KEYS.every((k) => k in o)) return null;
  const str = (x: unknown) => typeof x === "string" && x.length > 0 && x.length <= 200;
  const int = (x: unknown) => typeof x === "number" && Number.isSafeInteger(x) && x >= 0;
  if (!str(o.wallet) || !str(o.comms) || !str(o.nonce) || !str(o.signature) || !int(o.chainId) || !int(o.issuedAtMs)) return null;
  return o as unknown as CommsLinkPayload;
}

export interface ControlIngest {
  ingestLink(sender: string, payload: CommsLinkPayload): Promise<boolean>;
  /** L4-WP08d: a signed unlink; ingested after every link, before any binding. */
  ingestUnlink?(sender: string, payload: CommsLinkPayload): Promise<boolean>;
  ingestBinding(sender: string, payload: unknown): Promise<unknown>;
}

/** Ingest a thread's control messages: every link, then every unlink, then the bindings (each step
 *  settled, accepted or not, before the next).
 *  A malformed message or a refused payload is skipped; it never stops the rest. */
export async function ingestControlMessages(messages: ReadonlyArray<{ sender: string; body: string }>, deps: ControlIngest): Promise<void> {
  const links: Promise<unknown>[] = [];
  for (const m of messages) {
    const p = parseCommsLinkMessage(m.body);
    if (p) links.push(deps.ingestLink(m.sender, p).catch(() => false));
  }
  await Promise.allSettled(links);
  const unlinks: Promise<unknown>[] = [];
  for (const m of messages) {
    const p = parseCommsUnlinkMessage(m.body);
    if (p && deps.ingestUnlink) unlinks.push(deps.ingestUnlink(m.sender, p).catch(() => false));
  }
  await Promise.allSettled(unlinks);
  const bindings: Promise<unknown>[] = [];
  for (const m of messages) {
    if (!m.body.startsWith(SOCIAL_BINDING_MSG_PREFIX)) continue;
    let payload: unknown;
    try {
      payload = JSON.parse(m.body.slice(SOCIAL_BINDING_MSG_PREFIX.length));
    } catch {
      continue; // a malformed control message is ignored
    }
    bindings.push(deps.ingestBinding(m.sender, payload).catch(() => undefined));
  }
  await Promise.allSettled(bindings);
}
