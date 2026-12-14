// L7 section 3.1 / 3.5: `bridge.net.status` (`net_status`) and `bridge.net.onStatusChanged`
// (`net://status-changed`). Written red-first: `bridge.net` had no members.
import { describe, it, expect, vi, beforeEach } from "vitest";

const { invokeMock, listenMock, unlistenMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
  listenMock: vi.fn(),
  unlistenMock: vi.fn(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));
vi.mock("@tauri-apps/api/event", () => ({ listen: listenMock }));

import { tauriNet, NET_STATUS_EVENT } from "../bridge/tauri/l7";
import { simNet } from "../bridge/sim/l7";
import type { SimHost } from "../bridge/sim/index";
import { isUnavailable } from "../bridge/types";
import type { StatusNotice } from "../bridge/lanes/l7";

beforeEach(() => {
  invokeMock.mockReset();
  listenMock.mockReset();
  unlistenMock.mockReset();
});

describe("bridge.net.machines (L7-WP08e)", () => {
  it("invokes net_machines and returns its rows", async () => {
    const rows = [{ id: "a".repeat(32), thisMachine: true }];
    invokeMock.mockResolvedValueOnce(rows);
    await expect(tauriNet.machines()).resolves.toEqual(rows);
    expect(invokeMock.mock.calls[0][0]).toBe("net_machines");
  });

  it("the preview has no machines to show and says so", async () => {
    const e = await simNet({} as SimHost).machines().catch((x: unknown) => x);
    expect(isUnavailable(e)).toBe(true);
  });
});

describe("bridge.net (tauri)", () => {
  it("status invokes net_status and returns its answer", async () => {
    const reading = { link: "lan", privateAddrs: ["192.168.1.20"] };
    invokeMock.mockResolvedValueOnce(reading);
    await expect(tauriNet.status()).resolves.toEqual(reading);
    expect(invokeMock).toHaveBeenCalledTimes(1);
    expect(invokeMock.mock.calls[0][0]).toBe("net_status");
  });

  it("onStatusChanged listens to the frozen event and hands over the notice", async () => {
    expect(NET_STATUS_EVENT).toBe("net://status-changed");
    listenMock.mockResolvedValueOnce(unlistenMock);
    const got: StatusNotice[] = [];
    const off = await tauriNet.onStatusChanged((n) => got.push(n));
    expect(listenMock).toHaveBeenCalledWith("net://status-changed", expect.any(Function));
    const handler = listenMock.mock.calls[0][1] as (ev: { payload: StatusNotice }) => void;
    handler({ payload: { changed: ["privateAddrs"] } });
    expect(got).toEqual([{ changed: ["privateAddrs"] }]);
    off();
    expect(unlistenMock).toHaveBeenCalledTimes(1);
  });

  it("a payload that is not a notice is dropped, never passed on", async () => {
    listenMock.mockResolvedValueOnce(unlistenMock);
    const got: StatusNotice[] = [];
    await tauriNet.onStatusChanged((n) => got.push(n));
    const handler = listenMock.mock.calls[0][1] as (ev: { payload: unknown }) => void;
    handler({ payload: null });
    handler({ payload: { changed: "privateAddrs" } });
    handler({ payload: { changed: [1, 2] } });
    expect(got).toEqual([]);
  });
});

describe("bridge.net (sim)", () => {
  const sim = simNet({} as SimHost);

  it("status is Unavailable in the preview, never an invented reading", async () => {
    const e = await sim.status().then(
      () => null,
      (x: unknown) => x,
    );
    expect(isUnavailable(e)).toBe(true);
  });

  it("onStatusChanged never fires in the preview and can be removed", async () => {
    const cb = vi.fn();
    const off = await sim.onStatusChanged(cb);
    off();
    expect(cb).not.toHaveBeenCalled();
    expect(listenMock).not.toHaveBeenCalled();
  });
});
