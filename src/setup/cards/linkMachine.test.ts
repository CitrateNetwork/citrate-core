// L3-WP05 card "link-machine": done when at least one machine is linked to your membership.
// Data source (Rule 7): core's `device_links` (src-tauri/src/device_link.rs), read through
// `bridge.cluster.myDevices` into the memory slice `l3.linkMachine` (refreshLinkMachine).
import { afterEach, describe, expect, it, vi } from "vitest";
import { bridge, Unavailable } from "../../bridge";
import type { DeviceLinks } from "../../bridge/domains";
import { freshState, type AppState } from "../../shell/state";
import { LINK_MACHINE_SLICE_ID, linkMachineCard, linkMachineSlice, refreshLinkMachine } from "./linkMachine";

const link = (device: string, index: number, thisDevice = false) => ({ device, member: "m1", wallet: "w1", index, label: `Machine ${index}`, issuedAt: 1, thisDevice });
const links = (patch: Partial<DeviceLinks> = {}): DeviceLinks => ({ thisDevice: null, links: [], revoked: [], ...patch });
const ctx = (slice: unknown) => ({ s: freshState("p1") as AppState, slices: slice === undefined ? {} : { [LINK_MACHINE_SLICE_ID]: slice as object }, now: 1_000 });
const read = (devices: DeviceLinks | null, error: string | null = null) => ({ devices, error, readAt: 900 });

afterEach(() => {
  vi.restoreAllMocks();
  linkMachineSlice.set({ devices: null, error: null, readAt: null });
});

describe("link-machine card", () => {
  it("todo_when_source_empty", () => {
    const p = linkMachineCard.progress(ctx(read(links())));
    expect(p.status).toBe("todo");
    expect(p.detail).toMatch(/No machine is linked/);
    expect(p.source).toMatch(/device_links/);
    expect(p.pct).toBeNull();
  });

  it("done_only_from_source", () => {
    const one = linkMachineCard.progress(ctx(read(links({ thisDevice: "d1", links: [link("d1", 0, true)] }))));
    expect(one.status).toBe("done");
    expect(one.detail).toMatch(/1 machine is linked/);
    const two = linkMachineCard.progress(ctx(read(links({ links: [link("d1", 0), link("d2", 1)] }))));
    expect(two.detail).toMatch(/2 machines are linked/);
  });

  it("revoked_links_do_not_count", () => {
    const p = linkMachineCard.progress(ctx(read(links({ links: [link("d1", 0)], revoked: ["d1"] }))));
    expect(p.status).toBe("todo");
  });

  it("unavailable_when_source_errors", () => {
    const p = linkMachineCard.progress(ctx(read(null, "Your linked machines could not be read.")));
    expect(p.status).toBe("unavailable");
    expect(p.detail).toMatch(/could not be read/);
  });

  it("unread_is_not_no_machines", () => {
    const p = linkMachineCard.progress(ctx({ devices: null, error: null, readAt: null }));
    expect(p.status).toBe("unavailable");
    expect(p.detail).toMatch(/not been read yet/);
  });

  it("revert_check_source_removed_reads_unavailable", () => {
    expect(linkMachineCard.progress(ctx(undefined)).status).toBe("unavailable");
    // A malformed answer is never read as "no machines".
    expect(linkMachineCard.progress(ctx(read({ links: "x" } as unknown as DeviceLinks))).status).toBe("unavailable");
  });

  it("opens_machines", () => {
    expect(linkMachineCard.action).toMatchObject({ kind: "route", route: "node/machines" });
    expect(linkMachineCard.setup).toBe("network");
    expect(linkMachineCard.ownerLane).toBe("L3");
  });

  it("refresh_reads_device_links_from_core_and_never_mints", async () => {
    const get = vi.spyOn(bridge.cluster, "myDevices").mockResolvedValue(links({ links: [link("d1", 0)] }));
    const mint = vi.spyOn(bridge.cluster, "linkDeviceRequest");
    await refreshLinkMachine(5);
    expect(get).toHaveBeenCalledTimes(1);
    expect(mint).not.toHaveBeenCalled();
    expect(linkMachineSlice.get()).toMatchObject({ error: null, readAt: 5 });
    expect(linkMachineCard.progress(ctx(linkMachineSlice.get())).status).toBe("done");
  });

  it("refresh_failure_reads_unavailable_with_the_reason", async () => {
    vi.spyOn(bridge.cluster, "myDevices").mockRejectedValue(new Error("keyring locked"));
    await refreshLinkMachine(6);
    const p = linkMachineCard.progress(ctx(linkMachineSlice.get()));
    expect(p.status).toBe("unavailable");
    expect(p.detail).toMatch(/could not be read/);
    vi.spyOn(bridge.cluster, "myDevices").mockRejectedValue(new Unavailable("cluster", "myDevices"));
    await refreshLinkMachine(7);
    expect(linkMachineCard.progress(ctx(linkMachineSlice.get())).detail).toMatch(/This build/);
  });
});
