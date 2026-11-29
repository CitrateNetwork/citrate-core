// L2-WP04: the frozen HIC types L3 renders, the level view check and the approval deep link.
import { describe, it, expect } from "vitest";
import {
  APPROVAL_LINK_PREFIX,
  HIC_EVENTS,
  approvalDeepLink,
  isHicLevel,
  parseApprovalDeepLink,
  parseHicLevelView,
  type HicApprovalRequested,
  type HicLevelView,
} from "./hic";

describe("hic", () => {
  it("hic_level_view_round_trips", () => {
    // The JSON core's `hic_level_get` answers (ipc_tests.rs pins the same shape).
    const wire = {
      sessionId: "s1",
      level: "3",
      source: "session",
      sandbox: { backend: "seatbelt", network: "denied" },
      envelopeId: null,
      changedAtMs: 1700000000001,
      loadError: null,
    };
    const view: HicLevelView = parseHicLevelView(JSON.parse(JSON.stringify(wire)));
    expect(view).toEqual(wire);
    expect(JSON.parse(JSON.stringify(view))).toEqual(wire);
    const withRecord = parseHicLevelView({ ...wire, level: "1", recordError: "the outbox is full" });
    expect(withRecord.recordError).toBe("the outbox is full");
    expect(withRecord.level).toBe("1");
  });

  it("a_malformed_view_reads_as_hic1_and_says_so", () => {
    for (const bad of [null, {}, { level: "4" }, { level: "3", source: "member" }, { level: "3", source: "session", sandbox: { backend: "vm", network: "denied" } }]) {
      const v = parseHicLevelView(bad);
      expect(v.level).toBe("1");
      expect(v.source).toBe("fallback");
      expect(v.loadError).toContain("HIC-1");
    }
    expect(isHicLevel("X")).toBe(true);
    expect(isHicLevel("x")).toBe(false);
    expect(isHicLevel(3)).toBe(false);
  });

  it("deep_link_shape_is_citrate_approvals_id", () => {
    expect(APPROVAL_LINK_PREFIX).toBe("citrate://approvals/");
    expect(approvalDeepLink("hic-0123abcd")).toBe("citrate://approvals/hic-0123abcd");
    expect(parseApprovalDeepLink("citrate://approvals/hic-0123abcd")).toBe("hic-0123abcd");
    for (const bad of ["https://approvals/hic-1", "citrate://approvals/", "citrate://approvals/a/b", "citrate://approvals/../x", "citrate://approve/hic-1"]) {
      expect(parseApprovalDeepLink(bad)).toBeNull();
    }
    const ev: HicApprovalRequested = {
      approvalId: "hic-1",
      sessionId: "s1",
      route: "control",
      summary: "write src/lib.rs",
      deepLink: approvalDeepLink("hic-1"),
    };
    expect(Object.keys(ev).sort()).toEqual(["approvalId", "deepLink", "route", "sessionId", "summary"]);
    expect(HIC_EVENTS.approvalRequested).toBe("hic://approval-requested");
    expect(HIC_EVENTS.levelChanged).toBe("hic://level-changed");
  });
});
