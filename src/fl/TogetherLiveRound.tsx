// =====================================================================
// citrate-core 0.6.0 (L8-WP12c): Groups › Train together › Live round for a round this computer
// joined (AR-E11.1, O-10).
//
// Data sources (Rule 7): bridge.trainTogether.roundDetail (fl_round_detail: the round's entry from
// the signed list read now, or the entry core saw while it was listed once it has closed; the
// coordinator's signed report; FederatedRoundLedger.getRound on the profile's pinned ledger at one
// block) for each joined round; the joined rounds are this computer's consent file (fl_overview).
// The ring follows the chain record only. The counts are labelled coordinator-reported. A source
// that cannot be read shows its reason, never a zero, and the other source stays. A failed read of
// joined rounds shows an error, never an invented round or the empty-state fallback.
// =====================================================================
import { useEffect, useState, type ReactNode } from "react";
import type { ChainRecord, RoundDetail, WorkerEvent } from "../bridge/lanes/l8";
import type { FlOverview } from "../bridge/domains/flRounds";
import { Card, Chip, Eyebrow, Hex, KV, Unknown, type Tone } from "./primitives";
import { RoundRing, type RingOutcome, type RingStage } from "./RoundRing";

const n = (v: number) => v.toLocaleString("en-US");

export interface ChainRing {
  stage: RingStage;
  outcome?: RingOutcome;
  /** The chain record in truth words. */
  word: string;
}

/** The ring from the chain record only; null when the chain could not be read. */
export function ringFromChain(frl: ChainRecord): ChainRing | null {
  if ("unknown" in frl) return null;
  switch (frl.status) {
    case "absent":
      return { stage: "open", word: "Not on chain yet" };
    case "committed":
      return {
        stage: "verifying",
        word: frl.deadlineBlock !== undefined ? `Merge committed at block ${n(frl.block)}, challenge window open until block ${n(frl.deadlineBlock)}` : `Merge committed at block ${n(frl.block)}, challenge window open`,
      };
    case "accepted":
      return { stage: "closed", word: `Accepted on chain at block ${n(frl.block)}` };
    case "rejected":
      return { stage: "verifying", outcome: "rejected", word: `Rejected on chain at block ${n(frl.block)}` };
  }
}

const TONE: Record<RingStage, Tone> = { open: "info", running: "ok", verifying: "ok", payout: "ok", closed: "ok" };
const KIND_WORD: Record<WorkerEvent["kind"], string> = {
  registered: "Registered",
  leased: "Leased",
  declined: "Declined",
  trained: "Trained",
  submitted: "Submitted",
  verified: "Verified",
  rejected: "Rejected",
  stopped: "Stopped",
};

