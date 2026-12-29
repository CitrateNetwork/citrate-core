// =====================================================================
// citrate-core: the onboarding progress card (CORE-ONBOARD-064, 0.6.4 rc.3)
//
// One card that walks the member through membership and then runs by itself:
//   signed in -> paid -> ID verified (optional) -> member token -> node enrolled -> node bond
//   -> producing.
// The sentences come from onboardingProgress.ts (pure); this component reads the data sources,
// polls while it is shown (every PROGRESS_POLL_MS, slower once complete so a lapse is noticed),
// and starts the registered step hooks (onboardingHooks.ts: MEMBER-TOKEN-064, PRODUCE-EARN-064)
// once their step is ready. SETUP-BADGE-066: the shell shows it as the corner badge
// (SetupBadge.tsx, through `render`); the Wallet and home pages no longer carry the full card.
//
// Data sources (Rule 7): AppState (identity /userinfo fold: signedIn, s2; S3 and the checkout
// time; node_status: node, miningHold; pqAddr from pq_call_account; the producer sample against
// this node's key, chainTruth.producingWord), `membership_standing`
// (identity standing + commitment, MemberSBTv2.balanceOf), `membership_node_grant_status`
// (NodeGrantPool bond of the post-quantum account), core-membership public health (`checkout`),
// and each hook's own read. Desktop only: the web preview has none of these and shows nothing.
//
// ID verification is optional (owner decision 2026-12-20): "Verify now" or "Later". Later never
// blocks a non-KYC step; the member token, enrollment, bond and production steps say they start
// after verification, and do so by themselves once identity reports the member verified.
// =====================================================================
import { orchardSetup, SetupTrack } from "./OrchardSetup";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { StarkMembershipCard } from "../identity/StarkMembershipCard";
import { bridge } from "../bridge";
import { BRIDGE_MODE } from "../bridge/mode";
import type { Store } from "../shell/store";
import type { AppState } from "../shell/state";
import { defaultStandingIo, loadMembershipStanding, type StandingView } from "../wallet/membershipStanding";
import { defaultNodeGrantIo, readNodeGrant, type NodeGrantRead } from "../wallet/nodeGrant";
import { LOCAL_FRESH_MS } from "../shell/syncProgress";
import { producingWord } from "../shell/chainTruth";
import { setKycLater, useKycLater } from "./kycLater";
import { readMembershipOrder, type MembershipOrder } from "./membershipOrder";
import { onboardingHook, onOnboardingHooksChanged, readHook, type BindDecision, type HookId, type HookState } from "./onboardingHooks";
import { hookToRun, onboardingComplete, onboardingSteps, reviewMintHere, type ProgressFacts, type ProgressStep, type StepAction, type StepState } from "./onboardingSteps";

/** How often the card reads again while it is shown and not complete. */
export const PROGRESS_POLL_MS = 20_000;

/** How often it reads once complete (SETUP-BADGE-066): a lapse (bond, token, node) brings the
 *  setup badge back without a restart, at a pace that stays well inside identity's rate limit. */
export const PROGRESS_POLL_COMPLETE_MS = 300_000;

/** Everything the card reads outside AppState. */
export interface ProgressReads {
  standing: StandingView | null;
  bond: NodeGrantRead;
  checkoutOpen: boolean | null;
  order: MembershipOrder | null;
  tokenHook: HookState | null;
  enrollHook: HookState | null;
}

export interface ProgressIo {
  read(pqAddr: string): Promise<ProgressReads>;
  run(id: HookId, decision?: BindDecision): Promise<void>;
}

/** The desktop reads. Each one fails on its own into "not read". */
export const desktopProgressIo: ProgressIo = {
  async read(pqAddr) {
    const [standing, bond, checkoutOpen, order, tokenHook, enrollHook] = await Promise.all([
      defaultStandingIo().then(loadMembershipStanding).catch(() => null),
      defaultNodeGrantIo()
        .then((io) => readNodeGrant(io, pqAddr))
        .catch((e): NodeGrantRead => ({ kind: "failed", message: String(e) })),
      bridge.membership
        .signerHealth()
        .then((h) => h.checkoutOpen ?? null)
        .catch(() => null),
      readMembershipOrder(),
      readHook("member-token"),
      readHook("producer-enrollment"),
    ]);
    return { standing, bond, checkoutOpen, order, tokenHook, enrollHook };
  },
  async run(id, decision) {
    const h = onboardingHook(id);
    if (h) await h.run(decision);
  },
};

