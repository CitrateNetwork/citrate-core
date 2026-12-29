// D-12 — the UI and Hermes share a reversible representation. The native
// group_invite_preview command validates the expanded link in both flows.
import { MAX_INVITE_LINK } from "../bridge/inviteEncoding";
export { MAX_INVITE_LINK, compactInvite, nativeInvite } from "../bridge/inviteEncoding";

/** Whether `raw` is an invite link (by its scheme; the rest is checked in Rust). */
export function isInviteLink(raw: string): boolean {
  const s = (raw || "").trim();
  return s.length > 0 && s.length <= MAX_INVITE_LINK && /^citrate:\/\/invite\?/i.test(s);
}

/** "expires 9 Nov 2026" for a unix-seconds expiry. */
export function expiryText(expiresAt: number): string {
  return "expires " + new Date(expiresAt * 1000).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
}

/** A short rendering of an address: 0x1234…abcd. */
export function shortAddress(a: string): string {
  return a.length > 12 ? `${a.slice(0, 6)}…${a.slice(-4)}` : a || "—";
}
