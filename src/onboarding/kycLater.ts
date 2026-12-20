// CORE-ONBOARD-064 (owner decision 2026-12-20, KYC optional): the member chose "Later" for ID
// verification in the onboarding progress card.
//
// Only changes what the card offers ("Verify now" stays on offer, the step reads "later"); nothing
// is gated on it. Cleared when a verification starts, and at sign-out (it is one member's choice:
// sensitiveData.ts SIGN_OUT_CLEARED_KEYS). Kept in its own slice, outside AppState.
//
// Data source (Rule 7): the member's own choice on this device, kept in the L0 slice registry
// under citrate-core.v60.l3.kyclater. Fail closed: anything other than a saved `true` reads as
// "not chosen", so the card offers verification as the next step.
import { createSlice } from "../shell/slices/createSlice";
import { registerSlice } from "../shell/slices/registry";

export const KYC_LATER_STORAGE_KEY = "citrate-core.v60.l3.kyclater" as const;

export interface KycLaterState {
  later: boolean;
}

export const kycLaterSlice = registerSlice({
  id: "l3.kycLater",
  lane: "L3",
  slice: createSlice<KycLaterState>({ later: false }),
  persist: { scope: "device", keys: ["later"], storageKey: KYC_LATER_STORAGE_KEY },
});

if (kycLaterSlice.get().later !== true) kycLaterSlice.set({ later: false });

export function kycLater(): boolean {
  return kycLaterSlice.get().later === true;
}

export function setKycLater(later: boolean): void {
  kycLaterSlice.set({ later: later === true });
}

/** The choice, re-rendered when it changes. */
export function useKycLater(): boolean {
  return kycLaterSlice.use().later === true;
}
