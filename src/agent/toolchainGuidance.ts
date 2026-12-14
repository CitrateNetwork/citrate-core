// =====================================================================
// v0.5.0-rc.5 FIX 5 — what to do when Hermes's contract toolchain is unavailable.
//
// The Hermes sidecar refuses a workflow that needs forge/slither/aderyn/medusa with "this workflow
// needs the contract toolchain (...), which is off in this app" (citrate-agent-runtime
// agent-sidecar, unchanged). Core already knows why (`toolchain_settings_get`: the switch, which
// programs it found, the solc 0.8.36 path), so the app turns that into an actionable message:
// turn the switch on, install each missing tool with its command for this OS, or restart Hermes.
//
// The app does not install these tools in 0.5.0. The commands come from each project's own docs
// (checked 2026-10-13): Foundry README (foundryup), Slither README (pip/uv/brew; pipx is used here
// because core looks for crytic-compile, which medusa needs, inside pipx's slither environment),
// Aderyn README (Homebrew tap, Cyfrin installer script), Medusa installation guide (Homebrew,
// go install, release binaries), svm-rs README (cargo install svm-rs, svm install <version>).
//
// Windows (0.6.0 L2-WP11c part 1): core looks for forge.exe, slither.exe, medusa.exe and
// solc-0.8.36.exe in the Windows per-user tool folders (forge_toolchain.rs), so each tool gets its
// own truth: a Windows command where one exists (foundryup runs in Git Bash, per the Foundry
// book; pipx, go install and svm-rs are cross-platform). Aderyn has no Windows build, so it is never
// an install step on Windows and the advice says the 40204 gate stays NOT READY there; the local
// devnet loop does not need it. The one-step store install on Windows waits on L2-WP18/19.
// =====================================================================
import type { ToolchainStatus } from "./contractForge";

export type HostOs = "macos" | "linux" | "windows";

/** Where the switch lives in the app. */
export const TOOLCHAIN_SWITCH_PATH = "Agent > Contracts > Toolchain";

/** Mirrors Rust `forge_toolchain::ADERYN_WINDOWS` (the status notice). */
export const ADERYN_WINDOWS =
  "Aderyn has no Windows build, so publishing to Citrate (40204) is NOT READY on this computer. The local devnet loop does not need Aderyn.";

export interface InstallHint {
  commands: string[];
  note?: string;
}

export type ToolKey = "forge" | "slither" | "aderyn" | "medusa" | "solc";

const SLITHER_ENV_NOTE = "medusa compiles through crytic-compile, which comes with slither (install slither with pipx first).";

/** Per OS; `windows` is absent for a tool with no Windows build (Aderyn). */
export const INSTALL: Record<ToolKey, { macos: InstallHint; linux: InstallHint; windows?: InstallHint }> = {
  forge: {
    macos: { commands: ["curl -L https://foundry.paradigm.xyz | bash", "foundryup"] },
    linux: { commands: ["curl -L https://foundry.paradigm.xyz | bash", "foundryup"] },
    windows: {
      commands: ["curl -L https://foundry.paradigm.xyz | bash", "foundryup"],
      note: "Run these in Git Bash; foundryup does not run in PowerShell or cmd.",
    },
  },
  slither: {
    macos: { commands: ["pipx install slither-analyzer"], note: "Needs Python 3.10 or newer." },
    linux: { commands: ["pipx install slither-analyzer"], note: "Needs Python 3.10 or newer." },
    windows: { commands: ["pipx install slither-analyzer"], note: "Needs Python 3.10 or newer." },
  },
  aderyn: {
    macos: { commands: ["brew install cyfrin/tap/aderyn"] },
    linux: {
      commands: ["curl --proto '=https' --tlsv1.2 -LsSf https://github.com/cyfrin/aderyn/releases/latest/download/aderyn-installer.sh | bash"],
    },
  },
  medusa: {
    macos: { commands: ["brew install medusa"], note: SLITHER_ENV_NOTE },
    linux: {
      commands: ["go install github.com/crytic/medusa@latest"],
      note: "Or download the release binary from github.com/crytic/medusa/releases. " + SLITHER_ENV_NOTE,
    },
    windows: { commands: ["go install github.com/crytic/medusa@latest"], note: SLITHER_ENV_NOTE },
  },
  solc: {
    macos: { commands: ["cargo install svm-rs", "svm install 0.8.36"], note: "Or run forge build once in a project pinned to solc 0.8.36." },
    linux: { commands: ["cargo install svm-rs", "svm install 0.8.36"], note: "Or run forge build once in a project pinned to solc 0.8.36." },
    windows: { commands: ["cargo install svm-rs", "svm install 0.8.36"], note: "Or run forge build once in a project pinned to solc 0.8.36." },
  },
};

export interface InstallStep {
  program: ToolKey;
  /** The Hermes tool it serves (forge_test, ...); "compiler" for solc. */
  tool: string;
  commands: string[];
  note?: string;
}

export type AdviceKind = "off" | "missing" | "restart" | "unknown" | "install";

/**
 * L2-WP19: the component store's one-step install offer for a step (devnet or deploy gate).
 * Mirrors Rust `citrate_components::offer::InstallOffer`. It is an offer only when the component
 * key is set and every tool is measured for this platform; otherwise the reasons, and the app shows
 * the install guidance above instead.
 */
