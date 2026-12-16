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

  it("Hermes on its own service says so and holds one conversation at a time", () => {
    const a = harnessAvailability(row({ id: "hermes", label: "Hermes" }));
    expect(a.state).toBe("builtin");
    expect(a.detail).toContain("One Hermes conversation is open at a time");
  });

  it("Hermes on its own service is not called Ready from core's ACP launch verdict (review 1771 item 5)", () => {
    // Hermes does not run over ACP in this build (acpDefault false): core's runnable is the ACP
    // launch check, which says nothing about Hermes's own service. The row names the service.
    const a = harnessAvailability(row({ id: "hermes", label: "Hermes", acpDefault: false }));
    expect(a.status).toBe("Built in");
    expect(a.status).not.toBe("Ready");
    expect(a.detail).toContain("its own service");
    // Over ACP (once parity is proven) the ACP verdict is the one that counts, and it reads Ready.
    const acp = harnessAvailability(row({ id: "hermes", label: "Hermes", acpDefault: true }));
    expect(acp.state).toBe("ready");
    expect(acp.status).toBe("Ready");
  });

  it("a row that cannot run says it in plain words; core's reason is kept apart as detail (review 1771 item 5)", () => {
    const cases: [Partial<HarnessAvailabilityRow>, string][] = [
      [{ runnable: false, reason: "goose: not on Windows yet (external agents run on Windows once the Windows agent sandbox (L2-WP09) lands)" }, "not on Windows yet (external agents run on Windows once the Windows agent sandbox (L2-WP09) lands)"],
      [{ id: "codex", label: "Codex", delivery: "signed_component", runnable: false, reason: "Codex: not installable in this build (waits on the signing ceremony)" }, "not installable in this build (waits on the signing ceremony)"],
      [{ runnable: false, reason: "goose: the bundled binary is missing (no goose-acp beside the app)" }, "the bundled binary is missing (no goose-acp beside the app)"],
    ];
    for (const [over, why] of cases) {
      const a = harnessAvailability(row(over));
      expect(a.why).toBe(why);
      // The member's sentence carries none of core's wording (work package ids, ceremony names).
      expect(a.detail.includes(why)).toBe(false);
      expect(a.detail).not.toMatch(/WP\d|ceremony|This build reports/);
      expect(a.detail.endsWith(".")).toBe(true);
    }
    expect(harnessAvailability(row({})).why).toBeNull();
    expect(harnessAvailability(row({ runnable: false, reason: null })).why).toBeNull();
  });

  it("core's Windows refusal reads as not available on Windows yet, with core's reason", () => {
    const a = harnessAvailability(
      row({ runnable: false, reason: "goose: not on Windows yet (external agents run on Windows once the Windows agent sandbox (L2-WP09) lands)" }),
    );
    expect(a.state).toBe("not_on_windows");
    expect(a.status).toBe("Not available on Windows yet");
    expect(a.detail).toBe("This agent does not run on Windows in this build.");
    expect(a.why?.startsWith("not on Windows yet (")).toBe(true);
  });

  it("an agent that is not bundled is not installed", () => {
    const a = harnessAvailability(
      row({ id: "gemini", label: "Gemini CLI", delivery: "signed_component", runnable: false, reason: "Gemini CLI: not installable in this build (its signed download is not available in this build)" }),
    );
    expect(a.state).toBe("not_installed");
    expect(a.status).toBe("Not installed");
    expect(a.why).toContain("not installable in this build");
  });

  it("a bundled agent core cannot start is not available, never ready", () => {
    const a = harnessAvailability(row({ runnable: false, reason: "goose: the bundled binary is missing (no goose-acp beside the app)" }));
    expect(a.state).toBe("unavailable");
    expect(a.status).toBe("Not available in this build");
    expect(a.why).toContain("the bundled binary is missing");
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
