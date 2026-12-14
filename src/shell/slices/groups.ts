// =====================================================================
// citrate-core — groups slice (CX-S3.4, lane s3)
//
// State for the Groups (chat) surface: the group list, the selected group's roster + messages, and
// transient busy/error flags. Actions call bridge.groups (the CX-S3.2 member-daemon seam) and fold
// results in. Errors are CAUGHT into `error`, never thrown at render — so an un-packaged daemon or an
// unreachable keyring surfaces honestly (Rule 1), never a fabricated room.
//
// `names` is a SESSION id->name map filled on create: the frozen `Group` DTO carries no name (the
// daemon has one; surfacing it across reloads needs an S0 `name` field), so names created this
// session are shown, and older groups fall back to a short id. Owned entirely by lane s3.
//
// 0.6.0 L4-WP03b (D16): retained history is sealed on this device by the L4 store (WP03a,
// `bridge.conversations.history*`: ML-KEM-768 + AES-256-GCM files, key in the OS keyring), never
// kept in localStorage. A group's history is loaded once per session; what is drained or echoed is
// appended. The 0.5.x plain localStorage history is moved once and removed only after an import
// that accounts for every entry. Where there is no sealed store (the browser preview, the flag
// off, an unreachable keyring) history is kept for the session only and `historyNote` says why.
//
// 0.6.2 L4-WP22a: a member's own message is shown at once and sealed only after the relay took
// it; a refused send is taken back out. `historyLoading` and `openError` let the thread say
// "loading" and "could not open" instead of showing an empty room.
// =====================================================================
import { createSlice } from "./createSlice";
import { bridge } from "../../bridge";
import { Unavailable } from "../../bridge/types";
import type { HistoryMsg } from "../../bridge/lanes/l4";
import { emitGroupActivity, groupActivitySessionEpoch } from "../../surfaces/groups/groupActivity";
import { inThread } from "../../surfaces/groups/groupEnvelope";
import type { Group, GroupMember, GroupMessage, GroupRole } from "../../bridge/domains";

export interface GroupsState {
  /** The groups you are in. */
  groups: Group[];
  /** The selected group's id, or null. */
  selectedId: string | null;
  /** The selected group's roster. */
  roster: GroupMember[];
  /** The selected group's messages, oldest first (the retained history for that group). */
  messages: GroupMessage[];
  /** Per-group retained history. `bridge.groups.messages` DRAINS the daemon mailbox, so each poll
   *  returns only NEW messages and the daemon does not keep them — the app is the source of truth for
   *  history. We accumulate here (deduped, capped) + echo the member's own sends, and persist locally
   *  so a re-select or restart shows the conversation instead of an empty room. */
  history: Record<string, GroupMessage[]>;
  /** Session id->name (from create) — the DTO carries no name; see the module note. */
  names: Record<string, string>;
  /** A group create is in flight. */
  creating: boolean;
  /** A message send is in flight. */
  sending: boolean;
  /** The address of a per-member admin action in flight (assign/offboard), or null. */
  busyMember: string | null;
  /** The last user-facing error, or null when clear. */
  error: string | null;
  /** L4-WP03b: why history is not being kept in the sealed store, or null when it is. */
  historyNote: string | null;
  /** L4-WP03b: groups whose sealed history was read this session. */
  historyLoaded: Record<string, boolean>;
  /** L4-WP03b: the one-time move of the 0.5.x localStorage history. */
  legacyImport: "unchecked" | "checking" | "done";
  /** L4-WP22a: groups whose sealed history is being read right now (the thread says so instead of
   *  showing an empty room). */
  historyLoading: Record<string, boolean>;
  /** L4-WP22a: why a group could not be opened (its roster or mailbox read failed), by group. */
  openError: Record<string, string>;
  /** L4-WP22b: ids of messages from other members that arrived in this session and were not read
   *  yet, by group. Memory only: a restart or a sign-out starts with nothing marked unread. */
  unread: Record<string, string[]>;
}

