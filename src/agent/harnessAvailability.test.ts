// 0.6.2 (A-02): the harness picker names core's verdict honestly. A row core reports as not
// runnable is never "ready"; the Windows refusal is recognised by the phrase core itself writes.
import { describe, it, expect } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { CORE_WINDOWS_PHRASE, EXTERNAL_AGENT_SAFETY, harnessAvailability, plainReason, type HarnessAvailabilityRow } from "./harnessAvailability";

const row = (over: Partial<HarnessAvailabilityRow>): HarnessAvailabilityRow => ({
  id: "goose", label: "goose", delivery: "bundled", acp: "supported", runnable: true, acpDefault: false, reason: null, ...over,
});

describe("harness availability (A-02)", () => {
  it("a runnable agent is ready", () => {
    const a = harnessAvailability(row({}));
    expect(a.state).toBe("ready");
    expect(a.status).toBe("Ready");
    expect(a.detail).toContain("its own session");
  });

  it("Hermes is ready and says it holds one conversation at a time", () => {
    const a = harnessAvailability(row({ id: "hermes", label: "Hermes" }));
    expect(a.state).toBe("ready");
    expect(a.detail).toContain("One Hermes conversation is open at a time");
  });

  it("core's Windows refusal reads as not available on Windows yet, with core's reason", () => {
    const a = harnessAvailability(
      row({ runnable: false, reason: "goose: not on Windows yet (external agents run on Windows once the Windows agent sandbox (L2-WP09) lands)" }),
    );
    expect(a.state).toBe("not_on_windows");
    expect(a.status).toBe("Not available on Windows yet");
    expect(a.detail.startsWith("This build reports: not on Windows yet (")).toBe(true);
  });

  it("an agent that is not bundled is not installed", () => {
    const a = harnessAvailability(
      row({ id: "gemini", label: "Gemini CLI", delivery: "signed_component", runnable: false, reason: "Gemini CLI: not installable in this build (its signed download is not available in this build)" }),
    );
    expect(a.state).toBe("not_installed");
    expect(a.status).toBe("Not installed");
    expect(a.detail).toContain("not installable in this build");
  });

  it("a bundled agent core cannot start is not available, never ready", () => {
    const a = harnessAvailability(row({ runnable: false, reason: "goose: the bundled binary is missing (no goose-acp beside the app)" }));
    expect(a.state).toBe("unavailable");
    expect(a.status).toBe("Not available in this build");
    expect(a.detail).toContain("the bundled binary is missing");
  });

  it("a row with no reason still never reads as ready", () => {
    for (const delivery of ["bundled", "signed_component"]) {
      const a = harnessAvailability(row({ delivery, runnable: false, reason: null }));
      expect(a.state).not.toBe("ready");
      expect(a.detail.length).toBeGreaterThan(0);
    }
  });

  it("plainReason drops only core's own label prefix", () => {
    expect(plainReason(row({ reason: "goose: the bundled binary is missing" }))).toBe("the bundled binary is missing");
    expect(plainReason(row({ reason: "something else: detail" }))).toBe("something else: detail");
    expect(plainReason(row({ reason: null }))).toBe("");
  });

  it("core still writes the Windows phrase this module reads (source tripwire)", () => {
    const src = readFileSync(resolve(__dirname, "../../src-tauri/src/lanes/l1/acp_chat.rs"), "utf8");
    expect(src.includes(CORE_WINDOWS_PHRASE)).toBe(true);
  });

  it("the safety copy says the agent asks first and has no dash punctuation", () => {
    expect(EXTERNAL_AGENT_SAFETY).toContain("asks before it acts");
    expect(EXTERNAL_AGENT_SAFETY).toContain("Nothing is approved for you");
    expect(EXTERNAL_AGENT_SAFETY.includes("—")).toBe(false);
    expect(EXTERNAL_AGENT_SAFETY.includes("–")).toBe(false);
  });
});
