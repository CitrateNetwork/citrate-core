// =====================================================================
// citrate-core — Community (CX redesign, Pass 2) · new surface
//
// The growth surface, built 1:1 from design/CitrateCore.dc.html. It is NOT WIRED — network stats
// and the growth leaderboard need an indexer + a rewards planset before they carry real numbers, so
// this surface shows the STRUCTURE with honest-pending live data (never fabricated counts, Rule 1):
//   • Network stats + leaderboard → "—" / "lands with the indexer" (no invented figures).
//   • Referrals → credit is deferred (owner, 10-27) and #549 removed the referral log, so the card
//     says credit isn't tracked yet and claims nothing about a join being kept or credited.
//     C1-V V13 (UI truth contract §5.5, §1): the milestone reward promises ("founding-roster SALT
//     grant", "growth reward", "settled to every member") had no on-chain source and are removed.
//   • Inviting someone is done in Groups (one invite flow, D-12): a link they open to ask to join.
// The whole surface carries a "pending backend · illustrative" flag.
// =====================================================================
import { GroveHomeCard } from "../components/GroveHomeCard";
import { OrchardRail } from "../components/OrchardRail";
import { SurfaceProps } from "./shared";

const STATS: { label: string; sub: string }[] = [
  { label: "Nodes online", sub: "counted by the network indexer" },
  { label: "Groups", sub: "from signed roster assertions" },
  { label: "Members", sub: "no self-reported numbers" },
  { label: "Files co-pinned", sub: "held across group clusters" },
];

function GrovePanel({ store }: Pick<SurfaceProps, "store">) {
  return (
      <section className="surface" aria-label="The Grove" style={{ padding: 18, display: "flex", flexDirection: "column", gap: 10 }}>
        <span className="eyebrow">The Grove</span>
        <GroveHomeCard />
        <p style={{ margin: 0, color: "var(--tx-2)", lineHeight: 1.6 }}>Grow ideas, datasets and skills with your community.</p>
        <div><button type="button" className="btn" onClick={() => void store.openExternal("https://grove.citrate.ai")}>Open The Grove ↗</button></div>
        <span className="mono" style={{ color: "var(--tx-3)", fontSize: 11 }}>grove.citrate.ai</span>
      </section>
  );
}

export function Grove({ store }: SurfaceProps) {
  return (
    <div style={{ padding: "20px 26px 24px", display: "grid", gap: 16, maxWidth: 960 }}>
      <h1 style={{ margin: 0, fontFamily: "var(--font-display)", fontSize: 28 }}>The Grove</h1>
      <GrovePanel store={store} />
    </div>
  );
}

export function Community({ store }: SurfaceProps) {
  return (
    <div style={{ padding: "20px 26px 24px", display: "flex", flexDirection: "column", gap: 16, maxWidth: 960 }}>
      <div style={{ display: "flex", alignItems: "center", gap: 14 }}>
        <span style={{ fontFamily: "var(--font-display)", fontWeight: 420, fontSize: 24 }}>Community</span>
        <span className="mono" style={{ fontSize: 9, letterSpacing: ".1em", textTransform: "uppercase", padding: "2px 8px", borderRadius: 999, border: "1px solid var(--warn)", color: "var(--warn)", background: "var(--warn-bg)" }}>
          pending backend · illustrative
        </span>
      </div>

      <GrovePanel store={store} />

      {/* network stats — honest pending, no fabricated numbers */}
      <div style={{ display: "grid", gridTemplateColumns: "repeat(4,1fr)", gap: 1, background: "var(--line-1)", border: "1px solid var(--line-1)", borderRadius: "var(--r-2)", overflow: "hidden" }}>
        {STATS.map((cs) => (
          <div key={cs.label} style={{ background: "var(--srf-1)", padding: "12px 14px", display: "flex", flexDirection: "column", gap: 4 }}>
            <span className="mono" style={{ fontSize: 9.5, letterSpacing: ".13em", textTransform: "uppercase", color: "var(--tx-3)" }}>{cs.label}</span>
            <span className="tabular" style={{ fontFamily: "var(--font-display)", fontWeight: 420, fontSize: 21, color: "var(--tx-3)" }}>—</span>
            <span className="mono" style={{ fontSize: 10, color: "var(--tx-3)" }}>{cs.sub}</span>
          </div>
        ))}
      </div>

      <div className="orchard-pair" style={{ display: "grid", gridTemplateColumns: "minmax(0,1fr) 320px", gap: 16, alignItems: "start" }}>
        {/* leaderboard — honest empty */}
        <div className="surface" style={{ display: "flex", flexDirection: "column" }}>
          <div style={{ display: "flex", alignItems: "center", padding: "12px 16px", borderBottom: "1px solid var(--line-1)" }}>
            <span style={{ fontSize: 13.5, fontWeight: 500 }}>Growth leaderboard</span>
            <span className="mono" style={{ marginLeft: "auto", fontSize: 9.5, letterSpacing: ".1em", textTransform: "uppercase", color: "var(--tx-3)" }}>this epoch</span>
          </div>
          <p style={{ fontSize: 12.5, lineHeight: 1.6, color: "var(--tx-3)", margin: 0, padding: 16 }}>
            Growth standings land with the network indexer. Rankings will be counted from signed roster
            assertions — never self-reported numbers — so what you see here is always real.
          </p>
        </div>

        {/* referral credit (not tracked yet), and where inviting happens */}
        <OrchardRail as="div" label="Community details" edge="right" style={{ display: "flex", flexDirection: "column", gap: 16 }}>
          <div className="surface" style={{ padding: "16px 18px", display: "flex", flexDirection: "column", gap: 10 }}>
            <span className="eyebrow">Referrals</span>
            <p style={{ fontSize: 12.5, lineHeight: 1.6, color: "var(--tx-2)", margin: 0 }}>
              Invite people from Groups. Referral credit isn&apos;t tracked yet.
            </p>
          </div>

          <div className="surface" style={{ padding: "16px 18px", display: "flex", flexDirection: "column", gap: 10 }}>
            <span className="eyebrow">Invite people</span>
            <p style={{ fontSize: 12.5, lineHeight: 1.6, color: "var(--tx-2)", margin: 0 }}>
              To bring someone into a group, open the group in Groups and press Invite someone. They get a one-time link, ask to join, and you approve them.
            </p>
            <button className="btn btn-secondary btn-sm" onClick={() => store.go("groups")} style={{ alignSelf: "flex-start" }}>
              Open Groups
            </button>
          </div>
        </OrchardRail>
      </div>
    </div>
  );
}
