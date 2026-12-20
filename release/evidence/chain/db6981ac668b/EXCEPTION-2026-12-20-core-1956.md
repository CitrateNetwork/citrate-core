---
created: 2026-12-20
branch: feat/v60-lq-wp22e-db6981ac-evidence-1956
author: Larry Klosowski
status: active
---

# Chain evidence exception, 2026-12-20: citrate-core#1956 on citrate-chain db6981ac

This note adds to `EXCEPTION.md` in this directory (2026-12-11, citrate-core#1654). That file is
not edited.

citrate-core#1956 (L0-WP36, TOK1B producer enrollment) changes a class C path,
`src-tauri/src/node.rs`: `node_start` now passes the member's post-quantum account as the node's
coinbase on a TOK1B network, and the mining gate receives the node's proposer key. The node rev it
ships is unchanged (`db6981ac668b3235fa982be22d0b082db23b617d`). `lq / chain-touch` asks for the
five records in this directory.

**Owner decision, 2026-12-20** (relayed by the 0.6.4 lead): #1956 gets the same chain-touch
exception as #1654 and #1741 for the records today's tools cannot produce. The owner merges #1956
on GitHub himself.

| Required record | State for #1956 | Substitute or source |
|---|---|---|
| `agreement-x86_64.json` | present (this PR) | the `lq / chain-agreement` x86_64 leg's own output for #1956 head 5a9e75dc, run https://github.com/CitrateNetwork/citrate-core/actions/runs/50590862427 (artifact `lq-agreement-x86_64`), copied unchanged: agreement with the TOK1B network to height 5070, wrong genesis refused at the endpoint and the node |
| `agreement-aarch64.json` | present (this PR) | the aarch64 leg of the same run (artifact `lq-agreement-aarch64`), to height 5090 |
| `source-fingerprint.json` | exception | `scripts/ci/lq/consensus-source-fingerprint.py --chain <citrate-chain> --rev db6981ac668b...` still exits 1 on 2026-12-20: `third_party/plonky3/field/Cargo.toml depends on paste`, refused by design (issue #1695). Substitute: both agreement legs report consensus fingerprint `0x0f70712e2d86452ffa71f2668c99c07b`; the x86_64 leg's node sha256 `aa0fc50d717d6ba09bb70f978270eb9ff8d11b672554621bd5547085b9493ddc` is the value `EXCEPTION.md` records for this rev (the aarch64 leg's node is `cf81835316891d1afe060b8b6ae3d45dad66c36f76ce501207c762707a89184a`) |
| `bench.md`, `bench.json` | exception | the Rule 6 ratchet session against the base rev has not run for this rev (issue #1695). #1956 does not change the node binary or its arguments beyond the coinbase value |
| consensus review | done | Matr0xshka APPROVE on #1956 head 4c6d44e7 (review 6429229014, after these two files were reverted from #1956) and on 74d80488 (6428795372), and on the earlier heads aea7145c (6428718434) and 5a9e75dc (6428758056) |

`lq / chain-agreement` was green on #1956 heads 5a9e75dc and 74d80488. The agreement records were
first committed on #1956 (74d80488). They live under the LQ lane's path, so they land here instead
and #1956 takes them from main.

Recompute the agreement records: re-run `lq / chain-agreement` (`.github/workflows/lq-chain-agreement.yml`)
on a head that ships this rev.
