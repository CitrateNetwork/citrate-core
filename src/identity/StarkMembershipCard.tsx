// =====================================================================
// citrate-core — TOK1B membership identity + mint card (B21)
//
// Shows the device's membership identity commitment (public), creates one on request, registers
// it with Citrate's identity service (the attestor that adds verified members to the member tree
// on the network; MINT-062, starkRegister.ts), waits until identity reports it on the network,
// and runs the mint. The mint is the member PQAccount's
// sponsored UserOp (pqMint.ts); there is no wallet-EOA mint (PQ-mandatory, owner R3.1). Core
// proves membership on this device (stages shown as a progress bar), registers the account with
// the member's identity first (its own approval: the sponsor pays only for a registered account),
// builds the mint as a sponsored operation from that account, and holds it for the member's
// approval (HIC-1: what it does, who pays, the hash that is signed). Approve signs and sends;
// Cancel signs nothing. The seed and the keys never reach this view (core holds them; see
// starkMembership.ts and pqMint.ts).
// =====================================================================
import { useEffect, useRef, useState, type CSSProperties } from "react";
import { recordUiError } from "../shell/errorRing";
import { defaultStandingIo, loadMembershipStanding } from "../wallet/membershipStanding";
import { checkingManualMint, forgetMint, mintSession, pendingMint, requireUnminted, sendReviewedMint } from "./mintRecovery";
import { pokeMemberTokenAuto } from "./memberTokenAuto";
import {
  createStarkIdentity,
  defaultStarkIo,
  loadStarkIdentity,
  shortHex,
  starkProgress,
  type StarkIdentity,
  type StarkIo,
  type StarkStage,
} from "./starkMembership";
import {
  NO_GUARDIANS_WARNING,
  checkSentMint,
  keepChecking,
  mintPollMs,
  statusDetail,
  approvePqBind,
  bindSummary,
  cancelPqBind,
  cancelPqMint,
  loadPqAccount,
  mintFailure,
  mintFailureText,
  mintSummary,
  mintWait,
  preparePqBind,
  preparePqMint,
  statusLine,
  type MintWait,
  type PqAccountView,
  type PqBindReady,
  type PqMintReady,
  type PqMintStatus,
} from "./pqMint";
import {
  POLL_GAVE_UP,
  REGISTRATION_UNREAD,
  canCheckAgain,
  canRegister,
  isWaiting,
  pollRegistration,
  registerStark,
  starkRegistration,
  type RegistrationView,
} from "./starkRegister";

/** A sent mint as the card follows it. */
interface SentMint {
  hash: string;
  status: PqMintStatus | null;
  /** When it was sent and when the sponsor's approval ends (unix seconds; 0 = not read). */
  sentAtSecs: number;
  validUntilSecs: number;
  wait: MintWait;
  /** The card is still asking for the receipt. */
  checking: boolean;
  /** UI-RECONCILE-066 (#1989): the send's answer was unclear; the card also reads the chain. */
  unknown: boolean;
  /** The last receipt read failed (the gate refuses anonymous receipt reads). */
  receiptUnread: boolean;
  /** The chain's answer: the token is on the member account (true), not yet (false), unread (null). */
  minted: boolean | null;
}

/** UI-RECONCILE-066: the chain read behind the fallback: identity standing's MemberSBTv2.balanceOf
 * of the member account (null when not read). */
async function readMintedOnChain(): Promise<boolean | null> {
  const v = await loadMembershipStanding(await defaultStandingIo());
  return v ? v.facts.minted : null;
}

const nowSecs = (): number => Math.floor(Date.now() / 1000);

const eyebrow: CSSProperties = {
  fontFamily: "var(--font-mono)",
  fontSize: 11,
  fontWeight: 500,
  letterSpacing: ".14em",
  textTransform: "uppercase",
  color: "var(--tx-3)",
};
const note: CSSProperties = { fontSize: 11.5, color: "var(--tx-3)", lineHeight: 1.5 };

/** Core's sentence for a failed step; a service's own code goes to the diagnostics ring. */
const message = mintFailure;

