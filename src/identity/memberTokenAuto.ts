// =====================================================================
// citrate-core: the member token, made and kept current for the member (MEMBER-TOKEN-064, 0.6.4)
//
// Core (src-tauri/src/lanes/l0/member_token_auto.rs, `membership_auto_step`) takes one step per
// call toward a live member token on the member's post-quantum account: once identity reports the
// member verified it registers the membership, proves it on this device, and Citrate's identity
// service sends the mint (the member signs nothing); then it renews the token every month. This
// file is the scheduler that calls it on the clock it answers, and the onboarding hook adapter.
//
// The only member approval is the account's identity binding (needs no KYC). The hook reports it
// as needs-approval; the member's click shows what is signed, the next click approves it in the
// Signature Ceremony (pqMint.ts `preparePqBind` / `approvePqBind`, HIC-1). KYC is optional: the
// scheduler waits for a verification in the background and never blocks onboarding.
// =====================================================================
import type { BindDecision, HookState } from "../onboarding/onboardingHooks";
import { checkingManualMint, noteAutomaticMint, resetMintSession, withMintLock } from "./mintRecovery";
import { recordUiError } from "../shell/errorRing";
import { approvePqBind, bindSummary, cancelPqBind, preparePqBind, type PqBindReady } from "./pqMint";
import { defaultStarkIo, type StarkIo } from "./starkMembership";

/** Mirrors Rust `member_token_auto::Phase` (snake_case). */
export type MemberTokenPhase =
  | "not_available"
  | "signed_out"
  | "wallet_locked"
  | "needs_bind_approval"
  | "waiting_for_payment"
  | "waiting_for_kyc"
  | "registering"
  | "waiting_for_network"
  | "proving"
  | "minting"
  | "needs_mint_approval"
  | "live"
  | "reproving"
  | "lapsed"
  | "revoked"
  | "error";

/** Mirrors Rust `MemberTokenProgress`. */
export interface MemberTokenProgress {
  phase: MemberTokenPhase;
  /** Only set locally for a restored operation that needs its receipt checked. */
  manualPending?: boolean;
  message: string;
  kyc: string | null;
  account: string | null;
  tokenId: string | null;
  attestedUntil: number | null;
  nextCheckSecs: number;
  detail: string | null;
}

/** The onboarding hook's state (CORE-ONBOARD-064 `src/onboarding/onboardingHooks.ts`). */
export type HookPhase = "idle" | "running" | "needs-approval" | "done" | "failed" | "unavailable";
export type { HookState };
/** The scheduler's bounds: never faster than 15 s, never slower than 6 h. */
export const MIN_CHECK_SECS = 15;
export const MAX_CHECK_SECS = 6 * 3600;
/** After a failed call (Core did not answer), ask again after this long. */
export const FAULT_RETRY_SECS = 120;

type Listener = (p: MemberTokenProgress | null) => void;

interface Clock {
  setTimeout(fn: () => void, ms: number): unknown;
  clearTimeout(h: unknown): void;
}

const realClock: Clock = {
  setTimeout: (fn, ms) => setTimeout(fn, ms),
  clearTimeout: (h) => clearTimeout(h as ReturnType<typeof setTimeout>),
};

let current: MemberTokenProgress | null = null;
let running: { stop: () => void; poke: () => void } | null = null;
let pendingBind: PqBindReady | null = null;
let binding = false;
let bindError: string | null = null;
const listeners = new Set<Listener>();

function publish(p: MemberTokenProgress | null): void {
  current = p;
  for (const l of listeners) {
    try {
      l(p);
    } catch {
      /* a listener's fault is its own */
    }
  }
}

/** The last progress Core answered (null before the first answer). */
export function memberTokenProgress(): MemberTokenProgress | null {
  return current;
}

/** Called with every new progress; returns the unsubscribe. */
export function onMemberTokenProgress(cb: Listener): () => void {
  listeners.add(cb);
  return () => listeners.delete(cb);
}

/** Seconds until the next step, from Core's answer, inside the scheduler's bounds. */
export function nextDelaySecs(p: MemberTokenProgress | null): number {
  const s = p ? p.nextCheckSecs : FAULT_RETRY_SECS;
  if (!Number.isFinite(s)) return FAULT_RETRY_SECS;
  return Math.min(MAX_CHECK_SECS, Math.max(MIN_CHECK_SECS, Math.round(s)));
}

/**
 * Start the scheduler (once per app session; a second start returns the same stop). It calls
 * `membership_auto_step` now and then on the clock each answer names, until stopped.
 */
