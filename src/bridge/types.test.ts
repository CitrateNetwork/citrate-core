// L0-WP12c (seam for L4 #1170, STACK-FIXER ask 2026-11-30T05:13Z): an Unavailable error joins its
// detail with a plain colon, so a surface that shows the detail alone splits on ": " and no copy
// carries an em-dash.
import { describe, expect, it } from "vitest";
import { isUnavailable, Unavailable } from "./types";

describe("Unavailable", () => {
  it("joins the detail with ': ', never an em-dash", () => {
    const e = new Unavailable("media", "attach", "the camera is off");
    expect(e.message).toBe('bridge domain "media" op "attach" is unavailable in this build: the camera is off');
    expect(e.message).not.toContain("—");
    expect(e.message.split(": ").slice(1).join(": ")).toBe("the camera is off");
  });

  it("has no separator without a detail, and keeps its kind, domain and op", () => {
    const e = new Unavailable("media", "attach");
    expect(e.message).toBe('bridge domain "media" op "attach" is unavailable in this build');
    expect(isUnavailable(e)).toBe(true);
    expect([e.domain, e.op, e.kind, e.name]).toEqual(["media", "attach", "unavailable", "Unavailable"]);
  });
});