// Retained chat history lives on the member's own device (server-blind): the daemon DRAINS its mailbox
// on Poll, so if we do not keep what we drain, a re-select or restart shows an empty room. Memory
// keeps the newest 500 per group; the sealed store keeps up to 5,000 (groups_history.rs).
/** The 0.5.x plain history, read only to move it into the sealed store and then removed. */
const HISTORY_KEY = "citrate.groups.history.v1";
const HISTORY_CAP = 500;

const message = (e: unknown): string =>
  e instanceof Error ? e.message : typeof e === "string" ? e : String(e);

/** Why the sealed store did not take or give history, for the panel. */
function historyNoteFor(e: unknown): string {
  if (e instanceof Unavailable) return "This build has no sealed store, so group history is kept for this session only.";
  return `Group history is kept for this session only: ${message(e)}.`;
}

const toHistoryMsg = (m: GroupMessage): HistoryMsg => ({
  id: msgKey(m),
  sender: m.sender,
  body: m.body,
  ts: m.ts,
  sentAt: m.sentAt ?? null,
  receivedAt: receiptKey(m),
});

const fromHistoryMsg = (groupId: string, h: HistoryMsg): GroupMessage => ({
  id: h.id,
  groupId,
  sender: h.sender,
  body: h.body,
  ts: h.ts,
  ...(typeof h.sentAt === "number" ? { sentAt: h.sentAt } : {}),
  receivedAt: h.receivedAt,
});

/** When this device received `m` (its own echoed send: when it sent it). History from before send
 *  times has only `ts`, which was the receipt time. */
const receiptKey = (m: GroupMessage): number =>
  typeof m.receivedAt === "number" && Number.isFinite(m.receivedAt) ? m.receivedAt : m.ts || 0;

/** Stable identity for dedup: prefer the daemon-assigned id, else sender+ts+body. */
const msgKey = (m: GroupMessage): string => m.id || `${m.sender}|${m.ts}|${m.body}`;

/**
 * Merge freshly-drained (or optimistic self) messages into a group's retained history, dedup by key,
 * keep oldest-first order, cap length, persist, and reflect into `messages` if that group is selected.
 */
function mergeIntoHistory(groupId: string, incoming: GroupMessage[], opts: { seal?: boolean } = {}): void {
  if (!incoming.length) return;
  const s = groupsSlice.get();
  const prior = s.history[groupId] ?? [];
  const seen = new Set(prior.map(msgKey));
  const fresh = incoming.filter((m) => !seen.has(msgKey(m)));
  if (!fresh.length) return;
  // The cap keeps the messages this device received last, never the ones with the latest claimed
  // send time: a sender's clock must not decide which drained messages survive (the drain already
  // took them off the relay, so a dropped one is gone). The survivors are then shown by `ts`.
  const all = prior.concat(fresh);
  const kept =
    all.length > HISTORY_CAP
      ? new Set(
          all
            .slice()
            .sort((a, b) => receiptKey(a) - receiptKey(b))
            .slice(-HISTORY_CAP),
        )
      : null;
  const merged = (kept ? all.filter((m) => kept.has(m)) : all).sort((a, b) => (a.ts || 0) - (b.ts || 0));
  const history = { ...s.history, [groupId]: merged };
  const patch: Partial<GroupsState> = { history };
  if (s.selectedId === groupId) patch.messages = merged;
  groupsSlice.set(patch);
  // Seal what is new to this device (drained or echoed); history read from the store is not
  // written back. A refusal is shown, and nothing falls back to localStorage.
  if (opts.seal !== false) {
    sealIntoStore(groupId, fresh);
    noteUnread(groupId, fresh);
    // L4-WP20: a live message that mentions or answers me is activity (history read back is not).
    // After the seal is on its way, and contained: activity can never cost a drained message.
    try {
      emitGroupActivity(groupId, fresh, prior, selfAddrCache ?? "");
    } catch {
      /* activity is best effort; the history above is what must not be lost */
    }
  }
}

/** How many unread ids one group keeps (the memory window of its history). */
const UNREAD_CAP = HISTORY_CAP;

/** L4-WP22b: messages that just arrived from other members are unread until the member reads the
 *  group (`markGroupRead`). Control messages are never shown, so they are never counted. */
