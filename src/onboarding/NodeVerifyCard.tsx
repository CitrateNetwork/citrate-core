// =====================================================================
// citrate-core: the Node page's "verify to produce" card (CORE-ONBOARD-064, owner decision
// 2026-12-20: KYC optional)
//
// A member who has not verified their ID runs a full node that does not produce blocks or earn.
// This card says so on the Node page, with a Verify button and the verification's live status,
// so nobody reads a silent follower node as a fault.
//
// Data source (Rule 7): AppState `s2`, the identity `/userinfo` kyc_status as folded (at sign-in,
// on window focus, at launch, and by the bounded poll a Verify starts: onboarding.ts pollKyc).
// Desktop and signed in only. Hidden once verified.
// =====================================================================
import type { Store } from "../shell/store";
import type { AppState } from "../shell/state";
import { VERIFY_TO_PRODUCE } from "./onboardingProgress";

export interface NodeVerifyCardProps {
  store: Store;
  s: AppState;
  mode: "sim" | "tauri";
}

/** The live status line for each S2 state the card is shown in. */
export function verifyStatusLine(s2: AppState["s2"]): { text: string; canVerify: boolean } | null {
  switch (s2) {
    case "verified":
      return null;
    case "pending":
      return { text: "Your verification is being checked. This usually finishes on its own in a few minutes.", canVerify: false };
    case "review":
      return { text: "Your verification is in review: a person at Citrate is checking it.", canVerify: false };
    case "failed":
      return { text: "Your last verification was not accepted. Verify again with a readable document.", canVerify: true };
    case "none":
      return { text: "Not verified yet.", canVerify: true };
  }
}

export function NodeVerifyCard({ store, s, mode }: NodeVerifyCardProps) {
  if (mode !== "tauri" || !s.signedIn) return null;
  const line = verifyStatusLine(s.s2);
  if (!line) return null;
  return (
    <div role="status" data-testid="node-verify-card" data-s2={s.s2} className="surface" style={{ padding: "12px 16px", display: "flex", flexDirection: "column", gap: 6 }}>
      <span style={{ fontSize: 13.5, fontWeight: 500 }}>Production and earnings start after ID verification</span>
      <span style={{ fontSize: 12.5, lineHeight: 1.5, color: "var(--tx-2)" }}>
        Your node runs as a full node: it syncs and serves the chain, but it does not produce blocks or earn. {VERIFY_TO_PRODUCE}
      </span>
      <span data-testid="node-verify-status" style={{ fontSize: 12, color: "var(--tx-2)" }}>
        Status: {line.text}
      </span>
      {line.canVerify && (
        <span>
          <button
            className="btn btn-secondary btn-sm"
            data-testid="node-verify-button"
            onClick={() => {
              store.onS2Start();
              store.save();
            }}
          >
            Verify ID
          </button>
        </span>
      )}
    </div>
  );
}
