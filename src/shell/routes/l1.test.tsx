// L1-WP20 parts a and b: the agent identity surface (agent/identity). The harness list comes from
// core (agent_runtimes_list, passed in as `list`); an agent that does not run in this build shows
// core's reason and cannot be picked; picking a runnable one rebuilds the chat provider.
import { describe, it, expect, beforeEach, afterEach } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { AgentIdentity } from "./l1";
import { registeredRoutesOf } from "./registry";
import { PLACES, locate } from "../places";
import { agentProfile, resetAgentProfile } from "../../agent/agentProfile";
import type { AgentRuntimeInfo } from "../../bridge/lanes/l1";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const row = (over: Partial<AgentRuntimeInfo>): AgentRuntimeInfo => ({
  id: "hermes", label: "Hermes", version: "4e0f6f9165c79aa1", license: "Apache-2.0", wire: "chat", vetted: "vetting",
  delivery: "bundled", acp: "supported", runnable: true, acpDefault: false, reason: null, ...over,
});
const rows = [
  row({}),
  row({ id: "codex", label: "Codex", delivery: "signed_component", runnable: false, reason: "Codex: not installable in this build (waits on the signing ceremony)" }),
  row({ id: "goose", label: "goose", runnable: true }),
];

let host: HTMLDivElement;
let root: Root;

beforeEach(() => {
  resetAgentProfile();
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

async function mount(list: () => Promise<AgentRuntimeInfo[]>, rebuild = () => undefined) {
  await act(async () => {
    root.render(<AgentIdentity list={list} rebuild={rebuild} />);
  });
}

const radio = (id: string) => host.querySelector<HTMLInputElement>(`input[value="${id}"]`)!;

describe("L1-WP20 agent identity surface", () => {
  it("is registered by L1 at agent/identity", () => {
    expect(registeredRoutesOf("L1")).toContain("agent/identity");
  });

  it("is reachable: the Agent strip carries an Agents tab that opens it (0.6.2, A-02)", () => {
    const agent = PLACES.find((p) => p.id === "agent")!;
    const labels = agent.tabs.map((t) => t.label);
    expect(labels).toContain("Agents");
    expect(labels.indexOf("Agents")).toBe(labels.indexOf("Setup") + 1);
    expect(agent.tabs.find((t) => t.label === "Agents")?.route).toBe("agent/identity");
    expect(locate("agent/identity")).toMatchObject({ place: "agent", tab: "agent/identity", route: "agent/identity" });
    // A bare place id still opens the place's first tab, never this one.
    expect(agent.tabs[0].route).toBe("agent/chat");
  });

  it("each row says what core reports: ready, not installed, or not available on Windows yet", async () => {
    await mount(async () => [
      row({}),
      row({ id: "goose", label: "goose", runnable: false, reason: "goose: not on Windows yet (external agents run on Windows once the Windows agent sandbox (L2-WP09) lands)" }),
      row({ id: "codex", label: "Codex", delivery: "signed_component", runnable: false, reason: "Codex: not installable in this build (waits on the signing ceremony)" }),
    ]);
    const state = (id: string) => host.querySelector(`[data-harness="${id}"]`)?.getAttribute("data-availability");
    const status = (id: string) => host.querySelector(`[data-testid="harness-status-${id}"]`)?.textContent;
    expect(state("hermes")).toBe("builtin");
    expect(status("hermes")).toBe("Built in");
    expect(state("goose")).toBe("not_on_windows");
    expect(status("goose")).toBe("Not available on Windows yet");
    expect(radio("goose").disabled).toBe(true);
    expect(state("codex")).toBe("not_installed");
    expect(status("codex")).toBe("Not installed");
    // Each radio is described by its row's own sentence, then core's reason.
    const described = radio("goose").getAttribute("aria-describedby")!.split(" ");
    expect(host.querySelector(`#${described[0]}`)?.textContent).toBe("This agent does not run on Windows in this build.");
    expect(host.querySelector(`#${described[1]}`)?.textContent).toContain("not on Windows yet");
  });

  it("core's reason is a detail line under the member's sentence, and the radio is described by both (review 1771 item 5)", async () => {
    await mount(async () => rows);
    const why = host.querySelector('[data-testid="harness-why-codex"]');
    expect(why?.textContent).toBe("Details from this build: not installable in this build (waits on the signing ceremony)");
    const ids = radio("codex").getAttribute("aria-describedby")!.split(" ");
    expect(ids.length).toBe(2);
    expect(host.querySelector(`#${ids[0]}`)?.textContent).toBe("This agent is not part of this build and cannot be installed from it yet.");
    expect(host.querySelector(`#${ids[1]}`)).toBe(why);
    // A row that runs has no detail line.
    expect(host.querySelector('[data-testid="harness-why-goose"]')).toBeNull();
    expect(radio("goose").getAttribute("aria-describedby")!.split(" ").length).toBe(1);
  });

  it("says once that goose and Codex ask before they act", async () => {
    await mount(async () => rows);
    const note = host.querySelector("[data-testid=agent-safety-note]")?.textContent ?? "";
    expect(note).toContain("asks before it acts");
    expect(note).toContain("Nothing is approved for you");
  });

  it("offers Open chat when the shell passes a navigate function", async () => {
    const went: string[] = [];
    await act(async () => {
      root.render(<AgentIdentity list={async () => rows} rebuild={() => undefined} go={(r) => went.push(r)} />);
    });
    await act(async () => host.querySelector<HTMLButtonElement>("[data-testid=agent-open-chat]")!.click());
    expect(went).toEqual(["agent/chat"]);
  });

  it("lists core's agents; one that cannot run shows core's reason and is disabled", async () => {
    await mount(async () => rows);
    expect(host.querySelectorAll("[data-harness]").length).toBe(3);
    expect(radio("hermes").checked).toBe(true);
    expect(radio("codex").disabled).toBe(true);
    expect(host.textContent).toContain("not installable in this build");
    expect(radio("goose").disabled).toBe(false);
  });

  it("picking a runnable harness keeps it and rebuilds the chat provider", async () => {
    let rebuilt = 0;
    await mount(async () => rows, () => void (rebuilt += 1));
    await act(async () => radio("goose").click());
    expect(agentProfile().harness).toBe("goose");
    expect(rebuilt).toBe(1);
    expect(host.textContent).toContain("New conversations run on goose.");
  });

  it("an unreadable list says so and offers nothing to pick", async () => {
    await mount(async () => {
      throw new Error("unavailable");
    });
    expect(host.querySelector('[role="alert"]')?.textContent).toContain("unavailable");
    expect(host.querySelector("[data-testid=harness-list]")).toBeNull();
    expect(agentProfile().harness).toBe("hermes");
  });
});
