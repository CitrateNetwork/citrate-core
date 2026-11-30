// =====================================================================
// citrate-core: Groups: pinned messages (0.6.0 L4-WP10, AR-E5.5, F-14).
//
// The owner or an admin pins up to MAX_PINS messages. Pins travel as hidden control messages:
//   `\u0001cpin1:{op:"pin"|"unpin", ref, v}`   one change, version v (the sender's version + 1);
//   `\u0001cpins1:{v, pins: PinRecord[]}`       the whole list at version v, re-broadcast by an owner
//                                                or admin device when the roster grows, so a member
//                                                who joins later sees the same pins.
// Each is counted only while its MLS-authenticated sender's CURRENT roster role is owner or admin,
// so a demoted admin's own changes lapse (a pin a current owner or admin re-lists in a snapshot
// stays) and a member's or guest's change nothing.
//
// The state is a function of the SET of valid control messages, never of their arrival order:
// every event is sorted by (version, issue time, issuer, body) and folded, a snapshot replacing the
// list and a change applying to it. Equal versions go to the later issue time (the trusted send
// time when present, else this device's receipt time), then to the greater issuer address. The fold
// is idempotent (a re-delivered message changes nothing) and never holds more than MAX_PINS.
//
// A pin's text and author come from the message itself when this device has it (authenticated by
// MLS); otherwise from the snapshot, clipped to PIN_TEXT_MAX with control characters removed. A
// snapshot's `pinnedBy` is its sender's claim: when it names someone else and this device holds no
// pin of that message from them, the record says who listed it (`pinnerListedBy`).
//
// Data source (Rule 7): the group's retained history (shell/slices/groups, drained from the
// comms-member-daemon `groups_messages`) and its roster (`groups_roster`).
// =====================================================================
import type { GroupMember, GroupMessage, GroupRole } from "../../bridge/domains";
import { PIN_MSG_PREFIX, PINS_SNAPSHOT_PREFIX } from "../groupControlMessages";
import { threadModel } from "./groupEnvelope";

export const MAX_PINS = 3;
export const PIN_TEXT_MAX = 280;
/** Versions above this are refused, so `v + 1` stays an exact integer. */
const MAX_VERSION = 1_000_000_000;

export interface PinRecord {
  /** The pinned message's ref (groupEnvelope.messageRef). */
  ref: string;
  /** Its text, clipped, without control characters ("" when nobody has sent it to this device). */
  text: string;
  /** Who wrote the message. */
  author: string;
  /** The owner or admin who pinned it. */
  pinnedBy: string;
  /** When it was pinned (ms). */
  at: number;
  /** Local only, never sent: the owner or admin whose snapshot gave `text` and `author`, when this
   *  device does not have the message itself to check them against. */
  quotedBy?: string;
  /** Local only, never sent: the snapshot sender who credited this pin to `pinnedBy`, when that is
   *  someone else and this device holds no authenticated pin of it from `pinnedBy`. */
  pinnerListedBy?: string;
}

export interface PinsState {
  /** The highest version applied. */
  v: number;
  /** The highest snapshot version applied (the re-broadcast skips a version already covered). */
  snapV: number;
  pins: PinRecord[];
}

export const canPin = (role: GroupRole | null | undefined): boolean => role === "owner" || role === "admin";

export const encodePin = (op: "pin" | "unpin", ref: string, v: number): string => PIN_MSG_PREFIX + JSON.stringify({ op, ref, v });
export const encodePinsSnapshot = (v: number, pins: PinRecord[]): string =>
  PINS_SNAPSHOT_PREFIX + JSON.stringify({ v, pins: pins.map(({ ref, text, author, pinnedBy, at }) => ({ ref, text, author, pinnedBy, at })) });

// C0/C1 controls, zero-width, line and paragraph separators, bidi embeddings, overrides and
// isolates, invisible operators and the BOM.
const UNSAFE = /[\u0000-\u001f\u007f-\u009f\u00ad\u061c\u180e\u200b-\u200f\u2028-\u202e\u2060-\u2064\u2066-\u2069\ufeff]/g;
const REF = /^[A-Za-z0-9_-]{1,80}$/;
const ADDRESS = /^(0x)?[0-9a-fA-F]{1,128}$/;

/** A pin's text as shown: whitespace runs become one space, control characters go, at most 280. */
export function clipPinText(raw: unknown): string {
  if (typeof raw !== "string") return "";
  const v = raw.replace(/[\t\n\r\f\v]+/g, " ").replace(UNSAFE, "").replace(/\s+/g, " ").trim();
  return [...v].slice(0, PIN_TEXT_MAX).join("").trim();
}

const validV = (v: unknown): v is number => typeof v === "number" && Number.isInteger(v) && v >= 1 && v <= MAX_VERSION;

function record(raw: unknown): PinRecord | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  const o = raw as Record<string, unknown>;
  if (typeof o.ref !== "string" || !REF.test(o.ref)) return null;
  if (typeof o.author !== "string" || !ADDRESS.test(o.author)) return null;
  if (typeof o.pinnedBy !== "string" || !ADDRESS.test(o.pinnedBy)) return null;
  if (typeof o.at !== "number" || !Number.isFinite(o.at) || o.at < 0) return null;
  return { ref: o.ref, text: clipPinText(o.text), author: o.author, pinnedBy: o.pinnedBy, at: o.at };
}

