// =====================================================================
// HUP-S5.1 / S5.2 / S5.3: Settings › "Web search & decisions".
//
// The member's opt-ins for Hermes's web tools: its own headless browser (the managed Chromium),
// private search over a local SearXNG, page reading
// (local by default, the Jina Reader only by explicit choice), and the TypeSafe Jev backend for
// fast decisions on listed sites. Core stores them (hermes_web.rs) and passes them to the Hermes
// sidecar when it starts. Everything is off or local until the member changes it, except web search,
// which core turns on for a member who never saved these settings (0.6.4, SearXNG set up on this
// computer); every choice that sends data to a third party says so on the card.
//
// Save writes only what the member changed in this form: it re-reads the saved settings, applies the
// fields that differ from what the form loaded, and writes that. Another writer (Hermes › Controls,
// mounted next to this form) may have changed other fields since the form loaded; those are kept.
// =====================================================================
import { useEffect, useRef, useState } from "react";
import { BRIDGE_MODE } from "../bridge/mode";
import { invoke } from "../bridge/tauri/invoke";
import { localOnlyDoesNotApply, remoteServiceLine } from "../agent/remoteServices";
import { HELD_DURING_START, hermesRunningSlice, hermesStarting } from "../shell/slices/hermesRunning";
import { subscribeWebSettings } from "../agent/webSettingsSync";
import { patchWebSettings } from "../agent/startSettingsWrite";
import {
  DEFAULT_WEB_SETTINGS,
  MAX_JEV_ORIGINS,
  isAbsolutePath,
  loadWebSettings,
  parseOrigins,
  searxngLine,
  sendsToThirdParty,
  type HermesWebSettings,
  type HermesWebStatus,
  type WebSettingsIo,
} from "../agent/webSearch";
import { readWebSettingsUnlessSuperseded } from "../agent/webSettingsSync";

/** The fields of `draft` that differ from `baseline` (what the form loaded or last saved). */
export function changedFields(baseline: HermesWebSettings, draft: HermesWebSettings): Partial<HermesWebSettings> {
  const out: Partial<HermesWebSettings> = {};
  for (const k of Object.keys(draft) as (keyof HermesWebSettings)[]) {
    if (JSON.stringify(draft[k]) !== JSON.stringify(baseline[k])) (out as Record<string, unknown>)[k] = draft[k];
  }
  return out;
}

const defaultIo: WebSettingsIo = {
  mode: BRIDGE_MODE === "tauri" ? "tauri" : "sim",
  invoke: <T,>(cmd: string, args?: Record<string, unknown>) => invoke<T>(cmd, args),
};

const label = { fontSize: 12.5, color: "var(--tx-1)" } as const;
const hint = { fontSize: 11.5, color: "var(--tx-3)", lineHeight: 1.45 } as const;
const input = {
  fontFamily: "var(--font-mono)",
  fontSize: 12,
  padding: "6px 8px",
  border: "1px solid var(--line-1)",
  borderRadius: "var(--r-1)",
  background: "var(--srf-0)",
  color: "var(--tx-1)",
  width: "100%",
} as const;

function PathField({
  id,
  value,
  placeholder,
  disabled,
  onChange,
}: {
  id: string;
  value: string | null;
  placeholder: string;
  disabled: boolean;
  onChange: (v: string) => void;
}) {
  const v = value ?? "";
  const bad = v.trim() !== "" && !isAbsolutePath(v);
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 3 }}>
      <input data-testid={id} style={input} value={v} placeholder={placeholder} disabled={disabled} onChange={(e) => onChange(e.target.value)} />
      {bad && (
        <span data-testid={`${id}-bad`} style={{ ...hint, color: "var(--warn-text, var(--tx-2))" }}>
          Use the full path, starting with / (or a drive letter on Windows).
        </span>
      )}
    </div>
  );
}

