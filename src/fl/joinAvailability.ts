// =====================================================================
// citrate-core: whether this build can join a federated round on the active network
//
// Data source (Rule 7): the active network profile (src-tauri/network/profiles.json). A network
// whose profile carries `pqAccounts` is a PQ-account network: members hold a PQAccount, and every
// write (WorkMarket.join, withdraw, claims) is a UserOp sent from it through the bundler. This
// build has no such send path for FL writes (owner release plan 2026-12-11: sending SALT and FL
// join/withdraw from the app arrive in 0.6.1), so on a PQ-account network joining waits for the
// next update. On an EOA network (no `pqAccounts`) the wallet signs as before.
//
// PQ_FL_SEND_IN_BUILD is the one build-level fact: flip it in the release that ships the PQ send
// path, together with that path. Nothing here names a network.
// =====================================================================
import { ACTIVE_PROFILE, type NetworkProfile } from "../network/profile";

/** Whether this build can send an FL write (join, withdraw) from a member's PQAccount. 0.6.0: no. */
export const PQ_FL_SEND_IN_BUILD = false;

/** The words the FL cards use where rounds are on the network but joining is not in this build. */
export const JOIN_NEXT_UPDATE = "Joining a round from the app is available in the next update";

/** Whether this build can send an FL write (join, withdraw, a DatasetRegistry record) on
 *  `profile`'s network. */
export function flSendAvailable(profile: NetworkProfile | null = ACTIVE_PROFILE): boolean {
  return !profile?.pqAccounts || PQ_FL_SEND_IN_BUILD;
}

/** The words for opening a round where rounds are on the network but this build cannot send the
 *  open (WorkMarket.open escrows SALT from the member's account: an FL write like join). */
export const OPEN_NEXT_UPDATE = "Opening a round from the app is available in the next update";

/** Whether an owner or admin can open a round from this build on `profile`'s network (the same
 *  build fact as join: PQ_FL_SEND_IN_BUILD). */
export function flOpenAvailable(profile: NetworkProfile | null = ACTIVE_PROFILE): boolean {
  return flSendAvailable(profile);
}

/** Whether a member can join a round from this build on `profile`'s network. */
export function flJoinAvailable(profile: NetworkProfile | null = ACTIVE_PROFILE): boolean {
  return flSendAvailable(profile);
}
