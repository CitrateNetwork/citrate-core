// =====================================================================
// citrate-core — Recovery guardians card (GUARDIANS-064, 0.6.4)
//
// Optional. Shows "2 of 3 guardians set" (core's reading of the member account on the network),
// a waiting recovery with Stop, the member's own guardian address to give to others, and a
// setup: names and member account addresses of 2 to 5 people, any 2 of 3 by default. The setup
// is one sponsored call the member approves here (HIC-1); nothing is signed before Approve.
// Pure view (GuardiansView) + container (GuardiansCard), like StarkMembershipCard.
// =====================================================================
import { useCallback, useEffect, useRef, useState, type CSSProperties } from "react";
import { recordUiError } from "../shell/errorRing";
import { callSummary, defaultPqCallIo, toPqCallError, type PqCallReady, type PqCallStatus } from "./pqCall";
import {
  DEFAULT_SLOTS,
  HOW_TO_GET_AN_ADDRESS,
  MAX_GUARDIANS,
  MIN_GUARDIANS,
  RECOVERY_LATER,
  WHAT_GUARDIANS_DO,
  approveGuardianCall,
  cancelGuardianCall,
  cardHeadline,
  defaultThreshold,
  draftProblem,
  guardianCallStatus,
  loadGuardians,
  pendingLine,
  planLine,
  prepareGuardians,
  prepareStopRecovery,
  sentLine,
  shortAddr,
  type GuardianDraft,
  type GuardiansStatus,
} from "./guardians";

const POLL_MS = 4000;
const POLL_TRIES = 45;

const eyebrow: CSSProperties = { fontSize: 10.5, letterSpacing: ".08em", textTransform: "uppercase", color: "var(--tx-3)" };
const note: CSSProperties = { fontSize: 11.5, color: "var(--tx-3)", lineHeight: 1.5, margin: 0 };
const row: CSSProperties = { display: "flex", gap: 8, alignItems: "center" };

export interface GuardiansViewProps {
  status: GuardiansStatus | null;
  nowSecs: number;
  setupOpen: boolean;
  drafts: GuardianDraft[];
  threshold: number;
  ready: PqCallReady | null;
  busy: boolean;
  error: string | null;
  sent: string | null;
  copied: boolean;
  onOpenSetup(): void;
  onCloseSetup(): void;
  onDraft(i: number, field: keyof GuardianDraft, value: string): void;
  onAddSlot(): void;
  onRemoveSlot(i: number): void;
  onThreshold(t: number): void;
  onReview(): void;
  onApprove(): void;
  onCancel(): void;
  onStopRecovery(): void;
  onCopyMyAddress(): void;
}

