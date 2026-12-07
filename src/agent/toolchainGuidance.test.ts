// v0.5.0-rc.5 FIX 5 — the contract-toolchain refusal becomes an actionable message.
//
// The Hermes sidecar (runtime 626486b8, and 05243c72 the same) refuses a workflow with "this workflow needs
// the contract toolchain (aderyn_scan, forge_test, medusa_fuzz, slither_scan), which is off in
// this app". The app now reads core's own toolchain status and says what to do: turn the switch
// on, install each missing tool (with its command for this OS), or restart Hermes.
import { describe, it, expect } from "vitest";
import {
  actionableWorkflowError,
  formatBytes,
  hostOs,
  INSTALL,
  isToolchainRefusal,
  shortToolchainHint,
  toolchainAdvice,
  toolchainAdviceWithOffer,
  TOOLCHAIN_SWITCH_PATH,
  ADERYN_WINDOWS,
} from "./toolchainGuidance";
import type { InstallOffer } from "./toolchainGuidance";
import type { ToolchainStatus } from "./contractForge";

const REFUSAL =
  "this workflow needs the contract toolchain (aderyn_scan, forge_test, medusa_fuzz, slither_scan), which is off in this app";

function status(enabled: boolean, found: Partial<Record<"forge" | "slither" | "aderyn" | "medusa", boolean>>, solc = true): ToolchainStatus {
  const prog = (program: string, tool: string) => ({ program, tool, path: found[program as keyof typeof found] ? `/x/${program}` : null });
  return {
    settings: { enabled },
    programs: [prog("forge", "forge_test"), prog("slither", "slither_scan"), prog("aderyn", "aderyn_scan"), prog("medusa", "medusa_fuzz")],
    solc: solc ? "/x/solc-0.8.36" : null,
    searchPath: [],
    notices: [],
    appliesOnRestart: true,
    loadError: null,
  };
}
const ALL = { forge: true, slither: true, aderyn: true, medusa: true };

describe("recognising the refusal", () => {
  it("matches the sidecar's toolchain refusal, with or without the 'this workflow' prefix", () => {
    expect(isToolchainRefusal(REFUSAL)).toBe(true);
    expect(isToolchainRefusal("needs the contract toolchain (forge_test), which is off in this app")).toBe(true);
    expect(isToolchainRefusal("this workflow needs journal_read, which this conversation does not offer")).toBe(false);
  });
  it("leaves any other error untouched", () => {
    expect(actionableWorkflowError("the session refused the workflow", status(false, {}), "macos")).toBe("the session refused the workflow");
  });
});

describe("toolchainAdvice", () => {
  it("switch off: says where the switch is and to restart Hermes", () => {
    const a = toolchainAdvice(status(false, ALL), "macos");
    expect(a.kind).toBe("off");
    expect(a.text).toBe(`Turn on ${TOOLCHAIN_SWITCH_PATH}, then restart Hermes.`);
    expect(a.steps).toEqual([]);
  });

  it("switch off with tools missing: the switch AND the install steps", () => {
    const a = toolchainAdvice(status(false, { forge: true }), "macos");
    expect(a.kind).toBe("off");
    expect(a.steps.map((s) => s.program)).toEqual(["slither", "aderyn", "medusa"]);
  });

  it("switch on, tools missing: one install step per missing tool, for this OS", () => {
    const a = toolchainAdvice(status(true, { forge: true, slither: true }, false), "linux");
    expect(a.kind).toBe("missing");
    expect(a.steps.map((s) => s.program)).toEqual(["aderyn", "medusa", "solc"]);
    for (const s of a.steps) expect(s.commands.length).toBeGreaterThan(0);
    expect(a.text).toMatch(/restart Hermes/);
  });

  it("switch on, everything found: only a restart is needed", () => {
    const a = toolchainAdvice(status(true, ALL), "macos");
    expect(a.kind).toBe("restart");
    expect(a.text).toMatch(/Restart Hermes/);
  });

  // L2-WP11c part 1: Windows gets per-tool truth instead of one "not supported" line.
  it("windows_guidance_names_each_tool_truthfully", () => {
    const a = toolchainAdvice(status(true, {}, false), "windows");
    expect(a.kind).toBe("missing");
    expect(a.steps.map((s) => s.program)).toEqual(["forge", "slither", "medusa", "solc"]);
    for (const s of a.steps) {
      expect(s.commands.length).toBeGreaterThan(0);
      expect(s.commands).toEqual(INSTALL[s.program].windows?.commands);
    }
    // Aderyn has no Windows build: never an install step, always said, and the gate stays NOT READY.
    expect(a.steps.some((s) => s.program === "aderyn")).toBe(false);
    expect(a.text).toContain(ADERYN_WINDOWS);
    expect(ADERYN_WINDOWS).toMatch(/NOT READY/);
    expect(ADERYN_WINDOWS).toMatch(/devnet/);
  });

  it("windows: every other tool found still says Aderyn is unavailable, never 'every tool was found'", () => {
    const a = toolchainAdvice(status(true, { forge: true, slither: true, medusa: true }), "windows");
    expect(a.kind).toBe("restart");
    expect(a.text).not.toMatch(/every tool was found/);
    expect(a.text).toContain(ADERYN_WINDOWS);
    expect(a.steps).toEqual([]);
  });

  it("windows: the refusal message carries the Windows commands, not macOS or Linux ones", () => {
    const msg = actionableWorkflowError(REFUSAL, status(true, {}), "windows");
    expect(msg).toContain(ADERYN_WINDOWS);
    expect(msg).not.toContain("brew install");
    expect(msg).not.toContain("aderyn-installer.sh");
  });

  it("no status (core unreachable): still names the switch, never claims a tool is installed", () => {
    const a = toolchainAdvice(null, "macos");
    expect(a.kind).toBe("unknown");
    expect(a.text).toContain(TOOLCHAIN_SWITCH_PATH);
  });
});

