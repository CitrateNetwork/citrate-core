// SETUP-BADGE-066 (Core 0.6.6, issue #1979): whether the membership setup badge is open as its
// compact card or folded to the badge.
//
// Data source (Rule 7): the member's own choice on this device, kept in the L0 slice registry
// under citrate-core.v60.l3.setupbadge. It is one member's choice, so sign-out clears it
// (sensitiveData.ts SIGN_OUT_CLEARED_KEYS) and the next member starts with the badge folded.
// Fail closed: anything other than a saved `true` reads as folded, so the badge never opens over
// the page unasked.
import { createSlice } from "../shell/slices/createSlice";
import { registerSlice } from "../shell/slices/registry";

export const SETUP_BADGE_STORAGE_KEY = "citrate-core.v60.l3.setupbadge" as const;

export interface SetupBadgeState {
  expanded: boolean;
}

export const setupBadgeSlice = registerSlice({
  id: "l3.setupBadge",
  lane: "L3",
  slice: createSlice<SetupBadgeState>({ expanded: false }),
  persist: { scope: "device", keys: ["expanded"], storageKey: SETUP_BADGE_STORAGE_KEY },
});

if (setupBadgeSlice.get().expanded !== true) setupBadgeSlice.set({ expanded: false });

export function setupBadgeExpanded(): boolean {
  return setupBadgeSlice.get().expanded === true;
}

export function setSetupBadgeExpanded(expanded: boolean): void {
  setupBadgeSlice.set({ expanded: expanded === true });
}

/** The choice, re-rendered when it changes. */
export function useSetupBadgeExpanded(): boolean {
  return setupBadgeSlice.use().expanded === true;
}
