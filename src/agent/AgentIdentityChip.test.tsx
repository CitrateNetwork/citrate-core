// 0.6.2 (A-02, G-14): the chat header's identity chip names the agent and the harness that answers
// new chats, and opens the harness picker. The label is core's; an unreadable list leaves the id,
// never a guess. The chip names the agent chat actually runs: when chat falls back to Hermes (ACP
// chat off, not the desktop app, list unreadable, chosen agent not runnable) it names Hermes.
import { describe, it, expect, beforeEach, afterEach } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { AGENT_IDENTITY_ROUTE, AgentIdentityChip } from "./AgentIdentityChip";
import { resetAgentProfile } from "./agentProfile";
import type { HarnessAvailabilityRow } from "./harnessAvailability";
import { chooseAcpProvider } from "../shell/actions/l1/acpChat";
import type { AcpSessionApi } from "./acpProvider";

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

const hermesRow: HarnessAvailabilityRow = { id: "hermes", label: "Hermes", delivery: "bundled", acp: "supported", runnable: true, acpDefault: false, reason: null };
const gooseRow: HarnessAvailabilityRow = { ...hermesRow, id: "goose", label: "goose" };
const codexRow: HarnessAvailabilityRow = { ...hermesRow, id: "codex", label: "Codex", runnable: false, reason: "Codex: not on Windows yet" };

const chip = () => host.querySelector<HTMLButtonElement>("[data-testid=agent-identity-chip]")!;

describe("agent identity chip (A-02, G-14)", () => {
  it("names the agent and core's label for its harness", async () => {
    resetAgentProfile({ name: "Juno", avatar: { kind: "builtin", id: "default" }, harness: "goose" });
    await act(async () => {
      root.render(<AgentIdentityChip acpChat desktop list={async () => [hermesRow, gooseRow]} go={() => undefined} />);
    });
    expect(chip().textContent).toBe("Juno · goose");
    expect(chip().getAttribute("data-harness")).toBe("goose");
    expect(chip().getAttribute("aria-label")).toContain("Choose another agent");
  });

  it("opens the harness picker", async () => {
    const went: string[] = [];
    await act(async () => {
      root.render(<AgentIdentityChip acpChat desktop list={async () => []} go={(r) => went.push(r)} />);
    });
    await act(async () => chip().click());
    expect(went).toEqual([AGENT_IDENTITY_ROUTE]);
    expect(AGENT_IDENTITY_ROUTE).toBe("agent/identity");
  });

  it("an unreadable list leaves the harness id it has", async () => {
    await act(async () => {
      root.render(
        <AgentIdentityChip
          acpChat
          desktop
          list={async () => {
            throw new Error("unavailable");
          }}
          go={() => undefined}
        />,
      );
    });
    expect(chip().textContent).toBe("Agent · hermes");
  });

  it("a chosen agent core reports as not runnable: the chip names Hermes, which answers", async () => {
    resetAgentProfile({ name: "Juno", avatar: { kind: "builtin", id: "default" }, harness: "codex" });
    await act(async () => {
      root.render(<AgentIdentityChip acpChat desktop list={async () => [hermesRow, gooseRow, codexRow]} go={() => undefined} />);
    });
    expect(chip().textContent).toBe("Juno · Hermes");
    expect(chip().getAttribute("data-harness")).toBe("hermes");
    expect(chip().getAttribute("data-chosen")).toBe("codex");
    expect(chip().getAttribute("aria-label")).toBe("Juno answers new chats with Hermes until Codex is ready. Choose another agent");
  });

  it("with ACP chat off, or outside the desktop app, Hermes answers whatever is chosen", async () => {
    resetAgentProfile({ name: "Juno", avatar: { kind: "builtin", id: "default" }, harness: "goose" });
    await act(async () => {
      root.render(<AgentIdentityChip acpChat={false} desktop list={async () => [hermesRow, gooseRow]} go={() => undefined} />);
    });
    expect(chip().textContent).toBe("Juno · Hermes");
    expect(chip().getAttribute("data-harness")).toBe("hermes");
    await act(async () => {
      root.render(<AgentIdentityChip acpChat desktop={false} list={async () => [hermesRow, gooseRow]} go={() => undefined} />);
    });
    expect(chip().textContent).toBe("Juno · Hermes");
    expect(chip().getAttribute("data-harness")).toBe("hermes");
  });

  it("an unreadable list with another agent chosen: Hermes answers, named by its id", async () => {
    resetAgentProfile({ name: "Juno", avatar: { kind: "builtin", id: "default" }, harness: "goose" });
    await act(async () => {
      root.render(
        <AgentIdentityChip
          acpChat
          desktop
          list={async () => {
            throw new Error("unavailable");
          }}
          go={() => undefined}
        />,
      );
    });
    expect(chip().textContent).toBe("Juno · hermes");
    expect(chip().getAttribute("data-harness")).toBe("hermes");
    expect(chip().getAttribute("data-chosen")).toBe("goose");
  });

  it("names the same agent chat's provider choice runs, in every case", async () => {
    const unusedApi = new Proxy({}, { get: () => () => Promise.reject(new Error("not called")) }) as AcpSessionApi;
    const lists: Array<() => Promise<HarnessAvailabilityRow[]>> = [
      async () => [hermesRow, gooseRow, codexRow],
      async () => [{ ...hermesRow, acpDefault: true }, { ...gooseRow, runnable: false, reason: "goose: missing" }],
      async () => [],
      async () => {
        throw new Error("unavailable");
      },
    ];
    let cases = 0;
    for (const acpChat of [true, false]) {
      for (const desktop of [true, false]) {
        for (const list of lists) {
          for (const harness of ["hermes", "goose", "codex", "nope"]) {
            resetAgentProfile({ name: "Juno", avatar: { kind: "builtin", id: "default" }, harness });
            const choice = await chooseAcpProvider({
              enabled: acpChat,
              desktop,
              harness,
              agentName: () => "Juno",
              cloud: false,
              systemPrompt: () => "",
              runtimesList: async () => (await list()).map((r) => ({ ...r, version: "", license: "", wire: "", vetted: "", acpDefault: r.acpDefault === true })),
              api: unusedApi,
            });
            const answers = choice ? (JSON.parse(choice.key) as { acp: string }).acp : "hermes";
            act(() => root.unmount());
            root = createRoot(host);
            await act(async () => {
              root.render(<AgentIdentityChip acpChat={acpChat} desktop={desktop} list={list} go={() => undefined} />);
            });
            expect({ acpChat, desktop, harness, shown: chip().getAttribute("data-harness") }).toEqual({ acpChat, desktop, harness, shown: answers });
            cases += 1;
          }
        }
      }
    }
    expect(cases).toBe(64);
  });
});