function noteUnread(groupId: string, fresh: GroupMessage[]): void {
  const me = (selfAddrCache ?? "").toLowerCase();
  const ids = fresh.filter((m) => inThread(m) && m.sender.toLowerCase() !== me).map((m) => m.id);
  if (!ids.length) return;
  groupsSlice.set((s) => {
    const had = s.unread[groupId] ?? [];
    const known = new Set(had);
    const next = [...had, ...ids.filter((id) => !known.has(id))];
    return { unread: { ...s.unread, [groupId]: next.slice(Math.max(0, next.length - UNREAD_CAP)) } };
  });
}

/** The member read this group: nothing in it is unread. */
export function markGroupRead(groupId: string): void {
  groupsSlice.set((s) => {
    if (!s.unread[groupId]) return {};
    const unread = { ...s.unread };
    delete unread[groupId];
    return { unread };
  });
}

/** How many messages in `groupId` are unread. */
export const unreadCount = (s: Pick<GroupsState, "unread">, groupId: string): number => s.unread[groupId]?.length ?? 0;

/**
 * L4-WP22b: read the mailbox of a group that is not open, so its new messages and mentions show
 * without the member opening it. Only where what is read can be kept: reading a mailbox takes the
 * messages out of it, so a group whose sealed history is not readable on this device is left for
 * the member to open. A failed read says nothing (the group says so itself when it is opened).
 */
export async function drainInBackground(groupId: string): Promise<"read" | "skipped" | "failed"> {
  const s = groupsSlice.get();
  if (s.historyNote !== null || !s.historyLoaded[groupId] || s.historyLoading[groupId]) return "skipped";
  const activityEpoch = groupActivitySessionEpoch();
  try {
    const drained = await bridge.groups.messages(groupId);
    if (activityEpoch !== groupActivitySessionEpoch()) return "skipped";
    mergeIntoHistory(groupId, drained);
    return "read";
  } catch {
    return "failed";
  }
}

/** Write `messages` to the sealed store. A refusal is shown, and nothing falls back to localStorage. */
function sealIntoStore(groupId: string, messages: GroupMessage[]): void {
  if (!messages.length) return;
  const write = bridge.conversations.historyAppend(groupId, messages.map(toHistoryMsg)).catch((e) => {
    groupsSlice.set({ historyNote: historyNoteFor(e) });
  });
  appending.add(write);
  void write.finally(() => appending.delete(write));
}

/** Take one message out of a group's history in memory (L4-WP22a: the echo of a send the relay
 *  refused; it was never sealed, so there is nothing to remove from the store). */
function dropFromHistory(groupId: string, id: string): void {
  const s = groupsSlice.get();
  const prior = s.history[groupId];
  if (!prior || !prior.some((m) => m.id === id)) return;
  const kept = prior.filter((m) => m.id !== id);
  const patch: Partial<GroupsState> = { history: { ...s.history, [groupId]: kept } };
  if (s.selectedId === groupId) patch.messages = kept;
  groupsSlice.set(patch);
}

/** Appends still on their way to the store (an erase waits for them, so none lands after it). */
const appending = new Set<Promise<void>>();
/** Bumped by an erase: a load that started before it never puts erased messages back. */
let historyEpoch = 0;

/** The legacy value's entry count, as the store counts it (each array row is one entry). */
function legacyEntries(raw: string): { count: number; parsed: Record<string, unknown> } | null {
  try {
    const v: unknown = JSON.parse(raw);
    if (!v || typeof v !== "object" || Array.isArray(v)) return null;
    const parsed = v as Record<string, unknown>;
    const count = Object.values(parsed).reduce<number>((n, rows) => n + (Array.isArray(rows) ? rows.length : 0), 0);
    return { count, parsed };
  } catch {
    return null;
  }
}

let legacyRun: Promise<void> = Promise.resolve();

/** Move the 0.5.x localStorage history into the sealed store, once per session. The key is removed
 *  only when the import accounts for every entry; otherwise it stays, its messages are shown for
 *  this session (read, never written back), and the note says why. */
