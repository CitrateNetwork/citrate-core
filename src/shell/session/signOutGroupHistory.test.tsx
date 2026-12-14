// L3-WP08c (0.6.2, lead default for inventory row G-03): signing out removes the sealed group
// chat history kept on this device, says so before the member confirms, and reports a failed
// removal instead of hiding it.
//
// Before this WP `eraseAllGroupHistory` (shell/slices/groups.ts) had no caller, so the sealed
// files and their key stayed on disk after sign-out. Under test:
//   - authLogout erases every group's sealed history, only after the revoke succeeded;
//   - a failed erase is tried once more; if it still fails, sign-out stands, the member is told
//     (a toast and the notice the sign-in screen shows), and they can try the removal again;
//   - a build with no sealed store (the browser preview) has nothing on disk and reports nothing;
//   - "Log out" asks first, and the question says group chat history on this device is removed.
//
// Data sources (Rule 7): bridge.auth.logout (Rust `auth_logout`), bridge.conversations.historyErase
// (Rust `groups_history_erase` with no group: the key, then every sealed file).
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Unavailable } from "../../bridge/types";

const calls: string[] = [];
const logoutMock = vi.fn(async () => {
  calls.push("logout");
});
const historyEraseMock = vi.fn(async (_group: string | null) => {
  calls.push("historyErase");
});
/** Whether the authority side says the session is live (read after a rejected session end). */
const sessionLive = { value: false };
vi.mock("wagmi", async (orig) => ({
  ...(await orig<typeof import("wagmi")>()),
  useBlock: () => ({ data: undefined }),
}));
vi.mock("../../bridge", () => ({
  bindSimHost: () => {},
  bridge: {
    mode: "tauri",
    auth: {
      status: async () => ({ signedIn: sessionLive.value }),
      userinfo: async () => {
        throw new Error("auth: not signed in");
      },
      logout: () => logoutMock(),
    },
    custody: { status: async () => ({ unlocked: false, autolockMins: 30 }) },
    conversations: {
      commsLinkErase: async () => {},
      historyErase: (group: string | null) => historyEraseMock(group),
    },
  },
}));
vi.mock("../networkCompat", () => ({ useNetworkLabel: () => "Citrate test network" }));

import { AuthGate } from "../AuthGate";
import { LogoutButton } from "./LogoutButton";
import { authResume } from "./resume";
import { GROUP_HISTORY_REMOVED_LINE, groupHistoryNotRemoved, signOutErase } from "./groupHistoryErase";
import { freshState, type AppState } from "../state";
import { store as realStore } from "../store";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const signedIn = (stage: AppState["stage"]): AppState => Object.assign(freshState("p1"), { stage, s3: "idle", signedIn: true, authEmail: "member@example.invalid" });
const keyringDown = () => Promise.reject(new Error("the keychain did not answer"));

let el: HTMLDivElement;
let root: Root;
beforeEach(() => {
  el = document.createElement("div");
  document.body.appendChild(el);
  root = createRoot(el);
  calls.length = 0;
  logoutMock.mockClear();
  historyEraseMock.mockReset();
  historyEraseMock.mockImplementation(async () => {
    calls.push("historyErase");
  });
  signOutErase.set({ groupHistory: null, removedOnRetry: false });
  realStore.setState({ signedIn: true, authEmail: "member@example.invalid", toast: null });
});
afterEach(() => {
  act(() => root.unmount());
  el.remove();
});

const buttonNamed = (name: string, within: ParentNode = document.body) =>
  Array.from(within.querySelectorAll("button")).find((b) => (b.textContent ?? "").trim() === name);

