// =====================================================================
// citrate-core: the Train together view, first cut (L8-WP11a)
//
// Lists the rounds this network's coordinator signed, the public (open) round first, or says why
// none can be listed. Every line comes from the l8.trainTogether slice: the rounds answer
// (fl_together_rounds) and the payouts answer (fl_payouts_status), each with its source. A round's
// terms link and the one token sentence render only when the round's terms are published.
// =====================================================================
import { useEffect, type ReactNode } from "react";
import type { RoundCatalogEntry } from "../../bridge/lanes/l8";
import { ExternalLink } from "../../shell/UpdateBanner";
import { Card, Chip, Note, SourceTag } from "../primitives";
import { PAYOUTS_SOURCE, ROUNDS_SOURCE, TT } from "./copy";
import { orderedRounds, refreshTrainTogether, trainTogetherSlice, type TrainTogetherState } from "./trainTogetherSlice";

/** A list time (unix seconds) as a UTC day; a value that is not a date says so instead of throwing. */
const day = (unix: number): string => {
  const d = new Date(unix * 1000);
  return Number.isFinite(unix) && !Number.isNaN(d.getTime()) ? d.toISOString().slice(0, 10) : "(date not readable)";
};

function Reason({ children }: { children: string }) {
  return <p className="fl-muted" style={{ margin: 0, fontSize: 13 }}>{children}</p>;
}

function RoundRow({ r }: { r: RoundCatalogEntry }) {
  return (
    <Card as="article" testid="tt-round" label={r.title}>
      <div data-round-id={r.roundId} style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
        <Chip tone={r.kind === "open" ? "info" : "neutral"}>{TT.kind[r.kind] ?? r.kind}</Chip>
        <strong>{r.title}</strong>
      </div>
      <p style={{ margin: 0, fontSize: 13 }}>
        Opens {day(r.opensAt)}. Closes {day(r.closesAt)}.
      </p>
      {r.terms ? (
        <div data-testid="tt-terms" style={{ fontSize: 13 }}>
          <p style={{ margin: 0 }}>
            {TT.termsLabel} <ExternalLink url={r.terms.url} />
          </p>
        </div>
      ) : (
        <Note>{TT.termsNotPublished}</Note>
      )}
    </Card>
  );
}

function RoundsPart({ rounds }: { rounds: TrainTogetherState["rounds"] }): ReactNode {
  if (rounds.status === "notRead" || rounds.status === "loading") return <Reason>{TT.reading}</Reason>;
  if (rounds.status === "failed") return <Reason>{`${TT.failed} ${rounds.reason}`}</Reason>;
  const v = rounds.value;
  switch (v.state) {
    case "notPublished":
      return (
        <>
          <p style={{ margin: 0 }}>{TT.notPublished}</p>
          <Reason>{`Network profile: ${v.reason}`}</Reason>
        </>
      );
    case "networkNotReady":
      return (
        <>
          <p style={{ margin: 0 }}>{TT.networkNotReady}</p>
          <Reason>{v.reason}</Reason>
        </>
      );
    case "unreachable":
      return (
        <>
          <p style={{ margin: 0 }}>{TT.unreachable(v.operator)}</p>
          <Reason>{v.reason}</Reason>
        </>
      );
    case "notTrusted":
      return (
        <>
          <p style={{ margin: 0 }}>{TT.notTrusted}</p>
          <Reason>{`Coordinator ${v.operator}: ${v.reason}`}</Reason>
        </>
      );
    case "listed": {
      const list = orderedRounds(v.rounds);
      return (
        <>
          {!list.some((r) => r.kind === "open") && <p style={{ margin: 0 }}>{TT.noOpenRound}</p>}
          {list.map((r) => (
            <RoundRow key={r.roundId} r={r} />
          ))}
        </>
      );
    }
    default:
      return <Reason>{`${TT.failed} the answer was not understood`}</Reason>;
  }
}

function PayoutsPart({ payouts }: { payouts: TrainTogetherState["payouts"] }): ReactNode {
  if (payouts.status === "notRead" || payouts.status === "loading") return <Reason>{TT.payoutsReading}</Reason>;
  if (payouts.status === "failed") return <Reason>{`${TT.payoutsFailed} ${payouts.reason}`}</Reason>;
  if (payouts.value.open) return <p style={{ margin: 0 }}>{TT.payoutsOpen}</p>;
  return (
    <>
      <p style={{ margin: 0 }}>{TT.payoutsDark}</p>
      {payouts.value.reason && <Reason>{payouts.value.reason}</Reason>}
    </>
  );
}

/** The view from a slice state; pure, so every state renders in tests. */
export function TrainTogetherPanel({ state, onRefresh, flow }: { state: TrainTogetherState; onRefresh?: () => void; flow?: ReactNode }) {
  return (
    <section className="fl-main" data-testid="train-together" aria-labelledby="tt-h" style={{ display: "flex", flexDirection: "column", gap: 12 }}>
      <h1 id="tt-h" className="fl-disp" style={{ fontSize: 24 }}>
        {TT.title}
      </h1>
      {flow}
      <p className="fl-muted" style={{ margin: 0 }}>{TT.lead}</p>
      <div data-testid="tt-rounds" style={{ display: "flex", flexDirection: "column", gap: 8 }}>
        <RoundsPart rounds={state.rounds} />
        <SourceTag>{ROUNDS_SOURCE}</SourceTag>
      </div>
      <div data-testid="tt-payouts" style={{ display: "flex", flexDirection: "column", gap: 4 }}>
        <PayoutsPart payouts={state.payouts} />
        <SourceTag>{PAYOUTS_SOURCE}</SourceTag>
      </div>
      {onRefresh && (
        <div>
          <button className="btn btn-ghost btn-sm" onClick={onRefresh} disabled={state.rounds.status === "loading"}>
            {TT.refresh}
          </button>
        </div>
      )}
    </section>
  );
}

/** The routed view: reads the slice and refreshes it when opened. */
export function TrainTogetherView({ flow }: { flow?: ReactNode } = {}) {
  const state = trainTogetherSlice.use();
  useEffect(() => {
    void refreshTrainTogether();
  }, []);
  return <TrainTogetherPanel state={state} flow={flow} onRefresh={() => void refreshTrainTogether()} />;
}
