---
created: 2026-12-23T00:45:00Z
branch: feat/v60-l0-wp24p-version-067
author: Larry Klosowski (@SaulBuilds); written by Claude Opus 5.5 (lane VERSION-067)
status: active
---

# Sprint 067: Citrate Core 0.6.7, node reliability hotfix

Release: 0.6.7 (required update, policy minimum 0.6.7). Base: main 3ec260d9 (0.6.6, published
2026-12-22, feed 02c46cf763bf). This file is the truth for the sprint (Rule 4). After 0.6.7 is
published, core goes into a code freeze for the external audit (owner, 2026-12-22).

## Why

On 0.6.6 the owner's Mac node was stopped about every 5 min (NODE-LOOP-066, 2026-12-22): the
mining gate armed a caught-up follower, the arm respawned it with `--mine`, and 30 s later the
watchdog read the new process, still opening its chain database, as not answering, disarmed and
respawned it, then re-armed after sync, with no backoff. Each stop killed the node after 5 s.
Owner decision: the minimal Rust fix and a forced 0.6.7 hotfix.

## Work packages

- **WP-067-1** (L0-WP38, FIX-067-ARMLOOP), #2012 merged 7bf111d8 (chain-touch exception #2013, f878d381):
  armed-boot hold (mining_gate::ArmGuard, at most 20 min from the first hold after an arm, until seen caught up;
  one in-flight respawn path, so a member stop during a respawn wins),
  re-arm backoff in NodeManager (10 min, doubling to 4 h, reset after 30 min armed and caught up;
  app watchdog and service tick), node stop grace 30 s / join 45 s on macOS and Linux (Windows still stops at once); tests.
- **WP-067-2** (AR-L0-WP24p, VERSION-067), branch feat/v60-l0-wp24p-version-067: version 0.6.7 in
  the same six places as the 0.6.6 bump (#1997); `docs/releases/v0.6.7.md`; Windows update-in-place
  CI base 0.6.5 -> published 0.6.6 (sha256 0d1170ff...); Linux acceptance pins to=0.6.6 /
  from=0.6.5 with sigs/v0.6.6/ (as #1998 did for 0.6.5); `v0.6.6.md` status published. No
  component pin moves (node citrate-chain bcffc385, hermes db1a0634), so licences.json and the
  notices header are unchanged: they already name both revs. Merges after WP-067-1.

## Release

Kit: `~/citrate-swarm/lead-067/release-067` (the 0.6.6 kit with version 0.6.7, pq_sign from the
066b variant; prepared by VERSION-067). After WP-067-1 and then this PR merge:
`LABEL=v0.6.7-rc.1` RC at that main commit, then the owner stage, PQ sign (owner runs it via `!`)
and publish. Then the citrate-federation repin of `[repos.citrate-core]` to the release commit
(fed_repin_067.sh, like #1004).
