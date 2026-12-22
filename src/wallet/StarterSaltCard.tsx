// =====================================================================
// citrate-core: "Get starter SALT" (FAUCET, owner decision D1, 2026-12-14)
//
// One card in the Wallet: where the member's starter SALT for testing the network stands, and one
// button when it can be claimed. Every sentence is core's reading of identity's answer
// (starterSalt.ts). The card is absent until identity has said starter SALT is offered: a first
// read that fails (signed out, session expired, no such route) shows nothing, and a later failure
// is shown beside the state the card already has. The card names the account that is paid and
// says so when it is not the member account this Wallet shows. Nothing here signs: the payment
// is Citrate's, to the member account identity has on record.
// Daily SALT (FAUCET-064): when identity runs its daily mode the card is headed "Daily SALT",
// says "Come back at <local time>" after a payment, and reads again once that time has passed so
// the button returns without the member doing anything.
// Faucet off (SETUP-BADGE-066, owner, 0.6.6 soak): while core reads the faucet's own `/status` as
// off (`faucet_status.offNote`), the card is that one note and identity is not asked. When the
// faucet says on, or its status is not read, the card is what it was.
// =====================================================================
import { useCallback, useEffect, useRef, useState } from "react";
import { scanTxUrl } from "../data/links";
import { faucetApi, type FaucetApi } from "../faucet/faucet";
import {
  STARTER_CARD_START,
  afterStarterAnswer,
  afterStarterFailure,
  claimStarterSalt,
  defaultStarterIo,
  loadStarterSalt,
  shouldPoll,
  showsStarterCard,
  starterAccountNote,
  starterClaimLabel,
  starterComeBack,
  starterErrorText,
  starterHeading,
  starterReopenInMs,
  type StarterCardState,
  type StarterIo,
  type StarterView,
} from "./starterSalt";

/** How often a claim on its way is asked about, and how many times before the card stops asking. */
export const STARTER_POLL_MS = 30_000;
export const STARTER_POLL_TRIES = 20;
/** The longest wait a browser timer holds (about 24.8 days). */
const MAX_TIMER_MS = 2_147_483_000;

export interface StarterSaltViewProps {
  view: StarterView | null;
  error: string | null;
  /** The member account the Wallet shows, when it has one. */
  memberAccount: string | null;
  busy: boolean;
  /** The card stopped asking on its own; the member can ask again. */
  stalled: boolean;
  txUrl: string | null;
  onClaim: () => void;
  onCheck: () => void;
  onOpenTx: () => void;
  /** The time the "Come back at" line is measured from (tests); now by default. */
  nowMs?: number;
}

export function StarterSaltView(p: StarterSaltViewProps) {
  // No state from identity, no card: an error alone is never shown.
  const v = p.view !== null && showsStarterCard(p.view) ? p.view : null;
  if (v === null) return null;
  const note = starterAccountNote(v, p.memberAccount);
  const comeBack = starterComeBack(v, p.nowMs ?? Date.now());
  return (
    <div className="surface" style={{ padding: 18, display: "flex", flexDirection: "column", gap: 10 }} data-testid="starter-salt">
      <span style={{ fontSize: 14, fontWeight: 500 }}>{starterHeading(v, note?.where ?? "unknown")}</span>
      <p style={{ fontSize: 12.5, lineHeight: 1.5, color: "var(--tx-2)", margin: 0 }} data-testid="starter-salt-message">
        {v.message}
      </p>
      {note && (
        <p
          style={{ fontSize: 12, lineHeight: 1.5, color: note.where === "elsewhere" ? "var(--warn)" : "var(--tx-3)", margin: 0 }}
          data-testid="starter-salt-account"
        >
          {note.text}
        </p>
      )}
      {v.state === "sent" && v.txHash && (
        <span className="mono" style={{ fontSize: 10.5, color: "var(--tx-3)", wordBreak: "break-all" }} data-testid="starter-salt-tx">
          transaction{" "}
          {p.txUrl ? (
            <button
              className="mono"
              onClick={p.onOpenTx}
              title="Open on CitrateScan"
              style={{ fontSize: 10.5, color: "var(--accent-text)", cursor: "pointer", background: "none", border: "none", padding: 0, textAlign: "left", wordBreak: "break-all" }}
              data-testid="starter-salt-tx-open"
            >
              {v.txHash} ↗
            </button>
          ) : (
            v.txHash
          )}
        </span>
      )}
      {comeBack && (
        <p style={{ fontSize: 12.5, lineHeight: 1.5, color: "var(--tx-2)", margin: 0 }} data-testid="starter-salt-next">
          {comeBack}
        </p>
      )}
      {p.error && (
        <p style={{ fontSize: 12, lineHeight: 1.5, color: "var(--warn)", margin: 0 }} role="alert" data-testid="starter-salt-error">
          {p.error}
        </p>
      )}
      <span style={{ display: "flex", alignItems: "center", gap: 10 }}>
        {v.canClaim && (
          <button className="btn btn-secondary" disabled={p.busy} onClick={p.onClaim} data-testid="starter-salt-claim">
            {starterClaimLabel(v)}
          </button>
        )}
        {(p.error !== null || p.stalled || (!v.canClaim && v.state !== "sent")) && (
          <button className="btn btn-ghost btn-sm" disabled={p.busy} onClick={p.onCheck} data-testid="starter-salt-check">
            Check again
          </button>
        )}
        {v.canClaim && (
          <span className="mono" style={{ fontSize: 10, color: "var(--tx-3)" }}>
            no approval needed · Citrate sends it
          </span>
        )}
      </span>
    </div>
  );
}

