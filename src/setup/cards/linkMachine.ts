// =====================================================================
// citrate-core: setup card "link-machine" (L3-WP05, lanes/L3 section L3-WP05 table)
//
// Done when at least one machine is linked to your membership. Data source (Rule 7): core's
// `device_links` (src-tauri/src/device_link.rs: this machine's device address and the device links
// it knows, minus the revoked ones), read through `bridge.cluster.myDevices` into the memory slice
// `l3.linkMachine` (refreshLinkMachine; App.tsx reads it once the shell mounts). The read never
// mints a key. Not read yet, or unreadable, is said as such, never as "no machines".
// =====================================================================
import { bridge, isUnavailable } from "../../bridge";
import type { DeviceLinks } from "../../bridge/domains";
import { createSlice } from "../../shell/slices/createSlice";
import { registerSlice } from "../../shell/slices/registry";
import type { CardProgress, SetupCardDef } from "../types";

export const LINK_MACHINE_SLICE_ID = "l3.linkMachine";

export interface LinkMachineState {
  devices: DeviceLinks | null;
  /** Why the links could not be read, in UI words. */
  error: string | null;
  readAt: number | null;
}

export const linkMachineSlice = registerSlice({
  id: LINK_MACHINE_SLICE_ID,
  lane: "L3",
  slice: createSlice<LinkMachineState>({ devices: null, error: null, readAt: null }),
});

export const LINK_MACHINE_SOURCE = "core's device links (device_links)";

const UNREADABLE = "Your linked machines could not be read.";

const at = (status: CardProgress["status"], detail: string): CardProgress => ({ status, detail, source: LINK_MACHINE_SOURCE, pct: null });

/** The live (not revoked) links in a well-formed answer, or null when it is malformed. */
export function liveLinkCount(d: unknown): number | null {
  const o = d as Partial<DeviceLinks> | null;
  if (!o || typeof o !== "object" || !Array.isArray(o.links) || !Array.isArray(o.revoked)) return null;
  const revoked = new Set(o.revoked.filter((r): r is string => typeof r === "string"));
  const devices = new Set<string>();
  for (const l of o.links) {
    const device = (l as { device?: unknown } | null)?.device;
    if (typeof device !== "string") return null;
    if (!revoked.has(device)) devices.add(device);
  }
  return devices.size;
}

/** Read the device links from core into the slice. Never throws, never mints a key. */
export async function refreshLinkMachine(now: number = Date.now()): Promise<void> {
  try {
    const devices = await bridge.cluster.myDevices();
    linkMachineSlice.set({ devices, error: liveLinkCount(devices) === null ? UNREADABLE : null, readAt: now });
  } catch (e) {
    const error = isUnavailable(e) ? "This build cannot read linked machines (it has no device link store)." : UNREADABLE;
    linkMachineSlice.set({ devices: null, error, readAt: now });
  }
}

export const linkMachineCard: SetupCardDef = {
  id: "link-machine",
  setup: "network",
  ownerLane: "L3",
  eyebrow: "Machines",
  title: "Link a machine",
  why: "Your other computers work for you under the same membership.",
  teach: { changes: "A machine you link gets its own device key, which your membership approves. You can remove it any time." },
  order: 50,
  agentOfferable: true,
  progress: ({ slices }) => {
    const st = slices[LINK_MACHINE_SLICE_ID] as Partial<LinkMachineState> | undefined;
    if (!st || typeof st !== "object") return at("unavailable", UNREADABLE);
    if (st.readAt == null) return at("unavailable", "Your linked machines have not been read yet.");
    if (typeof st.error === "string" && st.error) return at("unavailable", st.error);
    const n = liveLinkCount(st.devices);
    if (n === null) return at("unavailable", UNREADABLE);
    if (n === 0) return at("todo", "No machine is linked to your membership yet.");
    return at("done", n === 1 ? "1 machine is linked to your membership." : `${n} machines are linked to your membership.`);
  },
  action: { kind: "route", label: "Open machines", route: "node/machines" },
};
