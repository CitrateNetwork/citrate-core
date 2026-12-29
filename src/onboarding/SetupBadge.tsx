// =====================================================================
// citrate-core: the membership setup badge (SETUP-BADGE-066, Core 0.6.6, issue #1979)
//
// The membership setup used to sit as a full card above the chat on the home page and on the
// Wallet. It is now a small badge in the bottom-right corner of every page ("Membership 3/7"),
// with a gentle alert when a step needs the member. A click opens a compact card with the same
// steps and actions; Hide or Escape folds it back. Once every step is done the badge is gone (no
// "complete" card); if a step regresses (bond, token, node) it comes back with the alert.
//
// Presentation only. The steps, their states and their actions are OnboardingProgress's (its
// reads, polling and hooks are unchanged), passed through its `render` prop. The open/folded choice
// is setupBadgePref.ts (this device, cleared at sign-out).
//
// Layout contract (tested in SetupBadge.test.tsx): neither the badge nor the card is ever drawn
// over the chat composer. The composer is found by its existing test id, read-only; when it reaches
// the corner (a full-width chat), the badge and the card sit just above it. Under every dialog
// (SETUP_BADGE_Z), inside the safe area, narrower than the window, no motion when the member asks
// for reduced motion.
// =====================================================================
import { orchardSetup, SetupTrack } from "./OrchardSetup";
import { useEffect, useRef, useState, type CSSProperties, type KeyboardEvent } from "react";
import type { Store } from "../shell/store";
import type { AppState } from "../shell/state";
import { ACTION_LABEL, MARK, OnboardingProgress, TONE, type OnboardingProgressRenderProps, type ProgressIo } from "./OnboardingProgress";
import type { ProgressStep, StepAction } from "./onboardingSteps";
import { setSetupBadgeExpanded, useSetupBadgeExpanded } from "./setupBadgePref";

/** Under every dialog (ModalDialog call sites start at 55) and the toasts; over page content. */
export const SETUP_BADGE_Z = 45;
/** Space from the window's edges. */
export const BADGE_MARGIN = 16;
export const BADGE_HEIGHT = 36;
export const BADGE_MAX_WIDTH = 200;
export const CARD_WIDTH = 360;
/** Space kept between the composer and the badge or card. */
export const COMPOSER_GAP = 8;
/** The card never grows over the page header. */
export const TOP_RESERVE = 72;
export const CARD_MIN_HEIGHT = 120;
/** The chat composer (AgentChat.tsx), read for its position only. */
export const COMPOSER_SELECTOR = '[data-testid="chat-composer"]';
/** How often the layout is read while the badge is shown (the composer grows as the member types). */
export const LAYOUT_READ_MS = 500;

