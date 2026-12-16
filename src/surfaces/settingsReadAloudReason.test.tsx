// L0-WP10g (core #1822): Settings › Personas & voice passes the read-aloud engine's reason to the
// "Read replies aloud" line, and reads it only while that section is open. The engine hook is a
// fixture standing in for `useAppVoiceOutReason` (core `voice_tts_status`), never a real reason
// presented as live (Rule 1).
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { freshState } from "../shell/state";

const NO_SERVICE = "no speech service is installed (install speech-dispatcher to hear replies)";
const asked: boolean[] = [];

beforeEach(() => {
  localStorage.clear();
  asked.length = 0;
  vi.resetModules();
  vi.doMock("../voice/useAppVoices", () => ({
    useAppVoices: () => [],
    useAppVoiceOutReason: (active: boolean) => {
      asked.push(active);
      return active ? NO_SERVICE : null;
    },
  }));
});
afterEach(() => {
  vi.doUnmock("../voice/useAppVoices");
});

async function render(sSec: "personas" | "app"): Promise<string> {
  const { Settings } = await import("./Settings");
  const { store } = await import("../shell/store");
  return renderToStaticMarkup(<Settings store={store} s={{ ...freshState("p1"), stage: "done", sSec }} sections={[sSec]} />);
}

describe("L0-WP10g Settings read-aloud reason", () => {
  it("shows the engine's reason beside Read replies aloud in Personas & voice", async () => {
    const html = await render("personas");
    expect(html).toContain('data-testid="persona-read-aloud"');
    expect(html).toContain('data-testid="persona-read-aloud-unavailable"');
    expect(html).toContain(NO_SERVICE);
    expect(asked).toContain(true);
  });

  it("does not ask for it while another section is open", async () => {
    const html = await render("app");
    expect(html).not.toContain(NO_SERVICE);
    expect(asked.every((a) => a === false)).toBe(true);
  });
});
