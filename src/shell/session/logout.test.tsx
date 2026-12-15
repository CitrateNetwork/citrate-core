// L3-WP02 (lane L3 section 4, F-12): a clear "Log out" one click away on every onboarding step
// and in the app.
//
// Before this WP only the wrong-account ClaimBanner (Onboarding.tsx) and Settings › Account signed
// out. Under test:
//   - the onboarding spine shows "Signed in as <email>" and "Log out" on every step past the
//     welcome while a session is live (the HIC step L3-WP01 adds lives in the same spine);
//   - the app's account area (the sidebar profile, the home of the account menu until L3-WP11)
//     shows "Log out";
//   - logging out from onboarding returns the stage to the sign-in step and calls authLogout;
//     from the app it calls authLogout and leaves the stage, so the AuthGate sign-in covers it;
//   - authLogout revokes through the bridge and leaves the resume state at a plain sign-in.
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";

const logoutMock = vi.fn(async () => {});
const linkEraseMock = vi.fn(async () => {});
vi.mock("wagmi", async (orig) => ({
  ...(await orig<typeof import("wagmi")>()),
  useBlock: () => ({ data: undefined }),
}));
vi.mock("../../bridge", () => ({
  bindSimHost: () => {},
  bridge: {
    mode: "tauri",
    auth: {
      status: async () => ({ signedIn: false }),
      userinfo: async () => {
        throw new Error("auth: not signed in");
      },
      logout: () => logoutMock(),
    },
    custody: { status: async () => ({ unlocked: false, autolockMins: 30 }) },
    conversations: { commsLinkErase: () => linkEraseMock(), historyErase: async () => {} },
  },
}));

import { LogoutButton } from "./LogoutButton";
import { authResume } from "./resume";
import { Onboarding } from "../../onboarding/Onboarding";
import { Sidebar } from "../Sidebar";
import { freshState, type AppState } from "../state";
import { store as realStore, type Store } from "../store";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const EMAIL = "member@example.invalid";
const signedIn = (stage: AppState["stage"]): AppState => Object.assign(freshState("p1"), { stage, s3: "idle", signedIn: true, authEmail: EMAIL });
// Every store method a static render might touch returns undefined.
const inertStore = new Proxy({}, { get: () => () => undefined }) as unknown as Store;
const textOf = (html: string) => html.replace(/<[^>]*>/g, " ").replace(/\s+/g, " ");

let el: HTMLDivElement;
let root: Root;
beforeEach(() => {
  el = document.createElement("div");
  document.body.appendChild(el);
  root = createRoot(el);
  logoutMock.mockClear();
  linkEraseMock.mockClear();
});
afterEach(() => {
  act(() => root.unmount());
  el.remove();
});

const logoutButton = () => Array.from(el.querySelectorAll("button")).find((b) => (b.textContent ?? "").trim() === "Log out");
/** L3-WP08c: Log out asks first; this clicks the control, then confirms in the question. */
const logOutAndConfirm = async () => {
  await act(async () => logoutButton()!.click());
  const confirm = Array.from(document.querySelectorAll('[role="dialog"] button')).find((b) => (b.textContent ?? "").trim() === "Log out and remove") as HTMLButtonElement | undefined;
  await act(async () => confirm!.click());
};

