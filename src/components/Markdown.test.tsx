// HUP-S0.4 — golden tests for the agent's markdown (owner report 2026-09-29: "the text is bad in the
// agent"). Cases are the shapes the model actually emits: snake_case tool names, file names with
// underscores, bold, tables, nested lists, numbered lists split by blank lines, and fences with
// language tags like c++ / shell-session.
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { act } from "react";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createRoot, type Root } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { Markdown } from "./Markdown";

const html = (md: string) => renderToStaticMarkup(<Markdown text={md} />);

(globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe("HUP-S0.4 Markdown", () => {
  it("never italicizes inside snake_case identifiers or file names", () => {
    const out = html("Use node_status and staking_status, then load gemma-4-E4B-it-Q4_0.gguf.");
    expect(out).not.toContain("<em>");
    expect(out).toContain("node_status");
    expect(out).toContain("staking_status");
    expect(out).toContain("Q4_0.gguf");
  });

  it("still italicizes real emphasis", () => {
    expect(html("this is _really_ it")).toContain("<em>really</em>");
    expect(html("this is *really* it")).toContain("<em>really</em>");
  });

  it("renders bold, including bold italic, with no stray asterisks", () => {
    expect(html("**Staking** locks SALT")).toContain("<strong>Staking</strong>");
    const bi = html("***important***");
    expect(bi).toContain("<strong>");
    expect(bi).toContain("<em>");
    expect(bi).not.toContain("*");
  });

  it("does not treat 2 * 3 * 4 arithmetic as emphasis", () => {
    expect(html("2 * 3 * 4 = 24")).not.toContain("<em>");
  });

  it("renders GFM tables", () => {
    const out = html("| Tool | Kind |\n|---|:---:|\n| node_status | read |\n| group_invite | write |");
    expect(out).toContain("<table");
    expect(out).toContain("<th");
    expect(out.match(/<tr/g)?.length).toBe(3);
    expect(out).toContain("node_status");
    expect(out).not.toContain("|---|");
  });

  it("nests indented list items", () => {
    const out = html("- Wallet\n  - Send\n  - Stake\n- Node");
    expect(out.match(/<ul/g)?.length).toBe(2);
    expect(out).toMatch(/<li[^>]*>Wallet<ul/);
  });

  it("keeps one ordered list across blank lines and honours the start number", () => {
    const one = html("1. First\n\n2. Second\n\n3. Third");
    expect(one.match(/<ol/g)?.length).toBe(1);
    expect(one.match(/<li/g)?.length).toBe(3);
    expect(html("4. Fourth\n5. Fifth")).toContain('start="4"');
  });

  it("recognizes fences with any language tag, tildes, and indentation", () => {
    for (const md of ["```c++\nint x;\n```", "```shell-session\n$ ls\n```", "~~~\nplain\n~~~", "  ```js\nlet a\n  ```"]) {
      const out = html(md);
      expect(out, md).toContain("<pre");
      expect(out, md).not.toContain("```");
      expect(out, md).not.toContain("~~~");
    }
  });

  it("an unclosed fence (mid-stream) renders as code, not literal backticks", () => {
    const out = html("Here:\n```solidity\ncontract A {");
    expect(out).toContain("<pre");
    expect(out).toContain("contract A {");
  });

  it("renders strikethrough", () => {
    expect(html("~~old~~ new")).toContain("<del>old</del>");
  });

  it("never emits raw HTML from model text", () => {
    const out = html("<img src=x onerror=alert(1)> and [x](javascript:alert(1))");
    expect(out).not.toContain("<img");
    expect(out).not.toContain('href="javascript');
  });
});

describe("HUP-S0.4 Markdown termination (the ```c++ OOM class)", () => {
  it("always terminates on random markdown-heavy input", () => {
    const alphabet = ["`", "```", "~~~", "c++", "*", "**", "_", "#", "- ", "1. ", "|", "---", ">", "  ", "\n", "\n\n", "a", "x_y", " "];
    let seed = 1;
    const rnd = () => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff;
    for (let n = 0; n < 400; n++) {
      let s = "";
      const len = 1 + Math.floor(rnd() * 40);
      for (let j = 0; j < len; j++) s += alphabet[Math.floor(rnd() * alphabet.length)];
      const t0 = Date.now();
      html(s);
      expect(Date.now() - t0, JSON.stringify(s)).toBeLessThan(200);
    }
  });
});

// 0.6.0 L4-WP12 (AR-E5.6, E6.3): bare URLs become links, fenced code gets a copy button and
// token colours. Markdown stays CSP-safe: React elements only, safe schemes only.
describe("L4-WP12 Markdown: bare URLs", () => {
  const dom = (md: string) => {
    const box = document.createElement("div");
    box.innerHTML = html(md);
    return box;
  };

  it("bare_https_url_becomes_link", () => {
    const box = dom("see https://citrate.ai/docs for more, or http://localhost:8545/rpc");
    const links = Array.from(box.querySelectorAll("a"));
    expect(links.map((a) => a.getAttribute("href"))).toEqual(["https://citrate.ai/docs", "http://localhost:8545/rpc"]);
    for (const a of links) {
      expect(a.getAttribute("target")).toBe("_blank");
      expect(a.getAttribute("rel")).toBe("noreferrer");
      expect(a.textContent).toBe(a.getAttribute("href"));
    }
    // The surrounding text is kept exactly.
    expect(box.textContent).toBe("see https://citrate.ai/docs for more, or http://localhost:8545/rpc");
  });

  it("trailing_punctuation_not_in_link", () => {
    for (const [md, href, tail] of [
      ["see https://citrate.ai/docs.", "https://citrate.ai/docs", "."],
      ["at https://citrate.ai/a?b=1, then", "https://citrate.ai/a?b=1", ","],
      ["really https://citrate.ai/x!?", "https://citrate.ai/x", "!?"],
      ["(see https://citrate.ai/docs)", "https://citrate.ai/docs", ")"],
      ["wiki https://en.wikipedia.org/wiki/Foo_(bar).", "https://en.wikipedia.org/wiki/Foo_(bar)", "."],
      ['"https://citrate.ai/q";', "https://citrate.ai/q", '";'],
    ] as const) {
      const box = dom(md);
      const a = box.querySelectorAll("a");
      expect(a, md).toHaveLength(1);
      expect(a[0].getAttribute("href"), md).toBe(href);
      expect(box.textContent, md).toBe(md);
      // The link text is the URL alone; the punctuation after it stays outside the link.
      expect(a[0].textContent, md).toBe(href);
      expect(md.slice(md.indexOf(href) + href.length).startsWith(tail), md).toBe(true);
    }
  });

  it("long_punctuation_tail_stays_linear", () => {
    const md = "https://citrate.ai/x" + ")".repeat(50_000) + ".".repeat(50_000);
    const t0 = Date.now();
    const box = dom(md);
    expect(Date.now() - t0).toBeLessThan(2000);
    expect(box.querySelector("a")!.getAttribute("href")).toBe("https://citrate.ai/x");
    expect(box.textContent).toBe(md);
  });

  it("many_bare_urls_stay_linear", () => {
    // A member-sent paragraph of many bare URLs: one forward pass, not one scan per link.
    const n = 20_000;
    const md = Array.from({ length: n }, (_, j) => `https://citrate.ai/p${j}`).join(" ");
    const t0 = Date.now();
    const box = dom(md);
    expect(Date.now() - t0).toBeLessThan(3000);
    const links = box.querySelectorAll("a");
    expect(links).toHaveLength(n);
    expect(links[n - 1].getAttribute("href")).toBe(`https://citrate.ai/p${n - 1}`);
    expect(box.textContent).toBe(md);
  });

  it("url_ending_in_markup_character_keeps_its_destination", () => {
    for (const url of ["https://example.org/files/report_", "https://example.org/a~", "https://example.org/x*"]) {
      const box = dom(`get ${url} now`);
      expect(box.querySelector("a")!.getAttribute("href"), url).toBe(url);
      expect(box.textContent, url).toBe(`get ${url} now`);
    }
    // Emphasis around a URL still wraps it: the opening marker comes first and wins.
    const em = dom("_https://citrate.ai/x_ and ~~https://citrate.ai/y~~ and *https://citrate.ai/z*");
    expect(Array.from(em.querySelectorAll("a")).map((a) => a.getAttribute("href"))).toEqual([
      "https://citrate.ai/x",
      "https://citrate.ai/y",
      "https://citrate.ai/z",
    ]);
    expect(em.querySelectorAll("em a")).toHaveLength(2);
    expect(em.querySelector("del a")).not.toBeNull();
  });

  it("emphasis_right_after_a_span_still_opens", () => {
    // The unread text is read as if it began at the cut (lookbehinds see its start).
    const box = dom("**a***b* and `c`_d_ and [e](https://citrate.ai)_f_");
    expect(box.querySelector("strong")!.textContent).toBe("a");
    expect(Array.from(box.querySelectorAll("em")).map((e) => e.textContent)).toEqual(["b", "d", "f"]);
  });

  it("url_inside_inline_code_not_linked", () => {
    const box = dom("run `curl https://citrate.ai/rpc` now");
    expect(box.querySelector("a")).toBeNull();
    expect(box.querySelector("code")!.textContent).toBe("curl https://citrate.ai/rpc");
  });

  it("link_label_url_not_nested", () => {
    const box = dom("[https://citrate.ai](https://citrate.ai/docs) and **https://citrate.ai/b**");
    const links = Array.from(box.querySelectorAll("a"));
    expect(links.map((a) => a.getAttribute("href"))).toEqual(["https://citrate.ai/docs", "https://citrate.ai/b"]);
    expect(box.querySelector("a a")).toBeNull();
    expect(box.querySelector("strong a")).not.toBeNull();
  });

  it("javascript_and_data_schemes_never_linked", () => {
    for (const md of [
      "javascript:alert(1)",
      "JavaScript:alert(document.cookie)",
      "data:text/html,<script>alert(1)</script>",
      "vbscript:msgbox(1)",
      "[x](data:text/html,hi)",
      "xhttps://citrate.ai",
      "file:///etc/passwd",
    ]) {
      const box = dom(md);
      expect(box.querySelector("a"), md).toBeNull();
      expect(box.querySelector("script"), md).toBeNull();
    }
  });
});

describe("L4-WP12 Markdown: code blocks", () => {
  let host: HTMLDivElement;
  let root: Root;
  beforeEach(() => {
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
    vi.useRealTimers();
    vi.restoreAllMocks();
  });
  const mount = (md: string) => act(() => root.render(<Markdown text={md} />));

  it("code_block_has_copy_button_with_label", () => {
    mount("```rust\nfn main() {}\n```\n\n```\nplain\n```");
    const buttons = Array.from(host.querySelectorAll("button"));
    expect(buttons).toHaveLength(2);
    for (const b of buttons) {
      expect(b.getAttribute("type")).toBe("button");
      expect(b.textContent).toBe("Copy");
      expect(b.getAttribute("aria-label")).toBe("Copy code");
      // The button is not part of the code text.
      expect(b.closest("pre")).toBeNull();
    }
    expect(Array.from(host.querySelectorAll("pre")).map((p) => p.textContent)).toEqual(["fn main() {}", "plain"]);
  });

  it("copy_writes_exact_code", async () => {
    vi.useFakeTimers();
    const code = '  const a = "x";\n\tlet b = `y ${a}`; // tail  \n\n<script>alert(1)</script>';
    const writeText = vi.fn((_: string) => Promise.resolve());
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    mount("Here:\n```ts\n" + code + "\n```\nafter");
    const btn = host.querySelector("button")!;
    await act(async () => {
      btn.click();
    });
    expect(writeText).toHaveBeenCalledTimes(1);
    expect(writeText.mock.calls[0][0]).toBe(code);
    expect(btn.textContent).toBe("Copied");
    act(() => vi.advanceTimersByTime(1999));
    expect(btn.textContent).toBe("Copied");
    act(() => vi.advanceTimersByTime(1));
    expect(btn.textContent).toBe("Copy");
  });

  it("copy_failure_is_said_not_hidden", async () => {
    vi.useFakeTimers();
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: () => Promise.reject(new Error("denied")) } });
    mount("```\nx\n```");
    const btn = host.querySelector("button")!;
    await act(async () => {
      btn.click();
    });
    expect(btn.textContent).toBe("Copy not available");
    act(() => vi.advanceTimersByTime(2000));
    expect(btn.textContent).toBe("Copy");
  });

  it("copied_never_shown_beside_newer_streamed_code", async () => {
    vi.useFakeTimers();
    let settle: () => void = () => {};
    const writeText = vi.fn((_: string) => new Promise<void>((ok) => (settle = ok)));
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    mount("```\nline one");
    const btn = () => host.querySelector("button")!;
    act(() => btn().click());
    expect(writeText.mock.calls[0][0]).toBe("line one");
    // More of the reply streams in before the clipboard write settles.
    act(() => root.render(<Markdown text={"```\nline one\nline two"} />));
    await act(async () => settle());
    expect(btn().textContent).toBe("Copy");
    // A copy of the current code still reports.
    act(() => btn().click());
    await act(async () => settle());
    expect(btn().textContent).toBe("Copied");
  });

  it("only_the_latest_copy_press_reports", async () => {
    vi.useFakeTimers();
    const settles: Array<{ ok: () => void; no: (e: Error) => void }> = [];
    const writeText = vi.fn((_: string) => new Promise<void>((ok, no) => settles.push({ ok, no })));
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    mount("```\nx\n```");
    const btn = host.querySelector("button")!;
    act(() => btn.click());
    act(() => btn.click());
    await act(async () => settles[1].ok());
    expect(btn.textContent).toBe("Copied");
    // The first press fails late: it says nothing over the newer result.
    await act(async () => settles[0].no(new Error("late")));
    expect(btn.textContent).toBe("Copied");
  });

  it("highlight_uses_no_inner_html", () => {
    for (const f of ["Markdown.tsx", "CodeBlock.tsx", "codeTokens.ts"]) {
      const src = readFileSync(join(__dirname, f), "utf8");
      expect(src, f).not.toMatch(/dangerouslySetInnerHTML\s*[=:]/);
      expect(src, f).not.toMatch(/\.(?:innerHTML|outerHTML)\s*=/);
      expect(src, f).not.toMatch(/\binsertAdjacentHTML\b|\bnew Function\b|\beval\s*\(/);
    }
    // Highlighted code containing markup renders as text, never as elements.
    mount("```ts\nconst s = '<img src=x onerror=alert(1)>';\n```");
    expect(host.querySelector("img")).toBeNull();
    expect(host.querySelector("pre")!.textContent).toBe("const s = '<img src=x onerror=alert(1)>';");
    expect(host.querySelectorAll("pre [data-tok]").length).toBeGreaterThan(0);
  });

  it("unclosed_fence_renders_plain_until_closed", () => {
    mount("Here:\n```solidity\ncontract A {");
    const code = host.querySelector("pre code")!;
    expect(code.children).toHaveLength(0);
    expect(code.textContent).toBe("contract A {");
    expect(host.querySelector("button")!.textContent).toBe("Copy");
    act(() => root.render(<Markdown text={"Here:\n```solidity\ncontract A {\n```"} />));
    expect(host.querySelector('pre code [data-tok="keyword"]')!.textContent).toBe("contract");
  });

  it("unknown_language_renders_plain", () => {
    mount("```brainfuck\n++[>+<-] if let fn\n```\n\n```\nfn main() {}\n```");
    const codes = Array.from(host.querySelectorAll("pre code"));
    expect(codes).toHaveLength(2);
    for (const c of codes) {
      expect(c.children).toHaveLength(0);
      expect(c.hasAttribute("data-lang")).toBe(false);
    }
    expect(codes[0].textContent).toBe("++[>+<-] if let fn");
  });
});
