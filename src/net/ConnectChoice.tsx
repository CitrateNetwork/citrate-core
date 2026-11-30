// L7-WP08 part b (AR-E9.1, E9.2 shown greyed, E9.3; F-21): "Connect my machines" starts with the
// link choice (the saved or detected link preselected), then shows one next step at a time until
// pairing.
//
// Data source (Rule 7): core `net_status` (Tailscale LocalAPI or CLI state, WARP and private
// addresses, the mesh link security) and `net_choose_link` (the saved choice, `net/link.json`).
// Choosing runs no Tailscale or WARP command; "Check again" only re-reads core. The pairing itself
// is the existing Add a machine sheet (`onPair`). The copy claims post-quantum only when core
// reports the hybrid session on the link (`pq-hybrid-e2e`).
import { useEffect, useState, type CSSProperties } from "react";
import type { LinkKind, LinkSecurity, NetDomain, NetStatus } from "../bridge/lanes/l7";

/** Owner acceptance of the Citrate-managed network (L7-WP19). Mirrors core's
 *  `net::link_choice::MANAGED_TAILNET_ACCEPTED`; a test keeps the two equal. */
export const MANAGED_TAILNET_ACCEPTED = false;
export const MANAGED_NOT_AVAILABLE = "Not available. It needs an owner review of what Citrate would hold.";
/** The only place the install step sends the member: Tailscale's own download page. */
export const TAILSCALE_DOWNLOAD = "https://tailscale.com/download";

type Choosable = Exclude<LinkKind, "none">;

const OPTIONS: { kind: Choosable; label: string; detail: string }[] = [
  { kind: "tailnet-own", label: "Use your own Tailscale (recommended)", detail: "Your machines reach each other over your tailnet, from any network." },
  { kind: "warp", label: "Cloudflare WARP", detail: "For machines enrolled in the same Cloudflare Zero Trust organization." },
  { kind: "lan", label: "Same local network", detail: "For machines on the same home or office network." },
  { kind: "tailnet-managed", label: "Citrate-managed network (not available yet)", detail: MANAGED_NOT_AVAILABLE },
];

/** One step: what to do now, and its one action. */
type Step =
  | { kind: "install-tailscale" }
  | { kind: "sign-in" }
  | { kind: "turn-on-warp" }
  | { kind: "join-network" }
  | { kind: "pair" };

/** The next step for a chosen link, from core's reading. */
export function nextStep(choice: Choosable, s: NetStatus): Step {
  switch (choice) {
    case "tailnet-own":
    case "tailnet-managed":
      if (s.tailscale.state === "notInstalled") return { kind: "install-tailscale" };
      if (s.tailscale.state !== "running") return { kind: "sign-in" };
      return { kind: "pair" };
    case "warp":
      return s.warp.present ? { kind: "pair" } : { kind: "turn-on-warp" };
    case "lan":
      return s.privateAddrs.length > 0 ? { kind: "pair" } : { kind: "join-network" };
  }
}

/** What the link's protection is, in words that claim no more than core reports. A classical link
 *  says the owner's exact denial (the one phrase the L0-WP12 copy lint allows, #1363). While PQ
 *  claims are held (release/flags.json PQC_CLAIMS_ALLOWED = false) the hybrid session under-claims
 *  as plain end-to-end encryption, the same words as `LinkSecurityBadge`. */
export function securityLine(sec: LinkSecurity): string | null {
  switch (sec) {
    case "pq-hybrid-e2e":
      return "Encrypted end to end.";
    case "classical-e2e":
      return "Encrypted, not post-quantum.";
    case "terminated-at-provider":
      return "Encrypted to Cloudflare's edge; Cloudflare can read it there.";
    case "none":
      return null;
  }
}

const note: CSSProperties = { fontSize: 12, color: "var(--tx-3)", lineHeight: 1.55, margin: 0 };
const col: CSSProperties = { display: "flex", flexDirection: "column", gap: 10 };
const msg = (e: unknown) => (e instanceof Error ? e.message : String(e ?? ""));

export interface ConnectChoiceProps {
  net: Pick<NetDomain, "status" | "chooseLink">;
  /** Open the Add a machine sheet (the pairing link and QR). */
  onPair: () => void;
}

