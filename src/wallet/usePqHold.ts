// =====================================================================
// citrate-core: SEND-FIX2 (0.6.2): the Wallet's hook for a held send
//
// While a hold on new sends is shown, the Wallet asks core to settle it on a timer and at the
// moment it is due to end, and the member can ask at once ("Check again"). Each ask is one
// store.refreshWallet(): its pq_call_account read is where core settles earlier calls
// (pq_call.rs `account_hold`), so the hold ends with no other surface involved. The first read
// is the Wallet's own on mount.
//
// Data source (Rule 7): AppState.pqUnresolved, netKey and pqAddr (folded from pq_call_account).
// =====================================================================
import { useCallback, useEffect, useState } from "react";
import { PQ_HOLD_CHECK_MS, holdEndsAtMs, holdHere, type PqHold } from "./pqHold";

export interface PqHoldView {
  /** The hold that keeps the Send form closed right now, or null. */
  hold: PqHold | null;
  /** The clock the hold was judged at. */
  now: number;
  /** A "Check again" read is under way. */
  checking: boolean;
  /** Ask core now. */
  checkAgain: () => void;
}

export function usePqHold(
  store: { refreshWallet: () => Promise<void> },
  s: { pqUnresolved: PqHold | null; netKey: string; pqAddr: string },
  enabled: boolean,
): PqHoldView {
  const [now, setNow] = useState(() => Date.now());
  const [checking, setChecking] = useState(false);
  const held = enabled ? s.pqUnresolved : null;
  const endsAt = held ? holdEndsAtMs(held) : 0;
  const hash = held?.hash ?? "";

  useEffect(() => {
    if (!hash) return;
    // A hold that has just arrived is judged, and its end worded, from the present moment.
    setNow(Date.now());
    const ask = () => {
      setNow(Date.now());
      void store.refreshWallet().catch(() => undefined);
    };
    const every = setInterval(ask, PQ_HOLD_CHECK_MS);
    // At the stated end the form opens again (holdHere) and core is asked once more.
    const untilEnd = endsAt - Date.now();
    const atEnd = untilEnd > 0 ? setTimeout(ask, untilEnd + 250) : undefined;
    return () => {
      clearInterval(every);
      if (atEnd !== undefined) clearTimeout(atEnd);
    };
  }, [store, hash, endsAt]);

  const checkAgain = useCallback(() => {
    setChecking(true);
    void store
      .refreshWallet()
      .catch(() => undefined)
      .finally(() => {
        setChecking(false);
        setNow(Date.now());
      });
  }, [store]);

  return { hold: holdHere(held, { net: s.netKey, account: s.pqAddr }, now), now, checking, checkAgain };
}