export function factsOf(s: AppState, r: ProgressReads | null, later = false): ProgressFacts {
  const age = s.nodeStatusAt == null ? Infinity : Date.now() - s.nodeStatusAt;
  return {
    signedIn: s.signedIn,
    s2: s.s2,
    kycLater: later,
    standing: r?.standing ?? null,
    s3: s.s3,
    checkoutOpenedAt: s.membershipCheckoutAt,
    checkoutOpen: r?.checkoutOpen ?? null,
    order: r?.order ?? null,
    bond: r?.bond ?? (s.pqAddr ? { kind: "reading" } : { kind: "no-account" }),
    tokenHook: r?.tokenHook ?? null,
    enrollHook: r?.enrollHook ?? null,
    node: s.node,
    miningHold: s.miningHold,
    productionEnabled: age >= 0 && age <= LOCAL_FRESH_MS ? s.miningArmed ?? null : null,
    // UI-RECONCILE-066: the producer sample against this node's key, never the r1007 word.
    producing: (() => {
      const w = s.producersError ? null : producingWord(s.producers, s.validatorPubkey);
      return w === null ? null : w === "Producing blocks";
    })(),
  };
}

export const MARK: Record<StepState, string> = {
  done: "✓",
  running: "…",
  action: "→",
  waiting: "·",
  later: "·",
  blocked: "!",
  unread: "?",
};

export const TONE: Record<StepState, string> = {
  done: "var(--ok, var(--tx-2))",
  running: "var(--tx-1)",
  action: "var(--tx-1)",
  waiting: "var(--tx-3)",
  later: "var(--tx-2)",
  blocked: "var(--warn, var(--tx-1))",
  unread: "var(--tx-3)",
};

export const ACTION_LABEL: Record<StepAction, string> = {
  "sign-in": "Sign in",
  checkout: "Buy membership",
  verify: "Verify now",
  "member-token": "Mint member token",
  enroll: "Enroll node",
  "start-node": "Start node",
};

export interface OnboardingProgressViewProps {
  steps: ProgressStep[];
  /** Service codes for support (the standing's refused-mint code, a hook's detail), never in a sentence. */
  details?: string[];
  /** Render nothing once every step is done (the home page); the Wallet keeps a one-line summary. */
  hideWhenComplete?: boolean;
  busy: boolean;
  /** Inline token approval, or the native account link awaiting an explicit decision. */
  memberReview?: ReactNode;
  memberLabel?: string;
  onDeclineLink?: () => void;
  onAction: (a: StepAction) => void;
  onLater: () => void;
  onRefresh: () => void;
}

