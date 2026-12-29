// =====================================================================
// citrate-core — structured group messages (0.5.4 FL design, board 02).
//
// Group chat rides the comms-member-daemon's MLS group messages: each one is (sender, body), and the
// sender is the address the daemon authenticated. Two kinds of message carry structure, and both are
// written as plain text a member can read in any app version, so a 0.5.3 member (whose app shows
// every body as text) sees readable words, never JSON. The structure is the LAST line, which starts
// with U+0001 (invisible in older apps, and nothing a member types can produce it):
//
//   reply    "<text>" then "\u0001(in reply to r<32 hex>)"
//   Hermes   "Hermes, on this member's device, answered because they mentioned it:" then the answer,
//            an optional round draft ("Round draft: <title> (no SALT moved)" and one line of values),
//            "What Hermes read: a; b; c." and "\u0001(Hermes answer to r<32 hex>)".
//
// The device a Hermes answer ran on is the authenticated SENDER, never anything in the body, so
// nobody can post a Hermes answer "from" someone else's device.
//
// A message's ref is what a reply points at (the daemon gives no message id). It is "r" and the
// first 128 bits of SHA-256 over a domain-separated, length-prefixed encoding of the group, the
// sender and the body (L4-WP04b), so no member can write a body whose ref equals another member's
// message. Two identical messages from one sender share a ref, and a reply then threads under the
// first. Apps before 0.6.0 wrote "m" and a 32-bit FNV-1a hash of (sender, body), which a member can
// collide on purpose; those refs still resolve, but a ref of either kind that names two different
// messages names neither, so a collision can detach a reply and never move it to the colliding
// message. A 0.5.x app shows a reply with a new ref as plain text (the marker line is invisible to
// it). Every field is checked here; a malformed body is shown as
// plain text (marker removed), never dropped silently, and a body that STARTS with U+0001 (a control
// message, or one from a newer app) is hidden like the existing control messages.
// =====================================================================
import { sha256 } from "viem";
import type { GroupMember, GroupMessage } from "../../bridge/domains";
import { isControlMessage } from "../groupControlMessages";

/** The first line of a Hermes answer, as every app version shows it. */
export const HERMES_HEADER = "Hermes, on this member's device, answered because they mentioned it:";
/** A ref in a structure line: the current form, or the pre-0.6.0 one (still read, never written). */
const REF = "(r[0-9a-f]{32}|m[0-9a-f]{8})";
const REPLY_MARK = new RegExp(`\\n\\u0001\\(in reply to ${REF}\\)$`);
const HERMES_MARK = new RegExp(`\\n\\u0001\\(Hermes answer to ${REF}\\)$`);
const ANY_MARK = /\n\u0001\((in reply to|Hermes answer to) [^\n]*\)$/;

/** Longest text a structured message may carry (the composer and Hermes are cut to this). */
export const MAX_TEXT = 4000;

/** A round draft Hermes proposed. Numbers are Hermes's proposal, shown as such, never as a reading. */
export interface RoundDraft {
  title: string;
  /** Proposed budget in whole SALT, held in escrow only when an owner or admin opens the round. */
  budgetSalt: number | null;
  /** Proposed rate per lease in SALT. */
  rateSalt: number | null;
  /** Proposed most workers. */
  workers: number | null;
  /** Proposed deadline, YYYY-MM-DD. */
  deadline: string | null;
}

export interface HermesEnvelope {
  to: string;
  text: string;
  read: string[];
  draft: RoundDraft | null;
}

/** Delivery identity for rendering, independent of the content reference used
 *  for replies and pins. Earlier retained messages may have no send time. */
interface ItemMetadata {
  deliveryId: string;
  sentAt?: number | null;
  receivedAt?: number;
}

export type ThreadItem =
  | ({ kind: "message"; ref: string; sender: string; text: string; ts: number; replies: ReplyItem[] } & ItemMetadata)
  | ({ kind: "hermes"; ref: string; legacyRef: string; device: string; to: string; text: string; read: string[]; draft: RoundDraft | null; ts: number; replies: ReplyItem[] } & ItemMetadata);

const itemMetadata = (m: GroupMessage): ItemMetadata => ({
  deliveryId: m.id,
  ...(m.sentAt !== undefined ? { sentAt: m.sentAt } : {}),
  ...(m.receivedAt !== undefined ? { receivedAt: m.receivedAt } : {}),
});

export interface ReplyItem {
  deliveryId: string;
  ref: string;
  sender: string;
  text: string;
}

/** The fields a ref binds: which group, who sent it (as MLS authenticated), what it says. */
export type RefInput = Pick<GroupMessage, "groupId" | "sender" | "body">;

