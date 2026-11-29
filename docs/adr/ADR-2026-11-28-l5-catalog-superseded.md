---
created: 2026-11-28
branch: docs/adr-2026-11-28-l5-catalog-superseded
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (lanes/L5_MODELS_MULTIMODAL_LORA.md WP01, WP03)
---

# ADR 2026-11-28: L5-CATALOG tests superseded by L5-WP03

## Context

L5-CATALOG (`src-tauri/src/lanes/l5/characterization/catalog_today_tests.rs`, L5-WP01, #812)
pinned the Models screen catalog as it was at a826e441:

- E3: Hugging Face search and download-by-id resolved a repo at `main`, not at a commit, so an
  upstream re-upload turned a download into a checksum mismatch (the failure #767 fixed for the
  onboarding pins only);
- E4: every `.gguf` with an LFS oid was listed as a model, including the vision/audio projector
  (`mmproj-*`) and the draft model (`mtp-*`).

Its registry row (`ci/characterization.d/l5.json`) names L5-WP03 as the work package allowed to
supersede it. L5-WP03 (branch `feat/v60-l5-wp03-hf-inspect`) pins catalog resolution to the
repo's 40-hex commit sha and offers only weights as models, with projectors and draft models
attached to them as companions.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down; L5-WP03 adds more tests than it renames.

Removed (renamed) tests, and what replaces each, in the same module (`lq_l5_catalog`, suite
L5-CATALOG). The file is renamed with them, from `catalog_today_tests.rs` to
`catalog_commit_tests.rs` (both under `src-tauri/src/lanes/l5/characterization/`):

- `catalog_resolves_at_main_today` is replaced by `catalog_resolves_at_the_commit_sha`. Same
  fixture (the `ggml-org/gemma-4-E4B-it-GGUF` tree at 8903cb40); search and download-by-id now
  read the repo's commit sha first, list the tree at that commit, and the descriptor's revision
  and download URL name the commit. An id without `@<commit>` still resolves (back-compat for
  resume markers), at the commit the repo reports now.
- `catalog_lists_mmproj_as_a_model_today` is replaced by
  `search_offers_only_weights_and_attaches_companions`. Same fixture; the weights are the only
  model offered, the mmproj and the draft model are listed as its companions with their real
  sizes and hashes, and neither is ever a descriptor of its own.

The old names would now state something false (the catalog no longer resolves at `main`, and no
longer lists the projector as a model), so the names change rather than the assertions being kept
under a misleading name.

## Consequences

`lq / ratchet` reads two things on the L5-WP03 PR, and both are required: the `ratchet-adr` label,
and the path `docs/adr/ADR-2026-11-28-l5-catalog-superseded.md` written in the PR body. The
L5-CATALOG suite keeps its id and module; its `files`, `tests` and `pins` entries in
`ci/characterization.d/l5.json` change in the L5-WP03 PR to the renamed file and the two names
above.