export interface StarterSaltCardProps {
  /** The member account the Wallet shows, so the card can say whether the paid account is this one. */
  account?: string | null;
  /** Called once when the payment is seen, so the Wallet reads the balance again. */
  onPaid?: () => void;
  /** Opens the payment's explorer page in the system browser (the Wallet's own opener). */
  onOpen?: (url: string) => void;
  /** Test seam; the desktop bridge by default. */
  io?: StarterIo;
  /** Where the faucet's off note comes from (test seam); core's `faucet_status` by default. */
  faucet?: FaucetApi | null;
}

/** The faucet's off note as core reads it: undefined while reading, null when not off or not read. */
function useFaucetOffNote(api: FaucetApi | null): string | null | undefined {
  const [note, setNote] = useState<string | null | undefined>(api ? undefined : null);
  useEffect(() => {
    if (!api) return;
    let live = true;
    api
      .status()
      .then((st) => {
        if (live) setNote(st.offNote || null);
      })
      .catch(() => {
        if (live) setNote(null); // not read: the card asks identity as before
      });
    return () => {
      live = false;
    };
  }, [api]);
  return note;
}

export function StarterSaltCard({ faucet, ...props }: StarterSaltCardProps) {
  const note = useFaucetOffNote(faucet === undefined ? faucetApi() : faucet);
  if (note === undefined) return null;
  if (note) {
    return (
      <div className="surface" data-testid="faucet-off-note" role="status" style={{ padding: "12px 16px", fontSize: 12.5, lineHeight: 1.5, color: "var(--tx-2)" }}>
        {note}
      </div>
    );
  }
  return <StarterSaltClaim {...props} />;
}

function StarterSaltClaim({ account, onPaid, onOpen, io }: Omit<StarterSaltCardProps, "faucet">) {
  const [card, setCard] = useState<StarterCardState>(STARTER_CARD_START);
  const { view, error } = card;
  const [busy, setBusy] = useState(false);
  const [tries, setTries] = useState(0);
  const alive = useRef(true);
  // The payment last reported to the Wallet (daily SALT pays again on later days).
  const paid = useRef<string | null>(null);
  const offered = useRef(false);
  const paidCb = useRef(onPaid);
  paidCb.current = onPaid;

  const take = useCallback((v: StarterView | null) => {
    if (!alive.current) return;
    offered.current = showsStarterCard(v);
    setCard((c) => afterStarterAnswer(c, v));
    if (v?.state === "sent" && paid.current !== (v.txHash ?? "")) {
      paid.current = v.txHash ?? "";
      paidCb.current?.();
    }
  }, []);

  const run = useCallback(
    async (claim: boolean) => {
      setBusy(true);
      try {
        const x = io ?? (await defaultStarterIo());
        take(claim ? await claimStarterSalt(x) : await loadStarterSalt(x));
      } catch (e) {
        if (!alive.current) return;
        // Before identity has offered starter SALT a failure is not the member's to act on: it
        // is kept for support in the log and the card stays absent.
        if (!offered.current) console.warn("[starter-salt] no state yet:", starterErrorText(e));
        setCard((c) => afterStarterFailure(c, e));
      } finally {
        if (alive.current) setBusy(false);
      }
    },
    [io, take],
  );

  useEffect(() => {
    alive.current = true;
    void run(false);
    return () => {
      alive.current = false;
    };
  }, [run]);

  const polling = shouldPoll(view) && error === null && tries < STARTER_POLL_TRIES;
  useEffect(() => {
    if (!polling) return;
    const t = setTimeout(() => {
      setTries((n) => n + 1);
      void run(false);
    }, STARTER_POLL_MS);
    return () => clearTimeout(t);
  }, [polling, tries, run]);

  // Daily SALT: read again once the next claim opens, so the button comes back on its own.
  useEffect(() => {
    if (view === null) return;
    const wait = starterReopenInMs(view, Date.now());
    if (wait === null) return;
    const t = setTimeout(() => void run(false), Math.min(wait, MAX_TIMER_MS));
    return () => clearTimeout(t);
  }, [view, run]);

  const txUrl = onOpen && view?.txHash ? scanTxUrl(view.txHash) : null;
  return (
    <StarterSaltView
      view={view}
      error={error}
      memberAccount={account ?? null}
      busy={busy}
      stalled={shouldPoll(view) && tries >= STARTER_POLL_TRIES}
      txUrl={txUrl}
      onOpenTx={() => {
        if (txUrl) onOpen?.(txUrl);
      }}
      onClaim={() => void run(true)}
      onCheck={() => {
        setTries(0);
        void run(false);
      }}
    />
  );
}
