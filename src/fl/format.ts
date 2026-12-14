// citrate-core: FL number words. SALT only (no USD, no projection), exact from wei (BigInt, no
// floats), and durations said as "about 3 h 10 min". A value that was not read is never passed
// here; the caller renders <Unknown/> instead.

const WEI = 10n ** 18n;

/** Wei as SALT with `digits` decimals, truncated (never rounded up): 10500000000000000000n → "10.50".
 *  A non-zero amount never prints as zero: when `digits` would show only zeros (an amount under
 *  0.01 SALT, which the 1B supply makes common, every amount being 1/1000 of today's), the
 *  decimals run on to the first two significant digits, still truncated: 4_560_000_000_000n →
 *  "0.0000045". Pure BigInt, no floats. */
export function saltFromWei(wei: bigint, digits = 2): string {
  const neg = wei < 0n;
  const v = neg ? -wei : wei;
  const whole = v / WEI;
  const frac = v % WEI;
  let d = Math.max(0, Math.min(18, digits));
  if (whole === 0n && frac > 0n && frac / 10n ** BigInt(18 - d) === 0n) {
    const lead = 18 - frac.toString().length; // zeros after the point before the first digit
    d = Math.min(18, lead + 2);
  }
  const scale = 10n ** BigInt(18 - d);
  const f = d > 0 ? (frac / scale).toString().padStart(d, "0") : "";
  return (neg ? "-" : "") + whole.toLocaleString("en-US") + (d > 0 ? "." + f : "");
}

/** Wei as SALT with every significant decimal (never truncated): 90000000000000n → "0.00009".
 *  For screens that show exactly what is signed. At least two decimals. */
export function saltExact(wei: bigint): string {
  const neg = wei < 0n;
  const v = neg ? -wei : wei;
  const whole = v / WEI;
  let frac = (v % WEI).toString().padStart(18, "0").replace(/0+$/, "");
  if (frac.length < 2) frac = frac.padEnd(2, "0");
  return (neg ? "-" : "") + whole.toLocaleString("en-US") + "." + frac;
}

/** "10.50 SALT" */
export function saltText(wei: bigint, digits = 2): string {
  return saltFromWei(wei, digits) + " SALT";
}

/** "about 3 h 10 min", "about 40 min", "under a minute". */
export function aboutDuration(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 60) return "under a minute";
  const m = Math.round(seconds / 60);
  const h = Math.floor(m / 60);
  const rest = m % 60;
  if (h === 0) return `about ${m} min`;
  if (h >= 48) return `about ${Math.round(h / 24)} days`;
  return rest === 0 ? `about ${h} h` : `about ${h} h ${rest} min`;
}

/** "1,209,911" */
export function blockText(n: number | bigint): string {
  return n.toLocaleString("en-US");
}
