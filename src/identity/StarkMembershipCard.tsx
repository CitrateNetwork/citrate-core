// =====================================================================
// citrate-core — TOK1B membership identity + mint card (B21)
//
// Shows the device's membership identity commitment (public; the member gives it to their
// attestor), creates one on request, and runs the mint: core proves membership on this device
// (stages shown as a progress bar) and opens the mint in the Signature Ceremony. The seed and the
// secret never reach this view (core holds them; see starkMembership.ts).
// =====================================================================
import { useEffect, useState, type CSSProperties } from "react";
import {
  createStarkIdentity,
  defaultStarkIo,
  loadStarkIdentity,
  requestStarkMint,
  shortHex,
  starkProgress,
  type StarkIdentity,
  type StarkMintPrepared,
  type StarkStage,
} from "./starkMembership";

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
  prepared: StarkMintPrepared | null;
  attestor: string;
  onAttestor: (s: string) => void;
  onCreate: () => void;
  onMint: () => void;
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
          <button className="btn primary" disabled={p.busy} onClick={p.onMint} data-testid="stark-mint">
            Prove membership and mint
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
      {p.prepared && (
        <div style={note} data-testid="stark-prepared">
          Proof made in {p.prepared.proveMs} ms ({Math.round(p.prepared.proofBytes / 1024)} KB). Approve the mint in the Signature Ceremony.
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
  const [prepared, setPrepared] = useState<StarkMintPrepared | null>(null);
  const [attestor, setAttestor] = useState("");

  useEffect(() => {
    let live = true;
    defaultStarkIo()
      .then((io) => loadStarkIdentity(io))
      .then((id) => live && setIdentity(id))
      .catch((e) => live && setError(message(e)));
    return () => {
      live = false;
    };
  }, []);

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
      prepared={prepared}
      attestor={attestor}
      onAttestor={setAttestor}
      onCreate={() => run(async () => setIdentity(await createStarkIdentity(await defaultStarkIo())))}
      onMint={() =>
        run(async () => {
          setPrepared(null);
          setStage(null);
          setPrepared(await requestStarkMint(await defaultStarkIo(), attestor, setStage));
        })
      }
    />
  );
}
