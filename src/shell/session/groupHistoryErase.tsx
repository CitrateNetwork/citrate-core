// L3-WP08c (0.6.2): signing out removes the sealed group chat history kept on this device, and a
// removal that failed is said, not hidden.
//
// Data source (Rule 7): bridge.conversations.historyErase(null), the Rust `groups_history_erase`
// with no group: the key in the OS keyring goes first, then every sealed file under
// `<app data>/groups-history/` (lanes/l4/groups_history.rs). The call is made by
// `eraseAllGroupHistory` (shell/slices/groups.ts), which also empties the copy in memory and the
// 0.5.x plain copy, and lets appends already on their way land first.
//
// What this does not do: it removes nothing from other members' devices or from the relay, and
// the notice below lives in memory only (a restart after a failed removal shows no notice; the
// next sign-out tries again).
import { useState } from "react";
import { Unavailable } from "../../bridge/types";
import { createSlice } from "../slices/createSlice";
import { eraseAllGroupHistory } from "../slices/groups";

/** The line in the log-out question. */
export const GROUP_HISTORY_REMOVED_LINE =
  "Group chat history kept on this device is removed. It does not come back on this device when you sign in again. Other members keep their own copies.";

/** What the member is told when the removal failed. */
export const groupHistoryNotRemoved = (reason: string): string =>
  `You are logged out, but group chat history on this device was not removed (${reason}). It is still sealed on this device.`;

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
        Group chat history on this device is removed.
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
