// L3-WP08 part a: the webview's keys tied to the signed-in member, and the sign-out step that
// clears them. The Rust side's inventory (partial downloads, logs, the sealed store, the sign-in
// session) is src-tauri/src/lanes/l3/data_hygiene.rs.
//
// Data source (Rule 7): this webview's own localStorage; nothing is read from or sent to Rust.
//
// Cleared at sign-out (each is written only while a member is signed in, or names their work):
//   - citrate.hermes.sidecarSession.v1  the agent session id and its in-flight call ids
//                                       (agent/sidecarProvider.ts)
//   - citrate.fl.roundDraft.v1          a Train together round draft (fl/roundDraft.ts)
//   - citrate.groups.hermesPosted.v1    ids of the agent's own group posts (groups/groupHermes.ts)
//   - citrate.groups.history.v1         0.5.x plain group history, if the one-time move into the
//                                       sealed store has not removed it yet (slices/groups.ts)
//   - citrate.hermes.chatHistory.v1     0.5.x plain chat history, same (slices/chatHistory.ts)
//   - citrate-core-join-funnel-v1       the join steps queued for consented telemetry
//                                       (privacy/joinFunnel.ts)
//   - citrate-core.v60.l3.inbox         the inbox items the member has read (notify/inboxSlice.ts);
//                                       the in-memory inbox is emptied too (resetMemberSlices)
//   - citrate-core.v60.l1.agent-profile the agent's name and avatar the member chose
//                                       (agent/agentProfile.ts)
//   - citrate-core.v60.l3.setupbadge    whether the member left the setup badge open
//                                       (onboarding/setupBadgePref.ts, SETUP-BADGE-066)
//   - citrate-core.v60.l3.orchard-pictures local visual overrides (shell/orchardPreferences.ts)
//   - citrate-core.v60.l4.group-labels member-chosen local group labels
//   - citrate-core.v60.l3.orchard-home private page, local notes and Top 8 choices
//   - citrate.membership.pending.v1       operation hash, account, network and timing for an unfinished mint
// Kept across sign-out:
//   - citrate-core-proto-v2             the app's saved state; store.save writes it after sign-out,
//                                       and it holds no account PII (state/l3.ts)
//   - citrate-core-netarchive-v1        previous networks' values; chain reads, re-made after a
//                                       switch (netScope.ts NET_READS), and its `.damaged-<at>` copies
//   - device UI choices with no account data: high-control mode, setup cards dismissed or snoozed,
//     the first-run HIC step seen, the default agent voice kept, the agent runtime chosen, the
//     chat's Simple or Advanced view (citrate-core.v60.l3.highcontrol, .l3.setup, .l3.first-run,
//     .l3.agentvoice, .l1.hermes-intent, .l4.chatview)
//
// Every key the webview source persists must be in one of these lists; sensitiveData.test.ts scans
// the source for them, so a new or renamed key fails the test until it is classified here.

import { MINT_PENDING_KEY } from "../../identity/mintRecovery";
import { resetMemberTokenSession } from "../../identity/memberTokenAuto";
import { createSlice } from "../slices/createSlice";
import { HOME_STORAGE_KEY, resetHome } from "../../surfaces/orchardHomeData";
import { GROUP_LABELS_KEY, resetGroupLabels } from "../groupLabels";
import { ORCHARD_STORAGE_KEY, resetLocalPictures } from "../orchardPreferences";
import { STORAGE_KEY } from "../state";
import { NET_ARCHIVE_KEY } from "../netScope";
import { JOIN_FUNNEL_STORAGE_KEY } from "../../privacy/joinFunnel";
import { LEGACY_PLAINTEXT_KEY } from "../slices/chatHistory";
import { AGENT_PROFILE_STORAGE_KEY, resetAgentProfile } from "../../agent/agentProfile";
import { HERMES_INTENT_STORAGE_KEY } from "../slices/agentRuntimeIntent";
import { inboxSlice } from "../../notify/inboxSlice";
import { KYC_LATER_STORAGE_KEY } from "../../onboarding/kycLater";
import { SETUP_BADGE_STORAGE_KEY } from "../../onboarding/setupBadgePref";

export const SIGN_OUT_CLEARED_KEYS: readonly string[] = [
  "citrate.hermes.sidecarSession.v1",
  "citrate.fl.roundDraft.v1",
  "citrate.groups.hermesPosted.v1",
  "citrate.groups.history.v1",
  LEGACY_PLAINTEXT_KEY,
  JOIN_FUNNEL_STORAGE_KEY,
  "citrate-core.v60.l3.inbox",
  AGENT_PROFILE_STORAGE_KEY,
  ORCHARD_STORAGE_KEY,
  GROUP_LABELS_KEY,
  HOME_STORAGE_KEY,
  KYC_LATER_STORAGE_KEY,
  SETUP_BADGE_STORAGE_KEY,
  MINT_PENDING_KEY,
];

