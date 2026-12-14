// The round-ledger truth used by the V11 "Group rounds not live yet" rule (UI truth contract §1, §4),
// moved from the deleted Train surface (0.6.0 L3-WP12) unchanged.
//
// Data source (Rule 7): the address book passed in (the shipped `src-tauri/addresses/40204.json`);
// no chain read. Group rounds need BOTH round ledgers pinned AND settlement able to record a round.

const ZERO_ADDRESS = /^0x0{40}$/i;
const isDeployed = (a: string | undefined): boolean => !!a && /^0x[0-9a-fA-F]{40}$/.test(a) && !ZERO_ADDRESS.test(a);

const ROUND_LEDGER_NAMES = ["PatronageLedger", "FederatedRoundLedger"] as const;

/** The round ledgers the bundled address book does not pin (empty when it pins both). */
export function missingRoundLedgers(addresses: Record<string, string | undefined>): string[] {
  return ROUND_LEDGER_NAMES.filter((n) => !isDeployed(addresses[n]));
}

/**
 * Whether a group round can be recorded on 40204. PatronageLedger.commitRound and
 * recordContribution are SETTLER_ROLE-only, and on r1007 no account holds SETTLER_ROLE, COOP_ROLE
 * or LEDGER_YEAR_KEEPER_ROLE (the governance timelock is only DEFAULT_ADMIN). The grant is a
 * governance batch through the 48 h timelock (0.6.0 planset 06 §1). Until a release ships with that
 * grant made and the truth contract's sign-off, rounds can't run, so this stays false.
 */
export const ROUND_SETTLEMENT_WIRED = false;

/** Group rounds are live only when BOTH round contracts are in the bundled address book AND
 *  settlement can record a round on them (ROUND_SETTLEMENT_WIRED). */
export function groupRoundsLive(addresses: Record<string, string | undefined>): boolean {
  return ROUND_SETTLEMENT_WIRED && missingRoundLedgers(addresses).length === 0;
}