/** The same address can arrive with or without 0x (the cluster daemon drops it): normalize both. */
const senderKey = (sender: string) => sender.replace(/^0x/i, "").toLowerCase();

/** FNV-1a 32-bit over the UTF-16 code units, as 8 hex digits: the pre-0.6.0 ref, read only. */
function fnv1a(s: string): string {
  let h = 0x811c9dc5;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h.toString(16).padStart(8, "0");
}

/** The pre-0.6.0 ref of a message ("m" + 8 hex). Collidable: read for old replies, never written. */
export function legacyMessageRef(sender: string, body: string): string {
  return "m" + fnv1a(senderKey(sender) + "\n" + body);
}

const utf8 = new TextEncoder();
const REF_DOMAIN = utf8.encode("citrate.groups.message-ref.v2\u0000");

/** The ref a reply or a Hermes answer uses to point at a message in `groupId`: "r" and the first
 *  16 bytes of SHA-256(domain, then each of group, sender, body as a 4-byte big-endian UTF-8 length
 *  and its UTF-8 bytes). Bodies come from the daemon as UTF-8, so they hold no lone surrogates. */
export function messageRef(groupId: string, sender: string, body: string): string {
  const parts = [groupId, senderKey(sender), body].map((f) => utf8.encode(f));
  const bytes = new Uint8Array(REF_DOMAIN.length + parts.reduce((n, p) => n + 4 + p.length, 0));
  const view = new DataView(bytes.buffer);
  bytes.set(REF_DOMAIN, 0);
  let at = REF_DOMAIN.length;
  for (const p of parts) {
    view.setUint32(at, p.length);
    bytes.set(p, at + 4);
    at += 4 + p.length;
  }
  return "r" + sha256(bytes, "hex").slice(2, 34);
}

/** Whether a message is part of the thread: control messages and bodies that start with U+0001
 *  never render, so they are never a reply's parent either. */
export const inThread = (m: Pick<GroupMessage, "body">): boolean => !isControlMessage(m.body) && !m.body.startsWith("\u0001");

const refOfMessage = (m: RefInput) => messageRef(m.groupId, m.sender, m.body);

/** The message a ref names, as the key `messageKey` gives it; `undefined` when no message or more
 *  than one different message has that ref (current or pre-0.6.0), so a collision resolves to
 *  nothing rather than to whichever message came first. */
export type RefResolver = (ref: string) => string | undefined;

/** One message's identity in a thread: identical messages from one sender are one message. */
export const messageKey = (m: RefInput): string => [m.groupId, senderKey(m.sender), m.body].map((f) => `${f.length}:${f}`).join("");

/** Index `messages` by both of each one's refs (`refOf` is the current ref; tests force collisions). */
export function refResolver(messages: RefInput[], refOf: (m: RefInput) => string = refOfMessage): RefResolver {
  const names = new Map<string, Set<string>>();
  const add = (ref: string, key: string) => {
    const s = names.get(ref);
    if (s) s.add(key);
    else names.set(ref, new Set([key]));
  };
  for (const m of messages) {
    const key = messageKey(m);
    add(refOf(m), key);
    add(legacyMessageRef(m.sender, m.body), key);
  }
  return (ref) => {
    const s = names.get(ref);
    return s && s.size === 1 ? (s.values().next().value as string) : undefined;
  };
}

const clip = (s: string) => s.slice(0, MAX_TEXT);
/** A member's or the model's text: control characters removed (tab and newline kept), so it can
 *  never carry a structure line of its own. */
const plain = (s: string) => s.replace(/[\u0000-\u0008\u000b-\u001f\u007f]/g, "");
/** One line, no sentinel: what goes inside a fixed-format line. */
const line = (s: string) => s.replace(/[\u0000-\u001f]+/g, " ").trim();

export function encodeReply(to: string, text: string): string {
  return `${clip(plain(text).trim())}\n\u0001(in reply to ${to})`;
}

const fmt = (n: number) => n.toLocaleString("en-US", { maximumFractionDigits: 4, useGrouping: false });

/** The lines a round draft adds to a posted Hermes answer (shown on the send card verbatim). */
export function draftLines(d: RoundDraft): string[] {
  const v = (x: number | null, unit: string) => (x === null ? "not proposed" : `${fmt(x)}${unit}`);
  return [
    `Round draft: ${line(d.title)} (no SALT moved)`,
    `Budget: ${v(d.budgetSalt, " SALT")}. Rate: ${v(d.rateSalt, " SALT per lease")}. Workers: ${d.workers === null ? "not proposed" : "up to " + d.workers}. Deadline: ${d.deadline ?? "not proposed"}.`,
  ];
}