// A single non-identifying bit survives only until removal has been verified.
// It is never interpreted as a list of storage keys supplied by the webview.
export const CLEANUP_KEY = "citrate-core.v60.l3.cleanup-pending";
export const memberCleanup = createSlice({ pending: false, recorded: false, unavailable: false });

export const KEPT_ACROSS_SIGN_OUT: readonly string[] = [
  CLEANUP_KEY,
  STORAGE_KEY,
  NET_ARCHIVE_KEY,
  "citrate-core.v60.l3.highcontrol",
  "citrate-core.v60.l3.setup",
  "citrate-core.v60.l3.first-run",
  "citrate-core.v60.l3.agentvoice",
  HERMES_INTENT_STORAGE_KEY,
  "citrate-core.v60.l4.chatview",
];

/** Kept by prefix: the network archive's damaged copies (netScope.ts). */
export const KEPT_PREFIXES: readonly string[] = [`${NET_ARCHIVE_KEY}.damaged-`];

/** Empty the in-memory state tied to the member that a cleared key backs. */
export function resetMemberSlices(): void {
  inboxSlice.set({ items: [], readIds: [] });
  resetAgentProfile();
  resetLocalPictures();
  resetGroupLabels();
  resetHome();
  resetMemberTokenSession();
}

export interface ClearResult {
  /** Keys that were present and are now removed. */
  cleared: string[];
  /** Keys the storage refused to remove. */
  failed: string[];
}

/** Remove every sign-out key from `storage` (the webview's localStorage by default). */
export function clearSignOutKeys(storage: Storage | null = defaultStorage()): ClearResult {
  const out: ClearResult = { cleared: [], failed: [] };
  if (!storage) return { cleared: [], failed: [...SIGN_OUT_CLEARED_KEYS] };
  for (const key of SIGN_OUT_CLEARED_KEYS) {
    try {
      if (storage.getItem(key) === null) continue;
      storage.removeItem(key);
      if (storage.getItem(key) === null) out.cleared.push(key);
      else out.failed.push(key);
    } catch {
      out.failed.push(key);
    }
  }
  return out;
}

function defaultStorage(): Storage | null {
  try {
    return typeof localStorage !== "undefined" ? localStorage : null;
  } catch {
    return null;
  }
}

/** Only after a confirmed sign-out. Keep the original scope until the cleanup
 * has finished so a retry cannot erase work from a later sign-in. */
export function clearMemberStorage(storage: Storage | null = defaultStorage()): boolean {
  const pending = (recorded: boolean) => {
    memberCleanup.set({ pending: true, recorded, unavailable: false });
    return false;
  };
  const mark = () => {
    if (!storage) return false;
    try {
      if (storage.getItem(CLEANUP_KEY) !== "1") storage.setItem(CLEANUP_KEY, "1");
      return storage.getItem(CLEANUP_KEY) === "1";
    } catch {
      return false;
    }
  };
  const recorded = mark();
  resetMemberSlices();
  if (!storage) return pending(false);
  const { failed } = clearSignOutKeys(storage);
  // The first marker write may have failed for lack of space.
  if (failed.length) return pending(recorded || mark());
  try {
    if (storage.getItem(CLEANUP_KEY) !== null) storage.removeItem(CLEANUP_KEY);
    if (storage.getItem(CLEANUP_KEY) !== null) return pending(true);
  } catch {
    return pending(recorded);
  }
  memberCleanup.set({ pending: false, recorded: false, unavailable: false });
  return true;
}

/** On launch or explicit retry. A normal expiry or failed unlock is not a logout. */
export function retryMemberCleanup(storage: Storage | null = defaultStorage()): boolean {
  if (memberCleanup.get().pending) return clearMemberStorage(storage);
  // Unknown is different from an owed erase. Retry the read before another
  // session can open. A refused read by itself must never erase the member's data.
  try {
    if (!storage) throw new Error("Storage unavailable");
    if (storage.getItem(CLEANUP_KEY) !== "1") {
      if (memberCleanup.get().unavailable) memberCleanup.set({ unavailable: false });
      return true;
    }
  } catch {
    memberCleanup.set({ unavailable: true });
    return false;
  }
  return clearMemberStorage(storage);
}
