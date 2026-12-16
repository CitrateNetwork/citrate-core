// =====================================================================
// Markdown — a small, dependency-free, CSP-safe markdown renderer.
//
// The agent (Hermes / gateway / local model) replies in markdown. This renders a practical GFM
// subset to REACT ELEMENTS — never dangerouslySetInnerHTML — so there is no HTML-injection surface
// (Rule 1: honest, safe surfaces).
//
// Supported: ATX headings, fenced code (``` or ~~~, any info string, indented up to 3 spaces,
// unclosed = code to the end so a mid-stream fence renders as code), blockquotes, GFM tables,
// nested unordered/ordered lists (one list across blank lines; `start` honoured), thematic breaks,
// paragraphs; inline `code`, [links](http/https/mailto), bare http(s) URLs, ***bold italic***,
// **bold**/__bold__, *italic*/_italic_ (never inside snake_case words), ~~strike~~.
//
// 0.6.0 L4-WP12 (AR-E5.6, E6.3): a bare http(s) URL becomes a link (trailing sentence punctuation
// stays text; a closing paren stays only when balanced), never inside inline code and never inside
// a link label. Fenced code renders through CodeBlock: a copy button and token colours (once the
// fence closes), with the code text unchanged.
//
// 0.6.0 L4-WP11 (AR-E5.6): `linkPolicy="group"` (a member's group message) appends the link's host
// to a labelled link, so "[docs](https://evil.example)" reads "docs (evil.example)". The agent
// chat keeps the default.
//
// HUP-S0.4 (2026-09-30): rewritten after the owner's "the text is bad in the agent" report. The
// previous version italicized snake_case tool names, flattened nested lists, restarted numbered
// lists after blank lines, had no tables, and LOOPED FOREVER (OOM) on a fence whose language tag had
// a non-word character (```c++, ```shell-session). Every block branch below consumes ≥ 1 line.
// =====================================================================
import type { ReactNode } from "react";
import { memo } from "react";
import { CodeBlock } from "./CodeBlock";

// ---- inline ---------------------------------------------------------------

/** How labelled links read: as written, or with their host (group messages from other members). */
export type LinkPolicy = "default" | "group";
// Set for the duration of one synchronous render() call (see render), read by the link maker.
let linkPolicy: LinkPolicy = "default";

/** The host a link goes to: the URL's host, or the address of a mailto link. */
function linkHost(href: string): string {
  if (/^mailto:/i.test(href)) return href.slice("mailto:".length).split("?")[0];
  try {
    return new URL(href).host;
  } catch {
    return href;
  }
}

/** Only allow safe link schemes — never javascript:/data: (which a model could emit). */
function safeHref(url: string): string | null {
  const u = url.trim();
  return /^(https?:\/\/|mailto:)/i.test(u) ? u : null;
}

/** A bare URL without the sentence punctuation after it: `.,;:!?'"` always, `)` unless it closes a `(` inside
 *  the URL (https://en.wikipedia.org/wiki/Foo_(bar)). The markup characters `*_~` are kept: a URL may end in
 *  one (https://example.org/files/report_), and an emphasis span around a URL opens before it, so the
 *  emphasis pattern wins on index and the URL is parsed inside it. */
function trimUrl(url: string): string {
  // Paren counts are taken once and kept up to date, so a long run of ")" stays linear.
  let open = 0;
  let close = 0;
  for (const c of url) {
    if (c === "(") open++;
    else if (c === ")") close++;
  }
  let end = url.length;
  while (end > 0) {
    const last = url[end - 1];
    if (".,;:!?'\"".includes(last)) end--;
    else if (last === ")" && open < close) {
      end--;
      close--;
    } else break;
  }
  return url.slice(0, end);
}

/** A maker returns the node, and optionally how much of the match it used (the rest is re-read as
 *  text). `inLink` is true inside a link label, where no further link may start (no nested <a>). */