export function GuardiansView(p: GuardiansViewProps) {
  const s = p.status;
  const n = s?.guardians.length ?? 0;
  const filled = p.drafts.filter((d) => d.address.trim() !== "").length;
  const problem = draftProblem(p.drafts, s?.account ?? null);
  const canSetUp = !!s?.available && !!s.account && s.deployed && !s.pendingRecovery && !p.busy && p.ready === null;
  return (
    <div className="surface" style={{ padding: 18, display: "flex", flexDirection: "column", gap: 10 }} data-testid="guardians-card">
      <span style={eyebrow}>Recovery guardians · optional</span>
      <div style={{ fontSize: 13.5, fontWeight: 500 }} data-testid="guardians-headline">
        {cardHeadline(s)}
      </div>

      {s?.pendingRecovery && (
        <div style={{ border: "1px solid var(--danger, #c0392b)", borderRadius: "var(--r-2)", padding: 12, display: "flex", flexDirection: "column", gap: 8 }} data-testid="guardians-pending">
          <p style={{ ...note, color: "var(--danger, #c0392b)", fontSize: 12.5 }}>{pendingLine(s.pendingRecovery.executeAfterSecs, p.nowSecs)}</p>
          <button className="btn primary" disabled={p.busy || p.ready !== null} onClick={p.onStopRecovery} data-testid="guardians-stop">
            Stop recovery
          </button>
        </div>
      )}

      {n > 0 && (
        <>
          <p style={note}>{planLine(n, s?.threshold ?? 0)}</p>
          <ul style={{ margin: 0, paddingLeft: 18, display: "flex", flexDirection: "column", gap: 4 }} data-testid="guardians-list">
            {s?.guardians.map((g) => (
              <li key={g.keyHash} style={{ fontSize: 12.5 }}>
                {g.name ?? "Guardian"}{" "}
                <span className="mono" style={{ fontSize: 11, color: "var(--tx-3)" }} title={g.address ?? g.keyHash}>
                  {g.address ? shortAddr(g.address) : "added on another device"}
                </span>
                {g.stillMatches === false && (
                  <span style={{ color: "var(--warn)", fontSize: 11.5 }} data-testid="guardians-stale">
                    {" "}
                    · changed their keys since; replace them
                  </span>
                )}
              </li>
            ))}
          </ul>
        </>
      )}

      {!p.setupOpen && p.ready === null && (
        <div style={row}>
          <button className="btn" disabled={!canSetUp} onClick={p.onOpenSetup} data-testid="guardians-open-setup">
            {n === 0 ? "Set up guardians" : "Change guardians"}
          </button>
        </div>
      )}

      {p.setupOpen && p.ready === null && (
        <div style={{ display: "flex", flexDirection: "column", gap: 8 }} data-testid="guardians-setup">
          <p style={note}>{WHAT_GUARDIANS_DO}</p>
          <p style={note}>{HOW_TO_GET_AN_ADDRESS}</p>
          {p.drafts.map((d, i) => (
            <div key={i} style={row}>
              <input className="input" style={{ width: 140 }} value={d.name} placeholder="Name (this device only)" onChange={(e) => p.onDraft(i, "name", e.target.value)} disabled={p.busy} data-testid={`guardians-name-${i}`} />
              <input className="input mono" style={{ flex: 1 }} value={d.address} placeholder="0x… member account address" onChange={(e) => p.onDraft(i, "address", e.target.value)} disabled={p.busy} data-testid={`guardians-address-${i}`} />
              {p.drafts.length > MIN_GUARDIANS && (
                <button className="btn" onClick={() => p.onRemoveSlot(i)} disabled={p.busy} title="Remove this row">
                  Remove
                </button>
              )}
            </div>
          ))}
          <div style={row}>
            {p.drafts.length < MAX_GUARDIANS && (
              <button className="btn" onClick={p.onAddSlot} disabled={p.busy} data-testid="guardians-add-slot">
                Add another person
              </button>
            )}
            <label style={{ ...note, display: "flex", gap: 6, alignItems: "center" }}>
              Needed to recover
              <select value={p.threshold} onChange={(e) => p.onThreshold(Number(e.target.value))} disabled={p.busy || filled < MIN_GUARDIANS} data-testid="guardians-threshold">
                {Array.from({ length: Math.max(0, Math.max(filled, MIN_GUARDIANS) - 1) }, (_, k) => k + 2).map((t) => (
                  <option key={t} value={t}>
                    {t} of {Math.max(filled, MIN_GUARDIANS)}
                  </option>
                ))}
              </select>
            </label>
          </div>
          {filled >= MIN_GUARDIANS && <p style={note}>{planLine(filled, p.threshold)} A recovery waits 14 days, and this device can stop it.</p>}
          {problem && filled > 0 && (
            <p style={{ ...note, color: "var(--warn)" }} data-testid="guardians-problem">
              {problem}
            </p>
          )}
          <div style={row}>
            <button className="btn primary" disabled={p.busy || problem !== null} onClick={p.onReview} data-testid="guardians-review">
              Review setup
            </button>
            <button className="btn" disabled={p.busy} onClick={p.onCloseSetup}>
              Not now
            </button>
          </div>
          <p style={note}>Citrate&apos;s sponsor pays the network fee. You approve once with this device.</p>
        </div>
      )}

      {p.ready && (
        <div style={{ border: "1px solid var(--line-2)", borderRadius: "var(--r-2)", padding: 12, display: "flex", flexDirection: "column", gap: 6 }} data-testid="guardians-ready">
          <div style={{ fontSize: 12.5, fontWeight: 500 }}>{p.ready.review?.action ?? "Recovery guardians"}</div>
          {callSummary(p.ready, "Recovery guardians").map((line, i) => (
            <p key={i} style={note}>
              {line}
            </p>
          ))}
          <div style={row}>
            <button className="btn primary" disabled={p.busy} onClick={p.onApprove} data-testid="guardians-approve">
              Approve
            </button>
            <button className="btn" disabled={p.busy} onClick={p.onCancel} data-testid="guardians-cancel">
              Cancel
            </button>
          </div>
        </div>
      )}

      {p.sent && (
        <p style={note} data-testid="guardians-sent">
          {p.sent}
        </p>
      )}
      {p.error && (
        <p style={{ ...note, color: "var(--warn)" }} data-testid="guardians-error">
          {p.error}
        </p>
      )}

      {s?.myGuardianAddress && (
        <div style={{ display: "flex", flexDirection: "column", gap: 4 }} data-testid="guardians-my-address">
          <span style={eyebrow}>Your guardian address</span>
          <div style={row}>
            <span className="mono" style={{ fontSize: 11.5, flex: 1, wordBreak: "break-all" }}>
              {s.myGuardianAddress}
            </span>
            <button className="btn" onClick={p.onCopyMyAddress}>
              {p.copied ? "Copied" : "Copy"}
            </button>
          </div>
          <p style={note}>Give this to someone who asks you to be their guardian.</p>
        </div>
      )}

      <details>
        <summary style={{ ...note, cursor: "pointer" }} data-testid="guardians-lost-device">
          Lost a device?
        </summary>
        <p style={{ ...note, marginTop: 6 }}>{RECOVERY_LATER}</p>
      </details>
    </div>
  );
}

