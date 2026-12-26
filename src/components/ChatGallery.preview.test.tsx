import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ChatGallery } from "./ChatGallery";
import { bridge } from "../bridge";
import { openPopout } from "../popout/appHost";

vi.mock("../bridge", () => ({ bridge: { conversations: { mediaGet: vi.fn() } } }));
vi.mock("../popout/appHost", () => ({ openPopout: vi.fn() }));
let host: HTMLDivElement;
let root: Root;
const create = vi.fn(() => "blob:gallery-preview");
const revoke = vi.fn();
const originalCreate = Object.getOwnPropertyDescriptor(URL, "createObjectURL");
const originalRevoke = Object.getOwnPropertyDescriptor(URL, "revokeObjectURL");
const items = (n: number) => Array.from({ length: n }, (_, i) => ({ id: String(i).padStart(32, "a"), mime: "image/png", thread: `thread-${i}`, title: `Image ${i}` }));
beforeEach(() => {
  vi.clearAllMocks();
  host = document.createElement("div"); document.body.append(host); root = createRoot(host);
  Object.defineProperty(URL, "createObjectURL", { configurable: true, value: create });
  Object.defineProperty(URL, "revokeObjectURL", { configurable: true, value: revoke });
  vi.mocked(bridge.conversations.mediaGet).mockResolvedValue(new Uint8Array([1]));
  vi.mocked(openPopout).mockResolvedValue(undefined);
});
afterEach(async () => {
  await act(async () => root.unmount()); host.remove();
  if (originalCreate) Object.defineProperty(URL, "createObjectURL", originalCreate); else Reflect.deleteProperty(URL, "createObjectURL");
  if (originalRevoke) Object.defineProperty(URL, "revokeObjectURL", originalRevoke); else Reflect.deleteProperty(URL, "revokeObjectURL");
});
const render = async (images = items(1)) => act(async () => {
  root.render(<ChatGallery images={images} open={() => undefined} setup={() => undefined} busy={false} filtered={false} />);
});

it("creates a preview from sealed bytes and revokes it when removed", async () => {
  await render();
  expect(host.querySelector("img")?.getAttribute("src")).toBe("blob:gallery-preview");
  expect(create).toHaveBeenCalledTimes(1);
  await render([]);
  expect(revoke).toHaveBeenCalledTimes(1);
});

it("discards a delayed read after its image has left the gallery", async () => {
  let finish!: (bytes: Uint8Array) => void;
  vi.mocked(bridge.conversations.mediaGet).mockImplementation(() => new Promise(resolve => { finish = resolve; }));
  await render();
  await render([]);
  await act(async () => finish(new Uint8Array([1])));
  expect(create).not.toHaveBeenCalled();
  expect(host.querySelector("img")).toBeNull();
});

it("reads at most four images on each page and releases the old previews", async () => {
  await render(items(5));
  expect(bridge.conversations.mediaGet).toHaveBeenCalledTimes(4);
  const next = [...host.querySelectorAll("button")].find(b => b.textContent === "Next")!;
  await act(async () => next.click());
  expect(bridge.conversations.mediaGet).toHaveBeenCalledTimes(5);
  expect(host.querySelectorAll("img")).toHaveLength(1);
  expect(revoke).toHaveBeenCalledTimes(4);
});

it("opens the existing device Media player and reports a refused opening", async () => {
  vi.mocked(openPopout).mockRejectedValue(new Error("closed"));
  await render([]);
  const player = [...host.querySelectorAll("button")].find(b => b.textContent === "Open Media player")!;
  await act(async () => player.click());
  expect(openPopout).toHaveBeenCalledWith("media");
  expect(host.textContent).toContain("Could not open Media player");
});