type Event =
  | { v: number; at: number; by: string; body: string; kind: "pin" | "unpin"; ref: string }
  | { v: number; at: number; by: string; body: string; kind: "snapshot"; pins: PinRecord[] };

function parse(body: string, prefix: string): Record<string, unknown> | null {
  try {
    const v: unknown = JSON.parse(body.slice(prefix.length));
    return v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
  } catch {
    return null;
  }
}

function eventOf(m: GroupMessage): Event | null {
  const base = { at: typeof m.sentAt === "number" && Number.isFinite(m.sentAt) ? m.sentAt : m.ts || 0, by: m.sender.toLowerCase(), body: m.body };
  if (m.body.startsWith(PINS_SNAPSHOT_PREFIX)) {
    const o = parse(m.body, PINS_SNAPSHOT_PREFIX);
    if (!o || !validV(o.v) || !Array.isArray(o.pins)) return null;
    const pins: PinRecord[] = [];
    for (const raw of o.pins) {
      const r = record(raw);
      if (r && !pins.some((p) => p.ref === r.ref)) pins.push(r);
      if (pins.length === MAX_PINS) break;
    }
    return { ...base, v: o.v, kind: "snapshot", pins };
  }
  if (m.body.startsWith(PIN_MSG_PREFIX)) {
    const o = parse(m.body, PIN_MSG_PREFIX);
    if (!o || !validV(o.v) || (o.op !== "pin" && o.op !== "unpin") || typeof o.ref !== "string" || !REF.test(o.ref)) return null;
    return { ...base, v: o.v, kind: o.op, ref: o.ref };
  }
  return null;
}

const order = (a: Event, b: Event): number => a.v - b.v || a.at - b.at || (a.by < b.by ? -1 : a.by > b.by ? 1 : 0) || (a.body < b.body ? -1 : a.body > b.body ? 1 : 0);

/** The pins `history` sets, checked against `roster` (current roles). */
export function applyPins(history: GroupMessage[], roster: GroupMember[]): PinsState {
  const roles = new Map(roster.map((r) => [r.address.toLowerCase(), r.role] as const));
  const events = history
    .filter((m) => m.body.startsWith(PIN_MSG_PREFIX) || m.body.startsWith(PINS_SNAPSHOT_PREFIX))
    .filter((m) => canPin(roles.get(m.sender.toLowerCase())))
    .map(eventOf)
    .filter((e): e is Event => e !== null)
    .sort(order);
  // What this device has of the pinned messages: text and the authenticated author.
  const known = new Map<string, { text: string; author: string }>();
  for (const t of threadModel(history)) {
    known.set(t.ref, { text: t.text, author: t.kind === "hermes" ? t.device : t.sender });
    for (const r of t.replies) known.set(r.ref, { text: r.text, author: r.sender });
  }
  // Pins this device holds from their pinner directly (authenticated by MLS): `<pinner> <ref>`.
  const pinnedDirectly = new Set(events.filter((e) => e.kind === "pin").map((e) => `${e.by} ${(e as { ref: string }).ref}`));
  const local = (p: PinRecord, quotedBy?: string): PinRecord => {
    const k = known.get(p.ref);
    const by = p.pinnedBy.toLowerCase();
    const listed = quotedBy && by !== quotedBy && !pinnedDirectly.has(`${by} ${p.ref}`) ? { pinnerListedBy: quotedBy } : {};
    if (k) return { ref: p.ref, text: clipPinText(k.text), author: k.author, pinnedBy: p.pinnedBy, at: p.at, ...listed };
    return quotedBy ? { ...p, quotedBy, ...listed } : p;
  };
  let pins: PinRecord[] = [];
  let v = 0;
  let snapV = 0;
  for (const e of events) {
    v = Math.max(v, e.v);
    if (e.kind === "snapshot") {
      pins = e.pins.map((p) => local(p, e.by));
      snapV = Math.max(snapV, e.v);
    } else if (e.kind === "unpin") {
      pins = pins.filter((p) => p.ref !== e.ref);
    } else if (!pins.some((p) => p.ref === e.ref) && pins.length < MAX_PINS) {
      pins = [...pins, local({ ref: e.ref, text: "", author: "", pinnedBy: e.by, at: e.at })];
    }
  }
  return { v, snapV, pins };
}

export type PinPlan = { kind: "send"; bodies: string[] } | { kind: "full"; pins: PinRecord[] } | { kind: "already" };

/** What to send to pin `ref`: one change; with the list full, `replace` names the pin it takes the
 *  place of (an unpin, then the pin), and without it the caller asks the member which. */
export function planPin(state: PinsState, ref: string, replace?: string): PinPlan {
  if (state.pins.some((p) => p.ref === ref)) return { kind: "already" };
  if (state.pins.length < MAX_PINS) return { kind: "send", bodies: [encodePin("pin", ref, state.v + 1)] };
  if (!replace || !state.pins.some((p) => p.ref === replace)) return { kind: "full", pins: state.pins };
  return { kind: "send", bodies: [encodePin("unpin", replace, state.v + 1), encodePin("pin", ref, state.v + 2)] };
}

/** What to send to unpin `ref` (nothing when it is not pinned). */
export function planUnpin(state: PinsState, ref: string): string[] {
  return state.pins.some((p) => p.ref === ref) ? [encodePin("unpin", ref, state.v + 1)] : [];
}
