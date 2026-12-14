// L3-WP17 (part a): the launch auth gate passes axe-core in every state it can show (resuming,
// signed out, session ended, could not unlock), and its sign-in action is a named button reachable
// by keyboard. The gate's copy is pinned in AuthGate.test.tsx; this file is accessibility only.
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("../bridge", () => ({
  bindSimHost: () => {},
  bridge: {
    mode: "tauri",
    auth: { status: async () => ({ signedIn: false }), logout: async () => {} },
    custody: { status: async () => ({ unlocked: false, autolockMins: 30 }) },
  },
}));
vi.mock("./networkCompat", () => ({ useNetworkLabel: () => "Citrate test network" }));

import { axeFindings, cleanupMounted, mount } from "../a11y/axeHarness";
import { AuthGate } from "./AuthGate";
import { authResume } from "./session/resume";

afterEach(() => cleanupMounted());

const STATES = [
  { authResume: "resuming", ended: null },
  { authResume: "signedOut", ended: null },
  { authResume: "signedOut", ended: "ended" },
  { authResume: "signedOut", ended: "notUnlocked" },
] as const;

describe("AuthGate accessibility (L3-WP17)", () => {
  it("every_state_has_no_axe_violations", async () => {
    for (const st of STATES) {
      act(() => authResume.set(st));
      const m = mount(<AuthGate />);
      expect(await axeFindings(m.host), `${st.authResume}/${st.ended}`).toEqual([]);
      m.unmount();
    }
  });

  it("sign_in_is_a_named_focusable_button", () => {
    act(() => authResume.set({ authResume: "signedOut", ended: null }));
    const m = mount(<AuthGate />);
    const btn = [...m.host.querySelectorAll("button")].find((b) => b.textContent?.trim() === "Continue in your browser");
    expect(btn).toBeDefined();
    btn?.focus();
    expect(document.activeElement).toBe(btn);
    // The brand mark has a text alternative.
    expect(m.host.querySelector('img[alt="Citrate"]')).not.toBeNull();
  });

  it("an_ended_session_is_announced_as_a_status", () => {
    act(() => authResume.set({ authResume: "signedOut", ended: "ended" }));
    const m = mount(<AuthGate />);
    expect(m.host.querySelector('[role="status"]')?.textContent).toBe("Your session ended. Sign in again.");
  });
});
