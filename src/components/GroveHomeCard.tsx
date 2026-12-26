// The member's own action. Native Core pins the deployment and checks the network.
import { useState } from "react";
import { callSummary, defaultPqCallIo, approvePqCall, cancelPqCall, pqCallStatus, toPqCallError, type PqCallReady } from "../wallet/pqCall";

export function GroveHomeCard() {
  const [ready, setReady] = useState<PqCallReady | null>(null);
  const [ack, setAck] = useState(false);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState("");
  const [home, setHome] = useState<string | null>(null);
  const [hash, setHash] = useState<string | null>(null);
  const run = async (action: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    try { await action(); }
    catch (e) { setNote(toPqCallError(e).message); }
    finally { setBusy(false); }
  };
  return (
    <div style={{ display: "grid", gap: 8 }} aria-label="Grove home mint">
      <p style={{ margin: 0 }}>Open your Grove home using your Citrate member account. Core checks eligibility and sponsorship before asking you to approve.</p>
      <button className="btn btn-ghost" disabled={busy} onClick={() => void run(async () => {
        const state = await (await defaultPqCallIo()).invoke<{ eligible: boolean; homeId: string | null; ownsHome: boolean; owner: string | null }>("grove_home_status");
        setHome(state.homeId);
        setNote(state.homeId ? state.ownsHome ? "Your Grove home ownership is recorded on the network." : "This membership already opened a home. Its current owner is " + (state.owner ?? "unavailable") + "." : state.eligible ? "You can open a Grove home." : "Finish membership and node enrollment first.");
      })}>Check my home</button>
      {!ready && !hash && !home && <button className="btn" disabled={busy} onClick={() => void run(async () => {
        const io = await defaultPqCallIo();
        const r = await io.invoke<PqCallReady>("grove_home_prepare");
        setReady(r); setAck(false); setNote("");
      })}>Review home mint</button>}
      {ready && <>
        {callSummary(ready, "Open a Grove home").map((line, i) => <p key={i} className="mono" style={{ fontSize: 11, overflowWrap: "anywhere", margin: 0 }}>{line}</p>)}
        <label><input type="checkbox" checked={ack} onChange={e => setAck(e.target.checked)} disabled={busy} /> I reviewed this contract call and its destination.</label>
        <div style={{ display: "flex", gap: 8 }}>
          <button className="btn" disabled={busy || !ack} onClick={() => void run(async () => {
            const r = ready;
            setReady(null);
            const io = await defaultPqCallIo();
            const out = await approvePqCall(io, r, ack);
            setHash(out.userOpHash);
            setNote(out.note ?? "Submitted. Check for inclusion below.");
          })}>Approve mint</button>
          <button className="btn btn-ghost" disabled={busy} onClick={() => void run(async () => {
            const r = ready; setReady(null);
            await cancelPqCall(await defaultPqCallIo(), r);
            setNote("Mint cancelled.");
          })}>Cancel</button>
        </div>
      </>}
      {hash && <button className="btn" disabled={busy} onClick={() => void run(async () => {
        const status = await pqCallStatus(await defaultPqCallIo(), hash);
        if ((status.state === "included" && !status.success) || (status.state === "refused" && status.dropped)) {
          setHash(null);
        }
        setNote(status.state === "included"
          ? status.success ? "Home mint included in block " + status.blockNumber + "." : "The mint reverted. Your home was not created by this operation."
          : status.state === "refused" ? status.message : "The operation has no confirmed inclusion yet. Check again.");
      })}>Check mint status</button>}
      {note && <p role="status" style={{ overflowWrap: "anywhere" }}>{note}</p>}
    </div>
  );
}
