// L6-WP17a: Connections › Webhooks. The endpoints come from core (`webhooks_list`, the
// `<app local data>/webhooks/endpoints.json` file); an add goes through `webhook_add`, which keeps
// the signing secret in the OS keychain and returns it once. The secret is held in this component's
// state only until the member presses Done, and no list or later render carries it.
// L6-WP17c: each endpoint has a Test button (`webhook_test`: one signed ping, sent now) and the
// section lists the delivery log (`webhook_deliveries`). L6-WP17d: node state and cluster health
// are sent automatically (the WEBHOOKS flag, on); ceremony outcomes have no source yet, and the
// note says exactly that (Rule 1).
import { useEffect, useState } from "react";
import { bridge } from "../../bridge";
import { isUnavailable } from "../../bridge/types";
import type { WebhookDelivery, WebhookEvent, WebhookView } from "../../bridge/lanes/l6";
import type { Store } from "../../shell/store";

const EVENTS: { id: WebhookEvent; label: string }[] = [
  { id: "ceremony_outcome", label: "ceremony outcome" },
  { id: "node_state", label: "node state" },
  { id: "cluster_health", label: "cluster health" },
];

const labelOf = (e: WebhookEvent) => EVENTS.find((x) => x.id === e)?.label ?? e;
const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

function deliveryText(d: WebhookDelivery): string {
  const tries = d.attempts === 1 ? "1 attempt" : `${d.attempts} attempts`;
  const status = d.status === null ? "" : ` · ${d.status}`;
  const when = new Date(d.at * 1000).toLocaleString();
  return d.ok
    ? `${d.event} · delivered${status} · ${tries} · ${when}`
    : `${d.event} · not delivered${status} · ${tries} · ${when} · ${d.error ?? "no reason given"}`;
}

