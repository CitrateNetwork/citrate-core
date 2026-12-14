// 0.6.2 (A-02, G-14): the chat header's identity chip names the agent and its harness and opens
// the harness picker. The label is core's; an unreadable list leaves the id, never a guess.
import { describe, it, expect, beforeEach, afterEach } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { AGENT_IDENTITY_ROUTE, AgentIdentityChip } from "./AgentIdentityChip";
import { resetAgentProfile } from "./agentProfile";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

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
  resetAgentProfile();
});

const chip = () => host.querySelector<HTMLButtonElement>("[data-testid=agent-identity-chip]")!;

describe("agent identity chip (A-02, G-14)", () => {
  it("names the agent and core's label for its harness", async () => {
    resetAgentProfile({ name: "Juno", avatar: { kind: "builtin", id: "default" }, harness: "goose" });
    await act(async () => {
      root.render(<AgentIdentityChip list={async () => [{ id: "hermes", label: "Hermes" }, { id: "goose", label: "goose" }]} go={() => undefined} />);
    });
    expect(chip().textContent).toBe("Juno · goose");
    expect(chip().getAttribute("data-harness")).toBe("goose");
    expect(chip().getAttribute("aria-label")).toContain("Choose another agent");
  });

  it("opens the harness picker", async () => {
    const went: string[] = [];
    await act(async () => {
      root.render(<AgentIdentityChip list={async () => []} go={(r) => went.push(r)} />);
    });
    await act(async () => chip().click());
    expect(went).toEqual([AGENT_IDENTITY_ROUTE]);
    expect(AGENT_IDENTITY_ROUTE).toBe("agent/identity");
  });

  it("an unreadable list leaves the harness id it has", async () => {
    await act(async () => {
      root.render(
        <AgentIdentityChip
          list={async () => {
            throw new Error("unavailable");
          }}
          go={() => undefined}
        />,
      );
    });
    expect(chip().textContent).toBe("Agent · hermes");
  });
});
