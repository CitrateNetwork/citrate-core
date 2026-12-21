// =====================================================================
// citrate-core: which money-path contracts this build's network has (L3-WP06b)
//
// The bond-grant and activate-validator cards were written for the r1007 membership grant:
// MembershipStakeVault deploys a MemberBond per member, and MemberBond.activate bonds it into the
// v1 ValidatorRegistry. A network whose address book pins none of those (the TOK1B book) has
// nothing for either card to read or start, and the cards say so instead of "could not be read".
//
// Data source (Rule 7): the generated address book this build ships, src-tauri/addresses/40204.json
// (the same file core's own reads take their addresses from). Read by contract name, never from a
// network name. Nothing here is sent anywhere.
// =====================================================================
import book from "../../../../src-tauri/addresses/40204.json";

export type AddressBook = Record<string, string | undefined>;

/** This build's book. */
export const BUILD_BOOK: AddressBook = book.addresses as AddressBook;

export const BOOK_SOURCE = "this build's address book for chain 40204";

const ADDRESS = /^0x[0-9a-fA-F]{40}$/;
const pinned = (a: string | undefined) => !!a && ADDRESS.test(a) && !/^0x0{40}$/i.test(a);

/** Whether the network has the membership grant contract the bond-grant card reads. */
export function bondGrantOnNetwork(addresses: AddressBook = BUILD_BOOK): boolean {
  return pinned(addresses.MembershipStakeVault);
}

/**
 * Whether the network has the activation this app can start: MemberBond.activate (a bond the vault
 * deploys) into the v1 ValidatorRegistry. Either one missing is no path.
 */
export function activationOnNetwork(addresses: AddressBook = BUILD_BOOK): boolean {
  return pinned(addresses.MembershipStakeVault) && pinned(addresses.ValidatorRegistry);
}

/**
 * UI-RECONCILE-066: a TOK1B network: the member token contract (MemberSBTv2) and no r1007
 * MembershipStakeVault. There the bond is the node grant (NodeGrantPool) and the producer path is
 * enrollment in ValidatorRegistryV2, and the two money cards read those.
 */
export function tok1bOnNetwork(addresses: AddressBook = BUILD_BOOK): boolean {
  return pinned(addresses.MemberSBTv2) && !pinned(addresses.MembershipStakeVault);
}
