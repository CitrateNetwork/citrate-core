// =====================================================================
// citrate-core: first run, sign in then the control level then the app (L3-WP01 part a;
// lanes/L3_SHELL_ONBOARDING_NAV_NOTIFY.md L3-WP01, AR-E4.1, F-11)
//
// The wizard's S2..S7 are setup cards now (L3-WP05/WP06); after sign-in the member enters the app
// and the node keeps starting in the background (store.start autostart), so nothing waits on peers.
// The control-level step shows once, in the shell, while core's setup answer is unanswered.
// Data sources (Rule 7): core's setup answer through the control-level card's slice
// (hic_default_get, src/setup/cards/controlLevel.tsx); "seen" is this device's own record in the
// l3.firstRun slice (device scope), so "Not now" is respected and the card remains.
// =====================================================================
import { createSlice } from "../shell/slices/createSlice";
import { registerSlice } from "../shell/slices/registry";
import type { ControlLevelState } from "../setup/cards/controlLevel";

export const FIRST_RUN_STAGES: readonly [string, string][] = [
  ["s1", "Sign in"],
  ["hic", "Control level"],
];

/** Where the control-level step lands: agent chat (the four-place lift redirects it). */
export const FIRST_RUN_LANDING = "hermes/chat";

export interface FirstRunState {
  hicStepSeen: boolean;
}

export const firstRunSlice = registerSlice({
  id: "l3.firstRun",
  lane: "L3",
  slice: createSlice<FirstRunState>({ hicStepSeen: false }),
  persist: { scope: "device", keys: ["hicStepSeen"], storageKey: "citrate-core.v60.l3.first-run" },
});

// The registry checks only the JSON kind of a restored value.
if (typeof firstRunSlice.get().hicStepSeen !== "boolean") firstRunSlice.set({ hicStepSeen: false });

/** True while core says the level is unanswered and this device has not shown the step yet. A
 *  level core cannot read (not read yet, unreadable, damaged store) never holds the member. */
export function needsHicStep(cl: ControlLevelState, fr: FirstRunState): boolean {
  const v = cl.view;
  return !fr.hicStepSeen && cl.error == null && v != null && !v.answered && !v.loadError;
}

/** The step is done (answered or "Not now"): record it and open agent chat. */
export function finishHicStep(store: { go(route: string): void }): void {
  firstRunSlice.set({ hicStepSeen: true });
  store.go(FIRST_RUN_LANDING);
}
