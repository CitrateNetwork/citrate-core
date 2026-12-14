// 0.6.0 L3-WP12 (lanes/L3 WP12 RED test): no copy a member can read claims an OS notification
// unless the Tauri notification plugin is registered. The deleted Comms surface said "New mentions
// fire an OS notification" while nothing posted one (AR E13.1, D10). L3-WP13 registers the plugin;
// until a Rust source calls `tauri_plugin_notification::init`, no webview string may promise one.
//
// Data source (Rule 7): the repository's own sources, read from disk; comments are stripped so
// only code and copy are judged.
import { describe, it, expect } from "vitest";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";

function sources(dir: string, ext: RegExp): string[] {
  const out: string[] = [];
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) out.push(...sources(p, ext));
    else if (ext.test(name) && !/\.test\.(ts|tsx)$/.test(name) && !/_tests?\.rs$/.test(name)) out.push(p);
  }
  return out;
}

/** The source without its comments (line comments not inside a string or a URL, and blocks). */
export function stripComments(src: string): string {
  return src.replace(/\/\*[\s\S]*?\*\//g, " ").replace(/(^|[^:"'`\\])\/\/[^\n]*/g, "$1");
}

/** Copy that promises the operating system will notify the member. */
const OS_CLAIM = /\b(?:fires?|sends?|posts?|shows?|gets?|you'?ll get|you will get)\b[^.\n]{0,24}\b(?:an? )?(?:OS|desktop|system) notifications?\b|\b(?:OS|desktop|system) notifications? (?:fire|are sent|will (?:fire|appear|be sent))\b/i;

const registersPlugin = () => sources("src-tauri/src", /\.rs$/).some((p) => /tauri_plugin_notification::init\s*\(/.test(stripComments(readFileSync(p, "utf8"))));

describe("L3-WP12: no false OS notification claim", () => {
  it("the claim matcher catches the deleted Comms copy and ignores comments", () => {
    expect(OS_CLAIM.test("New mentions fire an OS notification.")).toBe(true);
    expect(OS_CLAIM.test("You'll get a desktop notification when Hermes needs you.")).toBe(true);
    expect(stripComments("const a = 1; // fires an OS notification")).not.toMatch(OS_CLAIM);
    expect(stripComments('const u = "https://x.test/a"; // c')).toContain("https://x.test/a");
  });

  it("no_source_claims_os_notification_unless_plugin_registered", () => {
    if (registersPlugin()) return; // L3-WP13 registered the plugin: the claim can be true.
    const claims = sources("src", /\.(ts|tsx)$/).filter((p) => OS_CLAIM.test(stripComments(readFileSync(p, "utf8"))));
    expect(claims).toEqual([]);
  });
});
