// L4-WP07 (AR-E5.2, F-14): display names and admin nicknames. Precedence: the daemon roster's
// name and nick (L4-WP05) when present, else hidden control messages from the authenticated MLS
// sender in retained history, else a verified handle, else the short address. Names are chosen
// by each member and never shown as verified; a nickname shows who set it and holds only while
// its issuer is the owner or an admin.
import { describe, expect, it } from "vitest";
import { canNick } from "./memberRoles";
import { cleanName, displayNameOf, encodeName, encodeNick, nameAssertions } from "./groupNames";
import { isControlMessage, NAME_MSG_PREFIX, NICK_MSG_PREFIX } from "../groupControlMessages";
import { plainText } from "../../shell/slices/groups";
import type { GroupMember, GroupMessage, ResolvedIdentity } from "../../bridge/domains";

const OWNER = "0x1111111111111111111111111111111111111111";
const MAYA = "0x2222222222222222222222222222222222222222"; // admin
const RAVI = "0x3333333333333333333333333333333333333333"; // member
const BEN = "0x4444444444444444444444444444444444444444"; // member
const roster = (over: Partial<Record<string, Partial<GroupMember>>> = {}): GroupMember[] =>
  [
    { address: OWNER, role: "owner" as const },
    { address: MAYA, role: "admin" as const },
    { address: RAVI, role: "member" as const },
    { address: BEN, role: "member" as const },
  ].map((m) => ({ ...m, ...(over[m.address] ?? {}) }));
let n = 0;
const m = (sender: string, body: string): GroupMessage => ({ id: String(++n), groupId: "g", sender, body, ts: n });
const face = (address: string, handle: string): ResolvedIdentity => ({ address, network: "x", handle }) as ResolvedIdentity;
const view = (address: string, history: GroupMessage[], r = roster(), faces: Record<string, ResolvedIdentity> = {}) =>
  displayNameOf(address, { roster: r, assertions: nameAssertions(history, r), faces, me: "" });

