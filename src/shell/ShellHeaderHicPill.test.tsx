// L3-WP11 part c (lanes/L3 WP11 RED test hic_pill_only_on_agent_place): the header shows the HIC
// level a new agent session runs at, on the Agent place only, and one click opens the control
// where a change is made and recorded by the HIC engine (Settings, Agent, Switches).
// Data source (Rule 7): bridge.hic.levelGet(null) (core's hic_level_get over hic-levels.json).
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanupMounted, mount } from "../a11y/axeHarness";
import type { HicLevelView } from "../agent/hic";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const view = (level: HicLevelView["level"]): HicLevelView => ({
  sessionId: null,
  level,
  source: "setup",
  sandbox: { backend: "seatbelt", network: "proxy" },
  envelopeId: null,
  changedAtMs: null,
  loadError: null,
});

afterEach(() => {
  cleanupMounted();
  document.body.innerHTML = "";
});

const flush = () => act(async () => { await Promise.resolve(); await Promise.resolve(); });

describe("L3-WP11c: the HIC pill", () => {
  it("hic_pill_only_on_agent_place", async () => {
    const { HicPill } = await import("./ShellHeaderHicPill");
    const read = vi.fn(async () => view("2"));
    const go = vi.fn();
    await act(async () => mount(<HicPill route="node/status" read={read} go={go} />));
    await flush();
    expect(document.querySelector('[data-testid="hic-pill"]')).toBeNull();
    expect(read).not.toHaveBeenCalled();
    cleanupMounted();
    await act(async () => mount(<HicPill route="agent/chat" read={read} go={go} />));
    await flush();
    const pill = document.querySelector<HTMLButtonElement>('[data-testid="hic-pill"]');
    expect(pill?.textContent).toBe("HIC-2");
    expect(pill?.getAttribute("aria-label")).toBe("Control level HIC-2. Change it in Agent settings");
  });

  it("one_click_opens_the_control_that_records_the_change", async () => {
    const { HicPill } = await import("./ShellHeaderHicPill");
    const go = vi.fn();
    await act(async () => mount(<HicPill route="agent/work" read={async () => view("1")} go={go} />));
    await flush();
    act(() => document.querySelector<HTMLButtonElement>('[data-testid="hic-pill"]')?.click());
    expect(go).toHaveBeenCalledWith("settings/agent");
  });

  it("quarantined_reads_hic_x_and_an_unreadable_level_shows_nothing_invented", async () => {
    const { HicPill } = await import("./ShellHeaderHicPill");
    await act(async () => mount(<HicPill route="agent/chat" read={async () => view("X")} go={() => {}} />));
    await flush();
    expect(document.querySelector('[data-testid="hic-pill"]')?.textContent).toBe("HIC-X");
    cleanupMounted();
    await act(async () => mount(<HicPill route="agent/chat" read={async () => { throw new Error("no core"); }} go={() => {}} />));
    await flush();
    expect(document.querySelector('[data-testid="hic-pill"]')).toBeNull();
  });
});
