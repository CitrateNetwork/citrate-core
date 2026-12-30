// L3-WP02: the launch auth gate, moved out of App.tsx (lane L3 section 4). It shows the launch
// resume ("Unlocking your session") until the sealed session is read, then the sign-in prompt,
// which says why when a session ended or could not be unlocked.
import { useEffect, useState } from "react";
import { OrchardEntry, orchardSetup } from "../onboarding/OrchardSetup";
import { BrowserHelp, ChooseBrowser } from "../onboarding/SignInBrowser";
import { authLogin, browserSignInProblem } from "./actions/l3/auth";
import { store } from "./store";
import { REFRESH_LIFETIME_DAYS, RESUME_BOUND_MS, resumeTimedOut, useAuthResume } from "./session/resume";
import { eraseNotice } from "./session/signOut";
import { LoaderMark } from "../components/LoaderMark";
import marqueeBlack from "../assets/brand/citrate_marquee_black.svg";
import { useNetworkLabel } from "./networkCompat";
import { memberCleanup, retryMemberCleanup } from "./session/sensitiveData";
import { SignOutEraseNotice } from "./session/groupHistoryErase";

/**
 * The launch auth gate (CORE-A3 security). In a Tauri build the app must NEVER
 * render an authenticated surface (the Shell, or any post-sign-in onboarding
 * stage) for a signed-out session. The identity fields are not persisted in
 * webview storage (HIPAA), so a launch renders this gate until the sealed
 * refresh token is refreshed (resumeSession) or a real authority sign-in folds
 * a live claim. This closes the hole where a persisted `stage: "done"` booted
 * straight into the Shell showing the sim persona.
 */
export function AuthGate() {
  // Join 3 V-02 (fed#353): the genesis-checked network name, never the chain id alone.
  const networkName = useNetworkLabel();
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const { authResume, ended } = useAuthResume();
  const resuming = authResume === "resuming";
  // A resume that never settles must not strand the member on "Unlocking" (lane risk note).
  useEffect(() => {
    if (!resuming) return;
    const t = setTimeout(resumeTimedOut, RESUME_BOUND_MS);
    return () => clearTimeout(t);
  }, [resuming]);
  const signIn = async (chooseBrowser = false) => {
    setBusy(true);
    setErr(null);
    try {
      if (chooseBrowser) await authLogin(store, true);
      else await store.authLogin();
      // On success `signedIn` flips true and Root re-renders past this gate.
    } catch (error) {
      setErr(browserSignInProblem(error));
    } finally {
      setBusy(false);
    }
  };
  const cleanup = memberCleanup.use();
  const orchard = orchardSetup();
  const content = (
    <>
      {!orchard && <div style={{ width: 140, height: 140 }}><LoaderMark size={140} /></div>}
      {orchard && resuming && <div className="oset-unlocking"><LoaderMark size={44} /></div>}
      <img src={marqueeBlack} alt="Citrate" style={{ height: 18 }} />
      <div className={orchard ? "oset-intro" : undefined} style={{ maxWidth: 460, display: "flex", flexDirection: "column", gap: 12, alignItems: "center" }}>
        {orchard ? <h1>{resuming ? "Unlocking your session" : "Sign in to continue"}</h1> : <div style={{ fontFamily: "var(--font-display)", fontWeight: 400, fontSize: 28, lineHeight: 1.12, letterSpacing: "-0.011em", color: "var(--tx-1)" }}>
          {resuming ? "Unlocking your session" : "Sign in to continue"}
        </div>}
        {!resuming && ended && (
          <div role="status" style={{ fontSize: 13.5, fontWeight: 500, color: "var(--tx-1)" }}>
            {eraseNotice(ended) ?? (ended === "ended" ? "Your session ended. Sign in again." : "We could not unlock your session. Sign in again.")}
          </div>
        )}
        <p style={{ fontSize: 14.5, lineHeight: 1.6, color: "var(--tx-2)", margin: 0 }}>
          {resuming
            ? "Reading your sealed session on this computer and renewing it with auth.citrate.ai."
            : "Your system browser opens auth.citrate.ai (passkey, email, Google, or sign-in-with-Ethereum). Credentials never touch this app. After you sign in, your session stays sealed on this computer for up to " +
              REFRESH_LIFETIME_DAYS +
              " days, in the custody vault your system keychain unlocks, so the next launch does not ask again."}
        </p>
      </div>
      {!resuming && cleanup.unavailable && (
        <div role="alert" style={{ display: "grid", gap: 10, maxWidth: 420 }}>
          <strong>Local storage is unavailable</strong>
          <span>Core needs to check the last sign-out before opening a session. Restore access and try again.</span>
          <button className="btn btn-primary" onClick={() => retryMemberCleanup()}>Check local storage again</button>
        </div>
      )}
      {!resuming && cleanup.pending && (
        <div role="alert" style={{ display: "grid", gap: 10, maxWidth: 420 }}>
          <strong>Local cleanup is incomplete</strong>
          <span>Some drafts or settings may remain on this device. Check storage access and free space, then retry before signing in.</span>
          {!cleanup.recorded && <span>Core could not save a retry reminder. Keep this window open until cleanup finishes.</span>}
          <button className="btn btn-primary" onClick={() => retryMemberCleanup()}>Retry local cleanup</button>
        </div>
      )}
      {!busy && !resuming && !cleanup.pending && !cleanup.unavailable && (
        <>
          <button className="btn btn-primary btn-lg" onClick={() => void signIn()}>
            Continue in your browser
          </button>
          <ChooseBrowser onChoose={() => void signIn(true)} />
        </>
      )}
      {busy && (
        <div className="surface" style={{ display: "flex", alignItems: "center", gap: 16, padding: "16px 20px" }}>
          <div style={{ width: 40, height: 40, flexShrink: 0 }}>
            <LoaderMark size={40} />
          </div>
          <div style={{ display: "flex", flexDirection: "column", gap: 3, textAlign: "left" }}>
            <div style={{ fontSize: 14, fontWeight: 500 }}>Waiting for your browser…</div>
            <BrowserHelp />
            <div className="mono" style={{ fontSize: 11, color: "var(--tx-3)" }}>auth.citrate.ai · loopback PKCE</div>
          </div>
          {/* rc.5 FIX 2: the sign-in is in the system browser; closing that tab sends
              nothing back, so Cancel ends the wait here. */}
          <button className="btn btn-ghost btn-sm" onClick={() => void store.cancelSignIn()}>
            Cancel
          </button>
        </div>
      )}
      {err && <div role="alert" style={{ fontSize: 12.5, color: "var(--danger)", maxWidth: 420 }}>{err}</div>}
      {/* L3-WP08c: the last sign-out could not remove the sealed group history: said here, with a retry. */}
      {!resuming && <SignOutEraseNotice />}
      <div className="mono" style={{ fontSize: 10, letterSpacing: ".1em", textTransform: "uppercase", color: "var(--tx-3)" }}>
        {networkName} · session sealed on this computer
      </div>
    </>
  );
  if (orchard) return <OrchardEntry kind="resume">{content}</OrchardEntry>;
  return (
    <div
      data-register="charter"
      className="lattice-dots"
      style={{ height: "100vh", display: "flex", flexDirection: "column", alignItems: "center", justifyContent: "center", gap: 24, background: "var(--srf-0)", padding: "48px 24px", textAlign: "center" }}
    >
      {content}
    </div>
  );
}