interface Split {
  split: true;
  node: ReactNode;
  len: number;
}
type Made = ReactNode | Split;
const isSplit = (x: Made): x is Split => typeof x === "object" && x !== null && (x as Partial<Split>).split === true;
type Maker = (m: RegExpExecArray, k: string, inLink: boolean) => Made;

// Order matters only for ties at the same index: code is opaque, then links, then the emphasis
// family from widest marker to narrowest. Emphasis requires non-space just inside the markers and
// (for `_`) no word character just outside, so `node_status`, `2 * 3 * 4`, and `Q4_0.gguf` stay
// literal.
const PATTERNS: Array<{ re: RegExp; make: Maker }> = [
  {
    re: /`([^`\n]+)`/,
    make: (m, k) => (
      <code key={k} className="mono" style={{ background: "var(--srf-2)", borderRadius: 4, padding: "1px 5px", fontSize: "0.92em" }}>
        {m[1]}
      </code>
    ),
  },
  {
    re: /\[([^\]\n]+)\]\(([^)\s]+)\)/,
    make: (m, k) => {
      const h = safeHref(m[2]);
      const host = h && linkPolicy === "group" ? linkHost(h) : "";
      // The host is added unless the label already is the host or the address.
      const showHost = host !== "" && m[1].trim() !== host && m[1].trim() !== h;
      return h ? (
        <a key={k} href={h} target="_blank" rel="noreferrer" style={{ color: "var(--accent-text)" }}>
          {inline(m[1], k, true)}
          {showHost && ` (${host})`}
        </a>
      ) : (
        <span key={k}>{m[0]}</span>
      );
    },
  },
  {
    // A bare URL: http or https only (javascript:, data:, file: and the rest never match), not
    // inside a word, up to whitespace or a character that cannot end a link in text.
    re: /(?<![\p{L}\p{N}_])https?:\/\/[^\s<>`]+/iu,
    make: (m, k, inLink) => {
      const url = trimUrl(m[0]);
      const h = !inLink && /^https?:\/\/[^/?#\s]/i.test(url) ? safeHref(url) : null;
      if (!h) return { split: true, node: m[0], len: m[0].length };
      return {
        split: true,
        node: (
          <a key={k} href={h} target="_blank" rel="noreferrer" style={{ color: "var(--accent-text)" }}>
            {url}
          </a>
        ),
        len: url.length,
      };
    },
  },
  { re: /\*\*\*(?=\S)([^\n]+?)(?<=\S)\*\*\*/, make: (m, k, l) => <strong key={k}><em>{inline(m[1], k, l)}</em></strong> },
  { re: /\*\*(?=\S)([^\n]+?)(?<=\S)\*\*/, make: (m, k, l) => <strong key={k}>{inline(m[1], k, l)}</strong> },
  { re: /(?<![\p{L}\p{N}_])__(?=\S)([^\n]+?)(?<=\S)__(?![\p{L}\p{N}_])/u, make: (m, k, l) => <strong key={k}>{inline(m[1], k, l)}</strong> },
  { re: /~~(?=\S)([^~\n]+?)(?<=\S)~~/, make: (m, k, l) => <del key={k}>{inline(m[1], k, l)}</del> },
  { re: /(?<![\p{L}\p{N}*])\*(?=\S)([^*\n]+?)(?<=\S)\*(?![\p{L}\p{N}*])/u, make: (m, k, l) => <em key={k}>{inline(m[1], k, l)}</em> },
  { re: /(?<![\p{L}\p{N}_])_(?=\S)([^_\n]+?)(?<=\S)_(?![\p{L}\p{N}_])/u, make: (m, k, l) => <em key={k}>{inline(m[1], k, l)}</em> },
];

/** A pattern's first match in the unread text, with its offset in the whole text. */
interface Hit {
  abs: number;
  m: RegExpExecArray;
}

/** The same patterns, sticky: "does this pattern match right at the start of the unread text?". */
const STICKY = PATTERNS.map((p) => new RegExp(p.re.source, p.re.flags + "y"));

