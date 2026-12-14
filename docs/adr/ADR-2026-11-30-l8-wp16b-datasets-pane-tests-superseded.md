---
created: 2026-11-30
branch: feat/v60-l8-wp16b-datasets-live-copy
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (lanes/L8_TRAIN_TOGETHER.md L8-WP16, acceptance: zero FL "not in this build" strings outside the money surfaces)
---

# ADR 2026-11-30: the two Datasets pane tests that pinned "not in this build" superseded

## Context

`src/fl/Datasets.tsx` still said cleaning with Hermes and the PII scan before publishing were "not
in this build". Both are live: `fl_dataset_clean_propose` (a HIC-1 diff card over core's
`fl_dataset_clean_preview` / `fl_dataset_clean_apply`, L8-WP09) and `fl_dataset_publish_propose`
behind core's gate (`fl_dataset_publish_preview`: every source's license and the PII scan of
exactly those rows). Two tests in `src/fl/datasets.test.tsx` pinned the old text, and their names
said so. L8-WP16b (#1500) changes the panes to say how to do it through Hermes and what is
checked, and replaces the two tests with stricter ones.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down: two tests are removed and two are added in the same file.

Removed test, and what replaces it:

- `Not deployed: publishing waits for DatasetRegistry, and there is no publish button` is replaced
  by `Publish goes through Hermes after core's license and PII checks; DatasetRegistry state is
  named; no button here`. It still asserts the DatasetRegistry state line ("Not available yet on
  this network") and that there is no "Sign and publish" button, and adds that the pane says how
  publishing runs (ask Hermes), that it scans exactly those rows for private information, and
  that "not in this build" is absent.
- `Clean with Hermes says it is not in this build` is replaced by `Clean with Hermes: each change
  is a diff card you accept or reject`. It asserts the pane says to ask Hermes, that each change
  is accepted or rejected, and that "not in this build" is absent.

## Consequences

The Datasets panes no longer claim a live feature is missing. A later change that brings the old
wording back fails both new tests.