export type InstallOffer =
  | {
      state: "offer";
      items: { name: string; version: string; sizeBytes: number }[];
      totalBytes: number;
      source: string;
    }
  | { state: "unavailable"; reasons: string[] };

export interface ToolchainAdvice {
  kind: AdviceKind;
  text: string;
  steps: InstallStep[];
  /** Set only for kind "install". */
  offer?: Extract<InstallOffer, { state: "offer" }>;
}

const REFUSAL_RE = /needs the contract toolchain \(([^)]*)\), which is off in this app/;

export function isToolchainRefusal(text: string): boolean {
  return REFUSAL_RE.test(text);
}

/** The member's OS, from the user agent (the desktop webview reports the host platform). */
export function hostOs(ua: string = typeof navigator !== "undefined" ? navigator.userAgent : ""): HostOs {
  if (/Windows/i.test(ua)) return "windows";
  if (/Mac OS X|Macintosh/i.test(ua)) return "macos";
  return "linux";
}

/**
 * Install steps for every program core did not find (plus solc 0.8.36 when it is missing). A tool
 * with no build for this OS (Aderyn on Windows) is never a step.
 */
export function missingSteps(st: ToolchainStatus, os: HostOs): InstallStep[] {
  const out: InstallStep[] = [];
  for (const p of st.programs) {
    if (p.path) continue;
    const key = p.program as ToolKey;
    const hint = INSTALL[key]?.[os];
    if (hint) out.push({ program: key, tool: p.tool, ...hint });
  }
  const solcHint = INSTALL.solc[os];
  if (!st.solc && solcHint) out.push({ program: "solc", tool: "compiler", ...solcHint });
  return out;
}

/** The OS-specific sentence that leads the advice (Aderyn on Windows), or "". */
function osLead(os: HostOs): string {
  return os === "windows" ? ADERYN_WINDOWS + " " : "";
}

export function toolchainAdvice(st: ToolchainStatus | null, os: HostOs): ToolchainAdvice {
  const lead = osLead(os);
  if (!st) {
    return {
      kind: "unknown",
      text: `${lead}Turn on ${TOOLCHAIN_SWITCH_PATH}, install the tools it lists as missing, then restart Hermes.`,
      steps: [],
    };
  }
  const steps = missingSteps(st, os);
  if (!st.settings.enabled) return { kind: "off", text: `${lead}Turn on ${TOOLCHAIN_SWITCH_PATH}, then restart Hermes.`, steps };
  if (steps.length) return { kind: "missing", text: `${lead}Install these, then restart Hermes:`, steps };
  if (os === "windows") {
    return { kind: "restart", text: `${lead}The toolchain is on and every tool Windows can run was found. Restart Hermes so it picks up the change.`, steps: [] };
  }
  return { kind: "restart", text: "The toolchain is on and every tool was found. Restart Hermes so it picks up the change.", steps: [] };
}

/** One line per step: `program: cmd && cmd (note)`. */
export function formatSteps(steps: InstallStep[]): string[] {
  return steps.map((s) => `${s.program}: ${s.commands.join(" && ")}${s.note ? ` (${s.note})` : ""}`);
}

/** The chat error for a refused workflow: actionable for the toolchain refusal, unchanged otherwise. */
export function actionableWorkflowError(text: string, st: ToolchainStatus | null, os: HostOs): string {
  if (!isToolchainRefusal(text)) return text;
  const a = toolchainAdvice(st, os);
  const lines = ["This workflow needs the contract toolchain. " + a.text];
  if (a.steps.length) {
    if (a.kind === "off") lines.push("Not installed yet:");
    lines.push(...formatSteps(a.steps));
  }
  return lines.join("\n");
}

/** The persona picker's one-line form (it has no status to hand). */
export function shortToolchainHint(text: string): string {
  if (!isToolchainRefusal(text)) return text;
  return `needs the contract toolchain; turn it on in ${TOOLCHAIN_SWITCH_PATH} and restart Hermes`;
}

/** A download size in decimal units, one decimal place (105588780 -> "105.6 MB"). */
export function formatBytes(n: number): string {
  const units = ["KB", "MB", "GB"];
  let v = n / 1000;
  let i = 0;
  while (v >= 1000 && i < units.length - 1) {
    v /= 1000;
    i += 1;
  }
  return `${v.toFixed(1)} ${units[i]}`;
}

/**
 * L2-WP19: what to show when the toolchain is not ready. The one-step install from the signed
 * component store when it is offered and something is missing; otherwise exactly the guidance
 * (`toolchainAdvice`), which stays the fallback for every case the store cannot cover.
 */
export function toolchainAdviceWithOffer(st: ToolchainStatus | null, os: HostOs, offer: InstallOffer | null): ToolchainAdvice {
  const base = toolchainAdvice(st, os);
  // With the switch off the guidance names the switch first; the offer waits until it is on.
  const needsTools = base.kind === "missing" || base.kind === "unknown";
  if (offer?.state !== "offer" || os === "windows" || !needsTools) return base;
  return {
    kind: "install",
    text: `Install the contract toolchain (${formatBytes(offer.totalBytes)}) from ${offer.source}.`,
    steps: [],
    offer,
  };
}
