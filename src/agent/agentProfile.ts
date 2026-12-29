// =====================================================================
// citrate-core: the member's agent profile (L1-WP20 part a, planset v060 lanes/L1_AGENT_RUNTIME.md)
//
// The member names their agent and picks an avatar; the Agent place label (L3, E13) and the chat
// header (L4) read the name from here through agentPlaceLabel(); the harness (L1-WP20 part b) is
// the agent runtime chat runs over ACP, Hermes by default. The profile is an L1 slice kept on this device
// (citrate-core.v60.l1.agent-profile). Every read is checked, so a saved value that is not a valid
// profile reads as the default, never as raw text.
//
// The harness picker lists core's agent_runtimes_list (L1-WP20b, setAgentHarness keeps only a
// runnable one). The avatar file store is core's (`<app data>/agent/avatar/<sha256>`, L1-WP20c,
// bridge.acp.avatarSave/avatarRead); keepAgentAvatar checks a picture here first, then keeps only
// the name core answered. checkAvatarFile is the same check core applies before it keeps a file.
//
// Data source (Rule 7): the member's own input, kept in the slice above; avatar files in core.
// =====================================================================
import { createSlice } from "../shell/slices/createSlice";
import { registerSlice } from "../shell/slices/registry";

export type AgentAvatar = { kind: "builtin"; id: string } | { kind: "file"; sha256: string };

export interface AgentProfile {
  name: string;
  avatar: AgentAvatar;
  /** The agent runtime that answers chat over ACP (an agents-lock id; "hermes" by default). Set
   *  only to a harness core lists as runnable (setAgentHarness); chat falls back to the HTTP Hermes
   *  loop when the stored one does not run in this build (src/shell/actions/l1/acpChat.ts). */
  harness: string;
}

export const DEFAULT_AGENT_NAME = "Agent";
export const MAX_AGENT_NAME = 32;
export const MAX_AVATAR_BYTES = 1024 * 1024;
export const AGENT_PROFILE_STORAGE_KEY = "citrate-core.v60.l1.agent-profile" as const;

const DEFAULT_AVATAR: AgentAvatar = Object.freeze({ kind: "builtin", id: "default" }) as AgentAvatar;
const BUILTIN_ID = /^[a-z0-9][a-z0-9-]{0,31}$/;
const SHA256_HEX = /^[0-9a-f]{64}$/;
/** An agents-lock id (Rust `agent_auth::AgentId`). */
const HARNESS_ID = /^[a-z][a-z0-9-]{0,31}$/;
export const DEFAULT_HARNESS = "hermes";

function defaults(): AgentProfile {
  return { name: DEFAULT_AGENT_NAME, avatar: { ...DEFAULT_AVATAR }, harness: "hermes" };
}

let profileEpoch = 0;
const profileSlice = registerSlice({
  id: "l1.agentProfile",
  lane: "L1",
  slice: createSlice<AgentProfile>(defaults()),
  persist: { scope: "device", keys: ["name", "avatar", "harness"], storageKey: AGENT_PROFILE_STORAGE_KEY },
});

/** The name as shown: no control, format (bidi, zero-width) or line-separator characters, runs of
 *  space folded to one, trimmed, at most MAX_AGENT_NAME characters. */
export function sanitizeAgentName(raw: string): string {
  const cleaned = String(raw)
    .replace(/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu, "")
    .replace(/\s+/gu, " ")
    .trim();
  return [...cleaned].slice(0, MAX_AGENT_NAME).join("").trim();
}

function validAvatar(a: unknown): a is AgentAvatar {
  if (typeof a !== "object" || a === null) return false;
  const v = a as Record<string, unknown>;
  if (v.kind === "builtin") return typeof v.id === "string" && BUILTIN_ID.test(v.id);
  if (v.kind === "file") return typeof v.sha256 === "string" && SHA256_HEX.test(v.sha256);
  return false;
}

/** The profile, checked: anything invalid reads as its default. */
export function agentProfile(): AgentProfile {
  const raw = profileSlice.get() as unknown as Record<string, unknown>;
  const name = typeof raw.name === "string" ? sanitizeAgentName(raw.name) : "";
  return {
    name: name || DEFAULT_AGENT_NAME,
    avatar: validAvatar(raw.avatar) ? (raw.avatar as AgentAvatar) : { ...DEFAULT_AVATAR },
    harness: typeof raw.harness === "string" && HARNESS_ID.test(raw.harness) ? raw.harness : DEFAULT_HARNESS,
  };
}

