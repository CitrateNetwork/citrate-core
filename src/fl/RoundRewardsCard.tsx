// L8-WP16a RED: the Round rewards card as Node › Rewards renders it today (NodeRewards.tsx:184-190),
// fixed text, no reads. The GREEN commit replaces it with the card from named sources.
import type { FlNetworkState } from "./networkState";

export function RoundRewardsCard(_: { state: FlNetworkState; go?: (route: string) => void }) {
  return (
    <div className="surface" data-testid="round-rewards" style={{ padding: "14px 18px", display: "flex", flexDirection: "column", gap: 6 }}>
      <span style={{ fontSize: 14, fontWeight: 500 }}>Round rewards</span>
      <span className="mono" style={{ fontSize: 11, color: "var(--warn)" }}>
        Group rounds not live yet
      </span>
      <span style={{ fontSize: 12, lineHeight: 1.55, color: "var(--tx-3)" }}>The round ledgers are not deployed. Rounds go live after mainnet.</span>
    </div>
  );
}
