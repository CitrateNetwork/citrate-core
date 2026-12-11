// L3-WP01 part b (AR-E4.1, F-11): a member persisted mid-wizard on 0.5.9 (stage s2..s7) lands in
// the app after sign-in, with the same onboarding state (the setup cards read it), and a checkout
// that was in progress is still settled from the chain at launch. Red first: written before
// stageMigration.ts.
// Data source (Rule 7): the persisted app state (localStorage, loadState); the launch re-check
// reads the chain grant (settleS3IfAlreadyGranted, unchanged). The loadState / store.start hooks
// that call these are L0 lines (this seam), tested end to end below.
import { describe, expect, it } from "vitest";
import { launchS3Recheck, migrateLegacyStage } from "./stageMigration";
import { STORAGE_KEY, loadState } from "../../shell/state";

describe("L3-WP01b: the persisted wizard stage", () => {
  it("legacy_s2_to_s7_map_to_done", () => {
    for (const stage of ["s2", "s3", "s4", "s5", "s6", "s7"] as const) {
      expect(migrateLegacyStage({ stage }).stage, stage).toBe("done");
    }
  });

  it("s0_s1_done_and_absent_are_unchanged", () => {
    for (const stage of ["s0", "s1", "done"] as const) expect(migrateLegacyStage({ stage }).stage).toBe(stage);
    expect(migrateLegacyStage({})).toEqual({});
    // A value that is not a known stage is left for loadState's own checks.
    expect(migrateLegacyStage({ stage: "s9" as never }).stage).toBe("s9");
  });

  it("migration_keeps_s2_s3_s5_fields", () => {
    const saved = { stage: "s3" as const, s2: "verified" as const, s3: "paying" as const, s5: "settling" as const, s5n: 12, hasGrant: false };
    const out = migrateLegacyStage(saved);
    expect(out).toEqual({ ...saved, stage: "done" });
    // The input is not changed in place.
    expect(saved.stage).toBe("s3");
  });

  it("settle_s3_if_granted_runs_for_a_migrated_checkout", () => {
    // Before: only on stage s3. A migrated member is on "done", so a checkout in progress
    // (s3 "paying") must still be re-checked from the chain at launch.
    expect(launchS3Recheck({ stage: "s3", s3: "idle" })).toBe(true);
    expect(launchS3Recheck({ stage: "done", s3: "paying" })).toBe(true);
    expect(launchS3Recheck(migrateLegacyStage({ stage: "s3", s3: "paying" }) as { stage: "done"; s3: "paying" })).toBe(true);
    // Nothing to settle: never started, or already settled.
    expect(launchS3Recheck({ stage: "done", s3: "idle" })).toBe(false);
    expect(launchS3Recheck({ stage: "done", s3: "settled" })).toBe(false);
  });

  it("a_0_5_9_member_saved_on_s3_paying_loads_into_the_app_with_the_checkout_kept", () => {
    localStorage.setItem(STORAGE_KEY, JSON.stringify({ stage: "s3", s3: "paying", s2: "verified" }));
    try {
      const s = loadState();
      expect(s.stage).toBe("done");
      expect(s.s3).toBe("paying");
      expect(s.s2).toBe("verified");
      expect(launchS3Recheck(s)).toBe(true);
    } finally {
      localStorage.removeItem(STORAGE_KEY);
    }
  });
});
