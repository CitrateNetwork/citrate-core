// L0-WP07c: Board 01 edit, retry and branch, moved out of the Store class body into the L4
// conversations lane (next to actions/l4/chatHistory.ts). Each Store method of the same name is a
// one-line delegate to the function here, so every call site (`store.branchChat(...)`) is
// unchanged. The code is moved as it was: `this` became `store`, and the Store's private members
// are reached through storeInternals(store).
//
// Data sources (Rule 7): AppState (chatMsgs, chatThreadId) and the sealed chat history slice
// (slices/chatHistory.ts: the branch's parent is recorded through the Store's threadParents);
// the branched message is sent with store.sendChat. Unchanged.

import type { ChatAttachment } from "../../../agent/chatAttachments";
import type { SessionSeed } from "../../../agent/sidecarProvider";
import type { SessionSeedTurn } from "../../../bridge/lanes/l1";
import { expireOpenProposal, newThreadId } from "../../slices/chatHistory";
import type { Store } from "../../store";
import { storeInternals } from "../../storeInternals";

/** #691 (core #731), per Store: the earlier turns a branch carries into its Hermes sessions, and
 *  (Matr0xshka on agent-runtime#109) the Hermes sessions each conversation used, in order. `null`
 *  = a conversation whose earlier sessions are not known (reopened from History): a branch of it
 *  names none, so the sidecar starts the branch tainted (fail closed). Never persisted. */
const BRANCHES = new WeakMap<Store, { seed: { threadId: string; seed: SessionSeed } | null; sessions: Map<string, string[] | null> }>();
function branches(store: Store) {
  let b = BRANCHES.get(store);
  if (!b) {
    b = { seed: null, sessions: new Map() };
    BRANCHES.set(store, b);
  }
  return b;
}

/** At most 4000 characters (code points, as core counts them), never splitting a surrogate pair. */
function clipSeed(t: string): string {
  const cps = Array.from(t);
  return cps.length > 4000 ? cps.slice(0, 3999).join("") + "…" : t;
}

/** The seed for a Hermes session opened now: only while that branch is the conversation on screen.
 *  Never put in the system prompt (#693 review). */
export function branchHistory(store: Store): SessionSeed | null {
  const s = branches(store).seed;
  return s && s.threadId === store.state.chatThreadId ? s.seed : null;
}

/** Record that the conversation on screen uses Hermes session `id`. */
export function traceHermesSession(store: Store, id: string): void {
  const map = branches(store).sessions;
  const t = store.state.chatThreadId;
  const cur = map.get(t);
  if (cur === null) return;
  const ids = cur ?? [];
  if (!ids.includes(id)) ids.push(id);
  // More sessions than a branch may name (core's MAX_BRANCH_PARENTS): dropping the oldest could
  // drop a tainted one, so the conversation becomes untraceable instead (fail closed).
  map.set(t, ids.length > 16 ? null : ids);
}

/** The conversation `threadId`'s earlier sessions are not known (reopened from History). */
export function untraceableThread(store: Store, threadId: string): void {
  branches(store).sessions.set(threadId, null);
}

/**
 * Branch the conversation into a new thread. The original stays in History unchanged. The new
 * thread keeps the messages before `fromMsgId` (`includeFrom` keeps that message too), and when
 * `text` is given it is sent there as the next message. Returns false when no switch is allowed
 * (a run is live) or the message is not in this thread.
 */
export async function branchChat(store: Store, fromMsgId: string, opts: { text?: string; includeFrom?: boolean; attachments?: ChatAttachment[] } = {}): Promise<boolean> {
  const internals = storeInternals(store);
  const blocked = internals.chatSwitchBlocked();
  if (blocked) {
    store.toast(blocked);
    return false;
  }
  const msgs = store.state.chatMsgs;
  const idx = msgs.findIndex((m) => m.id === fromMsgId);
  if (idx < 0) return false;
  store.archiveChat();
  const fromThread = store.state.chatThreadId;
  const kept = msgs.slice(0, opts.includeFrom ? idx + 1 : idx).filter((m) => !m.streaming);
  const threadId = newThreadId();
  // #691: at most 40 earlier messages of at most 4000 characters (core's and the sidecar's limits),
  // and the sessions they came from (none when not traceable): the sidecar reads their taint.
  const turns: SessionSeedTurn[] = kept
    .filter((m) => !m.error && m.text.trim() !== "" && (m.who === "You" || m.who === "Agent" || m.who === "Hermes"))
    .slice(-40)
    .map((m) => ({ role: m.who === "You" ? ("user" as const) : ("assistant" as const), content: clipSeed(m.text) }));
  const b = branches(store);
  b.seed = turns.length > 0 ? { threadId, seed: { turns, branchOf: (b.sessions.get(fromThread) ?? []).slice() } } : null;
  b.sessions.set(threadId, []);
  // A branch never carries an open proposal: its card is expired there (Hermes proposes again).
  store.setState({
    chatMsgs: kept.map((m) => ({
      ...m,
      id: "b" + ++internals.mid,
      ...(m.proposal ? { proposal: expireOpenProposal(m.proposal) } : {}),
      ...(m.roundDraft?.state === "pending" ? { roundDraft: { ...m.roundDraft, state: "expired" as const } } : {}),
    })),
    chatThreadId: threadId,
    chatQueue: [],
  });
  // The sealed history records where this branch came from.
  internals.threadParents.set(threadId, { threadId: fromThread, atIndex: opts.includeFrom ? idx + 1 : idx });
  if (store.chatInputEl) store.chatInputEl.value = "";
  await store.rebuildProvider();
  // Earlier messages are never put in the system prompt: the in-app loops send them as earlier
  // turns, and a Hermes sidecar session opens with them as `history` (branchHistory). A sidecar
  // that cannot take history says so when the session opens.
  store.toast("Branched into a new chat. The original stays in History.");
  // An edited or retried message keeps what was attached to the original (unless given anew).
  const from = msgs[idx];
  const attachments = opts.attachments ?? (from.who === "You" ? from.attachments : undefined);
  if (opts.text !== undefined) await store.sendChat(opts.text, attachments?.length ? { attachments } : {});
  return true;
}

/** Retry an answer as a branch: its member message is sent again, on the current model. */
export async function retryAsBranch(store: Store, answerId: string): Promise<boolean> {
  const msgs = store.state.chatMsgs;
  const idx = msgs.findIndex((m) => m.id === answerId);
  if (idx < 0) return false;
  const user = [...msgs.slice(0, idx)].reverse().find((m) => m.who === "You");
  if (!user) return false;
  return store.branchChat(user.id, { text: user.text, attachments: user.attachments ?? [] });
}
