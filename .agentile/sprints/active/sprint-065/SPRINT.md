---
created: 2026-12-21T05:30:00Z
branch: feat/v60-l0-wp24za-version-065
author: Larry Klosowski (@SaulBuilds); written by Claude Opus 5.5 (lane RC3-PREP-064)
status: active
---

# Sprint 065: Citrate Core 0.6.5, the member token proof finishes

Release: 0.6.5 (required update, policy minimum 0.6.5). Base: main 7aebb70b (0.6.4, published
2026-12-21). This file is the truth for the sprint (Rule 4).

## Why

On 0.6.4 the member token step could stop at "Prove membership and prepare the mint": the proof
rebuilt the attestor's member tree from registry `eth_getLogs`, and on rpc.citrate.ai each
1,000-block page took about 40 s against a 6 s client timeout, so the step retried without end.

## Work packages

- **WP-065-1** (AR-L0-WP34c, PROVE-066), #1983 merged fd239b19: the proof takes identity's served
  path as a hint and checks it against AttestorRegistry with four `eth_call`s (commitmentRoot,
  rootStatus, commitmentCount, commitmentInfo); the log scan is removed with no fallback.
- **WP-065-2** (AR-L0-WP24za), this branch: version 0.6.5 in the same six places as the 0.6.4 bump
  (#1935); `docs/releases/v0.6.5.md`. No component pin moves: node citrate-chain bcffc385, hermes
  6d2b5c7a.

## Release

Kit: `~/citrate-swarm/lead-065/release-065` (the 0.6.4 kit with version 0.6.5). After this PR
merges: `LABEL=v0.6.5-rc.1` RC at that main commit, then the owner stage, PQ sign and publish.
