// L5-WP17: the on-chain adapter library line. `load` stands in for bridge.media.loraLibrary() as a
// test fixture; core's states are covered by src-tauri/src/lanes/l5/lora_factory_tests.rs.
import { describe, expect, it } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import type { LoraLibraryView } from "../bridge/lanes/l5";
import { OnChainAdapters, libraryLine } from "./loraLibrary";

const empty: LoraLibraryView = { state: "empty", factory: "0x62e9", totalAdapters: 0, entries: [], note: "No adapters are published on chain yet." };

async function mount(load: () => Promise<LoraLibraryView>) {
  const el = document.createElement("div");
  const root = createRoot(el);
  await act(async () => {
    root.render(<OnChainAdapters load={load} />);
  });
  return el;
}

describe("on-chain adapter library (L5-WP17)", () => {
  it("an empty factory reads core's empty state", async () => {
    const el = await mount(async () => empty);
    const box = el.querySelector('[data-testid="lora-library"]')!;
    expect(box.getAttribute("data-state")).toBe("empty");
    expect(box.textContent).toBe("No adapters are published on chain yet.");
  });

  it("no address and an unreadable chain keep core's reason, never an empty list", async () => {
    const none = { ...empty, state: "no_address" as const, factory: null, totalAdapters: null, note: "LoRAFactory is not in this build's address book, so on-chain adapters cannot be listed." };
    expect(libraryLine(none)).toContain("address book");
    const el = await mount(async () => {
      throw new Error("connection refused");
    });
    const box = el.querySelector('[data-testid="lora-library"]')!;
    expect(box.getAttribute("data-state")).toBe("error");
    expect(box.textContent).toContain("connection refused");
    expect(box.textContent).not.toContain("No adapters");
  });

  it("listed adapters show name, rank and whether weights are recorded, as plain text", async () => {
    const listed: LoraLibraryView = {
      state: "listed",
      factory: "0x62e9",
      totalAdapters: 2,
      note: "2 of 2 published adapters are for a base model in the registry.",
      entries: [
        { loraHash: "0x1", baseModelHash: "0xb", creator: "0xc", name: "<img src=x onerror=alert(1)>", ipfsCid: "bafy", rank: 8, isPublic: true, downloadable: true },
        { loraHash: "0x2", baseModelHash: "0xb", creator: "0xc", name: "untrained", ipfsCid: "", rank: 4, isPublic: true, downloadable: false },
      ],
    };
    const el = await mount(async () => listed);
    expect(el.querySelector("img")).toBeNull();
    expect(el.textContent).toContain("1 of them have weights recorded.");
    expect(el.textContent).toContain("untrained · rank 4 · no weights recorded yet");
  });
});
