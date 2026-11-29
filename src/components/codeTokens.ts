// =====================================================================
// codeTokens: a small in-house tokenizer for code highlighting (0.6.0 L4-WP12, AR-E5.6 / E6.3).
//
// Splits code into coloured runs for the languages members and agents use most: solidity, rust,
// typescript/javascript, json, bash, python, toml and yaml. It only ever splits text: the tokens
// concatenate to the exact input for every input (property-tested), so a tokenizer bug can at
// worst miscolour, never change code. Every step consumes at least one character, so it always
// terminates. No dependency, no HTML strings: CodeBlock renders the runs as React elements.
//
// Library decision (lane file, L4-WP12): no highlight.js / Prism (they emit HTML strings) and no
// shiki (WASM, large bundle); a new dependency would also cost the release size budget and a
// supply-chain review.
// =====================================================================

export type TokenKind = "plain" | "keyword" | "string" | "comment" | "number";

export interface CodeToken {
  kind: TokenKind;
  text: string;
}

export type CodeLang = "solidity" | "rust" | "typescript" | "json" | "bash" | "python" | "toml" | "yaml";

/** Code longer than this renders plain (one token): highlighting a huge paste is not worth the
 *  element count. */
export const MAX_HIGHLIGHT_CHARS = 100_000;

const ALIASES: Record<string, CodeLang> = {
  sol: "solidity", solidity: "solidity",
  rs: "rust", rust: "rust",
  ts: "typescript", tsx: "typescript", typescript: "typescript",
  js: "typescript", jsx: "typescript", mjs: "typescript", cjs: "typescript", javascript: "typescript",
  json: "json", jsonc: "json", json5: "json",
  sh: "bash", bash: "bash", zsh: "bash", shell: "bash", console: "bash", "shell-session": "bash",
  py: "python", python: "python", python3: "python",
  toml: "toml",
  yaml: "yaml", yml: "yaml",
};

