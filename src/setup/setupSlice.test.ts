// L3-WP04: the setup slice holds only what the member chose (dismissed, snoozed) and which cards
// already celebrated. It is registered with the L0 slice registry in device scope; a card's
// status is never stored here.
import { beforeEach, describe, expect, it, vi } from "vitest";

const KEY = "citrate-core.v60.l3.setup";

beforeEach(() => {
  localStorage.clear();
  vi.resetModules();
});

describe("setup slice", () => {
  it("registered_in_device_scope_with_only_member_choices_persisted", async () => {
    const { registeredSlices } = await import("../shell/slices/registry");
    await import("./setupSlice");
    const reg = registeredSlices().find((r) => r.id === "l3.setup");
    expect(reg?.lane).toBe("L3");
    expect(reg?.persist).toEqual({ scope: "device", keys: ["dismissed", "snoozed", "celebrated"], storageKey: KEY });
    expect(reg?.sealed).toBeFalsy();
  });

  it("celebrates_once_and_the_ids_survive_a_relaunch", async () => {
    const first = await import("./setupSlice");
    expect(first.setupActions.takeCelebration("node-synced", "todo")).toBe(false);
    expect(first.setupActions.takeCelebration("node-synced", "done")).toBe(true);
    expect(first.setupActions.takeCelebration("node-synced", "done")).toBe(false);
    expect(JSON.parse(localStorage.getItem(KEY) ?? "{}").celebrated).toEqual(["node-synced"]);

    vi.resetModules();
    const relaunched = await import("./setupSlice");
    expect(relaunched.setupSlice.get().celebrated).toEqual(["node-synced"]);
    expect(relaunched.setupActions.takeCelebration("node-synced", "done")).toBe(false);
  });

  it("offers_are_not_persisted", async () => {
    const { setupSlice } = await import("./setupSlice");
    setupSlice.set({ offers: [{ id: "connect-accounts", reason: "x", at: 1 }] });
    expect(JSON.parse(localStorage.getItem(KEY) ?? "{}").offers).toBeUndefined();
  });

  it("dismiss_and_snooze", async () => {
    const { setupActions, setupSlice } = await import("./setupSlice");
    setupActions.dismiss("join-group");
    setupActions.dismiss("join-group");
    expect(setupSlice.get().dismissed).toEqual(["join-group"]);
    expect(setupActions.isDismissed("join-group")).toBe(true);
    setupActions.snooze("link-machine", 5_000);
    expect(setupActions.isSnoozed("link-machine", 4_999)).toBe(true);
    expect(setupActions.isSnoozed("link-machine", 5_000)).toBe(false);
    expect(setupActions.isSnoozed("node-synced", 0)).toBe(false);
    setupActions.restore("join-group");
    expect(setupActions.isDismissed("join-group")).toBe(false);
  });

  it("a_tampered_saved_entry_keeps_only_well_formed_values", async () => {
    localStorage.setItem(
      KEY,
      JSON.stringify({ dismissed: ["join-group", 3, null, "Bad Id"], snoozed: { "link-machine": 9, "x-y": "soon", __proto__: 1 }, celebrated: ["node-synced", {}] }),
    );
    const { setupSlice } = await import("./setupSlice");
    expect(setupSlice.get().dismissed).toEqual(["join-group"]);
    expect(setupSlice.get().snoozed).toEqual({ "link-machine": 9 });
    expect(setupSlice.get().celebrated).toEqual(["node-synced"]);
  });
});
