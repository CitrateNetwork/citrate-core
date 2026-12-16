// @vitest-environment jsdom
// L3-WP08c, after review (0.6.2). Red first: written before the code.
//
// 1. A group history removal that failed, or an app that stopped between the end of the session
//    and the removal, is remembered on this device: the record is written BEFORE the session is
//    ended, and the next start finishes the removal before any history opens, and says so.
// 2. From the start of sign-out the groups slice is closed: nothing read from the relay is sealed.
// 3. Sealed group history belongs to the member who was signed in. A different member signing in
//    on this device starts with none of it; the same member signing back in (a session that ended
//    by itself) keeps it.
//
// Data sources (Rule 7): bridge.auth.logout / refresh / status (Rust `auth_*`), and
// bridge.conversations.historyRemovalBegin / Cancel / Settle, historyClaim and historyErase (Rust
// `groups_history_removal_*`, `groups_history_claim`, `groups_history_erase`). All spied here.
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const calls: string[] = [];
type Claim = "kept" | "removed_owed" | "removed_other_member";
const logoutMock = vi.fn(async () => {
  calls.push("logout");
});
const refreshMock = vi.fn(async (): Promise<unknown> => {
  calls.push("refresh");
  throw new Error("auth: no refresh token");
});
const statusMock = vi.fn(async (): Promise<unknown> => ({ signedIn: false }));
const historyEraseMock = vi.fn(async (_group: string | null) => {
  calls.push("historyErase");
});
const beginMock = vi.fn(async () => {
  calls.push("begin");
});
const cancelMock = vi.fn(async () => {
  calls.push("cancel");
});
const settleMock = vi.fn(async (): Promise<boolean> => {
  calls.push("settle");
  return false;
});
const claimMock = vi.fn(async (_member: string): Promise<Claim> => {
  calls.push("claim");
  return "kept";
});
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
      refresh: () => refreshMock(),
      userinfo: async () => {
        throw new Error("auth: not signed in");
      },
      logout: () => logoutMock(),
    },
    custody: { status: async () => ({ unlocked: false, autolockMins: 30 }) },
    conversations: {
      commsLinkErase: async () => {},
      historyErase: (group: string | null) => historyEraseMock(group),
      historyRemovalBegin: () => beginMock(),
      historyRemovalCancel: () => cancelMock(),
      historyRemovalSettle: () => settleMock(),
      historyClaim: (member: string) => claimMock(member),
    },
  },
}));
vi.mock("../networkCompat", () => ({ useNetworkLabel: () => "Citrate test network" }));

import { AuthGate } from "../AuthGate";
import { InvokeTimeout } from "../../bridge/tauri/invoke";
import { authResume } from "./resume";
import {
  GROUP_HISTORY_OTHER_MEMBER_REMOVED,
  GROUP_HISTORY_REMOVED_AT_START,
  forgetGroupHistoryClaim,
  groupHistoryNotRemoved,
  groupHistoryStaysClosed,
  settleOwedGroupHistoryRemoval,
  signOutErase,
} from "./groupHistoryErase";
import { groupHistoryOpen } from "../slices/groups";
import { store as realStore } from "../store";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const flush = () => new Promise((r) => setTimeout(r, 0));
const member = (sub: string | null) => ({ signedIn: true, sub, email: "member@example.invalid", tier: null, org: null, role: null, kycStatus: null });
/** Fold a signed-in status the way a claim read does. */
async function signInAs(sub: string | null) {
  statusMock.mockResolvedValueOnce(member(sub));
  await realStore.refreshAuth();
  await flush();
}

let el: HTMLDivElement;
let root: Root;
beforeEach(() => {
  el = document.createElement("div");
  document.body.appendChild(el);
  root = createRoot(el);
  calls.length = 0;
  for (const m of [logoutMock, refreshMock, statusMock, historyEraseMock, beginMock, cancelMock, settleMock, claimMock]) m.mockClear();
  logoutMock.mockImplementation(async () => {
    calls.push("logout");
  });
  historyEraseMock.mockImplementation(async () => {
    calls.push("historyErase");
  });
  beginMock.mockImplementation(async () => {
    calls.push("begin");
  });
  cancelMock.mockImplementation(async () => {
    calls.push("cancel");
  });
  settleMock.mockImplementation(async () => {
    calls.push("settle");
    return false;
  });
  claimMock.mockImplementation(async () => {
    calls.push("claim");
    return "kept";
  });
  // A one-time status answer a test queued and the code did not read is dropped, not handed on.
  statusMock.mockReset();
  statusMock.mockImplementation(async () => ({ signedIn: false }));
  forgetGroupHistoryClaim();
  signOutErase.set({ groupHistory: null, removedOnRetry: false });
  realStore.setState({ signedIn: true, authSub: "sub-a", authEmail: "member@example.invalid", toast: null });
});
afterEach(() => {
  act(() => root.unmount());
  el.remove();
});

