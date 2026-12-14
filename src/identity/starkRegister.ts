// =====================================================================
// citrate-core — register the membership commitment with Citrate (MINT-062, 0.6.2)
//
// After the device makes its membership identity, the member registers its commitment (public)
// with Citrate's identity service, the attestor that adds verified members to the member tree on
// the network. Core (src-tauri/src/lanes/l0/membership_stark_register.rs) reads the commitment
// from the sealed store itself and posts only that; the webview passes nothing and never sees the
// seed or the secret. identity adds commitments in batches, so the card asks where the
// registration stands every POLL_MS for at most POLL_TRIES tries, and offers the mint only when
// identity reports the commitment is on the network and the member's verification is current.
// =====================================================================
import type { StarkIo } from "./starkMembership";

/** Mirrors Rust `RegistrationState`. */
export type RegistrationState = "none" | "queued" | "committed" | "revoked" | "elsewhere";

/** Mirrors Rust `RegistrationView`. Public values only. */
export interface RegistrationView {
  state: RegistrationState;
  kycStatus: string | null;
  kycExpiresAt: number | null;
  attestor: string | null;
  leafIndex: number | null;
  mintReady: boolean;
  message: string;
}

/**
 * The poll's bound: every 30 s for at most 20 minutes (two of identity's default 600 s flush
 * windows). One run makes at most POLL_TRIES status reads, inside identity's 120 per member per
 * hour.
 */
export const POLL_MS = 30_000;
export const POLL_TRIES = 40;

/** The line shown when the poll stops before the commitment is on the network. */
export const POLL_GAVE_UP =
  "Your commitment is registered but is not on the network after 20 minutes. Citrate's membership service may be busy. Check again later; nothing needs to be redone.";

const DESKTOP_ONLY = "The membership registration runs in the desktop app.";

/** Register this device's commitment with Citrate (core sends the commitment only). */
export async function registerStark(io: StarkIo): Promise<RegistrationView> {
  if (io.mode !== "tauri") throw new Error(DESKTOP_ONLY);
  return io.invoke<RegistrationView>("membership_stark_register");
}

/** Where this device's registration stands with Citrate. */
export async function starkRegistration(io: StarkIo): Promise<RegistrationView> {
  if (io.mode !== "tauri") throw new Error(DESKTOP_ONLY);
  return io.invoke<RegistrationView>("membership_stark_registration");
}

/** Still waiting for the network: worth asking again. */
export const isWaiting = (r: RegistrationView | null): boolean => r?.state === "queued";

/** The line shown when the standing could not be read at all (the reason is shown beside it). */
export const REGISTRATION_UNREAD = "Core could not read your registration with Citrate.";

/** Show the Register button: no registration yet. */
export const canRegister = (r: RegistrationView | null): boolean => r?.state === "none";

/**
 * Ask until the commitment is on the network (or the registration ends some other way), at most
 * `tries` times, `everyMs` apart. A failed read is reported through `onError` and the poll goes
 * on (a read only asks; identity may be briefly unavailable). `wait` and `live` are injected so
 * tests run without timers. Returns the last view and whether the poll gave up while waiting.
 */
export async function pollRegistration(
  read: () => Promise<RegistrationView>,
  onView: (r: RegistrationView) => void,
  opts: {
    tries?: number;
    everyMs?: number;
    wait?: (ms: number) => Promise<void>;
    live?: () => boolean;
    onError?: (e: unknown) => void;
  } = {},
): Promise<{ last: RegistrationView | null; gaveUp: boolean }> {
  const tries = opts.tries ?? POLL_TRIES;
  const everyMs = opts.everyMs ?? POLL_MS;
  const wait = opts.wait ?? ((ms: number) => new Promise<void>((r) => setTimeout(r, ms)));
  const live = opts.live ?? (() => true);
  let last: RegistrationView | null = null;
  for (let i = 0; i < tries; i++) {
    await wait(everyMs);
    if (!live()) return { last, gaveUp: false };
    let got: RegistrationView;
    try {
      got = await read();
    } catch (e) {
      if (!live()) return { last, gaveUp: false };
      opts.onError?.(e);
      continue;
    }
    if (!live()) return { last, gaveUp: false };
    last = got;
    onView(last);
    if (!isWaiting(last)) return { last, gaveUp: false };
  }
  return { last, gaveUp: true };
}
