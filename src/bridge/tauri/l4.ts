// L4 bridge impl, TAURI: `bridge.conversations` in the desktop app (src/bridge/lanes/l4.ts). Each member
// invokes one registered L4 command (src-tauri/src/commands/l4.rs) through `./invoke`.
import { invoke } from "./invoke";
import type { ConversationsDomain, HistoryPage, ImportReport } from "../lanes/l4";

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
};
