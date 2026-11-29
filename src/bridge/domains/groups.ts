// citrate-core: bridge domain `groups`, moved verbatim from src/bridge/domains.ts by L0-WP05
// (planset v060). src/bridge/domains.ts re-exports it, so imports from "../bridge/domains" keep
// working. The owning lane is the row for this path in .agentile/v60-ownership.map.

// ── C-19 groups: secure 1:1 + group comms, admin RBAC (lane s3) ──
export type GroupRole = "owner" | "admin" | "member" | "guest" | "agent";
export interface GroupMember {
  address: string;
  role: GroupRole;
  /** The member's self-set name from the daemon roster (L4-WP05); null when the daemon has none. */
  name?: string | null;
  /** The owner/admin nickname for this member from the daemon roster (L4-WP05). */
  nick?: string | null;
  /** The comms address of the owner or admin who set `nick`. */
  nickBy?: string | null;
}
export interface Group {
  id: string;
  /** Human name (the daemon stores it; `list` returns it). Amended in post-S0 (CX-S3.5). */
  name: string;
  owner: string;
  kind: "dm" | "channel" | "forum";
  members: GroupMember[];
}
export interface GroupMessage {
  id: string;
  groupId: string;
  sender: string;
  body: string;
  /** The sort key: `sentAt` when it is trusted (see `sendTimeTrust`), else `receivedAt`. Retained
   *  history from before L4-WP04 carries only `ts`, which was the receipt time. */
  ts: number;
  /** The sender's send time, stamped inside the MLS plaintext (citrate-comms L4-WP06); null from an
   *  older daemon or sender. A claim by the sender's clock, so it orders the thread only when trusted. */
  sentAt?: number | null;
  /** When this device received the message: the daemon's decrypt time, else the bridge's read time. */
  receivedAt?: number;
}

/** A send time may be at most this far ahead of the receive time and still be trusted (clock skew). */
export const SENT_AT_MAX_AHEAD_MS = 5 * 60_000;
/** A send time may be at most this far behind the receive time and still be trusted (a member offline
 *  for weeks still delivers in send order; anything older is a wrong clock). */
export const SENT_AT_MAX_BEHIND_MS = 30 * 24 * 60 * 60_000;

/** How far a sender's claimed send time can be believed, against this device's receive time:
 *  "trusted" inside the window, "ahead" or "behind" outside it, "none" when there is no send time. */
export type SendTimeTrust = "trusted" | "ahead" | "behind" | "none";
export function sendTimeTrust(sentAt: number | null | undefined, receivedAt: number): SendTimeTrust {
  // An unusable receive time cannot vouch for any send time (fail closed: never "trusted").
  if (sentAt == null || !Number.isFinite(sentAt) || !Number.isFinite(receivedAt)) return "none";
  if (sentAt > receivedAt + SENT_AT_MAX_AHEAD_MS) return "ahead";
  if (sentAt < receivedAt - SENT_AT_MAX_BEHIND_MS) return "behind";
  return "trusted";
}
export interface GroupsDomain {
  create(kind: Group["kind"], name: string): Promise<Group>;
  list(): Promise<Group[]>;
  /** This member's own comms address (what the rosters key on) — used to exclude self from the People directory. */
  selfAddress(): Promise<string>;
  join(groupId: string): Promise<void>;
  /**
   * Owner-invite: add a member who has published a key package to the shared relay. The daemon
   * produces + publishes the MLS welcome; the invitee then `join`s. Amended post-S0 (CX-S3.5).
   */
  addMember(groupId: string, address: string): Promise<void>;
  roster(groupId: string): Promise<GroupMember[]>;
  /** Change a member's role: `groups_assign_role`, a `grantRole` request the comms daemon signs
   *  with this device's comms key (#637). The bundled daemon is older than 0.6.0, so it rejects
   *  with ROLE_CHANGES_NEED_NEWER_DAEMON (groupRoles.ts) until the daemon pin moves. */
  assignRole(groupId: string, address: string, role: GroupRole): Promise<void>;
  /** Atomic offboard — drops all four planes in one epoch (ADR-001). */
  offboard(groupId: string, address: string): Promise<void>;
  send(groupId: string, body: string): Promise<void>;
  messages(groupId: string): Promise<GroupMessage[]>;
  /**
   * Flag-A — the networked relay-link health for the status chip. One of:
   * `"idle"` (daemon not started) · `"local"` (in-process relay) · `"connecting"` (up, unconfirmed) ·
   * `"connected"` · `"reconnecting"` (link down, the daemon is redialing) · `"degraded"` (link down, ops failing). Reported, never a fake — a bounded read.
   */
  relayStatus(): Promise<string>;
}
