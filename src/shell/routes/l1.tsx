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
// be picked. It carries no tab yet: the Agent tab strip is L3's (places.v060.test.ts pins it), and
// L3 adds "Identity" there (or links it from Settings › Agent).
import { useEffect, useRef, useState } from "react";
import { registerSurfaces } from "./registry";
import { bridge } from "../../bridge";
import type { AgentRuntimeInfo } from "../../bridge/lanes/l1";
import { MAX_AGENT_NAME, agentProfile, setAgentHarness, setAgentName } from "../../agent/agentProfile";

const msg = (e: unknown) => (e instanceof Error ? e.message : String(e));

export interface AgentIdentityProps {
  /** bridge.acp.runtimesList in the app. */
  list: () => Promise<AgentRuntimeInfo[]>;
  /** Rebuild the chat provider after the harness changes (store.rebuildProvider). */
  rebuild: () => void;
}

export function AgentIdentity({ list, rebuild }: AgentIdentityProps) {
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

  return (
    <section data-testid="agent-identity" style={{ maxWidth: 640, padding: "16px 0" }}>
      <h2>Your agent</h2>
      <label style={{ display: "block", marginBottom: 12 }}>
        Name{" "}
        <input
          data-testid="agent-name"
          value={name}
          maxLength={MAX_AGENT_NAME}
          onChange={(e) => setName(e.target.value)}
        />{" "}
        <button type="button" onClick={saveName}>
          Save name
        </button>
      </label>
      <h3>Harness</h3>
      <p>The agent runtime your conversations run on, through this node. Each conversation runs in its own session.</p>
      {listError ? <p role="alert">The list of agents could not be read: {listError}</p> : null}
      {!rows && !listError ? <p>Reading the agents this build can run…</p> : null}
      {rows ? (
        <ul data-testid="harness-list" style={{ listStyle: "none", padding: 0 }}>
          {rows.map((r) => (
            <li key={r.id} data-harness={r.id} style={{ marginBottom: 8 }}>
              <label>
                <input
                  type="radio"
                  name="agent-harness"
                  value={r.id}
                  disabled={!r.runnable}
                  checked={harness === r.id}
                  onChange={() => pick(r.id)}
                />{" "}
                {r.label} <small>({r.version.slice(0, 12)}, {r.license})</small>
              </label>
              {r.runnable ? null : <div style={{ fontSize: "0.85em", opacity: 0.75 }}>{r.reason}</div>}
            </li>
          ))}
        </ul>
      ) : null}
      {note ? <p role="status">{note}</p> : null}
    </section>
  );
}

registerSurfaces([
  {
    route: "agent/identity",
    lane: "L1",
    render: (store) => <AgentIdentity list={() => bridge.acp.runtimesList()} rebuild={() => void store.rebuildProvider()} />,
  },
]);
