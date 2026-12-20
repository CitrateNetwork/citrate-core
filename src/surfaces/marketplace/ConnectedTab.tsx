// created: 2026-11-30 | branch: feat/v60-l6-wp11b-connected-tab
// author: Larry Klosowski (L6 lane, L6-WP11b)
// status: active
//
// L6-WP11b (part 1): Marketplace › Connected. Data source (Rule 7): core's `connectors_list` (the
// custody vault's connection slots, scope and time only; the saved MCP servers whose sign-in names
// their URL; the compiled provider registry and brand rows; L1's MCP gateway report, absent in this
// build). Each row shows whether it is connected, its trust badge, whether the agent can use it,
// and why it cannot connect when it cannot. A connected native row disconnects through
// `connection_disconnect` (revoked at the provider where the provider supports it) after the member
// confirms; a connected remote MCP row through `connector_revoke` (part 2a). Check runs
// `connector_health` (part 2b: an unauthenticated MCP probe, no token sent) on a remote MCP row. A
// remote row whose sign-in expired and could not be renewed says "Sign in again" (part 2c,
// `authRequired`: the token source's own notice for that record); it has no approve control, and L3's
// inbox item for `l6:connector-auth-required` deep-links here.
// L6-WP20b: a row that can connect has a real Sign in (`connector_sign_in`: the system browser,
// then the sealed result); the row shows the state core decided (`state`, `stateReason`) and is
// read again on `l6:connectors-changed`.
// L6-WP20c: a row says "Connected" only when the agent can use it (a sealed sign-in the bearer seam
// would answer for, carried by the gateway or by Hermes's chat tools: core `agentTools.live`). A
// sealed sign-in the agent cannot use yet says "Signed in", and the agent column says what is
// missing. Settings › Connections shows this same list (src/surfaces/Connections.tsx).
// L0-WP09p: a signed-in remote row whose saved server the agent cannot use yet offers that
// server's review and turn-on in the row (./ConnectorReview.tsx), so the row can end at "Connected".
import { useEffect, useState } from "react";
import { bridge } from "../../bridge";
import { isUnavailable } from "../../bridge/types";
import type { ConnectorHealth, ConnectorView } from "../../bridge/lanes/l6";
import { badgeText } from "./trustBadge";
import { ConnectorReview, reviewable } from "./ConnectorReview";
import type { McpIo } from "../mcpServers";

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));
const muted = { fontSize: 12, color: "var(--tx-2)", lineHeight: 1.5 } as const;

/** L6-WP20c: whether the agent can use this row: a sign-in is sealed, and core says something
 *  carries it to the agent (`agentTools.live`, decided in core `connectors::agent_column`). */
export function usable(v: ConnectorView): boolean {
  return v.connected && v.agentTools.live;
}

/** The word a row leads with. "Connected" is said only when the agent can use it; a sealed sign-in
 *  the agent cannot use yet is "Signed in", and the agent column says what is missing. */
export function headline(v: ConnectorView): string {
  if (usable(v)) return "Connected";
  return v.connected ? "Signed in" : "Not connected";
}

/** The agent column of a row, from what core carries on it (and, when live, through what). */
export function agentText(v: ConnectorView): string {
  if (v.agentTools.live) {
    const tools = `Available to your agent · ${v.agentTools.count} ${v.agentTools.count === 1 ? "tool" : "tools"}`;
    return v.agentTools.reason ? `${tools}. ${v.agentTools.reason}` : tools;
  }
  return v.agentTools.reason ? `Not yet available to your agent. ${v.agentTools.reason}` : "Not yet available to your agent.";
}

/** What a row says about a sign-in that is open, failed or was removed in this run of the app. */
export function stateText(v: ConnectorView): string | null {
  if (v.state === "connecting") return "Signing in: finish in your browser, then come back here.";
  if (v.state === "error") return `Sign-in did not finish: ${v.stateReason ?? "no reason was given"}`;
  if (v.state === "revoked") return "Disconnected: the sign-in was removed from this computer.";
  return null;
}

function when(secs: number): string {
  return new Date(secs * 1000).toLocaleDateString();
}

function at(secs: number): string {
  return new Date(secs * 1000).toLocaleString();
}

