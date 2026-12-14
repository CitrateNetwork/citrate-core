// =====================================================================
// citrate-core L8-WP11d: "This computer" for Train together. Three controls, in order:
//   Set up this computer for training  -> fl_worker_key_create, then the key's address only
//   Link your wallet                   -> core's binding message, one approval card, the ceremony
//   Make my join file                  -> fl_worker_join_request; save or copy core's JSON
// Each computer is set up on that computer (its key never leaves it). Nothing here sends anything:
// the round's operator admits this computer from the join file.
// =====================================================================
import { useEffect, useState } from "react";
import type { RoundCatalogEntry, TrainTogetherDomain, WorkerJoinFile, WorkerKeyStatus } from "../../bridge/lanes/l8";
import { downloadText } from "../download";
import { Card, Eyebrow, Hex, Note, Unknown } from "../primitives";
import { joinFileName, joinFileText, joinProblem, linkWallet, type LinkDeps, type LinkOutcome } from "./enroll";

export interface EnrollThisComputerProps {
  tt: TrainTogetherDomain;
  signing: LinkDeps["signing"];
  requestSig: LinkDeps["requestSig"];
  /** This app's wallet address ("" when there is none yet). */
  wallet: string;
  /** The address book's FederatedRoundLedger (FlNetworkState), or null when it has none. */
  ledger: string | null;
  /** Test seams; default to the webview's download and clipboard. */
  save?: (name: string, text: string) => Promise<string>;
  copy?: (text: string) => Promise<void>;
}

type KeyRead = "reading" | null | WorkerKeyStatus | { failed: string };
type RoundsRead = "reading" | { listed: RoundCatalogEntry[] } | { none: string };

const why = (e: unknown) => (e instanceof Error ? e.message : String(e));
const isFailed = (k: KeyRead): k is { failed: string } => typeof k === "object" && k !== null && "failed" in k;
const hasKey = (k: KeyRead): k is WorkerKeyStatus => typeof k === "object" && k !== null && "address" in k;

/** "Computer" and six random hex digits: a default name that says nothing about the member. */
function randomComputerName(): string {
  const b = new Uint8Array(3);
  globalThis.crypto.getRandomValues(b);
  return `Computer ${Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("")}`;
}

