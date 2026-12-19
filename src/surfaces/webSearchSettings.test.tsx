// HUP-S5.2 / S5.3 (Rule 1 display honesty): the "Web search & decisions" Settings card.
import { describe, it, expect, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { DEFAULT_WEB_SETTINGS, type HermesWebStatus, type WebSettingsIo } from "../agent/webSearch";
import { WebSearchSettings } from "./WebSearchSettings";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function status(over: Partial<HermesWebStatus> = {}): HermesWebStatus {
  return {
    settings: DEFAULT_WEB_SETTINGS,
    managedChromium: null,
    searxngFound: false,
    jinaKeyFileFound: false,
    jevKeyFileFound: false,
    notices: [],
    appliesOnRestart: true,
    ...over,
  };
}

async function mount(io: WebSettingsIo): Promise<{ host: HTMLDivElement; root: Root }> {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  await act(async () => {
    root.render(<WebSearchSettings io={io} />);
  });
  return { host, root };
}
const q = <T extends Element = HTMLElement>(host: HTMLElement, id: string) => host.querySelector(`[data-testid="${id}"]`) as T | null;
async function click(el: Element | null) {
  expect(el).toBeTruthy();
  await act(async () => {
    (el as HTMLElement).click();
  });
}
async function type(el: Element | null, value: string) {
  expect(el).toBeTruthy();
  const node = el as HTMLInputElement | HTMLTextAreaElement;
  const proto = node instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
  const setter = Object.getOwnPropertyDescriptor(proto, "value")?.set;
  await act(async () => {
    setter?.call(node, value);
    node.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

function tauriIo(initial: HermesWebStatus) {
  const calls: { cmd: string; args?: Record<string, unknown> }[] = [];
  const invoke = vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
    calls.push({ cmd, args });
    if (cmd === "hermes_web_settings_get") return initial;
    const settings = (args?.settings ?? DEFAULT_WEB_SETTINGS) as HermesWebStatus["settings"];
    return status({ settings, notices: settings.jevEnabled ? ["Jev (TypeSafe) is on, but no key file was found, so it stays off and every decision stays local."] : [] });
  });
  return { io: { mode: "tauri", invoke: invoke as WebSettingsIo["invoke"] } as WebSettingsIo, calls };
}

describe("WebSearchSettings", () => {
  it("in the browser preview it says it is desktop-only, shows defaults, and calls nothing", async () => {
    const invoke = vi.fn();
    const { host, root } = await mount({ mode: "sim", invoke: invoke as WebSettingsIo["invoke"] });
    expect(q(host, "web-settings-preview")?.textContent).toContain("desktop-only");
    expect(q<HTMLInputElement>(host, "web-search-toggle")?.checked).toBe(false);
    expect(q<HTMLInputElement>(host, "web-search-toggle")?.disabled).toBe(true);
    expect(q<HTMLInputElement>(host, "reader-local")?.checked).toBe(true);
    expect(q<HTMLInputElement>(host, "jev-toggle")?.checked).toBe(false);
    expect(invoke).not.toHaveBeenCalled();
    act(() => root.unmount());
  });

  it("defaults are off and local, and say nothing leaves the machine", async () => {
    const { io } = tauriIo(status());
    const { host, root } = await mount(io);
    expect(q<HTMLInputElement>(host, "web-search-toggle")?.checked).toBe(false);
    expect(q<HTMLInputElement>(host, "browser-toggle")?.checked).toBe(false);
    expect(q(host, "browser-state")?.textContent).toContain("not installed yet");
    expect(q(host, "web-local-only")).toBeTruthy();
    expect(q(host, "searxng-state")?.textContent).toContain("not installed");
    expect(q(host, "jina-notice")).toBeNull();
    expect(q(host, "jev-notice")).toBeNull();
    act(() => root.unmount());
  });

  it("choosing the Jina reader shows the third-party notice before anything is saved", async () => {
    const { io, calls } = tauriIo(status());
    const { host, root } = await mount(io);
    await click(q(host, "web-search-toggle"));
    await click(q(host, "reader-jina"));
    expect(q(host, "jina-notice")?.textContent).toContain("r.jina.ai");
    expect(q(host, "web-local-only")).toBeNull();
    expect(calls.filter((c) => c.cmd === "hermes_web_settings_set")).toHaveLength(0);
    act(() => root.unmount());
  });

  it("Jev shows its egress notice and the pending custody note, refuses bad sites, and saves good ones", async () => {
    const { io, calls } = tauriIo(status());
    const { host, root } = await mount(io);
    await click(q(host, "jev-toggle"));
    expect(q(host, "jev-notice")?.textContent).toContain("TypeSafe");
    expect(q(host, "jev-key-custody")?.textContent).toContain("pending owner sign-off");
    await type(q(host, "jev-origins"), "http://shop.example");
    expect(q(host, "jev-origins-bad")?.textContent).toContain("http://shop.example");
    expect(q<HTMLButtonElement>(host, "web-save")?.disabled).toBe(true);
    await type(q(host, "jev-origins"), "https://Shop.Example/\nhttps://docs.example");
    expect(q(host, "jev-origins-bad")).toBeNull();
    await click(q(host, "web-save"));
    const set = calls.filter((c) => c.cmd === "hermes_web_settings_set");
    expect(set).toHaveLength(1);
    const sent = set[0].args?.settings as HermesWebStatus["settings"];
    expect(sent.jevEnabled).toBe(true);
    expect(sent.jevOrigins).toEqual(["https://shop.example", "https://docs.example"]);
    expect(sent.searchEnabled).toBe(false);
    expect(q(host, "web-notices")?.textContent).toContain("stays off");
    act(() => root.unmount());
  });

  it("the browser switch is saved on its own and says where the browser comes from", async () => {
    const { io, calls } = tauriIo(status());
    const { host, root } = await mount(io);
    const toggle = q<HTMLInputElement>(host, "browser-toggle");
    expect(toggle?.disabled).toBe(false);
    expect(toggle?.getAttribute("type")).toBe("checkbox");
    expect(toggle?.closest("label")?.textContent).toContain("its own browser");
    await click(toggle);
    expect(calls.filter((c) => c.cmd === "hermes_web_settings_set")).toHaveLength(0);
    expect(q(host, "web-local-only")).toBeTruthy();
    await click(q(host, "web-save"));
    const set = calls.filter((c) => c.cmd === "hermes_web_settings_set");
    expect(set).toHaveLength(1);
    const sent = set[0].args?.settings as HermesWebStatus["settings"];
    expect(sent.browserEnabled).toBe(true);
    expect(sent.searchEnabled).toBe(false);
    expect(sent.jevEnabled).toBe(false);
    act(() => root.unmount());
    const installed = tauriIo(status({ managedChromium: "/data/components/chromium/154/chrome" }));
    const m = await mount(installed.io);
    expect(q(m.host, "browser-state")?.textContent).toContain("installed and will be used");
    act(() => m.root.unmount());
  });

  it("Save re-reads the saved settings and writes only the fields changed in the form (another writer's change is kept)", async () => {
    // One saved settings object, as in core: this form and any other writer read and replace it.
    let saved: HermesWebStatus = status({ settings: { ...DEFAULT_WEB_SETTINGS, searchEnabled: true } });
    const calls: { cmd: string; args?: Record<string, unknown> }[] = [];
    const io: WebSettingsIo = {
      mode: "tauri",
      invoke: (async (cmd: string, args?: Record<string, unknown>) => {
        calls.push({ cmd, args });
        if (cmd === "hermes_web_settings_set") saved = { ...saved, settings: args?.settings as HermesWebStatus["settings"] };
        return saved;
      }) as WebSettingsIo["invoke"],
    };
    const { host, root } = await mount(io);
    expect(q<HTMLInputElement>(host, "web-search-toggle")?.checked).toBe(true);
    // Someone else (Hermes › Controls) turns web search off after the form loaded.
    saved = { ...saved, settings: { ...saved.settings, searchEnabled: false } };
    await click(q(host, "browser-toggle"));
    await click(q(host, "web-save"));
    const cmds = calls.map((c) => c.cmd);
    expect(cmds.slice(-2)).toEqual(["hermes_web_settings_get", "hermes_web_settings_set"]);
    expect(saved.settings).toEqual({ ...DEFAULT_WEB_SETTINGS, browserEnabled: true, searchEnabled: false });
    // The form shows what core answered, including the other writer's change.
    expect(q<HTMLInputElement>(host, "web-search-toggle")?.checked).toBe(false);
    expect(q<HTMLInputElement>(host, "browser-toggle")?.checked).toBe(true);
    act(() => root.unmount());
  });

  it("Save with a failed re-read writes nothing and reports the error", async () => {
    let fail = false;
    const calls: string[] = [];
    const io: WebSettingsIo = {
      mode: "tauri",
      invoke: (async (cmd: string, args?: Record<string, unknown>) => {
        calls.push(cmd);
        if (cmd === "hermes_web_settings_get" && fail) throw new Error("core went away");
        return status(args?.settings ? { settings: args.settings as HermesWebStatus["settings"] } : {});
      }) as WebSettingsIo["invoke"],
    };
    const { host, root } = await mount(io);
    fail = true;
    await click(q(host, "browser-toggle"));
    await click(q(host, "web-save"));
    expect(calls).not.toContain("hermes_web_settings_set");
    expect(q(host, "web-error")?.textContent).toContain("core went away");
    act(() => root.unmount());
  });

  // K2 (owner 2026-10-19): Jev is a remote service and Local model only does not block it.
  it("Jev says it uses a remote service (TypeSafe Jev), and with Local model only on notes that it does not apply", async () => {
    const { io } = tauriIo(status({ settings: { ...DEFAULT_WEB_SETTINGS, jevEnabled: true } }));
    const { host, root } = await mount(io);
    expect(q(host, "jev-remote")?.textContent).toBe("Uses a remote service (TypeSafe Jev).");
    expect(q(host, "jev-local-only-note")).toBeNull();
    act(() => root.unmount());
    const h2 = document.createElement("div");
    document.body.appendChild(h2);
    const r2 = createRoot(h2);
    await act(async () => {
      r2.render(<WebSearchSettings io={io} localOnly />);
    });
    expect(q(h2, "jev-local-only-note")?.textContent).toContain("Local model only does not apply to TypeSafe Jev");
    act(() => r2.unmount());
  });

  it("the browser switch is disabled in the browser preview", async () => {
    const invoke = vi.fn();
    const { host, root } = await mount({ mode: "sim", invoke: invoke as WebSettingsIo["invoke"] });
    expect(q<HTMLInputElement>(host, "browser-toggle")?.disabled).toBe(true);
    expect(q<HTMLInputElement>(host, "browser-toggle")?.checked).toBe(false);
    act(() => root.unmount());
  });

  it("flags a relative SearXNG path and reports a load error honestly", async () => {
    const { io } = tauriIo(status({ loadError: "the web settings file is not valid; defaults are in use" }));
    const { host, root } = await mount(io);
    expect(q(host, "web-settings-load-error")?.textContent).toContain("defaults are in use");
    await type(q(host, "searxng-path"), "searxng-run");
    expect(q(host, "searxng-path-bad")).toBeTruthy();
    act(() => root.unmount());
  });

  it("uses no em-dashes in member-facing text", async () => {
    const { io } = tauriIo(status());
    const { host, root } = await mount(io);
    await click(q(host, "browser-toggle"));
    await click(q(host, "web-search-toggle"));
    await click(q(host, "reader-jina"));
    await click(q(host, "jev-toggle"));
    expect(host.textContent ?? "").not.toContain("—");
    act(() => root.unmount());
  });

  it("0.6.4: while core sets SearXNG up, the card says so and offers Retry after a failure", async () => {
    const installing = status({
      settings: { ...DEFAULT_WEB_SETTINGS, searchEnabled: true },
      searxngSetup: { schema: 1, state: "installing", stage: "downloading", doneBytes: 30_000_000, totalBytes: 75_000_000, detail: "Setting up web search on this computer, about a minute.", attempt: 1, updatedAt: 1 },
    });
    const a = tauriIo(installing);
    const one = await mount(a.io);
    expect(q(one.host, "searxng-state")?.textContent).toBe("Setting up web search on this computer: downloading 30 of 75 MB from the upstream projects.");
    expect(q(one.host, "searxng-retry")).toBeNull();
    act(() => one.root.unmount());

    const sentence = "Web search could not be set up yet: a download did not finish (no internet connection, or the server did not answer). Core tries again in a minute, or press Retry in Settings, Web search.";
    const failed = status({
      settings: { ...DEFAULT_WEB_SETTINGS, searchEnabled: true },
      searxngSetup: { schema: 1, state: "failed", doneBytes: 0, totalBytes: 75_000_000, detail: sentence, attempt: 1, updatedAt: 1, nextRetryAt: 61 },
    });
    const b = tauriIo(failed);
    const two = await mount(b.io);
    expect(q(two.host, "searxng-state")?.textContent).toBe(sentence);
    await click(q(two.host, "searxng-retry"));
    expect(b.calls.some((c) => c.cmd === "components_update" && c.args?.name === "searxng")).toBe(true);
    act(() => two.root.unmount());
  });

  it("lead decision 3: where Core cannot set SearXNG up (Windows), the search switch is hidden and says why", async () => {
    const why = "Web search is not available on Windows yet: its private search program has not passed its checks there. You can still point to a SearXNG program of your own below.";
    const a = tauriIo(status({ searchUnavailable: why }));
    const { host, root } = await mount(a.io);
    expect(q(host, "web-search-toggle")).toBeNull();
    expect(q(host, "web-search-unavailable")?.textContent).toBe(why);
    expect(q(host, "searxng-path")).toBeTruthy();
    act(() => root.unmount());
  });
});
