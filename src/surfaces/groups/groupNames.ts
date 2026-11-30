// =====================================================================
// citrate-core — Groups: display names and admin nicknames (0.6.0 L4-WP07, AR-E5.2, F-14).
//
// A member chooses their own name; the owner or an admin may give a member a nickname. Precedence:
//   1. the daemon roster's `name` / `nick` (citrate-comms L4-WP05, durable, signed assertions);
//   2. hidden control messages in retained history, read only from the authenticated MLS sender:
//      `\u0001cname1:{name}` names its own sender, `\u0001cnick1:{subject,nick}` counts only while
//      its sender is the owner or an admin allowed to name that member (canNick);
//   3. a verified handle (social bindings; WP08 later adds the comms link);
//   4. the short address.
// The latest assertion in history order wins. A name is never shown as verified; a nickname always
// says who set it, and the full address is on hover.
//
// Data source (Rule 7): the group roster (`groups_roster`) and the retained history
// (shell/slices/groups), both from the comms-member-daemon; faces from `social.resolve`.
// =====================================================================
import type { GroupMember, GroupMessage, GroupRole, ResolvedIdentity } from "../../bridge/domains";
import { NAME_MSG_PREFIX, NICK_MSG_PREFIX } from "../groupControlMessages";
import { canNick } from "./memberRoles";

export const NAME_MAX = 40;

/** L4-WP07b: an older comms daemon's answer to `groups_set_name` / `groups_set_nick` (comms.rs
 *  NAMES_NEED_NEWER_DAEMON). On it, the name goes as the hidden control message instead. */
export const NAMES_NEED_NEWER_DAEMON = "Names need the 0.6.0 comms daemon; the one this app runs is older.";

