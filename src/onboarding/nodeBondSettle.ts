// CORE-ONBOARD-064 (R6): on a NodeGrantPool network (TOK1B) the membership checkout settles on the
// member's node bond, not on the r1007 grant.
//
// On TOK1B a paid membership ends in `NodeGrantPool.grant(tokenId, holder)`: a bond held in the
// pool for the member's MemberSBTv2 token, which the member's post-quantum account holds. The
// r1007 grant read (MembershipStakeVault + CitrateMemberSBT) has nothing to read there
// (grant_status.rs NotOnNetwork, L0-WP28a), so S3 could never settle and Settings could never see
// a held membership. This is the one TOK1B "is this membership already provisioned?" read.
//
// Data source (Rule 7): `membership_node_grant_status` (src-tauri lanes/l0/node_grant.rs, #1762):
// MemberSBTv2.memberOf(account) and NodeGrantPool.bondOf(tokenId) on the chain RPC. `account` is
// the member's post-quantum account (`pqAddr`, from pq_call_account), the token and bond holder.
//
// It settles only on a bond that holds granted SALT (active, unbonding or suspended). It does not
// set `hasGrant`: that flag drives the r1007 activation and block-production paths, and the TOK1B
// producer path (PRODUCE-EARN-064) reads the bond itself.

import { defaultNodeGrantIo, nodeGrantLine, nodeGrantNetwork, readNodeGrant, type NodeGrantIo, type NodeGrantStatus } from "../wallet/nodeGrant";

/** True when this build's network grants through NodeGrantPool (its book has no r1007 vault). */
export function settlesOnNodeBond(): boolean {
  return nodeGrantNetwork();
}

/**
 * The node bond `account` holds, or null: no account yet, no token, no bond with granted SALT, or
 * any failed read (an unreadable chain is not evidence of a bond, Rule 1). Never throws.
 */
export async function readHeldNodeBond(account: string, io?: NodeGrantIo): Promise<NodeGrantStatus | null> {
  if (!account) return null;
  try {
    const read = await readNodeGrant(io ?? (await defaultNodeGrantIo()), account);
    if (read.kind !== "read") return null;
    return nodeGrantLine(read).bonded ? read.status : null;
  } catch {
    return null;
  }
}
