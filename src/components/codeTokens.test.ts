// 0.6.0 L4-WP12 (AR-E5.6, E6.3): the code highlighting tokenizer. Highlighting may only colour:
// the tokens concatenate to the exact input for every input, and it always terminates. Random
// inputs use the same seeded generator style as the Markdown termination test.
import { describe, it, expect } from "vitest";
import { codeLang, codeTokens, MAX_HIGHLIGHT_CHARS, type CodeLang } from "./codeTokens";

const LANGS: Array<CodeLang | null> = ["solidity", "rust", "typescript", "json", "bash", "python", "toml", "yaml", null];

// Fragments that stress every rule: quotes (closed, open, escaped), comment openers, template and
// triple quotes, shell variables, numbers with suffixes, keywords, unicode and line breaks.
const ALPHABET = [
  '"', "'", "`", '"""', "'''", "\\", "\\\"", "//", "/*", "*/", "#", " #", "$", "${", "}", "$1",
  "0x1f", "42", "1.5e3", "7u64", "_", "a", "fn", "let", "contract", "uint256", "def", "true",
  "null", "<'a>", "'x'", "=", ":", "-", "[", "]", "{", "(", ")", ";", " ", "  ", "\t", "\n",
  "\n\n", "\r\n", "é", "😀", "\u0000", "<script>",
];

function* randomInputs(count: number, seed0: number): Generator<string> {
  let seed = seed0;
  const rnd = () => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff;
  for (let n = 0; n < count; n++) {
    let s = "";
    const len = 1 + Math.floor(rnd() * 60);
    for (let j = 0; j < len; j++) s += ALPHABET[Math.floor(rnd() * ALPHABET.length)];
    yield s;
  }
}

const join = (code: string, lang: CodeLang | null) => codeTokens(code, lang).map((t) => t.text).join("");
const kindOf = (code: string, lang: CodeLang, text: string) => codeTokens(code, lang).find((t) => t.text === text)?.kind;

describe("L4-WP12 codeTokens", () => {
  it("tokens_concat_equals_input", () => {
    for (const s of randomInputs(500, 7)) {
      for (const lang of LANGS) expect(join(s, lang), `${lang} ${JSON.stringify(s)}`).toBe(s);
    }
    // Every token carries text, and adjacent tokens never share a kind (runs are merged).
    for (const s of randomInputs(100, 11)) {
      for (const lang of LANGS) {
        const toks = codeTokens(s, lang);
        for (let i = 0; i < toks.length; i++) {
          expect(toks[i].text.length).toBeGreaterThan(0);
          if (i > 0) expect(toks[i].kind).not.toBe(toks[i - 1].kind);
        }
      }
    }
    expect(codeTokens("", "rust")).toEqual([]);
  });

  it("terminates_on_random_input", () => {
    for (const s of randomInputs(400, 3)) {
      for (const lang of LANGS) {
        const t0 = Date.now();
        codeTokens(s.repeat(20), lang);
        expect(Date.now() - t0, `${lang} ${JSON.stringify(s)}`).toBeLessThan(200);
      }
    }
  });

  it("solidity_keywords_tokenized", () => {
    const code = 'pragma solidity ^0.8.24;\ncontract Vault {\n  // owner only\n  uint256 public cap = 1000;\n  function f() external view returns (string memory) { return "ok"; }\n}';
    const toks = codeTokens(code, "solidity");
    const kw = toks.filter((t) => t.kind === "keyword").map((t) => t.text.trim());
    for (const k of ["pragma", "solidity", "contract", "uint256", "public", "function", "external", "view", "returns", "string", "memory", "return"]) {
      expect(kw.join(" "), k).toContain(k);
    }
    expect(kindOf(code, "solidity", "// owner only")).toBe("comment");
    expect(kindOf(code, "solidity", '"ok"')).toBe("string");
    expect(kindOf(code, "solidity", "1000")).toBe("number");
    // Identifiers are not keywords.
    expect(kw).not.toContain("Vault");
    expect(kw).not.toContain("cap");
  });

  it("unterminated_string_until_eol", () => {
    const code = 'let s = "never closed\nlet t = 1;';
    const toks = codeTokens(code, "rust");
    expect(toks.find((t) => t.kind === "string")?.text).toBe('"never closed');
    // The next line is tokenized normally.
    expect(kindOf(code, "rust", "1")).toBe("number");
    expect(toks.filter((t) => t.kind === "keyword").map((t) => t.text)).toEqual(["let", "let"]);
  });

  it("comments_strings_and_numbers_per_language", () => {
    expect(kindOf("x = 1 # note", "python", "# note")).toBe("comment");
    expect(kindOf('s = """a\nb"""', "python", '"""a\nb"""')).toBe("string");
    expect(kindOf("echo $HOME # hi", "bash", "$HOME")).toBe("number");
    expect(kindOf("echo $HOME # hi", "bash", "# hi")).toBe("comment");
    // A # inside a word is not a bash comment.
    expect(codeTokens("echo a#b", "bash").some((t) => t.kind === "comment")).toBe(false);
    expect(kindOf("const t = `a\n${b}`;", "typescript", "`a\n${b}`")).toBe("string");
    expect(kindOf('{"a": true}', "json", "true")).toBe("keyword");
    expect(kindOf("port = 8545 # rpc", "toml", "8545")).toBe("number");
    expect(kindOf("on: push # ci", "yaml", "# ci")).toBe("comment");
    // A rust lifetime is not a string; a char literal is.
    expect(codeTokens("fn f<'a>(x: &'a str)", "rust").some((t) => t.kind === "string")).toBe(false);
    expect(kindOf("let c = 'x';", "rust", "'x'")).toBe("string");
    // An unclosed block comment runs to the end (a reply still streaming).
    expect(kindOf("a /* open\nstill", "typescript", "/* open\nstill")).toBe("comment");
  });

  it("fence_info_maps_to_a_language", () => {
    expect(codeLang("ts")).toBe("typescript");
    expect(codeLang("JavaScript")).toBe("typescript");
    expect(codeLang("sol")).toBe("solidity");
    expect(codeLang("rust {linenos}")).toBe("rust");
    expect(codeLang("shell-session")).toBe("bash");
    expect(codeLang("yml")).toBe("yaml");
    expect(codeLang("")).toBeNull();
    expect(codeLang("c++")).toBeNull();
    expect(codeLang("constructor")).toBeNull();
    expect(codeLang("__proto__")).toBeNull();
  });

  it("oversized_code_renders_plain", () => {
    const big = "let x = 1;\n".repeat(Math.ceil((MAX_HIGHLIGHT_CHARS + 1) / 11));
    expect(codeTokens(big, "rust")).toEqual([{ kind: "plain", text: big }]);
  });
});
