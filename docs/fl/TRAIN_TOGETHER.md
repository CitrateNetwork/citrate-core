---
created: 2026-11-30
branch: feat/v60-l8-wp11-train-together-doc
author: Larry Klosowski
status: active (0.6.0; statuses below as of 2026-11-30 12:00Z, each with its PR)
planset: 2026-11-07-v060 (lanes/L8_TRAIN_TOGETHER.md; SEC-6 lead decisions, codex/LOG.md 2026-11-30 08:58Z and 09:39Z)
---

# Train together: what leaves this computer, who sees it, and for how long

Train together is one guided flow in Groups: pick a round, pick the data (verified Hermes
conversations or one dataset version), pick a compute share, approve one consent card. This page
follows the member's data along that path. It is the 0.6.0 answer to the SEC-6 privacy review of
the federated-learning data path (private record, citrate-security #233: 0 critical, 0 high,
8 medium). Payouts stay dark throughout ("Payouts open after the security review"), and the
device trainer ships in 0.6.1, so no round trains on a member's computer in 0.6.0.

"Merged" below means on the repo's main branch; "in review" means a PR with its status. Nothing
here is runtime-proven on the new chain yet: the first round starts after the reroll.

## The path, hop by hop

| Hop | What happens | Protection | Where |
|---|---|---|---|
| Consent | One card in plain words, bound by hash; all-or-none write, each step taken back on failure | The card names who receives the update (the listed operator; Cloudflare while proxied), that the result is published, that a sent update cannot be recalled; retention and the wallet-device link sentences follow | core #1246, #1317, #1468 merged; #1509 in review (after compute-pool #69) |
| Stop | Removes the round consent, stops training, deletes this round's copy of the data | Turns OFF conversation recording that the join turned on, unless the member changed it since (persisted note) | core #1318 (approved) |
| Export to the worker mount | One dataset version, read-only, deleted at round end or on Stop | The publish gate's checks run first: every non-member source needs a known publishable license; a round whose result is published also needs a clean PII scan of exactly these rows and refuses a "Contains personal data" dataset | core #1492 (approved); keys and tokens kept out of training rows: core #1438 (in review) |
| On the device | The worker trains, computes the delta and signs it with this computer's training key | The delta is clipped to the round's L2 bound before it is signed (round config v2); event details name labels, not local paths | compute-pool #68 merged; #73 in review |
| Device to coordinator | Registration, lease, delta upload to `fl.citrate.ai` | rustls on aws-lc-rs, TLS 1.3 only, X25519MLKEM768 ONLY on this path (no classical fallback); the origin behind Cloudflare offers X25519MLKEM768 only, checked on reroll day | compute-pool #67 merged; #70 (one TLS policy for every dial) approved |
| Coordinator storage | Deltas kept for aggregation and challenges | Sealed at rest (citrate-pqc CPS-1, AAD binds round, member and object), deleted 30 days after the round closes | compute-pool #69 (approved; federation drift row #761 merged) |
| Aggregation | Each chunk goes through the `0x0110` precompile | Only on the coordinator's own Citrate node on loopback, after it is checked to be on the round's chain with the round's ledger; a delta above the clip bound is excluded | compute-pool #66 and #68 merged; #74 in review; runbook #72 merged |
| Result | The merged adapter | Open and cooperative rounds: public. Group rounds: only a fetch signed by a roster device key | compute-pool #71 (approved); core client signing waits on the device key (#1338) |
| Chain | `commitRound`: roots, counts, adapter hash, record digest | A challenge carries one chunk's raw rows in calldata, a reverted one too; recorded as a design note | citrate-chain #581 in review |
| Replay | Anyone holding a round's bundle and deltas re-checks it | FL_ROUND_V2: the clip bound is in the config hash and every participant's delta is checked against it | citrate-chain #579 (approved) |

## What 0.6.0 does not do

- No differential-privacy noise and no secure aggregation: the coordinator still sees each
  member's (clipped) update. These are planned after 0.6.0 (SEC-6 lead decision 1).
- Conversation training data is plaintext at rest on the device until the sidecar export is
  sealed (SEC6-09, LOW; L1 and L8 after 0.6.0).
- A Teach adapter (L5) has no memorisation gate yet (SEC6-12, INFO; asked of L5).

## Owner and reroll-day items

- Cloudflare Authenticated Origin Pulls for `fl.citrate.ai`, then the commented Caddy block
  (compute-pool #65).
- The origin's PQ checks (`openssl s_client ... -groups X25519MLKEM768` succeeds, `-groups X25519`
  fails on the droplet) before the first round (compute-pool #67, deploy doc).
- The coordinator's own node: the droplet resized and a full node of the new chain synced
  (compute-pool #72, deploy doc section 1b).
- The delta store key file created on the droplet (compute-pool #69, deploy doc).
