---
created: 2026-12-11T23:30:00Z
branch: feat/v60-l0-wp09r-network-cut
author: Larry Klosowski
status: active
---

# Chain evidence exception: citrate-chain db6981ac (TOK1B network cut)

citrate-core#1654 pins citrate-chain `db6981ac668b3235fa982be22d0b082db23b617d` (chain#653, the
TOK1B network cut). `lq / chain-touch` requires five records in this directory
(`release/chain-touch.json` evidence.required). Three of them cannot be produced with today's
tools, and the owner granted an exception for them on 2026-12-11 (go-day sprint brief,
SPRINT_2026-12-11_GO, owner entry "core #1654 chain-touch"). Follow-up to fix the tools:
https://github.com/CitrateNetwork/citrate-core/issues/1695.

No record is written under a required file name: `lq / chain-touch` recomputes
`source-fingerprint.json` with the default branch's tool and re-checks `bench.json` with
`bench-ratchet.py`, and every record here is a run, never typed by hand (README.md). The check
therefore stays red on these items until the tools land; the exception is applied at merge.

| Required record | Why it cannot be produced today | Substitute evidence |
|---|---|---|
| `source-fingerprint.json` | `scripts/ci/lq/consensus-source-fingerprint.py` refuses the rev: the vendored `third_party/plonky3/field` depends on `paste`, which the include lint refuses by design. | REVIEWER-C4 class C review of chain#653, review 6304058212. |
| `agreement-x86_64.json`, `agreement-aarch64.json` | `scripts/ci/lq/chain-agreement.mjs` is hard-wired to the r1007 identity and refuses a profile change; a bounded run needs more than 5000 blocks. | The soak fleet: 11 nodes (prod-1..7, boot-1..3, rpc-1) run the Linux x86_64 bytes of this rev (sha256 `aa0fc50d717d6ba09bb70f978270eb9ff8d11b672554621bd5547085b9493ddc`), log consensus fingerprint `0x0f70712e2d86452ffa71f2668c99c07b` and serve block 0 `0xe369690404ecbcaeeeca7e9706ee0398e25c8d35e49c9752ff3fa94fdcdff82e` (rpc.citrate.ai: chainId 0x9d0c, same block 0). |
| `bench.md`, `bench.json` | The Rule 6 ratchet needs a run against the base rev; it runs at go-day J6 after block 5000. | The D2 build check: `consensus --json` of this rev's Linux x86_64 builds on citrate-core-linux-build and citrate-core-linux-build-2 give the same fingerprint `0x0f70712e2d86452ffa71f2668c99c07b` (git_sha db6981ac668b, git_dirty false). |

The contract citation for this rev is in `release/evidence/chain/contracts-source.json` (tag
`v060-contracts-freeze` on citrate-chain, which peels to this commit).
