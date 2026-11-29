// CX bridge impl — groups (C-19), TAURI. Owned by lane s3 (CX-S3).
//
// S3.4: real invokes of the CX-S3.2 groups_* commands. citrate-core spawns the comms-member-daemon
// (#161) and routes these over its UDS socket; the daemon returns lean tuples, which we map onto the
// frozen DTOs. Errors propagate verbatim (Rule 1) — e.g. "comms keyring error…" or "binary not
// bundled…" before the daemon is packaged — so the surface shows the honest state, never a fake room.
//
// Two frozen-contract gaps are HONORED, not faked, and tracked for an S0 amendment:
//   1. `Group` has no `name`; the daemon stores one and `list` returns it, but the DTO can't carry
//      it — so persistent channel names need an S0 `name` field. The slice keeps session names.
//   2. the domain has no `addMember`; owner-invite (the daemon's add_member) needs an S0 command.
//
// L4-WP04 (planset v060): groups_messages returns MsgRow and groups_roster RosterRow objects
// (src-tauri/src/comms.rs). Data source (Rule 7): the comms-member-daemon Poll and Roster answers.
// The send time is the sender's claim; it orders the thread only inside the trust window
// (`sendTimeTrust`), else the receive time does.
import { invoke } from "./invoke";
import { sendTimeTrust, type Group, type GroupMember, type GroupMessage, type GroupRole, type GroupsDomain } from "../domains";

/** Drains in this app run, for message ids (see `messages`). */
let drainSeq = 0;

/** The id of the `i`th message of drain number `batch`, received at `at` ms. Unique per app run and
 *  across runs (the time differs). */
export function messageId(groupId: string, at: number, batch: number, i: number): string {
  return `${groupId}:rx${at}.${batch}:${i}`;
}

/** (id, name) rows as the Rust groups_list tuples arrive in JS. */
type Pair = [string, string];

/** A groups_roster row (Rust `RosterRow`, camelCase). An older core build omits the names. */
interface RosterRow {
  address: string;
  role: string;
  name?: string | null;
  nick?: string | null;
  nickBy?: string | null;
}

/** A groups_messages row (Rust `MsgRow`, camelCase). */
interface MsgRow {
  sender: string;
  body: string;
  sentAtMs?: number | null;
  receivedAtMs?: number | null;
}

function toMembers(rows: RosterRow[]): GroupMember[] {
  return rows.map((r) => ({
    address: r.address,
    role: r.role as GroupRole,
    name: r.name ?? null,
    nick: r.nick ?? null,
    nickBy: r.nickBy ?? null,
  }));
}

export const tauriGroups: GroupsDomain = {
  async create(kind, name): Promise<Group> {
    const id = await invoke<string>("groups_create", { name });
    // Compose the frozen Group from the fresh roster (the daemon seeds the owner as sole member).
    const members = toMembers(await invoke<RosterRow[]>("groups_roster", { group: id }));
    const owner = members.find((m) => m.role === "owner")?.address ?? "";
    return { id, name, owner, kind, members };
  },
  async list(): Promise<Group[]> {
    const rows = await invoke<Pair[]>("groups_list"); // (id, name)
    return rows.map(([id, name]) => ({ id, name, owner: "", kind: "channel" as Group["kind"], members: [] }));
  },
  async selfAddress(): Promise<string> {
    return invoke<string>("groups_self_address");
  },
  async join(groupId) {
    await invoke("groups_join", { group: groupId });
  },
  async addMember(groupId, address) {
    await invoke("groups_add_member", { group: groupId, member: address });
  },
  async roster(groupId) {
    return toMembers(await invoke<RosterRow[]>("groups_roster", { group: groupId }));
  },
  async assignRole(groupId, address, role) {
    await invoke("groups_assign_role", { group: groupId, member: address, role });
  },
  async offboard(groupId, address) {
    await invoke("groups_offboard", { group: groupId, member: address });
  },
  async send(groupId, body) {
    await invoke("groups_send", { group: groupId, text: body });
  },
  async messages(groupId): Promise<GroupMessage[]> {
    const rows = await invoke<MsgRow[]>("groups_messages", { group: groupId });
    // The command carries no message id, and each call DRAINS the mailbox, so an index alone repeats
    // on every drain (the second drain's first message had the first drain's id and was deduped
    // away). The key is the drain time plus the index, unique across drains. A per-app-run counter
    // keeps two drains in the same millisecond apart (a poll plus the drain after a send); the time
    // keeps ids apart across restarts, since history is kept on disk.
    // `ts` is the sender's send time when it is trusted, else when this device received the
    // message (the daemon's decrypt time, else now), so an older daemon keeps arrival order.
    const at = Date.now();
    const batch = ++drainSeq;
    return rows.map((r, i) => {
      const sentAt = r.sentAtMs ?? null;
      const receivedAt = r.receivedAtMs ?? at;
      const ts = sentAt !== null && sendTimeTrust(sentAt, receivedAt) === "trusted" ? sentAt : receivedAt;
      return { id: messageId(groupId, at, batch, i), groupId, sender: r.sender, body: r.body, ts, sentAt, receivedAt };
    });
  },
  async relayStatus(): Promise<string> {
    // Bounded read; never force-starts the daemon (the command reads MANAGER or returns "idle").
    return invoke<string>("comms_relay_status");
  },
};
