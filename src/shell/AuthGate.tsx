// L3-WP02 step 1: the launch auth gate, moved out of App.tsx unchanged (lane L3 section 4).
import { useState } from "react";
import { store } from "./store";
import { LoaderMark } from "../components/LoaderMark";
import marqueeBlack from "../assets/brand/citrate_marquee_black.svg";
import { useNetworkLabel } from "./networkCompat";

/**
 * The launch auth gate (CORE-A3 security). In a Tauri build the app must NEVER
 * render an authenticated surface (the Shell, or any post-sign-in onboarding
 * stage) for a signed-out session — no session is persisted across launches
 * (HIPAA sign-out-by-default), so every launch lands here until a real
 * authority sign-in folds a live claim. This closes the hole where a persisted
 * `stage: "done"` booted straight into the Shell showing the sim persona.
 */
export function AuthGate() {
  // Join 3 V-02 (fed#353): the genesis-checked network name, never the chain id alone.
  const networkName = useNetworkLabel();
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const signIn = async () => {
    setBusy(true);
    setErr(null);
    try {
      await store.authLogin();
      // On success `signedIn` flips true and Root re-renders past this gate.
    } catch {
      setErr("Sign-in was cancelled or could not be completed. Please try again.");
    } finally {
      setBusy(false);
    }
  };
  return (
    <div
      data-register="charter"
      className="lattice-dots"
      style={{ height: "100vh", display: "flex", flexDirection: "column", alignItems: "center", justifyContent: "center", gap: 24, background: "var(--srf-0)", padding: "48px 24px", textAlign: "center" }}
    >
      <div style={{ width: 140, height: 140 }}>
        <LoaderMark size={140} />
      </div>
      <img src={marqueeBlack} alt="Citrate" style={{ height: 18 }} />
      <div style={{ maxWidth: 460, display: "flex", flexDirection: "column", gap: 12, alignItems: "center" }}>
        <div style={{ fontFamily: "var(--font-display)", fontWeight: 400, fontSize: 28, lineHeight: 1.12, letterSpacing: "-0.011em", color: "var(--tx-1)" }}>
          Sign in to continue
        </div>
        <p style={{ fontSize: 14.5, lineHeight: 1.6, color: "var(--tx-2)", margin: 0 }}>
          Citrate Core signs out on every launch. Confirm it's you: your system browser opens auth.citrate.ai
          (passkey, email, Google, or sign-in-with-Ethereum). Credentials never touch this app.
        </p>
      </div>
      {!busy && (
        <button className="btn btn-primary btn-lg" onClick={signIn}>
          Continue in your browser
        </button>
      )}
      {busy && (
        <div className="surface" style={{ display: "flex", alignItems: "center", gap: 16, padding: "16px 20px" }}>
          <div style={{ width: 40, height: 40, flexShrink: 0 }}>
            <LoaderMark size={40} />
          </div>
          <div style={{ display: "flex", flexDirection: "column", gap: 3, textAlign: "left" }}>
            <div style={{ fontSize: 14, fontWeight: 500 }}>Waiting for your browser…</div>
            <div className="mono" style={{ fontSize: 11, color: "var(--tx-3)" }}>auth.citrate.ai · loopback PKCE</div>
          </div>
          {/* rc.5 FIX 2: the sign-in is in the system browser; closing that tab sends
              nothing back, so Cancel ends the wait here. */}
          <button className="btn btn-ghost btn-sm" onClick={() => void store.cancelSignIn()}>
            Cancel
          </button>
        </div>
      )}
      {err && <div style={{ fontSize: 12.5, color: "var(--danger)", maxWidth: 420 }}>{err}</div>}
      <div className="mono" style={{ fontSize: 10, letterSpacing: ".1em", textTransform: "uppercase", color: "var(--tx-3)" }}>
        {networkName} · session never stored on disk
      </div>
    </div>
  );
}
