// =====================================================================
// citrate-core: the member's chain standing for pure readers, slice "l0.memberChain"
// (UI-RECONCILE-066, 0.6.6)
//
// Setup cards are pure (src/setup/types.ts: `progress` does no I/O), so the TOK1B bond-grant and
// enroll cards read the last answers of the two live reads here instead of a cache of their own:
//   - grant:  `membership_node_grant_status` (NodeGrantPool.bondOf / stakeOf of the member token),
//             published by every readNodeGrant (Wallet, Node, overview, onboarding card polls);
//   - enroll: `node_enroll_status` (MemberSBTv2, ValidatorRegistryV2, the node's proposer key),
//             published by every readEnrollStatus (the node poll's enrollment tick, once a minute).
// Each answer is kept exactly as read with the time it landed (Rule 1); null = not read this
// session. In memory only: a chain read is re-read, never restored from storage (Rule 9: the one
// source stays the chain read).
// =====================================================================
import { createSlice } from "../shell/slices/createSlice";
import { registerSlice } from "../shell/slices/registry";
import type { EnrollStatus } from "../shell/nodeEnroll";
import type { NodeGrantRead } from "./nodeGrant";

export const MEMBER_CHAIN_SLICE_ID = "l0.memberChain";

export interface MemberChainState {
  /** The last node grant answer for the member account, or null when none landed yet. */
  grant: { read: NodeGrantRead; at: number } | null;
  /** The last enrollment status, or null when none landed yet. */
  enroll: { status: EnrollStatus; at: number } | null;
}

export const memberChainSlice = registerSlice({
  id: MEMBER_CHAIN_SLICE_ID,
  lane: "L0",
  slice: createSlice<MemberChainState>({ grant: null, enroll: null }),
});

/** A node grant read landed. "reading" and "no-account" carry no answer and are not kept. */
export function publishNodeGrant(read: NodeGrantRead, now: number = Date.now()): void {
  if (read.kind !== "read" && read.kind !== "failed") return;
  memberChainSlice.set({ grant: { read, at: now } });
}

/** An enrollment status landed. */
export function publishEnrollStatus(status: EnrollStatus, now: number = Date.now()): void {
  memberChainSlice.set({ enroll: { status, at: now } });
}

/** A card's view of the slice from its snapshot (CardSlices), tolerant of an absent entry. */
export function memberChainOf(slices: Readonly<Record<string, object | undefined>>): MemberChainState {
  const v = slices[MEMBER_CHAIN_SLICE_ID] as MemberChainState | undefined;
  return v ?? { grant: null, enroll: null };
}
