// L7-WP04d (AR-E9.5): the firewall check on Node > Machines. For each program and port another of
// the member's machines reaches this one on, it shows what the firewall says now and, where
// something is blocked or could not be read, the steps to allow it in the OS.
//
// Data source (Rule 7): core `net_firewall_hints` (L7-WP04): the OS firewall read through fixed
// read-only commands (`socketfilterfw`, `netsh ... show rule`, `ufw status verbose`) and the lane's
// port table. The check runs OS commands, so it runs only when the member presses the button.
// Read-only on both sides: core never changes a firewall, and this view offers no way to. Every
// word about a state comes from ./firewallHints, one fixed phrase per value.
import { useCallback, useState, type CSSProperties } from "react";
import type { FirewallHint, NetDomain } from "../bridge/lanes/l7";
import { isUnavailable } from "../bridge/types";
import { STATE_TEXT, parseHints, portText, summaryLine } from "./firewallHints";

type Load = { kind: "idle" } | { kind: "reading" } | { kind: "ready"; rows: FirewallHint[] } | { kind: "error"; text: string };

const row: CSSProperties = {
  display: "flex",
  flexDirection: "column",
  gap: 4,
  padding: "10px 12px",
  borderBottom: "1px solid var(--line)",
};

export interface FirewallCheckProps {
  net: Pick<NetDomain, "firewallHints">;
}

export function FirewallCheck({ net }: FirewallCheckProps) {
  const [load, setLoad] = useState<Load>({ kind: "idle" });
  const read = useCallback(async () => {
    setLoad({ kind: "reading" });
    try {
      const rows = parseHints(await net.firewallHints());
      setLoad(rows ? { kind: "ready", rows } : { kind: "error", text: "Could not read the firewall. Check again in a moment." });
    } catch (e) {
      setLoad({
        kind: "error",
        text: isUnavailable(e) ? "The firewall is checked in the desktop app." : "Could not read the firewall. Check again in a moment.",
      });
    }
  }, [net]);

  return (
    <section aria-label="Firewall" data-firewall-check="">
      <h3 style={{ margin: "0 0 8px" }}>Firewall</h3>
      <p style={{ margin: "0 0 8px" }}>
        Your other machines reach this one on a few ports. This check reads what this machine's firewall says about each. Citrate Core never changes your firewall.
      </p>
      {load.kind === "idle" && <p role="status">Not checked yet.</p>}
      {load.kind === "reading" && <p role="status">Reading the firewall.</p>}
      {load.kind === "error" && <p role="status">{load.text}</p>}
      {load.kind === "ready" && (
        <>
          <p role="status" data-firewall-summary="">
            {summaryLine(load.rows)}
          </p>
          <ul style={{ listStyle: "none", margin: 0, padding: 0 }}>
            {load.rows.map((h) => (
              <li key={`${h.program}/${h.proto}/${String(h.port)}`} data-firewall-row={`${h.program}/${h.proto}`} style={row}>
                <strong>
                  {h.program}, {portText(h)}
                </strong>
                <span>{h.why}</span>
                <span>
                  Firewall: <span data-firewall-state={h.state}>{STATE_TEXT[h.state]}</span>
                </span>
                {h.state !== "allowed" && h.steps.length > 0 && (
                  <ol style={{ margin: "4px 0 0", paddingLeft: 20 }}>
                    {h.steps.map((s, i) => (
                      <li key={i}>{s}</li>
                    ))}
                  </ol>
                )}
              </li>
            ))}
          </ul>
        </>
      )}
      <button type="button" disabled={load.kind === "reading"} onClick={() => void read()}>
        {load.kind === "idle" ? "Check the firewall" : "Check again"}
      </button>
    </section>
  );
}
