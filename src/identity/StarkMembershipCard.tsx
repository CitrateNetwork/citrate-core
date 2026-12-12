// =====================================================================
// citrate-core — TOK1B membership identity card (B21)
//
// Shows the device's membership identity commitment (public; the member gives it to their
// attestor) and creates one on request. The seed and the secret never reach this view (core holds
// them; see starkMembership.ts). The mint itself is the member PQAccount's sponsored UserOp
// (pqMint.ts, citrate-core#1645); there is no wallet-EOA mint (PQ-mandatory, owner R3.1).
// =====================================================================
import { useEffect, useState, type CSSProperties } from "react";
import {
  createStarkIdentity,
  defaultStarkIo,
  loadStarkIdentity,
  shortHex,
  type StarkIdentity,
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
  onCreate: () => void;
}

export function StarkMembershipView(p: StarkMembershipViewProps) {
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
      onCreate={() => run(async () => setIdentity(await createStarkIdentity(await defaultStarkIo())))}
    />
  );
}
