// =====================================================================
// citrate-core: the node bond stake for the agent (HERMES-TOOLS-066, Core 0.6.6)
//
// On a NodeGrantPool network (TOK1B) the agent's one staked figure is the node bond stake,
// NodeGrantPool.stakeOf(tokenId). Data source: the node grant read (membership_node_grant_status,
// src/wallet/nodeGrant.ts), the same read the Wallet shows since UI-RECONCILE-066. The r1007
// ValidatorRegistry has no contract there and is never read for it.
//
// Kept here, not on the Store, so the Store's public surface (the SEAM-STORE fixture) is unchanged.
// The figure is held for the account it was read for: another account reads as unread, never as
// someone else's stake. A failed read, or no member account, is unread (null), never zero.
// =====================================================================

import { defaultNodeGrantIo, nodeGrantNetwork, readNodeGrant, tok1bStakedSalt, type NodeGrantIo } from "./nodeGrant";

let last: { account: string; salt: number | null } | null = null;

/** Read NodeGrantPool.stakeOf for `account` on a NodeGrantPool network. Never throws. */
export async function readNodeBondStake(account: string, io?: NodeGrantIo): Promise<void> {
  if (!nodeGrantNetwork()) return;
  if (!account) {
    last = null;
    return;
  }
  try {
    last = { account, salt: tok1bStakedSalt(await readNodeGrant(io ?? (await defaultNodeGrantIo()), account)) };
  } catch {
    last = { account, salt: null };
  }
}

/** The last node bond stake read for `account`, in SALT; null = not read (or another account's). */
export function nodeBondStakeSalt(account: string): number | null {
  return last && account && last.account === account ? last.salt : null;
}
