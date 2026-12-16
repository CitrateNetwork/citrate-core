// L4 bridge impl, TAURI: `bridge.conversations` in the desktop app (src/bridge/lanes/l4.ts). Each member
// invokes one registered L4 command (src-tauri/src/commands/l4.rs) through `./invoke`.
import { invoke } from "./invoke";
import type { CommsLinkPayload, CommsLinkView, ConversationsDomain, HistoryClaim, HistoryPage, ImportReport, MediaBlobRef, MediaUsage } from "../lanes/l4";
import type { CeremonyView } from "../types";

export const tauriConversations: ConversationsDomain = {
  historyLoad(group, beforeTs, limit) {
    return invoke<HistoryPage>("groups_history_load", { group, beforeTs, limit });
  },
  async historyAppend(group, messages) {
    await invoke<null>("groups_history_append", { group, messages });
  },
  async historyErase(group) {
    await invoke<null>("groups_history_erase", { group });
  },
  historyImportLegacy(json) {
    return invoke<ImportReport>("groups_history_import_legacy", { json });
  },
  async historyRemovalBegin() {
    await invoke<null>("groups_history_removal_begin");
  },
  async historyRemovalCancel() {
    await invoke<null>("groups_history_removal_cancel");
  },
  historyRemovalSettle() {
    return invoke<boolean>("groups_history_removal_settle");
  },
  historyClaim(member) {
    return invoke<HistoryClaim>("groups_history_claim", { member });
  },
  commsLinkRequest() {
    return invoke<CeremonyView>("comms_link_request");
  },
  commsLinkStatement(id) {
    return invoke<string | null>("comms_link_statement", { id });
  },
  commsLinkApprove(id, rawAck) {
    return invoke<CommsLinkView>("comms_link_approve", { id, rawAck });
  },
  commsLinkExport() {
    return invoke<CommsLinkPayload | null>("comms_link_export");
  },
  commsLinkIngest(sender, payload) {
    return invoke<boolean>("comms_link_ingest", { sender, payload });
  },
  async commsLinkForget() {
    await invoke<null>("comms_link_forget");
  },
  async commsLinkErase() {
    await invoke<null>("comms_link_erase");
  },
  commsLinkEraseNotice() {
    return invoke<string | null>("comms_link_erase_notice");
  },
  commsUnlinkRequest() {
    return invoke<CeremonyView>("comms_unlink_request");
  },
  commsUnlinkApprove(id, rawAck) {
    return invoke<CommsLinkView>("comms_unlink_approve", { id, rawAck });
  },
  commsUnlinkExport() {
    return invoke<CommsLinkPayload | null>("comms_unlink_export");
  },
  commsUnlinkIngest(sender, payload) {
    return invoke<boolean>("comms_unlink_ingest", { sender, payload });
  },
  mediaPut(name, mime, path, bytes) {
    // Tauri decodes `Vec<u8>` from a JSON array of numbers, so the bytes go as a plain array.
    return invoke<MediaBlobRef>("media_intake_put", { name, mime, path, bytes: bytes ? Array.from(bytes) : null });
  },
  async mediaGet(blobId) {
    // A raw IPC response: an ArrayBuffer in the webview.
    const buf = await invoke<ArrayBuffer>("media_intake_get", { blobId });
    return new Uint8Array(buf);
  },
  async mediaDelete(blobId) {
    await invoke<null>("media_intake_delete", { blobId });
  },
  mediaPick() {
    return invoke<string[]>("media_pick");
  },
  mediaUsage() {
    return invoke<MediaUsage>("media_intake_usage");
  },
  mediaPinned(blobId) {
    return invoke<boolean>("media_intake_pinned", { blobId });
  },
  async mediaPin(blobId, pinned) {
    await invoke<null>("media_intake_pin", { blobId, pinned });
  },
  async mediaEraseAll() {
    await invoke<null>("media_intake_erase_all");
  },
  async setName(group, name) {
    await invoke<null>("groups_set_name", { group, name });
  },
  async setNick(group, member, nick) {
    await invoke<null>("groups_set_nick", { group, member, nick });
  },
};
