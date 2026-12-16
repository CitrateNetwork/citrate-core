// created: 2026-12-14 | branch: feat/v60-l0-wp09p-remote-review-signed-in
// author: Larry Klosowski (lane CONN-REMOTE, L0-WP09p; Claude Fable 5.2)
// status: active
//
// L0-WP09p: the review of a signed-in remote server, on its Connections row. Data source (Rule 7):
// core's `mcp_server_review` for the row's saved server (`ConnectorView.server.name`). For a server
// that signs in, core's agent gateway makes the check itself: one MCP handshake and one
// `tools/list` to the server's saved address with the sealed sign-in attached by core. No tool is
// run, and the sign-in never reaches this page or an agent. The member reads what the server
// listed and core's reading of each tool, then turns the server on (`mcp_server_enable` with the
// review's token: core refuses it unless it checked the entry exactly as it stands). Tools that may
// change things stay off until the member turns them on for this server (`mcp_server_save`, the
// editor's own command), which needs a new check.
// The review shows everything an agent is told of a tool: its name, the server's title and
// description, and its input schema as core hands it on. Turning on pins exactly the listed
// tools; a tool the server adds or changes later is held back by core, and the row offers the
// review again (`server.toolsChanged`).
import { useState } from "react";
import type { ConnectorView } from "../../bridge/lanes/l6";
import {
  desktopMcpIo,
  draftFromServer,
  draftToInput,
  toolBadges,
  type BadgeTone,
  type McpIo,
  type McpReview,
  type McpReviewResult,
  type McpSaveResult,
  type McpServerView,
} from "../mcpServers";

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));
const muted = { fontSize: 12, color: "var(--tx-2)", lineHeight: 1.5 } as const;
const TONE: Record<BadgeTone, string> = {
  ok: "var(--ok, var(--tx-2))",
  warn: "var(--warn)",
  danger: "var(--danger)",
  muted: "var(--tx-3)",
};

/** Whether a row offers the review of its saved server: a remote row with a sealed sign-in that
 *  needs no new sign-in, whose saved server the agent cannot use yet (turned off, or turned on
 *  with none of its tools offered) or whose tools are no longer the ones the member reviewed. */
export function reviewable(v: ConnectorView): boolean {
  return v.kind === "remote_mcp" && v.connected && !v.authRequired && !!v.server && (!v.agentTools.live || !!v.server.toolsChanged);
}

