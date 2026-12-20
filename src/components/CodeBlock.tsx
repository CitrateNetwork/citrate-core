// =====================================================================
// CodeBlock: a fenced code block in agent and group chat (0.6.0 L4-WP12, AR-E5.6 / E6.3).
//
// The code is shown exactly as written, split into coloured runs by codeTokens (React elements
// only; no HTML strings), with a quiet Copy button that writes the exact code to the clipboard and
// reads "Copied" for 2 s. Colours come from the existing register tokens, checked for WCAG AA on
// --srf-2 in both registers (codeTokens.a11y.test.ts).
// =====================================================================
import type { CSSProperties, ReactNode } from "react";
import { useEffect, useRef, useState } from "react";
import { codeLang, codeTokens, type TokenKind } from "./codeTokens";

/** How long the button reads "Copied" (or the failure label) after a press. */
export const COPIED_MS = 2000;

export const TOKEN_STYLE: Record<TokenKind, CSSProperties | null> = {
  plain: null,
  keyword: { color: "var(--accent-text)" },
  string: { color: "var(--info)" },
  comment: { color: "var(--tx-2)", fontStyle: "italic" },
  number: { color: "var(--warn)" },
};

type CopyState = "idle" | "copied" | "failed";
const LABEL: Record<CopyState, string> = { idle: "Copy", copied: "Copied", failed: "Copy not available" };

export function CodeBlock({ lang, code }: { lang: string; code: string }): ReactNode {
  // The result is tied to the exact code it was about: while a reply streams, the block keeps
  // growing, and "Copied" must never sit beside code that was not the code copied.
  const [result, setResult] = useState<{ state: CopyState; code: string }>({ state: "idle", code });
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  // Only the latest press may report; an earlier clipboard write that settles late says nothing.
  const press = useRef(0);
  // The clipboard answers asynchronously; a block that has gone by then sets no state or timer.
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      if (timer.current) clearTimeout(timer.current);
    };
  }, []);
  const show = (n: number, next: CopyState, snapshot: string) => {
    if (!alive.current || n !== press.current) return;
    setResult({ state: next, code: snapshot });
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(() => setResult({ state: "idle", code: snapshot }), COPIED_MS);
  };
  const copy = () => {
    const n = ++press.current;
    const snapshot = code;
    try {
      navigator.clipboard.writeText(snapshot).then(
        () => show(n, "copied", snapshot),
        () => show(n, "failed", snapshot),
      );
    } catch {
      show(n, "failed", snapshot);
    }
  };
  // A result about older code (the block grew since) reads as a fresh "Copy".
  const state: CopyState = result.code === code ? result.state : "idle";

  const known = codeLang(lang);
  const runs = codeTokens(code, known).map((t, n) => {
    const style = TOKEN_STYLE[t.kind];
    return style ? (
      <span key={n} data-tok={t.kind} style={style}>
        {t.text}
      </span>
    ) : (
      t.text
    );
  });

  return (
    // 0.6.2 L4-WP12b: the Copy button sits in its own bar under the code, not floated over it, so
    // a long line scrolls under nothing and no character is hidden. Bar and code share one card;
    // the code comes first, as it always has (reading order and the L4 characterization suite).
    <div style={{ margin: "2px 0", background: "var(--srf-2)", border: "1px solid var(--line-1)", borderRadius: 8, minWidth: 0 }} data-testid="code-block">
      <pre className="mono" style={{ border: "none", borderRadius: "8px 8px 0 0", padding: "10px 12px 4px", overflowX: "auto", fontSize: 12.5, lineHeight: 1.5, margin: 0 }}>
        <code data-lang={known ?? undefined}>{runs}</code>
      </pre>
      <div style={{ display: "flex", justifyContent: "flex-end", padding: "0 6px 6px" }}>
        <button
          type="button"
          data-testid="code-copy"
          aria-label={state === "idle" ? "Copy code" : LABEL[state]}
          onClick={copy}
          style={{ fontSize: 11, lineHeight: 1.4, padding: "1px 7px", borderRadius: 6, border: "1px solid var(--line-1)", background: "var(--srf-1)", color: "var(--tx-2)", cursor: "pointer" }}
        >
          <span aria-live="polite">{LABEL[state]}</span>
        </button>
      </div>
    </div>
  );
}
