// =====================================================================
// citrate-core: "the wallet was just read again" (UI-RECONCILE-066)
//
// store.refreshWallet() runs after a send, a member-account call settles, a starter-SALT payout,
// the Wallet's own timer and "Check again". Reads that sit beside the balance (the TOK1B node
// grant and its staked figure) listen here and read again at the same moment, so the page never
// shows a fresh balance next to a grant read minutes earlier. Nothing is sent anywhere.
// =====================================================================

type Listener = () => void;
const listeners = new Set<Listener>();

/** Called with every wallet refresh; returns the unsubscribe. */
export function onWalletRefreshed(cb: Listener): () => void {
  listeners.add(cb);
  return () => {
    listeners.delete(cb);
  };
}

/** store.refreshWallet() calls this once its read is folded. */
export function notifyWalletRefreshed(): void {
  for (const l of [...listeners]) {
    try {
      l();
    } catch {
      /* a listener's fault is its own */
    }
  }
}
