// 0.6.0 L4-WP04b: group message refs that a member cannot collide.
//
// A reply points at its parent by ref. The old ref was a 32-bit FNV-1a hash of (sender, body), so a
// member could compute a body whose ref equals another member's message and, posting it first (or
// with a send time backdated inside the 30-day trust window, L4-WP04), take that message's replies.
// The new ref is 128 bits of SHA-256 over a domain-separated, length-prefixed encoding of the group,
// the sender and the body. Old refs still resolve, but a ref that names two different messages is
// ambiguous and resolves to neither, so a crafted collision cannot move a reply.
//
// Data source (Rule 7): the comms-member-daemon group messages (sender authenticated by MLS, body),
// here built as GroupMessage rows the way src/bridge/tauri/comms.ts maps them.
import { describe, it, expect, beforeEach } from "vitest";
import { createHash } from "node:crypto";
import { decodeHermes, decodeReply, encodeHermes, encodeReply, legacyMessageRef, messageRef, threadModel } from "./groupEnvelope";
import { groupAlerts } from "./groupAlerts";
import { ownAnswers, rememberOwnAnswer } from "./groupHermes";
import type { GroupMessage } from "../../bridge/domains";

const G = "grp-orchard";
const ME = "0x1111111111111111111111111111111111111111";
const DANA = "0x2222222222222222222222222222222222222222";
const MALLORY = "0x6666666666666666666666666666666666666666";
const ALICE = "0x3333333333333333333333333333333333333333";
const RX = 1_700_000_000_000;
const DAY = 86_400_000;

const row = (id: string, sender: string, body: string, ts: number, group = G): GroupMessage => ({ id, groupId: group, sender, body, ts, sentAt: ts, receivedAt: RX });

// ---- the old scheme, re-implemented here so the collision is built independently of the code ----
const P = 0x01000193;
const norm = (s: string) => s.replace(/^0x/i, "").toLowerCase();
function fnvState(s: string, h = 0x811c9dc5): number {
  for (let i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), P) >>> 0;
  return h;
}
const oldRef = (sender: string, body: string) => "m" + fnvState(norm(sender) + "\n" + body).toString(16).padStart(8, "0");

/** The inverse of the FNV prime mod 2^32 (Newton's iteration). */
function inverse(a: number): number {
  let x = a;
  for (let i = 0; i < 5; i++) x = Math.imul(x, (2 - Math.imul(a, x)) >>> 0) >>> 0;
  return x >>> 0;
}
const typable = (c: number) => c >= 0x20 && c !== 0x7f && c < 0xd800;

/** A body from `sender` that starts with `prefix` and has the same old ref as `target`. */
function collide(sender: string, prefix: string, target: string): string {
  const want = parseInt(target.slice(1), 16) >>> 0;
  const beforeLast = Math.imul(want, inverse(P)) >>> 0; // state ^ c3 must equal this
  const h0 = fnvState(norm(sender) + "\n" + prefix);
  for (let c1 = 0x41; c1 < 0x7b; c1++) {
    const h1 = Math.imul(h0 ^ c1, P) >>> 0;
    for (let c2 = 0x20; c2 < 0xd800; c2++) {
      if (c2 === 0x7f) continue;
      const h2 = Math.imul(h1 ^ c2, P) >>> 0;
      const c3 = (h2 ^ beforeLast) >>> 0;
      if (c3 <= 0xffff && typable(c3)) return prefix + String.fromCharCode(c1, c2, c3);
    }
  }
  throw new Error("no collision found");
}

const PARENT = "Should we pay Dana's invoice for the GPU rental?";
const parentRef = oldRef(DANA, PARENT);
const FORGED = collide(MALLORY, "Should we pay Mallory's invoice instead? ", parentRef);

describe("the crafted collision under the old 32-bit ref is real", () => {
  it("two different messages from two members share an old ref", () => {
    expect(FORGED).not.toBe(PARENT);
    expect(oldRef(MALLORY, FORGED)).toBe(parentRef);
    expect(legacyMessageRef(MALLORY, FORGED)).toBe(legacyMessageRef(DANA, PARENT));
    // Nothing in the forged body is a control character, so it passes as typed text.
    expect(/[\u0000-\u001f\u007f]/.test(FORGED)).toBe(false);
  });
});