const emptyDrafts = (k: number): GuardianDraft[] => Array.from({ length: k }, () => ({ address: "", name: "" }));

export function GuardiansCard() {
  const [status, setStatus] = useState<GuardiansStatus | null>(null);
  const [setupOpen, setSetupOpen] = useState(false);
  const [drafts, setDrafts] = useState<GuardianDraft[]>(emptyDrafts(DEFAULT_SLOTS));
  const [threshold, setThreshold] = useState(defaultThreshold(DEFAULT_SLOTS));
  const [ready, setReady] = useState<PqCallReady | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [sent, setSent] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const alive = useRef(true);

  const refresh = useCallback(async () => {
    try {
      const io = await defaultPqCallIo();
      const s = await loadGuardians(io);
      if (alive.current) setStatus(s);
    } catch (err) {
      recordUiError("guardians status: " + toPqCallError(err).message);
      if (alive.current) setError(toPqCallError(err).message);
    }
  }, []);

  useEffect(() => {
    alive.current = true;
    void refresh();
    return () => {
      alive.current = false;
    };
  }, [refresh]);

  const run = (f: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    f()
      .catch((err) => {
        recordUiError("guardians: " + toPqCallError(err).message);
        if (alive.current) setError(toPqCallError(err).message);
      })
      .finally(() => {
        if (alive.current) setBusy(false);
      });
  };

  const follow = async (hash: string) => {
    const io = await defaultPqCallIo();
    let last: PqCallStatus | null = null;
    for (let i = 0; i < POLL_TRIES && alive.current; i++) {
      try {
        last = await guardianCallStatus(io, hash);
      } catch {
        last = null;
      }
      if (alive.current) setSent(sentLine(last, hash));
      if (last && last.state !== "pending") break;
      await new Promise((r) => setTimeout(r, POLL_MS));
    }
    await refresh();
  };

  const setDraftCount = (next: GuardianDraft[]) => {
    setDrafts(next);
    const filled = next.filter((d) => d.address.trim() !== "").length;
    setThreshold(defaultThreshold(Math.max(filled, MIN_GUARDIANS)));
  };

  return (
    <GuardiansView
      status={status}
      nowSecs={Math.floor(Date.now() / 1000)}
      setupOpen={setupOpen}
      drafts={drafts}
      threshold={threshold}
      ready={ready}
      busy={busy}
      error={error}
      sent={sent}
      copied={copied}
      onOpenSetup={() => {
        setSent(null);
        setSetupOpen(true);
      }}
      onCloseSetup={() => setSetupOpen(false)}
      onDraft={(i, field, value) => setDraftCount(drafts.map((d, k) => (k === i ? { ...d, [field]: value } : d)))}
      onAddSlot={() => setDraftCount([...drafts, { address: "", name: "" }])}
      onRemoveSlot={(i) => setDraftCount(drafts.filter((_, k) => k !== i))}
      onThreshold={setThreshold}
      onReview={() =>
        run(async () => {
          const io = await defaultPqCallIo();
          const r = await prepareGuardians(io, drafts, threshold);
          if (alive.current) {
            setReady(r);
            setSetupOpen(false);
          }
        })
      }
      onStopRecovery={() =>
        run(async () => {
          const io = await defaultPqCallIo();
          const r = await prepareStopRecovery(io);
          if (alive.current) setReady(r);
        })
      }
      onApprove={() =>
        run(async () => {
          if (!ready) return;
          const r = ready;
          setReady(null);
          const io = await defaultPqCallIo();
          const out = await approveGuardianCall(io, r);
          setSent(out.confirmed ? sentLine(null, out.userOpHash) : (out.note ?? sentLine(null, out.userOpHash)));
          setDrafts(emptyDrafts(DEFAULT_SLOTS));
          void follow(out.userOpHash);
        })
      }
      onCancel={() =>
        run(async () => {
          if (!ready) return;
          const r = ready;
          setReady(null);
          const io = await defaultPqCallIo();
          await cancelGuardianCall(io, r);
        })
      }
      onCopyMyAddress={() => {
        const a = status?.myGuardianAddress;
        if (!a) return;
        void navigator.clipboard
          ?.writeText(a)
          .then(() => {
            if (alive.current) setCopied(true);
          })
          .catch(() => {});
      }}
    />
  );
}