describe("L3-WP02 logout everywhere", () => {
  it("logout_visible_on_s1_and_hic", () => {
    // Every step that has the spine (the welcome s0 has none, and no session yet).
    for (const stage of ["s1", "s2", "s3", "s4", "s5", "s6", "s7"] as const) {
      const t = textOf(renderToStaticMarkup(<Onboarding store={inertStore} s={signedIn(stage)} />));
      expect(t, stage).toContain("Signed in as " + EMAIL);
      expect(t, stage).toContain("Log out");
    }
    // No session, nothing to log out of.
    const out = textOf(renderToStaticMarkup(<Onboarding store={inertStore} s={Object.assign(freshState("p1"), { stage: "s1" as const })} />));
    expect(out).not.toContain("Log out");
  });

  it("logout_visible_in_account_menu", () => {
    const t = textOf(renderToStaticMarkup(<Sidebar store={realStore} s={Object.assign(signedIn("done"), { route: "hermes/chat" })} />));
    expect(t).toContain("Log out");
    // Collapsed to its icons, the control is still one click away (an icon button with a label).
    const collapsed = renderToStaticMarkup(<Sidebar store={realStore} s={Object.assign(signedIn("done"), { route: "hermes/chat", sidebarCollapsed: true })} />);
    expect(collapsed).toMatch(/aria-label="Log out"/);
  });

  it("logout_clears_stage_to_s1_and_calls_authLogout", async () => {
    const spy = { setState: vi.fn(), save: vi.fn(), authLogout: vi.fn(async () => {}) };
    await act(async () => root.render(<LogoutButton store={spy} s={signedIn("s4")} placement="onboarding" />));
    await logOutAndConfirm();
    expect(spy.setState).toHaveBeenCalledWith({ stage: "s1", s1: "idle" });
    expect(spy.save).toHaveBeenCalled();
    expect(spy.authLogout).toHaveBeenCalledTimes(1);
    // The stage reset is saved before the revoke, as the wrong-account banner does.
    expect(spy.setState.mock.invocationCallOrder[0]).toBeLessThan(spy.authLogout.mock.invocationCallOrder[0]);
  });

  it("logout_from_the_app_keeps_the_stage", async () => {
    const spy = { setState: vi.fn(), save: vi.fn(), authLogout: vi.fn(async () => {}) };
    await act(async () => root.render(<LogoutButton store={spy} s={signedIn("done")} placement="app" />));
    await logOutAndConfirm();
    expect(spy.authLogout).toHaveBeenCalledTimes(1);
    expect(spy.setState).not.toHaveBeenCalled();
  });

  it("a_failed_onboarding_logout_returns_to_the_step", async () => {
    const spy = { setState: vi.fn(), save: vi.fn(), authLogout: vi.fn(async () => Promise.reject(new Error("auth: could not reach the authority"))) };
    await act(async () => root.render(<LogoutButton store={spy} s={signedIn("s4")} placement="onboarding" />));
    await logOutAndConfirm();
    expect(spy.setState).toHaveBeenLastCalledWith({ stage: "s4", s1: signedIn("s4").s1 });
    expect(el.textContent).toContain("Could not log out. Try again.");
  });

  it("logout_failure_is_said_not_hidden", async () => {
    const spy = { setState: vi.fn(), save: vi.fn(), authLogout: vi.fn(async () => Promise.reject(new Error("auth: could not reach the authority"))) };
    await act(async () => root.render(<LogoutButton store={spy} s={signedIn("done")} placement="app" />));
    await logOutAndConfirm();
    expect(el.textContent).toContain("Could not log out. Try again.");
  });

  it("auth_logout_revokes_and_returns_to_plain_sign_in", async () => {
    realStore.setState({ signedIn: true, authEmail: EMAIL });
    authResume.set({ authResume: "signedIn", ended: null });
    await realStore.authLogout();
    expect(logoutMock).toHaveBeenCalledTimes(1);
    expect(realStore.state.signedIn).toBe(false);
    expect(authResume.get()).toEqual({ authResume: "signedOut", ended: null });
  });

  // L4-WP08c (review S4): the group identity links held on this device go with the session, and a
  // failed erase never blocks sign-out.
  it("sign_out_erases_the_group_identity_links_and_survives_a_failed_erase", async () => {
    realStore.setState({ signedIn: true, authEmail: EMAIL });
    await realStore.authLogout();
    expect(linkEraseMock).toHaveBeenCalledTimes(1);
    linkEraseMock.mockRejectedValueOnce(new Error("disk"));
    realStore.setState({ signedIn: true, authEmail: EMAIL });
    await realStore.authLogout();
    expect(realStore.state.signedIn).toBe(false);
  });
});
