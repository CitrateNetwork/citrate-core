// L8-WP17a, owner SALT SUPPLY SCALE rule (2026-11-30): the 1B supply makes every amount 1/1000 of
// today's, so the number words must never show a non-zero amount as zero.
import { describe, expect, it } from "vitest";
import { saltExact, saltFromWei, saltText } from "./format";

const SALT = 10n ** 18n;
const SCALE_1B = 1000n; // 1T today -> 1B at the 0.6.0 reroll

/** True when `shown` is `exact` cut (never rounded up) to its own number of decimals. */
function isTruncationOf(shown: string, exact: string): boolean {
  const [w, f = ""] = shown.replace(/,/g, "").split(".");
  const [ew, ef = ""] = exact.replace(/,/g, "").split(".");
  return w === ew && ef.padEnd(18, "0").startsWith(f);
}

describe("SALT number words at the 1B supply scale", () => {
  it("keeps today's two-decimal words for amounts of 0.01 SALT and up", () => {
    expect(saltFromWei(10_500_000_000_000_000_000n)).toBe("10.50");
    expect(saltFromWei(SALT / 100n)).toBe("0.01");
    expect(saltFromWei(0n)).toBe("0.00");
    expect(saltText(4210n * SALT)).toBe("4,210.00 SALT");
  });

  it("an amount under 0.01 SALT shows its first two significant digits, never 0.00", () => {
    expect(saltFromWei(4_560_000_000_000n)).toBe("0.0000045");
    expect(saltFromWei(9_000_000_000_000_000n)).toBe("0.0090");
    expect(saltText(1n)).toBe("0.000000000000000001 SALT");
    expect(saltFromWei(-4_560_000_000_000n)).toBe("-0.0000045");
  });

  it.each([
    ["a 1.50 SALT round rate", (3n * SALT) / 2n],
    ["0.01 SALT", SALT / 100n],
    ["a 0.0021 SALT fee", 2_100_000_000_000_000n],
    ["a 21,000-gas fee at 1 gwei", 21_000n * 1_000_000_000n],
  ])("%s divided by 1000 is still shown, non-zero and truncated", (_n, today) => {
    const scaled = today / SCALE_1B;
    expect(scaled).toBeGreaterThan(0n);
    const shown = saltFromWei(scaled);
    expect(shown).not.toMatch(/^-?0\.0*$/);
    expect(isTruncationOf(shown, saltExact(scaled))).toBe(true);
  });
});
