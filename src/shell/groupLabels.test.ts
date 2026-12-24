import { afterEach, describe, expect, it, vi } from "vitest";

const group = "aa".repeat(32);
const other = "bb".repeat(32);
const viewer = "test-user";

afterEach(() => {
  localStorage.clear();
  vi.resetModules();
  vi.restoreAllMocks();
});

describe("UI-03 · local display names", () => {
  it("survives restart, stays scoped by account and exact group ID, and never trumps a daemon name", async () => {
    const before = await import("./groupLabels");
    expect(before.saveGroupLabel(viewer, group, "  Orchard   lab  ")).toBe(true);
    expect(before.saveGroupLabel(viewer, other, "Field tests")).toBe(true);
    const stored = localStorage.getItem(before.GROUP_LABELS_KEY);
    expect(stored).not.toContain(viewer);
    expect(stored).not.toContain(group);
    vi.resetModules();
    const after = await import("./groupLabels");
    expect(after.groupTitle(group, "", viewer)).toContain("Orchard lab");
    expect(after.groupTitle(group, group, viewer)).toContain("Orchard lab");
    expect(after.groupTitle(group, "Daemon name", viewer)).toBe("Daemon name");
    expect(after.groupTitle(other, null, viewer)).toContain("Field tests");
    expect(after.groupTitle(group, "", "different-user")).not.toContain("Orchard lab");
    expect(after.groupTitle(group, "")).not.toContain("Orchard lab");
    after.resetGroupLabels();
    expect(after.localGroupLabel(viewer, group)).toBe("");
  });

  it("scopes a label to its network and clears both memory and storage on sign-out", async () => {
    const net = await import("./netScope");
    const names = await import("./groupLabels");
    const { clearMemberStorage } = await import("./session/sensitiveData");
    const chain = vi.spyOn(net, "currentNetKey").mockReturnValue("first-network");
    expect(names.saveGroupLabel(viewer, group, "Garden")).toBe(true);
    chain.mockReturnValue("second-network");
    expect(names.localGroupLabel(viewer, group)).toBe("");
    chain.mockReturnValue("first-network");
    expect(names.localGroupLabel(viewer, group)).toBe("Garden");
    expect(clearMemberStorage()).toBe(true);
    expect(names.localGroupLabel(viewer, group)).toBe("");
    expect(localStorage.getItem(names.GROUP_LABELS_KEY)).toBeNull();
  });

  it("keeps a saved label on storage failure and rejects invalid choices", async () => {
    const { saveGroupLabel, localGroupLabel } = await import("./groupLabels");
    expect(saveGroupLabel("", group, "private")).toBe(false);
    expect(saveGroupLabel(viewer, "", "private")).toBe(false);
    expect(saveGroupLabel(viewer, group, "A".repeat(81))).toBe(false);
    expect(saveGroupLabel(viewer, group, "Test\u202egroup")).toBe(true);
    expect(localGroupLabel(viewer, group)).toBe("Testgroup");
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw Error("quota"); });
    expect(saveGroupLabel(viewer, group, "Replacement")).toBe(false);
    expect(localGroupLabel(viewer, group)).toBe("Testgroup");
  });
});
