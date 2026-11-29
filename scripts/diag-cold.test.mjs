// @vitest-environment node
// DIAG ONLY (never merged): the .deb case before/after the ar warm-up, each round on a dropped page cache.
import { it } from "vitest";
import { spawnSync } from "node:child_process";
const sh = (c) => spawnSync("bash", ["-c", c], { encoding: "utf8" });
it("DIAG cold-cache rounds", () => {
  for (let i = 0; i < 12; i++) {
    for (const which of ["before", "after"]) {
      sh("sync; echo 3 | sudo tee /proc/sys/vm/drop_caches >/dev/null");
      const t0 = Date.now();
      const r = spawnSync("npx", ["vitest", "run", `scripts/diag-${which}.test.mjs`, "-t", "deb is unpacked", "--reporter=verbose"], { encoding: "utf8", env: { ...process.env, DIAG_RUN: "1" } });
      const line = (r.stdout.replace(/\x1b\[[0-9;]*m/g, "").match(/.*deb is unpacked.*/) || ["?"])[0].trim();
      console.log(`DIAGROUND ${i} ${which} exit=${r.status} wall=${Date.now() - t0}ms :: ${line}`);
    }
  }
}, 3_600_000);