/** The language for a fence info string ("```ts", "```Rust {linenos}"), or null when unknown. */
export function codeLang(info: string): CodeLang | null {
  const word = info.trim().split(/[\s{,]/)[0]?.toLowerCase() ?? "";
  return Object.prototype.hasOwnProperty.call(ALIASES, word) ? ALIASES[word] : null;
}

const words = (s: string) => new Set(s.split(/\s+/).filter(Boolean));

const KEYWORDS: Record<CodeLang, Set<string>> = {
  solidity: words(`pragma solidity import contract interface library abstract is function modifier
    event emit error revert require assert struct enum mapping public private internal external
    view pure payable nonpayable constant immutable override virtual returns return if else for
    while do break continue new delete memory storage calldata constructor fallback receive using
    unchecked try catch assembly let address bool string bytes uint int uint8 uint16 uint32 uint64
    uint128 uint256 int8 int16 int32 int64 int128 int256 bytes1 bytes4 bytes32 true false this
    super indexed anonymous type wei gwei ether seconds minutes hours days weeks`),
  rust: words(`as async await break const continue crate dyn else enum extern false fn for if impl
    in let loop match mod move mut pub ref return self Self static struct super trait true type
    unsafe use where while u8 u16 u32 u64 u128 usize i8 i16 i32 i64 i128 isize f32 f64 bool char
    str String Vec Option Some None Result Ok Err Box`),
  typescript: words(`abstract any as async await boolean break case catch class const constructor
    continue debugger declare default delete do else enum export extends false finally for from
    function get if implements import in infer instanceof interface keyof let module namespace
    never new null number object of private protected public readonly return satisfies set static
    string super switch symbol this throw true try type typeof undefined unknown var void while
    with yield`),
  json: words(`true false null`),
  bash: words(`if then else elif fi case esac for select while until do done in function time
    return exit export local readonly declare unset shift set source alias echo printf cd test
    true false sudo`),
  python: words(`False None True and as assert async await break class continue def del elif else
    except finally for from global if import in is lambda nonlocal not or pass raise return try
    while with yield self match case`),
  toml: words(`true false`),
  yaml: words(`true false null yes no on off`),
};

type Rule = [TokenKind, RegExp];

// Sticky regexes, tried in order at the current position. Unterminated quoted strings stop at the
// end of the line; block comments, template strings and triple-quoted strings may span lines and
// run to the end of the input when unclosed (a mid-stream reply).
const R = {
  slash: ["comment", /\/\/[^\n]*/y] as Rule,
  block: ["comment", /\/\*[\s\S]*?(?:\*\/|$)/y] as Rule,
  hash: ["comment", /(?<![^\s])#[^\n]*/y] as Rule,
  dq: ["string", /"(?:\\.|[^"\\\n])*"?/y] as Rule,
  sq: ["string", /'(?:\\.|[^'\\\n])*'?/y] as Rule,
  rustChar: ["string", /'(?:\\[^'\n]{1,10}|[^\\'\n])'/y] as Rule,
  tpl: ["string", /`(?:\\[\s\S]|[^`\\])*`?/y] as Rule,
  tdq: ["string", /"""[\s\S]*?(?:"""|$)/y] as Rule,
  tsq: ["string", /'''[\s\S]*?(?:'''|$)/y] as Rule,
  shVar: ["number", /\$(?:\{[^}\n]*\}?|[A-Za-z_][\w]*|[0-9#?@*$!-])/y] as Rule,
  num: ["number", /(?<![\w$])(?:0[xX][0-9a-fA-F_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d+)?)[A-Za-z0-9_]*/y] as Rule,
};

const RULES: Record<CodeLang, Rule[]> = {
  solidity: [R.slash, R.block, R.dq, R.sq, R.num],
  rust: [R.slash, R.block, R.dq, R.rustChar, R.num],
  typescript: [R.slash, R.block, R.dq, R.sq, R.tpl, R.num],
  json: [R.slash, R.block, R.dq, R.num],
  bash: [R.hash, R.dq, R.sq, R.shVar, R.num],
  python: [R.hash, R.tdq, R.tsq, R.dq, R.sq, R.num],
  toml: [R.hash, R.tdq, R.tsq, R.dq, R.sq, R.num],
  yaml: [R.hash, R.dq, R.sq, R.num],
};

const IDENT = /[A-Za-z_$][\w$]*/y;
const SPACE = /\s+/y;

/** Split `code` into coloured runs. The runs' text concatenates to `code` exactly. Unknown
 *  languages and oversized code come back as one plain run. */
export function codeTokens(code: string, lang: CodeLang | null): CodeToken[] {
  if (!code) return [];
  if (!lang || code.length > MAX_HIGHLIGHT_CHARS) return [{ kind: "plain", text: code }];
  const rules = RULES[lang];
  const keywords = KEYWORDS[lang];
  const out: CodeToken[] = [];
  const push = (kind: TokenKind, text: string) => {
    const last = out[out.length - 1];
    if (last && last.kind === kind) last.text += text;
    else out.push({ kind, text });
  };
  let i = 0;
  while (i < code.length) {
    let hit: Rule | null = null;
    let text = "";
    for (const rule of rules) {
      rule[1].lastIndex = i;
      const m = rule[1].exec(code);
      if (m && m[0].length > 0) {
        hit = rule;
        text = m[0];
        break;
      }
    }
    if (hit) {
      push(hit[0], text);
      i += text.length;
      continue;
    }
    IDENT.lastIndex = i;
    const id = IDENT.exec(code);
    if (id) {
      push(keywords.has(id[0]) ? "keyword" : "plain", id[0]);
      i += id[0].length;
      continue;
    }
    SPACE.lastIndex = i;
    const sp = SPACE.exec(code);
    // Progress guarantee: whitespace runs, else exactly one character.
    const step = sp ? sp[0] : code[i];
    push("plain", step);
    i += step.length;
  }
  return out;
}