describe("L3-WP08c sign-out removes sealed group history", () => {
  it("sign_out_erases_every_groups_sealed_history_after_the_revoke", async () => {
    await realStore.authLogout();
    expect(historyEraseMock).toHaveBeenCalledTimes(1);
    expect(historyEraseMock).toHaveBeenCalledWith(null);
    expect(calls.indexOf("logout")).toBeGreaterThanOrEqual(0);
    expect(calls.indexOf("logout")).toBeLessThan(calls.indexOf("historyErase"));
    expect(realStore.state.signedIn).toBe(false);
    expect(signOutErase.get().groupHistory).toBeNull();
  });

  it("a_failed_revoke_erases_no_group_history", async () => {
    logoutMock.mockImplementationOnce(async () => {
      throw new Error("auth: could not reach the authority");
    });
    // The revoke failed and the session is still live (second review round: that is now read).
    sessionLive.value = true;
    await expect(realStore.authLogout()).rejects.toThrow();
    sessionLive.value = false;
    expect(historyEraseMock).not.toHaveBeenCalled();
    expect(realStore.state.signedIn).toBe(true);
  });

  it("a_failed_erase_is_tried_once_more_then_reported_and_sign_out_stands", async () => {
    historyEraseMock.mockImplementation(keyringDown);
    await realStore.authLogout();
    expect(historyEraseMock).toHaveBeenCalledTimes(2);
    expect(realStore.state.signedIn).toBe(false);
    expect(signOutErase.get().groupHistory).toBe("the keychain did not answer");
    expect(realStore.state.toast).toBe(groupHistoryNotRemoved("the keychain did not answer"));
  });

  it("an_erase_that_works_on_the_second_try_reports_nothing", async () => {
    historyEraseMock.mockImplementationOnce(keyringDown);
    await realStore.authLogout();
    expect(historyEraseMock).toHaveBeenCalledTimes(2);
    expect(signOutErase.get().groupHistory).toBeNull();
    expect(realStore.state.toast).toBeNull();
  });

  it("a_build_with_no_sealed_store_has_nothing_to_report", async () => {
    historyEraseMock.mockImplementation(() => Promise.reject(new Unavailable("conversations", "historyErase", "no sealed store in this build")));
    await realStore.authLogout();
    expect(signOutErase.get().groupHistory).toBeNull();
    expect(realStore.state.toast).toBeNull();
    expect(realStore.state.signedIn).toBe(false);
  });

  it("the_sign_in_screen_says_history_was_not_removed_and_a_retry_removes_it", async () => {
    signOutErase.set({ groupHistory: "the keychain did not answer", removedOnRetry: false });
    realStore.setState({ signedIn: false });
    authResume.set({ authResume: "signedOut", ended: null });
    await act(async () => root.render(<AuthGate />));
    const alert = el.querySelector('[role="alert"]');
    expect(alert?.textContent).toContain(groupHistoryNotRemoved("the keychain did not answer"));
    const retry = buttonNamed("Try removing it again", el);
    expect(retry).toBeTruthy();
    await act(async () => retry!.click());
    expect(historyEraseMock).toHaveBeenCalledWith(null);
    expect(el.querySelector('[role="alert"]')).toBeNull();
    expect(el.querySelector('[data-testid="group-history-removed"]')?.textContent).toBe("Group chat history on this device is removed.");
  });

  it("a_retry_that_fails_keeps_the_notice_with_the_new_reason", async () => {
    signOutErase.set({ groupHistory: "the keychain did not answer", removedOnRetry: false });
    realStore.setState({ signedIn: false });
    authResume.set({ authResume: "signedOut", ended: null });
    historyEraseMock.mockImplementation(() => Promise.reject(new Error("the keychain is locked")));
    await act(async () => root.render(<AuthGate />));
    await act(async () => buttonNamed("Try removing it again", el)!.click());
    expect(el.querySelector('[role="alert"]')?.textContent).toContain(groupHistoryNotRemoved("the keychain is locked"));
  });

  it("the_sign_in_screen_shows_no_notice_when_nothing_failed", async () => {
    realStore.setState({ signedIn: false });
    authResume.set({ authResume: "signedOut", ended: null });
    await act(async () => root.render(<AuthGate />));
    expect(el.querySelector('[role="alert"]')).toBeNull();
    expect(el.querySelector('[data-testid="group-history-removed"]')).toBeNull();
  });
});

