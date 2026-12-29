---
created: 2026-12-23T00:45:00Z
branch: feat/v60-l0-wp24p-version-067
author: Larry Klosowski (@SaulBuilds); written by Claude Opus 5.5 (lane VERSION-067)
status: superseded by sprint 068 before publication
---

# Sprint 067: Citrate Core 0.6.7, node reliability hotfix

**Superseded before publication on 2026-12-23.** The owner selected one required upgrade
from 0.6.6 to [0.6.8](../sprint-068/SPRINT.md), including the reliability work below.
Do not stage, sign, publish or repin 0.6.7. The replacement sprint carries the audit freeze.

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

The team retained the 0.6.7 checksums and verification records after removing the local
candidate binaries. The new build, signing, distribution and federation checks belong to
[sprint 068](../sprint-068/SPRINT.md).
