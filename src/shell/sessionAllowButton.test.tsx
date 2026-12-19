// 0.6.4 (owner: fewer prompts; ADR-2026-12-18-fewer-prompts): the SignatureCeremony shows "Allow for
// this session" only when the card's spec offers it (an ACP card for a local edit or read), with one
// line saying what it covers. Picking it approves this call and tells the caller, which asks core to
// grant the session. Decline stays the focused default.
// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { SignatureCeremony } from "./Chrome";
import { freshState, type AppState, type CerSpec } from "./state";
import type { Store } from "./store";
import { SESSION_ALLOW_COVERS as COVERS } from "../agent/modes/workspaceAuto";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const base: CerSpec = { origin: "chat agent", requester: "Codex · codex over ACP", title: "Approve an agent action", rows: [], cost: "none", sponsor: "explicit decision required", sponsorColor: "var(--tx-3)", chainless: true };

function withHead(head: CerSpec): AppState {
  const s = freshState("p1");
  s.queue = [head];
  s.cerPhase = "review";
  return s;
}

afterEach(() => {
  document.body.innerHTML = "";
});

describe("Allow for this session on the approval card", () => {
  it("is absent unless the spec offers it", () => {
    const html = renderToStaticMarkup(<SignatureCeremony store={{} as unknown as Store} s={withHead(base)} />);
    expect(html).not.toContain("Allow for this session");
    expect(html).not.toContain('data-testid="session-allow"');
  });

  it("shows the button and its one line, and Decline keeps the focus", () => {
    const html = renderToStaticMarkup(<SignatureCeremony store={{} as unknown as Store} s={withHead({ ...base, sessionAllow: { covers: COVERS, onPick: () => {} } })} />);
    expect(html).toContain("Allow for this session");
    expect(html).toContain('data-testid="session-allow-covers"');
    expect(html).toMatch(/data-autofocus[^>]*>\s*Decline/);
    expect(html).not.toMatch(/data-autofocus[^>]*>\s*Allow for this session/);
  });

  it("picking it tells the caller, then approves this call", async () => {
    const order: string[] = [];
    const store = { approveCer: vi.fn(() => order.push("approve")), finishCer: vi.fn(), toast: vi.fn() } as unknown as Store;
    const onPick = vi.fn(() => order.push("pick"));
    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    await act(async () => root.render(<SignatureCeremony store={store} s={withHead({ ...base, sessionAllow: { covers: COVERS, onPick } })} />));
    const btn = host.querySelector<HTMLButtonElement>('[data-testid="session-allow"]');
    expect(btn?.textContent).toBe("Allow for this session");
    expect(host.querySelector('[data-testid="session-allow-covers"]')?.textContent).toBe(COVERS);
    await act(async () => btn?.click());
    expect(order).toEqual(["pick", "approve"]);
    act(() => root.unmount());
  });
});
