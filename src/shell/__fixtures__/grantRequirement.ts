// Test fixtures only (never imported by app code): the membership grant requirement that a mocked
// `VALIDATOR_STAKE_REQUIREMENT()` read returns, in one place (SALT SUPPLY SCALE rule, owner
// 2026-11-30). The app never holds this number: it reads it from the contract on every grant
// status read (grant_status.rs) and compares against what it read (grantReads.ts).
//
// FIXTURE_SCALE_DIVISOR is how far below today's r1007 amount (32,000 SALT on a 1T supply) a
// fixture runs. The TOK1B genesis divides every SALT amount by 1,000, so the scale tests run both.

/** One SALT in wei. */
export const WEI_PER_SALT = 10n ** 18n;
/** The requirement on the r1007 chain today, in SALT. Fixture data, read from chain in the app. */
export const R1007_REQUIREMENT_SALT = 32_000n;
/** The requirement a fixture's mocked read returns, in wei (decimal string, the bridge's shape). */
export function requirementWei(scaleDivisor: bigint = 1n): string {
  return ((R1007_REQUIREMENT_SALT * WEI_PER_SALT) / scaleDivisor).toString();
}
/** Today's requirement as a fixture string. */
export const FIXTURE_REQUIREMENT_WEI = requirementWei();