export function WebSearchSettings({ io = defaultIo, localOnly = false }: { io?: WebSettingsIo; localOnly?: boolean }) {
  const desktop = io.mode === "tauri";
  const [status, setStatus] = useState<HermesWebStatus | null>(null);
  const [draft, setDraft] = useState<HermesWebSettings>(DEFAULT_WEB_SETTINGS);
  // What the form loaded (or last saved): the baseline that tells which fields the member changed.
  const [baseline, setBaseline] = useState<HermesWebSettings>(DEFAULT_WEB_SETTINGS);
  const [originsText, setOriginsText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  // This form's id on the web-settings channel (webSettingsSync.ts), and its latest state for the
  // listener below, which runs outside a render.
  const [me] = useState(() => Symbol("web-search-form"));
  const latest = useRef({ draft, baseline, originsText });
  latest.current = { draft, baseline, originsText };

  // Another view (the Controls panel's Web search switch) saved: show what core saved now, and
  // re-baseline so Save compares against it. The member's own unsaved edits here are kept.
  useEffect(
    () =>
      subscribeWebSettings((st, source) => {
        if (source === me) return;
        const cur = latest.current;
        const edits = changedFields(cur.baseline, { ...cur.draft, jevOrigins: parseOrigins(cur.originsText).origins });
        const next = { ...st.settings, ...edits };
        setStatus(st);
        setBaseline(st.settings);
        setDraft(next);
        if (!("jevOrigins" in edits)) setOriginsText(next.jevOrigins.join("\n"));
      }),
    [me],
  );

  useEffect(() => {
    if (!desktop) return;
    let live = true;
    // Dropped (null) if the other view saved while this read was in flight: the subscription above
    // already applied that newer value, and this answer is older.
    readWebSettingsUnlessSuperseded(() => loadWebSettings(io))
      .then((st) => {
        if (!live || !st) return;
        setStatus(st);
        setDraft(st.settings);
        setBaseline(st.settings);
        setOriginsText(st.settings.jevOrigins.join("\n"));
      })
      .catch((e) => live && setError(String(e)));
    return () => {
      live = false;
    };
  }, [desktop, io]);

  // 0.6.4: Retry the on-device SearXNG setup (components_update routes "searxng" to it), then
  // re-read what core reports.
  const [retrying, setRetrying] = useState(false);
  const retrySetup = async () => {
    setRetrying(true);
    try {
      await io.invoke<string>("components_update", { name: "searxng" });
      setStatus(await loadWebSettings(io));
    } catch (e) {
      setError(String(e));
    } finally {
      setRetrying(false);
    }
  };

  const parsed = parseOrigins(originsText);
  const tooMany = parsed.origins.length > MAX_JEV_ORIGINS;
  const set = (patch: Partial<HermesWebSettings>) => setDraft((d) => ({ ...d, ...patch }));
  const disabled = !desktop || saving;

  // Hermes reads these at start: while a start or restart is in flight, Save waits.
  const held = hermesRunningSlice.use().starting > 0;

  const save = async () => {
    if (parsed.bad.length || tooMany || hermesStarting()) return;
    setSaving(true);
    setError(null);
    try {
      const edits = changedFields(baseline, { ...draft, jevOrigins: parsed.origins });
      // One write at a time across every view (patchWebSettings, startSettingsWrite.ts): re-read, apply only the
      // fields changed here, write, announce, then let the next writer in.
      // Held (null) if a Hermes start began while this write waited: the draft stays unsaved and
      // the "Hermes is starting" line shows; Save works again once Hermes is up.
      const st = await patchWebSettings(io, edits, me);
      if (!st) return;
      setStatus(st);
      setDraft(st.settings);
      setBaseline(st.settings);
      setOriginsText(st.settings.jevOrigins.join("\n"));
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 12 }} data-testid="web-settings">
      {!desktop && (
        <div className="surface" style={{ padding: 14 }} data-testid="web-settings-preview">
          <span style={hint}>Web search and decision settings are desktop-only. This preview shows the defaults and cannot change them.</span>
        </div>
      )}
      {status?.loadError && (
        <div className="surface" style={{ padding: 14 }} data-testid="web-settings-load-error">
          <span style={hint}>{status.loadError}</span>
        </div>
      )}

      {/* ---------- Hermes's browser ---------- */}
      <div className="surface" style={{ padding: 18, display: "flex", flexDirection: "column", gap: 10 }}>
        <span className="eyebrow">Hermes's browser</span>
        <label style={{ display: "flex", gap: 8, alignItems: "center", ...label }}>
          <input type="checkbox" data-testid="browser-toggle" checked={draft.browserEnabled} disabled={disabled} onChange={(e) => set({ browserEnabled: e.target.checked })} />
          Let Hermes open and use web pages in its own browser
        </label>
        <span style={hint}>
          Off by default. Hermes uses a separate headless browser with a fresh private profile each time, never your own profile, and you can watch it in the Browser pop-out. Pages it reads are untrusted: after it reads one, every click, entry or new address needs your approval. Attaching to your own Chrome is asked for each session in the pop-out, never set here.
        </span>
        <span style={hint} data-testid="browser-state">
          {status?.managedChromium
            ? "The managed Chromium is installed and will be used."
            : "The managed Chromium is not installed yet (it comes with the signed component updater). Until then Hermes uses a Chrome already on this computer, or says it is not installed."}
        </span>
      </div>

      {/* ---------- search + reading ---------- */}
      <div className="surface" style={{ padding: 18, display: "flex", flexDirection: "column", gap: 10 }}>
        <span className="eyebrow">Web search & page reading</span>
        {status?.searchUnavailable && !draft.searxngPath ? (
          // Lead decision 3: hidden where Core cannot set SearXNG up (Windows until proven).
          <span style={label} data-testid="web-search-unavailable">
            {status.searchUnavailable}
          </span>
        ) : (
          <label style={{ display: "flex", gap: 8, alignItems: "center", ...label }}>
            <input type="checkbox" data-testid="web-search-toggle" checked={draft.searchEnabled} disabled={disabled} onChange={(e) => set({ searchEnabled: e.target.checked })} />
            Let Hermes search the web and read pages
          </label>
        )}
        <span style={hint}>
          On for new installs. Search runs on a private search program (SearXNG) on this computer, which Citrate Core sets up for you from its upstream sources (about 75 MB of downloads, about 220 MB on disk). It forwards each query to the search engines it is configured for. Whatever Hermes reads on the web is treated as untrusted: after it, every action needs your approval.
        </span>
        <span style={hint} data-testid="searxng-state">
          {searxngLine(status)}
        </span>
        {desktop && status?.searxngSetup?.state === "failed" && !status.searxngFound && (
          <button type="button" className="btn btn-sm" data-testid="searxng-retry" disabled={retrying} onClick={() => void retrySetup()}>
            {retrying ? "Trying again" : "Retry"}
          </button>
        )}
        <span style={label}>Your own SearXNG program (optional)</span>
        <PathField id="searxng-path" value={draft.searxngPath} placeholder="/path/to/searxng-run" disabled={disabled} onChange={(v) => set({ searxngPath: v })} />
        <span style={label}>How pages are read</span>
        <label style={{ display: "flex", gap: 8, alignItems: "center", ...label }}>
          <input type="radio" name="reader" data-testid="reader-local" checked={draft.reader === "local"} disabled={disabled} onChange={() => set({ reader: "local" })} />
          On this machine (default)
        </label>
        <label style={{ display: "flex", gap: 8, alignItems: "center", ...label }}>
          <input type="radio" name="reader" data-testid="reader-jina" checked={draft.reader === "jina"} disabled={disabled} onChange={() => set({ reader: "jina" })} />
          Jina Reader (third-party service)
        </label>
        {draft.reader === "jina" && (
          <>
            <span style={hint} data-testid="jina-notice">
              Every URL Hermes reads is sent to r.jina.ai, which fetches the page for you. A key is optional.
            </span>
            <PathField id="jina-key-file" value={draft.jinaKeyFile} placeholder="/path/to/jina.key (optional)" disabled={disabled} onChange={(v) => set({ jinaKeyFile: v })} />
          </>
        )}
      </div>

      {/* ---------- Jev ---------- */}
      <div className="surface" style={{ padding: 18, display: "flex", flexDirection: "column", gap: 10 }}>
        <span className="eyebrow">Fast decisions</span>
        <span style={hint} data-testid="jev-remote">
          {remoteServiceLine("TypeSafe Jev")}
        </span>
        {localOnly && (
          <span style={hint} data-testid="jev-local-only-note">
            {localOnlyDoesNotApply("TypeSafe Jev")}
          </span>
        )}
        <span style={hint}>
          Hermes makes quick choices (which button to press, which result fits) with your local model. You can let TypeSafe Jev, a third-party service, make them instead for sites you list.
        </span>
        <label style={{ display: "flex", gap: 8, alignItems: "center", ...label }}>
          <input type="checkbox" data-testid="jev-toggle" checked={draft.jevEnabled} disabled={disabled} onChange={(e) => set({ jevEnabled: e.target.checked })} />
          Use TypeSafe Jev on the sites below
        </label>
        {draft.jevEnabled && (
          <>
            <span style={hint} data-testid="jev-notice">
              For these sites the page snapshot and the question are sent to TypeSafe. Never for a site where you are signed in, and never while Hermes is attached to your own browser.
            </span>
            <span style={label}>Sites (one per line, https only)</span>
            <textarea data-testid="jev-origins" style={{ ...input, minHeight: 70 }} value={originsText} disabled={disabled} onChange={(e) => setOriginsText(e.target.value)} placeholder="https://shop.example" />
            {parsed.bad.length > 0 && (
              <span data-testid="jev-origins-bad" style={hint}>
                Not a site address: {parsed.bad.join(", ")}. Use https://host or https://host:port.
              </span>
            )}
            {tooMany && <span style={hint}>At most {MAX_JEV_ORIGINS} sites.</span>}
            <label style={{ display: "flex", gap: 8, alignItems: "center", ...label }}>
              <input type="checkbox" data-testid="jev-non-web" checked={draft.jevNonWeb} disabled={disabled} onChange={(e) => set({ jevNonWeb: e.target.checked })} />
              Also for choices that are not about a website
            </label>
            <span style={label}>TypeSafe key file</span>
            <PathField id="jev-key-file" value={draft.jevKeyFile} placeholder="/path/to/typesafe.key" disabled={disabled} onChange={(v) => set({ jevKeyFile: v })} />
            <span style={hint} data-testid="jev-key-custody">
              Keeping this key in your custody vault is pending owner sign-off. For now, point to a key file only you can read. Without a key, Jev stays off.
            </span>
          </>
        )}
      </div>

      {/* ---------- what leaves the machine ---------- */}
      <div className="surface" style={{ padding: 18, display: "flex", flexDirection: "column", gap: 8 }}>
        <span className="eyebrow">What leaves this machine</span>
        {sendsToThirdParty(draft) ? null : (
          <span style={hint} data-testid="web-local-only">
            Nothing goes to a third party with these choices (search engines still see queries when search is on).
          </span>
        )}
        <ul data-testid="web-notices" style={{ margin: 0, paddingLeft: 18, display: "flex", flexDirection: "column", gap: 4 }}>
          {(status?.notices ?? []).map((n) => (
            <li key={n} style={hint}>
              {n}
            </li>
          ))}
        </ul>
        <span style={hint}>Changes apply the next time Hermes starts.</span>
        <div style={{ display: "flex", gap: 10, alignItems: "center" }}>
          <button className="btn btn-secondary btn-sm" data-testid="web-save" disabled={disabled || held || parsed.bad.length > 0 || tooMany} onClick={() => void save()}>
            {saving ? "Saving…" : "Save"}
          </button>
          {held && (
            <span data-testid="web-held" style={hint}>
              {HELD_DURING_START}
            </span>
          )}
          {error && (
            <span data-testid="web-error" style={hint}>
              {error}
            </span>
          )}
        </div>
      </div>
    </div>
  );
}