// C0/C1 controls, the soft hyphen, the Arabic letter mark, Hangul fillers, the Mongolian vowel
// separator, zero-width, line and paragraph separators, bidi embeddings, overrides and isolates,
// invisible operators and the BOM: characters that hide, reorder or blank a name.
const UNSAFE = /[\u0000-\u001f\u007f-\u009f\u00ad\u061c\u115f\u1160\u180e\u200b-\u200f\u2028-\u202e\u2060-\u2064\u2066-\u2069\u3164\ufeff\uffa0]/g;
// More than three combining marks in a row only stacks (and overflows the row). Three keeps every
// script's ordinary sequences (Vietnamese, Thai, Devanagari) intact.
const MARK_RUN = /(\p{M}{3})\p{M}+/gu;
// Look-alike letters (Cyrillic, Greek, small capitals) folded to the Latin letter they imitate, so
// the checks below see what a reader sees. Full-width forms are folded by NFKC first.
const CONFUSABLE: Record<string, string> = { "\u0430": "a", "\u0435": "e", "\u043e": "o", "\u0440": "p", "\u0441": "c", "\u0443": "y", "\u0445": "x", "\u0456": "i", "\u0458": "j", "\u0455": "s", "\u0501": "d", "\u051b": "q", "\u051d": "w", "\u04bb": "h", "\u0432": "b", "\u03bf": "o", "\u03b1": "a", "\u03b5": "e", "\u03b9": "i", "\u03bd": "v", "\u03c5": "u", "\u03c1": "p", "\u03c4": "t", "\u03ba": "k", "\u03c7": "x", "\u0391": "a", "\u0392": "b", "\u0395": "e", "\u039f": "o", "\u03a5": "y", "\u03a7": "x", "\u0131": "i", "\u0261": "g", "\u1d00": "a", "\u1d07": "e", "\u1d0f": "o", "\u1d1c": "u" };
const QUOTES = /["\u201c\u201d\u201e\u201f\u2033\u02ba\u02dd\u030b]/;
// Words that read as a role, the agent or a verification, and "you" (the viewer's own label).
const RESERVED = /(^|[^a-z])(you|owner|admin|admins|member|guest|readonly|read-only|agent|hermes|verified|moderator)([^a-z]|$)/;

/** What a reader sees, for the checks: NFKC, lower case, look-alikes folded, spacing collapsed. */
function skeleton(v: string): string {
  const k = v.normalize("NFKC").toLowerCase();
  return [...k].map((c) => CONFUSABLE[c] ?? c).join("").replace(/\s+/g, " ").trim();
}

/** Whether `v` could read as another label: "You", an @handle, a quoted nickname, a role or reserved
 *  word, or an address (0x plus hex, or 40 hex). */
function shapedLikeLabel(v: string): boolean {
  const k = skeleton(v);
  const tight = k.replace(/ /g, "");
  if (k.startsWith("@") || QUOTES.test(k)) return true;
  if (RESERVED.test(k) || RESERVED.test(tight)) return true;
  return /0x[0-9a-f]{4,}/.test(tight) || /[0-9a-f]{40}/.test(tight);
}

/** A name as shown: unsafe characters removed, at most three marks in a row, NFC, spacing
 *  collapsed, 1 to 40 characters, and not shaped like another label; else null. */
export function cleanName(raw: unknown): string | null {
  if (typeof raw !== "string") return null;
  const v = raw.normalize("NFD").replace(UNSAFE, "").replace(MARK_RUN, "$1").normalize("NFC").replace(/\s+/g, " ").trim();
  const len = [...v].length;
  if (len < 1 || len > NAME_MAX) return null;
  return shapedLikeLabel(v) ? null : v;
}

export const encodeName = (name: string): string => NAME_MSG_PREFIX + JSON.stringify({ name });
export const encodeNick = (subject: string, nick: string | null): string => NICK_MSG_PREFIX + JSON.stringify({ subject, nick });

export interface NameAssertions {
  /** sender (lower case) -> own name, or null when cleared. */
  names: Map<string, string | null>;
  /** subject (lower case) -> nickname and who set it, or null when cleared. */
  nicks: Map<string, { nick: string; by: string } | null>;
}

const parse = (body: string, prefix: string): Record<string, unknown> | null => {
  try {
    const v: unknown = JSON.parse(body.slice(prefix.length));
    return v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
  } catch {
    return null;
  }
};

const roleIn = (roster: GroupMember[], a: string): GroupRole | null => roster.find((r) => r.address.toLowerCase() === a)?.role ?? null;

/** Every name and nickname assertion in `history`, in history order, checked against `roster`. */
export function nameAssertions(history: GroupMessage[], roster: GroupMember[]): NameAssertions {
  const names = new Map<string, string | null>();
  const nicks = new Map<string, { nick: string; by: string } | null>();
  for (const m of history) {
    const sender = m.sender.toLowerCase();
    if (m.body.startsWith(NAME_MSG_PREFIX)) {
      const o = parse(m.body, NAME_MSG_PREFIX);
      if (!o) continue;
      if (o.name === "" || o.name === null) names.set(sender, null);
      else {
        const v = cleanName(o.name);
        if (v) names.set(sender, v);
      }
    } else if (m.body.startsWith(NICK_MSG_PREFIX)) {
      const o = parse(m.body, NICK_MSG_PREFIX);
      if (!o || typeof o.subject !== "string") continue;
      const subject = o.subject.toLowerCase();
      if (subject === sender || !canNick(roleIn(roster, sender), roleIn(roster, subject))) continue;
      if (o.nick === null || o.nick === "") nicks.set(subject, null);
      else {
        const v = cleanName(o.nick);
        if (v) nicks.set(subject, { nick: v, by: sender });
      }
    }
  }
  return { names, nicks };
}

export interface DisplayName {
  primary: string;
  /** The quiet line: who set the nickname, the verified handle. Empty when there is nothing to add. */
  sub: string;
  source: "you" | "roster" | "control" | "handle" | "address";
}

export const shortAddr = (a: string): string => (!a ? "-" : a.length > 12 ? `${a.slice(0, 6)}…${a.slice(-4)}` : a);

export function displayNameOf(
  address: string,
  ctx: { roster: GroupMember[]; assertions: NameAssertions; faces: Record<string, ResolvedIdentity>; me: string },
): DisplayName {
  const a = address.toLowerCase();
  if ((ctx.me && a === ctx.me) || address === "you") return { primary: "You", sub: "", source: "you" };
  const seat = ctx.roster.find((r) => r.address.toLowerCase() === a);
  const rosterName = cleanName(seat?.name);
  const rosterNick = cleanName(seat?.nick);
  const rosterBy = seat?.nickBy ? seat.nickBy.toLowerCase() : "";
  const rosterNickOk = !!rosterNick && !!rosterBy && canNick(roleIn(ctx.roster, rosterBy), seat?.role);
  const ctlName = ctx.assertions.names.get(a) ?? null;
  const ctlNick = ctx.assertions.nicks.get(a) ?? null;
  const name = rosterName ?? ctlName;
  const nick = rosterNickOk ? { nick: rosterNick as string, by: rosterBy } : ctlNick;
  const face = ctx.faces[a];
  const handle = face ? `@${face.handle}` : "";
  const subParts: string[] = [];
  // Two members with the same name (or a name equal to another member's handle) show their
  // addresses, so a look-alike is visible without hovering.
  const collides = (v: string): boolean => {
    const k = v.toLowerCase();
    const others = new Set<string>([...ctx.roster.map((r) => r.address.toLowerCase()), ...ctx.assertions.names.keys()]);
    others.delete(a);
    for (const o of others) {
      const seatO = ctx.roster.find((r) => r.address.toLowerCase() === o);
      const nameO = cleanName(seatO?.name) ?? ctx.assertions.names.get(o) ?? null;
      const handleO = ctx.faces[o]?.handle;
      if ((nameO && nameO.toLowerCase() === k) || (handleO && handleO.toLowerCase() === k)) return true;
    }
    return false;
  };
  if (nick) subParts.push(`nickname set by ${ctx.me && nick.by === ctx.me ? "you" : shortAddr(nick.by)}`);
  if (name || nick) {
    if (face) subParts.push(`${handle} on ${face.network}`);
    const primary = name && nick ? `${name} "${nick.nick}"` : name ? name : `"${(nick as { nick: string }).nick}"`;
    if ((name && collides(name)) || (nick && collides(nick.nick))) subParts.push(shortAddr(address));
    const source = rosterName || rosterNickOk ? "roster" : "control";
    return { primary, sub: subParts.join(" · "), source };
  }
  if (face) return { primary: handle, sub: "", source: "handle" };
  return { primary: shortAddr(address), sub: "", source: "address" };
}
