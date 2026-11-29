---
created: 2026-11-29T17:25:00Z
branch: feat/v60-l9-wp14-groups-history-golden
author: Larry Klosowski
status: active
---

# Golden: group chat history, seal format v1 (L9-WP14)

Written once, on 2026-11-29, by the shipped store `src-tauri/src/lanes/l4/groups_history.rs`
(L4-WP03a, citrate-core main 4fe97b77) through
`lanes/l9/seal_golden_tests.rs::write_groups_history_v1_golden` (ignored; needs
`CITRATE_WRITE_SEAL_GOLDEN=1`). Never regenerate: the point is that the v1 code wrote it.

| File | What | SHA-256 |
|---|---|---|
| `g-c9a1...d0c5.sealed` | one group's three messages, v1 envelope of `hermes_history::seal_in` (ML-KEM-768, HKDF-SHA-256, AES-256-GCM) under magic `CITRGHS\0`, HKDF info `citrate.core.groups-history.kek.v1`, key generation 1 | `d8aeaaff3b1bdd7b14b3410c71e39b45ba39c6afec51214f8af324af2c781382` |
| `keyring-record.hex` | the `HHK1` keyring record (key generation 1, one 64-byte ML-KEM-768 seed) the store minted for this fixture | `8eca8557cdc09dd4ae40f6a03e8b1a23707f76b390dd77130eda0345223472b0` |

The key is a test key minted for this fixture and protects nothing else. The expected
messages are `golden_messages()` in the test file.

Read by `lanes/l9/seal_golden_tests.rs` (opens, v1 header, tamper, group binding). When
`pqc_seal` replaces the envelope (WP13, WP14), these tests must pass unchanged.
