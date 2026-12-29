// =====================================================================
// citrate-core — ALF surface (ALF-ND Phase A). The cooperative WORKBENCH.
//
// "web = trophy case, node = workbench": ownership, earnings, and votes live
// in the ALF web portal (alf.citrate.ai); this surface is where an ALF member
// contributes COMPUTE from the node. It shows the node's real vitals and the cooperative rounds
// from the signed round catalogue (L8-WP16c, AlfRoundsCard); with none listed it says why and
// never fabricates a round or unit (Rule 1). No signing here.
//
// Gated by s.alfMember (the alf_member claim). Charter/light surface — App applies
// the register; this file adds no data-register wrapper.
// =====================================================================
import { SurfaceProps } from "./shared";
import { nodeLabel } from "../shell/state";
import { syncLine } from "../shell/syncProgress";
import { FRESH_MS, hasPeerCount } from "./node/nodeWords";
import { bridge } from "../bridge";
import { AlfRoundsCard } from "../fl/AlfRoundsCard";

const ALF_PORTAL = "https://alf.citrate.ai/dashboard";

const eyebrow: React.CSSProperties = {
  fontFamily: "var(--font-mono)",
  fontSize: 11,
  letterSpacing: "0.14em",
  textTransform: "uppercase",
  color: "var(--tx-3)",
};
const card: React.CSSProperties = {
  background: "var(--srf-1)",
  border: "1px solid var(--line-1)",
  borderRadius: "var(--r-2)",
  padding: "20px 22px",
};
const mono: React.CSSProperties = { fontFamily: "var(--font-mono)", fontSize: 12, color: "var(--tx-2)" };

export function ALF({ store, s }: SurfaceProps) {
  // Defensive: the route is reachable by hash; a non-member gets an honest prompt, never a stub.
  if (!s.alfMember) {
    return (
      <div data-testid="alf-not-member" style={{ padding: "48px 40px", maxWidth: 640 }}>
        <div style={{ ...eyebrow, marginBottom: 10 }}>American Learning Federation</div>
        <h1 style={{ fontFamily: "var(--font-display)", fontSize: 30, margin: "0 0 12px", color: "var(--tx-1)" }}>
          This workbench is for ALF members.
        </h1>
        <p style={{ fontSize: 15, lineHeight: 1.6, color: "var(--tx-2)", margin: 0 }}>
          You&rsquo;re signed in, but this node doesn&rsquo;t see an ALF cooperative membership on your
          identity. Join at <span style={mono}>alf.citrate.ai</span>, then reopen this tab.
        </p>
      </div>
    );
  }

  const nodeUp = s.node !== "off";
  const age = s.nodeStatusAt == null ? Infinity : Date.now() - s.nodeStatusAt;
  const peersKnown = ["syncing", "synced", "validating", "stalled"].includes(s.node)
    && s.height > 0 && age >= 0 && age <= FRESH_MS && hasPeerCount(s);
  const peerText = peersKnown ? `${s.peers} ${s.peers === 1 ? "peer" : "peers"}` : "Peer count unavailable";
  const nodeText = s.node === "off" ? "node off" : s.node === "syncing" ? syncLine(s.syncProgress) : `${nodeLabel(s.node)} · ${s.height > 0 ? Math.round(s.height).toLocaleString("en-US") : "—"}`; // 0 = not read (C1-V V10)

  return (
    <div data-testid="alf-surface" style={{ padding: "40px 40px 64px", maxWidth: 900 }}>
      <div style={{ ...eyebrow, marginBottom: 10 }}>American Learning Federation</div>
      <h1 style={{ fontFamily: "var(--font-display)", fontSize: 34, letterSpacing: "-0.01em", margin: "0 0 8px", color: "var(--tx-1)" }}>
        Your workbench
      </h1>
      <p style={{ fontSize: 15, lineHeight: 1.6, color: "var(--tx-2)", margin: "0 0 28px", maxWidth: 620 }}>
        This is where you contribute compute to the cooperative from your node. Signing stays here,
        behind a confirmation you approve by hand; your rewards and votes live in the web portal.
      </p>

      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 16 }}>
        {/* Node vitals — REAL reads from state (honest node status). */}
        <div style={card}>
          <div style={{ ...eyebrow, marginBottom: 12 }}>Your node</div>
          <div style={{ display: "flex", alignItems: "center", gap: 8, marginBottom: 6 }}>
            <span style={{ width: 8, height: 8, borderRadius: 999, background: nodeUp ? "var(--ok)" : "var(--tx-3)" }} />
            <span data-testid="alf-node-status" style={{ fontFamily: "var(--font-mono)", fontSize: 13, color: "var(--tx-1)" }}>{nodeText}</span>
          </div>
          <div style={mono}>{nodeUp ? peerText : "start your node to contribute"}</div>
        </div>

        {/* Compute contribution: the signed round catalogue (L8-WP16c); never a fabricated round. */}
        <AlfRoundsCard style={card} rounds={() => bridge.trainTogether.rounds()} go={(r) => store.go(r)} />
      </div>

      {/* Ownership lives in the web portal (trophy case). */}
      <div style={{ ...card, marginTop: 16 }} data-testid="alf-ownership">
        <div style={{ ...eyebrow, marginBottom: 10 }}>Your ownership</div>
        <p style={{ fontSize: 14, lineHeight: 1.6, color: "var(--tx-2)", margin: "0 0 10px" }}>
          Your patronage, dividends, and votes live in the ALF web portal, where every number is a fact
          you can verify on chain.
        </p>
        <a href={ALF_PORTAL} target="_blank" rel="noreferrer" style={{ ...mono, color: "var(--accent-text)" }}>
          {ALF_PORTAL}
        </a>
      </div>
    </div>
  );
}
