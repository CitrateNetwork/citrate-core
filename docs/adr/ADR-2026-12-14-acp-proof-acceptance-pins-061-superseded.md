---
created: 2026-12-14
branch: feat/062-acp-packaged-acceptance
author: Larry Klosowski
status: accepted
planset: 0.6.2 (finding F-26, inventory row A-03: packaged ACP acceptance)
---

# ADR 2026-12-14: the "pins 0.6.0 as to" and "pins 0.5.9 as from" acceptance tests superseded by 0.6.1 and 0.6.0

## Context

`scripts/ci/linux-native-acceptance/pins.txt` names the release packaged acceptance tests as "to".
`--check-pins` refuses a "to" that is not the release the live feed serves. 0.6.1 has been the live
feed's release since 2026-12-14, so the committed pins (0.6.0) now fail that check on every change
under the acceptance paths. 0.6.1 is also the first release that bundles goose and Codex, which the
packaged ACP scenario (`--acp`) needs.

Two tests in `scripts/ci/linux-native-acceptance/pins.test.mjs` assert the pinned rows by value and
carry the version in their names. With "to" at 0.6.1 and "from" at 0.6.0, the name and the
assertion of each are wrong, so neither can be kept. This follows
ADR-2026-12-13-l0-wp24x-acceptance-pins-060-superseded.md, the same step one release earlier.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down; the PR removes two tests and adds two in their place, plus the tests of
`acp.test.mjs`.

Removed tests, and what replaces each (same file):

- `pins 0.6.0, the release members run today, as "to" on both arches and both kinds` (in the
  source, `pins 0.6.0, the release members run today, as \"to\" on both arches and both kinds`)
  is replaced by
  `pins 0.6.1, the release members run today, as "to" on both arches and both kinds`.
- `pins 0.5.9, the release members updated over, as "from" on both arches and both kinds` (in the
  source, `pins 0.5.9, the release members updated over, as \"from\" on both arches and both kinds`)
  is replaced by
  `pins 0.6.0, the release members updated over, as "from" on both arches and both kinds`.

The existing test `commits the updater signature of every CDN row, naming that file` now covers the
four new `sigs/v0.6.1/` files and the 0.6.0 "from" rows.

## Consequences

- "to" = 0.6.1 from `downloads/updater/v0.6.1/`, with the live feed's signatures committed under
  `sigs/v0.6.1/`. All four files verify against the updater key `src-tauri/tauri.conf.json` pins
  (key id 8EC382DD107F08C5; prehashed Ed25519, and the signed trusted comment names the file).
- "from" = 0.6.0 from `downloads/updater/v0.6.0/` (signatures already committed): the
  pinned-release job now updates 0.6.0 to 0.6.1, the path members took.
- `sigs/v0.5.9/` stays: other tests in `pins.test.mjs` read a real signature from it.
- A later release needs the same step. A version-free form of these two tests would end the
  repeat; it is left for the lane that owns the acceptance pins.