/** The label of the Agent place and the chat header: the agent's name. */
export function agentPlaceLabel(): string {
  return agentProfile().name;
}

/** Set the name (sanitized; empty means the default). Returns null, or why it was refused. */
export function setAgentName(raw: string): string | null {
  if (typeof raw !== "string") return "the name must be text";
  profileSlice.set({ name: sanitizeAgentName(raw) || DEFAULT_AGENT_NAME });
  return null;
}

/** L1-WP20b: one row of core's harness list (bridge `AgentRuntimeInfo`, agent_runtimes_list). */
export interface HarnessRow {
  id: string;
  runnable: boolean;
  reason: string | null;
  label: string;
}

/** L1-WP20b: pick the harness. Only an id core's own list (`rows`, from agent_runtimes_list, never
 *  constants here) reports as runnable in this build is kept. Returns null, or why not. */
export function setAgentHarness(id: string, rows: readonly HarnessRow[]): string | null {
  const row = rows.find((r) => r.id === id);
  if (!row) return "this agent is not one this build knows";
  if (row.runnable !== true) return row.reason || `${row.label} does not run in this build`;
  if (!HARNESS_ID.test(id)) return "this agent id is not valid";
  profileSlice.set({ harness: id });
  return null;
}

/** Put back the harness this profile held a moment earlier (read with agentProfile()), when a
 *  change made for one action is undone because the action was refused. It checks the id's form
 *  only: the value was valid when it was read, so no list row is needed. */
export function restoreAgentHarness(previous: string): void {
  if (HARNESS_ID.test(previous)) profileSlice.set({ harness: previous });
}

/** Set the avatar: a built-in id, or a file the avatar store kept under its sha256. */
export function setAgentAvatar(a: AgentAvatar): string | null {
  if (!validAvatar(a)) return "an avatar is a built-in picture or a picture file kept on this device";
  profileSlice.set({ avatar: a.kind === "builtin" ? { kind: "builtin", id: a.id } : { kind: "file", sha256: a.sha256 } });
  return null;
}

export type AvatarCheck = { ok: true; type: "image/png" | "image/jpeg" | "image/webp" } | { ok: false; reason: string };

const startsWith = (b: Uint8Array, sig: number[], at = 0) => sig.every((x, i) => b[at + i] === x);

/** Whether `bytes` may be an avatar: PNG, JPEG or WebP by their own signature (never by name or
 *  declared type; SVG is refused, it can carry script), and at most 1 MB. */
export function checkAvatarFile(bytes: Uint8Array): AvatarCheck {
  if (bytes.length === 0) return { ok: false, reason: "the file is empty" };
  if (bytes.length > MAX_AVATAR_BYTES) return { ok: false, reason: "a picture can be at most 1 MB" };
  if (startsWith(bytes, [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])) return { ok: true, type: "image/png" };
  if (startsWith(bytes, [0xff, 0xd8, 0xff])) return { ok: true, type: "image/jpeg" };
  if (startsWith(bytes, [0x52, 0x49, 0x46, 0x46]) && startsWith(bytes, [0x57, 0x45, 0x42, 0x50], 8)) return { ok: true, type: "image/webp" };
  return { ok: false, reason: "a picture must be a PNG, JPEG or WebP file" };
}

function toBase64(bytes: Uint8Array): string {
  let bin = "";
  for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(bin);
}

/** L1-WP20c: make `bytes` the agent's avatar. The picture is checked here first (nothing is sent
 *  for a file that is not one), `save` keeps it in core (bridge.acp.avatarSave, which checks it
 *  again), and the profile stores only a sha256 name core answered. Resolves null, or why not. */
export async function keepAgentAvatar(bytes: Uint8Array, save: (dataBase64: string) => Promise<string>): Promise<string | null> {
  const check = checkAvatarFile(bytes);
  if (!check.ok) return check.reason;
  const session = profileEpoch;
  let name: string;
  try {
    name = await save(toBase64(bytes));
  } catch (e) {
    return e instanceof Error ? e.message : String(e);
  }
  if (session !== profileEpoch) return "The profile changed while the picture was being saved.";
  if (typeof name !== "string" || !SHA256_HEX.test(name)) return "the picture was not kept on this device";
  return setAgentAvatar({ kind: "file", sha256: name });
}

/** Invalidate outstanding avatar choices before clearing the in-memory profile. */
export function resetAgentProfile(raw?: AgentProfile): void {
  profileEpoch++;
  profileSlice.set(raw ?? defaults());
}
