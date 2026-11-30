// created: 2026-11-29 | branch: feat/v60-l6-wp11a-marketplace-tabs
// author: Larry Klosowski (L6 lane, L6-WP11a)
// status: active
//
// L6-WP11a: Marketplace › MCP servers. The catalog comes from core (`mcp_catalog_list`: the brand
// servers pinned in the app, and the signed subregistry once the catalog key is issued). "Search
// all" lists one page of the official MCP Registry (`mcp_registry_search`), each row badged by
// core against that catalog. A row is shown as Verified or Reviewed only when it came from the
// pinned list or a signed document that verified. Nothing here installs or runs a server: install
// is WP10, through the existing review step.
import { useEffect, useState, type FormEvent } from "react";
import { bridge } from "../../bridge";
import { isUnavailable } from "../../bridge/types";
import type { McpCatalogEntry, McpCatalogView, RegistrySearchView, TrustBadge } from "../../bridge/lanes/l6";
import { badgeText } from "./trustBadge";

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));
const muted = { fontSize: 12, color: "var(--tx-2)", lineHeight: 1.5 } as const;

/** The badge a catalog row may show: a vouched-for badge only from a pinned or signed source. */
export function catalogBadge(trust: TrustBadge, view: Pick<McpCatalogView, "source" | "signed">): TrustBadge {
  const vouched = trust === "verified_brand" || trust === "curated";
  const trusted = view.source === "pinned" || view.signed;
  return vouched && !trusted ? "registry_unreviewed" : trust;
}

export function EntryRow({ e, badge }: { e: McpCatalogEntry; badge: TrustBadge }) {
  return (
    <li className="surface" data-entry={e.entryId} style={{ padding: "12px 16px", display: "flex", flexDirection: "column", gap: 4, listStyle: "none" }}>
      <span style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
        <span style={{ fontSize: 14, fontWeight: 500 }}>{e.name}</span>
        <span className="mono" data-trust={badge} style={{ fontSize: 10.5, border: "1px solid var(--line-1)", borderRadius: 999, padding: "2px 8px", color: "var(--tx-2)" }}>
          {badgeText(badge)}
        </span>
        {e.installed === true && <span style={{ fontSize: 11.5, color: "var(--tx-3)" }}>Added to your MCP servers</span>}
      </span>
      {e.summary && <span style={muted}>{e.summary}</span>}
      <span className="mono" style={{ fontSize: 10.5, color: "var(--tx-3)", overflowWrap: "anywhere" }}>
        {e.publisher}
        {e.remoteUrl ? ` · ${e.remoteUrl}` : ""}
        {e.packages[0] ? ` · ${e.packages[0].registryType} ${e.packages[0].identifier}@${e.packages[0].version}` : ""}
      </span>
    </li>
  );
}

/** The catalog: its signed-section state, then the rows. */
export function McpCatalogSection({ view }: { view: McpCatalogView }) {
  return (
    <section aria-label="MCP catalog" style={{ display: "flex", flexDirection: "column", gap: 10 }}>
      {view.refused && (
        <div className="surface" role="status" data-refusal={view.refused.code} style={{ padding: "12px 16px" }}>
          <span style={{ display: "block", fontSize: 13, fontWeight: 500 }}>{view.refused.message}</span>
          <span style={{ ...muted, display: "block", marginTop: 4 }}>The servers below are the ones pinned in this version of Core.</span>
        </div>
      )}
      {view.notice && <span role="status" style={muted}>{view.notice}</span>}
      {view.installedUnavailable && <span role="status" style={muted}>{view.installedUnavailable}</span>}
      <ul style={{ margin: 0, padding: 0, display: "flex", flexDirection: "column", gap: 8 }}>
        {view.entries.map((e) => (
          <EntryRow key={e.entryId} e={e} badge={catalogBadge(e.trust, view)} />
        ))}
      </ul>
    </section>
  );
}

function SearchAll() {
  const [q, setQ] = useState("");
  const [page, setPage] = useState<RegistrySearchView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const run = async (cursor?: string) => {
    const query = q.trim();
    if (!query || busy) return;
    setBusy(true);
    setError(null);
    try {
      const next = await bridge.mcpCatalog.registrySearch(query, cursor);
      setPage((cur) => (cursor && cur ? { ...next, entries: [...cur.entries, ...next.entries] } : next));
    } catch (e) {
      setPage(null);
      setError(isUnavailable(e) ? "Search all runs in the desktop app." : message(e));
    } finally {
      setBusy(false);
    }
  };
  const submit = (ev: FormEvent) => {
    ev.preventDefault();
    void run();
  };

  return (
    <section aria-label="Search all" style={{ display: "flex", flexDirection: "column", gap: 8 }}>
      <form role="search" onSubmit={submit} style={{ display: "flex", gap: 8 }}>
        <input
          data-testid="mcp-search-input"
          aria-label="Search the official MCP Registry"
          placeholder="Search all MCP servers"
          maxLength={128}
          value={q}
          onChange={(e) => setQ(e.target.value)}
          style={{ flex: 1, minWidth: 0 }}
        />
        <button type="submit" className="btn" data-testid="mcp-search-go" disabled={busy}>
          Search all
        </button>
      </form>
      <span style={muted}>Results from the official MCP Registry that Citrate has not reviewed say so.</span>
      {busy && <span role="status" style={muted}>Searching…</span>}
      {error && (
        <span role="alert" data-testid="mcp-search-error" style={{ ...muted, color: "var(--warn)" }}>
          {error}
        </span>
      )}
      {page && (
        <div data-testid="mcp-search-results" style={{ display: "flex", flexDirection: "column", gap: 8 }}>
          {page.entries.length === 0 ? (
            <span style={muted}>No servers matched.</span>
          ) : (
            <ul style={{ margin: 0, padding: 0, display: "flex", flexDirection: "column", gap: 8 }}>
              {page.entries.map((e) => (
                <EntryRow key={e.entryId} e={e} badge={e.trust} />
              ))}
            </ul>
          )}
          {page.nextCursor && (
            <button type="button" className="btn btn-ghost" disabled={busy} onClick={() => void run(page.nextCursor ?? undefined)} style={{ alignSelf: "flex-start" }}>
              More results
            </button>
          )}
        </div>
      )}
    </section>
  );
}

export function McpTab() {
  const [view, setView] = useState<McpCatalogView | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    bridge.mcpCatalog
      .mcpCatalogList()
      .then((v) => live && setView(v))
      .catch((e: unknown) => {
        if (live) setError(isUnavailable(e) ? "MCP servers are listed by the desktop app. This preview cannot check their sources." : message(e));
      });
    return () => {
      live = false;
    };
  }, []);

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
      {error && (
        <div className="surface" role="status" style={{ padding: "12px 16px" }}>
          <span style={{ fontSize: 13 }}>{error}</span>
        </div>
      )}
      {!view && !error && <span role="status" style={muted}>Reading the MCP catalog…</span>}
      {view && <McpCatalogSection view={view} />}
      <SearchAll />
    </div>
  );
}
