// L4-WP10 (AR-E5.5, F-14): pins. Only a sender whose CURRENT roster role is owner or admin changes
// the pins; at most 3; a snapshot (`cpins1`) re-broadcast by an owner or admin device brings late
// joiners the same pins, and the result does not depend on the order messages arrived in.
//
// Data source (Rule 7): hidden control messages `\u0001cpin1:` / `\u0001cpins1:` in the group's
// retained history (comms-member-daemon `groups_messages`), checked against `groups_roster`.
import { describe, expect, it } from "vitest";
import type { GroupMember, GroupMessage } from "../../bridge/domains";
import { isControlMessage, PIN_MSG_PREFIX, PINS_SNAPSHOT_PREFIX } from "../groupControlMessages";
import { messageRef } from "./groupEnvelope";
import { applyPins, clipPinText, encodePin, encodePinsSnapshot, MAX_PINS, PIN_TEXT_MAX, planPin, planUnpin, type PinRecord } from "./groupPins";

const G = "g-pins";
const OWNER = "0x1111111111111111111111111111111111111111";
const MAYA = "0x2222222222222222222222222222222222222222";
const BEN = "0x3333333333333333333333333333333333333333";
const GUEST = "0x4444444444444444444444444444444444444444";
const ROSTER: GroupMember[] = [
  { address: OWNER, role: "owner" },
  { address: MAYA, role: "admin" },
  { address: BEN, role: "member" },
  { address: GUEST, role: "guest" },
];

let seq = 0;
const msg = (sender: string, body: string, ts: number, sentAt?: number): GroupMessage => ({ id: "m" + ++seq, groupId: G, sender, body, ts, ...(sentAt === undefined ? {} : { sentAt }) });
const post = (sender: string, text: string, ts: number) => msg(sender, text, ts);
const ref = (sender: string, text: string) => messageRef(G, sender, text);
const pin = (sender: string, r: string, v: number, ts: number) => msg(sender, encodePin("pin", r, v), ts);
const unpin = (sender: string, r: string, v: number, ts: number) => msg(sender, encodePin("unpin", r, v), ts);
const rec = (r: string, text: string, over: Partial<PinRecord> = {}): PinRecord => ({ ref: r, text, author: BEN, pinnedBy: MAYA, at: 1, ...over });