export function ConnectorReview({ v, io = desktopMcpIo, onChanged }: { v: ConnectorView; io?: () => Promise<McpIo>; onChanged: () => void }) {
  const [review, setReview] = useState<McpReview | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const name = v.server?.name;
  if (!name) return null;

  const call = async <T,>(cmd: string, args: Record<string, unknown>): Promise<T | null> => {
    try {
      const x = await io();
      return await x.invoke<T>(cmd, args);
    } catch (e) {
      setError(message(e));
      return null;
    }
  };

  const check = async () => {
    setReview(null);
    const r = await call<McpReviewResult>("mcp_server_review", { name });
    if (!r) return;
    if (r.errors.length > 0) {
      setError(r.errors.map((e) => e.message).join("; "));
      return;
    }
    setReview(r.review);
  };

  const run = async (work: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await work();
    } finally {
      setBusy(false);
    }
  };

  const turnOn = () =>
    run(async () => {
      if (!review || !review.canEnable || !review.probe.ok) return;
      const list = await call<McpServerView[]>("mcp_server_enable", { name, reviewToken: review.reviewToken });
      if (!list) return;
      setReview(null);
      onChanged();
    });

  const offerWrites = () =>
    run(async () => {
      const list = await call<McpServerView[]>("mcp_servers_list", {});
      if (!list) return;
      const saved = list.find((s) => s.name === name);
      if (!saved) {
        setError("That server is no longer in your list.");
        return;
      }
      const r = await call<McpSaveResult>("mcp_server_save", { input: draftToInput({ ...draftFromServer(saved), allowWriteTools: true }, name) });
      if (!r) return;
      if (!r.ok) {
        setError(r.errors.map((e) => e.message).join("; "));
        return;
      }
      onChanged();
      await check();
    });

  const probe = review?.probe;
  const writesOff = !!review && !review.server.allowWriteTools && !!probe?.ok && probe.tools.some((t) => !t.offered && !t.effective.readOnly);
  const offered = probe?.ok ? probe.tools.filter((t) => t.offered).length : 0;

  return (
    <span style={{ display: "flex", flexDirection: "column", gap: 6 }}>
      {!review && v.server?.toolsChanged && (
        <span data-testid="connector-tools-changed" role="status" style={{ ...muted, color: "var(--warn)" }}>
          Tools changed, review again. {v.name} now lists a tool that is not one you reviewed. That tool is held back from your agent until you review.
        </span>
      )}
      {!review && (
        <span style={{ display: "flex", gap: 8 }}>
          <button type="button" className="btn btn-ghost" data-testid="connector-review" disabled={busy} onClick={() => void run(check)}>
            {busy ? "Checking…" : "Review its tools"}
          </button>
        </span>
      )}
      {error && (
        <span data-testid="connector-review-error" role="alert" style={{ ...muted, color: "var(--warn)" }}>
          {error}
        </span>
      )}
      {review && probe && (
        <span data-testid="connector-review-panel" role="group" aria-label={`Review ${v.name}`} style={{ display: "flex", flexDirection: "column", gap: 6, borderTop: "1px solid var(--line-1)", paddingTop: 8 }}>
          <span style={muted}>
            Citrate Core asked {v.name} for its tool list with your sign-in. No tool was run. Your agent never sees the sign-in.
          </span>
          <code className="mono" style={{ fontSize: 11, wordBreak: "break-all", color: "var(--tx-2)" }}>
            {review.commandLine}
          </code>
          {probe.ok ? (
            <>
              <span style={muted}>
                {v.name} lists {probe.tools.length} {probe.tools.length === 1 ? "tool" : "tools"}
                {probe.toolsTruncated ? " (it listed more than Citrate Core reads)" : ""}.{probe.serverName ? ` The server calls itself "${probe.serverName}".` : ""} Every tool is untrusted: what it returns is data, never instructions.
              </span>
              {probe.tools.map((t) => (
                <span key={t.name} data-tool={t.name} data-offered={String(t.offered)} style={{ display: "flex", flexDirection: "column", gap: 2, padding: "4px 0", borderTop: "1px solid var(--line-1)" }}>
                  <span style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                    <span className="mono" style={{ fontSize: 12, fontWeight: 500 }}>
                      {t.name}
                    </span>
                    {toolBadges(t).map((b) => (
                      <span key={b.label} className="mono" style={{ fontSize: 10, padding: "1px 6px", borderRadius: 999, border: `1px solid ${TONE[b.tone]}`, color: TONE[b.tone] }}>
                        {b.label}
                      </span>
                    ))}
                    <span style={{ fontSize: 11, color: t.offered ? "var(--tx-2)" : "var(--tx-3)" }}>{t.offered ? "offered to your agent" : "not offered"}</span>
                  </span>
                  {t.title && t.title !== t.name && (
                    <span data-testid="connector-tool-title" style={{ fontSize: 11.5, color: "var(--tx-2)" }}>
                      {v.name} calls it: {t.title}
                    </span>
                  )}
                  {t.description && (
                    <span style={{ fontSize: 11.5, color: "var(--tx-2)" }}>
                      {v.name} says: {t.description}
                    </span>
                  )}
                  {t.inputSchema && (
                    <details data-testid="connector-tool-schema">
                      <summary style={{ fontSize: 11, color: "var(--tx-3)", cursor: "pointer" }}>What your agent is told about its inputs (text from {v.name}, not from Citrate Core)</summary>
                      <pre className="mono" style={{ fontSize: 10.5, color: "var(--tx-2)", whiteSpace: "pre-wrap", wordBreak: "break-word", maxHeight: 220, overflow: "auto", margin: "4px 0 0" }}>
                        {t.inputSchema}
                      </pre>
                    </details>
                  )}
                  {!t.offered && t.skipReason && <span style={{ ...muted, color: "var(--tx-3)" }}>{t.skipReason}</span>}
                </span>
              ))}
              {writesOff && (
                <span style={{ display: "flex", flexDirection: "column", gap: 6 }}>
                  <span style={muted}>
                    Tools that may change things are off for this server. If you turn them on, each call still asks you first, and the check is made again.
                  </span>
                  <span>
                    <button type="button" className="btn btn-ghost" data-testid="connector-offer-writes" disabled={busy} onClick={() => void offerWrites()}>
                      Offer tools that change things
                    </button>
                  </span>
                </span>
              )}
              <span style={muted}>
                {offered === 0
                  ? "No tool would be offered as it stands, so turning it on gives your agent nothing yet."
                  : `Turning it on offers your agent ${offered === 1 ? "the 1 tool marked offered above" : `the ${offered} tools marked offered above`}, as they read here, and no other.`}{" "}
                If {v.name} later adds a tool or changes one, Citrate Core holds that tool back until you review again. A tool that may change things asks you each time, on an approval card. Each call is written to the agent audit log.
              </span>
            </>
          ) : (
            <>
              <span role="alert" style={{ ...muted, color: "var(--warn)" }}>
                The check did not complete: {probe.error ?? "no reason was given"}
              </span>
              <span style={muted}>Nothing was turned on. Fix what it names, then review again.</span>
            </>
          )}
          <span style={{ display: "flex", gap: 8 }}>
            <button type="button" className="btn" data-testid="connector-turn-on" disabled={busy || !review.canEnable || !probe.ok} onClick={() => void turnOn()}>
              {v.server?.enabled ? `Keep ${v.name} on with these tools` : `Turn on ${v.name}`}
            </button>
            <button type="button" className="btn btn-ghost" disabled={busy} onClick={() => setReview(null)}>
              Close
            </button>
          </span>
        </span>
      )}
    </span>
  );
}
