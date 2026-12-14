---
created: 2026-11-30T00:45:00Z
branch: feat/v60-l9-wp14-pqc-seal
author: Larry Klosowski
status: active
---

# Golden: group chat history, seal format v2 (L9-WP14)

Written once, on 2026-11-30, by the v2 store (`lanes/l9/pqc_seal.rs`, branch head 464780aa) through
`lanes/l9/seal_golden_tests.rs::write_groups_history_v2_golden` (ignored; needs
`CITRATE_WRITE_SEAL_GOLDEN=1`, refuses when the file exists). Never regenerate: the point is that a
later change to the X-Wing seed derivation or the v2 framing is caught, because every v2 file already
on a member's disk must keep opening.

| File | What | SHA-256 |
|---|---|---|
| `g-c9a1...d0c5.sealed` | the same three messages as the v1 golden, format version 2: magic `CITRGHS\0`, version 2, key generation 1, one CPE-1 object (X-Wing) in the groups-history domain | `ecd51ba3860e07c815cae9fcbcdcc356933a0945a69e4d5ff704ade3347d5d1c` |
| `keyring-record.hex` | the `HHK1` record (generation 1, one 64-byte seed) the store minted for this fixture | `09ec321afec9e56e868b590a0cca98641f8be792677c6d8dc5accce99bae51e3` |
| `x-wing-public-key.sha256` | known answer: SHA-256 of the generation's X-Wing public key derived from that seed (`f385128f...966e`) | `76156fea6dc04f89e48ab16691800fcea20f1e15782da8722f5a6c4592755095` |

The key is a test key minted for this fixture and protects nothing else. Read by
`golden_groups_history_v2_opens` and `golden_groups_history_v2_header_and_x_wing_key`.
