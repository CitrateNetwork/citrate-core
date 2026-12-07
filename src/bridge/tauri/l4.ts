// L4 bridge impl, TAURI: `bridge.conversations` in the desktop app (src/bridge/lanes/l4.ts). Each member
// invokes one registered L4 command (src-tauri/src/commands/l4.rs) through `./invoke`.
import { invoke } from "./invoke";
import type { ConversationsDomain, HistoryPage, ImportReport, MediaBlobRef } from "../lanes/l4";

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
  async setName(group, name) {
    await invoke<null>("groups_set_name", { group, name });
  },
  async setNick(group, member, nick) {
    await invoke<null>("groups_set_nick", { group, member, nick });
  },
};
