// L3-WP11: the sync chip in the shell header. Same source and words as the sidebar's node line
// (syncLine over syncProgress, nodeLabel over node): never a percentage, never a height that was not
// read. It opens Node Status, and its title names the data source (Rule 7).
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { axeFindings, cleanupMounted, mount } from "../a11y/axeHarness";
import { freshState, type AppState } from "./state";
import { SYNC_SOURCE, type SyncProgress } from "./syncProgress";
import { SyncChip } from "./ShellHeaderSyncChip";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const go = vi.fn();
const at = (patch: Partial<AppState>): AppState => ({ ...freshState("p1"), stage: "done", ...patch });
const syncing: SyncProgress = { kind: "syncing", local: 100_000, head: 112_340, behind: 12_340, phase: "catching-up", rate: 41.1, etaSec: 300 } as SyncProgress;

afterEach(() => {
  cleanupMounted();
  go.mockReset();
});

const chip = (s: AppState) => mount(<SyncChip s={s} go={go} />).host.querySelector<HTMLButtonElement>("button");

describe("SyncChip", () => {
  it("sync_chip_uses_syncLine_never_percent_without_measure", () => {
    const b = chip(at({ node: "syncing", syncProgress: syncing }));
    expect(b?.textContent).toContain("12,340 blocks behind");
    expect(b?.textContent).not.toMatch(/%/);
    expect(b?.title).toBe(SYNC_SOURCE);
  });

  it("an_unread_height_is_a_dash_not_zero", () => {
    expect(chip(at({ node: "synced", height: 0 }))?.textContent).toBe("synced · —");
    expect(chip(at({ node: "synced", height: 81_234 }))?.textContent).toBe("synced · 81,234");
  });

  it("node_off_and_paused_say_so", () => {
    expect(chip(at({ node: "off" }))?.textContent).toBe("node off");
    expect(chip(at({ node: "paused", height: 5 }))?.textContent).toBe("paused · 5");
  });

  it("opens_node_status_and_has_no_axe_violations", async () => {
    const m = mount(<SyncChip s={at({ node: "syncing", syncProgress: syncing })} go={go} />);
    const b = m.host.querySelector<HTMLButtonElement>("button");
    expect(b?.getAttribute("aria-label")).toMatch(/^Node: /);
    act(() => b?.click());
    expect(go).toHaveBeenCalledWith("node/status");
    expect(await axeFindings(m.host)).toEqual([]);
  });
});
