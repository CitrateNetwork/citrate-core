// L3-WP19d (core#1754 follow-up): a sign-out whose erase of the saved sign-in is still owed.
//
// Core's `auth_logout` wipes its in-memory session first and can then fail to erase the sealed
// one (kit oidc.rs AuthManager::logout). The app holds no session at that point, so every caller
// shows the signed-out state, with a plain notice of what is still owed, and never a success
// message. Data source (Rule 7): bridge.auth.logout (the Rust `auth_logout`) and the L3 resume
// slice (./resume.ts) that the sign-in prompt already reads.
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { readFileSync } from "node:fs";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";

const statusMock = vi.fn(async () => ({ signedIn: false }));
const logoutMock = vi.fn(async () => {});
vi.mock("wagmi", async (orig) => ({
  ...(await orig<typeof import("wagmi")>()),
  useBlock: () => ({ data: undefined }),
}));
vi.mock("../../bridge", () => ({
  bindSimHost: () => {},
  bridge: {
    mode: "tauri",
    auth: {
      status: () => statusMock(),
      userinfo: async () => {
        throw new Error("auth: not signed in");
      },
      logout: () => logoutMock(),
    },
    custody: { status: async () => ({ unlocked: false, autolockMins: 30 }) },
    conversations: { commsLinkErase: async () => {} },
  },
}));
vi.mock("../networkCompat", () => ({ useNetworkLabel: () => "Citrate test network" }));

import { AuthGate } from "../AuthGate";
import { LogoutButton } from "./LogoutButton";
import { authResume } from "./resume";
import { ERASE_OWED_NOTICE, ERASE_UNRECORDED_NOTICE, SIGN_OUT_FAILED_NOTICE, signOutOwed, signOutToSwitchAccount } from "./signOut";
import { Onboarding } from "../../onboarding/Onboarding";
import { freshState, type AppState } from "../state";
import { store as realStore, type Store } from "../store";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const EMAIL = "member@example.invalid";
/** What core says when the vault cannot be opened for the erase. */
const LOCKED = "auth: custody vault locked or unavailable";
/** What core says when it could not note the owed erase for its next start either. */
const UNRECORDED =
  "auth: custody vault locked or unavailable, and the pending sign-out could not be recorded on this computer; unlock the vault and sign out again before closing the app";
const inertStore = new Proxy({}, { get: () => () => undefined }) as unknown as Store;
const textOf = (html: string) => html.replace(/<[^>]*>/g, " ").replace(/\s+/g, " ");
const signedIn = (stage: AppState["stage"]): AppState => Object.assign(freshState("p1"), { stage, s3: "idle", signedIn: true, authEmail: EMAIL });

/** Use an app-placed log-out control as the member does (L3-WP08c): open it, then confirm the
 *  question it asks. The question can render outside `el`, so the confirm is found in the document. */
async function logOutThrough(label: string): Promise<void> {
  const open = Array.from(el.querySelectorAll("button")).find((b) => b.getAttribute("data-logout") === "app");
  expect(open, "the log-out control is rendered").toBeTruthy();
  await act(async () => open!.click());
  const confirm = Array.from(document.querySelectorAll("button")).find((b) => b.textContent === `${label} and remove`);
  expect(confirm, "the log-out question offers its confirm").toBeTruthy();
  await act(async () => confirm!.click());
}

let el: HTMLDivElement;
let root: Root;
beforeEach(() => {
  el = document.createElement("div");
  document.body.appendChild(el);
  root = createRoot(el);
  logoutMock.mockReset();
  logoutMock.mockImplementation(async () => {});
  authResume.set({ authResume: "signedIn", ended: null });
  realStore.setState({ signedIn: true, authEmail: EMAIL, toast: null });
});
afterEach(() => {
  act(() => root.unmount());
  el.remove();
  authResume.set({ authResume: "signedOut", ended: null });
});

