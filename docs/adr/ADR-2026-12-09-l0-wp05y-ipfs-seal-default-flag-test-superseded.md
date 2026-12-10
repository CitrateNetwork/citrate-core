---
created: 2026-12-09
branch: feat/v60-l0-wp05y-ipfs-seal-choice
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (lanes/L9_CRYPTO_PQC.md L9-WP15 part 2; owner round 8, 2026-12-09)
---

# ADR 2026-12-09: the "IPFS seal flag is on only for 1" test superseded by the sealed default

## Context

L9-WP15 part 2 (#1582) added sealing of private IPFS objects behind an opt-in flag:
`CITRATE_IPFS_SEAL_PRIVATE=1` turned sealing on, and anything else (including unset) left files
in the clear. The test `the_flag_is_on_only_for_1` (src-tauri/src/lanes/l9/ipfs_seal_tests.rs)
pinned that opt-in rule.

Owner round 8 (2026-12-09) made the seal ON by default in the soak release. REVIEWER-T's review of
#1633 then made it a per-call choice: the Files tab is sealed by default, and a group share adds
in the clear so the other members can read it (follow-up: #1634, group shares sealed to the
members' ML-KEM keys). The old test's assertion, "unset means not sealed", is now the opposite of
the rule, so it cannot be kept under its name or its assertion.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down; the PR adds 7 Rust tests and 1 vitest file (5 tests) and removes one.

Removed test, and what replaces it:

- `the_flag_is_on_only_for_1` (src-tauri/src/lanes/l9/ipfs_seal_tests.rs) is replaced, in the
  same file, by:
  - `the_default_is_sealed`: no setting at all seals;
  - `only_an_exact_0_turns_sealing_off`: only an exact `0` turns sealing off; empty, `1`, typos
    and other values keep it on (fail closed);
  - `the_default_path_round_trips_a_file_through_seal_and_open`: the default path seals a 70 KB
    file and an empty file and opens both back to the same bytes, with no plaintext stored;
  - `an_add_without_the_argument_is_sealed`, `a_private_add_is_sealed_unless_the_override_is_0`,
    `a_group_share_add_is_never_sealed`, and
    `storage_add_takes_the_choice_and_decides_through_seal_for_add`: the per-call choice.
- `src/shell/slices/storageSealChoice.test.ts` pins the TypeScript side: the bridge passes the
  choice through, the Files tab adds privately, a group share adds in the clear, and the share
  sheet says plainly that shared files are readable by anyone with the link.

## Consequences

- Files added through Node › Storage › Files are sealed to this device by default; their CIDs open
  only on this device until linked-device key sharing exists.
- A group share is readable by anyone with its CID until #1634 lands; the share sheet says so.
- `CITRATE_IPFS_SEAL_PRIVATE=0` is the only way to add a Files-tab file in the clear, and it is
  announced on stderr.
