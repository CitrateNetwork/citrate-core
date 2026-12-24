// =====================================================================
// citrate-core: onboarding step hooks (CORE-ONBOARD-064, 0.6.4 rc.3)
//
// The onboarding progress surface (OnboardingProgress.tsx) runs two KYC-dependent steps by itself,
// but their implementation belongs to other lanes:
//   - "member-token"        MEMBER-TOKEN-064: identity + commitment + bind the post-quantum
//                           account + STARK mint, started automatically once ID is verified;
//   - "producer-enrollment" PRODUCE-EARN-064: node keys + ValidatorRegistryV2 registerNode /
//                           bindKeys from the post-quantum account, started once the token is
//                           minted (no bond is needed to enroll).
// This file is only the seam: a lane registers its hook, the surface reads it and calls `run()`
// when the step is ready. Nothing here signs, sends or reads a chain.
//
// The contract a hook keeps (agreed in ~/citrate-swarm/handover/CORE-ONBOARD-064.md):
//   - read(): where the step stands, from the step's own data source (Rule 7). Read-only, never
//     throws (a failed read is phase "failed" or "unavailable" with the reason in `text`), cheap
//     enough to call every poll (about every 20 s while the card is shown).
//   - run(): start or resume the step. Idempotent (a second call while running is a no-op).
//     It never signs without the member's device approval (HIC): a step that needs one returns
//     with phase "needs-approval" on the next read and opens its own approval sheet. It resolves
//     when the step has started (or finished); a rejection is shown as the step's failure and the
//     surface calls run() again only after the member presses the step's button.
//   - Phases: idle (ready, not started: the surface will call run()), running, needs-approval,
//     done, failed (the member can retry), unavailable (this network or build cannot do it).
//   - The token and bond holder is the member's post-quantum account (pqAddr) everywhere.
// =====================================================================

export type HookId = "member-token" | "producer-enrollment";

export type HookPhase = "idle" | "running" | "needs-approval" | "done" | "failed" | "unavailable";

export interface HookState {
  phase: HookPhase;
  /** One sentence in the member's words. */
  text: string;
  /** A service code or detail for support, never part of `text`. */
  detail?: string | null;
  /** A fallback to the member's own sponsored mint when the relay cannot send it. */
  mintReview?: boolean;
  manualPending?: boolean;
  /** Only the exact ceremony displayed can be approved. Automated callers pass no decision. */
  bindId?: string;
  actionLabel?: string;
}

export type BindDecision = { id: string; approve: boolean };

export interface OnboardingHook {
  read(): Promise<HookState>;
  run(decision?: BindDecision): Promise<void>;
}

const hooks = new Map<HookId, OnboardingHook>();
const listeners = new Set<() => void>();

/** Register (or replace) the hook for a step. Returns the unregister function. */
export function registerOnboardingHook(id: HookId, hook: OnboardingHook): () => void {
  hooks.set(id, hook);
  listeners.forEach((l) => l());
  return () => {
    if (hooks.get(id) === hook) {
      hooks.delete(id);
      listeners.forEach((l) => l());
    }
  };
}

export function onboardingHook(id: HookId): OnboardingHook | null {
  return hooks.get(id) ?? null;
}

/** Called when a hook is registered or removed (the surface re-reads). */
export function onOnboardingHooksChanged(l: () => void): () => void {
  listeners.add(l);
  return () => listeners.delete(l);
}

/** A hook's read that never throws. */
export async function readHook(id: HookId): Promise<HookState | null> {
  const h = hooks.get(id);
  if (!h) return null;
  try {
    return await h.read();
  } catch (e) {
    return { phase: "failed", text: "This step's status could not be read just now.", detail: e instanceof Error ? e.message : String(e) };
  }
}

/**
 * Start a registered hook if it reads "idle" (registered, not started). Never throws. Sign-in calls
 * this for "member-token" (MEMBER-TOKEN-064: its loop starts at sign-in and waits for KYC itself),
 * so the token step runs even before the member opens a page that shows the progress card.
 */
export async function startHookIfIdle(id: HookId): Promise<boolean> {
  const h = hooks.get(id);
  if (!h) return false;
  try {
    const st = await h.read();
    if (st.phase !== "idle") return false;
    await h.run();
    return true;
  } catch {
    return false;
  }
}
