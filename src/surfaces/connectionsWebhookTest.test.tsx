// L6-WP17c: Connections › Webhooks gets a Test button per endpoint (webhook_test: one signed ping,
// sent now) and the delivery log (webhook_deliveries). The result and the log show core's status
// and reason as given; nothing shows a secret, and the note still says events are not sent.
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { Connections } from "./Connections";
import { bridge } from "../bridge";
import { store } from "../shell/store";
import { freshState } from "../shell/state";
import type { WebhookDelivery, WebhookView } from "../bridge/lanes/l6";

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

const OK: WebhookDelivery = {
  id: "1".repeat(32),
  endpointId: SAVED.id,
  event: "ping",
  at: 1_764_300_100,
  attempts: 1,
  ok: true,
  status: 204,
  error: null,
};

const FAILED: WebhookDelivery = {
  id: "2".repeat(32),
  endpointId: SAVED.id,
  event: "ping",
  at: 1_764_300_200,
  attempts: 4,
  ok: false,
  status: 503,
  error: "the endpoint answered 503",
};

describe("Connections › Webhooks › Test and delivery log", () => {
  it("test_click_sends_one_ping_and_shows_the_result", async () => {
    vi.spyOn(bridge.mcpCatalog, "webhooksList").mockResolvedValue([SAVED]);
    const log = vi
      .spyOn(bridge.mcpCatalog, "webhookDeliveries")
      .mockResolvedValueOnce([])
      .mockResolvedValue([OK]);
    const test = vi.spyOn(bridge.mcpCatalog, "webhookTest").mockResolvedValue(OK);
    await mount();
    const btn = section()?.querySelector(`[data-testid="webhook-test-${SAVED.id}"]`) as HTMLButtonElement;
    expect(btn).not.toBeNull();
    await act(async () => btn.click());
    expect(test).toHaveBeenCalledTimes(1);
    expect(test).toHaveBeenCalledWith(SAVED.id);
    expect(log).toHaveBeenCalledTimes(2);
    const row = section()?.querySelector('[data-testid="webhook-deliveries"]')?.textContent ?? "";
    expect(row).toContain("delivered");
    expect(row).toContain("204");
    // Automatic events are still off, and the note says so.
    expect(section()?.querySelector('[data-testid="webhooks-delivery-note"]')?.textContent).toMatch(/not sent yet/i);
  });

  it("a_failed_delivery_shows_core_reason_and_attempts", async () => {
    vi.spyOn(bridge.mcpCatalog, "webhooksList").mockResolvedValue([SAVED]);
    vi.spyOn(bridge.mcpCatalog, "webhookDeliveries").mockResolvedValue([FAILED, OK]);
    await mount();
    const text = section()?.querySelector('[data-testid="webhook-deliveries"]')?.textContent ?? "";
    expect(text).toContain("the endpoint answered 503");
    expect(text).toContain("4 attempts");
    expect(text).toContain("not delivered");
    expect(text).not.toMatch(/whsec_/);
    expect(text).not.toContain("—");
  });

  it("a_test_that_core_refuses_is_reported_not_logged_as_sent", async () => {
    vi.spyOn(bridge.mcpCatalog, "webhooksList").mockResolvedValue([SAVED]);
    vi.spyOn(bridge.mcpCatalog, "webhookDeliveries").mockResolvedValue([]);
    vi.spyOn(bridge.mcpCatalog, "webhookTest").mockRejectedValue(new Error("no such webhook endpoint"));
    const toast = vi.spyOn(store, "toast");
    await mount();
    const btn = section()?.querySelector(`[data-testid="webhook-test-${SAVED.id}"]`) as HTMLButtonElement;
    await act(async () => btn.click());
    expect(toast).toHaveBeenCalledWith("The test was not sent: no such webhook endpoint");
    expect(section()?.querySelector('[data-testid="webhook-deliveries"]')?.textContent ?? "").not.toContain("delivered");
  });
});
