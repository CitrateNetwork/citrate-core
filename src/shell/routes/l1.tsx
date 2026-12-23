// L1 route and surface declarations (planset v060, lanes/L0_INTEGRATION_SEAMS.md 3.5, L0-WP08).
// L1 owns this file (.agentile/v60-ownership.map); no other lane edits it. A screen is declared
// with registerSurfaces([{ route, lane: "L1", render, tab?, register? }]) from ./registry, which
// refuses a built-in, taken or sub-strip route (registry.test.ts fails any lane but L1 here). render
// runs as a component body, so it may call hooks. A tab with no content yet renders NotAvailableYet
// (Rule 1); never import ../PlaceView here (it loads this file). In dev, a hot reload of this file
// registers its routes again and the registry refuses them as taken: reload the page.
//
// agent/identity (L1-WP20 parts a and b): the member's agent, its name and its harness. The harness
// list is core's (agent_runtimes_list: release/agents.lock.json and the bundled binary), never
// constants here; an agent that does not run in this build is shown with core's reason and cannot
// be picked.
//
// 0.6.2 (inventory row A-02): the surface is reachable. It carries the "Agents" tab in the Agent
// strip (order 35, after Setup), the chat header's identity chip opens it, and each row says what
// core reports in plain words (src/agent/harnessAvailability.ts): ready, built in, not installed,
// not available on Windows yet, or not available in this build, with core's own reason as a
// separate detail line. goose and Codex carry the note that
// they ask before they act.
import { useEffect, useRef, useState } from "react";
import { PicturePicker } from "../../components/OrchardPicture";
import { pictureKey } from "../orchardPreferences";
import { registerSurfaces } from "./registry";
import { bridge } from "../../bridge";
import type { AgentRuntimeInfo } from "../../bridge/lanes/l1";
import { MAX_AGENT_NAME, agentProfile, setAgentHarness, setAgentName } from "../../agent/agentProfile";
import { EXTERNAL_AGENT_SAFETY, HERMES_ID, harnessAvailability, type HarnessState } from "../../agent/harnessAvailability";

const msg = (e: unknown) => (e instanceof Error ? e.message : String(e));

export interface AgentIdentityProps {
  viewer?: string | null;
  /** bridge.acp.runtimesList in the app. */
  list: () => Promise<AgentRuntimeInfo[]>;
  /** Rebuild the chat provider after the harness changes (store.rebuildProvider). */
  rebuild: () => void;
  /** Open a route (store.go); with it the surface offers "Open chat" after a pick. */
  go?: (route: string) => void;
}

/** The status chip's colours per state, from the token pairs (text on its own wash). */
const CHIP: Record<HarnessState, { color: string; background: string }> = {
  ready: { color: "var(--ok)", background: "var(--ok-bg)" },
  builtin: { color: "var(--ok)", background: "var(--ok-bg)" },
  not_installed: { color: "var(--tx-2)", background: "var(--srf-inset)" },
  not_on_windows: { color: "var(--warn)", background: "var(--warn-bg)" },
  unavailable: { color: "var(--tx-2)", background: "var(--srf-inset)" },
};