export function startMemberTokenAuto(opts: { io?: StarkIo; clock?: Clock } = {}): () => void {
  if (running) return running.stop;
  const clock = opts.clock ?? realClock;
  let stopped = false;
  let timer: unknown = null;
  let inFlight = false;
  const ioP: Promise<StarkIo> = opts.io ? Promise.resolve(opts.io) : defaultStarkIo();

  const tick = async (): Promise<void> => {
    if (stopped || inFlight) return;
    inFlight = true;
    let p: MemberTokenProgress | null = null;
    try {
      const io = await ioP;
      if (io.mode !== "tauri") {
        p = {
          phase: "not_available",
          message: "The member token is made in the desktop app.",
          kyc: null,
          account: null,
          tokenId: null,
          attestedUntil: null,
          nextCheckSecs: MAX_CHECK_SECS,
          detail: null,
        };
      } else {
        p = await withMintLock(async (): Promise<MemberTokenProgress> => {
          if (await checkingManualMint(io)) return {
            phase: "minting", manualPending: true, message: "Checking your earlier mint. Keep setup open to follow the result.",
            kyc: null, account: null, tokenId: null, attestedUntil: null, nextCheckSecs: 20, detail: null,
          };
          if (stopped) throw new Error("Membership session ended.");
          const step = await io.invoke<MemberTokenProgress>("membership_auto_step");
          if (!stopped) noteAutomaticMint(step.phase === "minting" || step.phase === "proving");
          return step;
        });
      }
      if (stopped) return;
      if (p.phase !== "needs_bind_approval" || (p.account && pendingBind?.account.toLowerCase() !== p.account.toLowerCase())) {
        pendingBind = null;
        bindError = null;
      }
      publish(p);
    } catch (e) {
      recordUiError(`member token step: ${e instanceof Error ? e.message : String(e)}`);
    } finally {
      inFlight = false;
    }
    if (!stopped) timer = clock.setTimeout(() => void tick(), nextDelaySecs(p) * 1000);
  };

  const stop = () => {
    stopped = true;
    if (timer !== null) clock.clearTimeout(timer);
    running = null;
  };
  const poke = () => {
    if (stopped || inFlight) return;
    if (timer !== null) clock.clearTimeout(timer);
    void tick();
  };
  running = { stop, poke };
  void tick();
  return stop;
}

/** Ask now instead of waiting for the next tick (after the member approved something). */
export function pokeMemberTokenAuto(): void {
  running?.poke();
}

/** The hook's view of a progress (the mapping CORE-ONBOARD-064 recommends). */
export function hookStateOf(p: MemberTokenProgress | null, started: boolean): HookState {
  if (!started || !p || p.phase === "signed_out") return { phase: "idle", text: p?.message ?? "Your member token is made after you sign in." };
  const detail = p.detail ?? undefined;
  const of = (phase: HookPhase): HookState => ({ phase, text: p.message, ...(detail ? { detail } : {}) });
  switch (p.phase) {
    case "live":
      return of("done");
    case "needs_bind_approval":
      if (pendingBind?.ceremony) return {
        phase: "needs-approval", text: bindSummary(pendingBind).join(" "),
        bindId: pendingBind.ceremony.id, actionLabel: "Approve link",
      };
      return { ...of("needs-approval"), text: bindError ?? p.message, actionLabel: "Review account link" };
    case "minting":
      return { ...of("running"), manualPending: p.manualPending };
    case "needs_mint_approval":
      return { ...of("needs-approval"), mintReview: true, text: "Review your sponsored mint here. Citrate checks your node bond separately after the token is on the network." };
    case "wallet_locked":
      return of("needs-approval");
    case "lapsed":
    case "revoked":
      return { ...of("failed"), mintReview: false };
    case "error":
      return of("failed");
    case "not_available":
      return of("unavailable");
    default:
      return of("running");
  }
}

/**
 * The onboarding hook (register with `registerOnboardingHook("member-token", memberTokenHook)`).
 * `run()` starts the scheduler, or wakes it when it is already running (UI-RECONCILE-066: after a
 * refused relay Core may name a check hours away; the member's click, or a token that appeared on
 * chain, asks now). For the account binding (the one approval) the member's first click shows what
 * is signed and opens the ceremony, the next click approves it.
 */
export const memberTokenHook = {
  async read(): Promise<HookState> {
    return hookStateOf(current, running !== null);
  },
  async run(opts: { io?: StarkIo; decision?: BindDecision } = {}): Promise<void> {
    const session = running;
    startMemberTokenAuto(opts.io ? { io: opts.io } : {});
    if (current?.phase !== "needs_bind_approval") {
      if (session && !opts.decision) pokeMemberTokenAuto();
      return;
    }
    // Two quick clicks on the initial button must never become approval of a new ceremony.
    if (binding || !session) return;
    binding = true;
    try {
      const io = opts.io ?? (await defaultStarkIo());
      if (running !== session) return;
      if (opts.decision) {
        const r = pendingBind;
        if (!r?.ceremony || r.ceremony.id !== opts.decision.id) return;
        pendingBind = null;
        if (!opts.decision.approve) {
          await cancelPqBind(io, r);
          return;
        }
        if (!(await approvePqBind(io, r, () => running === session)))
          throw new Error("The account link was not confirmed.");
        if (running === session) pokeMemberTokenAuto();
        return;
      }
      if (pendingBind) return;
      bindError = null;
      const r = await preparePqBind(io);
      if (session !== running || current?.phase !== "needs_bind_approval" || (current.account && current.account.toLowerCase() !== r.account.toLowerCase())) {
        if (!r.bound) await cancelPqBind(io, r);
        return;
      }
      if (r.bound) pokeMemberTokenAuto();
      else pendingBind = r;
    } catch (e) {
      if (running !== session) return;
      recordUiError(`member token binding: ${e instanceof Error ? e.message : String(e)}`);
      bindError = "The account link was not confirmed. Review the link to check again.";
    } finally {
      if (running === session) {
        binding = false;
        publish(current);
      }
    }
  },
};

export function resetMemberTokenSession(): void {
  running?.stop();
  resetMintSession();
  current = null;
  pendingBind = null;
  binding = false;
  bindError = null;
}

/** Test seam: forget every module-level state. */
export function __resetMemberTokenAutoForTests(): void {
  resetMemberTokenSession();
  listeners.clear();
}
