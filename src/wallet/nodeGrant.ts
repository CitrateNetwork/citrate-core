// =====================================================================
// citrate-core: L0-WP28a, the node grant on a NodeGrantPool network (TOK1B)
//
// On TOK1B the node grant is a bond inside NodeGrantPool, keyed by the member's MemberSBTv2 token
// id. The granted SALT stays in the pool: it is bonded, never part of the spendable balance. The
// r1007 grant rows (MembershipStakeVault, MemberBond) have nothing to read on such a network.
//
// Data source (Rule 7): membership_node_grant_status (src-tauri/src/lanes/l0/node_grant.rs):
// MemberSBTv2.memberOf(account), NodeGrantPool.bondRequirement(), NodeGrantPool.bondOf(tokenId)
// and (UI-RECONCILE-066) NodeGrantPool.stakeOf(tokenId), the staked figure on TOK1B,
// on the chain RPC. The membership contract is the active network profile's; the pool is found
// through the chain's own wiring (token, validator registry, pool). `account` is the member account
// (pq_call_account), not the wallet key.
//
// This read is display only. It is deliberately not folded into `hasGrant` / `bondedStake`, which
// the block-production paths consult: nothing here can arm a producer. On a NodeGrantPool network
// the Wallet's and the overview's "Staked" show `tok1bStakedSalt` of this read instead of the r1007
// ValidatorRegistry.stakeOf (which has no contract to read there).
// =====================================================================
import book from "../../src-tauri/addresses/40204.json";
import { saltText } from "./pqCall";
import { UNKNOWN_GLYPH } from "../fl/primitives";
import { publishNodeGrant } from "./memberChain";

/** Mirrors Rust `NodeGrantStatus`. */
export interface NodeGrantStatus {
  available: boolean;
  reason: string | null;
  pool: string | null;
  tokenId: string | null;
  memberStatus: number;
  bondStatus: "none" | "active" | "unbonding" | "exited" | "suspended";
  grantedWei: string;
  ownStakeWei: string;
  unbondAt: number;
  bondOwner: string | null;
  bondRequirementWei: string;
  /** NodeGrantPool.stakeOf(tokenId) in wei (UI-RECONCILE-066); null/absent when not read. */
  stakeWei?: string | null;
}

export interface NodeGrantIo {
  mode: "sim" | "tauri";
  invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T>;
}

export async function defaultNodeGrantIo(): Promise<NodeGrantIo> {
  const { BRIDGE_MODE } = await import("../bridge/mode");
  const { invoke } = await import("../bridge/tauri/invoke");
  return { mode: BRIDGE_MODE, invoke: (cmd, args) => invoke(cmd, args) };
}

/**
 * True when the active network's grant is not the r1007 treasury grant (its book has no
 * MembershipStakeVault): the Wallet and Node pages then show the node grant rows instead of the
 * r1007 ones. Read from the bundled book, never from a network name.
 */
export function nodeGrantNetwork(b: { addresses: Record<string, string | undefined> } = book as never): boolean {
  return !b.addresses.MembershipStakeVault;
}

/** What the page knows about the node grant right now. */
export type NodeGrantRead =
  | { kind: "no-account" }
  | { kind: "reading" }
  | { kind: "failed"; message: string }
  | { kind: "read"; status: NodeGrantStatus };

export const DESKTOP_ONLY = "The node grant is read in the desktop app.";

/** Read the node grant of `account`. Never throws: a failure is a `failed` read with its reason. */
export async function readNodeGrant(io: NodeGrantIo, account: string): Promise<NodeGrantRead> {
  if (!account) return { kind: "no-account" };
  if (io.mode !== "tauri") return { kind: "failed", message: DESKTOP_ONLY };
  let read: NodeGrantRead;
  try {
    const status = await io.invoke<NodeGrantStatus>("membership_node_grant_status", { account });
    read = { kind: "read", status };
  } catch (e) {
    read = { kind: "failed", message: e instanceof Error ? e.message : String(e) };
  }
  // UI-RECONCILE-066: the setup cards read the last answer (slice l0.memberChain).
  publishNodeGrant(read);
  return read;
}

/**
 * UI-RECONCILE-066: the TOK1B staked figure in whole SALT, NodeGrantPool.stakeOf(tokenId) (granted
 * plus self stake of an active bond). Null whenever it was not read: unknown is not zero.
 */
export function tok1bStakedSalt(read: NodeGrantRead): number | null {
  if (read.kind !== "read" || !read.status.available) return null;
  const w = read.status.stakeWei;
  if (typeof w !== "string" || !/^\d+$/.test(w)) return null;
  return Number(BigInt(w)) / 1e18;
}

/** The one row both pages show: the value on the right and the sentence under it. */
export interface NodeGrantLine {
  /** Right-hand value of the "Node grant" row. */
  value: string;
  /** The sentence under the rows. */
  note: string;
  /** True only for a bond that holds granted SALT (active, unbonding or suspended). */
  bonded: boolean;
}

const NOT_READ = UNKNOWN_GLYPH + " · not read";
const POOL = "the node grant pool";

function utcDate(unixSecs: number): string {
  return new Date(unixSecs * 1000).toISOString().slice(0, 16).replace("T", " ") + " UTC";
}

/** Pure: the row for a read. An unknown grant is never shown as "no grant". */
export function nodeGrantLine(read: NodeGrantRead): NodeGrantLine {
  if (read.kind === "no-account") {
    return {
      value: UNKNOWN_GLYPH,
      note: "No member account on this device yet. A node grant is a bond held for a minted membership.",
      bonded: false,
    };
  }
  if (read.kind === "reading") return { value: "reading", note: "Reading the node grant pool.", bonded: false };
  if (read.kind === "failed") return { value: NOT_READ, note: read.message, bonded: false };
  const g = read.status;
  if (!g.available) return { value: NOT_READ, note: g.reason ?? "The node grant could not be read on this network.", bonded: false };
  const size = saltText(g.bondRequirementWei);
  if (g.tokenId === null) {
    return {
      value: "No node grant",
      note: `This account has no membership token. A node grant is a bond of ${size} SALT held in ${POOL} for a minted membership.`,
      bonded: false,
    };
  }
  const granted = saltText(g.grantedWei);
  const own = /^\d+$/.test(g.ownStakeWei) && BigInt(g.ownStakeWei) > 0n ? ` Your own stake in the bond: ${saltText(g.ownStakeWei)} SALT.` : "";
  const held = `Held in ${POOL} as your node bond. It is not part of your spendable balance and cannot be sent.`;
  switch (g.bondStatus) {
    case "none":
      return {
        value: "No node grant",
        note: `A node grant is a bond of ${size} SALT held in ${POOL} for a membership. Membership #${g.tokenId} has none.`,
        bonded: false,
      };
    case "active":
      return { value: `${granted} SALT bonded`, note: held + own, bonded: true };
    case "unbonding":
      return {
        value: `${granted} SALT bonded · unbonding`,
        note: `${held} Unbonding${g.unbondAt > 0 ? ` until ${utcDate(g.unbondAt)}` : ""}.${own}`,
        bonded: true,
      };
    case "suspended":
      return { value: `${granted} SALT bonded · suspended`, note: `${held} The bond is suspended.${own}`, bonded: true };
    case "exited":
      return { value: "No active bond · exited", note: `Membership #${g.tokenId}'s node bond has exited ${POOL}.`, bonded: false };
    default:
      return { value: NOT_READ, note: "The node grant pool reported a bond state this version does not know.", bonded: false };
  }
}
