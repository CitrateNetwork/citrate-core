---
created: 2026-12-14T17:40:50Z
branch: feat/v60-l0-wp30g-acceptance-pins-061
author: Larry Klosowski (@SaulBuilds); written by Claude Fable 5.2 (lane RELEASE-LQ)
status: proposed (accepted when the maintainers approve the PR that adds it)
planset: 2026-11-07-v060 (LQ-WP15 packaged acceptance; 0.6.2 prep)
---

# ADR 2026-12-14: the two version-named acceptance pin tests are replaced by version-free ones

## Context

`scripts/ci/linux-native-acceptance/pins.txt` names the release packaged acceptance tests as "to".
`--check-pins` refuses a "to" that is not the release the live feed serves. 0.6.1 has been the live
feed's release since 2026-12-14, so the committed pins (0.6.0) fail that check, and with it the
`harness self-test` job of every pull request that touches the acceptance paths.

Two tests in `scripts/ci/linux-native-acceptance/pins.test.mjs` assert the pinned versions by value
and carry the version in their names. With "to" at 0.6.1 and "from" at 0.6.0 both names and both
assertions are wrong, so they cannot be kept. The same happened one release ago
(ADR-2026-12-13-l0-wp24x-acceptance-pins-060-superseded.md), and would happen at every release.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down; the PR removes two tests and adds three.

Removed tests (same file), written here as they read and as they are written in the source:

- `pins 0.6.0, the release members run today, as "to" on both arches and both kinds`
  (in the source, `pins 0.6.0, the release members run today, as \"to\" on both arches and both kinds`);
- `pins 0.5.9, the release members updated over, as "from" on both arches and both kinds`
  (in the source, `pins 0.5.9, the release members updated over, as \"from\" on both arches and both kinds`).

They are replaced by three tests that name no version:

- `pins one release as "to" on both arches and both kinds`;
- `pins one earlier release as "from" on both arches and both kinds`;
- `has no row besides the four "to" and the four "from", each with a 64-hex sha256`.

Which release must be "to" is already decided by `--check-pins` against the live feed, and the
bytes by `--verify-pin` against the committed updater signatures. The version-free tests keep the
shape of the file (one "to" release, one earlier "from" release, both arches, both kinds), so the
next release changes `pins.txt` and `sigs/` only and removes no test.

The existing test `commits the updater signature of every CDN row, naming that file` now covers the
four new `sigs/v0.6.1/` files and the 0.6.0 "from" rows.

## Consequences

- "to" = 0.6.1 from `downloads/updater/v0.6.1/`, with the live feed's signatures committed under
  `sigs/v0.6.1/`. All four files verify against the updater key `src-tauri/tauri.conf.json` pins
  (key id 8EC382DD107F08C5; prehashed Ed25519, and the signed trusted comment names the file).
- "from" = 0.6.0 (rows and signatures unchanged from when they were "to"): the pinned-release job
  now updates 0.6.0 to 0.6.1. It was 0.5.9 to 0.6.0.
- `sigs/v0.5.9/` stays: the pin tests use one of its signatures as their real-signature fixture.
- The tests no longer fail when a version in `pins.txt` is wrong for the day; `--check-pins` in
  the `harness self-test` job does, against the live feed.
