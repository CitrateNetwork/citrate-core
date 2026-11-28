// L3-WP02 (lane L3 section 4, D11): the AuthGate copy tells the truth about the session.
//
// The old copy said "Citrate Core signs out on every launch" and "session never stored on disk".
// Neither is true: the refresh token is sealed in the custody vault on this computer (kit
// oidc.rs REFRESH_SLOT "oidc-refresh"), the vault key lives in the system keychain, and the
// refresh token lasts 14 days (citrate-identity src/auth/account-epoch.ts). The gate now says so.
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { readFileSync } from "node:fs";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";

vi.mock("../bridge", () => ({
  bindSimHost: () => {},
  bridge: {
    mode: "tauri",
    auth: { status: async () => ({ signedIn: false }), logout: async () => {} },
    custody: { status: async () => ({ unlocked: false, autolockMins: 30 }) },
  },
}));
vi.mock("./networkCompat", () => ({ useNetworkLabel: () => "Citrate test network" }));

import { AuthGate } from "./AuthGate";
import { authResume } from "./session/resume";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

/** The gate's source, whitespace collapsed, so a claim cannot hide behind a line wrap. */
const SRC = readFileSync("src/shell/AuthGate.tsx", "utf8").replace(/\s+/g, " ");

let el: HTMLDivElement;
let root: Root;
beforeEach(() => {
  el = document.createElement("div");
  document.body.appendChild(el);
  root = createRoot(el);
});
afterEach(() => {
  act(() => root.unmount());
  el.remove();
});

/** The visible text of the gate in each resume state it can show. */
async function renderedTexts(): Promise<string[]> {
  const out: string[] = [];
  for (const st of [
    { authResume: "signedOut", ended: null },
    { authResume: "signedOut", ended: "ended" },
    { authResume: "signedOut", ended: "notUnlocked" },
    { authResume: "resuming", ended: null },
  ] as const) {
    authResume.set(st);
    await act(async () => root.render(<AuthGate />));
    out.push(el.textContent ?? "");
  }
  return out;
}

describe("L3-WP02 AuthGate copy", () => {
  it("copy_never_claims_sign_out_every_launch", async () => {
    expect(SRC).not.toMatch(/signs? (you )?out on every launch/i);
    expect(SRC).not.toMatch(/every launch lands here/i);
    for (const t of await renderedTexts()) expect(t).not.toMatch(/sign(s|ed)? (you )?out (on|at) every launch/i);
  });

  it("copy_never_claims_session_not_on_disk", async () => {
    expect(SRC).not.toMatch(/never stored on disk/i);
    expect(SRC).not.toMatch(/no session is persisted/i);
    for (const t of await renderedTexts()) {
      expect(t).not.toMatch(/not (stored|kept|saved) on (disk|this computer)/i);
      expect(t).not.toMatch(/never (stored|kept|saved)/i);
    }
  });

  it("positive_copy_names_sealed_keychain", async () => {
    authResume.set({ authResume: "signedOut", ended: null });
    await act(async () => root.render(<AuthGate />));
    const t = el.textContent ?? "";
    expect(t).toContain("Sign in to continue");
    expect(t).toMatch(/sealed/i);
    expect(t).toMatch(/keychain/i);
    expect(t).toContain("14 days");
    // The sign-in itself is unchanged: the system browser, auth.citrate.ai, no credentials here.
    expect(t).toContain("auth.citrate.ai");
    expect(t).toContain("Credentials never touch this app.");
  });
});
