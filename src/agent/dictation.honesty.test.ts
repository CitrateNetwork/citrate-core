// L5-WP11 (spec RED `dictation.honesty.test.ts`): the webview's Web Speech recognition is not an
// on-device engine. In Chromium-based webviews (WebView2 on Windows) it sends the audio to the
// browser vendor's speech service, and WebKit's recognition may use the system's server-side
// recognizer. So nothing the member reads may call it on-device; the label names the engine
// actually used. Native capture with a local whisper engine is the rest of WP11.
import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { DICTATION_ENGINE, DICTATION_LABEL, DICTATION_NOTE } from "./dictation";

const here = dirname(fileURLToPath(import.meta.url));
const src = readFileSync(join(here, "dictation.ts"), "utf8");

describe("dictation honesty (L5-WP11)", () => {
  it("no claim that Web Speech dictation is on-device", () => {
    for (const s of [DICTATION_LABEL, DICTATION_NOTE, src]) {
      expect(s.toLowerCase()).not.toMatch(/on-device|on device|locally with no backend/);
    }
  });

  it("the label and note name the engine actually used and where the audio may go", () => {
    expect(DICTATION_ENGINE).toBe("web_speech");
    expect(DICTATION_LABEL).toBe("Dictate (system speech service)");
    expect(DICTATION_NOTE).toContain("speech service");
    expect(DICTATION_NOTE).toMatch(/may send your voice/);
    expect(DICTATION_NOTE).not.toMatch(/—/); // no em-dash in member copy
  });
});
