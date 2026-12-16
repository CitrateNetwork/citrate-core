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
/** Why the preview keeps no media (L4-WP18): a chip says the file was kept as a name only. */
export const NO_MEDIA_STORE = "the browser preview has no sealed media store";

export function simConversations(_host: SimHost): ConversationsDomain {
  const none = (op: string) => Promise.reject(new Unavailable("conversations", op, SESSION_ONLY_HISTORY));
  const noLink = (op: string) => Promise.reject(new Unavailable("conversations", op, NO_COMMS_LINK));
  return {
    historyLoad: () => none("historyLoad"),
    historyAppend: () => none("historyAppend"),
    historyErase: () => none("historyErase"),
    historyImportLegacy: () => none("historyImportLegacy"),
    historyRemovalBegin: () => none("historyRemovalBegin"),
    historyRemovalCancel: () => none("historyRemovalCancel"),
    historyRemovalSettle: () => none("historyRemovalSettle"),
    historyClaim: () => none("historyClaim"),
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
    mediaPut: () => Promise.reject(new Unavailable("conversations", "mediaPut", NO_MEDIA_STORE)),
    mediaGet: () => Promise.reject(new Unavailable("conversations", "mediaGet", NO_MEDIA_STORE)),
    mediaDelete: () => Promise.reject(new Unavailable("conversations", "mediaDelete", NO_MEDIA_STORE)),
    mediaPick: () => Promise.reject(new Unavailable("conversations", "mediaPick", NO_MEDIA_STORE)),
    mediaUsage: () => Promise.reject(new Unavailable("conversations", "mediaUsage", NO_MEDIA_STORE)),
    mediaPinned: () => Promise.reject(new Unavailable("conversations", "mediaPinned", NO_MEDIA_STORE)),
    mediaPin: () => Promise.reject(new Unavailable("conversations", "mediaPin", NO_MEDIA_STORE)),
    mediaEraseAll: () => Promise.reject(new Unavailable("conversations", "mediaEraseAll", NO_MEDIA_STORE)),
    // L4-WP07b: the preview has no comms daemon, so names cannot be signed here.
    setName: () => Promise.reject(new Unavailable("conversations", "setName", "names are set in the desktop app (the comms daemon signs them)")),
    setNick: () => Promise.reject(new Unavailable("conversations", "setNick", "nicknames are set in the desktop app (the comms daemon signs them)")),
  };
}
