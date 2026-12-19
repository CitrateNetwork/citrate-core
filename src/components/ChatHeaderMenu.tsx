// =====================================================================
// citrate-core: the chat header's "⋯" menu (0.6.4, lane UX-DECLUTTER-064).
//
// Owner ask (0.6.3 feedback): the badges, toggles and routers above the chat crowd the window; one
// dropdown should hold them without clogging the viewport. The chat header keeps the agent chip,
// the model chip, New chat and (only while it downloads) the local model's progress; everything
// else opens from this button.
//
// A disclosure, not an ARIA menu: the panel holds ordinary controls (buttons, a switch, the HIC
// control), so the button says whether it is open (aria-expanded, aria-controls) and the panel is
// a labelled group. Opening moves focus to the first control; Up and Down (and Home, End) move
// between controls; Escape or a click outside closes it and focus goes back to the button; Tab out
// of the panel closes it. The panel stays mounted while closed (hidden), so a control inside it
// that must keep its place in the tree (the HIC control hosts the runtime sign-off) never unmounts.
// =====================================================================
import { useCallback, useEffect, useId, useRef, useState, type ReactNode } from "react";

/** Below every scrim (ceremonies, wallet review, update and network gates start at 50). */
export const CHAT_MENU_Z = 40;

const FOCUSABLE = 'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

/** The controls a keyboard can reach inside the panel, in order. */
export function focusablesIn(panel: HTMLElement | null): HTMLElement[] {
  if (!panel) return [];
  return Array.from(panel.querySelectorAll<HTMLElement>(FOCUSABLE)).filter((el) => !el.closest("[hidden]"));
}

export interface ChatHeaderMenuProps {
  /** The button's accessible name. */
  label?: string;
  /** The panel's contents; `close(true)` closes and puts focus back on the button. */
  children: (close: (refocus: boolean) => void) => ReactNode;
}

export function ChatHeaderMenu({ label = "Chat options", children }: ChatHeaderMenuProps) {
  const [open, setOpen] = useState(false);
  const id = useId();
  const trigger = useRef<HTMLButtonElement | null>(null);
  const wrap = useRef<HTMLDivElement | null>(null);
  const panel = useRef<HTMLDivElement | null>(null);
  const close = useCallback((refocus: boolean) => {
    setOpen(false);
    if (refocus) trigger.current?.focus();
  }, []);
  // Focus the first control once the panel is shown.
  useEffect(() => {
    if (open) focusablesIn(panel.current)[0]?.focus();
  }, [open]);
  useEffect(() => {
    if (!open) return;
    const outside = (e: MouseEvent) => {
      if (wrap.current && !wrap.current.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", outside);
    return () => document.removeEventListener("mousedown", outside);
  }, [open]);
  const onKeyDown = (e: React.KeyboardEvent) => {
    if (!open) return;
    if (e.key === "Escape") {
      // Kept here: an Escape that closes the menu never also stops the run (AgentChat's Esc).
      e.preventDefault();
      e.stopPropagation();
      close(true);
      return;
    }
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp" && e.key !== "Home" && e.key !== "End") return;
    const items = focusablesIn(panel.current);
    if (items.length === 0) return;
    const at = items.indexOf(document.activeElement as HTMLElement);
    let next = 0;
    if (e.key === "End") next = items.length - 1;
    else if (e.key === "ArrowDown") next = at < 0 ? 0 : (at + 1) % items.length;
    else if (e.key === "ArrowUp") next = at <= 0 ? items.length - 1 : at - 1;
    e.preventDefault();
    items[next].focus();
  };
  return (
    <div
      ref={wrap}
      style={{ position: "relative", display: "inline-flex" }}
      onKeyDown={onKeyDown}
      onBlur={(e) => {
        // Tab (or a click) that leaves the menu closes it; focus goes where the member sent it.
        const to = e.relatedTarget as Node | null;
        if (open && to && wrap.current && !wrap.current.contains(to)) setOpen(false);
      }}
    >
      <button
        ref={trigger}
        type="button"
        data-testid="chat-menu"
        className="mono"
        aria-expanded={open}
        aria-controls={id}
        aria-label={label}
        title={label}
        onClick={() => setOpen((o) => !o)}
        style={{ fontSize: 13, lineHeight: 1, color: "var(--tx-2)", background: open ? "var(--srf-2)" : "transparent", border: "1px solid var(--line-1)", borderRadius: 999, padding: "2px 9px 4px", cursor: "pointer" }}
      >
        <span aria-hidden>⋯</span>
      </button>
      <div
        ref={panel}
        id={id}
        role="group"
        aria-label={label}
        data-testid="chat-menu-panel"
        hidden={!open}
        style={{ position: "absolute", right: 0, top: "calc(100% + 6px)", zIndex: CHAT_MENU_Z, width: 300, maxWidth: "80vw", padding: 10, display: open ? "flex" : "none", flexDirection: "column", gap: 8, background: "var(--bg-1)", border: "1px solid var(--line-1)", borderRadius: 10, boxShadow: "0 8px 24px rgba(0,0,0,.18)" }}
      >
        {children(close)}
      </div>
    </div>
  );
}

/** One row of the menu: a full-width quiet button with an optional hint on the right. */
export function ChatMenuItem({ hint, children, ...rest }: { hint?: ReactNode; children: ReactNode } & React.ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button
      type="button"
      className="btn btn-ghost btn-sm"
      {...rest}
      style={{ width: "100%", justifyContent: "space-between", display: "flex", alignItems: "center", gap: 8, textAlign: "left", ...(rest.style ?? {}) }}
    >
      <span>{children}</span>
      {hint !== undefined && (
        <span className="mono" aria-hidden style={{ fontSize: 10, color: "var(--tx-3)" }}>
          {hint}
        </span>
      )}
    </button>
  );
}