export function encodeHermes(e: HermesEnvelope): string {
  const parts = [HERMES_HEADER, clip(plain(e.text).trim())];
  if (e.draft) parts.push("", ...draftLines(e.draft));
  const read = e.read.slice(0, 8).map((r) => line(r).replace(/;/g, ",").replace(/\.$/, ""));
  parts.push("", `What Hermes read: ${read.join("; ")}.`, `\u0001(Hermes answer to ${e.to})`);
  return parts.join("\n");
}

const num = (v: unknown, max: number): number | null =>
  typeof v === "number" && Number.isFinite(v) && v >= 0 && v <= max ? v : null;

/** A draft from untrusted input: every field checked, absurd numbers dropped to null. */
export function checkDraft(raw: unknown): RoundDraft | null {
  if (!raw || typeof raw !== "object") return null;
  const d = raw as Record<string, unknown>;
  const title = typeof d.title === "string" ? line(d.title).slice(0, 160) : "";
  if (!title) return null;
  const deadline = typeof d.deadline === "string" && /^\d{4}-\d{2}-\d{2}$/.test(d.deadline) ? d.deadline : null;
  const workers = num(d.workers, 10_000);
  return {
    title,
    budgetSalt: num(d.budgetSalt, 1e12),
    rateSalt: num(d.rateSalt, 1e9),
    workers: workers === null ? null : Math.floor(workers),
    deadline,
  };
}

/** A structured reply, or null when the body is not one. */
export function decodeReply(body: string): { to: string; text: string } | null {
  const m = body.match(REPLY_MARK);
  if (!m) return null;
  return { to: m[1], text: clip(body.slice(0, m.index).trim()) };
}

const DRAFT_TITLE = /^Round draft: (.+) \(no SALT moved\)$/;
const DRAFT_VALUES = /^Budget: (not proposed|([\d.]+) SALT)\. Rate: (not proposed|([\d.]+) SALT per lease)\. Workers: (not proposed|up to (\d+))\. Deadline: (not proposed|\d{4}-\d{2}-\d{2})\.$/;

/** A Hermes answer, or null when the body is not one (or its header or read line is missing). */
export function decodeHermes(body: string): HermesEnvelope | null {
  const m = body.match(HERMES_MARK);
  if (!m) return null;
  const lines = body.slice(0, m.index).split("\n");
  if (lines[0] !== HERMES_HEADER) return null;
  const last = lines[lines.length - 1] ?? "";
  if (!last.startsWith("What Hermes read: ")) return null;
  const read = last
    .slice("What Hermes read: ".length)
    .replace(/\.$/, "")
    .split("; ")
    .map((r) => r.trim())
    .filter(Boolean)
    .slice(0, 8);
  let end = lines.length - 1;
  let draft: RoundDraft | null = null;
  const t = lines[end - 3]?.match(DRAFT_TITLE);
  const v = lines[end - 2]?.match(DRAFT_VALUES);
  if (t && v && lines[end - 1] === "") {
    draft = checkDraft({
      title: t[1],
      budgetSalt: v[2] !== undefined ? Number(v[2]) : null,
      rateSalt: v[4] !== undefined ? Number(v[4]) : null,
      workers: v[6] !== undefined ? Number(v[6]) : null,
      deadline: v[7] === "not proposed" ? null : v[7],
    });
    end -= 3;
  }
  const text = lines.slice(1, end).join("\n").trim();
  return { to: m[1], text: clip(text), read, draft };
}

/** A body with a structure line that did not parse: the words, marker removed. */
const strayMarkText = (body: string): string | null => (ANY_MARK.test(body) ? body.replace(ANY_MARK, "").trim() : null);

/**
 * The thread a member reads, oldest first: plain messages and Hermes answers at the top level, each
 * with the replies that point at it. A reply whose parent is not in the retained history, or whose
 * ref names more than one different message (a collision, L4-WP04b), is shown at the top level, so
 * nothing a member sent goes missing and no message can take another's replies. Control messages
 * never render.
 *
 * Replies are matched to parents across the whole batch, not only to messages earlier in it: the
 * order comes from send times, and a sender whose clock runs a little ahead (inside the trust
 * window) can make a parent sort after the reply to it (L4-WP04). `refOf` is the message ref
 * (`messageRef`); tests pass their own to force collisions, which a 128-bit ref makes unfindable.
 */