describe("L4-WP07: group display names", () => {
  it("precedence_roster_over_control_over_handle_over_address", () => {
    const faces = { [RAVI.toLowerCase()]: face(RAVI, "ravi") };
    const history = [m(RAVI, encodeName("Ravi C")), m(MAYA, encodeNick(RAVI, "Gardener"))];
    // Roster first.
    const r1 = roster({ [RAVI]: { name: "Ravi", nick: "Ruler", nickBy: OWNER } });
    expect(view(RAVI, history, r1, faces)).toMatchObject({ primary: 'Ravi "Ruler"', source: "roster" });
    // Then control messages.
    const v = view(RAVI, history, roster(), faces);
    expect(v).toMatchObject({ primary: 'Ravi C "Gardener"', source: "control" });
    expect(v.sub).toContain("nickname set by 0x2222…2222");
    expect(v.sub).toContain("@ravi on x");
    // Then the verified handle, then the short address.
    expect(view(RAVI, [], roster(), faces)).toMatchObject({ primary: "@ravi", source: "handle" });
    expect(view(RAVI, [], roster(), {})).toMatchObject({ primary: "0x3333…3333", source: "address" });
    // A name is never shown as verified.
    expect(JSON.stringify(v)).not.toMatch(/verified/i);
  });

  it("self_name_only_from_subject", () => {
    // A cname1 names its own sender, whatever it claims.
    const history = [m(BEN, NAME_MSG_PREFIX + JSON.stringify({ name: "Ravi", subject: RAVI }))];
    expect(view(RAVI, history).primary).toBe("0x3333…3333");
    expect(view(BEN, history).primary).toBe("Ravi");
  });

  it("nick_only_from_owner_or_admin_current_role", () => {
    expect(view(RAVI, [m(BEN, encodeNick(RAVI, "Sleepy"))]).primary).toBe("0x3333…3333");
    expect(view(RAVI, [m(MAYA, encodeNick(RAVI, "Gardener"))]).primary).toBe('"Gardener"');
    expect(view(RAVI, [m(OWNER, encodeNick(RAVI, "Boss pick"))]).primary).toBe('"Boss pick"');
  });

  it("admin_cannot_nick_owner_or_admin", () => {
    expect(canNick("admin", "owner")).toBe(false);
    expect(canNick("admin", "admin")).toBe(false);
    expect(canNick("admin", "member")).toBe(true);
    expect(canNick("owner", "admin")).toBe(true);
    expect(canNick("owner", "owner")).toBe(false);
    expect(canNick("member", "guest")).toBe(false);
    expect(canNick(null, "member")).toBe(false);
    const r = roster({ [BEN]: { role: "admin" } });
    expect(view(OWNER, [m(MAYA, encodeNick(OWNER, "x"))], r).primary).toBe("0x1111…1111");
    expect(view(BEN, [m(MAYA, encodeNick(BEN, "y"))], r).primary).toBe("0x4444…4444");
    expect(view(MAYA, [m(OWNER, encodeNick(MAYA, "Second"))], r).primary).toBe('"Second"');
  });

  it("nick_lapses_on_issuer_demotion", () => {
    const history = [m(MAYA, encodeNick(RAVI, "Gardener"))];
    expect(view(RAVI, history).primary).toBe('"Gardener"');
    expect(view(RAVI, history, roster({ [MAYA]: { role: "member" } })).primary).toBe("0x3333…3333");
    // The roster nickname lapses the same way.
    const r = roster({ [MAYA]: { role: "member" }, [RAVI]: { nick: "Gardener", nickBy: MAYA } });
    expect(view(RAVI, [], r).primary).toBe("0x3333…3333");
  });

  it("latest_assertion_wins_by_history_order", () => {
    const history = [m(RAVI, encodeName("Ravi")), m(RAVI, encodeName("Ravi K")), m(MAYA, encodeNick(RAVI, "A")), m(OWNER, encodeNick(RAVI, "B"))];
    expect(view(RAVI, history).primary).toBe('Ravi K "B"');
    // A null nick clears it; an empty name clears the name.
    expect(view(RAVI, [...history, m(OWNER, encodeNick(RAVI, null)), m(RAVI, encodeName(""))]).primary).toBe("0x3333…3333");
  });

  it("name_rules_length_and_control_chars", () => {
    expect(cleanName("  Ana  ")).toBe("Ana");
    expect(cleanName("A\u0001na\u0007")).toBe("Ana");
    // Bidi overrides and zero-width characters cannot disguise a name.
    expect(cleanName("Ana‮gnp.exe")).toBe("Anagnp.exe");
    expect(cleanName("A​na")).toBe("Ana");
    // NFC, 1 to 40 characters.
    expect(cleanName("José")).toBe("José");
    expect(cleanName("x".repeat(40))).toBe("x".repeat(40));
    expect(cleanName("x".repeat(41))).toBeNull();
    expect(cleanName("   ")).toBeNull();
    expect(cleanName(42 as unknown as string)).toBeNull();
    // A malformed control message is ignored.
    expect(view(RAVI, [m(RAVI, NAME_MSG_PREFIX + "{not json")]).primary).toBe("0x3333…3333");
    expect(view(RAVI, [m(RAVI, encodeName("x".repeat(41)))]).primary).toBe("0x3333…3333");
  });

  it("a_name_cannot_take_the_shape_of_another_label", () => {
    // "You", a verified handle, an admin nickname and an address are labels this display uses.
    for (const bad of ["You", "you", " YOU ", "@alice", 'Bob "Owner"', "0x8f3a…91c2", "0x8f3a...91c2", "0x" + "ab".repeat(20)]) {
      expect(cleanName(bad), bad).toBeNull();
    }
    expect(view(RAVI, [m(RAVI, encodeName("You"))]).primary).toBe("0x3333…3333");
    expect(view(RAVI, [m(MAYA, encodeNick(RAVI, "@ravi"))]).primary).toBe("0x3333…3333");
    // Role words, reserved words, look-alike letters, full-width forms and spacing do not get around it.
    for (const bad of [
      "Bob (admin)", "The Owner", "Hermes", "verified Ana", "Read-only Rui", "Y o u", "Y\u043Eu", "\uFF20alice", "\u201CBoss\u201D",
      "\uFF59\uFF4F\uFF55", "0X8F3A91C2", "0x\u0430b12cd34", "ab".repeat(20), "Mr 0xdeadbeef",
    ]) {
      expect(cleanName(bad), bad).toBeNull();
    }
    // Whitespace is collapsed.
    expect(cleanName("Ana\u00a0\u00a0  Lee")).toBe("Ana Lee");
    // Ordinary names stay.
    expect(cleanName("Young")).toBe("Young");
    expect(cleanName("Ana @ home")).toBe("Ana @ home");
    expect(cleanName("0xford")).toBe("0xford");
  });

  it("invisible_and_reordering_characters_and_mark_runs_are_removed", () => {
    expect(cleanName("A\u061Cna\u180E\u00AD")).toBe("Ana");
    expect(cleanName("A\u2028na\u2029")).toBe("Ana");
    expect(cleanName("\u3164")).toBeNull();
    expect(cleanName("\u115F\u1160")).toBeNull();
    // At most three combining marks in a row; ordinary Vietnamese and Devanagari stay as written.
    expect(cleanName("a\u0301\u0302\u0303\u0304\u0305b")).toBe("a\u0301\u0302\u0303b".normalize("NFC"));
    expect(cleanName("Nguy\u1ec5n")).toBe("Nguy\u1ec5n");
    expect(cleanName("\u0915\u094d\u0937\u093f")).toBe("\u0915\u094d\u0937\u093f");
  });

  it("a_name_that_collides_shows_the_address_in_the_sub_line", () => {
    const faces = { [BEN.toLowerCase()]: face(BEN, "ravi") };
    // Ravi and Ben both call themselves "Ravi"; and Ben's handle is @ravi too.
    const history = [m(RAVI, encodeName("Ravi")), m(BEN, encodeName("Ravi"))];
    expect(view(RAVI, history, roster(), faces).sub).toContain("0x3333…3333");
    expect(view(BEN, history, roster(), faces).sub).toContain("0x4444…4444");
    // No collision, no suffix.
    expect(view(RAVI, [m(RAVI, encodeName("Ravi"))]).sub).not.toContain("0x3333");
  });

  it("typed_prefix_stripped_by_plainText", () => {
    const typed = NAME_MSG_PREFIX + JSON.stringify({ name: "Owner" });
    const sent = plainText(typed);
    expect(sent.startsWith("\u0001")).toBe(false);
    expect(isControlMessage(sent)).toBe(false);
    expect(view(RAVI, [m(RAVI, sent)]).primary).toBe("0x3333…3333");
  });

  it("new_prefixes_are_control", () => {
    expect(isControlMessage(encodeName("Ana"))).toBe(true);
    expect(isControlMessage(encodeNick(RAVI, "x"))).toBe(true);
    expect(NAME_MSG_PREFIX).toBe("\u0001cname1:");
    expect(NICK_MSG_PREFIX).toBe("\u0001cnick1:");
  });
});
