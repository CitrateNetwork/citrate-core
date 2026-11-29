// L4-WP11 (F-16): one message that fails to render never breaks the thread. The boundary shows a
// fixed sentence and a Copy text button for the raw text, logs nothing of the content, and tries
// again when the raw text changes.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { MessageBoundary, MESSAGE_FAILED } from "./MessageBoundary";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function Boom({ text }: { text: string }) {
  if (text.includes("boom")) throw new Error("render failed");
  return <span data-testid="ok">{text}</span>;
}

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host, { onCaughtError: () => {} });
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  vi.unstubAllGlobals();
});

describe("MessageBoundary", () => {
  it("renders_fallback_with_copy_on_throw", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    const raw = "a secret boom message";
    await act(async () => root.render(<MessageBoundary raw={raw}><Boom text={raw} /></MessageBoundary>));
    const box = host.querySelector("[data-testid=message-boundary]") as HTMLElement;
    expect(box.textContent).toContain(MESSAGE_FAILED);
    expect(MESSAGE_FAILED).toBe("This message could not be shown. Its text is kept.");
    // The raw text is not shown, and nothing the boundary logs carries it.
    expect(box.textContent).not.toContain("secret");
    expect(JSON.stringify(log.mock.calls)).not.toContain("secret");
    const copy = [...box.querySelectorAll("button")].find((b) => b.textContent === "Copy text") as HTMLButtonElement;
    await act(async () => copy.click());
    expect(writeText).toHaveBeenCalledWith(raw);
  });

  it("resets_when_raw_changes", async () => {
    await act(async () => root.render(<MessageBoundary raw="boom"><Boom text="boom" /></MessageBoundary>));
    expect(host.querySelector("[data-testid=message-boundary]")).not.toBeNull();
    await act(async () => root.render(<MessageBoundary raw="fine now"><Boom text="fine now" /></MessageBoundary>));
    expect(host.querySelector("[data-testid=message-boundary]")).toBeNull();
    expect(host.querySelector("[data-testid=ok]")?.textContent).toBe("fine now");
  });
});
