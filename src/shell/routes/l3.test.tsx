import { describe, it, expect, vi, afterEach } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";

afterEach(() => {
  vi.restoreAllMocks();
  vi.resetModules();
});
describe("My home", () => {
  it.each([true, false])("matches the build gate throughout the hash router and navigation (%s)", async enabled => {
    const flags = await import("../flags");
    const current = flags.flag;
    vi.spyOn(flags, "flag").mockImplementation(id => id === "ORCHARD_UI" ? enabled : current(id));
    await import("./l3");
    const { surfaceForRoute } = await import("./registry");
    const { ROUTES, Sidebar } = await import("../Sidebar");
    const { freshState } = await import("../state");
    const { store } = await import("../store");
    const { locate } = await import("../places");
    const route = "settings/home";
    expect(ROUTES.includes(route)).toBe(enabled);
    expect(surfaceForRoute(route)?.lane).toBe(enabled ? "L3" : undefined);
    const doc = document.createElement("div");
    doc.innerHTML = renderToStaticMarkup(<Sidebar store={store} s={{ ...freshState("p1"), route, sidebarCollapsed: true }} />);
    expect(Boolean(doc.querySelector('a[aria-label="My home"][aria-current="page"]'))).toBe(enabled);
    expect(doc.querySelectorAll('[aria-current="page"]')).toHaveLength(1);
    if (enabled) expect(locate(route)).toMatchObject({ place: "settings", tab: null, route });
  });
});
