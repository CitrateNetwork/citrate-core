// =====================================================================
// citrate-core — Groups: activity events (0.6.0 L4-WP20, AR-E10.4 producer side, F-13).
//
// A message that arrives in a group and mentions me or replies to me emits one GroupActivity, which
// L3's inbox and OS notifications subscribe to. An event says what happened and deep-links to
// groups/chat#<ref>; it never carries an action (no approve button, F-13).
//
// What counts:
//   mention       "@" then my name in this group, my verified handle, or my short or full address,
//                 not followed by a letter, digit or "_" (so "@larrybot" is not me), case folded;
//   reply-to-me   a structured reply whose parent is one of my messages in this group.
// My own messages, control messages and history read back from the sealed store never emit; each
// message emits at most once per session.
//
// Data source (Rule 7): newly merged messages in shell/slices/groups `mergeIntoHistory`, drained
// from the comms-member-daemon (`groups_messages`); my identity from the surface (groupNames.ts,
// social faces).
// =====================================================================
import type { GroupMessage } from "../../bridge/domains";
import { decodeReply, inThread, legacyMessageRef, messageRef } from "./groupEnvelope";

/** FROZEN (L4 section 3.1). */
export type GroupActivityKind = "mention" | "reply-to-me" | "pin" | "agent-mention";
/** FROZEN (L4 section 3.1). */
export interface GroupActivity {
  groupId: string;
  ref: string;
  kind: GroupActivityKind;
  from: string;
  at: number;
  preview: string;
}

const listeners = new Set<(a: GroupActivity) => void>();
const emitted = new Set<string>();
let identity: { me: string; names: string[]; handles: string[] } = { me: "", names: [], handles: [] };
let sessionEpoch = 0;
let identityEpoch = 0;

/** Subscribe to group activity; returns the unsubscribe. */
export function onGroupActivity(fn: (a: GroupActivity) => void): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

/** Who "me" is, for mentions: my comms address, my names and my verified handles. */
export function setGroupActivityIdentity(id: { me: string; names?: string[]; handles?: string[] }): void {
  identity = { me: id.me.toLowerCase(), names: id.names ?? [], handles: id.handles ?? [] };
  identityEpoch = sessionEpoch;
}

/** Invalidate an account's activity identity and all in-flight drains on auth change. A new
 * surface identity must bind after this transition before activity can emit again. */
export function invalidateGroupActivitySession(): void {
  sessionEpoch += 1;
  identityEpoch = -1;
  identity = { me: "", names: [], handles: [] };
  emitted.clear();
}

/** Generation captured before an async group drain; stale results must be discarded. */
export function groupActivitySessionEpoch(): number {
  return sessionEpoch;
}

/** Forget what was emitted (sign-out, tests). */
export function resetGroupActivity(): void {
  emitted.clear();
}

const PREVIEW_MAX = 140;
const preview = (s: string): string => {
  const one = s.replace(/[\u0000-\u001f\u007f]+/g, " ").replace(/\s+/g, " ").trim();
  return one.length > PREVIEW_MAX ? one.slice(0, PREVIEW_MAX - 1) + "…" : one;
};
const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const shortAddr = (a: string) => (a.length > 12 ? `${a.slice(0, 6)}…${a.slice(-4)}` : a);

function mentionsMe(text: string, me: string): boolean {
  const tokens = [...identity.names, ...identity.handles, me, shortAddr(me)].map((t) => t.trim()).filter(Boolean);
  return tokens.some((t) => new RegExp(`(^|[^\\w@])@${escape(t)}(?![\\p{L}\\p{N}_])`, "iu").test(text));
}

/** The events `fresh` messages of `groupId` produce, given the group's `history` before them. */
export function activityOf(groupId: string, fresh: GroupMessage[], history: GroupMessage[], me: string): GroupActivity[] {
  const self = me.toLowerCase();
  if (!self) return [];
  const mine = (m: GroupMessage) => m.sender.toLowerCase() === self || m.sender === "you";
  const myRefs = new Set<string>();
  for (const m of [...history, ...fresh]) {
    if (m.groupId === groupId && mine(m)) {
      myRefs.add(messageRef(groupId, m.sender, m.body));
      myRefs.add(legacyMessageRef(m.sender, m.body));
    }
  }
  const out: GroupActivity[] = [];
  for (const m of fresh) {
    if (m.groupId !== groupId || mine(m) || !inThread(m)) continue;
    const ref = messageRef(groupId, m.sender, m.body);
    const reply = decodeReply(m.body);
    const text = reply ? reply.text : m.body;
    const kind: GroupActivityKind | null = reply && myRefs.has(reply.to) ? "reply-to-me" : mentionsMe(text, self) ? "mention" : null;
    if (!kind) continue;
    out.push({ groupId, ref, kind, from: m.sender, at: m.ts, preview: preview(text) });
  }
  return out;
}

/** Emit the events for `fresh` messages, once per message per session. */
export function emitGroupActivity(groupId: string, fresh: GroupMessage[], history: GroupMessage[], fallbackMe: string): void {
  if (listeners.size === 0 || identityEpoch !== sessionEpoch) return;
  for (const a of activityOf(groupId, fresh, history, identity.me || fallbackMe)) {
    const key = `${a.groupId}|${a.ref}`;
    if (emitted.has(key)) continue;
    emitted.add(key);
    for (const fn of listeners) {
      // One subscriber that throws never stops the others (or the merge that called this).
      try {
        fn(a);
      } catch {
        /* the subscriber's own failure */
      }
    }
  }
}
