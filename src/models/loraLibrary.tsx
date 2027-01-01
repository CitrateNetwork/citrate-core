// L5-WP17 (planset v060, L5_MODELS_MULTIMODAL_LORA 4): the on-chain adapter library line on the
// Adapters surface. It shows what core read from LoRAFactory (`lora_factory_list`): not in this
// build's address book, none published yet, the published adapters, or why the chain could not be
// read. Downloading one is part c; until then the surface keeps its "not built" note.
//
// Data source (Rule 7): `bridge.media.loraLibrary()` -> core's LoRAFactory and ModelRegistry
// reads. Adapter names are written by their creators, so they are shown as plain text only.
import { useEffect, useState } from "react";
import type { LoraLibraryView } from "../bridge/lanes/l5";

/** The one-line summary for a library view, in core's words. */
export function libraryLine(v: LoraLibraryView): string {
  if (v.state !== "listed") return v.note;
  const ready = v.entries.filter((e) => e.downloadable).length;
  return `${v.note} ${ready} of them have weights recorded.`;
}

export function OnChainAdapters({ load }: { load: () => Promise<LoraLibraryView> }) {
  const [view, setView] = useState<LoraLibraryView | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    load()
      .then((v) => live && setView(v))
      .catch((e) => live && setErr(e instanceof Error ? e.message : String(e)));
    return () => {
      live = false;
    };
  }, [load]);
  if (err) return <p className="fl-note" data-testid="lora-library" data-state="error">On-chain adapters could not be read: {err}</p>;
  if (!view) return <p className="fl-note" data-testid="lora-library" data-state="loading">Reading the on-chain adapter library…</p>;
  return (
    <div data-testid="lora-library" data-state={view.state}>
      <p className="fl-note">{libraryLine(view)}</p>
      {view.state === "listed" && (
        <ul style={{ margin: 0, paddingLeft: 18, fontSize: 12.5 }}>
          {view.entries.map((e) => (
            <li key={e.loraHash}>
              {e.name || "(no name)"} · rank {e.rank} · {e.downloadable ? "weights recorded" : "no weights recorded yet"}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
