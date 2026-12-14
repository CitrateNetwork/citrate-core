// #709 review (P2): once an update is downloaded, a check (Check now or the 6 h timer) must not
// replace it with a fresh, undownloaded handle, and Restart installs only the downloaded handle,
// never draining the services without one.
import { describe, it, expect, vi, afterEach, beforeEach } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";

vi.mock("../bridge/mode", () => ({ BRIDGE_MODE: "tauri", assertSimAllowed: () => {} }));
// L9-WP18 part 2b: the download and install are the Rust commands (the PQ gate), keyed by the
// plugin handle's rid; the handle's own download()/install() must never be called.
const { FakeChannel } = vi.hoisted(() => ({
  FakeChannel: class {
    onmessage: (e: unknown) => void = () => {};
  },
}));
type FakeChannel = InstanceType<typeof FakeChannel>;
vi.mock("@tauri-apps/api/core", () => ({ Channel: FakeChannel }));
const installed: number[] = [];
const invoke = vi.fn(async (cmd: string, args?: Record<string, unknown>): Promise<unknown> => {
  if (cmd.startsWith("update_policy")) return { currentVersion: "0.5.4", minimumVersion: null, updateRequired: false, reason: null, refused: null };
  if (cmd === "update_prepare") return { allStopped: true, services: [], tookMs: 1 };
  if (cmd === "update_download_verified") {
    (args!.onEvent as FakeChannel).onmessage({ event: "Finished" });
    return { version: args!.version, pq: "notPinned" };
  }
  if (cmd === "update_install_staged") installed.push(args!.rid as number);
  return undefined;
});
vi.mock("../bridge/tauri/invoke", () => ({ invoke: (cmd: string, args?: Record<string, unknown>) => invoke(cmd, args) }));
const relaunch = vi.fn(async () => {});
vi.mock("@tauri-apps/plugin-process", () => ({ relaunch: () => relaunch() }));

type Handle = { rid: number; version: string; body: null; download: ReturnType<typeof vi.fn>; install: ReturnType<typeof vi.fn> };
let rids = 100;
const handle = (version: string): Handle => ({
  rid: rids++,
  version,
  body: null,
  download: vi.fn(async () => {}),
  install: vi.fn(async () => {}),
});
let next: Handle[] = [];
const pluginCheck = vi.fn(async () => next.shift() ?? null);
vi.mock("@tauri-apps/plugin-updater", () => ({ check: () => pluginCheck() }));

import { useAppUpdate } from "./updater";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let api: ReturnType<typeof useAppUpdate> | null = null;
function Probe() {
  api = useAppUpdate();
  return <span data-testid="st">{api.state.status}</span>;
}
let root: Root | null = null;
let host: HTMLDivElement;
const flush = async () => {
  for (let i = 0; i < 6; i++) await act(async () => {});
};
beforeEach(async () => {
  pluginCheck.mockClear();
  invoke.mockClear();
  relaunch.mockClear();
  installed.length = 0;
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root?.unmount());
  root = null;
  api = null;
  next = [];
});

describe("updater: a downloaded update is kept until Restart", () => {
  it("Given a downloaded update, a later check does nothing and Restart installs the downloaded handle", async () => {
    const first = handle("0.5.5");
    const second = handle("0.5.5");
    next = [first, second];
    await act(async () => root!.render(<Probe />));
    await flush();
    expect(api!.state.status).toBe("available");
    await act(async () => void (await api!.install()));
    await flush();
    expect(api!.state.status).toBe("ready");
    const calls = pluginCheck.mock.calls.length;
    await act(async () => void (await api!.check()));
    await flush();
    expect(pluginCheck.mock.calls.length).toBe(calls);
    expect(api!.state.status).toBe("ready");
    await act(async () => void (await api!.restart()));
    await flush();
    // Restart installs the staged bytes of the handle that was downloaded, through Rust.
    expect(installed).toEqual([first.rid]);
    expect(invoke.mock.calls.filter((c) => c[0] === "update_download_verified").map((c) => c[1]!.rid)).toEqual([first.rid]);
    for (const h of [first, second]) {
      expect(h.download).not.toHaveBeenCalled();
      expect(h.install).not.toHaveBeenCalled();
    }
    expect(relaunch).toHaveBeenCalledTimes(1);
  });

  it("Given no downloaded update, Restart stops nothing and says so", async () => {
    next = [handle("0.5.5")];
    await act(async () => root!.render(<Probe />));
    await flush();
    await act(async () => void (await api!.restart()));
    await flush();
    expect(invoke.mock.calls.map((c) => c[0])).not.toContain("update_prepare");
    expect(api!.state.status).toBe("error");
    expect(api!.state.error).toMatch(/nothing was stopped or installed/);
  });
});
