// =====================================================================
// citrate-core: Groups › Chat thread view (0.6.0 L4-WP02; order reversed in 0.6.2)
//
// 0.6.2 (owner ask): the thread reads like every chat again. Top-level items are ordered by their
// time with the NEWEST AT THE BOTTOM, above the composer. A group opens on its newest page of 50;
// "Load older messages" sits at the top and adds 50 more above. Replies keep their fold oldest
// first, so a conversation inside a fold reads in the order it was said.
//
// The page is anchored at its oldest shown item (the floor), not at a count: a message that
// arrives extends the page at the bottom and nothing leaves at the top, so a member reading older
// messages is never moved by an arrival (the follow itself is components/chatLayoutFollow.tsx).
//
// Built on threadModel (groupEnvelope.ts) without changing it: groupHermes.ts builds the model's
// context from threadModel in its oldest-first order, and that stays as it is.
//
// Data source (Rule 7): the group's retained history in shell/slices/groups (drained from the
// comms-member-daemon through `groups_messages`). Nothing new is read.
// =====================================================================
import type { GroupMessage } from "../../bridge/domains";
import { threadModel, type ThreadItem } from "./groupEnvelope";

/** Top-level items per page. */
export const THREAD_PAGE = 50;

export interface ThreadViewOptions {
  /** How many top-level items to show (pages of THREAD_PAGE). */
  limit?: number;
  /** Only items strictly older than this time (a cursor for paging from the sealed store). */
  before?: number;
}

export interface ThreadView {
  /** The page, oldest first: the last item is the newest. */
  items: ThreadItem[];
  /** Older items exist above this page. */
  more: boolean;
  /** Where the page starts in the whole oldest-first list. */
  start: number;
}

const time = (t: ThreadItem): number => (Number.isFinite(t.ts) ? t.ts : 0);

/** Same sender and text share a ref, even across distinct sends in one
 *  millisecond. Preserve the local delivery ID and the page floor time. */
export const itemKey = (t: ThreadItem): string => `${t.ref}/${t.deliveryId}@${time(t)}`;

/** The whole model, oldest first by time. Equal times keep the model's (arrival) order. */
export function oldestFirst(model: ThreadItem[]): ThreadItem[] {
  // Array.prototype.sort is stable, so ties stay in arrival order.
  return [...model].sort((a, b) => time(a) - time(b));
}

const pageSize = (raw: number | undefined): number => (raw !== undefined && Number.isFinite(raw) ? Math.max(1, Math.floor(raw)) : THREAD_PAGE);

/** A page of an already-built model, newest first. Equal times keep the model's (arrival) order.
 *  Not used on screen since 0.6.2 (the thread reads newest at the bottom); kept for callers that
 *  want the newest item first. */
export function pageNewestFirst(model: ThreadItem[], opts: ThreadViewOptions = {}): { items: ThreadItem[]; more: boolean } {
  const limit = pageSize(opts.limit);
  const before = opts.before;
  const kept = before === undefined ? model : model.filter((t) => time(t) < before);
  const sorted = [...kept].sort((a, b) => time(b) - time(a));
  return { items: sorted.slice(0, limit), more: sorted.length > limit };
}

/** The newest `limit` items of an already-built model, shown oldest first (newest at the bottom). */
export function pageOldestFirst(model: ThreadItem[], opts: ThreadViewOptions = {}): ThreadView {
  const limit = pageSize(opts.limit);
  const before = opts.before;
  const kept = oldestFirst(before === undefined ? model : model.filter((t) => time(t) < before));
  const start = Math.max(0, kept.length - limit);
  return { items: kept.slice(start), more: start > 0, start };
}

/** The time a key from `itemKey` carries (what follows its last "@"); null when it has none. */
function keyTime(key: string): number | null {
  const at = key.lastIndexOf("@");
  const text = at < 0 ? "" : key.slice(at + 1);
  const n = text === "" ? Number.NaN : Number(text);
  return Number.isFinite(n) ? n : null;
}

/**
 * The page of `all` (oldest first, from `oldestFirst`) that starts at the item named `floor`, and
 * never holds fewer than the newest `page` items. With no floor it is the newest `page` items.
 *
 * A floor that is no longer in the list (the in-memory window is the newest 500, so the oldest
 * item leaves when one arrives; or the item's key changed) does not collapse the page: it starts
 * at the oldest item still there at or after the floor's time (the key carries the time), so a
 * member who loaded older messages keeps everything that is still in the window. Only a floor
 * with no readable time, or one newer than every item, falls back to the newest `page` items.
 */
export function pageFrom(all: ThreadItem[], floor: string | null, page: number = THREAD_PAGE): ThreadView {
  const size = pageSize(page);
  const newest = Math.max(0, all.length - size);
  let at = floor === null ? -1 : all.findIndex((t) => itemKey(t) === floor);
  if (at < 0 && floor !== null) {
    const from = keyTime(floor);
    if (from !== null) at = all.findIndex((t) => time(t) >= from);
  }
  const start = at < 0 ? newest : Math.min(at, newest);
  return { items: all.slice(start), more: start > 0, start };
}

/** The floor one page above `view`: what "Load older messages" asks for. Null when nothing is older. */
export function olderFloor(all: ThreadItem[], view: ThreadView, page: number = THREAD_PAGE): string | null {
  if (view.start <= 0 || all.length === 0) return null;
  return itemKey(all[Math.max(0, view.start - pageSize(page))]);
}

/** The thread for `messages`: its newest page, oldest first. */
export function threadView(messages: GroupMessage[], opts: ThreadViewOptions = {}): ThreadView {
  return pageOldestFirst(threadModel(messages), opts);
}
