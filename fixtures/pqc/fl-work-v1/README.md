---
created: 2026-11-30T00:43:00Z
branch: feat/v60-l9-wp14c-fl-work
author: Larry Klosowski
status: active
---

# Golden: FL work settings, seal format v1 (L9-WP14)

Written once, on 2026-11-30, by the shipped store `src-tauri/src/fl_work.rs` (its own private copy of
the v1 envelope, unchanged since 0.5.4) through a one-shot writer test (`write_fl_work_v1_golden` on core #1259 at e0a25cb3, removed once
`fl_work` moved onto `pqc_seal`, since the v1 code it called is gone). Never regenerate: the point is
that the v1 code wrote it. `fl_work_v1_golden_cannot_be_regenerated_by_the_current_store` proves the
current store writes only version 2.

| File | What | SHA-256 |
|---|---|---|
| `terms.sealed` | the member's worker terms (`golden_terms()` in the test file), v1: magic `CITRFLW\0`, version 1, key generation 1, ML-KEM-768 + HKDF-SHA-256 (`citrate.core.fl-work.kek.v1`) + AES-256-GCM | `a39d0151d58c37bcb50418ace0687e4556765a718946ee93c6e8df588be29975` |
| `keyring-record.hex` | the `FLW1` keyring record (generation 1, one 64-byte ML-KEM-768 seed) the store minted for this fixture | `ca4e6a93eac693cfd3eb11df42a64a0ee32795656676d6c0089ebb822996db39` |

The key is a test key minted for this fixture and protects nothing else. When `fl_work` moves onto
`pqc_seal`, `golden_fl_work_v1_opens`, `golden_fl_work_v1_header_and_record` and
`golden_fl_work_v1_any_changed_byte_does_not_open` must pass unchanged.