export function ConnectChoice({ net, onPair }: ConnectChoiceProps) {
  const [status, setStatus] = useState<NetStatus | null>(null);
  const [err, setErr] = useState<string | null>(null);
  // The choice comes first every time (the link up now, or the saved one, is preselected).
  const [picking, setPicking] = useState(true);
  const [pick, setPick] = useState<Choosable>("tailnet-own");
  const [busy, setBusy] = useState(false);

  const read = async () => {
    setBusy(true);
    try {
      const s = await net.status();
      setStatus(s);
      setErr(null);
      return s;
    } catch (e) {
      setErr(msg(e));
      return null;
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    let live = true;
    void (async () => {
      try {
        const s = await net.status();
        if (!live) return;
        setStatus(s);
        if (s.link !== "none" && (s.link !== "tailnet-managed" || MANAGED_TAILNET_ACCEPTED)) setPick(s.link);
      } catch (e) {
        if (live) setErr(msg(e));
      }
    })();
    return () => {
      live = false;
    };
  }, [net]);

  const choose = async () => {
    setBusy(true);
    try {
      const s = await net.chooseLink(pick);
      setStatus(s);
      setPicking(false);
      setErr(null);
    } catch (e) {
      setErr(msg(e));
    } finally {
      setBusy(false);
    }
  };

  if (err && !status) return <div role="alert" style={{ ...note, color: "var(--danger)" }}>Couldn't read this machine's network: {err}</div>;
  if (!status) return <p role="status" style={note}>Reading this machine's network…</p>;

  if (picking || status.link === "none") {
    return (
      <div style={col}>
        <fieldset style={{ ...col, border: "none", padding: 0, margin: 0 }}>
          <legend style={{ fontWeight: 600, marginBottom: 6 }}>How should your machines reach each other?</legend>
          {OPTIONS.map((o) => {
            const disabled = o.kind === "tailnet-managed" && !MANAGED_TAILNET_ACCEPTED;
            return (
              <label key={o.kind} style={{ display: "flex", gap: 8, alignItems: "flex-start", opacity: disabled ? 0.6 : 1 }}>
                <input type="radio" name="link-choice" value={o.kind} checked={pick === o.kind} disabled={disabled} onChange={() => setPick(o.kind)} />
                <span>
                  {o.label}
                  <span style={{ ...note, display: "block" }}>{o.detail}</span>
                </span>
              </label>
            );
          })}
        </fieldset>
        {err && <div role="alert" style={{ ...note, color: "var(--danger)" }}>{err}</div>}
        <div>
          <button type="button" data-next-action disabled={busy} onClick={() => void choose()}>
            Continue
          </button>
        </div>
      </div>
    );
  }

  const chosen = status.link as Choosable;
  const step = nextStep(chosen, status);
  const sec = step.kind === "pair" ? securityLine(status.meshLinkSecurity) : null;
  const again = (
    <button type="button" data-next-action disabled={busy} onClick={() => void read()}>
      Check again
    </button>
  );
  return (
    <div style={col}>
      <p style={note}>
        Link: {OPTIONS.find((o) => o.kind === chosen)?.label}{" "}
        <button type="button" disabled={busy} onClick={() => setPicking(true)}>
          Change
        </button>
      </p>
      {step.kind === "install-tailscale" && (
        <>
          <p style={note}>
            Tailscale is not installed on this machine. Get it from{" "}
            <a href={TAILSCALE_DOWNLOAD} target="_blank" rel="noopener noreferrer">
              tailscale.com/download
            </a>
            , sign in, then check again. Do the same on your other machine.
          </p>
          {again}
        </>
      )}
      {step.kind === "sign-in" && (
        <>
          <p style={note}>Tailscale is installed but not running or not signed in. Open Tailscale and sign in on this machine, then check again.</p>
          {again}
        </>
      )}
      {step.kind === "turn-on-warp" && (
        <>
          <p style={note}>No WARP address was found on this machine. Turn on WARP enrolled in your Cloudflare Zero Trust organization, then check again. Both machines need the same organization, with device-to-device traffic allowed.</p>
          {again}
        </>
      )}
      {step.kind === "join-network" && (
        <>
          <p style={note}>This machine has no local network address. Connect it to the same network as your other machine, then check again.</p>
          {again}
        </>
      )}
      {step.kind === "pair" && (
        <>
          <p style={note}>This machine is ready. Make a pairing link, open it on your other machine, and check that both screens show the same six-digit code.</p>
          {sec && <p style={note}>{sec}</p>}
          <div>
            <button type="button" data-next-action onClick={onPair}>
              Make a pairing link
            </button>
          </div>
        </>
      )}
      {err && <div role="alert" style={{ ...note, color: "var(--danger)" }}>{err}</div>}
    </div>
  );
}
