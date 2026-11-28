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
  const [state, setState] = useState<CopyState>("idle");
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  // The clipboard answers asynchronously; a block that has gone by then sets no state or timer.
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      if (timer.current) clearTimeout(timer.current);
    };
  }, []);
  const show = (next: CopyState) => {
    if (!alive.current) return;
    setState(next);
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(() => setState("idle"), COPIED_MS);
  };
  const copy = () => {
    try {
      navigator.clipboard.writeText(code).then(
        () => show("copied"),
        () => show("failed"),
      );
    } catch {
      show("failed");
    }
  };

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
    <div style={{ position: "relative", margin: "2px 0" }} data-testid="code-block">
      <pre className="mono" style={{ background: "var(--srf-2)", border: "1px solid var(--line-1)", borderRadius: 8, padding: "10px 12px", paddingRight: 64, overflowX: "auto", fontSize: 12.5, lineHeight: 1.5, margin: 0 }}>
        <code data-lang={known ?? undefined}>{runs}</code>
      </pre>
      <button
        type="button"
        data-testid="code-copy"
        aria-label={state === "idle" ? "Copy code" : LABEL[state]}
        onClick={copy}
        style={{ position: "absolute", top: 6, right: 6, fontSize: 11, lineHeight: 1.4, padding: "1px 7px", borderRadius: 6, border: "1px solid var(--line-1)", background: "var(--srf-1)", color: "var(--tx-2)", cursor: "pointer" }}
      >
        <span aria-live="polite">{LABEL[state]}</span>
      </button>
    </div>
  );
}
