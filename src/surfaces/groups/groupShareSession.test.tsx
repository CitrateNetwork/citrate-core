// A native picker and webview listener can outlive the share sheet that opened them.
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { bridge } from "../../bridge";
import { clusterSlice } from "../../shell/slices/cluster";
import { groupsSlice, selectGroup } from "../../shell/slices/groups";
import type { Store } from "../../shell/store";
import { invalidateGroupActivitySession } from "./groupActivity";
import { ShareFileSheet } from "./GroupSheets";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

type Drop = (event: { payload: { type: "drop"; paths: string[] } }) => void;
const desktop = vi.hoisted(() => ({
  open: vi.fn<() => Promise<string[]>>(),
  listen: vi.fn<(drop: Drop) => Promise<() => void>>(),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: desktop.open }));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: desktop.listen }) }));

const originalMode = bridge.mode;
const store = { toast: vi.fn() } as unknown as Store;
let root: Root;
let host: HTMLDivElement;

beforeEach(() => {
  Object.defineProperty(bridge, "mode", { value: "tauri", configurable: true });
  desktop.open.mockReset();
  desktop.listen.mockReset().mockResolvedValue(() => {});
  vi.spyOn(bridge.storage, "list").mockResolvedValue([]);
  vi.spyOn(bridge.storage, "add").mockResolvedValue({ cid: "cid", sizeBytes: 1 });
  vi.spyOn(bridge.cluster, "shareFile").mockResolvedValue();
  vi.spyOn(bridge.cluster, "status").mockResolvedValue({ groupId: "lab", online: 1, total: 1, sharedFiles: [] });
  vi.spyOn(bridge.cluster, "peers").mockResolvedValue([]);
  vi.spyOn(bridge.groups, "roster").mockResolvedValue([]);
  vi.spyOn(bridge.groups, "messages").mockResolvedValue([]);
  groupsSlice.set({ selectedId: "lab" });
  clusterSlice.set({ selectedId: "lab", joined: ["lab"] });
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  Object.defineProperty(bridge, "mode", { value: originalMode });
  vi.restoreAllMocks();
});

async function mount() {
  await act(async () => root.render(<ShareFileSheet groupId="lab" store={store} onClose={vi.fn()} />));
  await vi.waitFor(() => expect(desktop.listen).toHaveBeenCalledOnce());
}

async function leave(transition: string) {
  await act(async () => {
    if (transition === "unmount") root.render(null);
    if (transition === "session") invalidateGroupActivitySession();
    if (transition === "group") groupsSlice.set({ selectedId: "other" });
    if (transition === "cluster") clusterSlice.set({ selectedId: "other" });
    if (transition === "leave") clusterSlice.set({ joined: [] });
    if (transition === "reopen") {
      await selectGroup("other");
      await selectGroup("lab");
    }
  });
}

it.each(["unmount", "session", "group", "cluster", "leave", "reopen", "current"])(
  "binds files returned by the desktop picker to the opening selection (%s)", async transition => {
    let finish!: (paths: string[]) => void;
    desktop.open.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
    await mount();
    const pick = [...document.querySelectorAll("button")].find(b => b.textContent === "Pick a file from disk")!;
    await act(async () => pick.click());
    await vi.waitFor(() => expect(desktop.open).toHaveBeenCalledOnce());
    await leave(transition);
    await act(async () => finish(["/first", "/second"]));
    if (transition === "current") {
      expect(bridge.storage.add).toHaveBeenCalledTimes(2);
      expect(bridge.cluster.shareFile).toHaveBeenCalledWith("lab", "cid");
    } else {
      expect(bridge.storage.add).not.toHaveBeenCalled();
      expect(bridge.cluster.shareFile).not.toHaveBeenCalled();
    }
  },
);

it.each(["unmount", "session", "group", "cluster", "leave", "reopen", "current"])(
  "rejects stale webview drops even before listener registration settles (%s)", async transition => {
    let registered!: (dispose: () => void) => void;
    desktop.listen.mockReturnValueOnce(new Promise(resolve => { registered = resolve; }));
    const dispose = vi.fn();
    await mount();
    const drop = desktop.listen.mock.calls[0][0];
    await leave(transition);
    await act(async () => {
      drop({ payload: { type: "drop", paths: ["/chosen"] } });
      registered(dispose);
    });
    if (transition === "current") {
      expect(bridge.storage.add).toHaveBeenCalledWith("/chosen", { private: false });
      expect(bridge.cluster.shareFile).toHaveBeenCalledWith("lab", "cid");
    } else {
      expect(bridge.storage.add).not.toHaveBeenCalled();
      expect(bridge.cluster.shareFile).not.toHaveBeenCalled();
    }
    if (transition === "unmount") expect(dispose).toHaveBeenCalledOnce();
  },
);
