// =====================================================================
// citrate-core: the runtime permission profile sign-off screen (0.6.3 AUTONOMY-IMPL AI-3, spec
// AUTONOMY-REVIEW 4.6 and 4.7).
//
// One screen per runtime: what the profile lets the runtime do without asking, what still asks,
// and the honest limits of this version of Core. "Sign and start" prepares the profile in core
// (runtime_profile_prepare), shows core's own summary of what it allows, and confirms the one-shot
// id (runtime_profile_confirm) after the 500 ms read guard. "Ask me each time instead" stores
// nothing. Core checks the terms again on confirm and records the sign-off before it takes effect;
// this screen decides nothing.
//
// Copy: the spec's 4.7 text, held to what this build enforces (no false promises). Lines the spec
// has that this build does not yet keep (installs from the listed sites, hour-long commands, a
// settings page to change the profile) are left out until the work that keeps them lands.
// Data source (Rule 7): bridge.hic.runtimeProfileGet / Prepare / Confirm / Discard, core's
// `runtime_profile_*` commands over the sealed `<app data>/agent/runtime-profiles.json`.
// =====================================================================
import { useEffect, useId, useRef, useState, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import { bridge } from "../bridge";
import type { ProfileConfirmation, ProfileTerms, RuntimeProfileView } from "./hicRuntimeProfile";
import { currentSignoff, finishSignoff, registerSignoffHost, subscribeSignoff, type SignoffOutcome } from "./hicRuntimeProfileGate";

/** How long a fresh confirmation ignores "Sign and start" (ms), as the level chooser. */
export const SIGNOFF_GUARD_MS = 500;

export interface SignoffCopy {
  title: string;
  paragraphs: string[];
  /** The runtime works in a folder the member picks (goose, Hermes). */
  asksFolder: boolean;
  folderLabel: string;
}

const NEVER = "It can never spend your SALT, sign anything, or change its own permissions.";

/** goose's commands are not bound by NEVER on this version (review of #1875): only what Core itself keeps. */
const GOOSE_NEVER = "Core never signs, spends or sends SALT for goose: those always ask you in Core.";

/** The sign-off copy for a runtime this build offers a profile for, or the ask-each-time copy. */
export function signoffCopy(runtimeId: string, offersAuto: boolean, label: string = runtimeId): SignoffCopy {
  if (!offersAuto) {
    return {
      title: `Set up ${label}`,
      paragraphs: [
        `On this version of Citrate Core, ${label} asks you before each action it takes. A profile that lets it work without asking is not offered for it yet.`,
      ],
      asksFolder: false,
      folderLabel: "",
    };
  }
  switch (runtimeId) {
    case "codex":
      return {
        title: "Set up Codex for coding in your repo",
        paragraphs: [
          "Codex will work in a copy of the repo you pick. Inside that copy it can read and edit files without asking you, and run commands that change nothing in its sandbox.",
          "On this version, a command that changes files and every commit ask you first. It asks you before it pushes code, opens a pull request, writes outside that copy, or reaches any website. Installing packages asks you too.",
          NEVER,
          "You can stop Codex at any time from the HIC pill. Any change that gives Codex more freedom asks you to sign again.",
        ],
        asksFolder: false,
        folderLabel: "",
      };
    case "goose":
      return {
        title: "Set up goose for long tasks",
        paragraphs: [
          "goose will work in the folder you pick. It can change files in that folder without asking you each time. Its file edits outside the folder ask you.",
          "Its commands are different. On this version of Citrate Core, goose runs commands in that folder without asking you, and they are not run in a sandbox: a command can write, delete, install or connect anywhere your user account can, outside the folder too. Only pick a folder you are comfortable with, and keep an eye on long runs.",
          "Core reads each command and asks you first when it recognises pushing code, opening a pull request, publishing, installing, sending to a chain or signing, using keys, connecting to another machine, uploading, or changing goose's or Core's settings. This check is best effort: a command can hide what it does, and then it runs without asking.",
          GOOSE_NEVER,
          "Any change that gives goose more freedom asks you to sign again.",
        ],
        asksFolder: true,
        folderLabel: "The folder goose works in",
      };
    default:
      return {
        title: "Set up Hermes",
        paragraphs: [
          "When Hermes runs over ACP, it can edit files in the folder you pick without asking you each time.",
          "On this version it asks you before every command, builds, tests and local commits included. It also asks before it sends messages, writes to your connected apps, spends money, installs packages or pushes code. It can never sign anything.",
          "Any change that gives Hermes more freedom asks you to sign again.",
        ],
        asksFolder: true,
        folderLabel: "Your projects folder",
      };
  }
}

/** The profile to prepare: core's offered terms, with the member's folder for goose and Hermes. */
export function termsToSign(view: RuntimeProfileView, folder: string): ProfileTerms {
  const t = view.offered;
  if (t.folders.kind !== "granted") return t;
  return { ...t, folders: { kind: "granted", roots: [folder.trim()] } };
}

/** A folder core can check: an absolute path with no `..` part. The grant check is core's. */
export function folderLooksUsable(folder: string): boolean {
  const f = folder.trim();
  if (!f) return false;
  const absolute = f.startsWith("/") || /^[A-Za-z]:[\\/]/.test(f);
  return absolute && !f.split(/[\\/]/).includes("..");
}

function isConfirmation(c: unknown): c is ProfileConfirmation {
  const o = c as Record<string, unknown> | null;
  return (
    !!o &&
    typeof o === "object" &&
    typeof o.id === "string" &&
    typeof o.runtimeId === "string" &&
    Array.isArray(o.changes) &&
    o.changes.every((x) => typeof x === "string")
  );
}

const reason = (e: unknown) => (e instanceof Error && e.message ? e.message : String(e));

export interface RuntimeProfileSignoffProps {
  runtimeId: string;
  onDone: (outcome: SignoffOutcome) => void;
}

export function RuntimeProfileSignoff({ runtimeId, onDone }: RuntimeProfileSignoffProps) {
  const uid = useId();
  const [view, setView] = useState<RuntimeProfileView | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [folder, setFolder] = useState("");
  const [pending, setPending] = useState<ProfileConfirmation | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const readFrom = useRef(0);
  const summary = useRef<HTMLParagraphElement | null>(null);
  useEffect(() => {
    let alive = true;
    bridge.hic.runtimeProfileGet(runtimeId).then(
      (v) => alive && setView(v),
      (e) => alive && setLoadError(reason(e)),
    );
    return () => {
      alive = false;
    };
  }, [runtimeId]);
  useEffect(() => {
    if (!pending) return;
    readFrom.current = Date.now() + SIGNOFF_GUARD_MS;
    summary.current?.focus();
  }, [pending]);

  const askEachTime = async () => {
    const id = pending?.id;
    setPending(null);
    if (id) await bridge.hic.runtimeProfileDiscard(id).catch(() => undefined);
    onDone("ask_each_time");
  };
  const run = async (f: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await f();
    } catch (e) {
      setError(`Core did not sign this profile: ${reason(e)}`);
    } finally {
      setBusy(false);
    }
  };
  const review = () =>
    run(async () => {
      if (!view) return;
      const c = await bridge.hic.runtimeProfilePrepare(termsToSign(view, folder));
      if (!isConfirmation(c)) throw new Error("its reply could not be read");
      setPending(c);
    });
  const sign = () =>
    run(async () => {
      if (!pending || Date.now() < readFrom.current) return;
      const v = await bridge.hic.runtimeProfileConfirm(pending.id);
      if (!v || typeof v.version !== "number" || typeof v.termsHash !== "string") throw new Error("its reply could not be read");
      setPending(null);
      onDone("signed");
    });

  const offersAuto = view?.offersAuto === true;
  const copy = signoffCopy(runtimeId, offersAuto);
  const folderNeeded = offersAuto && view?.offered.folders.kind === "granted";
  const canReview = offersAuto && view?.state === "none" && (!folderNeeded || folderLooksUsable(folder));
  const unreadable = loadError ?? (view?.state === "unreadable" ? (view.reason ?? "the saved profile could not be read") : null);

  return (
    <div data-testid="runtime-profile-signoff" data-runtime={runtimeId} style={{ display: "flex", flexDirection: "column", gap: 12, maxWidth: 520 }}>
      <h2 id={`${uid}-title`} style={{ margin: 0, fontSize: 16 }}>
        {copy.title}
      </h2>
      {view === null && !loadError ? (
        <p style={{ margin: 0, fontSize: 12.5 }}>Reading the saved profile from Core.</p>
      ) : unreadable ? (
        <p role="alert" style={{ margin: 0, fontSize: 12.5 }}>
          Core could not read the saved profile ({unreadable}), so {runtimeId} asks you before each action.
        </p>
      ) : pending ? (
        <>
          <p ref={summary} tabIndex={-1} style={{ margin: 0, fontSize: 13 }}>
            Version {pending.version}. What this profile does:
          </p>
          <ul data-testid="runtime-profile-changes" style={{ margin: 0, paddingLeft: 18, fontSize: 12.5 }}>
            {pending.changes.map((c, i) => (
              <li key={i}>{c}</li>
            ))}
          </ul>
        </>
      ) : (
        <>
          {copy.paragraphs.map((p, i) => (
            <p key={i} style={{ margin: 0, fontSize: 12.5 }}>
              {p}
            </p>
          ))}
          {folderNeeded && (
            <label htmlFor={`${uid}-folder`} style={{ display: "flex", flexDirection: "column", gap: 4, fontSize: 12.5 }}>
              {copy.folderLabel}
              <input
                id={`${uid}-folder`}
                data-testid="runtime-profile-folder"
                value={folder}
                onChange={(e) => setFolder(e.target.value)}
                placeholder="/Users/you/Work/report"
                spellCheck={false}
              />
              <span style={{ color: "var(--tx-2)" }}>It must be a folder you gave the agent write access to.</span>
            </label>
          )}
        </>
      )}
      {error && (
        <p role="alert" style={{ margin: 0, fontSize: 12, color: "var(--warn)" }}>
          {error}
        </p>
      )}
      <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
        <button key="ask" className="btn btn-ghost btn-sm" disabled={busy} onClick={() => void askEachTime()}>
          {canReview || pending ? "Ask me each time instead" : "Continue"}
        </button>
        {pending ? (
          <button key="sign" className="btn btn-primary btn-sm" disabled={busy} onClick={() => void sign()}>
            Sign and start
          </button>
        ) : (
          canReview && (
            <button key="review" className="btn btn-primary btn-sm" disabled={busy} onClick={() => void review()}>
              Review and sign
            </button>
          )
        )}
      </div>
    </div>
  );
}

