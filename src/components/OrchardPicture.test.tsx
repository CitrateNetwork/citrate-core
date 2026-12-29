import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AgentIdentityChip } from "../agent/AgentIdentityChip";
import { MAX_AVATAR_BYTES, resetAgentProfile } from "../agent/agentProfile";
import { bridge } from "../bridge";
import { AccountMenu } from "../shell/AccountMenu";
import * as flags from "../shell/flags";
import * as net from "../shell/netScope";
import { freshState } from "../shell/state";
import { clearSignOutKeys, resetMemberSlices } from "../shell/session/sensitiveData";
import {
  FRUIT, PEOPLE, SCENES, SCENE_NAMES, ORCHARD_STORAGE_KEY, pictureKey, resetLocalPictures, safePicture, setLocalPicture,
  type Picture, type PictureKey,
} from "../shell/orchardPreferences";
import { checkedRaster, OrchardPicture, PicturePicker } from "./OrchardPicture";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const viewer = "viewer-subject";
const address = "0x" + "aB".repeat(20);
const file: Picture = `file:${"a".repeat(64)}`;
const png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
const originalFlag = flags.flag;
let host: HTMLDivElement;
let root: Root;
let enabled: boolean;

beforeEach(() => {
  enabled = true;
  vi.spyOn(flags, "flag").mockImplementation((id) => id === "ORCHARD_UI" ? enabled : originalFlag(id));
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  localStorage.clear();
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  resetAgentProfile();
  resetLocalPictures();
  localStorage.clear();
});

function draw(scope: PictureKey | null) {
  act(() => root.render(<OrchardPicture scope={scope} size={24}>DO</OrchardPicture>));
}

function desktopEncoder() {
  vi.spyOn(bridge, "mode", "get").mockReturnValue("tauri" as never);
  const close = vi.fn();
  const drawImage = vi.fn();
  const decode = vi.fn(async () => ({ width: 640, height: 480, close }));
  vi.stubGlobal("createImageBitmap", decode);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({ drawImage } as never);
  vi.spyOn(HTMLCanvasElement.prototype, "toDataURL").mockReturnValue(png);
  const save = vi.spyOn(bridge.acp, "avatarSave").mockResolvedValue(file.slice(5));
  return { save, drawImage, close, decode };
}

async function openPicker(scope: PictureKey) {
  act(() => root.render(<PicturePicker key={scope} scope={scope} label="Local choice" />));
  const details = host.querySelector("details")!;
  await act(async () => { details.open = true; details.dispatchEvent(new Event("toggle")); });
  return host.querySelector<HTMLInputElement>('input[type="file"]')!;
}

const pngBytes = Uint8Array.from(atob(png.split(",")[1]), (char) => char.charCodeAt(0));
async function selectFile(input: HTMLInputElement, bytes = pngBytes, type = "image/png") {
  const upload = new File([bytes], "private-name.png", { type });
  Object.defineProperty(upload, "arrayBuffer", { value: async () => bytes.buffer });
  Object.defineProperty(input, "files", { value: [upload], configurable: true });
  await act(async () => { input.dispatchEvent(new Event("change", { bubbles: true })); });
}

