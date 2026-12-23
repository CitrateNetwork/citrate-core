// created: 2026-11-29 | branch: feat/v60-l0-wp01-ci-no-cargo-darwin
// author: Larry Klosowski (CI-health lane; Claude Opus 5.5)
// status: active
//
// Owner hard rule: cargo never runs on the Mac (build/test/check/clippy/metadata alike); it runs
// on the Linux build hosts and in GitHub CI. The local-CI gate (citrate-labs scripts/local_ci.py)
// refuses cargo on darwin; tests that spawn cargo themselves use this helper, so a vitest run on
// the Mac skips them by name instead of starting cargo. There is deliberately no override on
// darwin.

export const CARGO_HOST_ONLY_REASON = "cargo on macOS is disallowed by owner rule; cargo runs on build hosts only";

/** Whether a test may start cargo on this platform (false on darwin). */
export function cargoAllowedHere(platform = process.platform) {
  return platform !== "darwin";
}
