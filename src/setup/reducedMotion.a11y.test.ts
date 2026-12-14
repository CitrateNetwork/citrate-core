// L3-WP17 (part b, G-UX gux-a11y): every animation on the L3 surfaces stops under
// prefers-reduced-motion. The app's one kill switch is the universal rule in src/styles/tokens.css
// (animation and transition durations to .01ms !important, one iteration); an inline style cannot
// beat an !important stylesheet rule, so an L3 animation is covered when it names a keyframe the
// app's stylesheets define (no ad hoc motion), and any script-driven motion (element.animate,
// requestAnimationFrame) checks the media query itself.
//
// Data source (Rule 7): the source files L3 owns (.agentile/v60-ownership.map) and the stylesheets.
import { describe, expect, it } from "vitest";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";

const ROOT = join(__dirname, "..", "..");
const read = (p: string) => readFileSync(join(ROOT, p), "utf8");

function walk(dir: string): string[] {
  const out: string[] = [];
  for (const name of readdirSync(join(ROOT, dir))) {
    const rel = `${dir}/${name}`;
    if (statSync(join(ROOT, rel)).isDirectory()) out.push(...walk(rel));
    else if (/\.tsx?$/.test(name) && !/\.test\.tsx?$/.test(name)) out.push(rel);
  }
  return out;
}

// The L3 surfaces (lanes/L3 section 2.1 and the ownership map's l3 rows for UI code).
const L3_FILES = [
  "src/App.tsx",
  "src/shell/Chrome.tsx",
  "src/shell/Sidebar.tsx",
  "src/shell/AuthGate.tsx",
  "src/shell/ShellHeader.tsx",
  "src/shell/AccountMenu.tsx",
  "src/surfaces/Settings.tsx",
  // Train, People and Comms were orphan surfaces, deleted by L0-WP08c (core #1286).
  "src/surfaces/hermes/HermesControls.tsx",
  ...walk("src/setup"),
  ...walk("src/notify"),
  ...walk("src/onboarding"),
  ...walk("src/shell/session"),
];

const STYLESHEETS = ["src/styles/tokens.css", "src/styles/foundation.css", "src/styles/index.css", "src/styles/fl.css", "src/components/chatBubbles.css", "src/surfaces/groups/groups.css"];

describe("L3-WP17b: reduced motion on the L3 surfaces", () => {
  it("the_universal_reduced_motion_rule_kills_animations_and_transitions", () => {
    const css = read("src/styles/tokens.css");
    const block = css.match(/@media \(prefers-reduced-motion: reduce\) \{([\s\S]*?)\n\}/)?.[1] ?? "";
    const universal = block.match(/\*, \*::before, \*::after \{([^}]*)\}/)?.[1] ?? "";
    expect(universal).toMatch(/animation-duration: \.01ms !important/);
    expect(universal).toMatch(/animation-iteration-count: 1 !important/);
    expect(universal).toMatch(/transition-duration: \.01ms !important/);
    expect(universal).toMatch(/scroll-behavior: auto !important/);
  });

  it("every_l3_animation_names_a_defined_keyframe", () => {
    const defined = new Set(STYLESHEETS.flatMap((p) => [...read(p).matchAll(/@keyframes ([A-Za-z][\w-]*)/g)].map((m) => m[1])));
    expect(defined.size).toBeGreaterThan(0);
    const used: Array<[string, string]> = [];
    for (const f of L3_FILES) {
      const src = read(f);
      // Inline animation values ("ccPulse 2.4s ...") and className-driven ones name a cc* keyframe.
      for (const m of src.matchAll(/animation(?:Name)?:\s*["'`]([A-Za-z][\w-]*)/g)) if (m[1] !== "none") used.push([f, m[1]]);
      for (const m of src.matchAll(/["'`](cc[A-Z]\w*) \d/g)) used.push([f, m[1]]);
    }
    for (const [f, name] of used) expect(defined.has(name), `${f} animates with "${name}", which no stylesheet defines`).toBe(true);
  });

  it("script_driven_motion_checks_the_media_query", () => {
    for (const f of L3_FILES) {
      const src = read(f);
      if (/\.animate\(|requestAnimationFrame\(/.test(src)) {
        expect(src, `${f} moves things from script`).toMatch(/prefers-reduced-motion/);
      }
    }
  });

  it("the_file_list_is_real", () => {
    // A renamed or deleted surface must update this list rather than silently drop out of it.
    for (const f of L3_FILES) expect(statSync(join(ROOT, f)).isFile(), f).toBe(true);
    expect(L3_FILES.length).toBeGreaterThan(20);
  });
});
