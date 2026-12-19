// WP-064 window and scroll (0.6.4, owner test feedback on 0.6.3): the whole screen scrolled to
// reveal a blank page under the app, and the first window was too small. These tripwires pin the
// rules that stop both: the page itself never scrolls (each surface scrolls inside the shell), a
// pop-out window still scrolls its own content, and the main window starts at 1440x960 with a
// minimum size, centred, fitted to smaller screens at start-up by the L3 setup hook.
import { describe, expect, it } from "vitest";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const repo = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
const read = (rel) => fs.readFileSync(path.join(repo, rel), "utf8");

/** The declarations of the first rule whose selector text is exactly `selector` (index search). */
function ruleBody(css, selector) {
  let from = 0;
  for (;;) {
    const at = css.indexOf(selector, from);
    if (at < 0) return null;
    const open = css.indexOf("{", at);
    if (open < 0) return null;
    if (css.slice(at, open).trim() === selector) {
      const close = css.indexOf("}", open);
      return close < 0 ? null : css.slice(open + 1, close);
    }
    from = at + selector.length;
  }
}

/** The declarations of a rule body as a property -> value map. */
function decls(body) {
  const out = {};
  for (const part of body.split(";")) {
    const colon = part.indexOf(":");
    if (colon < 0) continue;
    out[part.slice(0, colon).trim()] = part.slice(colon + 1).trim();
  }
  return out;
}

describe("the page never scrolls past the app", () => {
  it("html and body clip, never overscroll, and paint the surface colour", () => {
    const body = ruleBody(read("src/styles/tokens.css"), "html, body");
    expect(body, "html, body rule in tokens.css").not.toBeNull();
    const d = decls(body);
    expect(d.height).toBe("100%");
    expect(d.overflow).toBe("hidden");
    expect(d["overscroll-behavior"]).toBe("none");
    expect(d.background).toBe("var(--srf-0)");
  });

  it("#root fills its parent (not 100vh), clips and never overscrolls", () => {
    const css = read("src/styles/index.css");
    const d = decls(ruleBody(css, "#root") ?? "");
    expect(d.height).toBe("100%");
    expect(d.overflow).toBe("hidden");
    expect(d["overscroll-behavior"]).toBe("none");
    expect(css.includes("100vh")).toBe(false);
  });

  it("a pop-out root still scrolls its own content and keeps the scroll inside", () => {
    const d = decls(ruleBody(read("src/styles/index.css"), "#root.popout-root") ?? "");
    expect(d.overflow).toBe("auto");
    expect(d["overscroll-behavior"]).toBe("contain");
  });

  it("App.tsx sizes its frames to the root (100%), never to the viewport (100vh)", () => {
    const app = read("src/App.tsx");
    expect(app.includes("100vh")).toBe(false);
    expect(app.split('height: "100%"').length - 1).toBeGreaterThanOrEqual(2);
  });
});

describe("the main window starts large, centred, with a minimum size", () => {
  const conf = JSON.parse(read("src-tauri/tauri.conf.json"));
  const main = conf.app.windows.find((w) => (w.label ?? "main") === "main");

  it("tauri.conf.json main window is 1440x960, min 1024x700, centred", () => {
    expect(main).toBeTruthy();
    expect(main.width).toBe(1440);
    expect(main.height).toBe(960);
    expect(main.minWidth).toBe(1024);
    expect(main.minHeight).toBe(700);
    expect(main.center).toBe(true);
  });

  it("the devnet overlay's window (an overlay array replaces the base one) carries the same size", () => {
    const dev = JSON.parse(read("src-tauri/tauri.devnet.conf.json")).app.windows[0];
    for (const k of ["width", "height", "minWidth", "minHeight", "center"]) expect(dev[k], k).toBe(main[k]);
  });

  it("the L3 setup hook fits the main window to the screen it opens on", () => {
    const hooks = read("src-tauri/src/lanes/l3/hooks.rs");
    const mod = read("src-tauri/src/lanes/l3/mod.rs");
    const fit = read("src-tauri/src/lanes/l3/window_fit.rs");
    expect(mod).toContain("pub(crate) mod window_fit;");
    expect(mod).toContain("mod window_fit_tests;");
    expect(hooks).toContain("super::window_fit::fit_main_window(");
    expect(fit).toContain("current_monitor()");
    expect(fit).toContain("work_area()");
    expect(fit).toContain(".center()");
    // The fit keeps the config's size as its wish, so the two cannot drift apart silently.
    expect(fit).toContain(`pub(crate) const WANT: (f64, f64) = (${main.width}.0, ${main.height}.0);`);
    expect(fit).toContain(`pub(crate) const MIN: (f64, f64) = (${main.minWidth}.0, ${main.minHeight}.0);`);
    expect(fit.includes(".unwrap()")).toBe(false);
  });
});
