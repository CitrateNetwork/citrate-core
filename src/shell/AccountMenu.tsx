// =====================================================================
// citrate-core: the account menu in the shell header (L3-WP10 step 2, L3-WP11 step 2).
//
// Who is signed in (store.identity(): the session's name and email, never the sim persona when
// signed in), the high-control toggle (./highControlToggle.tsx) and Log out (L3-WP02
// LogoutButton, data source store.authLogout). A disclosure, not an ARIA menu: the button says
// whether the panel is open; Escape or a click outside closes it and focus goes back to the button.
// 0.6.4 (lane UX-DECLUTTER-064): the shell header passes the node sync chip and the setup pill as
// children; they show under the member's name, so the header itself stays quiet.
// =====================================================================
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import type { AppState } from "./state";
import type { Store } from "./store";
import { OrchardPicture, PicturePicker } from "../components/OrchardPicture";
import { pictureKey } from "./orchardPreferences";
import { HighControlToggle } from "./highControlToggle";
import { LogoutButton } from "./session/LogoutButton";

/** Below every scrim (ceremonies, wallet review, update and network gates start at 50), so an open
 *  menu never sits on top of a signing review. */
export const HEADER_PANEL_Z = 40;

export type AccountMenuStore = Pick<Store, "identity" | "authLogout" | "setState" | "save">;

export function AccountMenu({ store, s, children }: { store: AccountMenuStore; s: AppState; children?: ReactNode }) {
  const [open, setOpen] = useState(false);
  const id = useId();
  const trigger = useRef<HTMLButtonElement | null>(null);
  const wrap = useRef<HTMLDivElement | null>(null);
  const P = store.identity();
  const portrait = pictureKey(s.signedIn ? s.authSub : null, ["account"]);
  const close = (refocus: boolean) => {
    setOpen(false);
    if (refocus) trigger.current?.focus();
  };
  useEffect(() => {
    if (!open) return;
    const outside = (e: MouseEvent) => {
      if (wrap.current && !wrap.current.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", outside);
    return () => document.removeEventListener("mousedown", outside);
  }, [open]);
  return (
    <div
      ref={wrap}
      style={{ position: "relative" }}
      onKeyDown={(e) => {
        if (e.key === "Escape" && open) {
          e.stopPropagation();
          close(true);
        }
      }}
    >
      <button
        ref={trigger}
        type="button"
        className="btn btn-ghost btn-sm"
        aria-expanded={open}
        aria-controls={id}
        aria-label={`Account: ${P.name}`}
        onClick={() => setOpen((o) => !o)}
        style={{ borderRadius: 999, minWidth: 28, padding: "3px 8px" }}
      >
        <OrchardPicture scope={portrait} size={22}>{P.initials}</OrchardPicture>
      </button>
      {open && (
        <div
          id={id}
          role="group"
          aria-label="Account"
          style={{ position: "absolute", right: 0, top: "calc(100% + 6px)", zIndex: HEADER_PANEL_Z, width: 280, maxHeight: portrait ? "calc(100vh - 90px)" : undefined, overflowY: portrait ? "auto" : undefined, padding: 14, display: "flex", flexDirection: "column", gap: 12, background: "var(--bg-1)", border: "1px solid var(--line-1)", borderRadius: 10, boxShadow: "0 8px 24px rgba(0,0,0,.18)" }}
        >
          <div style={{ display: "flex", flexDirection: "column", gap: 2 }}>
            <span style={{ fontSize: 13, fontWeight: 500 }}>{P.name}</span>
            {P.email && <span style={{ fontSize: 12, color: "var(--tx-2)" }}>{P.email}</span>}
          </div>
          {children && (
            <div data-testid="account-menu-status" style={{ display: "flex", flexWrap: "wrap", alignItems: "center", gap: 6 }}>
              {children}
            </div>
          )}
          <PicturePicker scope={portrait} label="My local picture" />
          <HighControlToggle compact />
          <LogoutButton store={store} s={s} placement="app" />
        </div>
      )}
    </div>
  );
}
