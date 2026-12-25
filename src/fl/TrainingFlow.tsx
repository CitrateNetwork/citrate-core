// WP 068-4. Independent readings only. No plan, consent, worker, upload or signing action.
// Counts come from trajectories_settings_get on this machine. fl_together_rounds is shared with
// TrainTogetherView. fl_round_detail reads one signed report and an independent ledger record.
// Store.refreshNode stamps node_status. Its public peer count is separate from group connections.
import { useEffect, useState } from "react";
import { bridge } from "../bridge";
import type { FlTrajectoryStatus } from "../bridge/domains/flRounds";
import type { RoundDetail } from "../bridge/lanes/l8";
import type { AppState } from "../shell/state";
import { directPeers, FRESH_MS, hasPeerCount } from "../surfaces/node/nodeWords";
import { orderedRounds, trainTogetherSlice, type TrainTogetherState } from "./together/trainTogetherSlice";
import "./trainingFlow.css";

type NodeRead = Pick<AppState, "node" | "height" | "peers" | "peersRead" | "nodeStatusAt" | "nodeSyncState" | "nodeBlocked">;
type Rounds = TrainTogetherState["rounds"];
type Reading = { value: string; note: string; tone?: "good" | "warn" };
type Input = { source: Rounds; result: FlTrajectoryStatus | null; at: number };
type Report = { source: Rounds; id: string; result: RoundDetail | null };

// The signed report and catalog use Unix seconds and the replay window in fl_catalog.rs.
// This display check can age a verified answer out. It never makes an unverified answer valid.
const withinWindow = (t: number, now: number) =>
  Number.isFinite(t) && t > 0 && t <= Math.floor(now / 1000) + 600 && t >= Math.floor(now / 1000) - 3600;
const quantity = (n: number, unit: string) => `${n.toLocaleString()} ${unit}${n === 1 ? "" : "s"}`;
const count = (v: number) => Number.isSafeInteger(v) && v >= 0;

export function nodeReading(node: NodeRead, now: number): Reading {
  const at = node.nodeStatusAt;
  if (at == null) return { value: "Unknown", note: "Waiting for the local node." };
  if (!Number.isFinite(at) || now < at || now - at > FRESH_MS)
    return { value: "Stale reading", note: "Waiting for a fresh node poll.", tone: "warn" };
  if (node.nodeBlocked || node.node === "error") return { value: "Node error", note: "Open Node status for details.", tone: "warn" };
  if (node.node === "off" || node.node === "paused") return { value: node.node === "off" ? "Node offline" : "Node paused", note: "Peer count unavailable." };
  if (node.node === "prov" || !count(node.height) || !node.height)
    return { value: "Starting", note: "Waiting for a local block." };
  if (!hasPeerCount(node)) return { value: "Unknown", note: "Peer count unavailable." };
  const stalled = node.node === "stalled" || node.nodeSyncState?.state === "wedged";
  return {
    value: directPeers(true, node.height, node.peers),
    note: `${stalled ? "Sync stalled · " : ""}Local block ${node.height.toLocaleString()}`,
    tone: stalled || !node.peers ? "warn" : "good",
  };
}

function inputs(read: Input | null, now: number): Reading {
  if (!read) return { value: "Reading…", note: "Checking this computer." };
  const r = read.result;
  if (!r || r.loadError != null || !count(r.datasets) || !count(r.recordedFiles))
    return { value: "Unknown", note: "Local data could not be read." };
  if (now < read.at || now - read.at > FRESH_MS)
    return { value: "Stale reading", note: "Read again to check local sets.", tone: "warn" };
  const setting = r.settings.enabled ? "on" : "off";
  return { value: quantity(r.datasets, "training set"), note: `${quantity(r.recordedFiles, "session file")} · Recording set to ${setting}.` };
}

function catalog(rounds: Rounds, now: number): Reading {
  if (rounds.status === "failed") return { value: "Unknown", note: "Round list unavailable.", tone: "warn" };
  if (rounds.status !== "ready") return { value: "Reading…", note: "Checking the signed list." };
  const v = rounds.value;
  switch (v.state) {
    case "notPublished": return { value: "Unpublished", note: "No coordinator in this profile." };
    case "networkNotReady": return { value: "Unavailable", note: "Network profile incomplete." };
    case "unreachable": return { value: "Unreachable", note: "The coordinator did not answer.", tone: "warn" };
    case "notTrusted": return { value: "Untrusted list", note: "Signature check failed.", tone: "warn" };
    case "listed":
      if (!withinWindow(v.issuedAt, now)) return { value: "Stale list", note: "Read again to check current rounds.", tone: "warn" };
      return { value: v.rounds.length ? quantity(v.rounds.length, "listed round") : "No rounds listed", note: `${v.operator} · Signed catalog`, tone: "good" };
  }
}