export function AgentIdentity({ list, rebuild, go, viewer }: AgentIdentityProps) {
  const [rows, setRows] = useState<AgentRuntimeInfo[] | null>(null);
  const [listError, setListError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [name, setName] = useState(agentProfile().name);
  const [harness, setHarness] = useState(agentProfile().harness);

  // Read once per mount: the shell re-renders a surface with a new `list` closure each time.
  const listOnce = useRef(list);
  useEffect(() => {
    let live = true;
    listOnce.current().then(
      (r) => live && setRows(r),
      (e) => live && setListError(msg(e)),
    );
    return () => {
      live = false;
    };
  }, []);

  const saveName = () => {
    const why = setAgentName(name);
    setName(agentProfile().name);
    setNote(why ?? `Your agent is now called ${agentProfile().name}.`);
  };

  const pick = (id: string) => {
    if (!rows) return;
    const why = setAgentHarness(id, rows);
    if (why) {
      setNote(why);
      return;
    }
    setHarness(agentProfile().harness);
    setNote(`New conversations run on ${rows.find((r) => r.id === id)?.label ?? id}.`);
    rebuild();
  };

  const external = rows?.some((r) => r.id !== HERMES_ID) ?? false;
  return (
    <section data-testid="agent-identity" aria-labelledby="agent-identity-title" style={{ maxWidth: 640, padding: "16px 26px", color: "var(--tx-1)" }}>
      <h2 id="agent-identity-title" style={{ margin: "0 0 12px" }}>Your agent</h2>
      <div style={{ display: "flex", alignItems: "end", gap: 8, marginBottom: 20, flexWrap: "wrap" }}>
        <label style={{ display: "flex", flexDirection: "column", gap: 4, fontSize: 12, color: "var(--tx-2)" }}>
          Name
          <input
            className="input"
            data-testid="agent-name"
            value={name}
            maxLength={MAX_AGENT_NAME}
            onChange={(e) => setName(e.target.value)}
          />
        </label>
        <button type="button" className="btn btn-ghost btn-sm" onClick={saveName}>
          Save name
        </button>
      </div>
      <PicturePicker scope={pictureKey(viewer, ["agent", harness])} label="Local picture for this agent" />
      <fieldset style={{ border: "none", padding: 0, margin: 0 }} aria-describedby="agent-harness-help">
        <legend style={{ padding: 0, fontFamily: "var(--font-display)", fontSize: 16, marginBottom: 4 }}>Which agent answers a new chat</legend>
        <p id="agent-harness-help" style={{ margin: "0 0 12px", fontSize: 13, color: "var(--tx-2)" }}>
          Every agent here runs on this computer, through this node. Each conversation runs in its own session.
        </p>
        {listError ? <p role="alert">The list of agents could not be read: {listError}</p> : null}
        {!rows && !listError ? <p>Reading the agents this build can run…</p> : null}
        {rows ? (
          <ul data-testid="harness-list" style={{ listStyle: "none", padding: 0, margin: 0, display: "flex", flexDirection: "column", gap: 8 }}>
            {rows.map((r) => {
              const a = harnessAvailability(r);
              const detailId = `agent-harness-${r.id}-detail`;
              const whyId = `agent-harness-${r.id}-why`;
              return (
                <li key={r.id} data-harness={r.id} data-availability={a.state} className="surface" style={{ padding: "10px 12px", opacity: r.runnable ? 1 : 0.85 }}>
                  <label style={{ display: "flex", alignItems: "center", gap: 8, cursor: r.runnable ? "pointer" : "default" }}>
                    <input
                      type="radio"
                      name="agent-harness"
                      value={r.id}
                      disabled={!r.runnable}
                      checked={harness === r.id}
                      aria-describedby={a.why ? `${detailId} ${whyId}` : detailId}
                      onChange={() => pick(r.id)}
                    />
                    <span style={{ fontWeight: 600 }}>{r.label}</span>
                    <small style={{ color: "var(--tx-3)" }}>
                      ({r.version.slice(0, 12)}, {r.license})
                    </small>
                    <span style={{ flex: 1 }}></span>
                    <span data-testid={`harness-status-${r.id}`} style={{ fontSize: 11.5, padding: "2px 8px", borderRadius: 999, whiteSpace: "nowrap", ...CHIP[a.state] }}>
                      {a.status}
                    </span>
                  </label>
                  <div id={detailId} style={{ fontSize: 12, color: "var(--tx-2)", margin: "4px 0 0 24px" }}>
                    {a.detail}
                  </div>
                  {a.why ? (
                    <div id={whyId} data-testid={`harness-why-${r.id}`} style={{ fontSize: 11.5, color: "var(--tx-3)", margin: "2px 0 0 24px" }}>
                      Details from this build: {a.why}
                    </div>
                  ) : null}
                </li>
              );
            })}
          </ul>
        ) : null}
      </fieldset>
      {external ? (
        <p data-testid="agent-safety-note" style={{ fontSize: 12, color: "var(--tx-2)", margin: "12px 0 0" }}>
          {EXTERNAL_AGENT_SAFETY}
        </p>
      ) : null}
      {note ? (
        <p role="status" style={{ fontSize: 13, margin: "12px 0 0" }}>
          {note}
        </p>
      ) : null}
      {go ? (
        <p style={{ margin: "12px 0 0" }}>
          <button type="button" className="btn btn-primary btn-sm" data-testid="agent-open-chat" onClick={() => go("agent/chat")}>
            Open chat
          </button>
        </p>
      ) : null}
    </section>
  );
}

registerSurfaces([
  {
    route: "agent/identity",
    lane: "L1",
    // Chat 10, Work 20, Setup 30, then Agents; the high-control tabs (Journal 40, Learn 50) follow.
    tab: { place: "agent", label: "Agents", order: 35 },
    render: (store, s) => <AgentIdentity viewer={s.signedIn ? s.authSub : null} list={() => bridge.acp.runtimesList()} rebuild={() => void store.rebuildProvider()} go={(r) => store.go(r)} />,
  },
]);