export function TogetherLiveRoundView({ d }: { d: RoundDetail }) {
  const ring = ringFromChain(d.frl);
  const c = d.coordinator;
  const mine = d.mine.filter((e) => e.roundId === null || e.roundId.toLowerCase() === d.entry.roundId.toLowerCase()).sort((a, b) => a.seq - b.seq);
  return (
    <section className="fl-main" data-testid="together-live" data-stage={ring?.stage ?? "unknown"} aria-labelledby="together-live-h">
      <div style={{ display: "flex", gap: 10, alignItems: "center", flexWrap: "wrap" }}>
        <h1 id="together-live-h" className="fl-disp" style={{ fontSize: 22 }}>
          {d.entry.title}
        </h1>
        {ring ? <Chip tone={ring.outcome === "rejected" ? "danger" : TONE[ring.stage]}>{ring.word.split(" at block")[0]}</Chip> : <Chip tone="warn">Chain record unknown</Chip>}
      </div>
      {!d.listed && (
        <p data-testid="together-live-closed" className="fl-muted" style={{ margin: 0, fontSize: 12.5 }}>
          This round has closed, or the coordinator's list could not be read now. Its facts are the ones this computer saw while the round was listed.
        </p>
      )}
      <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(300px, 1fr))", gap: 12 }}>
        <Card label="On chain" as="section" style={{ flexDirection: "row", gap: 16, alignItems: "center", flexWrap: "wrap" }}>
          {ring && <RoundRing stage={ring.stage} outcome={ring.outcome} label={`${d.entry.title}: ${ring.word}.`} size={140} />}
          <div data-testid="together-live-chain" style={{ display: "flex", flexDirection: "column", gap: 4, minWidth: 0, flex: 1, fontSize: 12.5 }}>
            <Eyebrow>On chain</Eyebrow>
            {ring ? <span>{ring.word}.</span> : <Unknown reason={(d.frl as { unknown: string }).unknown} />}
            <span className="fl-faint" style={{ fontSize: 11 }}>FederatedRoundLedger</span>
          </div>
        </Card>
        <Card label="Coordinator report" as="section">
          <div data-testid="together-live-coordinator" style={{ display: "flex", flexDirection: "column", gap: 4, fontSize: 12.5 }}>
            <Eyebrow>Updates</Eyebrow>
            {"unknown" in c ? (
              <Unknown reason={c.unknown} />
            ) : (
              <span>
                {c.verified} verified · {c.submitted} submitted · {c.leased} leased · {c.rejected} rejected
                {c.bundlePublished ? " · merged update published" : ""}
              </span>
            )}
            <span className="fl-faint" style={{ fontSize: 11 }}>coordinator-reported</span>
          </div>
        </Card>
      </div>
      <Card label="This computer" as="section">
        <Eyebrow>This computer</Eyebrow>
        <div data-testid="together-live-mine" style={{ fontSize: 12.5 }}>
          {mine.length === 0 ? (
            <span className="fl-muted">No events from this computer's training worker for this round yet.</span>
          ) : (
            <ol style={{ margin: 0, paddingLeft: 18 }}>
              {mine.map((e) => (
                <li key={e.seq}>{`${KIND_WORD[e.kind]}: ${e.detail}`}</li>
              ))}
            </ol>
          )}
        </div>
      </Card>
      <Card label="Round facts" as="section">
        <KV
          rows={[
            { k: "Data", v: d.entry.dataClass },
            { k: "LoRA rank", v: String(d.entry.loraRank) },
            { k: "Base model", v: <Hex value={d.entry.baseModelSha256} /> },
            ...("unknown" in d.frl || d.frl.recordDigest === undefined ? [] : [{ k: "Record digest", v: <Hex value={d.frl.recordDigest} /> }]),
          ]}
        />
      </Card>
    </section>
  );
}

export interface TogetherLiveIo {
  overview: () => Promise<FlOverview>;
}

/** No locally joined round is known; this says nothing about network-wide round activity. */
export function JoinedRoundsEmpty() {
  return <section className="fl-main" data-testid="rounds-live-not-live"><h1 className="fl-disp">No joined rounds on this computer yet.</h1><p className="fl-muted">This list reflects this computer's joined rounds. It does not determine whether another group round is live on the network.</p></section>;
}

type Read = "reading" | "none" | { kind: "error"; reason: string } | { kind: "details"; details: RoundDetail[]; failed: number };

/** The joined rounds' live views (each consent core has an entry for), or `fallback` only when
 *  none is joined. Read failures remain unknown rather than becoming a false empty state. */
export function TogetherLive({ io, roundDetail, fallback }: { io: TogetherLiveIo; roundDetail: (roundId: string) => Promise<RoundDetail>; fallback: ReactNode }) {
  const [read, setRead] = useState<Read>("reading");
  useEffect(() => {
    let live = true;
    (async () => {
      try {
        const ov = await io.overview();
        if (!live) return;
        if (ov.consentError || !Array.isArray(ov.consentedRounds)) {
          setRead({ kind: "error", reason: ov.consentError || "The joined-round list could not be read." });
          return;
        }
        if (ov.consentedRounds.length === 0) {
          setRead("none");
          return;
        }
        const details: RoundDetail[] = [];
        let failed = 0;
        for (const id of ov.consentedRounds) {
          try {
            details.push(await roundDetail(id));
          } catch {
            failed += 1;
          }
          if (!live) return;
        }
        setRead(details.length > 0 ? { kind: "details", details, failed } : { kind: "error", reason: "Joined round details could not be read." });
      } catch {
        if (live) setRead({ kind: "error", reason: "The joined-round list could not be read." });
      }
    })();
    return () => {
      live = false;
    };
  }, []);
  if (read === "reading") return <p className="fl-muted" data-testid="together-live-reading">Reading joined rounds from this computer.</p>;
  if (read === "none") return <>{fallback}</>;
  if (read.kind === "error") return <p className="fl-muted" data-testid="together-live-error">Joined rounds: <Unknown reason={read.reason} /></p>;
  return <>
    {read.failed > 0 && <p className="fl-muted" data-testid="together-live-partial">{read.failed} joined round{read.failed === 1 ? "" : "s"} could not be read; showing the available rounds.</p>}
    {read.details.map((d) => <TogetherLiveRoundView key={d.entry.roundId} d={d} />)}
  </>;
}