describe("L3-WP08c Log out asks first and says what is removed", () => {
  it("log_out_opens_a_question_that_says_group_history_on_this_device_is_removed", async () => {
    const spy = { setState: vi.fn(), save: vi.fn(), authLogout: vi.fn(async () => {}) };
    await act(async () => root.render(<LogoutButton store={spy} s={signedIn("done")} placement="app" />));
    await act(async () => buttonNamed("Log out", el)!.click());
    const dialog = document.querySelector('[role="dialog"]');
    expect(dialog).toBeTruthy();
    expect(dialog!.getAttribute("aria-modal")).toBe("true");
    expect(dialog!.textContent).toContain(GROUP_HISTORY_REMOVED_LINE);
    expect(GROUP_HISTORY_REMOVED_LINE).toContain("Group chat history kept on this device is removed");
    // Nothing is signed out by opening the question.
    expect(spy.authLogout).not.toHaveBeenCalled();
  });

  it("cancel_is_the_focused_choice_and_signs_nothing_out", async () => {
    const spy = { setState: vi.fn(), save: vi.fn(), authLogout: vi.fn(async () => {}) };
    await act(async () => root.render(<LogoutButton store={spy} s={signedIn("done")} placement="app" />));
    await act(async () => buttonNamed("Log out", el)!.click());
    const dialog = document.querySelector('[role="dialog"]')!;
    expect((document.activeElement?.textContent ?? "").trim()).toBe("Cancel");
    await act(async () => buttonNamed("Cancel", dialog)!.click());
    expect(document.querySelector('[role="dialog"]')).toBeNull();
    expect(spy.authLogout).not.toHaveBeenCalled();
    expect(spy.setState).not.toHaveBeenCalled();
  });

  it("escape_closes_the_question_and_signs_nothing_out", async () => {
    const spy = { setState: vi.fn(), save: vi.fn(), authLogout: vi.fn(async () => {}) };
    await act(async () => root.render(<LogoutButton store={spy} s={signedIn("done")} placement="app" />));
    await act(async () => buttonNamed("Log out", el)!.click());
    const dialog = document.querySelector('[role="dialog"]')!;
    await act(async () => {
      dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    });
    expect(document.querySelector('[role="dialog"]')).toBeNull();
    expect(spy.authLogout).not.toHaveBeenCalled();
  });

  it("confirming_signs_out_once", async () => {
    const spy = { setState: vi.fn(), save: vi.fn(), authLogout: vi.fn(async () => {}) };
    await act(async () => root.render(<LogoutButton store={spy} s={signedIn("done")} placement="app" />));
    await act(async () => buttonNamed("Log out", el)!.click());
    await act(async () => buttonNamed("Log out and remove", document.querySelector('[role="dialog"]')!)!.click());
    expect(spy.authLogout).toHaveBeenCalledTimes(1);
    expect(document.querySelector('[role="dialog"]')).toBeNull();
  });

  it("the_onboarding_log_out_asks_the_same_question", async () => {
    const spy = { setState: vi.fn(), save: vi.fn(), authLogout: vi.fn(async () => {}) };
    await act(async () => root.render(<LogoutButton store={spy} s={signedIn("s4")} placement="onboarding" />));
    await act(async () => buttonNamed("Log out", el)!.click());
    expect(document.querySelector('[role="dialog"]')?.textContent).toContain(GROUP_HISTORY_REMOVED_LINE);
    // The stage is not moved until the member confirms.
    expect(spy.setState).not.toHaveBeenCalled();
  });

  it("the_copy_has_no_dash_and_does_not_promise_more_than_the_erase_does", () => {
    for (const text of [GROUP_HISTORY_REMOVED_LINE, groupHistoryNotRemoved("x")]) {
      expect(text.includes("—")).toBe(false);
      expect(text.includes("–")).toBe(false);
    }
    // The erase is local: the line must not say other members lose anything.
    expect(GROUP_HISTORY_REMOVED_LINE).toContain("Other members keep their own copies");
  });
});
