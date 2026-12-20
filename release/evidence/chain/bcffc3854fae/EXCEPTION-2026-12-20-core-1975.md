---
created: 2026-12-20
branch: feat/v60-lq-wp22f-bcffc385-evidence-1975
author: Larry Klosowski
status: active (exception GRANTED by the owner 2026-12-20, in chat to the 0.6.4 lead)
---

# Chain evidence exception, 2026-12-20: citrate-core#1975 on citrate-chain bcffc385

citrate-core#1975 (AR-L0-WP09l; it replaces #1974, which had the same commits) moves the bundled
node to citrate-chain `bcffc3854fae10b282088898933dc57961a3b53d`. That rev is chain#663 (the TOK1B
wrapped membership re-proof rule) plus chain#664 (activation height 870,000, owner decision
2026-12-20). `lq / chain-touch` requires five records in this directory. Two are present. The other
three are covered by the owner's exception below, the same one given to #1654, #1741 and #1956 (`../db6981ac668b/EXCEPTION.md`
and `EXCEPTION-2026-12-20-core-1956.md`; follow-up to fix the tools: issue #1695). Neither file is
edited.

**Owner decision: GRANTED, 2026-12-20** (by the owner, in chat to the 0.6.4 lead, before the merge of #1975): #1975 gets the same chain-touch
exception as #1654, #1741 and #1956 for the records today's tools cannot produce. The lead lifts the
chain-touch, ci and lane-guard requirements for the merge of #1975, restores them, and logs it.

| Required record | State for #1975 | Substitute or source |
|---|---|---|
| `agreement-x86_64.json` | present (this PR) | The `lq / chain-agreement` x86_64 leg's own output for head 773f6e9a (the same head as #1974 and #1975), run https://github.com/CitrateNetwork/citrate-core/actions/runs/50675790819 (artifact `lq-agreement-x86_64`), copied unchanged. Result: agreement to height 5090, node sha256 `35a2f8fd194a0f90d5815ce9329ad8ac1f96743a9287d7774c10da7e03512cee` (the x86_64 bytes #1975 pins), consensus fingerprint `0xac5f5382aa8edc1f408e3d9bd7484628`. |
| `agreement-aarch64.json` | present (this PR) | The aarch64 leg of the same run (artifact `lq-agreement-aarch64`). Result: agreement to height 5072, node `e2e9ace0f0bd2ded54aa84a111eda638333e235fcfb198b8fd61c164a0ea40c5` (the aarch64 bytes #1975 pins), same fingerprint. |
| `source-fingerprint.json` | exception | `scripts/ci/lq/consensus-source-fingerprint.py --chain <citrate-chain> --rev bcffc3854fae...` still refuses on 2026-12-20: `third_party/plonky3/field/Cargo.toml depends on paste`. The refusal is by design (#1695). Substitute evidence: `consensus --json` on the Linux x86_64 builds of this rev from citrate-core-linux-build and citrate-core-linux-build-2 gives the same fingerprint `0xac5f5382aa8edc1f408e3d9bd7484628` (git_sha bcffc3854fae, git_dirty false), which both agreement legs also report. |
| `bench.md`, `bench.json` | exception | The Rule 6 ratchet session against the base rev has not run for this rev (#1695). Between db6981ac and bcffc385 the chain changes are a TOK1B no-payee log-level change (#660, log only), the CLI's vendored federation contract (#661), gossip relaying of TOK1B zero-fee transactions (#662), the wrapped re-proof size rule (#663) and its activation height (#664). citrate-chain's Cargo.lock is byte-identical between the two revs. |
| consensus review | done | chain#663 and chain#664 reviewed by Matr0xshka (REVIEW-064); #664 approval 6431553113. #1974 head 773f6e9a approved by REV (6432326332). |

Recompute the agreement records: re-run `lq / chain-agreement` (`.github/workflows/lq-chain-agreement.yml`)
on a head that ships this rev.
