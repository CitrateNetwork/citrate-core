// =====================================================================
// citrate-core: the in-app inbox model (L3-WP15, lanes L3 section L3-WP15)
//
// Items come only from registered sources (Rule 7; ./sources). Each push is checked against the
// frozen contract (./types.ts): an id scoped to its source, a route resolveRoute() knows, plain-text
// title <= 64 and detail <= 180, a real time. A push upserts by id and keeps the read flag. For the
// pushing source's sticky items a push is the full current set: a sticky item it no longer reports
// is resolved and removed. At most MAX_ITEMS are kept; the oldest non-sticky go first.
// Persistence: only read IDs and the authenticated identity scope, on this device
// (citrate-core.v60.l3.inbox). Titles and details are never stored (privacy, lane step 3).
// =====================================================================
import { createSlice } from "../shell/slices/createSlice";
import { registerSlice } from "../shell/slices/registry";
import { ROUTABLE, resolveRoute } from "../shell/places";
import type { InboxFilter, InboxItem, InboxKind, InboxSource } from "./types";

export const MAX_ITEMS = 500;
/** At most this many sticky items per source (sticky items are exempt from MAX_ITEMS). */
export const MAX_STICKY_PER_SOURCE = 200;
const KINDS: readonly InboxKind[] = ["waiting", "mention", "agent", "setup", "node", "done"];
/** Only core-backed sources may post "waiting" (sticky) items: the approvals queue, core's open
 *  agent approval cards (0.6.3 AI-6, `agent-cards`), the Hermes sidecar's waiting cards per
 *  session (`hermes-cards`), the ceremony queue next. An agent ping can
 *  never land in "Waiting on you" (lane WP14). */
export const WAITING_SOURCES: readonly string[] = ["approvals", "agent-cards", "hermes-cards"];
const MARKUP = /[<>]/;

interface InboxState {
  items: InboxItem[];
  readIds: string[];
  identityScope: string | null;
}

export const inboxSlice = registerSlice({
  id: "l3.inbox",
  lane: "L3",
  slice: createSlice<InboxState>({ items: [], readIds: [], identityScope: null }),
  persist: { scope: "device", keys: ["readIds", "identityScope"], storageKey: "citrate-core.v60.l3.inbox" },
});
if (!Array.isArray(inboxSlice.get().readIds) || inboxSlice.get().readIds.some((x) => typeof x !== "string")) inboxSlice.set({ readIds: [] });

/** Fail closed on a missing or changed authenticated identity. Legacy unscoped read IDs are
 * discarded on first claim; same-account read IDs survive an app restart. */
export function scopeInboxToIdentity(scope: string | null): void {
  inboxSlice.set((st) => st.identityScope === scope && scope !== null
    ? {}
    : { items: [], readIds: [], identityScope: scope });
}

/** Clear private in-memory previews and persisted read state after successful sign-out. */
export function clearInbox(): void {
  inboxSlice.set({ items: [], readIds: [], identityScope: null });
}

const newestFirst = (a: InboxItem, b: InboxItem) => b.at - a.at || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);

function valid(sourceId: string, i: InboxItem): boolean {
  const text = (v: unknown, max: number) => typeof v === "string" && v.length > 0 && v.length <= max && !MARKUP.test(v);
  return (
    !!i &&
    typeof i.id === "string" &&
    i.id.startsWith(sourceId + ":") &&
    i.sourceId === sourceId &&
    text(i.title, 64) &&
    typeof i.detail === "string" &&
    i.detail.length <= 180 &&
    !MARKUP.test(i.detail) &&
    typeof i.at === "number" &&
    Number.isFinite(i.at) &&
    typeof i.route === "string" &&
    ROUTABLE.includes(i.route) &&
    resolveRoute(i.route) !== null &&
    KINDS.includes(i.kind) &&
    typeof i.sticky === "boolean" &&
    // waiting and sticky go together, and only from a core-backed source.
    (i.kind === "waiting") === i.sticky &&
    (!i.sticky || WAITING_SOURCES.includes(sourceId))
  );
}

/** Keep at most MAX_ITEMS: sticky items stay; the oldest non-sticky ones are dropped first. */
function cap(items: InboxItem[]): InboxItem[] {
  if (items.length <= MAX_ITEMS) return items;
  const drop = new Set(
    items
      .filter((i) => !i.sticky)
      .sort(newestFirst)
      .slice(Math.max(0, MAX_ITEMS - items.filter((i) => i.sticky).length))
      .map((i) => i.id),
  );
  return items.filter((i) => !drop.has(i.id));
}

/** A source's push (see the header for the rules). */
export function pushItems(sourceId: string, pushed: InboxItem[]): void {
  inboxSlice.set((st) => {
    const read = new Set(st.readIds);
    const incoming = new Map<string, InboxItem>();
    let sticky = 0;
    for (const i of Array.isArray(pushed) ? pushed : []) {
      if (!valid(sourceId, i)) continue;
      if (i.sticky && !incoming.has(i.id) && ++sticky > MAX_STICKY_PER_SOURCE) continue;
      incoming.set(i.id, { ...i, read: read.has(i.id) || i.read === true });
    }
    const kept = st.items.filter((i) => i.sourceId !== sourceId || (!i.sticky && !incoming.has(i.id)));
    return { items: cap([...kept, ...incoming.values()]).sort(newestFirst) };
  });
}

export function inboxItems(): InboxItem[] {
  return inboxSlice.get().items;
}

export function useInboxItems(): InboxItem[] {
  return inboxSlice.use().items;
}

export function markRead(id: string): void {
  inboxSlice.set((st) => ({
    items: st.items.map((i) => (i.id === id ? { ...i, read: true } : i)),
    readIds: st.readIds.includes(id) ? st.readIds : [...st.readIds, id].slice(-MAX_ITEMS),
  }));
}

export function markAllRead(): void {
  inboxSlice.set((st) => {
    const ids = st.items.map((i) => i.id).filter((id) => !st.readIds.includes(id));
    return { items: st.items.map((i) => ({ ...i, read: true })), readIds: [...st.readIds, ...ids].slice(-MAX_ITEMS) };
  });
}

export function filterItems(items: InboxItem[], f: InboxFilter): InboxItem[] {
  if (f === "waiting") return items.filter((i) => i.kind === "waiting");
  if (f === "mentions") return items.filter((i) => i.kind === "mention");
  return items;
}

export function inboxCounts(items: InboxItem[]): { unread: number; waiting: number } {
  return { unread: items.filter((i) => !i.read).length, waiting: items.filter((i) => i.kind === "waiting").length };
}

const sources: InboxSource[] = [];
const started = new Set<string>();

/** A lane adds an inbox source. Throws on a duplicate id. */
export function registerInboxSource(src: InboxSource): void {
  if (!/^[a-z0-9][a-z0-9-]*$/.test(src.id)) throw new Error(`inbox source id "${src.id}" must be lowercase letters, digits and "-" (no ":")`);
  if (sources.some((s) => s.id === src.id)) throw new Error(`inbox source "${src.id}" is already registered`);
  sources.push(src);
}

export function registeredInboxSources(): readonly InboxSource[] {
  return sources;
}

/** Start every registered source once (the bell calls this when it mounts). */
export function startInbox(): void {
  for (const src of sources) {
    if (started.has(src.id)) continue;
    started.add(src.id);
    src.start((items) => pushItems(src.id, items));
  }
}
