// L3-WP08c (0.6.2): signing out removes the sealed group chat history kept on this device, and a
// removal that failed is said, not hidden.
//
// Data source (Rule 7): bridge.conversations.historyErase(null), the Rust `groups_history_erase`
// with no group: the key in the OS keyring goes first, then every sealed file under
// `<app data>/groups-history/` (lanes/l4/groups_history.rs). The call is made by
// `eraseAllGroupHistory` (shell/slices/groups.ts), which also empties the copy in memory and the
// 0.5.x plain copy, and lets appends already on their way land first.
//
// After review (0.6.2), with L4-WP08g underneath:
// - The removal is recorded on disk BEFORE the session is ended (`beginSignOutGroupHistoryRemoval`)
//   and the record is cleared only when the key and every file are seen to be gone. A removal that
//   failed, or an app that stopped part way, is finished at the next start before the session is
//   read (`settleOwedGroupHistoryRemoval`), and the sign-in screen says so. Until it is done the
//   store refuses every read and write.
// - From the start of sign-out the groups slice is closed: nothing read from the relay is kept or
//   sealed.
// - The history belongs to the member who was signed in (`claimGroupHistoryAtSignIn`): a different
//   member signing in on this device starts with none of it (it is removed before the board
//   opens); the same member signing back in after a session that ended by itself keeps it.
//
// - Second review round: a session end that is reported as failed calls the removal off only when
//   the session is then seen to be live. When the session is over the removal runs; when that
//   cannot be told the removal stays owed. A removal owed since an earlier sign-out is never
//   called off.
//
// - Lead rule: core's own answer that it ended the session and only its erase of the saved sign-in
//   is owed (`signOutEndedWithEraseOwed`) is a completed sign-out here. The removal runs, and stays
//   owed if it fails; it is never called off, whatever a status read says.
// - A webview timeout of the session end is "not known": the removal stays owed and nothing is
//   called off, whatever a status read says.
//
// What this does not do: it removes nothing from other members' devices or from the relay. A
// session that ends by itself removes nothing at that moment. History sealed by a build before
// this one names no member and goes to the first member who signs in. If both the record and the
// removal fail in one sign-out, only the notice in memory says so.
import { useState } from "react";
import { Unavailable } from "../../bridge/types";
import { createSlice } from "../slices/createSlice";
import {
  beginGroupHistoryRemoval,
  cancelGroupHistoryRemoval,
  claimGroupHistory,
  closeGroupHistory,
  eraseAllGroupHistory,
  settleGroupHistoryRemoval,
} from "../slices/groups";

/** The line in the log-out question. */
export const GROUP_HISTORY_REMOVED_LINE =
  "Group chat history kept on this device is removed. It does not come back on this device when you sign in again. Other members keep their own copies.";

/** What the member is told when the removal failed. */
export const groupHistoryNotRemoved = (reason: string): string =>
  `You are logged out, but group chat history on this device was not removed (${reason}). It is still sealed on this device.`;

/** Said when a removal owed from an earlier sign-out was finished at this start. */
export const GROUP_HISTORY_REMOVED_AT_START = "Group chat history on this device is removed.";

/** Said to a member who signs in after a different member used this device. */
export const GROUP_HISTORY_OTHER_MEMBER_REMOVED =
  "Group chat history left on this device by another member was removed. Yours starts now.";

/** Said when history from an earlier session could not be removed, so group chat stays closed. */
export const groupHistoryStaysClosed = (reason: string): string =>
  `Group chat on this device stays closed: history from an earlier session could not be removed (${reason}). It is tried again while you are signed in.`;

export interface SignOutEraseState {
  /** Why the last sign-out could not remove the sealed group history, or null. */
  groupHistory: string | null;
  /** A retry from the sign-in screen removed it. */
  removedOnRetry: boolean;
}

export const signOutErase = createSlice<SignOutEraseState>({ groupHistory: null, removedOnRetry: false });

const reasonOf = (e: unknown): string => (e instanceof Error ? e.message : typeof e === "string" ? e : String(e));

/** Erase, trying once more after a failure. Null when the history is gone (or this build keeps
 *  none on disk), else the reason of the last failure. */
async function eraseTwice(): Promise<string | null> {
  let reason = "";
  for (let attempt = 0; attempt < 2; attempt++) {
    try {
      await eraseAllGroupHistory();
      return null;
    } catch (e) {
      // No sealed store in this build (the browser preview): nothing was kept on disk.
      if (e instanceof Unavailable) return null;
      reason = reasonOf(e);
    }
  }
  return reason;
}

/** The words of core's answer that it ended the session and could not erase the saved sign-in
 *  (kit oidc.rs AuthError::Custody; core#1794 adds a variant that carries the same words). The
 *  same words `signOutOwed` matches in core#1817; once both are in, that one decides. */
const OWED_ERASE = "custody vault locked or unavailable";

/** Whether a rejected bridge.auth.logout() is core's own answer that the session was ended on this
 *  device and only the erase of the saved sign-in is still owed. Such a sign-out is complete for
 *  group history: its removal is never called off. */
export function signOutEndedWithEraseOwed(err: unknown): boolean {
  const msg = err instanceof Error ? err.message : typeof err === "string" ? err : "";
  return msg.includes(OWED_ERASE);
}

