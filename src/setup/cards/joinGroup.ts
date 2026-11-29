// =====================================================================
// citrate-core: setup card "join-group" (L3-WP05, lanes/L3 section L3-WP05 table)
//
// Done when you are in at least one group. Data source (Rule 7): the comms roster read
// (Store.refreshPeople: groups.list, then each group's roster, folded into myGroups and
// peopleState). The read runs when Groups opens, so "not read yet" is said as such, never as
// "no groups".
// =====================================================================
import type { CardProgress, SetupCardDef } from "../types";

export const JOIN_GROUP_SOURCE = "comms roster read (groups.list and each group's roster)";

const at = (status: CardProgress["status"], detail: string): CardProgress => ({ status, detail, source: JOIN_GROUP_SOURCE, pct: null });

export const joinGroupCard: SetupCardDef = {
  id: "join-group",
  setup: "network",
  ownerLane: "L3",
  eyebrow: "Groups",
  title: "Join a group",
  why: "Chat and work with the people you trust, end to end encrypted.",
  teach: { changes: "Your computer joins the group's encrypted channel with an invite." },
  order: 60,
  agentOfferable: true,
  progress: ({ s }) => {
    if (!Array.isArray(s.myGroups)) return at("unavailable", "Your groups could not be read.");
    if (s.myGroups.length > 0) return at("done", s.myGroups.length === 1 ? "You are in 1 group." : `You are in ${s.myGroups.length} groups.`);
    switch (s.peopleState) {
      case "ready":
        return at("todo", "You are not in a group yet.");
      case "loading":
        return at("todo", "Your groups have not been read yet. Open Groups to check.");
      default:
        return at("unavailable", "Your groups could not be read: the comms service did not answer.");
    }
  },
  action: { kind: "route", label: "Open groups", route: "groups/chat" },
};