/** Parse inline markup into React nodes (a flat list with stable keys).
 *
 *  One forward pass: each pattern's next match is kept and reused until the text it covers is
 *  read, so a paragraph of many bare URLs (or any many-span line) costs each pattern about one
 *  scan of the text, not one scan per span. The unread text is always read as if it began there
 *  (as the slice-per-span version did): a kept match is still the first one, because every start
 *  position after the cut sees the same text on both sides; only the position at the cut itself
 *  can differ (a lookbehind now sees the start), and that one position is checked with STICKY. */
function inline(text: string, keyPrefix: string, inLink = false): ReactNode[] {
  const out: ReactNode[] = [];
  let base = 0;
  let i = 0;
  const scan = (j: number, from: number): Hit | null => {
    const re = PATTERNS[j].re;
    const m = re.exec(from === 0 ? text : text.slice(from));
    return m && m[0].length > 0 ? { abs: from + m.index, m } : null;
  };
  const next: Array<Hit | null> = PATTERNS.map((_, j) => scan(j, 0));
  while (base < text.length) {
    // Earliest match wins; a tie goes to the pattern listed first.
    let bj = -1;
    for (let j = 0; j < next.length; j++) {
      const h = next[j];
      if (h && (bj < 0 || h.abs < (next[bj] as Hit).abs)) bj = j;
    }
    if (bj < 0) {
      out.push(base === 0 ? text : text.slice(base));
      break;
    }
    const { abs, m } = next[bj] as Hit;
    const made = PATTERNS[bj].make(m, `${keyPrefix}-i${i}`, inLink);
    // A maker may use less of the match, never none of it (the progress guarantee).
    const len = isSplit(made) ? Math.max(1, Math.min(made.len, m[0].length)) : m[0].length;
    if (abs > base) out.push(text.slice(base, abs));
    out.push(isSplit(made) ? made.node : made);
    base = abs + len;
    i++;
    if (base >= text.length) break;
    const rest = text.slice(base);
    for (let j = 0; j < next.length; j++) {
      const h = next[j];
      if (h && h.abs < base) {
        // Its match overlapped the text just read: look again from the cut.
        next[j] = scan(j, base);
        continue;
      }
      // Still ahead of the cut (or none left): valid unless the pattern now matches right at the cut.
      const st = STICKY[j];
      st.lastIndex = 0;
      const at = st.exec(rest);
      if (at && at[0].length > 0) next[j] = { abs: base, m: at };
    }
  }
  return out;
}

// ---- block recognizers ----------------------------------------------------

