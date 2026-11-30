// L0-WP08 review round 2: placeView.render.test.tsx (L3's since L0-WP01m #1012, edited only by L3) runs
// here with a lane file that registers the tabs that broke its strip helpers:
//   - a Node tab whose label has characters the markup escapes ("&", "'", "<");
//   - a tab on Marketplace, the place with the fewest built-in tabs (two since L3-WP09; the
//     one-tab Wallet place became the Node tab Node > Wallet), placed after them.
// l6.tsx is replaced the way bootstrap.test.tsx replaces it, so registration runs through the real
// index.ts, registry, places and PlaceView chain. Every test in the render suite must pass as is.
import { describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { WagmiProvider } from "wagmi";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { wagmiConfig } from "../../wagmi";
import { PlaceView } from "../PlaceView";
import { store } from "../store";
import { freshState } from "../state";
import { registeredRoutesOf } from "./registry";
import "../placeView.render.test";

vi.mock("./l6", async () => {
  const { registerSurfaces } = await import("./registry");
  const { createElement: h } = await import("react");
  registerSurfaces([
    { route: "node/wp08-escaped", lane: "L6", tab: { place: "node", label: `Logs & "traces" <'raw'>`, order: 35 }, render: () => h("div", { "data-lane-surface": "node/wp08-escaped" }) },
    { route: "marketplace/wp08-extra", lane: "L6", tab: { place: "marketplace", label: "WP08 extra", order: 25 }, render: () => h("div", { "data-lane-surface": "marketplace/wp08-extra" }) },
  ]);
  return {};
});

const strip = (route: string) => {
  const s = { ...freshState("p1"), stage: "done" as const, route };
  const m = renderToStaticMarkup(
    <WagmiProvider config={wagmiConfig}>
      <QueryClientProvider client={new QueryClient()}>
        <PlaceView store={store} s={s} />
      </QueryClientProvider>
    </WagmiProvider>,
  ).match(/<div[^>]*data-testid="place-tabs"[^>]*>(.*?)<\/div>/);
  return m?.[1] ?? "";
};

describe("L0-WP08 render suite with lane tabs", () => {
  it("the lane tabs are registered and shown, so the render suite above runs against them", () => {
    // Only the replaced l6.tsx's routes are pinned here; other lanes pin their own (L0-WP08b).
    expect(registeredRoutesOf("L6")).toEqual(["node/wp08-escaped", "marketplace/wp08-extra"]);
    expect(strip("node")).toContain("Logs &amp; &quot;traces&quot; &lt;&#x27;raw&#x27;&gt;");
    expect(strip("marketplace")).toContain("WP08 extra");
  });
});
