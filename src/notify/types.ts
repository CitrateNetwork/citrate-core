// =====================================================================
// citrate-core: in-app inbox types (lanes/L3_SHELL_ONBOARDING_NAV_NOTIFY.md 3.1, FROZEN; L3-WP15)
//
// Other lanes code against these: a lane adds a source with registerInboxSource (./inboxSlice.ts).
// A source pushes its items; for its sticky items a push is the full current set, so a sticky
// item the source stops reporting is resolved and leaves the inbox. Non-sticky items are history.
// =====================================================================

export type InboxKind = "waiting" | "mention" | "agent" | "setup" | "node" | "done";

export interface InboxItem {
  /** Source-scoped, stable: "<sourceId>:<key>". */
  id: string;
  kind: InboxKind;
  /** At most 64 chars, plain text. */
  title: string;
  /** At most 180 chars, plain text. */
  detail: string;
  /** Unix ms, from the source (never receipt time when the source has one). */
  at: number;
  /** Must pass resolveRoute(): the surface where the member acts. */
  route: string;
  sourceId: string;
  /** Waiting items stay until the source says resolved. */
  sticky: boolean;
  read: boolean;
}

export interface InboxSource {
  id: string;
  start(push: (items: InboxItem[]) => void): () => void;
}

export type InboxFilter = "all" | "waiting" | "mentions";