const buttonNamed = (name: string) => Array.from(document.body.querySelectorAll("button")).find((b) => (b.textContent ?? "").trim() === name);
const toastText = (): string => JSON.stringify(realStore.state.toast ?? "");

describe("L3-WP08c a removal that is owed is remembered", () => {
  it("the_removal_is_recorded_before_the_session_is_ended", async () => {
    await realStore.authLogout();
    expect(calls.indexOf("begin")).toBeGreaterThanOrEqual(0);
    expect(calls.indexOf("begin")).toBeLessThan(calls.indexOf("logout"));
    expect(calls.indexOf("logout")).toBeLessThan(calls.indexOf("historyErase"));
    expect(cancelMock).not.toHaveBeenCalled();
  });

  it("a_sign_out_that_did_not_end_the_session_owes_nothing", async () => {
    logoutMock.mockImplementationOnce(async () => {
      throw new Error("auth: could not reach the authority");
    });
    // Second review round: the session is seen to be live before the removal is called off, and
    // the member's claim (not the cancel) opens the history again.
    statusMock.mockResolvedValueOnce(member("sub-a"));
    await expect(realStore.authLogout()).rejects.toThrow("could not reach the authority");
    await flush();
    expect(calls).toEqual(["begin", "cancel", "claim"]);
    expect(claimMock).toHaveBeenCalledWith("sub-a");
    expect(historyEraseMock).not.toHaveBeenCalled();
    expect(realStore.state.signedIn).toBe(true);
    expect(groupHistoryOpen()).toBe(true);
  });

  it("a_rejected_session_end_with_the_session_over_does_not_call_the_removal_off", async () => {
    // The session end reports a failure after the session was already ended on this device (a
    // timeout in the webview while Rust finishes, or a sealed session that could not be erased).
    logoutMock.mockImplementationOnce(async () => {
      calls.push("logout");
      throw new Error("auth: custody vault locked or unavailable");
    });
    statusMock.mockResolvedValueOnce({ signedIn: false });
    // L3-WP19d (core#1817): core's answer that only the erase is owed is a completed sign-out, so
    // the sign-out resolves; the removal runs once, at the end, as on a clean sign-out.
    await expect(realStore.authLogout()).resolves.toBeUndefined();
    expect(cancelMock).not.toHaveBeenCalled();
    expect(claimMock).not.toHaveBeenCalled();
    expect(calls).toEqual(["begin", "logout", "historyErase"]);
    expect(historyEraseMock).toHaveBeenCalledWith(null);
    expect(groupHistoryOpen()).toBe(false);
    expect(signOutErase.get().groupHistory).toBeNull();
  });

  it("a_rejected_session_end_with_the_session_over_says_when_the_removal_failed_too", async () => {
    logoutMock.mockImplementationOnce(async () => {
      throw new Error("auth: custody vault locked or unavailable");
    });
    statusMock.mockResolvedValueOnce({ signedIn: false });
    historyEraseMock.mockImplementation(() => Promise.reject(new Error("the keychain is locked")));
    await expect(realStore.authLogout()).resolves.toBeUndefined();
    expect(cancelMock).not.toHaveBeenCalled();
    expect(signOutErase.get().groupHistory).toBe("the keychain is locked");
    expect(groupHistoryOpen()).toBe(false);
  });

  it("a_rejected_session_end_whose_outcome_is_not_known_leaves_the_removal_owed", async () => {
    logoutMock.mockImplementationOnce(async () => {
      throw new Error("invoke timed out");
    });
    statusMock.mockRejectedValueOnce(new Error("invoke timed out"));
    await expect(realStore.authLogout()).rejects.toThrow("invoke timed out");
    expect(cancelMock).not.toHaveBeenCalled();
    expect(claimMock).not.toHaveBeenCalled();
    expect(historyEraseMock).not.toHaveBeenCalled();
    expect(calls).toEqual(["begin"]);
    expect(groupHistoryOpen()).toBe(false);
  });

  it("after_a_sign_out_that_was_called_off_the_store_decides_whether_the_history_opens", async () => {
    logoutMock.mockImplementationOnce(async () => {
      throw new Error("auth: could not reach the authority");
    });
    statusMock.mockResolvedValueOnce(member("sub-a"));
    // A removal owed since an earlier sign-out still cannot be finished: the claim is refused.
    claimMock.mockRejectedValueOnce(new Error("the keychain is locked"));
    await expect(realStore.authLogout()).rejects.toThrow("could not reach the authority");
    await flush();
    expect(calls).toEqual(["begin", "cancel"]);
    expect(claimMock).toHaveBeenCalledWith("sub-a");
    expect(groupHistoryOpen()).toBe(false);
    expect(toastText()).toContain(groupHistoryStaysClosed("the keychain is locked"));
    // And the next claim read tries again.
    await signInAs("sub-a");
    expect(claimMock).toHaveBeenCalledTimes(2);
    expect(groupHistoryOpen()).toBe(true);
  });

  it("a_removal_that_could_not_be_called_off_stays_owed_and_closed", async () => {
    logoutMock.mockImplementationOnce(async () => {
      throw new Error("auth: could not reach the authority");
    });
    statusMock.mockResolvedValueOnce(member("sub-a"));
    cancelMock.mockImplementationOnce(async () => {
      calls.push("cancel");
      throw new Error("the record could not be removed");
    });
    await expect(realStore.authLogout()).rejects.toThrow("could not reach the authority");
    await flush();
    expect(calls).toEqual(["begin", "cancel"]);
    expect(claimMock).not.toHaveBeenCalled();
    expect(groupHistoryOpen()).toBe(false);
  });

  it("a_record_that_could_not_be_written_does_not_stop_sign_out_or_the_removal", async () => {
    beginMock.mockImplementationOnce(async () => {
      throw new Error("the disk is full");
    });
    await realStore.authLogout();
    expect(logoutMock).toHaveBeenCalledTimes(1);
    expect(historyEraseMock).toHaveBeenCalledWith(null);
    expect(realStore.state.signedIn).toBe(false);
  });

  it("the_next_start_finishes_an_owed_removal_before_the_session_is_read", async () => {
    settleMock.mockImplementation(async () => {
      calls.push("settle");
      return true;
    });
    await realStore.resumeSession().catch(() => {});
    expect(calls.indexOf("settle")).toBeGreaterThanOrEqual(0);
    expect(calls.indexOf("settle")).toBeLessThan(calls.indexOf("refresh"));
    expect(signOutErase.get()).toEqual({ groupHistory: null, removedOnRetry: true });
  });

  it("the_sign_in_screen_says_an_owed_removal_was_finished_at_this_start", async () => {
    settleMock.mockResolvedValue(true);
    await settleOwedGroupHistoryRemoval();
    authResume.set({ authResume: "idle", ended: null });
    realStore.setState({ signedIn: false });
    await act(async () => root.render(<AuthGate />));
    expect(document.body.textContent).toContain(GROUP_HISTORY_REMOVED_AT_START);
    expect(document.body.querySelector('[role="alert"]')).toBeNull();
  });

  it("an_owed_removal_that_still_fails_at_the_next_start_is_said_with_a_retry", async () => {
    settleMock.mockRejectedValue(new Error("the keychain is locked"));
    await settleOwedGroupHistoryRemoval();
    expect(signOutErase.get().groupHistory).toBe("the keychain is locked");
    authResume.set({ authResume: "idle", ended: null });
    realStore.setState({ signedIn: false });
    await act(async () => root.render(<AuthGate />));
    const alert = document.body.querySelector('[role="alert"]');
    expect(alert?.textContent).toContain(groupHistoryNotRemoved("the keychain is locked"));
    const retry = buttonNamed("Try removing it again");
    expect(retry).toBeTruthy();
    await act(async () => {
      retry?.click();
      await flush();
    });
    expect(historyEraseMock).toHaveBeenCalledWith(null);
    expect(signOutErase.get()).toEqual({ groupHistory: null, removedOnRetry: true });
  });

  it("a_start_with_nothing_owed_says_nothing", async () => {
    await settleOwedGroupHistoryRemoval();
    expect(signOutErase.get()).toEqual({ groupHistory: null, removedOnRetry: false });
  });
});