describe("local picture preferences", () => {
  it("keeps the original controls and does not write while disabled or signed out", () => {
    const previous = pictureKey(viewer, ["account"]);
    enabled = false;
    const scope = pictureKey(viewer, ["account"]);
    expect(scope).toBeNull();
    expect(setLocalPicture(previous, "lime")).toBe(false);
    act(() => root.render(<><OrchardPicture scope={scope} size={24}>DO</OrchardPicture><PicturePicker scope={scope} label="Choose" /></>));
    expect(host.innerHTML).toBe("DO");
    expect(localStorage.getItem(ORCHARD_STORAGE_KEY)).toBeNull();
    enabled = true;
    expect(pictureKey(null, ["account"])).toBeNull();
    expect(pictureKey("  ", ["group", "g"])).toBeNull();
    expect(setLocalPicture(null, "lime")).toBe(false);
  });

  it("separates viewer, network, group, member and harness, folding only address case", () => {
    const key = pictureKey(viewer, ["member", "g", address]);
    expect(key).toMatch(/^member:0x[0-9a-f]{64}$/);
    expect(pictureKey(viewer, ["member", "g", address.toLowerCase()])).toBe(key);
    expect(pictureKey(viewer, ["member", "g", "display-name"])).toBeNull();
    expect(pictureKey(viewer, ["member", "", address])).toBeNull();
    const keys = [
      key, pictureKey("someone-else", ["member", "g", address]),
      pictureKey(viewer, ["member", "g2", address]), pictureKey(viewer, ["member", "g", "0x" + "c".repeat(40)]),
      pictureKey(viewer, ["group", "g"]), pictureKey(viewer, ["agent", "g"]), pictureKey(viewer, ["account"]),
    ];
    vi.spyOn(net, "currentNetKey").mockReturnValue("another-network");
    keys.push(pictureKey(viewer, ["member", "g", address]));
    expect(new Set(keys).size).toBe(keys.length);
  });

  it("accepts only subject-specific presets or a Core store digest and clears them on sign-out", () => {
    const scope = pictureKey(viewer, ["account"])!;
    const unsafe = ["lemon.svg", "../lemon", "file:abc", "https://example.org/x", "<svg/>", "data:image/svg+xml;base64,PHN2Zy8+", png];
    expect(FRUIT).toHaveLength(12);
    expect(PEOPLE).toHaveLength(6);
    const agent = pictureKey(viewer, ["agent", "hermes"])!;
    const member = pictureKey(viewer, ["member", "g", address])!;
    const group = pictureKey(viewer, ["group", "g"])!;
    for (const value of [...FRUIT, ...PEOPLE, ...SCENES, file]) {
      expect(safePicture(scope, value)).toBe(value === file || (PEOPLE as readonly string[]).includes(value));
      expect(safePicture(member, value)).toBe(safePicture(scope, value));
      expect(safePicture(agent, value)).toBe(value === file || (FRUIT as readonly string[]).includes(value));
      expect(safePicture(group, value)).toBe(value === file || (SCENES as readonly string[]).includes(value));
    }
    expect(setLocalPicture(scope, "lemon")).toBe(false);
    expect(setLocalPicture(agent, "mila")).toBe(false);
    expect(setLocalPicture(group, "teo")).toBe(false);
    expect(setLocalPicture(group, "plum")).toBe(false);
    for (const value of unsafe) {
      expect(safePicture(scope, value)).toBe(false);
      expect(setLocalPicture(scope, value as Picture)).toBe(false);
    }
    expect(setLocalPicture(scope, "mila")).toBe(true);
    expect(JSON.parse(localStorage.getItem(ORCHARD_STORAGE_KEY)!)).toEqual({ pictures: { [scope]: "mila" } });
    expect(localStorage.getItem(ORCHARD_STORAGE_KEY)).not.toContain(viewer);
    act(() => { resetMemberSlices(); clearSignOutKeys(); });
    expect(localStorage.getItem(ORCHARD_STORAGE_KEY)).toBeNull();
    draw(scope);
    expect(host.textContent).toBe("DO");
  });

  it("shares a device-only raster picker across people, groups and agents, with distinct presets", async () => {
    const { save, drawImage, close } = desktopEncoder();
    const scopes = [
      [pictureKey(viewer, ["account"])!, PEOPLE], [pictureKey(viewer, ["member", "g", address])!, PEOPLE],
      [pictureKey(viewer, ["group", "g"])!, SCENE_NAMES], [pictureKey(viewer, ["agent", "hermes"])!, FRUIT],
    ] as const;
    for (const [scope, presets] of scopes) {
      const input = await openPicker(scope);
      expect(input.accept).toBe("image/png,image/jpeg,image/webp");
      expect([...host.querySelectorAll("button[aria-pressed]")].map((b) => b.getAttribute("aria-label"))).toEqual(presets);
      await selectFile(input, new Uint8Array([...pngBytes, 1, 2, 3]));
      expect(save).toHaveBeenLastCalledWith(png.split(",")[1]);
      expect(drawImage).toHaveBeenLastCalledWith(expect.anything(), 80, 0, 480, 480, 0, 0, 256, 256);
      expect(JSON.parse(localStorage.getItem(ORCHARD_STORAGE_KEY)!).pictures[scope]).toBe(file);
      expect(localStorage.getItem(ORCHARD_STORAGE_KEY)).not.toContain("private-name");
      act(() => [...host.querySelectorAll("button")].find((b) => b.textContent === "Restore original")!.click());
      expect(JSON.parse(localStorage.getItem(ORCHARD_STORAGE_KEY)!).pictures[scope]).toBeUndefined();
    }
    expect(close).toHaveBeenCalledTimes(4);
    expect(save).toHaveBeenCalledTimes(4);
  });

  it("rejects SVGs, masquerading data and oversized inputs before the desktop save", async () => {
    const { save, decode } = desktopEncoder();
    const input = await openPicker(pictureKey(viewer, ["account"])!);
    await selectFile(input, new TextEncoder().encode("<svg/>"));
    await selectFile(input, pngBytes, "image/svg+xml");
    await selectFile(input, new Uint8Array(MAX_AVATAR_BYTES + 1));
    const tooWide = pngBytes.slice();
    new DataView(tooWide.buffer).setUint32(16, 4097);
    await selectFile(input, tooWide);
    expect(checkedRaster("data:image/png;base64," + btoa(String.fromCharCode(...tooWide)))).toBeNull();
    expect(decode).not.toHaveBeenCalled();
    decode.mockResolvedValueOnce({ width: 4097, height: 2, close: vi.fn() });
    await selectFile(input);
    expect(save).not.toHaveBeenCalled();
    expect(host.querySelector('[role="status"]')?.textContent).toContain("Could not save");
    expect(localStorage.getItem(ORCHARD_STORAGE_KEY)).toBeNull();
  });

  it("keeps the prior picture if a choice, restore or upload cannot be persisted", async () => {
    const { save } = desktopEncoder();
    const scope = pictureKey(viewer, ["account"])!;
    expect(setLocalPicture(scope, "mila")).toBe(true);
    const input = await openPicker(scope);
    const blocked = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new DOMException("storage full", "QuotaExceededError");
    });
    const preset = host.querySelector<HTMLButtonElement>('[aria-label="teo"]')!;
    const restore = [...host.querySelectorAll("button")].find(b => b.textContent === "Restore original")!;
    for (const button of [preset, restore]) {
      act(() => button.click());
      expect(host.querySelector('[role="status"]')?.textContent).toContain("Could not save");
      expect(host.querySelector('[aria-pressed="true"]')?.getAttribute("aria-label")).toBe("mila");
    }
    await selectFile(input);
    expect(save).toHaveBeenCalledOnce();
    expect(host.textContent).toContain("could not save your choice");
    expect(host.querySelector('[aria-pressed="true"]')?.getAttribute("aria-label")).toBe("mila");
    expect(JSON.parse(localStorage.getItem(ORCHARD_STORAGE_KEY)!).pictures[scope]).toBe("mila");
    blocked.mockRestore();
    act(() => preset.click());
    expect(host.querySelector('[role="status"]')).toBeNull();
    expect(JSON.parse(localStorage.getItem(ORCHARD_STORAGE_KEY)!).pictures[scope]).toBe("teo");
  });

  it("preserves a working selection if the desktop save fails or returns a malformed digest", async () => {
    const { save } = desktopEncoder();
    const scope = pictureKey(viewer, ["account"])!;
    setLocalPicture(scope, "mila");
    const input = await openPicker(scope);
    save.mockRejectedValueOnce(new Error("private diagnostic")).mockResolvedValueOnce("../untrusted");
    await selectFile(input);
    expect(host.textContent).not.toContain("private diagnostic");
    await selectFile(input);
    expect(JSON.parse(localStorage.getItem(ORCHARD_STORAGE_KEY)!).pictures[scope]).toBe("mila");
  });

  it("discards late saves after sign-out even if the picker has yet to unmount", async () => {
    const { save } = desktopEncoder();
    const input = await openPicker(pictureKey(viewer, ["account"])!);
    let resolve!: (value: string) => void;
    const pending = new Promise<string>((done) => { resolve = done; });
    save.mockReturnValueOnce(pending);
    await selectFile(input);
    expect(save).toHaveBeenCalledOnce();
    act(() => { resetMemberSlices(); clearSignOutKeys(); });
    await act(async () => { resolve(file.slice(5)); await pending; });
    expect(localStorage.getItem(ORCHARD_STORAGE_KEY)).toBeNull();
  });

  it("checks raster length, base64, type and signature before rendering a local read", () => {
    expect(checkedRaster(png)).toBe(png);
    for (const uri of [png.replace("image/png", "image/jpeg"), "data:image/png;base64,PHN2Zy8+",
      "data:image/svg+xml;base64,PHN2Zy8+", "data:image/png;base64,!", "https://example.org/lemon",
      "data:image/png;base64," + "a".repeat(2 * MAX_AVATAR_BYTES)]) {
      expect(checkedRaster(uri)).toBeNull();
    }
  });

  it("uses only the local file digest and never saves the returned image bytes", async () => {
    const scope = pictureKey(viewer, ["account"]);
    const read = vi.spyOn(bridge.acp, "avatarRead").mockResolvedValue(png);
    setLocalPicture(scope, file);
    await act(async () => {
      root.render(<OrchardPicture scope={scope} size={24}>DO</OrchardPicture>);
    });
    await act(async () => { await vi.dynamicImportSettled(); });
    expect(read).toHaveBeenCalledWith(file.slice(5));
    expect(host.querySelector("img")?.getAttribute("src")).toBe(png);
    expect(localStorage.getItem(ORCHARD_STORAGE_KEY)).not.toContain("data:");
  });

  it("ignores late local file reads after the viewer changes", async () => {
    const scope = pictureKey(viewer, ["account"]);
    let resolve!: (result: string) => void;
    const pending = new Promise<string>((done) => { resolve = done; });
    const read = vi.spyOn(bridge.acp, "avatarRead").mockReturnValue(pending);
    setLocalPicture(scope, file);
    draw(scope);
    await vi.waitFor(() => expect(read).toHaveBeenCalledWith(file.slice(5)));
    draw(pictureKey("another-viewer", ["account"]));
    await act(async () => { resolve(png); await pending; });
    expect(host.querySelector("img")).toBeNull();
    expect(host.textContent).toBe("DO");
  });

  it("reverts to the original initials on an image failure and on restore", () => {
    const scope = pictureKey(viewer, ["account"]);
    setLocalPicture(scope, "noa");
    draw(scope);
    const img = host.querySelector("img")!;
    expect(img.alt).toBe("");
    expect(img.getAttribute("src")).toBe("/orchard/people/noa.svg");
    act(() => { img.dispatchEvent(new Event("error")); });
    expect(host.textContent).toBe("DO");
    act(() => { setLocalPicture(scope, "teo"); });
    expect(host.querySelector("img")?.getAttribute("src")).toBe("/orchard/people/teo.svg");
    act(() => { setLocalPicture(scope, null); });
    expect(host.textContent).toBe("DO");
  });

  it("lets the member pick and restore a header picture without editing the profile", async () => {
    const identity = { name: "Dana", initials: "DO", email: "", sub: viewer, wallet: "", tier: "pilot", role: "member", org: null, real: true };
    const store = { identity: () => identity, authLogout: vi.fn(), setState: vi.fn(), save: vi.fn() };
    const s = { ...freshState("p1"), signedIn: true, authSub: viewer };
    act(() => root.render(<AccountMenu store={store} s={s} />));
    const button = host.querySelector<HTMLButtonElement>("button[aria-expanded]")!;
    act(() => button.click());
    const details = host.querySelector("details")!;
    await act(async () => { details.open = true; details.dispatchEvent(new Event("toggle")); });
    act(() => host.querySelector<HTMLButtonElement>('button[aria-label="rin"]')!.click());
    expect(button.getAttribute("aria-label")).toBe("Account: Dana");
    expect(button.querySelector("img")?.getAttribute("src")).toBe("/orchard/people/rin.svg");
    act(() => [...details.querySelectorAll("button")].find((b) => b.textContent === "Restore original")!.click());
    expect(button.textContent).toBe("DO");
    expect(store.setState).not.toHaveBeenCalled();
    expect(store.save).not.toHaveBeenCalled();
  });

  it("decorates the answering harness without masking the actual fallback", async () => {
    resetAgentProfile({ name: "Juno", avatar: { kind: "builtin", id: "default" }, harness: "goose" });
    setLocalPicture(pictureKey(viewer, ["agent", "goose"]), "cherry");
    setLocalPicture(pictureKey(viewer, ["agent", "hermes"]), "peach");
    await act(async () => root.render(<AgentIdentityChip viewer={viewer} acpChat={false} desktop list={async () => []} go={vi.fn()} />));
    const chip = host.querySelector("button")!;
    expect(chip.getAttribute("data-harness")).toBe("hermes");
    expect(chip.getAttribute("data-chosen")).toBe("goose");
    expect(chip.querySelector("img")?.getAttribute("src")).toBe("/orchard/fruit/peach.svg");
    expect(chip.getAttribute("aria-label")).toContain("until goose is ready");
  });
});
