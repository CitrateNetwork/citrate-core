import { describe, expect, it } from "vitest";
import { compactInvite, nativeInvite, isInviteLink } from "./inviteLink";

const group = "a3".repeat(32);
const token = "A".repeat(43);
const key = "02" + "cd".repeat(32);
const hash = "ef".repeat(32);
const base = `citrate://invite?g=${group}&t=${token}&k=${key}&e=1900000000`;

describe("UI-04 · compact invitations", () => {
  for (const labels of ["", "&n=41", "&by=5465", "&n=5465616d20f09f8d8b&by=416c696365"]) {
    it("preserves every byte with optional labels " + labels, () => {
      const original = base + labels + "&x=" + hash;
      const short = compactInvite(original);
      expect(short.length).toBeLessThan(original.length);
      expect(isInviteLink(short)).toBe(true);
      expect(nativeInvite(short)).toBe(original);
    });
  }

  it("keeps legacy and extended links intact", () => {
    for (const link of [base, base + "&x=" + hash + "&extension=1", base + "&n=1&x=" + hash]) {
      expect(compactInvite(link)).toBe(link);
      expect(nativeInvite(link)).toBe(link);
    }
  });

  it("rejects missing digests, truncation, ambiguous extra data and malformed encodings without exposing the token", () => {
    const full = base + "&x=" + hash;
    const short = compactInvite(full);
    for (const bad of [short.slice(0, -1), short.split(".").slice(0, -1).join("."), short + "&x=0", short + ".extra",
      short.replace(token, "a"), short.replace("c=", "c=."), short + "%", short + "x".repeat(2100)]) {
      expect(() => nativeInvite(bad)).toThrow(/^That invite is incomplete\. Ask for a fresh link\.$/);
    }
  });
});
