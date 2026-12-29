// HERMES-TOOLS-066 (owner, 0.6.5 report): an approval Hermes (or another agent) needs is a clear card
// with Allow and Deny, not a signature ceremony. Presentation only: Deny is the same finishCer
// ("declined") and keeps the focus; Allow is the same approveCer(). A chain signature, or a
// chainless request with no agent card, keeps Decline / Approve & sign.
// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { SignatureCeremony } from "./Chrome";
import { freshState, type AppState, type CerSpec } from "./state";
import type { Store } from "./store";
import { shellRunCard, SHELL_RUN_HIC_REASON } from "../agent/approvalCards";
import type { ShellPendingView } from "../bridge/domains/agentHarness";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const SANDBOX: ShellPendingView["sandbox"] = {
  backend: "seatbelt",
  enforced: true,
  network: "denied",
  writable: ["/Users/m/Desktop", "scratch HOME (deleted after the run)"],
  readable_extra: [],
  summary: "macOS Seatbelt: no network; writes only in /Users/m/Desktop and a scratch HOME",
};

const pending: ShellPendingView = {
  id: "h1",
  callId: "text_call_1_0",
  tool: "shell_run",
  hic: "required",
  argv: ["mkdir", "-p", "/Users/m/Desktop/test-folder"],
  resolvedProgram: "/bin/mkdir",
  cwd: "/Users/m/Desktop",
  timeoutSecs: 90,
  expiresInSecs: 300,
  sandbox: SANDBOX,
};

const command: CerSpec = {
  origin: "chat agent",
  requester: "Hermes · tool shell_run",
  title: "Approve a command",
  chainless: true,
  rows: [],
  cost: "none, no chain transaction",
  sponsor: "explicit decision required",
  sponsorColor: "var(--tx-3)",
  card: shellRunCard(pending),
  hic: { reason: SHELL_RUN_HIC_REASON },
};

function withHead(head: CerSpec): AppState {
  const s = freshState("p1");
  s.queue = [head];
  s.cerPhase = "review";
  return s;
}

afterEach(() => {
  document.body.innerHTML = "";
});

describe("an agent's tool approval is an Allow / Deny card", () => {
  it("says Approval needed with Allow and Deny, Deny focused, and no signing words", () => {
    const html = renderToStaticMarkup(<SignatureCeremony store={{} as unknown as Store} s={withHead(command)} />);
    expect(html).toContain("Approval needed");
    expect(html).not.toContain("Signature ceremony");
    expect(html).not.toContain("Approve &amp; sign");
    expect(html).toMatch(/data-autofocus[^>]*data-testid="cer-deny"[^>]*>\s*Deny/);
    expect(html).toMatch(/data-testid="cer-allow"[^>]*>\s*Allow</);
    expect(html).toContain('data-testid="card-command"');
  });

  it("Allow approves and Deny declines through the same store actions", async () => {
    const store = { approveCer: vi.fn(), finishCer: vi.fn(), toast: vi.fn() } as unknown as Store;
    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    await act(async () => root.render(<SignatureCeremony store={store} s={withHead(command)} />));
    await act(async () => host.querySelector<HTMLButtonElement>('[data-testid="cer-allow"]')?.click());
    expect(store.approveCer).toHaveBeenCalledTimes(1);
    expect(store.finishCer).not.toHaveBeenCalled();
    await act(async () => host.querySelector<HTMLButtonElement>('[data-testid="cer-deny"]')?.click());
    expect(store.finishCer).toHaveBeenCalledWith("declined");
    expect(store.toast).toHaveBeenCalledWith("Denied. Nothing was run or changed.");
    act(() => root.unmount());
  });

  it("a chain signature keeps Decline and Approve & sign", () => {
    const sig: CerSpec = { ...command, chainless: false, card: undefined, hic: undefined, title: "Send SALT" };
    const html = renderToStaticMarkup(<SignatureCeremony store={{} as unknown as Store} s={withHead(sig)} />);
    expect(html).toContain("Signature ceremony");
    expect(html).toMatch(/data-testid="cer-deny"[^>]*>\s*Decline/);
    expect(html).toContain("Approve &amp; sign");
  });

  it("a chainless request with no agent card keeps Decline", () => {
    const plain: CerSpec = { ...command, card: undefined, hic: undefined };
    const html = renderToStaticMarkup(<SignatureCeremony store={{} as unknown as Store} s={withHead(plain)} />);
    expect(html).toMatch(/data-testid="cer-deny"[^>]*>\s*Decline/);
  });
});