describe("L4-WP10: pins", () => {
  it("the frozen prefixes are control messages, never shown", () => {
    expect(PIN_MSG_PREFIX).toBe("\u0001cpin1:");
    expect(PINS_SNAPSHOT_PREFIX).toBe("\u0001cpins1:");
    expect(isControlMessage(encodePin("pin", "r1", 1))).toBe(true);
    expect(isControlMessage(encodePinsSnapshot(1, []))).toBe(true);
    expect(JSON.parse(encodePin("unpin", "rabc", 4).slice(PIN_MSG_PREFIX.length))).toEqual({ op: "unpin", ref: "rabc", v: 4 });
    expect(JSON.parse(encodePinsSnapshot(2, [rec("rabc", "hi")]).slice(PINS_SNAPSHOT_PREFIX.length))).toEqual({ v: 2, pins: [rec("rabc", "hi")] });
  });

  it("pin_from_owner_or_admin_applies", () => {
    const rules = post(BEN, "Read first: how we review contracts", 1);
    const r = ref(BEN, "Read first: how we review contracts");
    const s = applyPins([rules, pin(MAYA, r, 1, 2)], ROSTER);
    expect(s.v).toBe(1);
    expect(s.pins).toEqual([{ ref: r, text: "Read first: how we review contracts", author: BEN, pinnedBy: MAYA, at: 2 }]);
    const byOwner = applyPins([rules, pin(OWNER, r, 1, 2)], ROSTER);
    expect(byOwner.pins.map((p) => p.pinnedBy)).toEqual([OWNER]);
  });

  it("pin_from_member_or_guest_ignored", () => {
    const rules = post(BEN, "rules", 1);
    const r = ref(BEN, "rules");
    for (const who of [BEN, GUEST, "0x9999999999999999999999999999999999999999"]) {
      const s = applyPins([rules, pin(who, r, 1, 2)], ROSTER);
      expect(s.pins).toEqual([]);
      expect(s.v).toBe(0);
    }
    // The CURRENT role decides: Maya's pin lapses once she is no longer an admin.
    const demoted = ROSTER.map((m) => (m.address === MAYA ? { ...m, role: "member" as const } : m));
    expect(applyPins([rules, pin(MAYA, r, 1, 2)], demoted).pins).toEqual([]);
    // An agent seat cannot pin either.
    const agent = ROSTER.map((m) => (m.address === BEN ? { ...m, role: "agent" as const } : m));
    expect(applyPins([rules, pin(BEN, r, 1, 2)], agent).pins).toEqual([]);
  });

  it("max_three_enforced_on_apply_and_on_send", () => {
    expect(MAX_PINS).toBe(3);
    const posts = ["a", "b", "c", "d"].map((t, i) => post(BEN, t, i + 1));
    const refs = ["a", "b", "c", "d"].map((t) => ref(BEN, t));
    const h = [...posts, ...refs.map((r, i) => pin(MAYA, r, i + 1, 10 + i))];
    const s = applyPins(h, ROSTER);
    // On apply: the fourth pin finds the list full and changes nothing.
    expect(s.pins.map((p) => p.text)).toEqual(["a", "b", "c"]);
    // A snapshot never carries more than 3 either.
    const snap = applyPins([msg(MAYA, encodePinsSnapshot(9, refs.map((r, i) => rec(r, "t" + i))), 20)], ROSTER);
    expect(snap.pins).toHaveLength(3);
    // On send: a fourth pin asks which one to replace, and the replacement is unpin then pin.
    const full = applyPins(h.slice(0, 7), ROSTER);
    const plan = planPin(full, refs[3]);
    expect(plan.kind).toBe("full");
    const swap = planPin(full, refs[3], refs[0]);
    expect(swap).toEqual({ kind: "send", bodies: [encodePin("unpin", refs[0], 4), encodePin("pin", refs[3], 5)] });
    const after = applyPins([...h.slice(0, 7), msg(MAYA, encodePin("unpin", refs[0], 4), 30), msg(MAYA, encodePin("pin", refs[3], 5), 31)], ROSTER);
    expect(after.pins.map((p) => p.text)).toEqual(["b", "c", "d"]);
    // Replacing a pin that is not there is still "full", and pinning twice sends nothing.
    expect(planPin(full, refs[3], "rnope").kind).toBe("full");
    expect(planPin(full, refs[0]).kind).toBe("already");
    expect(planPin(applyPins([], ROSTER), refs[0])).toEqual({ kind: "send", bodies: [encodePin("pin", refs[0], 1)] });
  });

  it("unpin_removes", () => {
    const r = ref(BEN, "x");
    const h = [post(BEN, "x", 1), pin(OWNER, r, 1, 2)];
    expect(planUnpin(applyPins(h, ROSTER), r)).toEqual([encodePin("unpin", r, 2)]);
    expect(planUnpin(applyPins(h, ROSTER), "rnot-pinned")).toEqual([]);
    const s = applyPins([...h, unpin(MAYA, r, 2, 3)], ROSTER);
    expect(s.pins).toEqual([]);
    expect(s.v).toBe(2);
    // A member's unpin is ignored like a member's pin.
    expect(applyPins([...h, unpin(BEN, r, 2, 3)], ROSTER).pins).toHaveLength(1);
  });

  it("snapshot_from_admin_replaces_state_when_version_newer", () => {
    const ra = ref(BEN, "a");
    const h = [post(BEN, "a", 1), pin(MAYA, ra, 1, 2), pin(MAYA, ref(BEN, "b"), 2, 3)];
    const newer = msg(OWNER, encodePinsSnapshot(3, [rec("rz", "from the snapshot", { author: OWNER, pinnedBy: OWNER, at: 5 })]), 4);
    const s = applyPins([...h, newer], ROSTER);
    expect(s.v).toBe(3);
    expect(s.snapV).toBe(3);
    // This device does not have "rz": the text and author are the snapshot sender's quote, and say so.
    expect(s.pins).toEqual([{ ref: "rz", text: "from the snapshot", author: OWNER, pinnedBy: OWNER, at: 5, quotedBy: OWNER }]);
    // The local-only provenance is never sent on.
    expect(JSON.parse(encodePinsSnapshot(3, s.pins).slice(PINS_SNAPSHOT_PREFIX.length)).pins[0]).not.toHaveProperty("quotedBy");
    // A snapshot older than the state that arrives late changes nothing the newer pins decided.
    const rb = ref(BEN, "b");
    const honest = [post(BEN, "a", 1), post(BEN, "b", 1), pin(MAYA, ra, 1, 2), pin(MAYA, rb, 2, 3)];
    const older = msg(OWNER, encodePinsSnapshot(1, [rec(ra, "a")]), 9);
    const kept = applyPins([...honest, older], ROSTER);
    expect(kept.pins.map((p) => p.ref)).toEqual([ra, rb]);
    expect(kept.v).toBe(2);
    expect(kept.snapV).toBe(1);
    // The snapshot's text gives way to the message itself when this device has it (authenticated).
    const local = applyPins([post(BEN, "a", 1), msg(MAYA, encodePinsSnapshot(1, [rec(ra, "forged words", { author: OWNER })]), 2)], ROSTER);
    expect(local.pins[0]).toEqual({ ref: ra, text: "a", author: BEN, pinnedBy: MAYA, at: 1 });
  });

  it("snapshot_pinner_other_than_its_sender_is_shown_as_listed", () => {
    // Review note on #1136: a snapshot's pinnedBy is its sender's claim. When the pinner is someone
    // else and this device holds no pin of that ref from that pinner, the record says who listed it.
    const ra = ref(BEN, "a");
    const claimed = applyPins([post(BEN, "a", 1), msg(OWNER, encodePinsSnapshot(1, [rec(ra, "a", { pinnedBy: MAYA })]), 2)], ROSTER);
    expect(claimed.pins[0]).toEqual({ ref: ra, text: "a", author: BEN, pinnedBy: MAYA, at: 1, pinnerListedBy: OWNER });
    expect(JSON.parse(encodePinsSnapshot(1, claimed.pins).slice(PINS_SNAPSHOT_PREFIX.length)).pins[0]).not.toHaveProperty("pinnerListedBy");
    // Maya's own authenticated pin of that ref is on this device: the pinner is checked, no mark.
    const checked = applyPins([post(BEN, "a", 1), pin(MAYA, ra, 1, 2), msg(OWNER, encodePinsSnapshot(2, [rec(ra, "a", { pinnedBy: MAYA })]), 3)], ROSTER);
    expect(checked.pins[0]).not.toHaveProperty("pinnerListedBy");
    // The snapshot sender as pinner needs no mark either.
    const own = applyPins([post(BEN, "a", 1), msg(OWNER, encodePinsSnapshot(1, [rec(ra, "a", { pinnedBy: OWNER })]), 2)], ROSTER);
    expect(own.pins[0]).not.toHaveProperty("pinnerListedBy");
  });

  it("snapshot_from_member_ignored", () => {
    const s = applyPins([msg(BEN, encodePinsSnapshot(5, [rec("rz", "member says so")]), 1)], ROSTER);
    expect(s).toEqual({ v: 0, snapV: 0, pins: [] });
    expect(applyPins([msg(GUEST, encodePinsSnapshot(5, [rec("rz", "x")]), 1)], ROSTER).pins).toEqual([]);
  });

  it("snapshot_text_clipped_280_and_control_stripped", () => {
    expect(PIN_TEXT_MAX).toBe(280);
    const long = "w".repeat(400);
    const dirty = "a\u0000b\u0001c\u202ed\u200be\u2066f\nnext\tline";
    const s = applyPins([msg(MAYA, encodePinsSnapshot(1, [rec("r1", long), rec("r2", dirty)]), 1)], ROSTER);
    expect([...s.pins[0].text]).toHaveLength(280);
    expect(s.pins[1].text).toBe("abcdef next line");
    expect(clipPinText("  \u0007  ")).toBe("");
    expect(clipPinText(42)).toBe("");
    // Malformed records are dropped, never shown: bad ref, bad addresses, bad time, duplicates.
    const bad = applyPins(
      [
        msg(
          MAYA,
          encodePinsSnapshot(1, [
            rec("r ok?", "x"),
            rec("r3", "x", { author: "<b>" }),
            rec("r4", "x", { pinnedBy: "" }),
            rec("r5", "x", { at: Number.NaN }),
            rec("r6", "first"),
            rec("r6", "second"),
          ]),
          1,
        ),
      ],
      ROSTER,
    );
    expect(bad.pins.map((p) => [p.ref, p.text])).toEqual([["r6", "first"]]);
    // Malformed payloads change nothing.
    for (const body of [PINS_SNAPSHOT_PREFIX + "{", PINS_SNAPSHOT_PREFIX + "[]", PINS_SNAPSHOT_PREFIX + '{"v":"2","pins":[]}', PIN_MSG_PREFIX + '{"op":"move","ref":"r1","v":1}', PIN_MSG_PREFIX + '{"op":"pin","ref":"r1","v":0}', PIN_MSG_PREFIX + '{"op":"pin","ref":"r1","v":1e300}']) {
      expect(applyPins([msg(MAYA, body, 1)], ROSTER)).toEqual({ v: 0, snapV: 0, pins: [] });
    }
  });

  it("equal_version_tiebreak_by_issued_at_then_issuer", () => {
    const a = msg(MAYA, encodePinsSnapshot(2, [rec("ra", "maya's")]), 1, 100);
    const b = msg(OWNER, encodePinsSnapshot(2, [rec("rb", "owner's")]), 2, 200);
    // The later issue time wins, whatever order the messages arrived in.
    expect(applyPins([a, b], ROSTER).pins.map((p) => p.ref)).toEqual(["rb"]);
    expect(applyPins([b, a], ROSTER).pins.map((p) => p.ref)).toEqual(["rb"]);
    // Equal times: the greater issuer address wins.
    const c = msg(MAYA, encodePinsSnapshot(2, [rec("ra", "maya's")]), 1, 300);
    const d = msg(OWNER, encodePinsSnapshot(2, [rec("rb", "owner's")]), 2, 300);
    expect(applyPins([c, d], ROSTER).pins.map((p) => p.ref)).toEqual(["ra"]);
    expect(applyPins([d, c], ROSTER).pins.map((p) => p.ref)).toEqual(["ra"]);
    // Without a send time the receipt time is the issue time.
    expect(applyPins([msg(OWNER, encodePinsSnapshot(2, [rec("rb", "x")]), 50), msg(MAYA, encodePinsSnapshot(2, [rec("ra", "y")]), 60)], ROSTER).pins.map((p) => p.ref)).toEqual(["ra"]);
  });

  it("snapshot_merge_is_order_independent_and_idempotent", () => {
    const posts = ["a", "b", "c", "d", "e"].map((t, i) => post(BEN, t, i + 1));
    const r = (t: string) => ref(BEN, t);
    const events = [
      pin(MAYA, r("a"), 1, 10),
      pin(OWNER, r("b"), 2, 11),
      pin(MAYA, r("c"), 2, 12),
      unpin(OWNER, r("a"), 3, 13),
      msg(OWNER, encodePinsSnapshot(3, [rec(r("b"), "b"), rec(r("d"), "d")]), 14),
      pin(MAYA, r("e"), 4, 15),
      msg(BEN, encodePinsSnapshot(9, [rec("rz", "member")]), 16),
      pin(MAYA, r("a"), 5, 17),
    ];
    const want = applyPins([...posts, ...events], ROSTER);
    // A fixed pseudo-random shuffle (no dependency), many times over.
    let x = 7;
    const rnd = () => ((x = (x * 1103515245 + 12345) % 2147483648) / 2147483648);
    for (let i = 0; i < 200; i++) {
      const shuffled = [...events].sort(() => rnd() - 0.5);
      expect(applyPins([...posts, ...shuffled], ROSTER)).toEqual(want);
    }
    // The same messages twice (a re-delivery) give the same state.
    expect(applyPins([...posts, ...events, ...events], ROSTER)).toEqual(want);
    // A snapshot of the state, applied on top, changes nothing.
    const again = applyPins([...posts, ...events, msg(MAYA, encodePinsSnapshot(want.v, want.pins), 99)], ROSTER);
    const wire = (ps: PinRecord[]) => ps.map(({ ref, text, author, pinnedBy, at }) => ({ ref, text, author, pinnedBy, at }));
    expect(wire(again.pins)).toEqual(wire(want.pins));
    // Only the local provenance may differ: Maya's snapshot names Maya, so nothing is "listed by" now.
    expect(again.pins.some((p) => p.pinnerListedBy)).toBe(false);
    expect(want.pins.length).toBeLessThanOrEqual(MAX_PINS);
  });
});
