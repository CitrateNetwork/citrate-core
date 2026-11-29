// L5-WP04: the Settings local model card names the onboarding model's licence and links it.
// Data source: the Gemma 4 pins (src/shell/localModels.ts, checked against src-tauri/src/model.rs)
// and the licence notice src-tauri/licenses/gemma-4.LICENSE, which this test reads.
import { describe, it, expect } from "vitest";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { renderToStaticMarkup } from "react-dom/server";
import { LocalModelCard } from "../surfaces/Models";
import { LOCAL_MODELS } from "../shell/localModels";
import { freshState } from "../shell/state";
import type { Store } from "../shell/store";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

describe("L5-WP04 local model card licence", () => {
  it("shows Apache-2.0 with the Gemma 4 licence link for both pinned models", () => {
    const notice = readFileSync(join(ROOT, "src-tauri/licenses/gemma-4.LICENSE"), "utf8");
    for (const choice of ["default", "small"] as const) {
      const m = LOCAL_MODELS[choice];
      expect(m.license.spdx).toBe("Apache-2.0");
      expect(notice).toContain(m.license.url);
      const html = renderToStaticMarkup(<LocalModelCard store={{} as unknown as Store} s={{ ...freshState("p1"), modelChoice: choice }} />);
      expect(html).toContain("Apache-2.0");
      expect(html).toContain(`href="${m.license.url}"`);
      expect(html).toContain('data-testid="models-local-model-license"');
    }
  });
});
