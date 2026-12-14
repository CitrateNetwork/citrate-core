// @vitest-environment jsdom
//
// Lead decision (go-day, 2026-12-11): the membership grant follows the active network's book. The
// shipped TOK1B book has no MembershipStakeVault or CitrateMemberSBT, so there is no treasury grant:
// a member's S4 goes straight to the node, the spine marks S5 skipped, and S5 itself (a save that
// lands there) offers no grant and points to the Wallet's membership card. The grant path on a book
// that has the grant contracts stays covered in freeNodeFirst.test.tsx and settledCard.test.tsx.
import { describe, it, expect, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";

vi.mock("wagmi", async (orig) => ({
  ...(await orig<typeof import("wagmi")>()),
  useBlock: () => ({ data: undefined }),
}));

import book from "../../src-tauri/addresses/40204.json";
import { Onboarding, S4, S5, grantStepAvailable } from "./Onboarding";
import { freshState, type AppState } from "../shell/state";
import type { Store } from "../shell/store";

function at(stage: AppState["stage"], patch: Partial<AppState> = {}): AppState {
  const s = freshState("p1");
  s.stage = stage;
  s.s3 = "idle";
  return Object.assign(s, patch);
}

function spyStore() {
  return {
    walletIsLinked: vi.fn().mockReturnValue(true),
    linkWallet: vi.fn(),
    openExternal: vi.fn(),
    setState: vi.fn(),
    save: vi.fn(),
    onS5Begin: vi.fn(),
  };
}

async function mount(node: React.ReactElement) {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  await act(async () => {
    root.render(node);
  });
  return { host, root };
}

const button = (host: HTMLElement, re: RegExp) =>
  Array.from(host.querySelectorAll("button")).find((b) => re.test(b.textContent ?? ""));

describe("no treasury grant on a book without the grant contracts (the shipped TOK1B book)", () => {
  it("the shipped book has neither grant contract, so the grant step is not available", () => {
    const a = book.addresses as Record<string, string | undefined>;
    expect(a.MembershipStakeVault).toBeUndefined();
    expect(a.CitrateMemberSBT).toBeUndefined();
    expect(grantStepAvailable()).toBe(false);
  });

  it("S4: a member (checkout settled) continues to the node, not to a grant ceremony", async () => {
    const st = spyStore();
    const { host, root } = await mount(<S4 store={st as unknown as Store} s={at("s4", { s3: "settled" })} />);
    const go = button(host, /Continue/);
    expect(go?.textContent).toBe("Continue to your node");
    await act(async () => go!.click());
    expect(st.setState).toHaveBeenCalledWith({ stage: "s6" });
    expect(st.setState).not.toHaveBeenCalledWith({ stage: "s5" });
    root.unmount();
  });

  it("S4: a granted member (grant on chain from an earlier network) also continues to the node", async () => {
    const st = spyStore();
    const { host, root } = await mount(<S4 store={st as unknown as Store} s={at("s4", { hasGrant: true })} />);
    await act(async () => button(host, /Continue/)!.click());
    expect(st.setState).toHaveBeenCalledWith({ stage: "s6" });
    root.unmount();
  });

  it("S5 offers no grant, names the book's MemberSBTv2, and continues to the node", async () => {
    const st = spyStore();
    const { host, root } = await mount(<S5 store={st as unknown as Store} s={at("s5", { s3: "settled", s5: "idle" })} />);
    expect(host.querySelector('[data-testid="s5-no-grant"]')).not.toBeNull();
    expect(host.textContent).toContain("No membership grant on this network");
    expect(host.textContent).toContain("membership card in Wallet");
    expect(host.textContent).toContain((book.addresses as Record<string, string>).MemberSBTv2.slice(0, 6));
    expect(button(host, /Begin the ceremony/)).toBeUndefined();
    await act(async () => button(host, /Continue to your node/)!.click());
    expect(st.onS5Begin).not.toHaveBeenCalled();
    expect(st.setState).toHaveBeenCalledWith({ stage: "s6" });
    root.unmount();
  });

  it("the spine marks the grant step skipped once past it, even for a settled member", () => {
    const html = renderToStaticMarkup(
      <Onboarding store={new Proxy({}, { get: () => () => undefined }) as unknown as Store} s={at("s6", { s3: "settled" })} />,
    );
    const row = html.slice(html.indexOf("Membership grant") - 400, html.indexOf("Membership grant") + 200);
    expect(row).toContain("skipped");
  });
});