describe("L3-WP19d a sign-out whose erase is still owed", () => {
  it("the_two_notices_are_plain_and_say_what_is_owed", () => {
    expect(ERASE_OWED_NOTICE).toContain("You are signed out.");
    expect(ERASE_OWED_NOTICE).toContain("the next time it starts");
    expect(ERASE_UNRECORDED_NOTICE).toContain("You are signed out.");
    expect(ERASE_UNRECORDED_NOTICE).toContain("before you close the app");
    for (const t of [ERASE_OWED_NOTICE, ERASE_UNRECORDED_NOTICE]) {
      expect(t).not.toContain("—");
      expect(t.toLowerCase()).not.toContain("revoked");
    }
  });

  it("a_failure_is_read_as_owed_and_the_unrecorded_one_is_told_apart", () => {
    expect(signOutOwed(new Error(LOCKED))).toBe("eraseOwed");
    expect(signOutOwed(LOCKED)).toBe("eraseOwed");
    // Anything else is not core saying the erase is owed: the sign-out did not happen.
    expect(signOutOwed(new Error("internal: managed state unavailable"))).toBeNull();
    expect(signOutOwed(undefined)).toBeNull();
    expect(signOutOwed(new Error(UNRECORDED))).toBe("eraseUnrecorded");
    expect(signOutOwed(UNRECORDED)).toBe("eraseUnrecorded");
  });

  it("auth_logout_that_cannot_erase_still_ends_signed_out_and_says_what_is_owed", async () => {
    logoutMock.mockRejectedValueOnce(new Error(LOCKED));
    await expect(realStore.authLogout()).resolves.toBeUndefined();
    expect(logoutMock).toHaveBeenCalledTimes(1);
    expect(realStore.state.signedIn).toBe(false);
    expect(realStore.state.authEmail ?? null).toBeNull();
    expect(authResume.get()).toEqual({ authResume: "signedOut", ended: "eraseOwed" });
  });

  it("auth_logout_that_could_not_record_the_owed_erase_says_that", async () => {
    logoutMock.mockRejectedValueOnce(new Error(UNRECORDED));
    await realStore.authLogout();
    expect(realStore.state.signedIn).toBe(false);
    expect(authResume.get()).toEqual({ authResume: "signedOut", ended: "eraseUnrecorded" });
  });

  it("auth_logout_that_never_reached_the_sign_out_still_fails_and_changes_nothing", async () => {
    // The session remains live when the logout command never reached Core.
    statusMock.mockResolvedValueOnce({ signedIn: true });
    logoutMock.mockRejectedValueOnce(new Error("internal: managed state unavailable"));
    await expect(realStore.authLogout()).rejects.toThrow("managed state unavailable");
    expect(realStore.state.signedIn).toBe(true);
    expect(authResume.get()).toEqual({ authResume: "signedIn", ended: null });
  });

  it("a_clean_sign_out_owes_nothing", async () => {
    await realStore.authLogout();
    expect(authResume.get()).toEqual({ authResume: "signedOut", ended: null });
  });

  it("the_log_out_button_shows_no_failure_when_the_erase_is_owed", async () => {
    logoutMock.mockRejectedValueOnce(new Error(LOCKED));
    const s = signedIn("done");
    await act(async () => root.render(<LogoutButton store={realStore} s={s} placement="app" />));
    await logOutThrough("Log out");
    expect(el.textContent).not.toContain("Could not log out");
    expect(realStore.state.signedIn).toBe(false);
    expect(authResume.get().ended).toBe("eraseOwed");
  });

  it("the_sign_in_prompt_carries_the_notice", async () => {
    authResume.set({ authResume: "signedOut", ended: "eraseOwed" });
    await act(async () => root.render(<AuthGate />));
    expect(el.querySelector('[role="status"]')?.textContent).toBe(ERASE_OWED_NOTICE);
    expect(el.textContent).toContain("Sign in to continue");
    authResume.set({ authResume: "signedOut", ended: "eraseUnrecorded" });
    await act(async () => root.render(<AuthGate />));
    expect(el.querySelector('[role="status"]')?.textContent).toBe(ERASE_UNRECORDED_NOTICE);
  });

  it("the_onboarding_sign_in_step_carries_the_notice", () => {
    const s1 = Object.assign(freshState("p1"), { stage: "s1" as const });
    authResume.set({ authResume: "signedOut", ended: "eraseOwed" });
    expect(textOf(renderToStaticMarkup(<Onboarding store={inertStore} s={s1} />))).toContain(ERASE_OWED_NOTICE);
    authResume.set({ authResume: "signedOut", ended: "eraseUnrecorded" });
    expect(textOf(renderToStaticMarkup(<Onboarding store={inertStore} s={s1} />))).toContain(ERASE_UNRECORDED_NOTICE);
    // Nothing owed, nothing said; and the other reasons a resume ended belong to the launch gate.
    for (const ended of [null, "ended", "notUnlocked"] as const) {
      authResume.set({ authResume: "signedOut", ended });
      const t = textOf(renderToStaticMarkup(<Onboarding store={inertStore} s={s1} />));
      expect(t, String(ended)).not.toContain("You are signed out.");
    }
  });

  // Settings' "Sign out" is the shared log-out control (L3-WP08c), so it is driven here as
  // Settings renders it: it never says the sign-out failed when only the erase is owed.
  it("settings_says_signed_out_only_when_the_erase_was_done", async () => {
    const settingsControl = () => <LogoutButton store={realStore} s={signedIn("done")} placement="app" label="Sign out" />;
    await act(async () => root.render(settingsControl()));
    await logOutThrough("Sign out");
    expect(logoutMock).toHaveBeenCalledTimes(1);
    expect(realStore.state.signedIn).toBe(false);
    expect(authResume.get()).toEqual({ authResume: "signedOut", ended: null });
    expect(el.querySelector('[role="alert"]')).toBeNull();

    realStore.setState({ signedIn: true, authEmail: EMAIL });
    authResume.set({ authResume: "signedIn", ended: null });
    logoutMock.mockRejectedValueOnce(new Error(LOCKED));
    await act(async () => root.render(settingsControl()));
    await logOutThrough("Sign out");
    expect(realStore.state.signedIn).toBe(false);
    expect(authResume.get().ended).toBe("eraseOwed");
    expect(el.querySelector('[role="alert"]')).toBeNull();
  });

  it("settings_says_so_when_the_sign_out_itself_fails", async () => {
    // The session remains live when the logout command never reached Core.
    statusMock.mockResolvedValueOnce({ signedIn: true });
    logoutMock.mockRejectedValueOnce(new Error("internal: managed state unavailable"));
    await act(async () => root.render(<LogoutButton store={realStore} s={signedIn("done")} placement="app" label="Sign out" />));
    await logOutThrough("Sign out");
    expect(realStore.state.signedIn).toBe(true);
    expect(el.querySelector('[role="alert"]')?.textContent).toBe("Could not log out. Try again.");
  });

  it("switching_account_goes_to_the_sign_in_step_and_signs_out", async () => {
    const spy = { setState: vi.fn(), save: vi.fn(), toast: vi.fn(), authLogout: vi.fn(async () => {}) };
    await signOutToSwitchAccount(spy, { stage: "s3", s1: "done" });
    expect(spy.setState.mock.calls).toEqual([[{ stage: "s1", s1: "idle" }]]);
    expect(spy.setState.mock.invocationCallOrder[0]).toBeLessThan(spy.authLogout.mock.invocationCallOrder[0]);
    expect(spy.toast).not.toHaveBeenCalled();
  });

  it("a_failed_switch_returns_to_the_step_and_says_so", async () => {
    const spy = { setState: vi.fn(), save: vi.fn(), toast: vi.fn(), authLogout: vi.fn(async () => Promise.reject(new Error("boom"))) };
    await expect(signOutToSwitchAccount(spy, { stage: "s3", s1: "done" })).resolves.toBeUndefined();
    expect(spy.setState).toHaveBeenLastCalledWith({ stage: "s3", s1: "done" });
    expect(spy.toast.mock.calls).toEqual([[SIGN_OUT_FAILED_NOTICE]]);
  });

  it("a_switch_whose_erase_is_owed_lands_on_the_sign_in_step_with_the_notice", async () => {
    logoutMock.mockRejectedValueOnce(new Error(LOCKED));
    const toast = vi.fn();
    await signOutToSwitchAccount(
      { setState: (p) => realStore.setState(p), save: () => {}, toast, authLogout: () => realStore.authLogout() },
      { stage: "s3", s1: "done" },
    );
    expect(toast).not.toHaveBeenCalled();
    expect(realStore.state.signedIn).toBe(false);
    expect(authResume.get().ended).toBe("eraseOwed");
  });

  // Review of #1817: signOutOwed matches core's error text. The phrases it matches are read here
  // from both sources, so a change of wording in the kit fails this test until signOut.ts follows.
  it("the_matched_phrases_are_the_kits_own_words", () => {
    const kit = readFileSync("kit/src/oidc.rs", "utf8");
    const mine = readFileSync("src/shell/session/signOut.ts", "utf8");
    const custody = /const CUSTODY = "([^"]+)";/.exec(mine)?.[1];
    const unrecorded = /const UNRECORDED = "([^"]+)";/.exec(mine)?.[1];
    expect(custody, "signOut.ts declares CUSTODY").toBeTruthy();
    expect(unrecorded, "signOut.ts declares UNRECORDED").toBeTruthy();
    // The text core shows for a sign-out that could not erase (AuthError::Custody).
    const custodyText = /AuthError::Custody => "([^"]+)"/.exec(kit)?.[1];
    expect(custodyText, "kit oidc.rs has the Custody text").toBeTruthy();
    expect(custodyText).toContain(custody);
    expect(signOutOwed(custodyText)).toBe("eraseOwed");
    // The text for one that could not record the owed erase either (AuthError::SignOutNotRecorded,
    // added by core#1794). This PR is stacked under it: where the kit has the variant its text
    // must carry both phrases; a tree without the variant never sends that text.
    if (kit.includes("SignOutNotRecorded")) {
      const unrecordedText = /AuthError::SignOutNotRecorded => \{\s*"([^"]+)"/.exec(kit)?.[1];
      expect(unrecordedText, "kit oidc.rs has the SignOutNotRecorded text").toBeTruthy();
      expect(unrecordedText).toContain(custody);
      expect(unrecordedText).toContain(unrecorded);
      expect(signOutOwed(unrecordedText)).toBe("eraseUnrecorded");
      expect(UNRECORDED).toBe(unrecordedText);
    }
    // The fixtures of this file are those texts, not copies that could drift.
    expect(LOCKED).toBe(custodyText);
    expect(UNRECORDED).toContain(unrecorded);
  });

  it("no_caller_fires_a_sign_out_and_looks_away", () => {
    const settings = readFileSync("src/surfaces/Settings.tsx", "utf8");
    const onboarding = readFileSync("src/onboarding/Onboarding.tsx", "utf8");
    expect(settings).not.toContain("void store.authLogout()");
    expect(settings).toContain('<LogoutButton store={store} s={s} placement="app" label="Sign out" />');
    expect(settings).not.toContain("refresh token revoked at the authority and cleared from the vault");
    expect(onboarding).not.toContain("void store.authLogout();");
    expect(onboarding).toContain("signOutToSwitchAccount(store");
  });
});
