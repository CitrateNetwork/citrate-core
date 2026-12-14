// L4-WP15 (AR-E6.2) with L2: the HIC control L2 hands to the chat header's hicSlot. It shows the
// level a new session runs at, read from core (bridge.hic.levelGet(null)), and opens Settings,
// Agent, Switches, where the level is changed. It never changes a level and never invents one.
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { HicChatControl, HIC_CHAT_CONTROL_ROUTE } from "./hicChatControl";
import type { HicLevel, HicLevelView } from "./hic";

(globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement | null = null;
let root: Root | null = null;
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  host = null;
  root = null;
});

const view = (level: HicLevel): HicLevelView => ({
  sessionId: null,
  level,
  source: "setup",
  sandbox: { backend: "seatbelt", network: "denied" },
  envelopeId: null,
  changedAtMs: null,
  loadError: null,
});

async function mount(read: () => Promise<HicLevelView>, go = vi.fn()) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(<HicChatControl read={read} go={go} />);
  });
  return { go, control: () => host?.querySelector<HTMLButtonElement>('[data-testid="hic-chat-control"]') ?? null };
}

describe("HicChatControl (the chat header's HIC slot)", () => {
  it("shows the level core reports and what it means", async () => {
    for (const [level, words] of [
      ["1", /every action asks you/i],
      ["2", /envelope/i],
      ["0", /observe/i],
      ["X", /stopped/i],
    ] as const) {
      const { control } = await mount(async () => view(level));
      expect(control()?.textContent).toContain(`HIC-${level}`);
      expect(control()?.textContent).toMatch(words);
      expect(control()?.getAttribute("data-level")).toBe(level);
      act(() => root?.unmount());
    }
  });

  it("hic3_does_not_claim_that_everything_runs_unasked", async () => {
    const { control } = await mount(async () => view("3"));
    expect(control()?.textContent).toMatch(/sandbox/i);
    expect(control()?.textContent).toMatch(/asks/i);
  });

  it("reads the level a new session runs at, once", async () => {
    const read = vi.fn(async () => view("2"));
    await mount(read);
    expect(read).toHaveBeenCalledTimes(1);
  });

  it("an unreadable level invents none", async () => {
    const { control } = await mount(async () => {
      throw new Error("the level store could not be read");
    });
    expect(control()?.textContent).toMatch(/could not be read/i);
    expect(control()?.textContent).not.toMatch(/HIC-[0-3X]/);
    expect(control()?.getAttribute("data-level")).toBe("");
  });

  it("opens Agent settings and changes nothing itself", async () => {
    const { control, go } = await mount(async () => view("1"));
    await act(async () => control()?.click());
    expect(go).toHaveBeenCalledWith(HIC_CHAT_CONTROL_ROUTE);
    expect(HIC_CHAT_CONTROL_ROUTE).toBe("settings/agent");
    expect(control()?.getAttribute("aria-label")).toMatch(/change it in agent settings/i);
  });

  it("renders nothing until core answers", async () => {
    const { control } = await mount(() => new Promise<HicLevelView>(() => {}));
    expect(control()).toBeNull();
  });
});
