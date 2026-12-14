// L3-WP01a, owner answer L3-Q5: packaged builds have no "Explore free" on the welcome screen. In a
// packaged build it only led to the sign-in gate (App.tsx needsAuth), so the button is removed
// there; the browser preview keeps it for UI testing.
import { describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";

vi.mock("../bridge/mode", () => ({ BRIDGE_MODE: "tauri" as const, assertSimAllowed: () => {} }));
vi.mock("wagmi", () => ({
  useBlockNumber: () => ({ data: undefined, isPending: true, error: null }),
  useReadContract: () => ({ data: undefined }),
  useBlock: () => ({ data: undefined }),
}));

import { Onboarding } from "./Onboarding";
import { freshState } from "../shell/state";
import type { Store } from "../shell/store";

describe("L3-WP01a welcome screen in a packaged build", () => {
  it("explore_free_absent_in_packaged_builds", () => {
    const store = { onJoin: () => {}, onExplore: () => {} } as unknown as Store;
    const html = renderToStaticMarkup(<Onboarding store={store} s={{ ...freshState("p1"), stage: "s0" }} />);
    expect(html).toContain("Join the network");
    expect(html).not.toContain("Explore free");
  });
});