export interface StarkMembershipViewProps {
  guided?: boolean;
  onReload?: () => void;
  identity: StarkIdentity | null;
  error: string | null;
  busy: boolean;
  stage: StarkStage | null;
  /** The member's PQAccount (null while loading or when the network has none). */
  account: PqAccountView | null;
  /** A mint waiting for the member's approval. */
  ready: PqMintReady | null;
  /** The account's identity binding waiting for the member's approval (before the first mint). */
  binding: PqBindReady | null;
  /** The sent mint's operation hash, its last known state, and where its wait stands. */
  sent: { hash: string; status: PqMintStatus | null; wait?: MintWait; checking?: boolean; unknown?: boolean; receiptUnread?: boolean; minted?: boolean | null } | null;
  /** Where the commitment stands with Citrate (null while it is read). */
  registration: RegistrationView | null;
  /** The poll stopped while the commitment was still waiting for the network. */
  pollGaveUp: boolean;
  /** The last read of the standing failed (the reason is in `error`). */
  registrationFailed: boolean;
  /** The registration's own failure line (a refused or failed read or register), apart from `error`. */
  registrationError?: string | null;
  /** The poll stopped because asking again cannot help (sign-in ended, hourly limit). */
  pollStopped?: boolean;
  attestor: string;
  onAttestor: (s: string) => void;
  onCreate: () => void;
  onRegister: () => void;
  onCheckAgain: () => void;
  onMint: () => void;
  onApprove: () => void;
  onCancel: () => void;
}