function importLegacyOnce(): Promise<void> {
  if (groupsSlice.get().legacyImport !== "unchecked") return legacyRun;
  groupsSlice.set({ legacyImport: "checking" });
  const epoch = historyEpoch;
  legacyRun = (async () => {
    let raw: string | null = null;
    try {
      raw = typeof localStorage !== "undefined" ? localStorage.getItem(HISTORY_KEY) : null;
    } catch {
      raw = null;
    }
    if (!raw) return;
    const legacy = legacyEntries(raw);
    try {
      const r = await bridge.conversations.historyImportLegacy(raw);
      const accounted = r.messages + r.dropped + r.rejected;
      if (epoch !== historyEpoch) return;
      if (legacy && accounted === legacy.count) {
        localStorage.removeItem(HISTORY_KEY);
        return;
      }
      groupsSlice.set({ historyNote: `The earlier group history was not fully moved into the sealed store (${r.messages} of ${legacy?.count ?? "?"} earlier messages), so the old copy is kept on this device.` });
    } catch (e) {
      if (epoch !== historyEpoch) return;
      groupsSlice.set({ historyNote: `The earlier group history could not be moved into the sealed store (${message(e)}), so the old copy is kept on this device.` });
    }
    if (!legacy || epoch !== historyEpoch) return;
    for (const [gid, rows] of Object.entries(legacy.parsed)) {
      if (!Array.isArray(rows)) continue;
      const ok = rows.filter((m): m is GroupMessage => !!m && typeof m === "object" && typeof (m as GroupMessage).body === "string" && typeof (m as GroupMessage).sender === "string" && typeof (m as GroupMessage).ts === "number");
      mergeIntoHistory(gid, ok.map((m) => ({ ...m, groupId: gid })), { seal: false });
    }
  })().finally(() => {
    if (epoch === historyEpoch) groupsSlice.set({ legacyImport: "done" });
  });
  return legacyRun;
}

/** Read a group's sealed history once per session into memory (the newest 500). */
function loadSealedHistory(groupId: string): Promise<void> {
  // One read per group at a time: the list and a select both ask, and the second waits for the
  // first instead of ending its "loading" early. Keyed by the erase epoch, so a read that began
  // before an erase or an identity change is never handed to the session after it.
  const key = `${historyEpoch}|${groupId}`;
  const running = historyLoads.get(key);
  if (running) return running;
  const run = readSealedHistory(groupId).finally(() => {
    if (historyLoads.get(key) === run) historyLoads.delete(key);
  });
  historyLoads.set(key, run);
  return run;
}
const historyLoads = new Map<string, Promise<void>>();

async function readSealedHistory(groupId: string): Promise<void> {
  const epoch = historyEpoch;
  if (groupsSlice.get().historyLoaded[groupId]) return;
  // L4-WP22a: the read is on its way (the move of the 0.5.x copy included), so the thread can say
  // it is loading instead of showing an empty room.
  setHistoryLoading(groupId, true);
  try {
    await importLegacyOnce();
    if (epoch !== historyEpoch || groupsSlice.get().historyLoaded[groupId]) return;
    groupsSlice.set((s) => ({ historyLoaded: { ...s.historyLoaded, [groupId]: true } }));
    try {
      const page = await bridge.conversations.historyLoad(groupId, null, HISTORY_CAP);
      if (epoch !== historyEpoch) return;
      mergeIntoHistory(groupId, page.messages.map((h) => fromHistoryMsg(groupId, h)), { seal: false });
    } catch (e) {
      if (epoch !== historyEpoch) return;
      // Not loaded: the next select tries again (a keyring that was briefly unreachable).
      groupsSlice.set((s) => {
        const historyLoaded = { ...s.historyLoaded };
        delete historyLoaded[groupId];
        return { historyLoaded, historyNote: historyNoteFor(e) };
      });
    }
  } finally {
    // An erase or an identity change emptied the map already; only this session's flag is cleared.
    if (epoch === historyEpoch) setHistoryLoading(groupId, false);
  }
}