export interface BadgeRect {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

export interface BadgePlacement {
  /** px from the right edge (safe area added in CSS). */
  right: number;
  /** px from the bottom edge of the badge. */
  badgeBottom: number;
  badgeMaxWidth: number;
  /** px from the bottom edge of the open card. */
  cardBottom: number;
  cardWidth: number;
  cardMaxHeight: number;
}

/**
 * Where the badge and the card go in a window of `view` size, given the composer's rectangle (or
 * null when no chat is on screen). Pure. Each one starts in the corner and, when that spot would
 * overlap the composer, moves up to sit COMPOSER_GAP above the composer's top edge.
 */
export function setupBadgePlacement(view: { width: number; height: number }, composer: BadgeRect | null): BadgePlacement {
  const right = BADGE_MARGIN;
  const room = Math.max(0, view.width - 2 * BADGE_MARGIN);
  const badgeMaxWidth = Math.min(BADGE_MAX_WIDTH, room);
  const cardWidth = Math.min(CARD_WIDTH, room);
  const clear = (width: number, bottom: number, top: number) => {
    if (!composer) return bottom;
    const left = view.width - right - width;
    const r = view.width - right;
    const b = view.height - bottom;
    const hits = composer.left < r && composer.right > left && composer.top < b && composer.bottom > top;
    return hits ? Math.max(bottom, Math.ceil(view.height - composer.top + COMPOSER_GAP)) : bottom;
  };
  const badgeBottom = clear(badgeMaxWidth, BADGE_MARGIN, view.height - BADGE_MARGIN - BADGE_HEIGHT);
  // The open card takes the badge's place and grows upward, at most to TOP_RESERVE.
  const cardBottom = clear(cardWidth, badgeBottom, TOP_RESERVE);
  const cardMaxHeight = Math.max(CARD_MIN_HEIGHT, view.height - cardBottom - TOP_RESERVE);
  return { right, badgeBottom, badgeMaxWidth, cardBottom, cardWidth, cardMaxHeight };
}

export interface BadgeSummary {
  done: number;
  total: number;
  /** A step needs the member: an action to take, or a refusal to read. */
  alert: boolean;
  complete: boolean;
}

export function setupBadgeSummary(steps: ProgressStep[]): BadgeSummary {
  const done = steps.filter((st) => st.state === "done").length;
  return {
    done,
    total: steps.length,
    alert: steps.some((st) => st.state === "action" || st.state === "blocked"),
    complete: steps.length > 0 && done === steps.length,
  };
}

function readComposer(): BadgeRect | null {
  if (typeof document === "undefined") return null;
  const el = document.querySelector(COMPOSER_SELECTOR);
  if (!el) return null;
  const r = el.getBoundingClientRect();
  if (r.width === 0 && r.height === 0) return null; // not laid out (a hidden tab)
  return { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
}

function readView(): { width: number; height: number } {
  if (typeof window === "undefined") return { width: 1280, height: 800 };
  return { width: window.innerWidth, height: window.innerHeight };
}

function reducedMotion(): boolean {
  try {
    return typeof window !== "undefined" && typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  } catch {
    return false;
  }
}

/** The placement for the current window and composer, read again while `on`. */
function usePlacement(on: boolean): BadgePlacement {
  const [p, setP] = useState(() => setupBadgePlacement(readView(), readComposer()));
  useEffect(() => {
    if (!on) return;
    const update = () => {
      const next = setupBadgePlacement(readView(), readComposer());
      setP((prev) => (JSON.stringify(prev) === JSON.stringify(next) ? prev : next));
    };
    update();
    window.addEventListener("resize", update);
    const t = setInterval(update, LAYOUT_READ_MS);
    return () => {
      window.removeEventListener("resize", update);
      clearInterval(t);
    };
  }, [on]);
  return p;
}

const inset = (px: number, side: "right" | "bottom") => `calc(${px}px + env(safe-area-inset-${side}, 0px))`;

export type SetupBadgeViewProps = Pick<OnboardingProgressRenderProps, "memberReview" | "memberLabel" | "onDeclineLink" | "steps" | "details" | "busy" | "loaded" | "onAction" | "onLater" | "onRefresh">;

/** The badge and its card (pure over the steps; the open/folded choice is setupBadgePref). */
export function SetupBadgeView({ memberReview, memberLabel, onDeclineLink, steps, details = [], busy, loaded, onAction, onLater, onRefresh }: SetupBadgeViewProps) {
  const reviewRef = useRef<HTMLDivElement>(null);
  const orchard = orchardSetup();
  const expanded = useSetupBadgeExpanded();
  const sum = setupBadgeSummary(steps);
  const shown = loaded && !sum.complete;
  const place = usePlacement(shown);
  const badgeRef = useRef<HTMLButtonElement | null>(null);
  const titleRef = useRef<HTMLSpanElement | null>(null);
  // Focus follows the member's own open/close, never a restored choice on mount.
  const focusNext = useRef<"card" | "badge" | null>(null);
  useEffect(() => {
    if (focusNext.current === "card") titleRef.current?.focus();
    else if (focusNext.current === "badge") badgeRef.current?.focus();
    focusNext.current = null;
  }, [expanded]);

  if (!shown) return null;

  const open = () => {
    focusNext.current = "card";
    setSetupBadgeExpanded(true);
  };
  const close = () => {
    focusNext.current = "badge";
    setSetupBadgeExpanded(false);
  };
  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    if (e.key !== "Escape") return;
    e.stopPropagation();
    close();
  };

  const still = reducedMotion();
  const bottom = expanded ? place.cardBottom : place.badgeBottom;
  const anchor: CSSProperties = {
    position: "fixed",
    right: inset(place.right, "right"),
    bottom: inset(bottom, "bottom"),
    zIndex: SETUP_BADGE_Z,
    display: "flex",
    flexDirection: "column",
    alignItems: "flex-end",
    pointerEvents: "none",
  };
  const label = `Membership setup: ${sum.done} of ${sum.total} steps done.${sum.alert ? " A step needs you." : ""} Show the steps`;

  return (
    <div className={orchard ? "oset oset-badge" : undefined} data-testid="setup-badge-anchor" data-bottom={bottom} style={anchor}>
      {expanded ? (
        <section
          id="setup-badge-card"
          data-testid="setup-badge-card"
          role="region"
          aria-labelledby="setup-badge-card-title"
          onKeyDown={onKeyDown}
          className="surface"
          style={{
            pointerEvents: "auto",
            width: place.cardWidth,
            maxHeight: place.cardMaxHeight,
            overflowY: "auto",
            boxSizing: "border-box",
            padding: "12px 14px",
            display: "flex",
            flexDirection: "column",
            gap: 10,
            background: "var(--srf-0, #fff)",
            boxShadow: "var(--shadow-lift, var(--shadow-2))",
            transition: still ? "none" : "opacity 160ms ease, transform 160ms ease",
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <span id="setup-badge-card-title" ref={titleRef} tabIndex={-1} className="eyebrow" style={{ outline: "none" }}>
              Membership setup
            </span>
            <span style={{ fontSize: 11.5, color: "var(--tx-3)" }}>
              {sum.done} of {sum.total} done
            </span>
            <span style={{ marginLeft: "auto", display: "flex", gap: 4 }}>
              <button type="button" className="btn btn-ghost btn-sm" onClick={onRefresh} disabled={busy} data-testid="setup-badge-refresh">
                {busy ? "Checking" : "Check again"}
              </button>
              <button type="button" className="btn btn-ghost btn-sm" onClick={close} aria-label="Hide setup steps" data-testid="setup-badge-hide">
                Hide
              </button>
            </span>
          </div>
          {orchard && <SetupTrack {...sum} />}
          <span style={{ fontSize: 11.5, lineHeight: 1.45, color: "var(--tx-3)" }}>Review any requests below. Checks turn green as each step is confirmed.</span>
          <ol style={{ listStyle: "none", margin: 0, padding: 0, display: "flex", flexDirection: "column", gap: 8 }}>
            {steps.map((st) => (
              <li key={st.id} data-step={st.id} data-state={st.state} style={{ display: "grid", gridTemplateColumns: "16px minmax(0,1fr)", gap: 8, alignItems: "start" }}>
                <span aria-hidden style={{ color: TONE[st.state], fontWeight: 600, textAlign: "center", fontSize: 12.5 }}>
                  {MARK[st.state]}
                </span>
                <div style={{ display: "flex", flexDirection: "column", gap: 2, minWidth: 0 }}>
                  <span style={{ fontSize: 12.5, fontWeight: 500, color: st.state === "waiting" ? "var(--tx-2)" : "var(--tx-1)" }}>
                    {st.title}
                    {st.optional && st.state !== "done" ? <span style={{ fontWeight: 400, color: "var(--tx-3)" }}> (optional)</span> : null}
                  </span>
                  {st.state !== "done" && <span style={{ fontSize: 11.5, lineHeight: 1.45, color: "var(--tx-2)", overflowWrap: "anywhere" }}>{st.text}</span>}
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
                  {((st.action && !(st.id === "member-token" && memberReview)) || (st.id === "id-verified" && st.state === "action")) && (
                    <span style={{ display: "flex", gap: 6, marginTop: 4, flexWrap: "wrap" }}>
                      {st.action && (
                        <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => onAction(st.action as StepAction)} data-testid={"onboarding-action-" + st.action}>
                          {st.id === "member-token" && memberLabel || ACTION_LABEL[st.action]}
                        </button>
                      )}
                      {st.id === "member-token" && onDeclineLink && <button type="button" className="btn btn-ghost btn-sm" disabled={busy} onClick={onDeclineLink}>Cancel</button>}
                      {st.id === "id-verified" && st.state === "action" && (
                        <button type="button" className="btn btn-ghost btn-sm" onClick={onLater} data-testid="onboarding-kyc-later">
                          Later
                        </button>
                      )}
                    </span>
                  )}
                </div>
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
      ) : (
        <button
          ref={badgeRef}
          type="button"
          data-testid="setup-badge"
          data-alert={sum.alert ? "true" : "false"}
          aria-expanded={false}
          aria-label={label}
          title={sum.alert ? "A setup step needs you" : "Membership setup"}
          onClick={open}
          style={{
            pointerEvents: "auto",
            height: BADGE_HEIGHT,
            maxWidth: place.badgeMaxWidth,
            boxSizing: "border-box",
            display: "inline-flex",
            alignItems: "center",
            gap: 8,
            padding: "0 14px",
            borderRadius: 999,
            border: "1px solid " + (sum.alert ? "var(--warn, var(--line-2))" : "var(--line-2)"),
            background: "var(--srf-0, #fff)",
            color: "var(--tx-1)",
            boxShadow: "var(--shadow-2)",
            fontSize: 12.5,
            fontWeight: 500,
            whiteSpace: "nowrap",
            overflow: "hidden",
            textOverflow: "ellipsis",
            cursor: "pointer",
            transition: still ? "none" : "border-color 160ms ease",
          }}
        >
          {orchard && !sum.alert && <span className="oset-badge-leaf" aria-hidden="true" />}
          {sum.alert && <span data-testid="setup-badge-alert-dot" aria-hidden style={{ width: 8, height: 8, borderRadius: 999, background: "var(--warn, #c98a00)", flexShrink: 0 }} />}
          <span>
            Membership {sum.done}/{sum.total}
          </span>
        </button>
      )}
    </div>
  );
}

export interface SetupBadgeProps {
  store: Store;
  s: AppState;
  /** For tests; the desktop reads otherwise. */
  io?: ProgressIo;
  /** For tests; the build's mode otherwise. */
  mode?: "sim" | "tauri";
}

/** The shell's corner badge: OnboardingProgress's live steps, shown as SetupBadgeView. Nothing
 *  outside the desktop app or signed out (OnboardingProgress decides). */
export function SetupBadge({ store, s, io, mode }: SetupBadgeProps) {
  return <OnboardingProgress store={store} s={s} io={io} mode={mode} render={(p) => <SetupBadgeView {...p} />} />;
}