export function EnrollThisComputer(p: EnrollThisComputerProps) {
  const save = p.save ?? ((name: string, text: string) => downloadText(name, text, "application/json"));
  const copy = p.copy ?? ((text: string) => navigator.clipboard.writeText(text));
  const [key, setKey] = useState<KeyRead>("reading");
  const [busy, setBusy] = useState(false);
  const [link, setLink] = useState<LinkOutcome | null>(null);
  const [rounds, setRounds] = useState<RoundsRead>("reading");
  const [clusterId, setClusterId] = useState("");
  // SEC6-10: the operator sees this name with the wallet, so it starts random, not identifying.
  const [label, setLabel] = useState(randomComputerName);
  const [join, setJoin] = useState<WorkerJoinFile | { failed: string } | null>(null);
  const [note, setNote] = useState("");

  useEffect(() => {
    p.tt.workerKeyStatus().then(setKey, (e) => setKey({ failed: why(e) }));
    p.tt.rounds().then(
      (r) => {
        if (r.state === "listed" && r.rounds.length > 0) {
          setRounds({ listed: r.rounds });
          setClusterId(r.rounds[0].frlClusterId);
        } else setRounds({ none: r.state === "listed" ? "the coordinator lists no round right now" : r.reason });
      },
      (e) => setRounds({ none: why(e) }),
    );
  }, []);

  const setUp = async () => {
    setBusy(true);
    try {
      setKey(await p.tt.workerKeyCreate());
    } catch (e) {
      setKey({ failed: why(e) });
    } finally {
      setBusy(false);
    }
  };

  const linkIt = async () => {
    setBusy(true);
    setJoin(null);
    try {
      setLink(await linkWallet({ enroll: p.tt, signing: p.signing, requestSig: p.requestSig }, p.wallet));
    } finally {
      setBusy(false);
    }
  };

  const linked = link?.kind === "linked" ? link : null;
  const problem = joinProblem({ ledger: p.ledger, clusterId, label });

  const makeJoin = async () => {
    if (!linked || problem || !p.ledger) return;
    setBusy(true);
    setNote("");
    try {
      setJoin(
        await p.tt.workerJoinRequest({
          chainId: linked.binding.chainId,
          ledger: p.ledger.toLowerCase(),
          clusterId: clusterId.trim().toLowerCase(),
          label: label.trim(),
          wallet: linked.binding.wallet,
          bindingSignature: linked.signature,
        }),
      );
    } catch (e) {
      setJoin({ failed: why(e) });
    } finally {
      setBusy(false);
    }
  };

  const file = join && !("failed" in join) ? join : null;

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 12, maxWidth: 820 }} data-testid="enroll-this-computer">
      <Note>Set up each computer on that computer: its training key is made there and never leaves it. Nothing on this page sends anything.</Note>

      <Card testid="enroll-key">
        <Eyebrow>1 · Set up this computer for training</Eyebrow>
        {key === "reading" && <span className="fl-muted">Reading this computer's training key…</span>}
        {isFailed(key) && <Unknown reason={key.failed} />}
        {key === null && (
          <button type="button" className="btn btn-primary" style={{ alignSelf: "flex-start" }} disabled={busy} onClick={setUp}>
            Set up this computer for training
          </button>
        )}
        {hasKey(key) && (
          <span data-testid="enroll-address">
            This computer's address: <Hex value={key.address} head={10} tail={6} />
          </span>
        )}
      </Card>

      <Card testid="enroll-link">
        <Eyebrow>2 · Link your wallet</Eyebrow>
        <span>
          Wallet: {p.wallet ? <Hex value={p.wallet} head={10} tail={6} /> : <Unknown reason="no wallet in this app yet" />}
        </span>
        {!hasKey(key) ? (
          <span className="fl-muted">Set up this computer first.</span>
        ) : (
          <button type="button" className="btn btn-secondary" style={{ alignSelf: "flex-start" }} disabled={busy || !p.wallet} onClick={linkIt}>
            Link your wallet
          </button>
        )}
        {link?.kind === "linked" && <span data-testid="enroll-linked">Linked. Your wallet signed for this computer; no funds moved.</span>}
        {link?.kind === "declined" && <span data-testid="enroll-declined">Declined. Nothing was signed.</span>}
        {link?.kind === "failed" && <Unknown reason={link.reason} />}
      </Card>

      <Card testid="enroll-join">
        <Eyebrow>3 · Make my join file</Eyebrow>
        {!linked ? (
          <span className="fl-muted">Link your wallet first.</span>
        ) : (
          <>
            <label style={{ display: "flex", flexDirection: "column", gap: 4 }}>
              Name this computer
              <input className="input" value={label} maxLength={64} onChange={(e) => setLabel(e.target.value)} aria-label="Name this computer" />
              <span className="fl-muted" data-testid="enroll-label-hint">
                The round's operator sees this name with your wallet. Use a name that does not identify you.
              </span>
            </label>
            {rounds === "reading" && <span className="fl-muted">Reading the round list…</span>}
            {typeof rounds === "object" && "listed" in rounds && (
              <label style={{ display: "flex", flexDirection: "column", gap: 4 }}>
                Round
                <select className="input" value={clusterId} onChange={(e) => setClusterId(e.target.value)} aria-label="Round">
                  {rounds.listed.map((r) => (
                    <option key={r.roundId} value={r.frlClusterId}>
                      {r.title}
                    </option>
                  ))}
                </select>
              </label>
            )}
            {typeof rounds === "object" && "none" in rounds && (
              <label style={{ display: "flex", flexDirection: "column", gap: 4 }} data-testid="enroll-cluster-field">
                <span>
                  No round is listed ({rounds.none}). Paste the cluster id the round's operator gave you.
                </span>
                <input className="input" value={clusterId} onChange={(e) => setClusterId(e.target.value)} aria-label="Cluster id" spellCheck={false} />
              </label>
            )}
            {problem && <span className="fl-muted" data-testid="enroll-join-problem">{problem}</span>}
            <button type="button" className="btn btn-secondary" style={{ alignSelf: "flex-start" }} disabled={busy || problem !== null} onClick={makeJoin}>
              Make my join file
            </button>
          </>
        )}
        {join && "failed" in join && <Unknown reason={join.failed} />}
        {file && (
          <>
            <pre data-testid="enroll-join-json" style={{ whiteSpace: "pre-wrap", wordBreak: "break-all", fontSize: 12 }}>
              {joinFileText(file)}
            </pre>
            <div style={{ display: "flex", gap: 8 }}>
              <button type="button" className="btn btn-ghost" onClick={async () => setNote(await save(joinFileName(file.label), joinFileText(file)).catch(why))}>
                Save
              </button>
              <button
                type="button"
                className="btn btn-ghost"
                onClick={async () => {
                  try {
                    await copy(joinFileText(file));
                    setNote("Copied the join file.");
                  } catch (e) {
                    setNote("Couldn't copy: " + why(e));
                  }
                }}
              >
                Copy
              </button>
            </div>
            <span className="fl-muted">Give this file to the round's operator. It holds no secret.</span>
          </>
        )}
        {note && <span data-testid="enroll-note">{note}</span>}
      </Card>
    </div>
  );
}