function setHistoryLoading(groupId: string, on: boolean): void {
  groupsSlice.set((s) => {
    if (!!s.historyLoading[groupId] === on) return {};
    const historyLoading = { ...s.historyLoading };
    if (on) historyLoading[groupId] = true;
    else delete historyLoading[groupId];
    return { historyLoading };
  });
}

/** Sign-out (L3 E4.3): erase every group's sealed history and the key, the 0.5.x plain copy if
 *  one was kept, and memory. Appends already on their way land first, so none outlives the erase. */
export async function eraseAllGroupHistory(): Promise<void> {
  historyEpoch += 1;
  try {
    if (typeof localStorage !== "undefined") localStorage.removeItem(HISTORY_KEY);
  } catch {
    /* storage unavailable: nothing was kept there */
  }
  groupsSlice.set({ history: {}, messages: [], historyLoaded: {}, historyLoading: {}, unread: {}, historyNote: null, legacyImport: "done" });
  // A legacy import or an append already on its way lands first, so no file outlives the erase.
  await Promise.allSettled([legacyRun, ...appending]);
  await bridge.conversations.historyErase(null);
}

// The member's own comms address, cached — used to attribute an optimistic echo of a sent message so
// the sender sees it immediately (the relay delivers only to OTHER members, never back to the sender).
let selfAddrCache: string | null = null;
async function selfAddress(): Promise<string> {
  if (selfAddrCache) return selfAddrCache;
  const epoch = groupActivitySessionEpoch();
  try {
    const address = await bridge.groups.selfAddress();
    if (epoch === groupActivitySessionEpoch()) selfAddrCache = address;
    return address;
  } catch {
    if (epoch === groupActivitySessionEpoch()) selfAddrCache = "you";
    return "you";
  }
}

const initial: GroupsState = {
  groups: [],
  selectedId: null,
  roster: [],
  messages: [],
  history: {},
  names: {},
  creating: false,
  sending: false,
  busyMember: null,
  error: null,
  historyNote: null,
  historyLoaded: {},
  legacyImport: "unchecked",
  historyLoading: {},
  openError: {},
  unread: {},
};

export const groupsSlice = createSlice<GroupsState>(initial);

/** Forget account-bound group UI state on an auth identity transition. This empties memory only;
 * removing the sealed history from this device is `eraseAllGroupHistory`'s job. */
export function clearGroupSessionView(): void {
  historyEpoch += 1;
  selfAddrCache = null;
  groupsSlice.set(initial);
}

/** Load the group list. Honest-empty on a sim / un-provisioned bridge. */
export async function refreshGroups(): Promise<void> {
  const activityEpoch = groupActivitySessionEpoch();
  try {
    const groups = await bridge.groups.list();
    if (activityEpoch !== groupActivitySessionEpoch()) return;
    groupsSlice.set({ groups, error: null });
    // Every group's sealed history, once per session, so the list and Alerts read it (as the
    // 0.5.x localStorage history did at start-up). Each load reports its own failure.
    void Promise.all(groups.map((g) => loadSealedHistory(g.id)));
  } catch (e) {
    if (activityEpoch === groupActivitySessionEpoch()) groupsSlice.set({ error: message(e) });
  }
}

/** Create a group, remember the name for this session, then select it. */
export async function createGroup(kind: Group["kind"], name: string): Promise<void> {
  const activityEpoch = groupActivitySessionEpoch();
  groupsSlice.set({ creating: true, error: null });
  try {
    const g = await bridge.groups.create(kind, name);
    if (activityEpoch !== groupActivitySessionEpoch()) return;
    groupsSlice.set((s) => ({ creating: false, names: { ...s.names, [g.id]: name } }));
    await refreshGroups();
    await selectGroup(g.id);
  } catch (e) {
    if (activityEpoch === groupActivitySessionEpoch()) groupsSlice.set({ creating: false, error: message(e) });
  }
}

