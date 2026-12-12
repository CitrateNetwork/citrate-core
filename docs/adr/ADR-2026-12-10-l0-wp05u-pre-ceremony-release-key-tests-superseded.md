---
created: 2026-12-10
branch: feat/v60-l0-wp05u-pin-soak-release-keys
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (L9-WP18; L0-WP05u seam; SIGNING_AND_REROLL_RUNBOOK_0.6.0 section 7; owner decision 2026-12-07, 0.6.0 enforces dual signatures)
---

# ADR 2026-12-10: the two pre-ceremony release-key tests superseded by the soak sitting's pins

## Context

L9-WP18 / L0-WP05u (#1574) shipped `src-tauri/src/lanes/l9/pq_release_keys.json` empty, with two
tests that stated the pre-ceremony behaviour: no release key is pinned, and a download stages as
`notPinned` whatever the feed says. Both were written to be replaced by the pinning PR (their own
comments say so).

The soak key sitting (2026-12-10, `ceremony_kind` soak; outputs file POST-import sha256
baeb62b99b77c92d78b72b88ea59296efe4f9664bd98d937ef21bcc4159c81af) minted the updater and catalog
keys. #1671 pins them (`release.core_pq_release_keys`, byte-for-byte). From that build on, the two
pre-ceremony statements are false.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down: two tests are removed and two are added in the same file
(`src-tauri/src/lanes/l9/update_commands_tests.rs`).

Removed tests, and what replaces each:

- `no_release_keys_are_pinned_before_the_ceremony` is replaced by
  `the_soak_sitting_release_keys_are_pinned`: both roles are pinned, the SHA-256 of each pinned key
  (updater and catalog, Ed25519 and ML-DSA-65) equals the sitting's public half, and the updater and
  catalog keys are separate (`keys_are_separate`).
- `before_the_ceremony_a_download_stages_as_not_pinned_whatever_the_feed_says` is replaced by
  `with_the_pinned_keys_a_download_or_catalog_without_its_pq_half_is_refused`: with the compiled-in
  keys, a feed entry without its `pq` object is refused ("pq signature missing"), and so is a
  catalog without its detached pq object. There is no minisign-only path.

The unpinned behaviour itself stays covered by tests that pass `None` explicitly
(`update_gate_tests::before_keys_are_pinned_the_gate_is_todays_behaviour`,
`update_pq_sig_tests`, `catalog_pq_sig_tests`) and, for the Store, by
`store_catalog_tests::before_catalog_keys_are_pinned_no_pq_object_is_fetched`, which now drives
the unpinned case through the test seam (`TEST_PQ_KEYS` = `None`) instead of the build's file.

## Consequences

- A build with these pins installs only updates, Store catalogs and component manifests that carry
  a PQ half verifying under the soak keys. The soak-signed `.pq.json` objects must be published
  before any build cut from a main containing #1671 reaches a tester (lead: #1671 is held until then).
- The pins are soak keys. The final ceremony needs a new pin PR and an app release; this ADR's tests
  are replaced again then.
- Still owed (owner-only signing): a both-halves test vector signed with the soak updater and
  catalog keys, so a test can verify a real signature under the pinned keys.
