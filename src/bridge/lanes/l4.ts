// L4 bridge namespace `bridge.conversations` (planset v060, lanes/L0_INTEGRATION_SEAMS.md section 3.3):
// sealed group history, pins and roster names. L4 owns this file and its two impls, src/bridge/tauri/l4.ts and
// src/bridge/sim/l4.ts (.agentile/v60-ownership.map); no other lane edits or imports them.
//
// Each member L4 adds names its data source (Rule 7) and lands with both impls: the tauri one
// invokes a registered L4 command, the sim one answers honestly or throws `Unavailable`
// (src/bridge/types.ts), never an invented value (Rule 1). Types only in this file.
import type { CeremonyView } from "../types";

/** One retained group message (L4-WP03, frozen `HistoryMsg`): `GroupMessage` without its group. */
export interface HistoryMsg {
  id: string;
  sender: string;
  body: string;
  /** Sort key, ms: the send time when trusted, else the receipt time. */
  ts: number;
  sentAt?: number | null;
  receivedAt: number;
}

/** A page of one group's history, oldest first; `more` when older messages exist. */
export interface HistoryPage {
  messages: HistoryMsg[];
  more: boolean;
}

/** What the one-time import of the 0.5.x localStorage history moved, counted from the sealed files
 *  as they reopened: `messages + dropped + rejected` is every legacy entry read. */
export interface ImportReport {
  /** Groups whose file was written and reopened as written. */
  groups: number;
  /** Legacy messages now in the sealed store (verified by id after the reopen). */
  messages: number;
  /** Of `messages`, how many were already there (a repeat import). */
  already: number;
  /** Valid legacy messages the per-group cap left out (the oldest go first). */
  dropped: number;
  /** Legacy entries refused: malformed, naming another group, a repeated id, or a bad group id. */
  rejected: number;
}

/** L4-WP08: a member's signed group identity link (frozen `CommsLinkPayload`, L4 section 3.1). */
export interface CommsLinkPayload {
  wallet: string;
  comms: string;
  chainId: number;
  nonce: string;
  issuedAtMs: number;
  signature: string;
}

/** L4-WP08: what `comms_link_approve` answers (frozen `CommsLinkView`). `anchored` is false until WP09. */
export interface CommsLinkView {
  wallet: string;
  comms: string;
  anchored: boolean;
}

export interface ConversationsDomain {
  /** L4-WP03. Data source: `groups_history_load`, the sealed file
   *  `<app data>/groups-history/g-<group>.sealed` opened with the key in the OS keyring. Messages
   *  older than `beforeTs` (all when null), the newest `limit`, oldest first. */
  historyLoad(group: string, beforeTs: number | null, limit: number): Promise<HistoryPage>;
  /** L4-WP03. `groups_history_append`: seal drained messages (and this member's echo) into the file. */
  historyAppend(group: string, messages: HistoryMsg[]): Promise<void>;
  /** L4-WP03. `groups_history_erase`: one group, or every group and the key (`null`, sign-out). */
  historyErase(group: string | null): Promise<void>;
  /** L4-WP03. `groups_history_import_legacy`: move the plain localStorage history into the sealed
   *  store; resolves only after every written group reopened as written. */
  historyImportLegacy(json: string): Promise<ImportReport>;
  /** L4-WP08. `comms_link_request`: open the ceremony for "Link my group identity" (signs nothing).
   *  Data source: the custody wallet address and this device's comms identity. */
  commsLinkRequest(): Promise<CeremonyView>;
  /** L4-WP08c. `comms_link_statement`: the WHOLE statement open request `id` asks the wallet to sign,
   *  shown next to the approval card (its preview stops at 120 characters); null when unknown or done. */
  commsLinkStatement(id: string): Promise<string | null>;
  /** L4-WP08. `comms_link_approve`: the member approved; the vault key signs at the ceremony. */
  commsLinkApprove(id: string, rawAck: boolean): Promise<CommsLinkView>;
  /** L4-WP08. `comms_link_export`: this member's payload for their groups, or null. */
  commsLinkExport(): Promise<CommsLinkPayload | null>;
  /** L4-WP08. `comms_link_ingest`: a peer's payload; `sender` is the daemon-authenticated comms address. */
  commsLinkIngest(sender: string, payload: CommsLinkPayload): Promise<boolean>;
  /** L4-WP08. `comms_link_forget`: stop sharing this member's link (peers keep what they verified). */
  commsLinkForget(): Promise<void>;
  /** L4-WP08c. `comms_link_erase`: sign-out removes this member's link and every peer link held here. */
  commsLinkErase(): Promise<void>;
  /** L4-WP08e. `comms_link_erase_notice`: at sign-in, the notice that the last sign-out could not
   *  erase the link files (shown once), or null. */
  commsLinkEraseNotice(): Promise<string | null>;
  /** L4-WP08d. `comms_unlink_request`: open the ceremony for the signed unlink (signs nothing). */
  commsUnlinkRequest(): Promise<CeremonyView>;
  /** L4-WP08d. `comms_unlink_approve`: the member approved; the link stops being shared. */
  commsUnlinkApprove(id: string, rawAck: boolean): Promise<CommsLinkView>;
  /** L4-WP08d. `comms_unlink_export`: this member's signed unlink for their groups, or null. */
  commsUnlinkExport(): Promise<CommsLinkPayload | null>;
  /** L4-WP08d. `comms_unlink_ingest`: a peer's unlink; `sender` is the daemon-authenticated address. */
  commsUnlinkIngest(sender: string, payload: CommsLinkPayload): Promise<boolean>;
}
