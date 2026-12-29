// Data source: an explicit visual choice on this device. Only opaque scope keys and
// allowlisted asset ids or Core avatar-store digests enter the L3 preference slice.
import { keccak256, toBytes } from "viem";
import { flag } from "./flags";
import { currentNetKey } from "./netScope";
import { createSlice, type Slice } from "./slices/createSlice";
import { registerSlice } from "./slices/registry";

export const ORCHARD_STORAGE_KEY = "citrate-core.v60.l3.orchard-pictures";
export const FRUIT = ["lemon", "orange", "lime", "grapefruit", "pear", "apple", "cherry", "peach", "plum", "blueberry", "strawberry", "grape"] as const;
export const PEOPLE = ["mila", "teo", "noa", "dev", "ellis", "rin"] as const;
export const SCENES = ["1", "2", "3", "4", "5", "6"] as const;
export const SCENE_NAMES = ["Orange grove", "Apple harvest", "Apricot farm", "Olive terraces", "Blueberry hill", "Plum orchard"] as const;
export type Fruit = typeof FRUIT[number];
type Preset = Fruit | typeof SCENES[number] | typeof PEOPLE[number];
export type Picture = Preset | `file:${string}`;
type Subject = ["account"] | ["agent", string] | ["group", string] | ["member", string, string];
export type PictureKey = `${Subject[0]}:0x${string}`;
const KEY = /^(?:account|agent|group|member):0x[a-f0-9]{64}$/;
type Preferences = { pictures: Record<string, Picture> };

export function pictureKey(viewer: string | null | undefined, target: Subject): PictureKey | null {
  if (!flag("ORCHARD_UI") || typeof viewer !== "string" || !viewer.trim()) return null;
  if (target.some((part) => typeof part !== "string" || !part.trim())) return null;
  // A private label follows the stable group and roster address, never a name,
  // current role or a sender's self-asserted display text.
  if (target[0] === "member") {
    if (!/^0x[a-f0-9]{40}$/i.test(target[2])) return null;
    target = ["member", target[1], target[2].toLowerCase()];
  }
  const digest = keccak256(toBytes(JSON.stringify(["orchard-v1", currentNetKey(), viewer, ...target])));
  return `${target[0]}:${digest}`;
}

export function presetsFor(key: string): readonly Preset[] {
  if (key.startsWith("group:")) return SCENES;
  if (key.startsWith("agent:")) return FRUIT;
  if (key.startsWith("member:") || key.startsWith("account:")) return PEOPLE;
  return [];
}

export function safePicture(key: string, value: unknown): value is Picture {
  return KEY.test(key) && typeof value === "string" &&
    ((presetsFor(key) as readonly string[]).includes(value) || /^file:[a-f0-9]{64}$/.test(value));
}

let preferences: Slice<Preferences> | undefined;
function local() {
  return preferences ??= registerSlice({
    id: "l3.orchardPictures",
    lane: "L3",
    slice: createSlice<Preferences>({ pictures: {} }),
    persist: { scope: "device", keys: ["pictures"], storageKey: ORCHARD_STORAGE_KEY },
  });
}

/** Only mounted for an enabled build and a signed-in subject. */
export function useLocalPicture(key: PictureKey): Picture | null {
  const value = local().use().pictures[key];
  return safePicture(key, value) ? value : null;
}

/** File references must come from a reviewed Core avatarSave result. No URLs or image bytes. */
export function setLocalPicture(key: PictureKey | null, picture: Picture | null): boolean {
  if (!flag("ORCHARD_UI") || !key || !KEY.test(key)) return false;
  if (picture !== null && !safePicture(key, picture)) return false;
  const slice = local();
  const clean: Preferences["pictures"] = {};
  for (const [k, v] of Object.entries(slice.get().pictures)) {
    if (k !== key && safePicture(k, v)) clean[k] = v;
  }
  if (picture !== null) clean[key] = picture;
  // The registry ignores failed writes. Commit first so a failed choice leaves
  // the previously saved picture selected, including after a reload.
  try {
    localStorage.setItem(ORCHARD_STORAGE_KEY, JSON.stringify({ pictures: clean }));
  } catch {
    return false;
  }
  slice.set({ pictures: clean });
  return true;
}

// A late desktop save must never re-create preferences after the session was cleared.
let session = 0;
export const pictureSession = () => session;
export function resetLocalPictures(): void {
  session++;
  preferences?.set({ pictures: {} });
}
