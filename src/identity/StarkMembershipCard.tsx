// =====================================================================
// citrate-core — TOK1B membership identity + mint card (B21)
//
// Shows the device's membership identity commitment (public; the member gives it to their
// attestor), creates one on request, and runs the mint. The mint is the member PQAccount's
// sponsored UserOp (pqMint.ts); there is no wallet-EOA mint (PQ-mandatory, owner R3.1). Core
// proves membership on this device (stages shown as a progress bar), registers the account with
// the member's identity first (its own approval: the sponsor pays only for a registered account),
// builds the mint as a sponsored operation from that account, and holds it for the member's
// approval (HIC-1: what it does, who pays, the hash that is signed). Approve signs and sends;
// Cancel signs nothing. The seed and the keys never reach this view (core holds them; see
// starkMembership.ts and pqMint.ts).
// =====================================================================
import { useEffect, useState, type CSSProperties } from "react";
import {
  createStarkIdentity,
  defaultStarkIo,
  loadStarkIdentity,
  shortHex,
  starkProgress,
  type StarkIdentity,
  type StarkStage,
} from "./starkMembership";
import {
  NO_GUARDIANS_WARNING,
  approvePqBind,
  approvePqMint,
  bindSummary,
  cancelPqBind,
  cancelPqMint,
  loadPqAccount,
  mintSummary,
  pqMintStatus,
  preparePqBind,
  preparePqMint,
  statusLine,
  type PqAccountView,
  type PqBindReady,
  type PqMintReady,
  type PqMintStatus,
} from "./pqMint";

/** How often the card asks for the sent mint's receipt, and for how long. */
const POLL_MS = 4000;
const POLL_TRIES = 75;

const eyebrow: CSSProperties = {
  fontFamily: "var(--font-mono)",
  fontSize: 11,
  fontWeight: 500,
  letterSpacing: ".14em",
  textTransform: "uppercase",
  color: "var(--tx-3)",
};
const note: CSSProperties = { fontSize: 11.5, color: "var(--tx-3)", lineHeight: 1.5 };

const message = (e: unknown): string => (e instanceof Error ? e.message : typeof e === "string" ? e : String(e));

export interface StarkMembershipViewProps {
  identity: StarkIdentity | null;
  error: string | null;
  busy: boolean;
  stage: StarkStage | null;
  /** The member's post-quantum account (null while loading or when the network has none). */
  account: PqAccountView | null;
  /** A mint waiting for the member's approval. */
  ready: PqMintReady | null;
  /** The account's identity binding waiting for the member's approval (before the first mint). */
  binding: PqBindReady | null;
  /** The sent mint's operation hash and its last known state. */
  sent: { hash: string; status: PqMintStatus | null } | null;
  attestor: string;
  onAttestor: (s: string) => void;
  onCreate: () => void;
  onMint: () => void;
  onApprove: () => void;
  onCancel: () => void;
}

export function StarkMembershipView(p: StarkMembershipViewProps) {
  const prog = starkProgress(p.stage);
  return (
    <div className="surface" style={{ padding: 20, display: "flex", flexDirection: "column", gap: 12 }} data-testid="stark-membership">
      <div style={eyebrow}>Membership · private proof</div>
      <div style={{ fontSize: 15, fontWeight: 500 }}>Membership identity</div>
      {p.identity?.commitment ? (
        <div style={note} data-testid="stark-commitment">
          Your identity commitment (give it to your attestor):{" "}
          <span className="mono" title={p.identity.commitment}>
            {shortHex(p.identity.commitment)}
          </span>
        </div>
      ) : (
        <div style={note}>
          No membership identity on this device yet. It is made and kept here, sealed; only its public commitment is shown.
        </div>
      )}
      {!p.identity?.commitment && (
        <button className="btn" disabled={p.busy || p.identity === null} onClick={p.onCreate} data-testid="stark-create">
          Create membership identity
        </button>
      )}
      {p.identity?.commitment && (
        <>
          <label style={note}>
            Attestor address
            <input
              className="input mono"
              value={p.attestor}
              onChange={(e) => p.onAttestor(e.target.value)}
              placeholder="0x…"
              disabled={p.busy}
              data-testid="stark-attestor"
            />
          </label>
          <div style={note} data-testid="pq-account">
            {p.account?.address ? (
              <>
                Your post-quantum account:{" "}
                <span className="mono" title={p.account.address}>
                  {shortHex(p.account.address)}
                </span>
              </>
            ) : (
              "Your post-quantum account is made on this device with your first mint (its key is sealed here; your wallet key co-signs)."
            )}
          </div>
          <div style={{ ...note, color: "var(--warn)" }} data-testid="pq-no-guardians">
            {NO_GUARDIANS_WARNING}
          </div>
          <button className="btn primary" disabled={p.busy || p.ready !== null || p.binding !== null} onClick={p.onMint} data-testid="stark-mint">
            Prove membership and prepare the mint
          </button>
        </>
      )}
      {p.stage && (
        <div data-testid="stark-progress">
          <div style={{ height: 6, borderRadius: 3, background: "var(--bg-3)" }}>
            <div style={{ width: `${prog.pct}%`, height: 6, borderRadius: 3, background: prog.done ? "var(--ok)" : "var(--accent)" }} />
          </div>
          <div style={note}>{prog.label}</div>
        </div>
      )}
      {p.binding && (
        <div style={{ display: "flex", flexDirection: "column", gap: 8 }} data-testid="pq-bind-confirm">
          <div style={{ fontSize: 13.5, fontWeight: 500 }}>Register your post-quantum account?</div>
          {bindSummary(p.binding).map((line) => (
            <div key={line} style={{ ...note, wordBreak: "break-all" }}>
              {line}
            </div>
          ))}
          <div style={note}>
            Nothing has been signed or sent yet. This approval expires in {Math.max(1, Math.round(p.binding.expiresInSecs / 60))} minutes; the mint is
            prepared right after.
          </div>
          <div style={{ display: "flex", gap: 8 }}>
            <button className="btn primary" disabled={p.busy} onClick={p.onApprove} data-testid="pq-approve">
              Approve and register
            </button>
            <button className="btn" disabled={p.busy} onClick={p.onCancel} data-testid="pq-cancel">
              Cancel
            </button>
          </div>
        </div>
      )}
      {p.ready && (
        <div style={{ display: "flex", flexDirection: "column", gap: 8 }} data-testid="pq-confirm">
          <div style={{ fontSize: 13.5, fontWeight: 500 }}>Approve this mint?</div>
          {mintSummary(p.ready).map((line) => (
            <div key={line} style={{ ...note, wordBreak: "break-all" }}>
              {line}
            </div>
          ))}
          <div style={note}>Nothing has been signed or sent yet. This approval expires in {Math.round(p.ready.expiresInSecs / 60)} minutes.</div>
          <div style={{ display: "flex", gap: 8 }}>
            <button className="btn primary" disabled={p.busy} onClick={p.onApprove} data-testid="pq-approve">
              Approve and send
            </button>
            <button className="btn" disabled={p.busy} onClick={p.onCancel} data-testid="pq-cancel">
              Cancel
            </button>
          </div>
        </div>
      )}
      {p.sent && (
        <div style={{ ...note, wordBreak: "break-all" }} data-testid="pq-status">
          {statusLine(p.sent.status, p.sent.hash)}
        </div>
      )}
      {p.error && (
        <div style={{ ...note, color: "var(--danger)" }} data-testid="stark-error">
          {p.error}
        </div>
      )}
    </div>
  );
}

