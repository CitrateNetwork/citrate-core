// L7-WP08 part d (lanes/L7_NETWORKING.md section 4, L7-WP08 and L7-WP12 RED tests): the link
// security badge says how a link is protected in words, never by colour alone, and its copy is
// exactly one fixed phrase per `LinkSecurity` value. Only `pq-hybrid-e2e` may say post-quantum
// (owner rule: PQ in transit at parity with the chain, and never claimed before it is there).
// Written red-first: the badge did not exist.
import { afterEach, describe, expect, it } from "vitest";
import { axeFindings, cleanupMounted, mount } from "../a11y/axeHarness";
import { LINK_SECURITY_TEXT, LinkSecurityBadge } from "./LinkSecurityBadge";
import type { LinkSecurity } from "../bridge/lanes/l7";

afterEach(() => {
  cleanupMounted();
  document.body.innerHTML = "";
});

const ALL: LinkSecurity[] = ["pq-hybrid-e2e", "classical-e2e", "terminated-at-provider", "none"];

describe("LinkSecurityBadge", () => {
  it("copy_matches_link_security_exactly", () => {
    expect(LINK_SECURITY_TEXT).toEqual({
      // Under-claims while PQ claims are held (release/flags.json PQC_CLAIMS_ALLOWED = false,
      // L0-WP12 copy lint): true of the hybrid session, and says nothing about post-quantum.
      "pq-hybrid-e2e": "Encrypted end to end",
      "classical-e2e": "Encrypted, not post-quantum",
      "terminated-at-provider": "Encrypted to Cloudflare, readable there",
      none: "No secured link",
    });
    for (const s of ALL) {
      const m = mount(<LinkSecurityBadge security={s} />);
      expect(m.host.textContent).toBe(LINK_SECURITY_TEXT[s]);
      m.unmount();
    }
  });

  it("machines_view_shows_link_security_badge_text_not_color_only", async () => {
    const texts = new Set<string>();
    for (const s of ALL) {
      const m = mount(<LinkSecurityBadge security={s} />);
      const badge = m.host.querySelector("[data-link-security]") as HTMLElement;
      expect(badge.getAttribute("data-link-security")).toBe(s);
      // The words carry the meaning; the colour only repeats it.
      expect(badge.textContent?.trim().length).toBeGreaterThan(0);
      texts.add(badge.textContent ?? "");
      expect(await axeFindings(m.host)).toEqual([]);
      m.unmount();
    }
    expect(texts.size).toBe(ALL.length);
  });

  it("nothing claims post-quantum while PQ claims are held", () => {
    // release/flags.json PQC_CLAIMS_ALLOWED is false until L9's PQ links ship and are signed off;
    // the only post-quantum words allowed meanwhile are the honest denial on classical links.
    for (const s of ALL) {
      const t = LINK_SECURITY_TEXT[s].toLowerCase();
      const claims = t.includes("post-quantum") && !t.includes("not post-quantum");
      expect(claims, s).toBe(false);
      expect(t).not.toMatch(/quantum-safe|quantum safe|unbreakable/);
    }
  });
});
