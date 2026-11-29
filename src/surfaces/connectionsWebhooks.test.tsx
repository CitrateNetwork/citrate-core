// L6-WP17a: Connections › Webhooks reads the saved endpoints from core (webhooks_list) and adds
// them through webhook_add. The signing secret is shown once, right after the add, and never again:
// the list carries no secret and a fresh render has none. The old local "draft" list and its
// "pending backend" flag are gone; the section says plainly that delivery is not on yet (WP17b).
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { Connections } from "./Connections";
import { bridge } from "../bridge";
import { store } from "../shell/store";
import { freshState } from "../shell/state";
import type { WebhookView } from "../bridge/lanes/l6";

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

async function mount() {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(<Connections store={store} s={freshState("p1")} />);
  });
}

const section = () => host?.querySelector('[data-testid="webhooks-section"]') as HTMLElement | null;

const SAVED: WebhookView = {
  id: "a".repeat(32),
  url: "https://ops.example.com/citrate",
  events: ["node_state"],
  createdAt: 1_764_300_000,
};

// Assembled at run time so no secret-shaped literal sits in the source.
const SECRET = ["whsec", "0123456789abcdef".repeat(4)].join("_");

describe("Connections › Webhooks", () => {
  it("no_draft_flag_when_backend_wired", async () => {
    const list = vi.spyOn(bridge.mcpCatalog, "webhooksList").mockResolvedValue([SAVED]);
    await mount();
    expect(list).toHaveBeenCalled();
    const s = section();
    expect(s).not.toBeNull();
    const text = s?.textContent ?? "";
    expect(text).toContain("https://ops.example.com/citrate");
    expect(text).toContain("node state");
    expect(text).not.toMatch(/draft/i);
    expect(text).not.toMatch(/pending backend/i);
    expect(text).not.toContain("—");
    // Honest about the half that is not here yet: endpoints are saved, nothing is sent.
    expect(s?.querySelector('[data-testid="webhooks-delivery-note"]')?.textContent).toMatch(/not sent yet/i);
  });

  it("secret_shown_once", async () => {
    const list = vi
      .spyOn(bridge.mcpCatalog, "webhooksList")
      .mockResolvedValueOnce([])
      .mockResolvedValue([SAVED]);
    const add = vi
      .spyOn(bridge.mcpCatalog, "webhookAdd")
      .mockResolvedValue({ endpoint: SAVED, secretOnce: SECRET });
    await mount();

    const input = section()?.querySelector('[data-testid="webhook-url"]') as HTMLInputElement;
    expect(input).not.toBeNull();
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input, SAVED.url);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    const addBtn = section()?.querySelector('[data-testid="webhook-add"]') as HTMLButtonElement;
    await act(async () => addBtn.click());

    expect(add).toHaveBeenCalledWith(SAVED.url, ["ceremony_outcome", "node_state", "cluster_health"]);
    expect(list).toHaveBeenCalledTimes(2);
    const shown = section()?.querySelector('[data-testid="webhook-secret-once"]');
    expect(shown?.textContent).toContain(SECRET);

    const done = section()?.querySelector('[data-testid="webhook-secret-done"]') as HTMLButtonElement;
    await act(async () => done.click());
    expect(host?.textContent).not.toContain(SECRET);
    expect(section()?.textContent).toContain(SAVED.url);

    // A fresh render reads only the list: the secret is not shown again.
    act(() => root?.unmount());
    host?.remove();
    await mount();
    expect(host?.textContent).not.toContain(SECRET);
    expect(section()?.textContent).toContain(SAVED.url);
  });
});