/** The live card: loads the identity from core and runs the calls. */
export function StarkMembershipCard() {
  const [identity, setIdentity] = useState<StarkIdentity | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [stage, setStage] = useState<StarkStage | null>(null);
  const [account, setAccount] = useState<PqAccountView | null>(null);
  const [ready, setReady] = useState<PqMintReady | null>(null);
  const [binding, setBinding] = useState<PqBindReady | null>(null);
  const [sent, setSent] = useState<{ hash: string; status: PqMintStatus | null } | null>(null);
  const [attestor, setAttestor] = useState("");

  useEffect(() => {
    let live = true;
    defaultStarkIo()
      .then(async (io) => {
        const id = await loadStarkIdentity(io);
        if (live) setIdentity(id);
        const acct = await loadPqAccount(io);
        if (live) setAccount(acct);
      })
      .catch((e) => live && setError(message(e)));
    return () => {
      live = false;
    };
  }, []);

  // After sending: ask for the receipt until the mint is in a block (or the card gives up and says so).
  useEffect(() => {
    if (!sent || sent.status?.state === "included") return;
    let live = true;
    let tries = 0;
    const tick = async () => {
      if (!live) return;
      tries++;
      try {
        const status = await pqMintStatus(await defaultStarkIo(), sent.hash);
        if (!live) return;
        if (status.state === "included") {
          setSent({ hash: sent.hash, status });
          return;
        }
      } catch (e) {
        if (live) setError(message(e));
      }
      if (tries < POLL_TRIES) setTimeout(tick, POLL_MS);
      else if (live) setError("The mint was sent but is not in a block after 5 minutes. Check its operation hash on the explorer.");
    };
    const t = setTimeout(tick, POLL_MS);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [sent]);

  const run = async (f: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await f();
    } catch (e) {
      setError(message(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <StarkMembershipView
      identity={identity}
      error={error}
      busy={busy}
      stage={stage}
      account={account}
      ready={ready}
      binding={binding}
      sent={sent}
      attestor={attestor}
      onAttestor={setAttestor}
      onCreate={() => run(async () => setIdentity(await createStarkIdentity(await defaultStarkIo())))}
      onMint={() =>
        run(async () => {
          setReady(null);
          setBinding(null);
          setSent(null);
          setStage(null);
          const io = await defaultStarkIo();
          // The sponsor pays only for an account registered with the member's identity
          // (bundler#25): register it first, with its own approval, when identity has no binding.
          const b = await preparePqBind(io);
          setAccount({ address: b.account, guardians: 0 });
          if (!b.bound) {
            setBinding(b);
            return;
          }
          setReady(await preparePqMint(io, attestor, setStage));
        })
      }
      onApprove={() =>
        run(async () => {
          const io = await defaultStarkIo();
          if (binding) {
            const b = binding;
            setBinding(null);
            if (!(await approvePqBind(io, b))) throw new Error("identity did not record the registration; nothing was proved or sent.");
            setReady(await preparePqMint(io, attestor, setStage));
            return;
          }
          if (!ready) return;
          const r = ready;
          setReady(null);
          const hash = await approvePqMint(io, r);
          setSent({ hash, status: null });
        })
      }
      onCancel={() =>
        run(async () => {
          const io = await defaultStarkIo();
          if (binding) {
            const b = binding;
            setBinding(null);
            await cancelPqBind(io, b);
            return;
          }
          if (!ready) return;
          const r = ready;
          setReady(null);
          setStage(null);
          await cancelPqMint(io, r);
        })
      }
    />
  );
}