/** Select a group and load its roster + messages. Shows retained history immediately, then drains. */
export async function selectGroup(groupId: string): Promise<void> {
  const activityEpoch = groupActivitySessionEpoch();
  // Show any retained history for this group at once — never flash an empty room while the drain runs.
  const retained = groupsSlice.get().history[groupId] ?? [];
  groupsSlice.set({ selectedId: groupId, roster: [], messages: retained, error: null });
  // L4-WP22a: the three reads settle on their own. Reading the mailbox takes the messages out of
  // it, so what it returned is kept whatever became of the roster read, and whichever group the
  // member is looking at by then.
  const [rosterRead, drainRead] = await Promise.allSettled([
    bridge.groups.roster(groupId),
    bridge.groups.messages(groupId),
    loadSealedHistory(groupId),
  ]);
  // A session that ended while the reads ran gets none of it.
  if (activityEpoch !== groupActivitySessionEpoch()) return;
  if (drainRead.status === "fulfilled") mergeIntoHistory(groupId, drainRead.value);
  const failed = rosterRead.status === "rejected" ? rosterRead.reason : drainRead.status === "rejected" ? drainRead.reason : null;
  if (failed !== null) {
    // The thread says which group did not open and offers the read again.
    setOpenError(groupId, message(failed));
    if (groupsSlice.get().selectedId === groupId) groupsSlice.set({ error: message(failed) });
    return;
  }
  setOpenError(groupId, null);
  if (rosterRead.status === "fulfilled" && groupsSlice.get().selectedId === groupId) groupsSlice.set({ roster: rosterRead.value });
}

function setOpenError(groupId: string, reason: string | null): void {
  groupsSlice.set((s) => {
    if ((s.openError[groupId] ?? null) === reason) return {};
    const openError = { ...s.openError };
    if (reason === null) delete openError[groupId];
    else openError[groupId] = reason;
    return { openError };
  });
}

/** Send a message to the selected group. Echoes it locally at once, then relays + drains. */
export async function sendMessage(body: string): Promise<void> {
  const groupId = groupsSlice.get().selectedId;
  if (!groupId) return;
  await sendMessageTo(groupId, body).catch(() => {
    /* the error is in the slice */
  });
}

/** Control characters a member's message never carries (tab and newline are kept). U+0001 marks the
 *  app's own structure lines and control messages, so a typed or pasted one could forge them. */
const CONTROL_CHARS = /[\u0000-\u0008\u000b-\u001f\u007f]/g;

/** A member's typed text as it may be sent: control characters removed. */
export function plainText(body: string): string {
  return body.replace(CONTROL_CHARS, "");
}

/** Optimistic echoes sent in this app run (see `sendMessageTo`). */
let echoSeq = 0;

/**
 * Send `body` to `groupId` (not necessarily the selected group): echo it locally at once, relay it,
 * then drain. Rejects when the relay refused it (the reason is also in `error`), so a caller that
 * must know (a Hermes answer, a thread reply) can say it was not sent.
 *
 * Control characters are stripped from every send, so nothing typed can carry the app's structure
 * marker. `structured` is only for bodies this app built itself (groups/groupEnvelope.ts encodes a
 * reply or a Hermes answer with its own marker line, after stripping the member's text).
 */
export async function sendMessageTo(groupId: string, body: string, opts: { structured?: boolean; report?: boolean } = {}): Promise<void> {
  const activityEpoch = groupActivitySessionEpoch();
  const text = (opts.structured ? body : plainText(body)).trim();
  if (!groupId || !text) return;
  groupsSlice.set({ sending: true, error: null });
  // Optimistic echo: the relay delivers a message only to OTHER members, never back to the sender,
  // so the sender's own message must be shown locally or it appears to vanish.
  const me = await selfAddress();
  if (activityEpoch !== groupActivitySessionEpoch()) return;
  const ts = Date.now();
  const optimistic: GroupMessage = {
    // ts and a per-run count keep two messages distinct (otherwise dedup would collapse them to one),
    // even two sent in the same millisecond (L4-WP10: a pin replace is an unpin, then a pin).
    id: `local-${me}-${ts}-${++echoSeq}`,
    groupId,
    sender: me,
    body: text,
    ts,
  };
  // L4-WP22a: the echo is shown at once but kept (sealed) only after the relay took the message.
  // A send the relay refused leaves nothing behind: no echo in the thread, nothing in the sealed
  // store, and no pin or reply that only this device believes was sent.
  mergeIntoHistory(groupId, [optimistic], { seal: false });
  try {
    await bridge.groups.send(groupId, text);
  } catch (e) {
    if (activityEpoch !== groupActivitySessionEpoch()) return;
    dropFromHistory(groupId, optimistic.id);
    // `report: false`: the caller shows the reason next to its own composer instead.
    groupsSlice.set(opts.report === false ? { sending: false } : { sending: false, error: message(e) });
    throw e;
  }
  if (activityEpoch !== groupActivitySessionEpoch()) return;
  groupsSlice.set({ sending: false });
  if ((groupsSlice.get().history[groupId] ?? []).some((m) => m.id === optimistic.id)) sealIntoStore(groupId, [optimistic]);
  await reloadMessages(groupId);
}

