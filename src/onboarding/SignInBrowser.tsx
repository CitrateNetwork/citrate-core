import { BRIDGE_MODE } from "../bridge/mode";

// The platform check controls visibility only. The native side decides whether
// the picker exists and which HTTPS handlers can receive its own login request.
function canChooseBrowser(): boolean {
  return BRIDGE_MODE === "tauri" && typeof navigator !== "undefined"
    && /Linux/i.test(navigator.platform || navigator.userAgent || "");
}

export function ChooseBrowser({ onChoose }: { onChoose: () => void }) {
  if (!canChooseBrowser()) return null;
  return <button type="button" className="btn btn-ghost" onClick={onChoose}>Choose a browser</button>;
}

export function BrowserHelp() {
  if (!canChooseBrowser()) return null;
  return (
    <div style={{ fontSize: 13, color: "var(--tx-2)" }}>
      No browser opened? Select Cancel, then Choose a browser.
    </div>
  );
}
