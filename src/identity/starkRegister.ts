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
//
// 0.6.2 follow-up: a refusal arrives as core's sentence plus a `stop` word when asking again
// cannot change it (sign-in ended, hourly limit, app not accepted). The poll ends on those and
// the card says why and offers Check again. A call that outlives its deadline says honestly
// that the registration may or may not have been recorded. Check again is offered in every
// resting state where the mint is not ready and no poll is running.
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

/** Mirrors Rust `Stop`: why asking again will not change a refusal until the member acts. */
export type RegistrationStop = "sign-in" | "rate-limit" | "not-permitted";
const STOPS: readonly string[] = ["sign-in", "rate-limit", "not-permitted"];

/** The register call outlived its deadline: core cannot say whether identity recorded it. */
export const REGISTER_UNSURE =
  "Citrate did not answer in time, so Core cannot say whether your registration was recorded. Check again to see where it stands. Registering again is safe.";
/** The status read outlived its deadline: nothing was sent. */
export const REGISTRATION_READ_SLOW = "Citrate did not answer in time. Check again in a moment; nothing needs to be redone.";

/** A refused or failed registration call (mirrors Rust `RegistrationRefusal`). */
export class RegistrationError extends Error {
  constructor(
    message: string,
    /** Set when asking again cannot change the answer: the poll ends. */
    public readonly stop: RegistrationStop | null = null,
    /** The register call may or may not have been recorded. */
    public readonly unsure: boolean = false,
  ) {
    super(message);
    this.name = "RegistrationError";
  }
}

/**
 * What a rejected registration command means. Core sends `{ message, stop }`; a webview
 * deadline becomes a plain sentence (never the command's name); a bare string is its sentence.
 */
export function toRegistrationError(e: unknown, posted: boolean): RegistrationError {
  if (e instanceof RegistrationError) return e;
  if (e instanceof Error && e.name === "InvokeTimeout") return new RegistrationError(posted ? REGISTER_UNSURE : REGISTRATION_READ_SLOW, null, posted);
  if (e instanceof Error) return new RegistrationError(e.message);
  if (typeof e === "string") return new RegistrationError(e);
  if (e && typeof e === "object") {
    const o = e as { message?: unknown; stop?: unknown };
    if (typeof o.message === "string") {
      const stop = typeof o.stop === "string" && STOPS.includes(o.stop) ? (o.stop as RegistrationStop) : null;
      return new RegistrationError(o.message, stop);
    }
  }
  return new RegistrationError(posted ? "The registration failed for a reason Core could not read. Check again to see where it stands." : REGISTRATION_UNREAD);
}

/** The stop word of a failed call, if it has one. */
export const stopOf = (e: unknown): RegistrationStop | null => (e instanceof RegistrationError ? e.stop : null);

/** Register this device's commitment with Citrate (core sends the commitment only). */
export async function registerStark(io: StarkIo): Promise<RegistrationView> {
  if (io.mode !== "tauri") throw new Error(DESKTOP_ONLY);
  try {
    return await io.invoke<RegistrationView>("membership_stark_register");
  } catch (e) {
    throw toRegistrationError(e, true);
  }
}

/** Where this device's registration stands with Citrate. */
export async function starkRegistration(io: StarkIo): Promise<RegistrationView> {
  if (io.mode !== "tauri") throw new Error(DESKTOP_ONLY);
  try {
    return await io.invoke<RegistrationView>("membership_stark_registration");
  } catch (e) {
    throw toRegistrationError(e, false);
  }
}

/** Still waiting for the network: worth asking again. */
export const isWaiting = (r: RegistrationView | null): boolean => r?.state === "queued";

/** The line shown when the standing could not be read at all (the reason is shown beside it). */
export const REGISTRATION_UNREAD = "Core could not read your registration with Citrate.";

/** Show the Register button: no registration yet. */
export const canRegister = (r: RegistrationView | null): boolean => r?.state === "none";

/**
 * Offer Check again: whenever the mint is not ready and no poll is asking. `failed`: the last
 * read failed. `pollEnded`: the poll gave up or was stopped (it runs only while `queued`).
 */
export function canCheckAgain(r: RegistrationView | null, failed: boolean, pollEnded: boolean): boolean {
  if (!r) return failed;
  if (r.mintReady) return false;
  if (isWaiting(r)) return pollEnded;
  return true;
}

/**
 * Ask until the commitment is on the network (or the registration ends some other way), at most
 * `tries` times, `everyMs` apart. A failed read is reported through `onError` and the poll goes
 * on (a read only asks; identity may be briefly unavailable), unless the failure carries a stop
 * word (`stopOf`: sign-in ended, hourly limit, app not accepted): then asking again cannot help,
 * the poll ends and `stopped` is that failure. `wait` and `live` are injected so tests run
 * without timers. Returns the last view and whether the poll gave up while waiting.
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
): Promise<{ last: RegistrationView | null; gaveUp: boolean; stopped?: RegistrationError }> {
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
      if (stopOf(e) && e instanceof RegistrationError) return { last, gaveUp: false, stopped: e };
      continue;
    }
    if (!live()) return { last, gaveUp: false };
    last = got;
    onView(last);
    if (!isWaiting(last)) return { last, gaveUp: false };
  }
  return { last, gaveUp: true };
}
