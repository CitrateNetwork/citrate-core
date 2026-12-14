---
created: 2026-12-13
branch: feat/v60-l0-wp24x-acceptance-pins-060
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (LQ-WP15 packaged acceptance; 0.6.1 prep, lead request 2026-12-13)
---

# ADR 2026-12-13: the "pins 0.5.9 as to" acceptance test superseded by 0.6.0

## Context

`scripts/ci/linux-native-acceptance/pins.txt` names the release packaged acceptance tests as "to".
`--check-pins` refuses a "to" that is not the release the live feed serves. 0.6.0 has been the live
feed's release since 2026-12-13T04:12Z, so the committed pins (0.5.9) now fail that check. The 0.6.1
update path starts from 0.6.0.

The test `pins 0.5.9, the release members run today, as "to" on both arches and both kinds`
(scripts/ci/linux-native-acceptance/pins.test.mjs) asserts the four 0.5.9 rows by value. With the
"to" pin at 0.6.0, its name and its assertion are both wrong, so it cannot be kept.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down; the PR removes one test and adds two.

Removed test, and what replaces it (same file):

- `pins 0.5.9, the release members run today, as "to" on both arches and both kinds` (in the
  source, `pins 0.5.9, the release members run today, as \"to\" on both arches and both kinds`)
  is replaced by:
  - `pins 0.6.0, the release members run today, as "to" on both arches and both kinds`;
  - `pins 0.5.9, the release members updated over, as "from" on both arches and both kinds`.

The existing test `commits the updater signature of every CDN row, naming that file` now covers the
four new `sigs/v0.6.0/` files and the 0.5.9 "from" rows.

## Consequences

- "to" = 0.6.0 from `downloads/updater/v0.6.0/`, with the live feed's signatures committed under
  `sigs/v0.6.0/`. All four files verify against the updater key `src-tauri/tauri.conf.json` pins
  (key id 8EC382DD107F08C5; prehashed Ed25519, and the signed trusted comment names the file).
- "from" = 0.5.9 from `downloads/updater/v0.5.9/` (signatures already committed): the pinned-release
  job now updates 0.5.9 to 0.6.0, the path members took. It was 0.4.1 from its GitHub release.
- The branch-build update job reads the live feed itself (`fetch-feed-release.sh`), so it already
  starts from 0.6.0; this change does not touch it.