// 0.6.2 L4-WP13b (owner report 2026-12-15, "some of the output text is too big"): a heading is the
// size of the text around it (1em, so it follows the agent chat, group chat or run step it sits in)
// and reads as a heading by weight (600, a weight the app ships; --fw-semibold). It was 20 px for
// "#" against 13.5 px message text.
const H_SIZE = "1em";
const RE_BLANK = /^\s*$/;
const RE_FENCE_OPEN = /^ {0,3}(`{3,}|~{3,})\s*([^`\s]*)[^`]*$/;
const RE_HEADING = /^ {0,3}(#{1,6})\s+(.*?)\s*#*\s*$/;
const RE_HR = /^ {0,3}([-*_])(\s*\1){2,}\s*$/;
const RE_QUOTE = /^ {0,3}>\s?/;
const RE_ITEM = /^(\s*)([-*+]|(\d{1,9})[.)])\s+(.*)$/;
const RE_TABLE_SEP = /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/;

const indentOf = (s: string) => s.replace(/\t/g, "    ").length;

function isTableStart(lines: string[], i: number): boolean {
  return i + 1 < lines.length && lines[i].includes("|") && RE_TABLE_SEP.test(lines[i + 1]) && lines[i + 1].includes("-");
}

function splitRow(line: string): string[] {
  const t = line.trim().replace(/^\|/, "").replace(/\|$/, "");
  return t.split(/(?<!\\)\|/).map((c) => c.trim().replace(/\\\|/g, "|"));
}

/** A line that starts a new block (ends a paragraph). */
function startsBlock(lines: string[], i: number): boolean {
  const l = lines[i];
  return (
    RE_BLANK.test(l) ||
    RE_FENCE_OPEN.test(l) ||
    RE_HEADING.test(l) ||
    RE_QUOTE.test(l) ||
    RE_ITEM.test(l) ||
    RE_HR.test(l) ||
    isTableStart(lines, i)
  );
}

// ---- lists ----------------------------------------------------------------

const LIST_STYLE = { margin: "2px 0", paddingLeft: 20, display: "flex", flexDirection: "column" as const, gap: 1 };

/** Parse a (possibly nested) list starting at `start`. Returns the node and the next line index.
 *  Items at `baseIndent` belong to this list; deeper items nest under the previous item; a blank
 *  line continues the list when the next non-blank line is an item of the same kind at this level. */
function parseList(lines: string[], start: number, baseIndent: number, k: () => string): [ReactNode, number] {
  const first = RE_ITEM.exec(lines[start]);
  const ordered = !!first?.[3];
  const startNum = first?.[3] ? parseInt(first[3], 10) : 1;
  const items: Array<{ text: string[]; children: ReactNode[] }> = [];
  let i = start;
  while (i < lines.length) {
    const line = lines[i];
    if (RE_BLANK.test(line)) {
      let j = i + 1;
      while (j < lines.length && RE_BLANK.test(lines[j])) j++;
      const nxt = j < lines.length ? RE_ITEM.exec(lines[j]) : null;
      if (nxt && indentOf(nxt[1]) >= baseIndent && (indentOf(nxt[1]) > baseIndent || !!nxt[3] === ordered)) {
        i = j;
        continue;
      }
      break;
    }
    const m = RE_ITEM.exec(line);
    if (m) {
      const ind = indentOf(m[1]);
      if (ind < baseIndent) break;
      if (ind === baseIndent || items.length === 0) {
        if (ind === baseIndent && !!m[3] !== ordered && items.length > 0) break; // list kind changed
        items.push({ text: [m[4]], children: [] });
        i++;
        continue;
      }
      // deeper → nested list under the previous item
      const [node, next] = parseList(lines, i, ind, k);
      items[items.length - 1].children.push(node);
      i = next;
      continue;
    }
    // continuation text (indented, or lazy) belongs to the last item
    if (items.length > 0 && !startsBlock(lines, i)) {
      items[items.length - 1].text.push(line.trim());
      i++;
      continue;
    }
    break;
  }
  if (i === start) i = start + 1; // progress guarantee
  const lis = items.map((it) => {
    const key = k();
    return (
      <li key={key} style={{ margin: "1px 0" }}>
        {inline(it.text.join(" "), key)}
        {it.children}
      </li>
    );
  });
  const node = ordered ? (
    <ol key={k()} style={LIST_STYLE} start={startNum !== 1 ? startNum : undefined}>
      {lis}
    </ol>
  ) : (
    <ul key={k()} style={LIST_STYLE}>
      {lis}
    </ul>
  );
  return [node, i];
}

// ---- document -------------------------------------------------------------

function render(text: string): ReactNode {
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  const blocks: ReactNode[] = [];
  let i = 0;
  let key = 0;
  const k = () => `md-${key++}`;

  while (i < lines.length) {
    const line = lines[i];

    if (RE_BLANK.test(line)) {
      i++;
      continue;
    }

    // fenced code block (unclosed → code to the end, so a streaming fence renders as code)
    const fence = RE_FENCE_OPEN.exec(line);
    if (fence) {
      const marker = fence[1];
      const close = new RegExp(`^ {0,3}${marker[0] === "`" ? "`" : "~"}{${marker.length},}\\s*$`);
      const buf: string[] = [];
      i++;
      while (i < lines.length && !close.test(lines[i])) {
        buf.push(lines[i]);
        i++;
      }
      // An unclosed fence is a reply still streaming: plain text until the fence closes, so a long
      // block is not re-tokenized on every streamed chunk.
      const closed = i < lines.length;
      i++; // closing fence (or past the end)
      blocks.push(<CodeBlock key={k()} lang={closed ? fence[2] : ""} code={buf.join("\n")} />);
      continue;
    }

    const h = RE_HEADING.exec(line);
    if (h) {
      blocks.push(
        <div key={k()} style={{ fontSize: H_SIZE, fontWeight: 600, lineHeight: 1.45, margin: "4px 0 1px" }}>
          {inline(h[2], k())}
        </div>,
      );
      i++;
      continue;
    }

    if (RE_HR.test(line) && !RE_ITEM.test(line)) {
      blocks.push(<hr key={k()} style={{ border: "none", borderTop: "1px solid var(--line-1)", margin: "6px 0" }} />);
      i++;
      continue;
    }

    if (isTableStart(lines, i)) {
      const head = splitRow(lines[i]);
      const aligns = splitRow(lines[i + 1]).map((c) =>
        c.startsWith(":") && c.endsWith(":") ? "center" : c.endsWith(":") ? "right" : "left",
      ) as Array<"left" | "center" | "right">;
      i += 2;
      const rows: string[][] = [];
      while (i < lines.length && !RE_BLANK.test(lines[i]) && lines[i].includes("|")) {
        rows.push(splitRow(lines[i]));
        i++;
      }
      const cell = { padding: "4px 10px", borderBottom: "1px solid var(--line-1)", verticalAlign: "top" as const };
      blocks.push(
        <div key={k()} style={{ overflowX: "auto", margin: "2px 0" }}>
          <table style={{ borderCollapse: "collapse", fontSize: "0.95em" }}>
            <thead>
              <tr>
                {head.map((c, ci) => (
                  <th key={ci} style={{ ...cell, textAlign: aligns[ci] ?? "left", fontWeight: 600 }}>
                    {inline(c, `th${ci}`)}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map((r, ri) => (
                <tr key={ri}>
                  {head.map((_, ci) => (
                    <td key={ci} style={{ ...cell, textAlign: aligns[ci] ?? "left" }}>
                      {inline(r[ci] ?? "", `td${ri}-${ci}`)}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>,
      );
      continue;
    }

    if (RE_QUOTE.test(line)) {
      const buf: string[] = [];
      while (i < lines.length && RE_QUOTE.test(lines[i])) {
        buf.push(lines[i].replace(RE_QUOTE, ""));
        i++;
      }
      blocks.push(
        <blockquote key={k()} style={{ borderLeft: "3px solid var(--line-2)", paddingLeft: 10, margin: "2px 0", color: "var(--tx-2)" }}>
          {inline(buf.join(" "), k())}
        </blockquote>,
      );
      continue;
    }

    const item = RE_ITEM.exec(line);
    if (item) {
      const [node, next] = parseList(lines, i, indentOf(item[1]), k);
      blocks.push(node);
      i = next;
      continue;
    }

    // paragraph — this line plus following lines that don't start a block (always ≥ 1 line)
    const buf: string[] = [line];
    i++;
    while (i < lines.length && !startsBlock(lines, i)) {
      buf.push(lines[i]);
      i++;
    }
    // 0.6.2 L4-WP13b: the paragraph keeps the size and face of the message it sits in. The global
    // `p` rule (foundation.css, --t-md 16 px) otherwise made reply text larger than the 13.5 px chat
    // text around it.
    blocks.push(
      <p key={k()} style={{ margin: "2px 0", fontSize: "1em", fontFamily: "inherit", lineHeight: 1.6, whiteSpace: "pre-wrap" }}>
        {inline(buf.join("\n"), k())}
      </p>,
    );
  }

  return <div style={{ display: "flex", flexDirection: "column", gap: 2 }}>{blocks}</div>;
}

/** Render a markdown string as React elements. Memoized on the text, so finished messages are not
 *  re-parsed while another message streams. */
export const Markdown = memo(function Markdown({ text, linkPolicy: policy = "default" }: { text: string; linkPolicy?: LinkPolicy }): ReactNode {
  const prev = linkPolicy;
  linkPolicy = policy;
  try {
    return render(text);
  } finally {
    linkPolicy = prev;
  }
});