/** The health line of a row after a check. */
export function healthText(h: ConnectorHealth): string {
  const parts = [h.ok ? "Answering" : `Not answering: ${h.error ?? "no answer"}`];
  if (h.ok && h.latencyMs !== null) parts.push(`${h.latencyMs} ms`);
  parts.push(`checked ${at(h.checkedAt)}`);
  if (h.tokenExpiresAt) parts.push(`access valid until ${at(h.tokenExpiresAt)}`);
  return parts.join(" · ");
}

export function ConnectorRow({
  v,
  busy,
  error,
  onDisconnect,
  onSignIn,
  onChanged,
  io,
}: {
  v: ConnectorView;
  busy: boolean;
  error: string | null;
  onDisconnect: () => void;
  /** Absent: the row offers no sign-in (a surface that only lists). */
  onSignIn?: () => void;
  /** Absent: the row offers no review of its saved server. Called after the server changed. */
  onChanged?: () => void;
  /** The MCP server commands (tests script it; the app uses the desktop invoke). */
  io?: () => Promise<McpIo>;
}) {
  const [confirming, setConfirming] = useState(false);
  const [health, setHealth] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);
  // Only a remote MCP row is checked (with the server itself); a native row is not checked with
  // its provider from here, so it offers no Check.
  const checkable = v.kind === "remote_mcp";
  const check = async () => {
    setChecking(true);
    try {
      setHealth(healthText(await bridge.mcpCatalog.connectorHealth(v.id)));
    } catch (e) {
      setHealth(`Not answering: ${message(e)}`);
    } finally {
      setChecking(false);
    }
  };
  const note = stateText(v);
  // A row that cannot start says why instead (notConfiguredReason); one that is mid sign-in waits.
  const canSignIn = !!onSignIn && v.configured && v.state !== "connecting" && (!v.connected || v.authRequired);
  return (
    <li className="surface" data-connector={v.id} style={{ padding: "12px 16px", display: "flex", flexDirection: "column", gap: 6, listStyle: "none" }}>
      <span style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
        <span style={{ fontSize: 14, fontWeight: 500 }}>{v.name}</span>
        <span className="mono" data-trust={v.trust} style={{ fontSize: 10.5, border: "1px solid var(--line-1)", borderRadius: 999, padding: "2px 8px", color: "var(--tx-2)" }}>
          {badgeText(v.trust)}
        </span>
        <span className="mono" data-connected={String(v.connected)} data-usable={String(usable(v))} style={{ fontSize: 10.5, color: usable(v) ? "var(--ok)" : "var(--tx-3)" }}>
          {headline(v)}
          {v.connected && v.connectedAt ? ` · since ${when(v.connectedAt)}` : ""}
        </span>
      </span>
      {v.connected && v.scope && <span className="mono" style={{ fontSize: 10.5, color: "var(--tx-3)" }}>Access: {v.scope}</span>}
      <span data-agent-live={String(v.agentTools.live)} style={{ ...muted, color: v.agentTools.live ? "var(--ok)" : "var(--tx-3)" }}>
        {agentText(v)}
      </span>
      {!v.configured && v.notConfiguredReason && <span style={muted}>Cannot connect in this version: {v.notConfiguredReason}</span>}
      {v.connected && v.authRequired && (
        <span data-testid="connector-auth-required" style={{ ...muted, color: "var(--warn)" }}>
          Sign in again: this sign-in expired and could not be renewed, so the agent cannot use it.
        </span>
      )}
      {note && (
        <span data-testid="connector-state" data-state={v.state} style={{ ...muted, color: v.state === "error" ? "var(--warn)" : "var(--tx-2)" }}>
          {note}
        </span>
      )}
      {canSignIn && (
        <span style={{ display: "flex", gap: 8 }}>
          <button type="button" className="btn btn-ghost" data-testid="connector-sign-in" disabled={busy} onClick={onSignIn}>
            {v.connected ? "Sign in again" : "Sign in"}
          </button>
        </span>
      )}
      {onChanged && reviewable(v) && <ConnectorReview v={v} io={io} onChanged={onChanged} />}
      {error && (
        <span role="alert" style={{ ...muted, color: "var(--warn)" }}>
          {error}
        </span>
      )}
      {health && (
        <span className="mono" data-testid="connector-health" style={{ fontSize: 10.5, color: "var(--tx-3)" }}>
          {health}
        </span>
      )}
      {v.connected && !confirming && (
        <span style={{ display: "flex", gap: 8 }}>
          {checkable && (
            <button type="button" className="btn btn-ghost" data-testid="connector-check" disabled={busy || checking} onClick={() => void check()}>
              Check
            </button>
          )}
          <button type="button" className="btn btn-ghost" data-testid="connector-disconnect" disabled={busy} onClick={() => setConfirming(true)}>
            Disconnect
          </button>
        </span>
      )}
      {v.connected && confirming && (
        <span role="group" aria-label={`Disconnect ${v.name}`} style={{ display: "flex", flexDirection: "column", gap: 6 }}>
          <span style={muted}>
            This removes the sign-in from this computer and revokes it at {v.name} where {v.name} supports that. Your agent loses this connection.
          </span>
          <span style={{ display: "flex", gap: 8 }}>
            <button
              type="button"
              className="btn"
              data-testid="connector-disconnect-confirm"
              disabled={busy}
              onClick={() => {
                setConfirming(false);
                onDisconnect();
              }}
            >
              Disconnect
            </button>
            <button type="button" className="btn btn-ghost" onClick={() => setConfirming(false)}>
              Keep it
            </button>
          </span>
        </span>
      )}
    </li>
  );
}