/** The card itself (pure: rendered from the steps). */
export function OnboardingProgressView({ steps, details = [], hideWhenComplete = false, busy, memberReview, memberLabel, onDeclineLink, onAction, onLater, onRefresh }: OnboardingProgressViewProps) {
  const reviewRef = useRef<HTMLDivElement>(null);
  const orchard = orchardSetup();
  const complete = onboardingComplete(steps);
  if (complete && hideWhenComplete) return null;
  if (complete) {
    return (
      <div role="status" data-testid="onboarding-progress" data-complete="true" className={orchard ? "surface oset oset-membership" : "surface"} style={{ padding: "10px 16px", fontSize: 12.5, color: "var(--tx-2)" }}>
        <span className="eyebrow" style={{ marginRight: 10 }}>Membership</span>
        Your node is enrolled and bonded. A recent block included its key.
      </div>
    );
  }
  return (
    <section data-testid="onboarding-progress" data-complete="false" className={orchard ? "surface oset oset-membership" : "surface"} style={{ padding: "14px 16px", display: "flex", flexDirection: "column", gap: 10 }} aria-label="Membership setup">
      <div style={{ display: "flex", alignItems: "baseline", gap: 10 }}>
        <span className="eyebrow">Membership setup</span>
        <span style={{ fontSize: 12, color: "var(--tx-3)" }}>Review any requests below. Checks turn green as each step is confirmed.</span>
        <button className="btn btn-ghost btn-sm" style={{ marginLeft: "auto" }} onClick={onRefresh} disabled={busy} data-testid="onboarding-progress-refresh">
          {busy ? "Checking" : "Check again"}
        </button>
      </div>
      {orchard && <SetupTrack done={steps.filter((step) => step.state === "done").length} total={steps.length} />}
      <ol style={{ listStyle: "none", margin: 0, padding: 0, display: "flex", flexDirection: "column", gap: 8 }}>
        {steps.map((st) => (
          <li key={st.id} data-step={st.id} data-state={st.state} style={{ display: "grid", gridTemplateColumns: "18px minmax(0,1fr) auto", gap: 10, alignItems: "start" }}>
            <span aria-hidden style={{ color: TONE[st.state], fontWeight: 600, textAlign: "center" }}>
              {MARK[st.state]}
            </span>
            <div style={{ display: "flex", flexDirection: "column", gap: 2, minWidth: 0 }}>
              <span style={{ fontSize: 13, fontWeight: 500, color: st.state === "waiting" ? "var(--tx-2)" : "var(--tx-1)" }}>
                {st.title}
                {st.optional && st.state !== "done" ? <span style={{ fontWeight: 400, color: "var(--tx-3)" }}> (optional)</span> : null}
              </span>
              <span style={{ fontSize: 12, lineHeight: 1.5, color: "var(--tx-2)", overflowWrap: "anywhere" }}>{st.text}</span>
              {st.id === "member-token" && memberReview && (
                <button type="button" className="btn btn-ghost btn-sm" style={{ alignSelf: "flex-start" }}
                  data-testid="setup-review-link" onClick={() => reviewRef.current?.focus()}>
                  {st.state === "running" ? "Check pending mint" : "Review mint below"}
                </button>
              )}
              {st.id === "node-bond" && memberReview && (
                <div ref={reviewRef} tabIndex={-1} role="region" aria-label="Review membership" style={{ marginTop: 6 }}>
                  {memberReview}
                </div>
              )}
            </div>
            <span style={{ display: "flex", gap: 6 }}>
              {st.action && !(st.id === "member-token" && memberReview) && (
                <button className="btn btn-secondary btn-sm" disabled={busy} onClick={() => onAction(st.action as StepAction)} data-testid={"onboarding-action-" + st.action}>
                  {st.id === "member-token" && memberLabel || ACTION_LABEL[st.action]}
                </button>
              )}
              {st.id === "member-token" && onDeclineLink && <button type="button" className="btn btn-ghost btn-sm" disabled={busy} onClick={onDeclineLink}>Cancel</button>}
              {st.id === "id-verified" && st.state === "action" && (
                <button className="btn btn-ghost btn-sm" onClick={onLater} data-testid="onboarding-kyc-later">
                  Later
                </button>
              )}
            </span>
          </li>
        ))}
      </ol>
      {details.length > 0 && (
        <details>
          <summary style={{ fontSize: 11, color: "var(--tx-3)", cursor: "pointer" }}>Details for support</summary>
          <code className="mono" data-testid="onboarding-progress-details" style={{ fontSize: 10.5, color: "var(--tx-3)", wordBreak: "break-all" }}>
            {details.join(" · ")}
          </code>
        </details>
      )}
    </section>
  );
}

export interface OnboardingProgressProps {
  store: Store;
  s: AppState;
  /** For tests; the desktop reads otherwise. */
  io?: ProgressIo;
  /** For tests; the build's mode otherwise. */
  mode?: "sim" | "tauri";
  /** See OnboardingProgressViewProps. */
  hideWhenComplete?: boolean;
  /** Another presentation of the same live steps (the corner badge, SetupBadge.tsx). */
  render?: (p: OnboardingProgressRenderProps) => ReactNode;
}

/** What a presentation gets: the view's props, and whether the first read has answered. */
export interface OnboardingProgressRenderProps extends OnboardingProgressViewProps {
  loaded: boolean;
}