/** Sign-out, before the session is ended: close the group history and record on disk that it is
 *  to be removed. Never throws: sign-out goes on, and the removal is still tried. */
export async function beginSignOutGroupHistoryRemoval(): Promise<void> {
  claimedFor = null;
  claiming = null;
  try {
    await beginGroupHistoryRemoval();
  } catch {
    /* the record could not be written; the history is closed and the removal below still runs */
  }
}

/** Ending the session failed and the session is SEEN to be live (the caller read the status): the
 *  records this sign-out wrote are cleared, and the history is claimed again for the member. The
 *  store's answer to that claim opens it, or keeps it closed when a removal owed since an earlier
 *  sign-out is still not done. Never throws. */
export async function cancelSignOutGroupHistoryRemoval(member: string | null, notice: (text: string) => void): Promise<void> {
  try {
    await cancelGroupHistoryRemoval();
  } catch {
    // The record stays, the history stays closed, and the next start or claim finishes the removal.
    return;
  }
  claimGroupHistoryAtSignIn(member, notice);
}

/** The app start, before the sealed session is read: finish a removal that is owed and say so on
 *  the sign-in screen; one that still fails is said there with a retry. Never throws. */
export async function settleOwedGroupHistoryRemoval(): Promise<void> {
  try {
    if (await settleGroupHistoryRemoval()) signOutErase.set({ groupHistory: null, removedOnRetry: true });
  } catch (e) {
    signOutErase.set({ groupHistory: reasonOf(e), removedOnRetry: false });
  }
}

/** The member the group history is open for in this run of the app, or null. */
let claimedFor: string | null = null;
/** The member a claim is being answered for. */
let claiming: string | null = null;
/** The last failure said, so a claim that keeps failing is said once. */
let lastClaimFailure: string | null = null;

/** A new run of the app, or a test: no member has claimed. */
export function forgetGroupHistoryClaim(): void {
  claimedFor = null;
  claiming = null;
  lastClaimFailure = null;
}

/** A signed-in claim was folded. Synchronously closes the group history unless it is already open
 *  for this member, then claims it: the store removes what belonged to another member (or what an
 *  earlier sign-out still owed) before anything opens. `member` is the authority subject; with
 *  none, the history stays closed. `notice` tells the member what was removed or why it is closed. */
export function claimGroupHistoryAtSignIn(member: string | null, notice: (text: string) => void): void {
  if (!member) {
    claimedFor = null;
    claiming = null;
    closeGroupHistory();
    return;
  }
  if (claimedFor === member || claiming === member) return;
  claimedFor = null;
  claiming = member;
  // claimGroupHistory closes the history before its first await.
  void claimGroupHistory(member).then(
    (claim) => {
      if (claiming !== member) return;
      claiming = null;
      claimedFor = member;
      lastClaimFailure = null;
      if (claim === "kept") return;
      signOutErase.set({ groupHistory: null, removedOnRetry: false });
      notice(claim === "removed_other_member" ? GROUP_HISTORY_OTHER_MEMBER_REMOVED : GROUP_HISTORY_REMOVED_AT_START);
    },
    (e: unknown) => {
      if (claiming !== member) return;
      claiming = null;
      const reason = reasonOf(e);
      if (reason !== lastClaimFailure) notice(groupHistoryStaysClosed(reason));
      lastClaimFailure = reason;
    },
  );
}

/** Sign-out: remove the sealed group history. Never throws: sign-out stands either way. Returns
 *  the reason when the history could not be removed, else null. */
export async function eraseGroupHistoryAtSignOut(): Promise<string | null> {
  const reason = await eraseTwice();
  signOutErase.set({ groupHistory: reason, removedOnRetry: false });
  return reason;
}

/** The member asked to try the removal again from the sign-in screen. */
export async function retryGroupHistoryErase(): Promise<void> {
  const reason = await eraseTwice();
  signOutErase.set({ groupHistory: reason, removedOnRetry: reason === null });
}

/** On the sign-in screen: the last sign-out could not remove the sealed group history. Says so,
 *  with the reason, and offers the removal again. Renders nothing when there is nothing to say. */
export function SignOutEraseNotice() {
  const st = signOutErase.use();
  const [busy, setBusy] = useState(false);
  if (st.groupHistory === null) {
    return st.removedOnRetry ? (
      <div role="status" data-testid="group-history-removed" style={{ fontSize: 12.5, color: "var(--tx-2)", maxWidth: 460 }}>
        {GROUP_HISTORY_REMOVED_AT_START}
      </div>
    ) : null;
  }
  const retry = async () => {
    setBusy(true);
    try {
      await retryGroupHistoryErase();
    } finally {
      setBusy(false);
    }
  };
  return (
    <div role="alert" style={{ display: "flex", flexDirection: "column", alignItems: "center", gap: 8, maxWidth: 460, fontSize: 12.5, lineHeight: 1.5, color: "var(--danger)" }}>
      <span>{groupHistoryNotRemoved(st.groupHistory)}</span>
      <button type="button" className="btn btn-ghost btn-sm" disabled={busy} onClick={() => void retry()}>
        Try removing it again
      </button>
    </div>
  );
}
