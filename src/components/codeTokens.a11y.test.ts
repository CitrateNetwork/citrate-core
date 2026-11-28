// 0.6.0 L4-WP12: code token colours meet WCAG 2.2 AA (SC 1.4.3, 4.5:1 for 12.5 px text) on the code
// block surface (--srf-2) in both registers, and the copy button text on its own surface. Reads the
// real token values from tokens.css and the colours CodeBlock actually uses (same method as
// src/a11y/contrast.a11y.test.ts).
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { AA, contrast, cssBlock, over, parseColor, type RGBA } from "../a11y/contrastMath";
import { TOKEN_STYLE } from "./CodeBlock";

const tokensCss = readFileSync(join(__dirname, "../styles/tokens.css"), "utf8");

/** The custom property a token colour names, e.g. "var(--info)" gives "--info". */
const varName = (c: unknown) => String(c).match(/^var\((--[\w-]+)\)$/)?.[1] ?? null;

const USED = Object.entries(TOKEN_STYLE)
  .filter(([, s]) => s !== null)
  .map(([kind, s]) => [kind, varName(s?.color)] as const);

for (const [register, selector, page] of [
  ["charter (light)", ':root,\n[data-register="charter"]', "#ffffff"],
  ["instrument (dark)", '[data-register="instrument"] {', null],
] as const) {
  describe(`L4-WP12 code token contrast, ${register} register`, () => {
    const t = cssBlock(tokensCss, selector);
    const base = parseColor(page ?? t["--srf-0"]);
    const surface = (k: string): RGBA => {
      const c = parseColor(t[k]);
      return c[3] < 1 ? over(c, over(parseColor(t["--srf-1"]), base)) : c;
    };

    it("token_colours_are_register_tokens", () => {
      expect(USED.length).toBe(4);
      for (const [kind, v] of USED) {
        expect(v, kind).toBeTruthy();
        expect(t[v as string], `${kind} ${v}`).toBeTruthy();
      }
    });

    for (const [kind, v] of USED) {
      it(`token_${kind}_meets_aa_on_srf_2`, () => {
        const b = surface("--srf-2");
        const ratio = contrast(over(parseColor(t[v as string]), b), b);
        expect(ratio, `${kind} ${v} ${t[v as string]} on --srf-2 ${t["--srf-2"]}`).toBeGreaterThanOrEqual(AA);
      });
    }

    it("copy_button_text_meets_aa", () => {
      const b = surface("--srf-1");
      expect(contrast(over(parseColor(t["--tx-2"]), b), b)).toBeGreaterThanOrEqual(AA);
    });
  });
}