export function StarkMembershipView(p: StarkMembershipViewProps) {
  const prog = starkProgress(p.stage);
  const confirmed = p.sent?.minted === true || (p.sent?.status?.state === "included" && p.sent.status.success);
  const retryable = p.sent?.status?.state === "dropped" || p.sent?.status?.state === "included" || p.sent?.wait === "lapsed";
  const awaiting = !!p.sent && !confirmed && !retryable;
  return (
    <div className="surface" style={{ padding: p.guided ? 10 : 20, display: "flex", flexDirection: "column", gap: p.guided ? 8 : 12, minWidth: 0, overflowWrap: "anywhere" }} data-testid="stark-membership">
      {!p.guided && <>
      <div style={eyebrow}>Membership · private proof</div>
      <div style={{ fontSize: 15, fontWeight: 500 }}>Membership identity</div>
      {p.identity?.commitment ? (
        <div style={note} data-testid="stark-commitment">
          Your membership commitment (public; it is the only part of your identity shared with Citrate):{" "}
          <span className="mono" title={p.identity.commitment}>
            {shortHex(p.identity.commitment)}
          </span>
        </div>
      ) : (
        <div style={note}>
          No membership identity on this device yet. It is made and kept here, sealed; only its public commitment is shown.
        </div>
      )}
      </>}
      {p.guided && !p.identity && !p.error && <div style={note}>Checking this device's membership…</div>}
      {!p.identity?.commitment && (!p.guided || p.identity) && (
        <button className="btn" disabled={p.busy || p.identity === null} onClick={p.onCreate} data-testid="stark-create">
          Create membership identity
        </button>
      )}
      {p.identity?.commitment && (
        <div style={{ display: "flex", flexDirection: "column", gap: 8 }} data-testid="stark-registration">
          {!p.guided && <div style={{ fontSize: 13.5, fontWeight: 500 }}>Register with Citrate</div>}
          <div style={note} data-testid="stark-registration-status">
            {p.registration ? p.registration.message : p.registrationFailed ? REGISTRATION_UNREAD : "Checking your registration with Citrate."}
          </div>
          {p.registrationError && (
            <div style={{ ...note, color: "var(--warn)" }} data-testid="stark-registration-error">
              {p.registrationError}
            </div>
          )}
          {canRegister(p.registration) && (
            <>
              <div style={note}>
                Citrate's identity service checks that your verification is current, then adds this commitment to the member tree on the
                network. Only the commitment above is sent; the secret it comes from stays on this device.
              </div>
              <button className="btn primary" disabled={p.busy} onClick={p.onRegister} data-testid="stark-register">
                Register with Citrate
              </button>
            </>
          )}
          {isWaiting(p.registration) && !p.pollGaveUp && !p.pollStopped && (
            <div style={note} data-testid="stark-registration-waiting">
              Core checks again every 30 seconds. You can leave this page; the registration continues on Citrate's side.
            </div>
          )}
          {isWaiting(p.registration) && p.pollGaveUp && !p.pollStopped && (
            <div style={{ ...note, color: "var(--warn)" }} data-testid="stark-registration-gave-up">
              {POLL_GAVE_UP}
            </div>
          )}
          {isWaiting(p.registration) && p.pollStopped && (
            <div style={note} data-testid="stark-registration-stopped">
              Core has stopped checking by itself. Your registration continues on Citrate's side.
            </div>
          )}
          {canCheckAgain(p.registration, p.registrationFailed, p.pollGaveUp || !!p.pollStopped) && (
            <button className="btn" disabled={p.busy} onClick={p.onCheckAgain} data-testid="stark-check-again">
              Check again
            </button>
          )}
        </div>
      )}
      {p.identity?.commitment && (
        <>
          {!p.guided && <label style={note}>
            Attestor address
            <input
              className="input mono"
              value={p.attestor}
              onChange={(e) => p.onAttestor(e.target.value)}
              placeholder="0x…"
              disabled={p.busy}
              data-testid="stark-attestor"
            />
          </label>}
          <div style={note} data-testid="pq-account">
            {p.account?.address ? (
              <>
                Your member account:{" "}
                <span className="mono" title={p.account.address}>
                  {shortHex(p.account.address)}
                </span>
              </>
            ) : (
              "Your member account is made on this device with your first mint (its ML-DSA-65 key is sealed here; your wallet key co-signs)."
            )}
          </div>
          <div style={{ ...note, color: "var(--warn)" }} data-testid="pq-no-guardians">
            {NO_GUARDIANS_WARNING}
          </div>
          {!confirmed && !awaiting && (!p.guided || (!p.ready && !p.binding)) && <button
            className="btn primary"
            style={p.guided ? { whiteSpace: "normal", height: "auto", paddingBlock: 8 } : undefined}
            disabled={p.busy || !!p.ready || !!p.binding || !p.registration?.mintReady || (p.guided && (!p.attestor || !p.account))}
            onClick={p.onMint}
            data-testid="stark-mint"
          >
            {p.guided ? "Prove membership and prepare mint" : "Prove membership and prepare the mint"}
          </button>}
          {!p.registration?.mintReady && (
            <div style={note} data-testid="stark-mint-waits">
              The mint opens once Citrate reports your commitment on the network and your verification is current.
            </div>
          )}
        </>
      )}
      {p.stage && (
        <div data-testid="stark-progress">
          <div style={{ height: 6, borderRadius: 3, background: "var(--bg-3)" }}>
            <div style={{ width: `${prog.pct}%`, height: 6, borderRadius: 3, background: prog.done ? "var(--ok)" : "var(--accent)" }} />
          </div>
          <div style={note}>{prog.label}</div>
        </div>
      )}
      {p.binding && (
        <div style={{ display: "flex", flexDirection: "column", gap: 8 }} data-testid="pq-bind-confirm">
          <div style={{ fontSize: 13.5, fontWeight: 500 }}>Register your member account?</div>
          {bindSummary(p.binding).map((line) => (
            <div key={line} style={{ ...note, wordBreak: "break-all" }}>
              {line}
            </div>
          ))}
          <div style={note}>
            Nothing has been signed or sent yet. This approval expires in {Math.max(1, Math.round(p.binding.expiresInSecs / 60))} minutes; the mint is
            prepared right after.
          </div>
          <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
            <button className="btn primary" disabled={p.busy} onClick={p.onApprove} data-testid="pq-approve">
              Approve and register
            </button>
            <button className="btn" disabled={p.busy} onClick={p.onCancel} data-testid="pq-cancel">
              Cancel
            </button>
          </div>
        </div>
      )}
      {p.ready && (
        <div style={{ display: "flex", flexDirection: "column", gap: 8 }} data-testid="pq-confirm">
          <div style={{ fontSize: 13.5, fontWeight: 500 }}>Approve this mint?</div>
          <div style={note}>Network {p.ready.ceremony.chainId} · The node bond is issued separately after payment and mint confirmation.</div>
          {mintSummary(p.ready).map((line) => (
            <div key={line} style={{ ...note, wordBreak: "break-all" }}>
              {line}
            </div>
          ))}
          <div style={note}>Nothing has been signed or sent yet. This approval expires in {Math.round(p.ready.expiresInSecs / 60)} minutes.</div>
          <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
            <button className="btn primary" disabled={p.busy} onClick={p.onApprove} data-testid="pq-approve">
              Approve and send
            </button>
            <button className="btn" disabled={p.busy} onClick={p.onCancel} data-testid="pq-cancel">
              Cancel
            </button>
          </div>
        </div>
      )}
      {p.sent && (
        <div role="status" style={{ ...note, overflowWrap: "anywhere" }} data-testid="pq-status">
          {statusLine(p.sent.status, p.sent.hash, p.sent.wait ?? "waiting", p.sent.checking ?? true, {
            unknown: p.sent.unknown,
            receiptUnread: p.sent.receiptUnread,
            minted: p.sent.minted,
          })}
        </div>
      )}
      {p.onReload && ((awaiting && p.sent?.checking === false) || (!p.ready && !p.binding && (
        (p.error && (!p.identity || !p.account)) || (p.guided && p.registration?.mintReady && !p.attestor)
      ))) && (
        <div style={note}>
          {p.guided && p.registration?.mintReady && !p.attestor && "Core could not confirm the provider of your membership proof. "}
          <button type="button" className="btn btn-secondary btn-sm" disabled={p.busy} onClick={p.onReload} data-testid="pq-recheck">
            {awaiting ? "Check pending mint" : "Check membership again"}
          </button>
        </div>
      )}
      {p.error && (
        <div role="alert" style={{ ...note, color: "var(--danger)" }} data-testid="stark-error">
          {p.error}
        </div>
      )}
    </div>
  );
}

/** The live card: loads the identity from core and runs the calls. */
export function StarkMembershipCard({ setup }: { setup?: { account: string; refresh: () => void } } = {}) {
  const scope = useRef(mintSession());
  const active = useRef(false);
  const running = useRef(false);
  const refresh = setup?.refresh;
  const guided = !!setup;
  const [reload, setReload] = useState(0);
  const [identity, setIdentity] = useState<StarkIdentity | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [stage, setStage] = useState<StarkStage | null>(null);
  const [account, setAccount] = useState<PqAccountView | null>(null);
  const [ready, setReady] = useState<PqMintReady | null>(null);
  const [binding, setBinding] = useState<PqBindReady | null>(null);
  const [sent, setSent] = useState<SentMint | null>(null);
  /** The last status-read failure shown, so a repeating one is recorded once. */
  const statusFailure = useRef<string | null>(null);
  /** The last bundler detail recorded for the sent mint's status, so a repeating one is recorded once. */
  const statusNote = useRef<string | null>(null);
  const [attestor, setAttestor] = useState("");
  const [registration, setRegistration] = useState<RegistrationView | null>(null);
  const [pollGaveUp, setPollGaveUp] = useState(false);
  const [registrationFailed, setRegistrationFailed] = useState(false);
  /** The registration's own failure line: a poll read clears this one, never the shared `error`. */
  const [registrationError, setRegistrationError] = useState<string | null>(null);
  const [pollStopped, setPollStopped] = useState(false);
  /** Bumped to start (or restart) the registration poll. */
  const [pollRun, setPollRun] = useState(0);

  useEffect(() => {
    let live = true;
    active.current = true;
    defaultStarkIo()
      .then(async (io) => {
        const id = await loadStarkIdentity(io);
        if (live) setIdentity(id);
        if (id.commitment) {
          // A failed read (signed out, offline) is said on the card and must not stop the
          // account below from loading.
          try {
            const reg = await starkRegistration(io);
            if (!live) return;
            setRegistration(reg);
            if (isWaiting(reg)) setPollRun((n) => n + 1);
          } catch (e) {
            if (!live) return;
            setRegistrationFailed(true);
            setRegistrationError(message(e));
          }
        }
        const acct = await loadPqAccount(io);
        if (!live) return;
        if (acct.address) {
          const saved = pendingMint(acct.address);
          if (saved) setSent({
            hash: saved.hash, status: null, sentAtSecs: saved.sentAtSecs, validUntilSecs: saved.validUntilSecs,
            wait: "waiting", checking: true, unknown: true, receiptUnread: false, minted: null,
          });
        }
        setAccount(acct);
      })
      .catch((e) => live && setError(message(e)));
    return () => {
      active.current = false;
      live = false;
    };
  }, [reload]);

  // The attestor the member names in the mint is the one identity registered the commitment with.
  useEffect(() => {
    const a = registration?.attestor;
    if (a || guided) setAttestor((cur) => guided ? a ?? "" : cur || a || "");
  }, [registration, guided]);

  // After registering: ask identity until the commitment is on the network (bounded; the member
  // can check again after the poll stops).
  useEffect(() => {
    if (pollRun === 0) return;
    let live = true;
    setPollGaveUp(false);
    setPollStopped(false);
    (async () => {
      const io = await defaultStarkIo();
      const { gaveUp, stopped } = await pollRegistration(
        () => starkRegistration(io),
        (r) => {
          setRegistration(r);
          setRegistrationFailed(false);
          // Only the registration's own line: an unrelated error stays on the card.
          setRegistrationError(null);
        },
        { live: () => live, onError: (e) => live && setRegistrationError(message(e)) },
      );
      if (!live) return;
      if (gaveUp) setPollGaveUp(true);
      // Asking again cannot change the answer (sign-in ended, hourly limit): the reason is on
      // the card and the member decides when to check again.
      if (stopped) setPollStopped(true);
    })().catch((e) => live && setRegistrationError(message(e)));
    return () => {
      live = false;
    };
  }, [pollRun]);

  // After sending: ask for the receipt until the mint is in a block, the sponsor's approval of
  // the operation has ended, or STATUS_POLL_MAX_SECS have passed. UI-RECONCILE-066 (#1989): when the
  // send was unclear or the receipt cannot be read (Citrate's gate refuses an anonymous receipt read),
  // the card reads the chain instead, on the slower clock; once the token shows it says so, stops,
  // and wakes the member token scheduler. Each answer sets `sent` again, which schedules the next.
  useEffect(() => {
    if (!sent || !sent.checking || sent.minted === true || sent.status?.state === "included" || sent.status?.state === "dropped") return;
    let live = true;
    const t = setTimeout(async () => {
      const c = await checkSentMint(await defaultStarkIo(), sent.hash, sent.status, sent.unknown, readMintedOnChain);
      if (!live || scope.current !== mintSession()) return;
      if (c.receiptUnread) {
        const text = mintFailureText(c.receiptError);
        if (statusFailure.current !== text) {
          statusFailure.current = text;
          mintFailure(c.receiptError);
        }
        // Only when the chain could not be read either is there nothing better to say.
        if (c.minted === null) setError(text);
      } else {
        statusFailure.current = null;
      }
      const now = nowSecs();
      const elapsed = mintWait(sent.sentAtSecs, sent.validUntilSecs, now);
      // A deadline alone never establishes failure. Rechecking the pending mint asks
      // the scheduler for fresh receipt, token and bond reads before offering a retry.
      const wait = elapsed === "lapsed" ? "late" : elapsed;
      const checking = keepChecking(c.status, elapsed, sent.sentAtSecs, now, c.minted);
      const detail = statusDetail(c.status);
      if (detail && statusNote.current !== detail) {
        statusNote.current = detail;
        recordUiError("membership mint status: " + detail);
      }
      const done = c.minted === true || (c.status?.state === "included" && c.status.success);
      if (done) setError(null);
      if (c.minted === true || c.status?.state === "dropped" || (c.status?.state === "included" && !c.status.success)) {
        try { forgetMint(sent.hash); } catch (e) { setError(message(e)); }
      }
      if (done || !checking) {
        refresh?.();
        pokeMemberTokenAuto();
      }
      setSent({ ...sent, status: c.status, wait, checking, receiptUnread: c.receiptUnread, minted: c.minted ?? sent.minted });
    }, mintPollMs({ unknown: sent.unknown, receiptUnread: sent.receiptUnread }));
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [sent, refresh]);

  const run = async (f: () => Promise<void>, failureStage?: string) => {
    if (!active.current || scope.current !== mintSession() || running.current) return;
    running.current = true;
    setBusy(true);
    setError(null);
    try {
      await f();
    } catch (e) {
      setStage(null);
      setError((failureStage ? failureStage + " " : "") + message(e));
      if (active.current) refresh?.();
    } finally {
      running.current = false;
      setBusy(false);
    }
  };

  /** Read the standing now; start the bounded poll when it is still waiting for the network. */
  const readRegistration = async (io: StarkIo) => {
    let r: RegistrationView;
    try {
      r = await starkRegistration(io);
    } catch (e) {
      setRegistrationFailed(true);
      setRegistrationError(message(e));
      return;
    }
    setRegistrationFailed(false);
    setRegistrationError(null);
    setRegistration(r);
    setPollGaveUp(false);
    setPollStopped(false);
    if (isWaiting(r)) setPollRun((n) => n + 1);
  };

  async function prepare(io: StarkIo, account: string) {
    if (setup?.account && setup.account.toLowerCase() !== account.toLowerCase())
      throw new Error("Your member account changed. Check setup before continuing.");
    await requireUnminted(io, account);
    if (!active.current) return;
    const prepared = await preparePqMint(io, attestor, setStage);
    if (!active.current || prepared.account.toLowerCase() !== account.toLowerCase()) {
      await cancelPqMint(io, prepared);
      throw new Error("Your member account changed. Check setup before continuing.");
    }
    setReady(prepared);
  }

  return (
    <StarkMembershipView
      guided={guided}
      identity={identity}
      error={error}
      busy={busy}
      stage={stage}
      account={account}
      ready={ready}
      binding={binding}
      sent={sent}
      registration={registration}
      pollGaveUp={pollGaveUp}
      registrationFailed={registrationFailed}
      registrationError={registrationError}
      pollStopped={pollStopped}
      attestor={attestor}
      onAttestor={setAttestor}
      onReload={() =>
        run(async () => {
          const io = await defaultStarkIo();
          if (sent && !(await checkingManualMint(io))) setSent(null);
          if (!active.current) return;
          setReload((n) => n + 1);
          refresh?.();
        })
      }
      onCreate={() =>
        run(async () => {
          const io = await defaultStarkIo();
          setIdentity(await createStarkIdentity(io));
          await readRegistration(io);
        })
      }
      onRegister={() =>
        run(async () => {
          let r: RegistrationView;
          try {
            r = await registerStark(await defaultStarkIo());
          } catch (e) {
            // The refusal (or "may or may not have been recorded") is the registration's own
            // line; Check again stays on offer beside Register.
            setRegistrationError(message(e));
            return;
          }
          setRegistrationFailed(false);
          setRegistrationError(null);
          setRegistration(r);
          if (isWaiting(r)) setPollRun((n) => n + 1);
        })
      }
      onCheckAgain={() => run(async () => readRegistration(await defaultStarkIo()))}
      onMint={() =>
        run(async () => {
          setReady(null);
          setBinding(null);
          setSent(null);
          setStage(null);
          const io = await defaultStarkIo();
          // The sponsor pays only for an account registered with the member's identity
          // (bundler#25): register it first, with its own approval, when identity has no binding.
          const b = await preparePqBind(io);
          if (!active.current || (setup?.account && setup.account.toLowerCase() !== b.account.toLowerCase())) {
            if (!b.bound) await cancelPqBind(io, b);
            throw new Error("Your member account changed. Check setup before continuing.");
          }
          setAccount({ address: b.account, guardians: 0 });
          if (!b.bound) {
            setBinding(b);
            return;
          }
          await prepare(io, b.account);
        }, "Mint preparation stopped.")
      }
      onApprove={() =>
        run(async () => {
          const io = await defaultStarkIo();
          if (binding) {
            const b = binding;
            setBinding(null);
            if (!active.current) return;
            if (!(await approvePqBind(io, b, () => active.current && scope.current === mintSession()))) throw new Error("identity did not record the registration; nothing was proved or sent.");
            await prepare(io, b.account);
            return;
          }
          if (!ready) return;
          const r = ready;
          setReady(null);
          setStage(null);
          const s = await sendReviewedMint(io, r, () => active.current && scope.current === mintSession());
          pokeMemberTokenAuto();
          if (!active.current) return;
          setSent({
            hash: s.userOpHash,
            status: null,
            sentAtSecs: nowSecs(),
            validUntilSecs: s.validUntilSecs,
            wait: "waiting",
            checking: true,
            unknown: s.outcomeUnknown,
            receiptUnread: false,
            minted: null,
          });
        }, binding ? "Account setup stopped." : "Mint approval or submission stopped.")
      }
      onCancel={() =>
        run(async () => {
          const io = await defaultStarkIo();
          if (binding) {
            const b = binding;
            setBinding(null);
            await cancelPqBind(io, b);
            return;
          }
          if (!ready) return;
          const r = ready;
          setReady(null);
          setStage(null);
          await cancelPqMint(io, r);
        })
      }
    />
  );
}
