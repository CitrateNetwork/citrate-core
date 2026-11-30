// created: 2026-11-29 | branch: feat/v60-l6-wp11a-marketplace-tabs
// author: Larry Klosowski (L6 lane, L6-WP11a)
// status: active
//
// L6-WP11a: Marketplace › Agents. Each vendor agent's sign-in record from core
// (`agent_signin_list`, L6-WP18): its status, the method it uses, where that credential is kept,
// and every method Core does not offer, with the reason. A record never carries a key or a token,
// and this tab renders only the record's named fields. Start and remove go through
// `agent_signin_start` and `agent_signin_remove`; the vendor login itself runs in the agent (L1).
import { useEffect, useState } from "react";
import { bridge } from "../../bridge";
import { isUnavailable } from "../../bridge/types";
import type { AgentSignInMethod, AgentSignInView } from "../../bridge/lanes/l6";

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));
const muted = { fontSize: 12, color: "var(--tx-2)", lineHeight: 1.5 } as const;

const AGENT_NAME: Record<string, string> = {
  codex: "Codex",
  claude: "Claude Agent",
  gemini: "Gemini CLI",
  goose: "goose",
  grok: "Grok Build",
  muse: "Muse Code",
};
const LOGIN_NAME: Record<string, string> = { openai: "ChatGPT", gemini: "Google" };

const STATUS_TEXT: Record<AgentSignInView["status"], string> = {
  signed_in: "Signed in",
  signed_out: "Not signed in",
  needs_review: "Needs attention",
  unsupported: "Not available in this version",
};

const LOCATION_TEXT: Record<AgentSignInView["credentialLocation"], string> = {
  os_keychain: "Your API key stays in this computer's keychain. The agent reaches the model through the node and never receives the key.",
  app_data_vendor_file: "The vendor's sign-in is kept in this agent's own folder in Core's app data.",
  none: "No sign-in is saved for this agent.",
};

export function methodLabel(m: AgentSignInMethod, vendor: string): string {
  if (m === "vendor_login") return `Sign in with ${LOGIN_NAME[vendor] ?? "the vendor"}`;
  if (m === "node_proxy_key") return "Use your API key through the node";
  return "Sign in with the vendor's account";
}

export function AgentRow({
  v,
  busy,
  error,
  onStart,
  onRemove,
}: {
  v: AgentSignInView;
  busy: boolean;
  error: string | null;
  onStart: (m: AgentSignInMethod) => void;
  onRemove: () => void;
}) {
  const [confirming, setConfirming] = useState(false);
  const name = AGENT_NAME[v.agentId] ?? v.agentId;
  const usable = v.status !== "unsupported";
  return (
    <li className="surface" data-agent={v.agentId} style={{ padding: "12px 16px", display: "flex", flexDirection: "column", gap: 6, listStyle: "none" }}>
      <span style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
        <span style={{ fontSize: 14, fontWeight: 500 }}>{name}</span>
        <span className="mono" data-status={v.status} style={{ fontSize: 10.5, color: "var(--tx-3)" }}>
          {STATUS_TEXT[v.status]}
          {v.active ? ` · ${methodLabel(v.active, v.vendor)}` : ""}
        </span>
      </span>
      <span style={muted}>{LOCATION_TEXT[v.credentialLocation]}</span>
      {v.note && <span style={muted}>{v.note}</span>}
      {v.unsupported.length > 0 && (
        <ul style={{ margin: 0, paddingLeft: 18 }} aria-label={`Not offered for ${name}`}>
          {v.unsupported.map((u) => (
            <li key={u.method} style={{ ...muted, color: "var(--tx-3)" }}>
              {methodLabel(u.method, v.vendor)}: {u.reason}
            </li>
          ))}
        </ul>
      )}
      {error && (
        <span role="alert" style={{ ...muted, color: "var(--warn)" }}>
          {error}
        </span>
      )}
      {usable && (
        <span style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
          {v.methods
            .filter((m) => m !== v.active)
            .map((m) => (
              <button key={m} type="button" className="btn" data-method={m} disabled={busy} onClick={() => onStart(m)}>
                {methodLabel(m, v.vendor)}
              </button>
            ))}
          {v.active && !confirming && (
            <button type="button" className="btn btn-ghost" data-testid="agent-remove" disabled={busy} onClick={() => setConfirming(true)}>
              Remove sign-in
            </button>
          )}
        </span>
      )}
      {usable && v.active && confirming && (
        <span role="group" aria-label={`Remove ${name} sign-in`} style={{ display: "flex", flexDirection: "column", gap: 6 }}>
          <span style={muted}>
            This signs {name} out and empties its own folder in Core's app data, its settings and sessions too. Your keys in Settings › Models are not touched.
          </span>
          <span style={{ display: "flex", gap: 8 }}>
            <button
              type="button"
              className="btn"
              data-testid="agent-remove-confirm"
              disabled={busy}
              onClick={() => {
                setConfirming(false);
                onRemove();
              }}
            >
              Remove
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

export function AgentsTab() {
  const [rows, setRows] = useState<AgentSignInView[] | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [errors, setErrors] = useState<Record<string, string>>({});

  useEffect(() => {
    let live = true;
    bridge.mcpCatalog
      .agentSigninList()
      .then((v) => live && setRows(v))
      .catch((e: unknown) => {
        if (live) setLoadError(isUnavailable(e) ? "Agent sign-in is managed by the desktop app, beside the agents it runs." : message(e));
      });
    return () => {
      live = false;
    };
  }, []);

  const act = async (id: string, call: () => Promise<AgentSignInView>) => {
    setBusy(id);
    setErrors((cur) => ({ ...cur, [id]: "" }));
    try {
      const next = await call();
      setRows((cur) => (cur ?? []).map((r) => (r.agentId === next.agentId ? next : r)));
    } catch (e) {
      setErrors((cur) => ({ ...cur, [id]: message(e) }));
    } finally {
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
  if (!rows) return <span role="status" style={muted}>Reading agent sign-ins…</span>;
  return (
    <ul aria-label="Agents" style={{ margin: 0, padding: 0, display: "flex", flexDirection: "column", gap: 8 }}>
      {rows.map((v) => (
        <AgentRow
          key={v.agentId}
          v={v}
          busy={busy === v.agentId}
          error={errors[v.agentId] || null}
          onStart={(m) => void act(v.agentId, () => bridge.mcpCatalog.agentSigninStart(v.agentId, m))}
          onRemove={() => void act(v.agentId, () => bridge.mcpCatalog.agentSigninRemove(v.agentId))}
        />
      ))}
    </ul>
  );
}