/** Reads, polls and runs the hooks; renders the view. Nothing outside the desktop app. */
export function OnboardingProgress(props: OnboardingProgressProps) {
  const { signedIn, authSub, netKey, custodyAddr, pqAddr } = props.s;
  return <SessionProgress key={JSON.stringify([signedIn, authSub, netKey, custodyAddr, pqAddr])} {...props} />;
}

function SessionProgress({ store, s, io = desktopProgressIo, mode = BRIDGE_MODE, hideWhenComplete = false, render }: OnboardingProgressProps) {
  const [reads, setReads] = useState<ProgressReads | null>(null);
  const [busy, setBusy] = useState(false);
  const [acting, setActing] = useState(false);
  const actionPending = useRef(false);
  const readSerial = useRef(0);
  const reading = useRef(false);
  // Hooks started automatically this session (one automatic start per step; a retry is a click).
  const autoRan = useRef(new Set<HookId>());
  const pqAddr = s.pqAddr;

  const read = useCallback(async () => {
    const ticket = ++readSerial.current;
    reading.current = true;
    setBusy(true);
    try {
      const result = await io.read(pqAddr);
      if (ticket === readSerial.current) setReads(result);
    } finally {
      if (ticket === readSerial.current) {
        reading.current = false;
        setBusy(false);
      }
    }
  }, [io, pqAddr]);

  const later = useKycLater();
  const facts = factsOf(s, reads, later);
  const steps = onboardingSteps(facts);
  const complete = onboardingComplete(steps);
  const active = mode === "tauri" && s.signedIn;

  useEffect(() => {
    if (!active) return;
    void read();
    const off = onOnboardingHooksChanged(() => void read());
    const t = setInterval(() => { if (!reading.current) void read(); }, complete ? PROGRESS_POLL_COMPLETE_MS : PROGRESS_POLL_MS);
    return () => {
      off();
      clearInterval(t);
    };
    // Re-read when the identity fold changes what the steps depend on.
  }, [active, complete, read, s.s2, s.s3, s.node]);

  // Run the next KYC-dependent step by itself once it is ready (verified, then token minted).
  const next = reads ? hookToRun(facts) : null;
  useEffect(() => {
    if (!active || !next || autoRan.current.has(next)) return;
    autoRan.current.add(next);
    void io
      .run(next)
      .catch(() => {
        /* the hook's next read says what failed; a retry is the step's button */
      })
      .finally(() => void read());
  }, [active, next, io, read]);

  if (!active) return null;

  const bindId = steps.some((st) => st.action === "member-token") ? reads?.tokenHook?.bindId : undefined;
  const runHook = async (id: HookId, approve: boolean) => {
    if (actionPending.current) return;
    actionPending.current = true;
    setActing(true);
    try {
      await io.run(id, id === "member-token" && bindId ? { id: bindId, approve } : undefined);
    } catch {
      // The refreshed hook supplies the reason. Never retry the decision automatically.
    } finally {
      actionPending.current = false;
      setActing(false);
      void read();
    }
  };

  const onAction = (a: StepAction) => {
    switch (a) {
      case "sign-in":
        void store.authLogin().catch(() => {
          /* the sign-in screen says why */
        });
        return;
      case "checkout":
        void store.becomeMember();
        return;
      case "verify":
        setKycLater(false);
        store.onS2Start();
        store.save();
        return;
      case "member-token":
      case "enroll": {
        const id: HookId = a === "member-token" ? "member-token" : "producer-enrollment";
        void runHook(id, true);
        return;
      }
      case "start-node":
        void store.startNode();
        return;
    }
  };

  const view: OnboardingProgressViewProps = {
    steps,
    details: [reads?.standing?.detail, reads?.tokenHook?.detail, reads?.enrollHook?.detail].filter((d): d is string => !!d),
    hideWhenComplete,
    busy: busy || acting,
    memberReview: reviewMintHere(facts) ? <StarkMembershipCard setup={{ account: pqAddr, refresh: read }} /> : null,
    memberLabel: reads?.tokenHook?.actionLabel,
    onDeclineLink: bindId ? () => void runHook("member-token", false) : undefined,
    onAction,
    onLater: () => setKycLater(true),
    onRefresh: () => void read(),
  };
  if (render) return <>{render({ ...view, loaded: reads !== null })}</>;
  return <OnboardingProgressView {...view} />;
}
