// Control messages ride the group relay next to chat and are never shown in the conversation:
// `cbind1:` verified social bindings (ADR-2026-08-30 D1), `cdlink1:` DeviceLink shares (HUP-S8.1) and
// `\u0001clink1:` group identity links (L4-WP08, frozen L4 section 3.1).
// L4-WP07: `cname1:` a member's own name ({name}) and `cnick1:` an owner/admin nickname
// ({subject, nick|null}), both read only from the authenticated MLS sender (groupNames.ts).
// L4-WP10: `cpin1:` a pin or unpin ({op, ref, v}) and `cpins1:` a pins snapshot ({v, pins}), both
// counted only while the sender's current role is owner or admin (groups/groupPins.ts).
import { DEVICE_LINKS_MSG_PREFIX, SOCIAL_BINDING_MSG_PREFIX } from "../bridge/domains";

export const NAME_MSG_PREFIX = "\u0001cname1:";
export const NICK_MSG_PREFIX = "\u0001cnick1:";
/** A member's signed group identity link (`CommsLinkPayload`, L4-WP08). */
export const COMMS_LINK_MSG_PREFIX = "\u0001clink1:";
/** A member's signed unlink of that link (same payload shape, the unlink statement; L4-WP08d). */
export const COMMS_UNLINK_MSG_PREFIX = "\u0001cunlink1:";

export const PIN_MSG_PREFIX = "\u0001cpin1:";
export const PINS_SNAPSHOT_PREFIX = "\u0001cpins1:";

const CONTROL_PREFIXES = [SOCIAL_BINDING_MSG_PREFIX, DEVICE_LINKS_MSG_PREFIX, NAME_MSG_PREFIX, NICK_MSG_PREFIX, COMMS_LINK_MSG_PREFIX, COMMS_UNLINK_MSG_PREFIX, PIN_MSG_PREFIX, PINS_SNAPSHOT_PREFIX];

export const isControlMessage = (body: string): boolean => CONTROL_PREFIXES.some((p) => body.startsWith(p));

/** The messages a member reads: everything except control messages. */
export function visibleConversation<M extends { body: string }>(messages: M[]): M[] {
  return messages.filter((m) => !isControlMessage(m.body));
}