function Signal({ name, reading, path }: { name: string; reading: Reading; path: string }) {
  return (
    <li data-tone={reading.tone}>
      <div className="of-label">
        <svg width="18" height="18" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">
          <path d={path} />
        </svg>
        {name}
      </div>
      <strong>{reading.value}</strong>
      <span>{reading.note}</span>
    </li>
  );
}

function RoundReport({ report, now }: { report: Report | null; now: number }) {
  if (!report) return <span>Reading the round report…</span>;
  const d = report.result;
  if (!d || d.entry.roundId !== report.id) return <span>Round report unavailable.</span>;
  const c = d.coordinator;
  const invalid = "unknown" in c || ![c.leased, c.submitted, c.verified, c.rejected].every(count);
  return (
    <div className="of-report">
      {!d.listed && <span>Previously listed. Current listing unconfirmed.</span>}
      {invalid ? <span>Coordinator counts unknown.</span> : !withinWindow(c.readAt, now) ? <span>Stale coordinator report.</span> : (
        <div className="of-counts">
          <span>Coordinator report</span>
          {(["leased", "submitted", "verified", "rejected"] as const).map(stage => (
            <span key={stage}>{c[stage]} {stage}
              <span className="of-bar" aria-hidden="true"><i style={{ width: (100 * c[stage] / Math.max(1, c.leased, c.submitted, c.verified, c.rejected)) + "%" }} /></span>
            </span>
          ))}
        </div>
      )}
      <span>{"unknown" in d.frl ? "Ledger unknown" : `Ledger · ${d.frl.status === "absent" ? "no record" : d.frl.status} at block ${d.frl.block.toLocaleString()}`}</span>
    </div>
  );
}

export function TrainingFlow({ node, go }: { node: NodeRead; go: (route: string) => void }) {
  const { rounds } = trainTogetherSlice.use();
  const [input, setInput] = useState<Input | null>(null);
  const [chosen, setChosen] = useState("");
  const [report, setReport] = useState<Report | null>(null);
  const [, tick] = useState(0);
  const now = Date.now();
  const list = rounds.status === "ready" && rounds.value.state === "listed" && withinWindow(rounds.value.issuedAt, now)
    ? orderedRounds(rounds.value.rounds) : [];
  const round = list.find((r) => r.roundId === chosen) ?? list[0];
  const id = round?.roundId;

  useEffect(() => {
    // Age out the last answers even when node polling stops. No background IPC.
    const timer = window.setInterval(() => tick(Date.now()), 5000);
    return () => window.clearInterval(timer);
  }, []);
  useEffect(() => {
    if (rounds.status === "loading" || rounds.status === "notRead") return;
    let active = true;
    void bridge.flRounds.trajectoryStatus().catch(() => null).then((result) => {
      if (active) setInput({ source: rounds, result, at: Date.now() });
    });
    return () => { active = false; };
  }, [rounds]);
  useEffect(() => {
    if (!id) return;
    let active = true;
    setReport(null);
    void bridge.trainTogether.roundDetail(id).catch(() => null).then((result) => {
      if (active) setReport({ source: rounds, id, result });
    });
    return () => { active = false; };
  }, [id, rounds]);

  return (
    <details open className="orchard-flow" data-testid="orchard-training">
      <summary>Training overview</summary>
      <div className="of-content">
        <ol aria-label="Federated training checks">
          <Signal name="Local inputs" reading={inputs(input?.source === rounds ? input : null, now)}
            path="M4 6a8 3 0 1 0 16 0 8 3 0 1 0-16 0M4 6v12a8 3 0 0 0 16 0V6M4 12a8 3 0 0 0 16 0" />
          <Signal name="Coordinator" reading={catalog(rounds, now)}
            path="M9 3h6v6H9zM3 15h6v6H3zm12 0h6v6h-6zM12 9v3m-6 3v-3h12v3" />
          <Signal name="Node network" reading={nodeReading(node, now)}
            path="M2 13h5l3-8 4 14 3-9 2 3h3" />
        </ol>
        {round && (
          <div className="of-round">
            <label>Round
              <select value={id} onChange={(e) => setChosen(e.currentTarget.value)}>
                {list.map((r) => <option key={r.roundId} value={r.roundId}>{r.title}</option>)}
              </select>
            </label>
            <span>Requested data · {round.dataClass}</span>
            <RoundReport report={report?.source === rounds && report.id === id ? report : null} now={now} />
          </div>
        )}
        <div className="of-footer">
          <span>These independent checks do not send training data or confirm participation.</span>
          <button type="button" className="btn btn-sm" onClick={() => go("node/machines")}>Group connections</button>
          <button type="button" className="btn btn-sm" onClick={() => go("node/status")}>Node status</button>
        </div>
      </div>
    </details>
  );
}
