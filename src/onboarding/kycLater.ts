// CORE-ONBOARD-064 (owner decision 2026-12-20, KYC optional): the member chose "Later" for ID
// verification in the onboarding progress card.
//
// Only changes what the card offers ("Verify now" stays on offer, the step reads "later"); nothing
// is gated on it. Cleared when a verification starts, and at sign-out (it is one member's choice:
// sensitiveData.ts SIGN_OUT_CLEARED_KEYS). Kept in its own key, outside AppState.
//
// Data source (Rule 7): this device's localStorage key below, written only by the card's buttons.

import { useSyncExternalStore } from "react";

export const KYC_LATER_STORAGE_KEY = "citrate-core.v60.l3.kyclater" as const;

const listeners = new Set<() => void>();

function storage(): Storage | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

export function kycLater(): boolean {
  try {
    return storage()?.getItem(KYC_LATER_STORAGE_KEY) === "1";
  } catch {
    return false;
  }
}

export function setKycLater(later: boolean): void {
  try {
    const s = storage();
    if (later) s?.setItem(KYC_LATER_STORAGE_KEY, "1");
    else s?.removeItem(KYC_LATER_STORAGE_KEY);
  } catch {
    /* storage refused: the choice lasts this render only */
  }
  listeners.forEach((l) => l());
}

function subscribe(l: () => void): () => void {
  listeners.add(l);
  return () => listeners.delete(l);
}

/** The choice, re-rendered when it changes. */
export function useKycLater(): boolean {
  return useSyncExternalStore(subscribe, kycLater, () => false);
}
