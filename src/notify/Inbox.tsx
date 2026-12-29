// =====================================================================
// citrate-core: the in-app inbox (L3-WP15, design board 08). Every item a registered source
// reported (./inboxSlice.ts), newest first, with a filter for all, waiting and mentions. A row
// opens the surface where the member acts (its route, through `go`) and marks the item read; a
// waiting item stays until its source resolves it. Times are the source's. New waiting items are
// announced by the bell (always mounted), not here.
// =====================================================================
import { useState } from "react";
import { filterItems, inboxCounts, markAllRead, markRead, useInboxItems } from "./inboxSlice";
import type { InboxFilter } from "./types";
import { selectMentionGroup } from "./sources/mentions";
import { InboxPermissionCard } from "./PermissionCard";

const FILTERS: { id: InboxFilter; label: string }[] = [
  { id: "all", label: "All" },
  { id: "waiting", label: "Waiting on you" },
  { id: "mentions", label: "Mentions" },
];

const when = (at: number) => new Date(at).toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });

export function Inbox({ go }: { go: (route: string) => void }) {
  const items = useInboxItems();
  const [filter, setFilter] = useState<InboxFilter>("all");
  const [unavailable, setUnavailable] = useState(false);
  const shown = filterItems(items, filter);
  const { unread } = inboxCounts(items);
  return (
    <section aria-label="Inbox" style={{ display: "flex", flexDirection: "column", gap: 10 }}>
      {/* L3-WP13 part c: the OS notification permission is offered here, never at launch. */}
      <InboxPermissionCard />
      <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
        {FILTERS.map((f) => (
          <button key={f.id} type="button" className="btn btn-ghost btn-sm" aria-pressed={filter === f.id} onClick={() => setFilter(f.id)} style={{ fontWeight: filter === f.id ? 600 : 400 }}>
            {f.label}
          </button>
        ))}
        <span style={{ flex: 1 }} />
        <button type="button" className="btn btn-ghost btn-sm" disabled={unread === 0} onClick={() => markAllRead()}>
          Mark all read
        </button>
      </div>
      {unavailable && <p role="alert">This group is unavailable. Open Groups to refresh your list.</p>}
      {shown.length === 0 ? (
        <p style={{ margin: 0, fontSize: 12.5, color: "var(--tx-2)" }}>Nothing here yet.</p>
      ) : (
        <ul aria-label="Inbox items" style={{ listStyle: "none", margin: 0, padding: 0, display: "flex", flexDirection: "column" }}>
          {shown.map((i) => (
            <li key={i.id} style={{ borderTop: "1px solid var(--line-1)" }}>
              <button
                type="button"
                onClick={() => {
                  if (i.sourceId === "mentions" && !selectMentionGroup(i)) {
                    setUnavailable(true);
                    return;
                  }
                  setUnavailable(false);
                  markRead(i.id);
                  go(i.route);
                }}
                // Plain row styles; the browser's focus ring stays (no "all: unset").
                style={{ cursor: "pointer", display: "flex", flexDirection: "column", gap: 2, padding: "8px 2px", width: "100%", boxSizing: "border-box", background: "transparent", border: "none", textAlign: "left", font: "inherit", color: "inherit" }}
              >
                <span style={{ display: "flex", gap: 8, alignItems: "baseline" }}>
                  {!i.read && <span className="sr-only">Unread. </span>}
                  <span style={{ fontSize: 13, fontWeight: i.read ? 400 : 600, flex: 1, minWidth: 0 }}>{i.title}</span>
                  <span className="mono" style={{ fontSize: 10.5, color: "var(--tx-3)" }}>
                    {when(i.at)}
                  </span>
                </span>
                {i.detail && <span style={{ fontSize: 12, color: "var(--tx-2)" }}>{i.detail}</span>}
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
