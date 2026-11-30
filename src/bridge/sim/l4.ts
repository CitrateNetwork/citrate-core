// L4 bridge impl, SIM (web/dev): `bridge.conversations` in the browser preview (src/bridge/lanes/l4.ts).
// The preview has no backend for L4, so each member throws `Unavailable` (src/bridge/types.ts)
// unless the prototype Store holds an honest answer (Rule 1).
//
// L4-WP03: the preview has no sealed store, so group history is kept for the session only, and
// every history member says so in its `Unavailable` error (the groups slice shows it).
import type { ConversationsDomain } from "../lanes/l4";
import { Unavailable } from "../types";
import type { SimHost } from "./index";

/** Why the preview keeps no group history on disk. */
export const SESSION_ONLY_HISTORY = "the browser preview has no sealed store, so group history is kept for this session only";

/** Why the preview has no group identity link: there is no wallet or comms identity in it. */
export const NO_COMMS_LINK = "the browser preview has no wallet or group identity, so there is no group identity link";

export function simConversations(_host: SimHost): ConversationsDomain {
  const none = (op: string) => Promise.reject(new Unavailable("conversations", op, SESSION_ONLY_HISTORY));
  const noLink = (op: string) => Promise.reject(new Unavailable("conversations", op, NO_COMMS_LINK));
  return {
    historyLoad: () => none("historyLoad"),
    historyAppend: () => none("historyAppend"),
    historyErase: () => none("historyErase"),
    historyImportLegacy: () => none("historyImportLegacy"),
    commsLinkRequest: () => noLink("commsLinkRequest"),
    commsLinkStatement: () => noLink("commsLinkStatement"),
    commsLinkApprove: () => noLink("commsLinkApprove"),
    commsLinkExport: () => noLink("commsLinkExport"),
    commsLinkIngest: () => noLink("commsLinkIngest"),
    commsLinkForget: () => noLink("commsLinkForget"),
    // Sign-out in the preview: nothing was kept, so there is nothing to erase.
    commsLinkErase: () => Promise.resolve(),
    commsLinkEraseNotice: () => Promise.resolve(null),
    commsUnlinkRequest: () => noLink("commsUnlinkRequest"),
    commsUnlinkApprove: () => noLink("commsUnlinkApprove"),
    commsUnlinkExport: () => noLink("commsUnlinkExport"),
    commsUnlinkIngest: () => noLink("commsUnlinkIngest"),
  };
}