describe("a colliding message cannot take another member's replies", () => {
  it("an old-format reply to a collided ref goes to neither message", () => {
    // Mallory's forged message is backdated 29 days (inside the trust window), so it sorts first.
    const forged = row("f", MALLORY, FORGED, RX - 29 * DAY);
    const parent = row("p", DANA, PARENT, RX - 60_000);
    const reply = row("r", ALICE, encodeReply(parentRef, "Yes, pay it"), RX);
    for (const order of [[forged, parent, reply], [reply, parent, forged], [parent, forged, reply]]) {
      const items = threadModel(order);
      const mal = items.find((i) => i.kind === "message" && i.sender === MALLORY)!;
      const dana = items.find((i) => i.kind === "message" && i.sender === DANA)!;
      expect(mal.replies).toEqual([]);
      expect(dana.replies).toEqual([]);
      // The reply still shows, at the top level, so nothing a member sent goes missing.
      expect(items.some((i) => i.kind === "message" && i.sender === ALICE && i.text === "Yes, pay it")).toBe(true);
    }
  });

  it("a reply sent with the new ref threads under the real parent even with the forged one first", () => {
    const forged = row("f", MALLORY, FORGED, RX - 29 * DAY);
    const parent = row("p", DANA, PARENT, RX - 60_000);
    const reply = row("r", ALICE, encodeReply(messageRef(G, DANA, PARENT), "Yes, pay it"), RX);
    expect(messageRef(G, MALLORY, FORGED)).not.toBe(messageRef(G, DANA, PARENT));
    const items = threadModel([forged, parent, reply]);
    const mal = items.find((i) => i.kind === "message" && i.sender === MALLORY)!;
    const dana = items.find((i) => i.kind === "message" && i.sender === DANA)!;
    expect(mal.replies).toEqual([]);
    expect(dana.replies.map((r) => r.text)).toEqual(["Yes, pay it"]);
    expect(dana.ref).toBe(messageRef(G, DANA, PARENT));
  });

  it("two different messages forced onto one new ref also resolve to neither", () => {
    // A 128-bit collision is not findable; refOf forces one to show the rule does not depend on order.
    const a = row("a", DANA, "first", RX - 2);
    const b = row("b", MALLORY, "second", RX - 1);
    const forcedRef = "r" + "ab".repeat(16);
    const reply = row("r", ALICE, encodeReply(forcedRef, "which one?"), RX);
    const refOf = (m: Pick<GroupMessage, "groupId" | "sender" | "body">) => (m.body === "first" || m.body === "second" ? forcedRef : messageRef(m.groupId, m.sender, m.body));
    for (const order of [[a, b, reply], [b, a, reply]]) {
      const items = threadModel(order, refOf);
      expect(items.flatMap((i) => i.replies)).toEqual([]);
      expect(items.filter((i) => i.kind === "message")).toHaveLength(3);
    }
  });
});

describe("new refs", () => {
  it("are 128 bits of hex with their own prefix", () => {
    expect(messageRef(G, DANA, "hi")).toMatch(/^r[0-9a-f]{32}$/);
    expect(legacyMessageRef(DANA, "hi")).toMatch(/^m[0-9a-f]{8}$/);
  });

  it("are the first 16 bytes of SHA-256 over the domain-separated, length-prefixed fields", () => {
    const enc = new TextEncoder();
    const field = (s: string) => {
      const b = enc.encode(s);
      const len = Buffer.alloc(4);
      len.writeUInt32BE(b.length);
      return Buffer.concat([len, Buffer.from(b)]);
    };
    const want = (group: string, sender: string, body: string) =>
      "r" + createHash("sha256").update(Buffer.concat([Buffer.from("citrate.groups.message-ref.v2\u0000"), field(group), field(norm(sender)), field(body)])).digest("hex").slice(0, 32);
    for (const [g, s, b] of [[G, DANA, "hi"], ["g", ME, ""], [G, ALICE, "naïve 🍋 text\nwith two lines"]]) {
      expect(messageRef(g, s, b)).toBe(want(g, s, b));
    }
  });

  it("bind the group, the sender and the body, with no field boundary to shift", () => {
    const r = messageRef(G, DANA, "hi");
    expect(messageRef("other-group", DANA, "hi")).not.toBe(r);
    expect(messageRef(G, ALICE, "hi")).not.toBe(r);
    expect(messageRef(G, DANA, "hi!")).not.toBe(r);
    // Moving text between fields changes the ref (length prefixes, not separators).
    expect(messageRef("ab", "c", "d")).not.toBe(messageRef("a", "bc", "d"));
    expect(messageRef("a", "b", "\nc")).not.toBe(messageRef("a", "b\n", "c"));
  });

  it("treat an address with or without 0x, in any case, as the same sender", () => {
    expect(messageRef(G, DANA, "hi")).toBe(messageRef(G, DANA.slice(2), "hi"));
    expect(messageRef(G, "0xABCDEF", "hi")).toBe(messageRef(G, "abcdef", "hi"));
  });

  it("are what a reply and a Hermes answer carry, and both formats decode", () => {
    const to = messageRef(G, DANA, PARENT);
    expect(decodeReply(encodeReply(to, "ok"))).toEqual({ to, text: "ok" });
    expect(decodeHermes(encodeHermes({ to, text: "t", read: ["x"], draft: null }))?.to).toBe(to);
    expect(decodeReply(encodeReply(parentRef, "ok"))).toEqual({ to: parentRef, text: "ok" });
    expect(decodeHermes(encodeHermes({ to: parentRef, text: "t", read: ["x"], draft: null }))?.to).toBe(parentRef);
    for (const bad of ["r" + "a".repeat(31), "r" + "a".repeat(33), "r" + "A".repeat(32), "m" + "a".repeat(9)]) {
      expect(decodeReply(`ok\n\u0001(in reply to ${bad})`)).toBeNull();
    }
  });
});

