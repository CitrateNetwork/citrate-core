// =====================================================================
// citrate-core: high-control mode (lanes/L3_SHELL_ONBOARDING_NAV_NOTIFY.md 3.1, L3-WP10 step 1,
// built in L3-WP11 because the shell header reads it)
//
// One device-scoped preference, off by default. Advanced tabs and high-control-only setup cards
// show only while it is on. Data source (Rule 7): the member's own choice on this device, kept
// in the L0 slice registry under citrate-core.v60.l3.highcontrol. Fail closed: anything other
// than a saved `true` reads as off. The toggle itself lands with L3-WP10 (Settings › App and the
// account menu); until then the mode stays off.
// =====================================================================
import { createSlice } from "./slices/createSlice";
import { registerSlice } from "./slices/registry";

export interface HighControlState {
  on: boolean;
}

export const highControlSlice = registerSlice({
  id: "l3.highControl",
  lane: "L3",
  slice: createSlice<HighControlState>({ on: false }),
  persist: { scope: "device", keys: ["on"], storageKey: "citrate-core.v60.l3.highcontrol" },
});

// The registry restores a saved value of the same JSON kind; still require a real `true`.
if (highControlSlice.get().on !== true) highControlSlice.set({ on: false });

/** Whether high-control mode is on (read once, outside React). */
export function highControl(): boolean {
  return highControlSlice.get().on === true;
}

/** Turn high-control mode on or off. Only a real boolean `true` turns it on. */
export function setHighControl(on: boolean): void {
  highControlSlice.set({ on: on === true });
}

/** React hook: re-renders when the mode changes. */
export function useHighControl(): boolean {
  return highControlSlice.use().on === true;
}
