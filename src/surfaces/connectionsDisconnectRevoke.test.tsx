// L6-WP05b: disconnect revokes at the provider first, then removes the token. When the provider
// does not confirm the revoke, the token is still removed on the member's request and the command
// rejects with a message that says so. The row must then read disconnected (status reloaded even
// on a rejection) and the message must reach the member.
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { Connections } from "./Connections";
import { bridge } from "../bridge";
import { store } from "../shell/store";
import { freshState } from "../shell/state";
import type { ConnectorView } from "../bridge/lanes/l6";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement | null = null;
let root: Root | null = null;
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  host = null;
  root = null;
  vi.restoreAllMocks();
});

const REVOKE_FAILED =
  "Disconnected on this device: the token is removed from this computer. GitHub did not confirm it revoked access (the relay answered HTTP 502); you can remove Citrate Core in your GitHub account settings.";

// L6-WP20c: the row is core's `connectors_list` row. Disconnect asks first, the list is read again
// even on a rejection, and core's message is shown on the row as it is.
function github(connected: boolean): ConnectorView {
  return {
    id: "native:github",
    name: "GitHub",
    kind: "native",
    trust: "verified_brand",
    connected,
    scope: connected ? "repo,read:org" : null,
    connectedAt: connected ? 1_700_000_000 : null,
    agentTools: { live: false, count: 0, reason: null },
    clientMode: "relay",
    configured: true,
    notConfiguredReason: null,
    authRequired: false,
    state: connected ? "connected" : "revoked",
    stateReason: null,
  };
}

describe("Connections › Disconnect when the provider revoke fails", () => {
  it("reloads the rows and shows the honest message", async () => {
    const list = vi.spyOn(bridge.mcpCatalog, "connectorsList").mockResolvedValueOnce([github(true)]).mockResolvedValue([github(false)]);
    const disconnect = vi.spyOn(bridge.connections, "disconnect").mockRejectedValue(new Error(REVOKE_FAILED));

    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
    await act(async () => {
      root?.render(<Connections store={store} s={freshState("p1")} />);
    });
    const row = () => host?.querySelector('[data-connector="native:github"]') as HTMLElement;
    const button = (testid: string) => row().querySelector(`[data-testid="${testid}"]`) as HTMLButtonElement | null;
    expect(button("connector-disconnect")?.textContent).toBe("Disconnect");

    await act(async () => {
      button("connector-disconnect")?.click();
    });
    // It asks first.
    expect(disconnect).not.toHaveBeenCalled();
    await act(async () => {
      button("connector-disconnect-confirm")?.click();
    });

    expect(disconnect).toHaveBeenCalledWith("github");
    expect(list).toHaveBeenCalledTimes(2);
    // The row reads disconnected and can be signed in to again.
    expect(row().querySelector("[data-connected]")?.textContent).toBe("Not connected");
    expect(button("connector-disconnect")).toBeNull();
    expect(button("connector-sign-in")?.textContent).toBe("Sign in");
    const shown = row().querySelector('[role="alert"]')?.textContent ?? "";
    expect(shown).toContain("GitHub did not confirm it revoked access");
    expect(shown).not.toContain("—");
    // The message stands alone: no "Couldn't update" prefix in front of "Disconnected".
    expect(shown).toBe(REVOKE_FAILED);
  });
});