describe("install commands (checked against each project's docs, 2026-10-13)", () => {
  it("forge uses foundryup on macOS and Linux", () => {
    for (const os of ["macos", "linux"] as const) {
      expect(INSTALL.forge[os].commands).toEqual(["curl -L https://foundry.paradigm.xyz | bash", "foundryup"]);
    }
  });
  it("slither installs with pipx (the app looks for crytic-compile, which medusa needs, in pipx's slither environment)", () => {
    expect(INSTALL.slither.macos.commands).toEqual(["pipx install slither-analyzer"]);
    expect(INSTALL.slither.linux.commands).toEqual(["pipx install slither-analyzer"]);
  });
  it("aderyn: Homebrew on macOS, Cyfrin's installer on Linux", () => {
    expect(INSTALL.aderyn.macos.commands).toEqual(["brew install cyfrin/tap/aderyn"]);
    expect(INSTALL.aderyn.linux.commands[0]).toMatch(/aderyn-installer\.sh \| bash$/);
  });
  it("medusa: Homebrew on macOS, go install on Linux, and it needs slither's crytic-compile", () => {
    expect(INSTALL.medusa.macos.commands).toEqual(["brew install medusa"]);
    expect(INSTALL.medusa.linux.commands).toEqual(["go install github.com/crytic/medusa@latest"]);
    expect(INSTALL.medusa.macos.note).toMatch(/crytic-compile/);
  });
  it("solc 0.8.36 via svm", () => {
    expect(INSTALL.solc.macos.commands).toEqual(["cargo install svm-rs", "svm install 0.8.36"]);
  });
});

describe("the chat message", () => {
  it("turns the refusal into the switch instruction when the switch is off", () => {
    const out = actionableWorkflowError(REFUSAL, status(false, ALL), "macos");
    expect(out).toContain(`Turn on ${TOOLCHAIN_SWITCH_PATH}, then restart Hermes.`);
    expect(out).not.toContain("which is off in this app");
  });
  it("lists each missing tool with its command when the switch is on", () => {
    const out = actionableWorkflowError(REFUSAL, status(true, { forge: true, slither: true, aderyn: true }), "macos");
    expect(out).toContain("medusa: brew install medusa");
    expect(out).not.toContain("forge:");
  });
  it("persona picker: a short hint instead of the raw refusal", () => {
    expect(shortToolchainHint("needs the contract toolchain (forge_test), which is off in this app")).toBe(
      `needs the contract toolchain; turn it on in ${TOOLCHAIN_SWITCH_PATH} and restart Hermes`,
    );
    expect(shortToolchainHint("something else")).toBe("something else");
  });
  it("no em-dashes in any member-facing copy", () => {
    const all = [ADERYN_WINDOWS, TOOLCHAIN_SWITCH_PATH, actionableWorkflowError(REFUSAL, status(true, {}, false), "windows"), actionableWorkflowError(REFUSAL, status(true, {}, false), "linux"), actionableWorkflowError(REFUSAL, null, "macos")];
    for (const t of all) expect(t).not.toContain("—");
  });
});

describe("hostOs", () => {
  it("reads the platform", () => {
    expect(hostOs("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)")).toBe("macos");
    expect(hostOs("Mozilla/5.0 (Windows NT 10.0; Win64; x64)")).toBe("windows");
    expect(hostOs("Mozilla/5.0 (X11; Linux x86_64)")).toBe("linux");
  });
});

// L2-WP19: the one-step install from the signed component store, with the guidance as fallback.
describe("toolchainAdviceWithOffer", () => {
  const offer: InstallOffer = {
    state: "offer",
    items: [
      { name: "solc", version: "0.8.36", sizeBytes: 34_001_520 },
      { name: "foundry", version: "1.5.1", sizeBytes: 71_587_260 },
    ],
    totalBytes: 105_588_780,
    source: "the Citrate component store (each download signed with the component key)",
  };

  it("install_offer_shows_size_and_source", () => {
    const a = toolchainAdviceWithOffer(status(true, {}), "macos", offer);
    expect(a.kind).toBe("install");
    expect(a.text).toContain("105.6 MB");
    expect(a.text).toContain(offer.source);
    expect(a.steps).toEqual([]);
    expect(a.offer?.items.map((i) => i.name)).toEqual(["solc", "foundry"]);
  });

  it("guidance_is_fallback_only_when_unavailable", () => {
    const st = status(true, { forge: true });
    const unavailable: InstallOffer = { state: "unavailable", reasons: ["the component key is not set yet"] };
    expect(toolchainAdviceWithOffer(st, "macos", unavailable)).toEqual(toolchainAdvice(st, "macos"));
    expect(toolchainAdviceWithOffer(st, "macos", null)).toEqual(toolchainAdvice(st, "macos"));
    expect(toolchainAdvice(st, "macos").kind).toBe("missing");
  });

  it("offers nothing when every tool is already found, and no store install on Windows yet (WP18/19)", () => {
    expect(toolchainAdviceWithOffer(status(true, ALL), "macos", offer).kind).toBe("restart");
    expect(toolchainAdviceWithOffer(status(true, {}), "windows", offer)).toEqual(toolchainAdvice(status(true, {}), "windows"));
    expect(toolchainAdviceWithOffer(status(false, {}), "macos", offer).kind).toBe("off");
  });

  it("formats sizes in decimal megabytes", () => {
    expect(formatBytes(105_588_780)).toBe("105.6 MB");
    expect(formatBytes(999)).toBe("1.0 KB");
  });
});
