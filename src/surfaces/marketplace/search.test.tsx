// created: 2026-11-29 | branch: feat/v60-l6-wp09-registry-search
// author: Larry Klosowski (L6 lane, L6-WP09)
// status: active
import { describe, expect, it } from "vitest";
import { badgeText } from "./trustBadge";
import type { TrustBadge } from "../../bridge/lanes/l6";

describe("L6-WP09 trust badges", () => {
  it("badge_text_for_each_trust_level", () => {
    const all: TrustBadge[] = ["verified_brand", "curated", "registry_unreviewed", "member_added"];
    const texts = all.map(badgeText);
    expect(new Set(texts).size).toBe(all.length);
    expect(badgeText("registry_unreviewed")).toBe("Unreviewed · official MCP Registry");
    expect(texts.filter((t) => /verified/i.test(t))).toEqual([badgeText("verified_brand")]);
    for (const t of texts) {
      expect(t).not.toMatch(/—|–/);
      expect(t.trim()).toBe(t);
    }
  });
});
