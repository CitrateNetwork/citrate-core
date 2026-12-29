// =====================================================================
// citrate-core — Groups › Chat › Alerts (0.5.4 FL design, board 02).
//
// An alert points at the screen where you act. It never carries an approve button (HIC standard:
// approvals live in the thread or the review sheet, rendered by core). Every alert comes from data
// this device holds:
//   draft    a Hermes round draft in a group where you are an owner or admin (group messages)
//   answer   Hermes answered a message you sent (group messages)
//   invite   someone asked to join with an invite you made (the relay's claims inbox, invites.rs)
// Rounds and cluster alerts come from round events and cluster changes; neither has a source on
// this network today, so none are made up.
// =====================================================================
import type { GroupMessage, GroupRole, IncomingRequest } from "../../bridge/domains";
import { decodeHermes, inThread, legacyMessageRef, messageKey, messageRef, refResolver } from "./groupEnvelope";
import { isOwnAnswer } from "./groupHermes";

export interface GroupAlert {
  key: string;
  kind: "draft" | "answer" | "invite";
  /** The chip word. */
  tag: "HIC-1" | "Hermes" | "Invite";
  text: string;
  groupId: string;
  /** Where the alert opens. */
  route: "groups/chat" | "groups/members";
}

export interface AlertInput {
  groups: { id: string; name: string }[];
  history: Record<string, GroupMessage[]>;
  /** Your role per group id (null when not known). */
  roles: Record<string, GroupRole | null>;
  /** Waiting requests per group id you manage. */
  requests: Record<string, IncomingRequest[]>;
  me: string;
  /** Refs of the Hermes answers this device posted (groupHermes.ownAnswers). */
  ownAnswers?: Set<string>;
}

const short = (a: string) => (a.length > 12 ? `${a.slice(0, 6)}…${a.slice(-4)}` : a);

export function groupAlerts(i: AlertInput): GroupAlert[] {
  const out: GroupAlert[] = [];
  const me = i.me.toLowerCase();
  for (const g of i.groups) {
    const msgs = i.history[g.id]?.filter(m => m.groupId === g.id) ?? [];
    const role = i.roles[g.id] ?? null;
    // A Hermes answer points at a message by ref; the resolver names a message only when exactly one
    // has that ref (L4-WP04b), so a colliding message cannot make an answer look like it is to you.
    // Over the messages the thread shows, so alerts and the thread agree on what a ref names.
    const resolve = refResolver(msgs.filter(inThread));
    const isMine = (m: GroupMessage) => m.sender.toLowerCase() === me;
    const mine = new Set(msgs.filter(isMine).map(messageKey));
    for (const m of msgs) {
      const h = decodeHermes(m.body);
      if (!h) continue;
      const ref = messageRef(g.id, m.sender, m.body);
      if (h.draft && (role === "owner" || role === "admin")) {
        const verified = isMine(m) && isOwnAnswer(i.ownAnswers, { ref, legacyRef: legacyMessageRef(m.sender, m.body) });
        out.push(
          verified
            ? { key: "d" + g.id + ref + m.id, kind: "draft", tag: "HIC-1", text: `${g.name} has a round draft waiting for an owner or admin to review: ${h.draft.title}`, groupId: g.id, route: "groups/chat" }
            : { key: "d" + g.id + ref + m.id, kind: "draft", tag: "Hermes", text: `${short(m.sender)} posted a round draft as a Hermes answer in ${g.name} (not verified): ${h.draft.title}`, groupId: g.id, route: "groups/chat" },
        );
      }
      const to = resolve(h.to);
      if (to !== undefined && mine.has(to) && !isMine(m)) {
        out.push({ key: "a" + g.id + ref + m.id, kind: "answer", tag: "Hermes", text: `${short(m.sender)} posted a Hermes answer to your message in ${g.name} (not verified)`, groupId: g.id, route: "groups/chat" });
      }
    }
    for (const r of i.requests[g.id] ?? []) {
      if (r.group !== g.id || (role !== "owner" && role !== "admin")) continue;
      out.push({ key: "i" + g.id + r.inviteId + r.address, kind: "invite", tag: "Invite", text: `${short(r.address)} asked to join ${g.name}${r.inviteLabel ? ` (invite for ${r.inviteLabel})` : ""}`, groupId: g.id, route: "groups/members" });
    }
  }
  // Newest last in history, so show the most recent first.
  return out.reverse();
}
