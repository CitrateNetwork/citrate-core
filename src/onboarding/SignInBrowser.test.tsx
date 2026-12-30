// WP53: first-run and returning members use the same private OIDC entry, even
// when selecting a non-default Linux browser. No URL ever comes from the UI.
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";

const { login, cancel } = vi.hoisted(() => ({ login: vi.fn(), cancel: vi.fn(async () => true) }));
vi.mock("../bridge", () => ({
  bindSimHost: () => {},
  bridge: {
    mode: "tauri",
    auth: {
      login,
      cancelLogin: cancel,
      status: async () => ({ signedIn: false }),
      userinfo: vi.fn(async () => ({ signedIn: false })),
    },
    custody: { status: async () => ({ unlocked: false, autolockMins: 30 }) },
  },
}));
vi.mock("../bridge/mode", () => ({ BRIDGE_MODE: "tauri", assertSimAllowed: () => {} }));
vi.mock("../shell/networkCompat", () => ({ useNetworkLabel: () => "Test network" }));

import { Onboarding } from "./Onboarding";
import { AuthGate } from "../shell/AuthGate";
import { authResume } from "../shell/session/resume";
import { Store } from "../shell/store";
import { firstRunSignInProblem } from "../shell/actions/l3/onboarding";
import { bridge } from "../bridge";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
let host: HTMLDivElement;
let root: Root;
let store: Store;
beforeEach(() => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Linux x86_64");
  login.mockReset();
  cancel.mockClear();
  store = new Store();
  store.setState({ stage: "s1", s1: "idle" });
  authResume.set({ authResume: "signedOut", ended: null });
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.restoreAllMocks();
});

async function show(returning: boolean) {
  await act(async () => root.render(returning ? <AuthGate /> : <Onboarding store={store} s={store.state} />));
}
async function press(label: string) {
  const button = Array.from(host.querySelectorAll("button")).find(b => b.textContent === label);
  expect(button, label).toBeDefined();
  await act(async () => button?.click());
}

describe.each([false, true])("browser sign-in (returning=%s)", returning => {
  it("offers a choice after launch failure and never renders an unexpected backend message", async () => {
    login.mockRejectedValueOnce("auth: could not open a system browser")
      .mockRejectedValueOnce(new Error("test.invalid/secret?state=discard"));
    await show(returning);
    await press("Continue in your browser");
    await show(returning);
    expect(login.mock.calls[0]).toEqual([]);
    expect(host.querySelector('[role="alert"]')?.textContent).toContain("could not open");
    await press("Choose a browser");
    await show(returning);
    expect(login.mock.calls[1]).toEqual([true]);
    expect(host.querySelector('[role="alert"]')?.textContent).toContain("try again");
    expect(host.textContent).not.toContain("discard");
  });

  it("keeps the alternative hidden on other desktops", async () => {
    vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
    await show(returning);
    expect(host.textContent).not.toContain("Choose a browser");
    expect(host.textContent).toContain("Continue in your browser");
  });

  it("distinguishes an unavailable issuer from a local launch failure", async () => {
    login.mockRejectedValueOnce("auth: could not reach the authority");
    await show(returning);
    await press("Continue in your browser");
    await show(returning);
    const problem = host.querySelector('[role="alert"]')?.textContent;
    expect(problem).toContain("reach auth.citrate.ai");
    expect(problem).not.toContain("default browser");
  });
});

it("a successful choice completes first-run sign-in only after the bridge returns a claim", async () => {
  const status = {
    signedIn: true, sub: "member", tier: "pilot", org: null, role: "member",
    kycStatus: null, email: null, walletAddr: null, expiresAt: null,
  } as const;
  let finish!: (value: typeof status) => void;
  login.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  vi.mocked(bridge.auth.userinfo).mockResolvedValueOnce(status);
  await show(false);
  await press("Choose a browser");
  expect(login.mock.calls[0]).toEqual([true]);
  expect(store.state.signedIn).toBeFalsy();
  expect(store.state.s1).toBe("waiting");
  await act(async () => finish(status));
  expect(store.state.signedIn).toBe(true);
  expect(store.state.s1).toBe("done");
  expect(firstRunSignInProblem(store)).toBeNull();
});

it("keeps a launch problem local to one screen and clears it before retry", async () => {
  login.mockRejectedValueOnce("auth: could not open a system browser")
    .mockRejectedValueOnce("auth: sign-in cancelled");
  await show(false);
  await press("Continue in your browser");
  expect(firstRunSignInProblem(store)).toContain("could not open");
  expect(firstRunSignInProblem(new Store())).toBeNull();
  expect(store.state).not.toHaveProperty("s1Error");
  expect(JSON.stringify(store.state)).not.toContain("Core could not open your browser");
  await show(false);
  await press("Choose a browser");
  await show(false);
  expect(firstRunSignInProblem(store)).toBeNull();
  expect(host.querySelector('[role="alert"]')).toBeNull();
});

it("a late cancelled attempt cannot reset a fresh first-run choice", async () => {
  let first!: (reason: string) => void;
  let next!: (reason: string) => void;
  login.mockReturnValueOnce(new Promise((_, reject) => { first = reject; }))
    .mockReturnValueOnce(new Promise((_, reject) => { next = reject; }));
  await show(false);
  await press("Continue in your browser");
  await show(false);
  expect(host.textContent).toContain("No browser opened?");
  await press("Cancel");
  expect(cancel).toHaveBeenCalledTimes(1);
  await show(false);
  await press("Choose a browser");
  await act(async () => first("auth: sign-in cancelled"));
  expect(store.state.s1).toBe("waiting");
  await act(async () => next("auth: sign-in timed out waiting for the browser"));
  await show(false);
  expect(host.querySelector('[role="alert"]')?.textContent).toContain("timed out");
  expect(store.state.s1).toBe("idle");
  expect(store.state.signedIn).toBeFalsy();
});