export function ConnectedTab({ io }: { io?: () => Promise<McpIo> } = {}) {
  const [rows, setRows] = useState<ConnectorView[] | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [errors, setErrors] = useState<Record<string, string>>({});

  const load = async () => {
    try {
      setRows(await bridge.mcpCatalog.connectorsList());
      setLoadError(null);
    } catch (e) {
      setLoadError(isUnavailable(e) ? "Connections are read by the desktop app, from its vault and saved servers." : message(e));
    }
  };
  useEffect(() => {
    void load();
    // A sign-in ends in the browser: core says when a row changed, and the list is read again.
    let off: (() => void) | null = null;
    let gone = false;
    bridge.mcpCatalog
      .onConnectorsChanged(() => void load())
      .then((un) => {
        if (gone) un();
        else off = un;
      })
      .catch(() => {
        /* the web preview has no events */
      });
    return () => {
      gone = true;
      off?.();
    };
  }, []);

  const signIn = async (v: ConnectorView) => {
    setBusy(v.id);
    setErrors((cur) => ({ ...cur, [v.id]: "" }));
    try {
      await bridge.mcpCatalog.connectorSignIn(v.id);
    } catch {
      // The reason is on the row core returns next (`state: "error"`, `stateReason`).
    } finally {
      await load();
      setBusy(null);
    }
  };

  const disconnect = async (v: ConnectorView) => {
    setBusy(v.id);
    setErrors((cur) => ({ ...cur, [v.id]: "" }));
    try {
      if (v.id.startsWith("native:")) await bridge.connections.disconnect(v.id.slice("native:".length));
      else await bridge.mcpCatalog.connectorRevoke(v.id);
    } catch (e) {
      setErrors((cur) => ({ ...cur, [v.id]: message(e) }));
    } finally {
      await load();
      setBusy(null);
    }
  };

  if (loadError) {
    return (
      <div className="surface" role="status" style={{ padding: "12px 16px" }}>
        <span style={{ fontSize: 13 }}>{loadError}</span>
      </div>
    );
  }
  if (!rows) return <span role="status" style={muted}>Reading your connections…</span>;
  if (rows.length === 0) return <span role="status" style={muted}>No connections yet.</span>;
  return (
    <ul aria-label="Connected" style={{ margin: 0, padding: 0, display: "flex", flexDirection: "column", gap: 8 }}>
      {rows.map((v) => (
        <ConnectorRow key={v.id} v={v} busy={busy === v.id} error={errors[v.id] || null} onDisconnect={() => void disconnect(v)} onSignIn={() => void signIn(v)} onChanged={() => void load()} io={io} />
      ))}
    </ul>
  );
}
