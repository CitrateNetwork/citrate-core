// L6-WP16b: the LinkedIn row in Connections › Social identity. LinkedIn links through the identity
// relay (src-tauri/src/lanes/l6/social_assertion.rs), which is behind the connections v2 flag
// (release/flags.json CONNECTIONS_V2). With the flag off the row says so and its Link button is
// disabled, so a click never ends in a "not configured" error; with it on the row links like X and
// Discord. X and Discord are unchanged either way.
import { describe, it, expect, vi, beforeEach } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";

const flags = vi.hoisted(() => ({ on: false }));
vi.mock("../shell/flags", () => ({ flag: (id: string) => id === "CONNECTIONS_V2" && flags.on }));

import { Connections } from "./Connections";
import { freshState } from "../shell/state";
import type { Store } from "../shell/store";

const noopStore = {} as unknown as Store;
const render = () => renderToStaticMarkup(<Connections store={noopStore} s={freshState("p1")} />);

/** The markup of one social row, from its glyph to the next row. */
function row(html: string, name: string): string {
  const at = html.indexOf(`>${name}<`);
  expect(at, `${name} row`).toBeGreaterThan(-1);
  const next = html.indexOf("border-bottom", at);
  return html.slice(at, next === -1 ? undefined : next);
}

const linkButton = (r: string) => r.match(/<button[^>]*>Link<\/button>/)?.[0] ?? "";

describe("Connections: the LinkedIn row", () => {
  beforeEach(() => {
    flags.on = false;
  });

  it("is disabled with its reason while the relay flag is off", () => {
    const r = row(render(), "LinkedIn");
    expect(linkButton(r)).toContain("disabled");
    expect(r).toContain("not available in this build");
  });

  it("links like X and Discord once the flag is on", () => {
    flags.on = true;
    const r = row(render(), "LinkedIn");
    expect(linkButton(r)).not.toContain("disabled");
    expect(r).not.toContain("not available in this build");
  });

  it("leaves X and Discord linkable either way", () => {
    for (const on of [false, true]) {
      flags.on = on;
      const html = render();
      for (const name of ["X", "Discord"]) {
        const b = linkButton(row(html, name));
        expect(b, name).not.toBe("");
        expect(b, name).not.toContain("disabled");
      }
    }
  });
});
