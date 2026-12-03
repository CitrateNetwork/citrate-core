// L3-WP15 mention/reply inbox source. Data source (Rule 7): GroupActivity emitted by
// shell/slices/groups from newly merged comms-member-daemon groups_messages rows. The producer
// filters own/restored/control messages and deduplicates by group/message ref. This source only
// writes the in-app Inbox; it never posts an OS notification or a second toast.
import { onGroupActivity } from "../../surfaces/groups/groupActivity";
import { inboxSlice } from "../inboxSlice";
import type { InboxItem, InboxSource } from "../types";

const plain = (value: string, max: number): string => {
  const clean = value.replace(/[<>\u0000-\u001f\u007f]/g, " ").replace(/\s+/g, " ").trim();
  return clean.length <= max ? clean : clean.slice(0, max - 1).trimEnd() + "…";
};

export const mentionsSource: InboxSource = {
  id: "mentions",
  start(push) {
    return onGroupActivity((activity) => {
      // A late daemon event after sign-out must not repopulate a signed-out Inbox.
      if (inboxSlice.get().identityScope === null) return;
      if (activity.kind !== "mention" && activity.kind !== "reply-to-me") return;
      const item: InboxItem = {
        id: `mentions:${activity.groupId}:${activity.ref}`,
        kind: "mention",
        title: activity.kind === "reply-to-me" ? "Reply to your group message" : "Mentioned you in a group",
        detail: plain(activity.preview, 180),
        at: activity.at,
        // The Inbox contract accepts canonical routes only; message-ref deep linking needs
        // a separate route contract before it can be used here.
        route: "groups/chat",
        sourceId: "mentions",
        sticky: false,
        read: false,
      };
      push([item]);
    });
  },
};
