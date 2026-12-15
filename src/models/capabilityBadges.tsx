// =====================================================================
// citrate-core: L5-WP06b, capability badges on screen (AR-E7.2, F-16).
//
// What a model can do now, as small badges beside its name in Models and in the chat model
// picker. A badge is drawn only for a capability core reports usable now (`usableBadges`); a
// capability that needs something first (a projector download, a key) is a line saying what it
// needs, shown where there is room (Models). No record, an unreadable list or a choice core keeps
// no record for (the Citrate gateway) draws nothing: nothing here guesses a capability.
//
// Data source (Rule 7): core's `model_capabilities_list` through `bridge.media.capabilitiesList`
// (verified local GGUF headers, the running server, the connected providers' model lists joined
// with the pinned vendor table, the on-chain registry). One shared read serves every badge on
// screen; it is read again when a surface asks (`refresh`) or when it is older than FRESH_MS.
// Tested by capabilityBadges.test.tsx and modelsSurfaceBadges.test.tsx.
// =====================================================================
import { useEffect, useSyncExternalStore, type CSSProperties } from "react";
import { bridge } from "../bridge";
import type { CapName, MediaDomain, ModelCapabilities } from "../bridge/lanes/l5";
import type { ModelChoice } from "../agent/modelRouter";
import { capLabel, needLine, usableBadges } from "./capabilities";

/** How long one read of core's list serves the badges before a surface that mounts reads again. */
export const FRESH_MS = 5_000;

export interface CapsSnapshot {
  byId: ReadonlyMap<string, ModelCapabilities>;
  /** Why the last read failed; null when it worked or nothing was read yet. */
  error: string | null;
}

export interface CapsStore {
  get(): CapsSnapshot;
  subscribe(fn: () => void): () => void;
  /** Read core's list now (readers that ask while a read is under way share it). */
  refresh(): Promise<void>;
  /** Read only when there is no read yet or the last one is older than FRESH_MS. */
  ensureFresh(): Promise<void>;
  /** Forget everything (tests, sign-out). */
  reset(): void;
}

const EMPTY: CapsSnapshot = { byId: new Map(), error: null };

export function createCapsStore(media: Pick<MediaDomain, "capabilitiesList">, now: () => number = Date.now): CapsStore {
  let snap = EMPTY;
  let readAt: number | null = null;
  let inflight: Promise<void> | null = null;
  let epoch = 0;
  const listeners = new Set<() => void>();
  const set = (next: CapsSnapshot) => {
    snap = next;
    for (const fn of listeners) fn();
  };
  const refresh = (): Promise<void> => {
    if (inflight) return inflight;
    const mine = epoch;
    inflight = (async () => {
      try {
        const list = await media.capabilitiesList();
        if (mine !== epoch) return;
        set({ byId: new Map(list.map((c) => [c.id, c])), error: null });
      } catch (e) {
        if (mine !== epoch) return;
        // A failed read shows no badge at all: an old record may no longer be true.
        set({ byId: new Map(), error: e instanceof Error ? e.message : String(e) });
      } finally {
        if (mine === epoch) {
          readAt = now();
          inflight = null;
        }
      }
    })();
    return inflight;
  };
  return {
    get: () => snap,
    subscribe(fn) {
      listeners.add(fn);
      return () => void listeners.delete(fn);
    },
    refresh,
    ensureFresh() {
      if (inflight) return inflight;
      if (readAt !== null && now() - readAt < FRESH_MS) return Promise.resolve();
      return refresh();
    },
    reset() {
      epoch += 1;
      inflight = null;
      readAt = null;
      set(EMPTY);
    },
  };
}

/** The app's shared read of core's capability records. */
export const capsStore: CapsStore = createCapsStore({ capabilitiesList: () => bridge.media.capabilitiesList() });

/** Core's capability id for a router choice (`model_caps_ipc`: a local model keeps its id, a cloud
 *  model is `cloud:<provider>:<model>`, a registry model `registry:<id>`). The gateway has none. */
export function capsIdForChoice(c: Pick<ModelChoice, "id" | "source" | "cloud">): string | null {
  if (c.source === "local") return c.id;
  if (c.source === "cloud") return c.cloud ? `cloud:${c.cloud.providerId}:${c.cloud.model}` : null;
  if (c.source === "registry") return `registry:${c.id}`;
  return null;
}

const wrap: CSSProperties = { display: "inline-flex", flexWrap: "wrap", gap: 4, alignItems: "center", flexShrink: 0 };
const chip: CSSProperties = {
  fontSize: 10,
  letterSpacing: ".04em",
  lineHeight: 1.5,
  padding: "0 6px",
  borderRadius: 999,
  border: "1px solid var(--line-1)",
  color: "var(--tx-2)",
  whiteSpace: "nowrap",
};

export interface CapabilityBadgesProps {
  caps: ModelCapabilities | undefined;
  /** Also say what a capability needs before it can be used (one line each). */
  needs?: boolean;
  /** Badges to leave out where every row has them (the chat picker leaves out Text). */
  omit?: readonly CapName[];
}

/** The badges of one capability record. Draws nothing when there is nothing true to draw. */
export function CapabilityBadges({ caps, needs = false, omit = [] }: CapabilityBadgesProps) {
  if (!caps) return null;
  const usable = usableBadges(caps).filter((c) => !omit.includes(c));
  const lines = needs ? needLine(caps) : [];
  if (usable.length === 0 && lines.length === 0) return null;
  return (
    <>
      {usable.length > 0 && (
        <span data-cap-badges="" role="group" aria-label={`Can do now: ${usable.map(capLabel).join(", ")}`} style={wrap}>
          {usable.map((c) => (
            <span key={c} data-cap={c} className="mono" style={chip}>
              {capLabel(c)}
            </span>
          ))}
        </span>
      )}
      {lines.map((l) => (
        <span key={l} data-cap-need="" style={{ fontSize: 11, color: "var(--tx-3)" }}>
          {l}
        </span>
      ))}
    </>
  );
}

function useCaps(id: string | null, store: CapsStore): ModelCapabilities | undefined {
  const snap = useSyncExternalStore(store.subscribe, store.get, store.get);
  useEffect(() => {
    if (id !== null) void store.ensureFresh();
  }, [id, store]);
  return id === null ? undefined : snap.byId.get(id);
}

/** The badges of the model core knows as `id` (Models). */
export function ModelBadges({ id, store = capsStore, needs = false }: { id: string; store?: CapsStore; needs?: boolean }) {
  return <CapabilityBadges caps={useCaps(id, store)} needs={needs} />;
}

/** The badges of a chat picker choice. Text is left out: every choice in the picker chats. */
export function ChoiceBadges({ choice, store = capsStore }: { choice: Pick<ModelChoice, "id" | "source" | "cloud">; store?: CapsStore }) {
  return <CapabilityBadges caps={useCaps(capsIdForChoice(choice), store)} omit={["text"]} />;
}
