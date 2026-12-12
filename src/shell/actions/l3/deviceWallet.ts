// 0.6.0 (release blocker found on a fresh install of the RC): provision THIS device's custody wallet
// with no user action. The wallet used to be minted only inside Store.linkWallet(), reached from the
// membership checkout, the Node activation card and the checkout guards. Membership is optional (on
// TOK1B it is the STARK mint card), so a member who skipped it had no wallet, and the comms identity
// and every wallet read failed "wallet: no wallet stored". Called once per launch (Store.start, after
// the device-bound unlock), on entering onboarding S4 (Store.setState) and before a wallet link.
//
// Data source (Rule 7): the custody vault, through bridge.wallet.ensureReady → the Tauri command
// wallet_ensure_ready (src-tauri/src/provisioning.rs): device-bound auto-unlock (auto keyring
// passphrase, no user passphrase; security boundary = the OS login), then mint the wallet only if
// none is stored. Idempotent: an existing wallet is read back (created:false), never replaced, and
// the Rust side serializes provisioning so overlapping calls cannot mint twice. Only the public
// address crosses the bridge. It signs nothing and opens no ceremony; linking the wallet to the
// identity stays its own explicit step.

import { bridge } from "../../../bridge";
import type { Store } from "../../store";

/** The provisioning request in flight per store, so overlapping callers share one request. */
const inFlight = new WeakMap<Store, Promise<boolean>>();

/**
 * Provision the device wallet and stamp its address into `custodyAddr`. Resolves true once the
 * wallet exists, false when provisioning failed; never rejects. A failure is said once as a toast
 * (the words the wallet link used) and no address is invented in its place (Rule 1).
 */
export function ensureDeviceWallet(store: Store): Promise<boolean> {
  const pending = inFlight.get(store);
  if (pending) return pending;
  const run = provision(store);
  inFlight.set(store, run);
  void run.finally(() => {
    if (inFlight.get(store) === run) inFlight.delete(store);
  });
  return run;
}

async function provision(store: Store): Promise<boolean> {
  try {
    const { address } = await bridge.wallet.ensureReady();
    if (address) store.setState({ custodyAddr: address });
    return true;
  } catch (err) {
    store.toast("Wallet setup unavailable — " + String((err as Error).message ?? err));
    return false;
  }
}