export function WebhooksSection({ store }: { store: Store }) {
  const [hooks, setHooks] = useState<WebhookView[]>([]);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [url, setUrl] = useState("");
  const [events, setEvents] = useState<WebhookEvent[]>(EVENTS.map((e) => e.id));
  const [busy, setBusy] = useState(false);
  const [secret, setSecret] = useState<{ url: string; value: string } | null>(null);
  const [deliveries, setDeliveries] = useState<WebhookDelivery[]>([]);
  const [testing, setTesting] = useState<string | null>(null);

  const loadDeliveries = async () => {
    try {
      setDeliveries(await bridge.mcpCatalog.webhookDeliveries());
    } catch {
      // The web preview has no log, and a log that cannot be read leaves the last one shown.
    }
  };

  const load = async () => {
    try {
      setHooks(await bridge.mcpCatalog.webhooksList());
      setLoadError(null);
    } catch (e) {
      setLoadError(isUnavailable(e) ? "Webhook endpoints are saved by the desktop app." : message(e));
    }
  };
  useEffect(() => {
    void load();
    void loadDeliveries();
  }, []);

  const test = async (id: string) => {
    if (testing) return;
    setTesting(id);
    try {
      await bridge.mcpCatalog.webhookTest(id);
      await loadDeliveries();
    } catch (e) {
      store.toast("The test was not sent: " + message(e));
    } finally {
      setTesting(null);
    }
  };

  const toggle = (id: WebhookEvent) =>
    setEvents((cur) => (cur.includes(id) ? cur.filter((x) => x !== id) : EVENTS.map((e) => e.id).filter((x) => x === id || cur.includes(x))));

  const add = async () => {
    const u = url.trim();
    if (!u || busy) return;
    setBusy(true);
    try {
      const added = await bridge.mcpCatalog.webhookAdd(u, events);
      setSecret({ url: added.endpoint.url, value: added.secretOnce });
      setUrl("");
      await load();
    } catch (e) {
      store.toast("The endpoint was not saved: " + message(e));
    } finally {
      setBusy(false);
    }
  };

  const remove = async (id: string) => {
    try {
      setHooks(await bridge.mcpCatalog.webhookRemove(id));
    } catch (e) {
      store.toast("The endpoint was not removed: " + message(e));
    }
  };

  return (
    <div data-testid="webhooks-section" style={{ display: "flex", flexDirection: "column", gap: 12 }}>
      <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
        <span className="eyebrow">Webhooks</span>
        <span className="mono" style={{ fontSize: 9, letterSpacing: ".1em", textTransform: "uppercase", padding: "2px 8px", borderRadius: 999, border: "1px solid var(--warn)", color: "var(--warn)", background: "var(--warn-bg)" }}>
          node and cluster events sent
        </span>
      </div>
      <div className="surface" style={{ display: "flex", flexDirection: "column" }}>
        <p data-testid="webhooks-delivery-note" style={{ fontSize: 12.5, lineHeight: 1.6, color: "var(--tx-3)", margin: 0, padding: 16, borderBottom: "1px solid var(--line-1)" }}>
          Endpoints are saved on this computer with a signing secret in your system keychain. When the node or the cluster service fails after its automatic restarts, and when it is running again, each endpoint that picked node state or cluster health gets one signed event. Ceremony outcomes are not sent yet in this build. Test sends one signed ping to an endpoint now.
        </p>
        {loadError && (
          <p style={{ fontSize: 12, color: "var(--tx-3)", margin: 0, padding: "10px 16px", borderBottom: "1px solid var(--line-1)" }}>{loadError}</p>
        )}
        {secret && (
          <div data-testid="webhook-secret-once" style={{ display: "flex", flexDirection: "column", gap: 8, padding: "12px 16px", borderBottom: "1px solid var(--line-1)", background: "var(--warn-bg)" }}>
            <span style={{ fontSize: 12.5 }}>
              Signing secret for <span className="mono">{secret.url}</span>. Copy it now: it is shown only this once.
            </span>
            <code className="mono" style={{ fontSize: 11.5, wordBreak: "break-all", userSelect: "all" }}>{secret.value}</code>
            <span>
              <button className="btn btn-secondary btn-sm" data-testid="webhook-secret-done" onClick={() => setSecret(null)}>Done</button>
            </span>
          </div>
        )}
        {hooks.map((h) => (
          <div key={h.id} style={{ display: "flex", alignItems: "center", gap: 12, padding: "11px 16px", borderBottom: "1px solid var(--line-1)" }}>
            <span style={{ flex: 1, minWidth: 0 }}>
              <span className="mono" style={{ display: "block", fontSize: 11.5, whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>{h.url}</span>
              <span className="mono" style={{ display: "block", fontSize: 9.5, color: "var(--tx-3)", marginTop: 1 }}>{h.events.map(labelOf).join(" · ")}</span>
            </span>
            <button className="btn btn-secondary btn-sm" data-testid={`webhook-test-${h.id}`} disabled={testing !== null} onClick={() => void test(h.id)}>
              {testing === h.id ? "Sending" : "Test"}
            </button>
            <button className="btn btn-ghost btn-sm" onClick={() => void remove(h.id)} style={{ color: "var(--tx-3)" }}>Remove</button>
          </div>
        ))}
        <div style={{ display: "flex", gap: 14, padding: "12px 16px 0", flexWrap: "wrap" }}>
          {EVENTS.map((e) => (
            <label key={e.id} className="mono" style={{ fontSize: 10.5, display: "flex", gap: 6, alignItems: "center" }}>
              <input type="checkbox" checked={events.includes(e.id)} onChange={() => toggle(e.id)} />
              {e.label}
            </label>
          ))}
        </div>
        <div style={{ display: "flex", gap: 10, padding: "12px 16px", alignItems: "center" }}>
          <input className="input" data-testid="webhook-url" value={url} onChange={(e) => setUrl(e.target.value)} placeholder="https://ops.example.com/citrate" style={{ flex: 1 }} onKeyDown={(e) => e.key === "Enter" && void add()} />
          <button className="btn btn-secondary btn-sm" data-testid="webhook-add" disabled={busy || events.length === 0} onClick={() => void add()}>Add endpoint</button>
        </div>
      </div>
      <div className="surface" data-testid="webhook-deliveries" style={{ display: "flex", flexDirection: "column" }}>
        <span className="eyebrow" style={{ padding: "12px 16px 6px" }}>Recent deliveries</span>
        {deliveries.length === 0 ? (
          <p style={{ fontSize: 12, color: "var(--tx-3)", margin: 0, padding: "0 16px 12px" }}>No deliveries yet.</p>
        ) : (
          deliveries.map((d) => (
            <div key={d.id} className="mono" style={{ fontSize: 10.5, padding: "6px 16px", borderTop: "1px solid var(--line-1)", color: d.ok ? "var(--tx-2)" : "var(--warn)" }}>
              <span>{hooks.find((h) => h.id === d.endpointId)?.url ?? "removed endpoint"}</span>
              <span style={{ display: "block", color: "var(--tx-3)" }}>{deliveryText(d)}</span>
            </div>
          ))
        )}
      </div>
    </div>
  );
}