/** This member's comms address as the optimistic echo records it (the roster key). */
export async function mySendAddress(): Promise<string> {
  return selfAddress();
}

/** Drain new messages for a group and fold them into retained history. No-op if selection moved on. */
export async function reloadMessages(groupId: string): Promise<void> {
  const activityEpoch = groupActivitySessionEpoch();
  try {
    const drained = await bridge.groups.messages(groupId);
    if (activityEpoch !== groupActivitySessionEpoch()) return;
    mergeIntoHistory(groupId, drained);
  } catch (e) {
    if (groupsSlice.get().selectedId === groupId) groupsSlice.set({ error: message(e) });
  }
}

/** Reload the shown roster after a member action, only if the acted-on group is still the selected
 *  one (the member may have switched groups while the approval or the call was pending, #389). */
async function reloadRosterIfSelected(groupId: string): Promise<void> {
  const roster = await bridge.groups.roster(groupId);
  if (groupsSlice.get().selectedId === groupId) groupsSlice.set({ roster });
}

/** Change a member's role in `groupId` (#495, GC-2): the daemon signs the grant with this
 *  device's comms key and sends it to the group; its refusal is shown as is. The member actions
 *  take the group they were started for, never the selected group (#389). */
export async function assignRole(groupId: string, address: string, role: GroupRole): Promise<void> {
  if (!groupId) return;
  groupsSlice.set({ busyMember: address, error: null });
  try {
    await bridge.groups.assignRole(groupId, address, role);
    groupsSlice.set({ busyMember: null });
    await reloadRosterIfSelected(groupId);
  } catch (e) {
    groupsSlice.set({ busyMember: null, error: message(e) });
  }
}

/** Remove a member from `groupId` (atomic offboard — drops all four planes in one epoch, ADR-001). */
export async function offboardMember(groupId: string, address: string): Promise<void> {
  if (!groupId) return;
  groupsSlice.set({ busyMember: address, error: null });
  try {
    await bridge.groups.offboard(groupId, address);
    groupsSlice.set({ busyMember: null });
    await reloadRosterIfSelected(groupId);
  } catch (e) {
    groupsSlice.set({ busyMember: null, error: message(e) });
  }
}

/** Owner-invite a member (who has published a key package to the relay) to `groupId`, then reload
 *  the roster. */
export async function addMemberToGroup(groupId: string, address: string): Promise<void> {
  const addr = address.trim();
  if (!groupId || !addr) return;
  groupsSlice.set({ busyMember: addr, error: null });
  try {
    await bridge.groups.addMember(groupId, addr);
    groupsSlice.set({ busyMember: null });
    await reloadRosterIfSelected(groupId);
  } catch (e) {
    groupsSlice.set({ busyMember: null, error: message(e) });
  }
}

/** Join a group you were added to on a shared relay. */
export async function joinGroup(groupId: string): Promise<void> {
  groupsSlice.set({ error: null });
  try {
    await bridge.groups.join(groupId);
    await refreshGroups();
    await selectGroup(groupId);
  } catch (e) {
    groupsSlice.set({ error: message(e) });
  }
}

/** The display label for a group: its name (now on the DTO), else a session name, else a short id. */
export function groupLabel(state: GroupsState, g: Group): string {
  return g.name || state.names[g.id] || `${g.id.slice(0, 10)}…`;
}