describe("old refs still resolve", () => {
  it("an old-format reply with no collision threads under its parent", () => {
    const parent = row("p", DANA, PARENT, RX - 60_000);
    const reply = row("r", ALICE, encodeReply(parentRef, "Yes"), RX);
    const items = threadModel([parent, reply]);
    expect(items).toHaveLength(1);
    expect(items[0].replies.map((r) => r.text)).toEqual(["Yes"]);
  });

  it("identical messages from one sender still share a ref, and a reply threads under the first", () => {
    const one = row("1", DANA, "ping", RX - 2);
    const two = row("2", DANA, "ping", RX - 1);
    for (const to of [messageRef(G, DANA, "ping"), legacyMessageRef(DANA, "ping")]) {
      const items = threadModel([one, two, row("r", ALICE, encodeReply(to, "pong"), RX)]);
      expect(items).toHaveLength(2);
      expect(items[0].replies.map((r) => r.text)).toEqual(["pong"]);
      expect(items[1].replies).toEqual([]);
    }
  });
});

describe("Hermes answers this device remembered under the old ref", () => {
  beforeEach(() => localStorage.clear());

  const draftAnswer = (to: string) => encodeHermes({ to, text: "Here is a draft.", read: [], draft: { title: "Support tickets", budgetSalt: 600, rateSalt: null, workers: null, deadline: null } });

  it("still verify, and new ones are remembered under the new ref", () => {
    const old = draftAnswer(legacyMessageRef(ME, "@Hermes draft it"));
    rememberOwnAnswer(legacyMessageRef(ME, old));
    const fresh = draftAnswer(messageRef(G, ME, "@Hermes draft it again"));
    rememberOwnAnswer(messageRef(G, ME, fresh));
    const a = groupAlerts({ groups: [{ id: G, name: "Orchard Lab" }], history: { [G]: [row("1", ME, old, 1), row("2", ME, fresh, 2)] }, roles: { [G]: "owner" }, requests: {}, me: ME, ownAnswers: ownAnswers() });
    expect(a.map((x) => x.tag)).toEqual(["HIC-1", "HIC-1"]);
  });

  it("an answer to my message raises an alert under either ref format, but not through a collision", () => {
    const mine = row("1", DANA, PARENT, 1);
    const forged = row("2", MALLORY, FORGED, 2);
    const answer = (to: string) => row("3", ALICE, encodeHermes({ to, text: "t", read: [], draft: null }), 3);
    const alerts = (msgs: GroupMessage[]) => groupAlerts({ groups: [{ id: G, name: "Orchard Lab" }], history: { [G]: msgs }, roles: { [G]: "member" }, requests: {}, me: DANA }).filter((x) => x.kind === "answer");
    expect(alerts([mine, answer(messageRef(G, DANA, PARENT))])).toHaveLength(1);
    expect(alerts([mine, answer(parentRef)])).toHaveLength(1);
    expect(alerts([mine, forged, answer(messageRef(G, DANA, PARENT))])).toHaveLength(1);
    // The old ref names two messages now, so it names neither.
    expect(alerts([mine, forged, answer(parentRef)])).toHaveLength(0);
  });

  it("a hidden message that collides with mine does not hide an answer to it (alerts read what the thread reads)", () => {
    // A body starting with U+0001 never renders, so it cannot be a parent in the thread either.
    const hidden = row("h", MALLORY, collide(MALLORY, "\u0001hidden ", parentRef), 2);
    expect(legacyMessageRef(MALLORY, hidden.body)).toBe(parentRef);
    const mine = row("1", DANA, PARENT, 1);
    const answer = row("3", ALICE, encodeHermes({ to: parentRef, text: "t", read: [], draft: null }), 3);
    const alerts = groupAlerts({ groups: [{ id: G, name: "Orchard Lab" }], history: { [G]: [mine, hidden, answer] }, roles: { [G]: "member" }, requests: {}, me: DANA }).filter((x) => x.kind === "answer");
    expect(alerts).toHaveLength(1);
    // And in the thread, an old-format reply to that ref still threads under mine.
    const items = threadModel([mine, hidden, row("r", ALICE, encodeReply(parentRef, "Yes"), 4)]);
    expect(items.find((i) => i.kind === "message" && i.sender === DANA)!.replies.map((r) => r.text)).toEqual(["Yes"]);
  });
});
