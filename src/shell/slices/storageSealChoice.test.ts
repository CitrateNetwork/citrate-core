// #1633 review (lead decision): sealing is a per-call choice. The Files tab adds privately (sealed
// to this device by default); a group share adds in the clear so the other members can read it,
// and the share sheet says so plainly.
import { afterEach, describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

import { bridge } from "../../bridge";
import { tauriStorage } from "../../bridge/tauri/storage";
import { addAndShareFile } from "./cluster";
import { addFile } from "./storage";
import { SHARE_READABLE_NOTE } from "../../surfaces/groups/shareCopy";

afterEach(() => {
  vi.restoreAllMocks();
  invokeMock.mockReset();
});

describe("storage_add: the seal is a per-call choice", () => {
  it("passes private = false through to storage_add", async () => {
    invokeMock.mockResolvedValueOnce({ cid: "bafyPub", sizeBytes: 1 });
    await tauriStorage.add("/tmp/a.txt", { private: false });
    expect(invokeMock).toHaveBeenCalledWith("storage_add", { path: "/tmp/a.txt", private: false });
  });

  it("omitting the choice sends no private field (Rust then seals by default)", async () => {
    invokeMock.mockResolvedValueOnce({ cid: "bafy1", sizeBytes: 1 });
    await tauriStorage.add("/tmp/a.txt");
    expect(invokeMock).toHaveBeenCalledWith("storage_add", { path: "/tmp/a.txt" });
  });

  it("the Files tab adds privately", async () => {
    const add = vi.spyOn(bridge.storage, "add").mockResolvedValue({ cid: "bafyF", sizeBytes: 1 });
    vi.spyOn(bridge.storage, "list").mockResolvedValue([]);
    await addFile("/tmp/f.txt");
    expect(add).toHaveBeenCalledWith("/tmp/f.txt", { private: true });
  });

  it("a group share adds in the clear so members can read it", async () => {
    const add = vi.spyOn(bridge.storage, "add").mockResolvedValue({ cid: "bafyG", sizeBytes: 1 });
    const share = vi.spyOn(bridge.cluster, "shareFile").mockResolvedValue(undefined as never);
    vi.spyOn(bridge.storage, "list").mockResolvedValue([]);
    vi.spyOn(bridge.cluster, "status").mockResolvedValue(null as never);
    await addAndShareFile("g1", "/tmp/g.txt");
    expect(add).toHaveBeenCalledWith("/tmp/g.txt", { private: false });
    expect(share).toHaveBeenCalledWith("g1", "bafyG");
  });

  it("the share sheet says plainly who can read a shared file", () => {
    expect(SHARE_READABLE_NOTE).toBe("Shared files are readable by anyone with the link.");
    const sheet = readFileSync(resolve(__dirname, "../../surfaces/groups/GroupSheets.tsx"), "utf8");
    expect(sheet).toContain("SHARE_READABLE_NOTE");
  });
});
