// UI-03. The pinned daemon returns an empty name after JoinGroup. A member can
// choose a local display label. It never enters the creator map (which affects
// permissions), the group protocol, or the agent prompt. Sign-out clears it.
import { pictureKey } from "./orchardPreferences";
import { createSlice, type Slice } from "./slices/createSlice";
import { registerSlice } from "./slices/registry";

export const GROUP_LABELS_KEY = "citrate-core.v60.l4.group-labels";
type Labels = { labels: Record<string, string> };
let preferences: Slice<Labels> | undefined;
function local() {
  return preferences ??= registerSlice({
    id: "l4.groupLabels",
    lane: "L4",
    slice: createSlice<Labels>({ labels: {} }),
    persist: { scope: "device", keys: ["labels"], storageKey: GROUP_LABELS_KEY },
  });
}

export function readableGroupName(value: unknown, group: string): string {
  if (typeof value !== "string") return "";
  const title = value.normalize("NFC")
    .replace(/[\u0000-\u001f\u007f-\u009f\u00ad\u061c\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff]/g, "")
    .replace(/\s+/g, " ").trim();
  return title.toLowerCase() === group.toLowerCase() || [...title].length > 80 ? "" : title;
}

export function localGroupLabel(viewer: string | null | undefined, id: string): string {
  const key = pictureKey(viewer, ["group", id]);
  return key ? readableGroupName(local().get().labels?.[key], id) : "";
}

export function useLocalGroupLabel(viewer: string | null | undefined, id: string): string {
  const labels = local().use().labels;
  const key = pictureKey(viewer, ["group", id]);
  return key ? readableGroupName(labels?.[key], id) : "";
}

export function saveGroupLabel(viewer: string, id: string, value: string): boolean {
  const key = pictureKey(viewer, ["group", id]);
  const label = readableGroupName(value, id);
  if (!key || (value.trim() && !label)) return false;
  const labels: Labels["labels"] = {};
  for (const [k, v] of Object.entries(local().get().labels ?? {})) {
    if (k !== key && /^group:0x[a-f0-9]{64}$/.test(k) && typeof v === "string" && v.length <= 160) labels[k] = v;
  }
  if (label) labels[key] = label;
  // A storage failure must leave the old label visible and report a failed save.
  try { localStorage.setItem(GROUP_LABELS_KEY, JSON.stringify({ labels })); }
  catch { return false; }
  local().set({ labels });
  return true;
}

export function resetGroupLabels(): void {
  preferences?.set({ labels: {} });
}

/** Native and self-created names win. Local labels keep an ID hint so two
 *  different invites with the same name can be distinguished in the picker. */
export function groupTitle(id: string, name: unknown, viewer?: string | null): string {
  const title = readableGroupName(name, id);
  if (title) return title;
  const label = localGroupLabel(viewer, id);
  const hint = id.length > 12 ? id.slice(0, 6) + "…" + id.slice(-4) : id;
  return label ? label + " · " + hint : "Group · " + hint;
}
