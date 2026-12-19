// =====================================================================
// citrate-core: the chat's Simple and Advanced views (0.6.4, lane UX-DECLUTTER-064).
//
// Owner ask (0.6.3 feedback): the front matter on every reply should be optional, a Simple and an
// Advanced view of the same window behind one switch. Simple (the default) hides each reply's
// supporting detail: the model suffix, a finished run's step card, the Sources list, the status
// chips that only confirm (a tool ran, was approved, a check passed), and an agent session's
// routine activity rows. Simple always keeps what the member must see or act on: a live run with
// Stop, refused or failed steps, a chip that says something was declined, expired or failed (a
// refused tool, a failed check, an unverified deploy claim), a saved brief's guidance, approval and
// decision cards, and a file change's Undo. Advanced is the full view as it was before 0.6.4.
//
// Data source (Rule 7): the member's own choice on this device, kept in the L0 slice registry
// under citrate-core.v60.l4.chatview (a device UI choice, kept across sign-out like high-control
// mode: src/shell/session/sensitiveData.ts). Fail closed to Simple: anything other than a saved
// "advanced" reads as Simple.
// =====================================================================
import { createSlice } from "../shell/slices/createSlice";
import { registerSlice } from "../shell/slices/registry";

export type ChatView = "simple" | "advanced";

export interface ChatViewState {
  view: ChatView;
}

export const CHAT_VIEW_STORAGE_KEY = "citrate-core.v60.l4.chatview" as const;

export const chatViewSlice = registerSlice({
  id: "l4.chatView",
  lane: "L4",
  slice: createSlice<ChatViewState>({ view: "simple" }),
  persist: { scope: "device", keys: ["view"], storageKey: CHAT_VIEW_STORAGE_KEY },
});

// The registry restores a saved value of the same JSON kind; still require the exact word.
if (chatViewSlice.get().view !== "advanced") chatViewSlice.set({ view: "simple" });

/** The view in use (read once, outside React). */
export function chatView(): ChatView {
  return chatViewSlice.get().view === "advanced" ? "advanced" : "simple";
}

/** Choose the view. Only the exact word "advanced" selects Advanced. */
export function setChatView(v: ChatView): void {
  chatViewSlice.set({ view: v === "advanced" ? "advanced" : "simple" });
}

/** React hook: re-renders when the view changes. */
export function useChatView(): ChatView {
  return chatViewSlice.use().view === "advanced" ? "advanced" : "simple";
}

/** Chip statuses that say something did not happen or did not pass; Simple always shows them. */
const PROBLEM_CHIP = new Set(["declined", "expired", "failed", "error"]);

/** Whether a reply's status chip shows in the Simple view: a problem chip always does, and a saved
 *  brief's chip does (it says what the card can do next). Advanced shows every chip. */
export function chipShownInSimple(chip: { status: string }, onBrief: boolean): boolean {
  return onBrief || PROBLEM_CHIP.has(chip.status);
}
