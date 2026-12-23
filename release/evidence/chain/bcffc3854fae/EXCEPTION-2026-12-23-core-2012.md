---
created: 2026-12-23
branch: feat/v60-lq-wp22g-exception-core-2012
author: Larry Klosowski
status: requested (owner decision pending; not granted until the owner says so and the lead records it here)
---

# Chain evidence exception request, 2026-12-23: citrate-core#2012 on citrate-chain bcffc385

citrate-core#2012 (L0-WP38, 0.6.7 node reliability) changes `src-tauri/src/node.rs`, a class C path
in `release/chain-touch.json`. It changes how the app arms and disarms the bundled node's block
producer: an armed node is not restarted while it boots, re-arming waits after a disarm, and the
node gets a 30 s stop grace. It does **not** change the bundled node: the pin stays citrate-chain
`bcffc3854fae10b282088898933dc57961a3b53d`, the same bytes as #1975. No consensus rule, chain
source, node argument, environment variable or address book entry changes.

`lq / chain-touch` asks for five records in this directory. The two agreement records were added for
#1975 and cover the same node bytes. The other three are the ones today's tools cannot produce for
this rev; #1975 had the same gap (`EXCEPTION-2026-12-20-core-1975.md`; tools follow-up issue
#1695). That file is not edited.

**Owner decision: PENDING.** Requested: the same chain-touch exception as #1654, #1741, #1956 and
#1975, for the three records below. If granted, the lead records the decision in this file, lifts the
chain-touch requirement for the merge of #2012, restores it, and logs it.

| Required record | State for #2012 | Substitute or source |
|---|---|---|
| `agreement-x86_64.json` | present (from #1976) | Same node bytes as #1975 (x86_64 sha256 `35a2f8fd194a0f90d5815ce9329ad8ac1f96743a9287d7774c10da7e03512cee`). `lq / chain-agreement` also runs on the #2012 head (labels chain-touch and consensus-review). |
| `agreement-aarch64.json` | present (from #1976) | Same node bytes as #1975 (aarch64 `e2e9ace0f0bd2ded54aa84a111eda638333e235fcfb198b8fd61c164a0ea40c5`). |
| `source-fingerprint.json` | exception requested | `consensus-source-fingerprint.py` still refuses this rev (`third_party/plonky3/field/Cargo.toml depends on paste`, #1695). Substitute evidence is unchanged from #1975: `consensus --json` on the x86_64 builds from both build hosts gives `0xac5f5382aa8edc1f408e3d9bd7484628`, which both agreement legs report. |
| `bench.md`, `bench.json` | exception requested | #2012 does not change the node, so there is no node rev delta to benchmark. The Rule 6 ratchet session for this rev has not run (#1695). |
| consensus review | requested | Label consensus-review is on #2012; it needs an APPROVE on its head from a consensus reviewer (`release/consensus-reviewers.json`). |

Why it is safe for consensus (in the #2012 description): the app still arms the producer only through
the full mining gate (caught up, same branch, peers, other producers, enrollment and key). While an
armed node boots, the bundled node's own `ProduceCatchupGate` (citrate-chain `node/src/producer.rs`
at bcffc385) refuses to seal until its DAG has hydrated, until initial sync since start has
completed, and while it is more than 3 blocks behind the best validly signed peer head that chains to
a block it holds.
