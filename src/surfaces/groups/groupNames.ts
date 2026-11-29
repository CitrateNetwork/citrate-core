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

// C0/C1 controls, bidi embeddings, overrides and isolates, zero-width and BOM characters.
const UNSAFE = /[\u0000-\u001f\u007f-\u009f​-‏‪-‮⁠-⁤⁦-⁩﻿]/g;

/** A name as shown: NFC, unsafe characters removed, trimmed, 1 to 40 characters; else null. */
export function cleanName(raw: unknown): string | null {
  if (typeof raw !== "string") return null;
  const v = raw.normalize("NFC").replace(UNSAFE, "").trim();
  const len = [...v].length;
  return len >= 1 && len <= NAME_MAX ? v : null;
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

export const shortAddr = (a: string): string => (!a ? "—" : a.length > 12 ? `${a.slice(0, 6)}…${a.slice(-4)}` : a);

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
  if (nick) subParts.push(`nickname set by ${ctx.me && nick.by === ctx.me ? "you" : shortAddr(nick.by)}`);
  if (name || nick) {
    if (face) subParts.push(`${handle} on ${face.network}`);
    const primary = name && nick ? `${name} "${nick.nick}"` : name ? name : `"${(nick as { nick: string }).nick}"`;
    const source = rosterName || rosterNickOk ? "roster" : "control";
    return { primary, sub: subParts.join(" · "), source };
  }
  if (face) return { primary: handle, sub: "", source: "handle" };
  return { primary: shortAddr(address), sub: "", source: "address" };
}
