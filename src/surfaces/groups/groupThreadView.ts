// =====================================================================
// citrate-core — Groups › Chat thread view (0.6.0 L4-WP02, AR-E5.1, F-14, D12)
//
// The thread reads newest first: top-level items ordered by their time, newest at the top, a page
// of 50 at a time with "Load older messages" below. Replies keep their fold oldest first, so a
// conversation inside a fold still reads in the order it was said.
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
  items: ThreadItem[];
  /** Older items exist beyond this page. */
  more: boolean;
}

const time = (t: ThreadItem): number => (Number.isFinite(t.ts) ? t.ts : 0);

/** A page of an already-built model, newest first. Equal times keep the model's (arrival) order. */
export function pageNewestFirst(model: ThreadItem[], opts: ThreadViewOptions = {}): ThreadView {
  const raw = opts.limit ?? THREAD_PAGE;
  const limit = Number.isFinite(raw) ? Math.max(1, Math.floor(raw)) : THREAD_PAGE;
  const before = opts.before;
  const kept = before === undefined ? model : model.filter((t) => time(t) < before);
  // Array.prototype.sort is stable, so ties stay in arrival order.
  const sorted = [...kept].sort((a, b) => time(b) - time(a));
  return { items: sorted.slice(0, limit), more: sorted.length > limit };
}

/** The thread for `messages`, newest first, one page. */
export function threadView(messages: GroupMessage[], opts: ThreadViewOptions = {}): ThreadView {
  return pageNewestFirst(threadModel(messages), opts);
}