/** Shows the first-use sign-off a starting session waits for (src/agent/hicRuntimeProfileGate.ts).
 *  Mounted with the chat's HIC control, so it exists wherever an agent session can start. 0.6.4: the
 *  control sits in the chat's "⋯" menu, which is hidden while closed, so the dialog renders into
 *  document.body: a hidden ancestor never hides it. */
export function RuntimeProfileSignoffHost() {
  useEffect(() => registerSignoffHost(), []);
  const req = useSyncExternalStore(subscribeSignoff, currentSignoff, currentSignoff);
  if (!req) return null;
  if (typeof document === "undefined") return null;
  return createPortal(
    <div
      role="dialog"
      aria-modal="true"
      aria-label="Agent permission profile"
      data-testid="runtime-profile-signoff-dialog"
      style={{ position: "fixed", inset: 0, zIndex: 1000, display: "flex", alignItems: "center", justifyContent: "center", background: "rgba(0,0,0,0.4)" }}
    >
      <div style={{ background: "var(--bg-1, #fff)", border: "1px solid var(--line-1)", borderRadius: 10, padding: 18 }}>
        <RuntimeProfileSignoff key={req.runtimeId} runtimeId={req.runtimeId} onDone={(o) => finishSignoff(req.runtimeId, o)} />
      </div>
    </div>,
    document.body,
  );
}
