// 0.6.2 L4-WP13b (owner report 2026-12-15: "some of the output text is too big"). A reply's
// markdown headings and paragraphs render at the size of the text around them (headings bold,
// never larger), in every place Markdown is used: agent chat, group chat (linkPolicy "group") and run step details.
import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { renderToStaticMarkup } from "react-dom/server";
import { Markdown } from "./Markdown";

/** Every font-size declared in the rendered markup. */
const sizes = (out: string) => [...out.matchAll(/font-size:\s*([^;"]+)/g)].map((m) => m[1].trim());

describe("L4-WP13b: markdown headings at body size", () => {
  for (const policy of ["default", "group"] as const) {
    it(`every_heading_level_is_at_most_1em_${policy}`, () => {
      for (let lvl = 1; lvl <= 6; lvl++) {
        const out = renderToStaticMarkup(<Markdown text={`${"#".repeat(lvl)} Title ${lvl}\n\nbody`} linkPolicy={policy} />);
        expect(out).toContain(`Title ${lvl}`);
        // No absolute pixel size on a heading: it inherits the message's body size.
        const head = out.slice(0, out.indexOf(`Title ${lvl}`));
        const s = sizes(head);
        expect(s.length, `h${lvl} declares its size`).toBeGreaterThan(0);
        for (const f of s) {
          expect(f, `h${lvl}`).toMatch(/^(0?\.\d+|1(\.0+)?)em$/);
        }
        // Still reads as a heading: semibold (a weight the app ships a font file for).
        expect(head).toMatch(/font-weight:\s*600/);
      }
    });
  }

  it("paragraphs_hold_the_message_size_against_the_global_p_rule", () => {
    // foundation.css sizes every <p> at the document body size (--t-md, 16 px). A reply's paragraph
    // sits in a 13.5 px message, so it must declare its own size relative to the message, or the
    // global rule makes the reply text larger than the member's (seen in a sim-mode browser run).
    const foundation = readFileSync(join(__dirname, "../styles/foundation.css"), "utf8");
    const at = foundation.indexOf(".t-body, p {");
    expect(at, "the global p rule this guards against").toBeGreaterThan(-1);
    expect(foundation.slice(at, foundation.indexOf("}", at))).toMatch(/font-size:/);
    const out = renderToStaticMarkup(<Markdown text={"one paragraph\n\nanother paragraph"} />);
    const ps = [...out.matchAll(/<p style="([^"]*)"/g)].map((m) => m[1]);
    expect(ps).toHaveLength(2);
    for (const st of ps) {
      expect(st).toMatch(/font-size:1em/);
      expect(st).toMatch(/font-family:inherit/);
    }
  });

  it("no_size_in_a_reply_is_absolute_and_larger_than_the_body", () => {
    const md = "# A\n## B\n### C\ntext `code` and a | table |\n|---|\n| x |\n\n```ts\nconst a = 1;\n```";
    for (const f of sizes(renderToStaticMarkup(<Markdown text={md} />))) {
      if (f.endsWith("px")) expect(parseFloat(f), f).toBeLessThanOrEqual(13.5);
      else expect(parseFloat(f), f).toBeLessThanOrEqual(1);
    }
  });
});
