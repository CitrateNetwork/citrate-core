// =====================================================================
// citrate-core 0.6.0 (L8-WP16a): the Round rewards card on Node › Rewards, from named sources.
//
// It replaces the old fixed text "The round ledgers are not deployed. Rounds go live after
// mainnet.", which is false on r1007: FederatedRoundLedger and PatronageLedger are in block 0.
// Data sources (Rule 7): the address book pins and eth_getCode (networkState.ts, the same reads as
// the FL contract table), and core's payouts gate (fl_payouts_status) for the paid half.
//  - "Group rounds not live yet" (ROUNDS_NOT_LIVE) stays while the FL phase is not rounds-live
//    (WorkMarket not on this network), exactly as the Train together surface says it.
//  - Each ledger row says its contract state in the required words (contractWords), unknown as
//    unknown, never "not deployed" for a deployed ledger.
//  - Payouts say PAYOUTS_DARK until core's gate opens them; this card never shows an amount.
// L3 mounts it in NodeRewards.tsx (seam, file owned by L3).
// =====================================================================
import { contractSource, contractWords, PAYOUTS_DARK, ROUNDS_NOT_LIVE, type FlNetworkState } from "./networkState";
import { useFlNetworkState } from "./useFlNetworkState";

const LEDGERS = ["FederatedRoundLedger", "PatronageLedger"] as const;

export function RoundRewardsCard({ state, go }: { state: FlNetworkState; go?: (route: string) => void }) {
  const live = state.phase === "rounds-live";
  return (
    <div className="surface" data-testid="round-rewards" style={{ padding: "14px 18px", display: "flex", flexDirection: "column", gap: 6 }}>
      <span style={{ fontSize: 14, fontWeight: 500 }}>Round rewards</span>
      <span className="mono" style={{ fontSize: 11, color: live ? "var(--tx-2)" : "var(--warn)" }} data-testid="round-rewards-phase">
        {state.phase === "unknown" ? `Round state unknown: ${state.phaseReason ?? "a read failed"}` : state.phase === "reading" ? "Reading the round contracts" : live ? "Rounds can be offered on this network" : ROUNDS_NOT_LIVE}
      </span>
      {LEDGERS.map((n) => {
        const c = state.contracts[n];
        const w = contractWords(c);
        return (
          <span key={n} style={{ fontSize: 12, lineHeight: 1.55, color: "var(--tx-3)" }} data-ledger={n}>
            {n}: {w.text}
            {w.unknown ? ` (${w.unknown})` : ""}{" "}
            <span className="fl-src" title={"Read from " + contractSource(n, c)}>
              {contractSource(n, c)}
            </span>
          </span>
        );
      })}
      <span style={{ fontSize: 12, lineHeight: 1.55, color: "var(--tx-3)" }} data-testid="round-rewards-payouts">
        {state.payouts === "open" ? "Payouts are open on this network." : `${PAYOUTS_DARK}.`}
      </span>
      {go && (
        <span>
          <button type="button" className="btn btn-ghost btn-sm" onClick={() => go("groups/train")}>
            Open Train together
          </button>
        </span>
      )}
    </div>
  );
}

/** The card with the shared FL network read (what NodeRewards mounts). */
export function RoundRewards({ go }: { go?: (route: string) => void }) {
  const { state } = useFlNetworkState();
  return <RoundRewardsCard state={state} go={go} />;
}
