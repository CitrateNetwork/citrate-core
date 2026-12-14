// 0.6.2 AR-L0-WP26: the app-level token layer over the kit (design review 2026-12-14).
//
// The kit (foundation.css) stays token for token (kitTokens.test.ts). This layer adds what a
// desktop app needs and the kit does not carry: a focus indicator that is visible on every
// surface, native controls that follow the register, elevation that works on the dark register,
// and named type roles that only use sizes and weights the app ships font files for.
//
// Contracts:
//  1. The focus colour meets 3:1 (WCAG 1.4.11) on every surface of its register, and on the
//     sidebar. The ring names that colour (no translucent halo).
//  2. One zero-specificity rule gives every focusable element the ring on keyboard focus.
//  3. Each register declares its colour scheme and a control accent that meets 3:1.
//  4. Elevation tokens exist in both registers; the dark ones carry no light kit hairline.
//  5. The hover fill keeps text at AA on every surface.
//  6. Type roles: no size under 11 px, no weight without a shipped font file.
//  7. Cards take the resting elevation; the root asks for antialiased text as the kit intends.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { AA, contrast, cssBlock, over, parseColor, type RGBA } from "../a11y/contrastMath";

const read = (f: string) => readFileSync(join(__dirname, f), "utf8");
const TOKENS = read("tokens.css");
const FL = read("fl.css");
const INDEX = read("index.css");
const foundationRoot = cssBlock(read("foundation.css"), ":root {");
const bare = TOKENS.replace(/\/\*[\s\S]*?\*\//g, "");

const NON_TEXT = 3;
const REGISTERS = {
  charter: ':root,\n[data-register="charter"]',
  instrument: '[data-register="instrument"] {',
} as const;
type Register = keyof typeof REGISTERS;
const NAMES = Object.keys(REGISTERS) as Register[];

/** The raw text of a register block (custom properties and plain declarations). */
function blockText(register: Register): string {
  const i = TOKENS.indexOf(REGISTERS[register]);
  if (i < 0) throw new Error(`no ${register} block`);
  return TOKENS.slice(TOKENS.indexOf("{", i) + 1, TOKENS.indexOf("}", i)).replace(/\/\*[\s\S]*?\*\//g, "");
}

function resolver(register: Register) {
  const reg = cssBlock(TOKENS, REGISTERS[register]);
  const raw = (k: string): string => {
    let v = reg[k] ?? foundationRoot[k];
    if (!v) throw new Error(`token ${k} is not defined for ${register}`);
    for (let i = 0; i < 6; i++) {
      const m = v.match(/^var\((--[\w-]+)\)$/);
      if (!m) break;
      const next = reg[m[1]] ?? foundationRoot[m[1]];
      if (!next) throw new Error(`token ${m[1]} (from ${k}) is not defined for ${register}`);
      v = next;
    }
    return v;
  };
  const color = (k: string, on = "--srf-0"): RGBA => {
    const c = parseColor(raw(k));
    return c[3] < 1 ? over(c, parseColor(raw(on))) : c;
  };
  return { reg, raw, color };
}

/** The declarations of the first rule whose selector is exactly `sel`. */
function rule(css: string, sel: string): Record<string, string> {
  const re = new RegExp(`(^|\\n)${sel.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\s*\\{([^}]*)\\}`);
  const m = css.replace(/\/\*[\s\S]*?\*\//g, "").match(re);
  if (!m) throw new Error(`no rule ${sel}`);
  const out: Record<string, string> = {};
  for (const d of m[2].matchAll(/([\w-]+)\s*:\s*([^;]+);/g)) out[d[1]] = d[2].trim();
  return out;
}

const SURFACES = ["--srf-0", "--srf-1", "--srf-2"];

describe("WP26 · focus indicator", () => {
  for (const name of NAMES) {
    const r = resolver(name);
    for (const srf of SURFACES) {
      it(`${name}: --focus-color meets ${NON_TEXT}:1 on ${srf}`, () => {
        expect(contrast(r.color("--focus-color"), r.color(srf))).toBeGreaterThanOrEqual(NON_TEXT);
      });
    }
    it(`${name}: the ring is a surface gap plus a solid ring of the focus colour`, () => {
      const ring = r.reg["--focus-ring"];
      expect(ring).toBe("0 0 0 2px var(--srf-0), 0 0 0 4px var(--focus-color)");
    });
  }

  it("the sidebar (always the deep evergreen) takes the lime, which meets 3:1 on it", () => {
    const side = rule(TOKENS, "#app-sidebar");
    expect(side["--focus-color"]).toBe("var(--citrate-green)");
    const lime = parseColor(foundationRoot["--citrate-green"]);
    const evergreen = parseColor(foundationRoot["--deep-evergreen"]);
    expect(contrast(lime, evergreen)).toBeGreaterThanOrEqual(NON_TEXT);
  });

  it("one zero-specificity rule rings every focusable element on keyboard focus", () => {
    // Plain index searches, not one pattern: the selector list nests parentheses
    // ([tabindex]:not(...)), and a pattern that matches nested groups can backtrack badly.
    const start = bare.indexOf(":where(");
    const end = bare.indexOf("):focus-visible", start);
    expect(start, "a :where( selector list").toBeGreaterThanOrEqual(0);
    expect(end, "the list ends in ):focus-visible").toBeGreaterThan(start);
    const selectors = bare.slice(start + ":where(".length, end).split(",").map((s) => s.trim());
    const open = bare.indexOf("{", end);
    const body = bare.slice(open + 1, bare.indexOf("}", open));
    expect(bare.slice(end + "):focus-visible".length, open).trim(), "nothing between the selector and its block").toBe("");
    for (const sel of ["a", "button", "summary", "select", '[role="button"]', '[role="tab"]', '[tabindex]:not([tabindex="-1"])']) {
      expect(selectors, sel).toContain(sel);
    }
    expect(body).toMatch(/outline: 2px solid var\(--focus-color\);/);
    expect(body).toMatch(/outline-offset: 2px;/);
  });

  it("buttons and inputs keep the token ring", () => {
    expect(rule(TOKENS, ".btn:focus-visible")["box-shadow"]).toBe("var(--focus-ring)");
    expect(rule(TOKENS, ".input:focus")["box-shadow"]).toBe("var(--focus-ring)");
  });
});

describe("WP26 · native controls follow the register", () => {
  it("each register declares its colour scheme", () => {
    expect(blockText("charter")).toMatch(/(^|[;\s])color-scheme:\s*light;/);
    expect(blockText("instrument")).toMatch(/(^|[;\s])color-scheme:\s*dark;/);
  });

  for (const name of NAMES) {
    const r = resolver(name);
    for (const srf of SURFACES) {
      it(`${name}: --control-accent meets ${NON_TEXT}:1 on ${srf}`, () => {
        expect(r.reg["--control-accent"]).toMatch(/^var\(--/);
        expect(contrast(r.color("--control-accent"), r.color(srf))).toBeGreaterThanOrEqual(NON_TEXT);
      });
    }
  }

  it("checkboxes, radios, ranges and progress bars take the control accent", () => {
    const m = bare.match(/([^{}]*)\{\s*accent-color:\s*var\(--control-accent\);\s*\}/);
    expect(m, "an accent-color rule").toBeTruthy();
    for (const sel of ['input[type="checkbox"]', 'input[type="radio"]', 'input[type="range"]', "progress"]) {
      expect(m![1], sel).toContain(sel);
    }
  });
});

describe("WP26 · elevation in both registers", () => {
  for (const name of NAMES) {
    const r = resolver(name);
    it(`${name}: declares --elev-1, --elev-2 and --elev-3`, () => {
      for (const k of ["--elev-1", "--elev-2", "--elev-3"]) expect(r.reg[k], k).toBeTruthy();
    });
  }

  it("the dark register's elevation carries no light kit hairline", () => {
    const r = resolver("instrument");
    for (const k of ["--elev-1", "--elev-2", "--elev-3"]) {
      expect(r.reg[k], k).not.toMatch(/--stone-|--shadow-|#d9dad4/i);
    }
  });

  it("cards rest on --elev-1", () => {
    expect(rule(TOKENS, ".surface")["box-shadow"]).toBe("var(--elev-1)");
    expect(rule(FL, ".fl-card")["box-shadow"]).toBe("var(--elev-1)");
    expect(rule(FL, ".fl-card-2")["box-shadow"]).toBe("var(--elev-1)");
  });
});

describe("WP26 · hover states", () => {
  for (const name of NAMES) {
    const r = resolver(name);
    for (const srf of SURFACES) {
      it(`${name}: text stays at AA on the hover fill over ${srf}`, () => {
        const fill = over(parseColor(r.raw("--hover-fill")), r.color(srf));
        expect(contrast(r.color("--tx-1"), fill)).toBeGreaterThanOrEqual(AA);
      });
    }
  }

  it("a bare .btn answers a hover without outranking the variants' own hover rules", () => {
    const m = bare.match(/\n\.btn:hover:where\(:not\(\[disabled\]\)\)\s*\{([^}]*)\}/);
    expect(m, "a .btn:hover rule that skips disabled buttons at zero extra specificity").toBeTruthy();
    // A background image, not the shorthand: the wash lies over the button's own fill, so a
    // floating pill that sets an opaque fill by class (.chat-jump-latest) stays opaque on hover.
    expect(m![1]).toMatch(/background-image:\s*linear-gradient\(var\(--hover-fill\), var\(--hover-fill\)\)/);
    expect(m![1]).not.toMatch(/background:/);
    // It must come before the variants, which share its specificity and so win by order.
    expect(bare.indexOf(m![0])).toBeLessThan(bare.indexOf("\n.btn-primary {"));
    // The secondary variant's hover names its own fill, so the bare rule cannot repaint it.
    expect(rule(TOKENS, ".btn-secondary:hover").background).toBe("var(--tx-1)");
  });

  it("an input shows a hover border", () => {
    expect(bare).toMatch(/\.input:hover:where\(:not\(:focus\)\):where\(:not\(\[disabled\]\)\)\s*\{\s*border-color:\s*var\(--tx-3\);\s*\}/);
  });
});

describe("WP26 · type roles", () => {
  const i = TOKENS.indexOf("--fs-micro");
  const start = TOKENS.lastIndexOf(":root {", i);
  const roles: Record<string, string> = {};
  if (i >= 0 && start >= 0) {
    for (const m of TOKENS.slice(start, TOKENS.indexOf("}", start)).matchAll(/(--[\w-]+):\s*([^;]+);/g)) roles[m[1]] = m[2].trim();
  }
  const shipped = new Set([...INDEX.matchAll(/@fontsource\/geist-sans\/(\d+)\.css/g)].map((m) => Number(m[1])));

  it("names eight sizes, none under 11 px", () => {
    const sizes = Object.entries(roles).filter(([k]) => k.startsWith("--fs-"));
    expect(sizes.map(([k]) => k)).toEqual(["--fs-micro", "--fs-caption", "--fs-body", "--fs-body-lg", "--fs-title", "--fs-h3", "--fs-h2", "--fs-h1"]);
    const px = sizes.map(([, v]) => Number(v.replace("px", "")));
    for (const n of px) expect(n).toBeGreaterThanOrEqual(11);
    expect([...px].sort((a, b) => a - b)).toEqual(px);
  });

  it("names only weights the app ships a font file for", () => {
    const weights = Object.entries(roles).filter(([k]) => k.startsWith("--fw-"));
    expect(weights.length).toBe(3);
    expect(shipped.size).toBeGreaterThan(0);
    for (const [k, v] of weights) expect(shipped.has(Number(v)), `${k}: ${v}`).toBe(true);
  });

  it("the shared button and input classes read their size and weight from the roles", () => {
    expect(rule(TOKENS, ".btn")["font-size"]).toBe("var(--fs-body)");
    expect(rule(TOKENS, ".btn")["font-weight"]).toBe("var(--fw-medium)");
    expect(rule(TOKENS, ".btn-sm")["font-size"]).toBe("var(--fs-caption)");
    expect(rule(TOKENS, ".btn-lg")["font-size"]).toBe("var(--fs-body-lg)");
    expect(rule(TOKENS, ".input")["font-size"]).toBe("var(--fs-body-lg)");
    // No visual change: the roles hold the values these classes had.
    expect(roles["--fs-body"]).toBe("13px");
    expect(roles["--fs-caption"]).toBe("12px");
    expect(roles["--fs-body-lg"]).toBe("14px");
    expect(roles["--fw-medium"]).toBe("500");
  });
});

describe("WP26 · rendering", () => {
  it("the root asks for antialiased text, as the kit's page class does", () => {
    const html = rule(TOKENS, "html");
    expect(html["-webkit-font-smoothing"]).toBe("antialiased");
    expect(html["-moz-osx-font-smoothing"]).toBe("grayscale");
  });

  it("the selection colours come from tokens", () => {
    const sel = rule(TOKENS, "::selection");
    expect(sel.background).toBe("var(--citrate-yellow)");
    expect(sel.color).toBe("var(--on-highlight)");
  });
});