export function threadModel(messages: GroupMessage[], refOf: (m: RefInput) => string = refOfMessage): ThreadItem[] {
  interface Row {
    m: GroupMessage;
    ref: string;
    key: string;
    reply: { to: string; text: string } | null;
  }
  const rows: Row[] = [];
  for (const m of messages) {
    if (!inThread(m)) continue;
    rows.push({ m, ref: refOf(m), key: messageKey(m), reply: decodeReply(m.body) });
  }
  const resolve = refResolver(
    rows.map((r) => r.m),
    refOf,
  );
  // Everything below is keyed by message (content key), never by ref, so a ref only ever names the
  // one message `resolve` picked.
  const topKeys = new Set<string>();
  const replyByKey = new Map<string, Row>();
  for (const r of rows) {
    if (!r.reply) topKeys.add(r.key);
    else if (!replyByKey.has(r.key)) replyByKey.set(r.key, r);
  }
  const parentOf = (key: string): string | undefined => resolve((replyByKey.get(key) as Row).reply!.to);
  // A reply attaches to a top-level item: a message, a Hermes answer, or a reply whose own parent is
  // missing (shown at the top level). A reply to an attached reply stays at the top level.
  const orphan = new Map<string, boolean>();
  // Replies that point at each other in a cycle (only possible with forced ref collisions) can never
  // attach: every member of a cycle is shown at the top level, decided before anything else, so no
  // answer below depends on a guess that later changes.
  const settled = new Set<string>();
  for (const start of replyByKey.keys()) {
    const path: string[] = [];
    const at = new Map<string, number>();
    let key: string | undefined = start;
    while (key !== undefined && replyByKey.has(key) && !settled.has(key)) {
      const seen = at.get(key);
      if (seen !== undefined) {
        for (const c of path.slice(seen)) orphan.set(c, true);
        break;
      }
      at.set(key, path.length);
      path.push(key);
      key = parentOf(key);
    }
    for (const c of path) settled.add(c);
  }
  const isOrphan = (key: string): boolean => {
    const known = orphan.get(key);
    if (known !== undefined) return known;
    const to = parentOf(key);
    const attaches = to !== undefined && (topKeys.has(to) || (replyByKey.has(to) && isOrphan(to)));
    orphan.set(key, !attaches);
    return !attaches;
  };
  const items: ThreadItem[] = [];
  const byKey = new Map<string, ThreadItem>();
  for (const { m, ref, key, reply } of rows) {
    if (reply) {
      if (!isOrphan(key)) continue;
      const item: ThreadItem = { kind: "message", ref, sender: m.sender, text: reply.text, ts: m.ts, replies: [], ...itemMetadata(m) };
      items.push(item);
      if (!byKey.has(key)) byKey.set(key, item);
      continue;
    }
    const body = m.body;
    const h = decodeHermes(body);
    const item: ThreadItem = h
      ? { kind: "hermes", ref, legacyRef: legacyMessageRef(m.sender, body), device: m.sender, to: h.to, text: h.text, read: h.read, draft: h.draft, ts: m.ts, replies: [], ...itemMetadata(m) }
      : { kind: "message", ref, sender: m.sender, text: strayMarkText(body) ?? body, ts: m.ts, replies: [], ...itemMetadata(m) };
    if (!byKey.has(key)) byKey.set(key, item);
    items.push(item);
  }
  for (const { m, ref, key, reply } of rows) {
    if (!reply || isOrphan(key)) continue;
    const to = parentOf(key);
    const parent = to === undefined ? undefined : byKey.get(to);
    if (parent) parent.replies.push({ deliveryId: m.id, ref, sender: m.sender, text: reply.text });
    // Never reached by the rules above; kept so that a reply can never go missing.
    else items.push({ kind: "message", ref, sender: m.sender, text: reply.text, ts: m.ts, replies: [], ...itemMetadata(m) });
  }
  return items;
}

/** The person a top-level item came from (for Hermes: the member whose device ran it). */
export const itemSender = (i: ThreadItem): string => (i.kind === "hermes" ? i.device : i.sender);

/** A member's role in the roster, or null. */
export function roleOf(roster: GroupMember[], address: string): GroupMember["role"] | null {
  return roster.find((r) => r.address.toLowerCase() === address.toLowerCase())?.role ?? null;
}

/** A one-line preview of the last thing said in a group (for the group list). */
export function lastLine(messages: GroupMessage[]): string {
  for (let i = messages.length - 1; i >= 0; i--) {
    const body = messages[i].body;
    if (isControlMessage(body) || body.startsWith("\u0001")) continue;
    const h = decodeHermes(body);
    const text = h ? "Hermes: " + h.text : decodeReply(body)?.text ?? strayMarkText(body) ?? body;
    if (text) return text.replace(/\s+/g, " ").slice(0, 80);
  }
  return "";
}
