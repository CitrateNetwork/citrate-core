// L7-WP08 part e (AR-E9.1, F-21; L7 section 3.1 `net_machines`): "Your machines". This machine
// first, then each paired one: how it stands with the member, where it is on the tailnet, and how
// the link to it is protected.
//
// Data source (Rule 7): core `net_machines` (`fleet.json`, `device-links.json`, the Tailscale
// report matched by `fleet_sync::match_tailnet`, the mesh switch), read-only. "Check again" only
// re-reads core. The protection words come from `LinkSecurityBadge`, one fixed phrase per
// `LinkSecurity` value, so nothing here can say post-quantum unless core reports the hybrid session.
import { useCallback, useEffect, useState, type CSSProperties } from "react";
import type { MachineView, NetDomain } from "../bridge/lanes/l7";
import { isUnavailable } from "../bridge/types";
import { LinkSecurityBadge } from "./LinkSecurityBadge";

/** How a machine stands with the member, in words. */
export const STANDING_TEXT: Record<MachineView["linked"], string> = {
  "linked-under-you": "Linked under you",
  "paired-not-linked": "Paired, not linked under you yet",
  revoked: "Removed: its key was revoked",
};

/** Where Tailscale sees the machine, when core matched it on the member's tailnet. */
export function tailnetLine(m: MachineView): string | null {
  if (!m.tailnetHost) return null;
  if (m.tailnetOnline === true) return `${m.tailnetHost}, online on your tailnet`;
  if (m.tailnetOnline === false) return `${m.tailnetHost}, offline on your tailnet`;
  return m.tailnetHost;
}

type Load = { kind: "loading" } | { kind: "ready"; rows: MachineView[] } | { kind: "error"; text: string };

const row: CSSProperties = {
  display: "flex",
  flexDirection: "column",
  gap: 4,
  padding: "10px 12px",
  borderBottom: "1px solid var(--line)",
};

export interface MachinesViewProps {
  net: Pick<NetDomain, "machines">;
}

export function MachinesView({ net }: MachinesViewProps) {
  const [load, setLoad] = useState<Load>({ kind: "loading" });
  const read = useCallback(async () => {
    try {
      setLoad({ kind: "ready", rows: await net.machines() });
    } catch (e) {
      setLoad({
        kind: "error",
        text: isUnavailable(e)
          ? "Your machines are shown in the desktop app."
          : "Could not read your machines. Check again in a moment.",
      });
    }
  }, [net]);
  useEffect(() => {
    void read();
  }, [read]);

  return (
    <section aria-label="Your machines" data-machines-view="">
      <h3 style={{ margin: "0 0 8px" }}>Your machines</h3>
      {load.kind === "loading" && <p role="status">Reading your machines.</p>}
      {load.kind === "error" && <p role="status">{load.text}</p>}
      {load.kind === "ready" && (
        <ul style={{ listStyle: "none", margin: 0, padding: 0 }}>
          {load.rows.map((m) => {
            const where = tailnetLine(m);
            return (
              <li key={m.id} data-machine={m.id} style={row}>
                <strong>
                  {m.label}
                  {m.thisMachine ? " (this machine)" : ""}
                </strong>
                <span>
                  {m.role}
                  {m.tier ? `, ${m.tier}` : ""}
                  {" · "}
                  {STANDING_TEXT[m.linked]}
                </span>
                {where && <span data-tailnet="">{where}</span>}
                {!m.thisMachine && <LinkSecurityBadge security={m.linkSecurity} />}
              </li>
            );
          })}
        </ul>
      )}
      <button type="button" onClick={() => void read()}>
        Check again
      </button>
    </section>
  );
}
