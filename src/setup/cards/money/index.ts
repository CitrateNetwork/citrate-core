// =====================================================================
// citrate-core: L3's money-path setup cards (L3-WP06, owner sign-off 2026-11-29, sprint V60-FB).
// Importing this module registers them. Read-only status plus links to the existing guarded flows;
// no new payment or signing path (money.test.ts scans these files for one).
// =====================================================================
import { registerSetupCard } from "../../registry";
import { bondGrantCard, membershipCard, verifyIdentityCard } from "./account";
import { activateValidatorCard } from "./validator";

export { activateValidatorCard, bondGrantCard, membershipCard, verifyIdentityCard };

export const L3_MONEY_CARDS = [verifyIdentityCard, membershipCard, bondGrantCard, activateValidatorCard];

for (const def of L3_MONEY_CARDS) registerSetupCard(def);