describe("L3-WP08c nothing is sealed once sign-out began", () => {
  it("the_group_history_is_closed_before_the_session_is_ended", async () => {
    await signInAs("sub-a");
    expect(groupHistoryOpen()).toBe(true);
    let openAtLogout: boolean | null = null;
    logoutMock.mockImplementationOnce(async () => {
      openAtLogout = groupHistoryOpen();
    });
    await realStore.authLogout();
    expect(openAtLogout).toBe(false);
    expect(groupHistoryOpen()).toBe(false);
  });
});

describe("L3-WP08c sealed group history belongs to the member who was signed in", () => {
  it("a_member_signing_in_claims_the_history_once", async () => {
    await signInAs("sub-a");
    expect(claimMock).toHaveBeenCalledTimes(1);
    expect(claimMock).toHaveBeenCalledWith("sub-a");
    expect(groupHistoryOpen()).toBe(true);
    // Later claim reads for the same member (the entitlement poll) do not claim again.
    await signInAs("sub-a");
    await signInAs("sub-a");
    expect(claimMock).toHaveBeenCalledTimes(1);
    expect(realStore.state.toast).toBeNull();
  });

  it("the_history_is_closed_until_the_claim_is_answered", async () => {
    let answer: (c: Claim) => void = () => {};
    claimMock.mockImplementationOnce(() => new Promise<Claim>((r) => (answer = r)));
    statusMock.mockResolvedValueOnce(member("sub-a"));
    await realStore.refreshAuth();
    expect(realStore.state.signedIn).toBe(true);
    expect(groupHistoryOpen()).toBe(false);
    answer("kept");
    await flush();
    expect(groupHistoryOpen()).toBe(true);
  });

  it("a_different_member_signing_in_starts_without_the_previous_members_history", async () => {
    await signInAs("sub-a");
    claimMock.mockResolvedValueOnce("removed_other_member");
    await signInAs("sub-b");
    expect(claimMock).toHaveBeenLastCalledWith("sub-b");
    expect(toastText()).toContain(GROUP_HISTORY_OTHER_MEMBER_REMOVED);
    expect(groupHistoryOpen()).toBe(true);
  });

  it("the_same_member_signing_back_in_after_the_session_ended_by_itself_keeps_it", async () => {
    await signInAs("sub-a");
    // The session ended by itself: no sign-out, no removal.
    realStore.setState({ signedIn: false, authSub: null });
    forgetGroupHistoryClaim();
    await signInAs("sub-a");
    expect(claimMock).toHaveBeenCalledTimes(2);
    expect(historyEraseMock).not.toHaveBeenCalled();
    expect(beginMock).not.toHaveBeenCalled();
    expect(realStore.state.toast).toBeNull();
    expect(groupHistoryOpen()).toBe(true);
  });

  it("a_removal_owed_from_the_last_sign_out_and_finished_by_the_claim_is_said", async () => {
    claimMock.mockResolvedValueOnce("removed_owed");
    await signInAs("sub-a");
    expect(toastText()).toContain(GROUP_HISTORY_REMOVED_AT_START);
  });

  it("history_that_could_not_be_removed_stays_closed_and_the_next_claim_read_tries_again", async () => {
    claimMock.mockRejectedValueOnce(new Error("the keychain is locked"));
    await signInAs("sub-b");
    expect(groupHistoryOpen()).toBe(false);
    expect(toastText()).toContain(groupHistoryStaysClosed("the keychain is locked"));
    claimMock.mockResolvedValueOnce("removed_other_member");
    await signInAs("sub-b");
    expect(claimMock).toHaveBeenCalledTimes(2);
    expect(groupHistoryOpen()).toBe(true);
  });

  it("a_signed_in_status_with_no_member_opens_nothing", async () => {
    await signInAs(null);
    expect(claimMock).not.toHaveBeenCalled();
    expect(groupHistoryOpen()).toBe(false);
  });

  it("signing_out_then_in_claims_again", async () => {
    await signInAs("sub-a");
    await realStore.authLogout();
    await signInAs("sub-a");
    expect(claimMock).toHaveBeenCalledTimes(2);
    expect(groupHistoryOpen()).toBe(true);
  });

  it("the_copy_has_no_dash_and_says_only_what_happened", () => {
    for (const s of [GROUP_HISTORY_OTHER_MEMBER_REMOVED, GROUP_HISTORY_REMOVED_AT_START, groupHistoryStaysClosed("x")]) {
      expect(s).not.toMatch(/[–—]/);
      expect(s).not.toMatch(/everywhere|all devices|other members' devices are/i);
    }
  });
});

// Lead rule (0.6.2): core's own answer that it ended the session and only the erase of the saved
// sign-in is still owed (kit oidc.rs AuthError::Custody; with core#1794 also the variant whose
// owed erase could not be noted) is a COMPLETED sign-out for group history. The removal runs and
// stays owed if it fails; it is never called off, whatever the status read says. Only a rejection
// that is not that answer may call it off (the tests above). These tests hold with core#1817 too,
// where authLogout resolves on that answer instead of rejecting.
const OWED_TEXT = "auth: custody vault locked or unavailable";
const OWED_UNRECORDED_TEXT =
  "auth: custody vault locked or unavailable, and the pending sign-out could not be recorded on this computer; unlock the vault and sign out again before closing the app";

describe("L3-WP08c a sign-out whose erase core still owes is a completed sign-out", () => {
  it("the_removal_runs_and_is_not_called_off_even_when_the_status_reads_signed_in", async () => {
    logoutMock.mockImplementationOnce(async () => {
      calls.push("logout");
      throw new Error(OWED_TEXT);
    });
    statusMock.mockImplementation(async () => member("sub-a"));
    await realStore.authLogout().catch(() => {});
    await flush();
    expect(cancelMock).not.toHaveBeenCalled();
    expect(claimMock).not.toHaveBeenCalled();
    expect(historyEraseMock).toHaveBeenCalledWith(null);
    expect(calls.indexOf("begin")).toBeLessThan(calls.indexOf("logout"));
    expect(calls.indexOf("logout")).toBeLessThan(calls.indexOf("historyErase"));
    expect(groupHistoryOpen()).toBe(false);
  });

  it("the_removal_runs_when_core_could_not_note_its_owed_erase_and_the_status_cannot_be_read", async () => {
    logoutMock.mockImplementationOnce(async () => {
      throw new Error(OWED_UNRECORDED_TEXT);
    });
    statusMock.mockImplementation(async () => {
      throw new Error("invoke timed out");
    });
    await realStore.authLogout().catch(() => {});
    await flush();
    expect(cancelMock).not.toHaveBeenCalled();
    expect(claimMock).not.toHaveBeenCalled();
    expect(historyEraseMock).toHaveBeenCalledWith(null);
    expect(groupHistoryOpen()).toBe(false);
  });

  it("a_removal_that_fails_after_such_a_sign_out_stays_owed_and_is_said", async () => {
    logoutMock.mockImplementationOnce(async () => {
      throw new Error(OWED_TEXT);
    });
    statusMock.mockImplementation(async () => member("sub-a"));
    historyEraseMock.mockImplementation(() => Promise.reject(new Error("the keychain is locked")));
    await realStore.authLogout().catch(() => {});
    await flush();
    expect(cancelMock).not.toHaveBeenCalled();
    expect(claimMock).not.toHaveBeenCalled();
    expect(signOutErase.get().groupHistory).toBe("the keychain is locked");
    expect(groupHistoryOpen()).toBe(false);
  });

  // Lead rule, with core#1817: the sign-out resolves into the signed-out state, the sign-in prompt
  // says the erase is owed, and the group history removal runs exactly once.
  it("an_owed_erase_ends_signed_out_with_the_notice_and_removes_the_history_once", async () => {
    for (const [text, ended] of [
      [OWED_TEXT, "eraseOwed"],
      [OWED_UNRECORDED_TEXT, "eraseUnrecorded"],
    ] as const) {
      calls.length = 0;
      historyEraseMock.mockClear();
      realStore.setState({ signedIn: true, authSub: "sub-a", authEmail: "member@example.invalid" });
      authResume.set({ authResume: "signedIn", ended: null });
      logoutMock.mockImplementationOnce(async () => {
        calls.push("logout");
        throw new Error(text);
      });
      statusMock.mockImplementation(async () => member("sub-a"));
      await expect(realStore.authLogout()).resolves.toBeUndefined();
      await flush();
      expect(realStore.state.signedIn, ended).toBe(false);
      expect(authResume.get(), ended).toEqual({ authResume: "signedOut", ended });
      expect(historyEraseMock, ended).toHaveBeenCalledTimes(1);
      expect(calls, ended).toEqual(["begin", "logout", "historyErase"]);
      expect(cancelMock, ended).not.toHaveBeenCalled();
      expect(claimMock, ended).not.toHaveBeenCalled();
      expect(groupHistoryOpen(), ended).toBe(false);
    }
  });

  it("the_words_matched_are_the_kits_own", () => {
    const kit = readFileSync("kit/src/oidc.rs", "utf8");
    // One matcher decides for both the sign-in prompt and group history: signOutOwed (signOut.ts).
    const mine = readFileSync("src/shell/session/signOut.ts", "utf8");
    const quoted = (src: string, lead: string): string | null => {
      const at = src.indexOf(lead);
      if (at < 0) return null;
      const from = at + lead.length;
      const end = src.indexOf('"', from);
      return end < 0 ? null : src.slice(from, end);
    };
    const phrase = quoted(mine, 'const CUSTODY = "');
    expect(phrase, "signOut.ts declares CUSTODY").toBeTruthy();
    expect(readFileSync("src/shell/session/groupHistoryErase.tsx", "utf8")).not.toContain("custody vault locked");
    const custodyText = quoted(kit, 'AuthError::Custody => "');
    expect(custodyText, "kit oidc.rs has the Custody text").toBeTruthy();
    expect(custodyText).toBe(OWED_TEXT);
    expect(OWED_TEXT).toContain(phrase ?? "\u0000");
    expect(OWED_UNRECORDED_TEXT).toContain(phrase ?? "\u0000");
    // core#1794 adds the second text; where the kit has it, the fixture above is that text.
    if (kit.includes("SignOutNotRecorded")) expect(kit).toContain(OWED_UNRECORDED_TEXT);
  });
});

// Third review round (hardening): which rejections may call the removal off.
describe("L3-WP08c a session end whose outcome is not known calls nothing off", () => {
  it("a_webview_timeout_leaves_the_removal_owed_whatever_the_status_says", async () => {
    // The webview stops waiting; the work in core goes on and may still end the session.
    logoutMock.mockImplementationOnce(async () => {
      calls.push("logout");
      throw new InvokeTimeout("auth_logout", 12000);
    });
    statusMock.mockImplementation(async () => member("sub-a"));
    await realStore.authLogout().catch(() => {});
    await flush();
    expect(cancelMock).not.toHaveBeenCalled();
    expect(claimMock).not.toHaveBeenCalled();
    expect(historyEraseMock).not.toHaveBeenCalled();
    expect(calls).toEqual(["begin", "logout"]);
    expect(groupHistoryOpen()).toBe(false);
  });

  it("another_rejection_with_the_session_seen_over_runs_the_removal", async () => {
    logoutMock.mockImplementationOnce(async () => {
      calls.push("logout");
      throw new Error("auth: could not reach the authority");
    });
    statusMock.mockImplementation(async () => ({ signedIn: false }));
    await realStore.authLogout().catch(() => {});
    await flush();
    expect(cancelMock).not.toHaveBeenCalled();
    expect(claimMock).not.toHaveBeenCalled();
    expect(historyEraseMock).toHaveBeenCalledWith(null);
    expect(calls).toEqual(["begin", "logout", "historyErase"]);
    expect(groupHistoryOpen()).toBe(false);
  });

  it("a_rejection_that_only_mentions_custody_is_not_an_owed_erase", async () => {
    logoutMock.mockImplementationOnce(async () => {
      calls.push("logout");
      throw new Error("auth: custody unlock was refused");
    });
    statusMock.mockImplementation(async () => member("sub-a"));
    await realStore.authLogout().catch(() => {});
    await flush();
    expect(historyEraseMock).not.toHaveBeenCalled();
    expect(calls).toEqual(["begin", "logout", "cancel", "claim"]);
  });
});
