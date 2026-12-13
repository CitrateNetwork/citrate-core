// L1-WP20 parts a and b: the agent identity surface (agent/identity). The harness list comes from
// core (agent_runtimes_list, passed in as `list`); an agent that does not run in this build shows
// core's reason and cannot be picked; picking a runnable one rebuilds the chat provider.
import { describe, it, expect, beforeEach, afterEach } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { AgentIdentity } from "./l1";
import { registeredRoutesOf } from "./registry";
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
