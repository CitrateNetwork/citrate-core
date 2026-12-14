---
created: 2026-11-29
branch: feat/v60-lq-wp20-readiness
author: Larry Klosowski
status: draft (LQ-WP20; the release lane fills in the RC values at cut time)
---

# 0.6.0 rollback plan

Planset 2026-11-07-v060, `lanes/LQ_NON_REGRESSION_GUARD.md` LQ-WP20. The readiness gate and the
canary are in `docs/release/060-READINESS.md`.

## The feed today

The plain URL, with no cache-buster: `https://citrate-cdn.nyc3.cdn.digitaloceanspaces.com/downloads/updater/latest.json`.

Read on 2026-11-29:
- version 0.5.9, `pub_date` 2026-11-23T16:09:31Z;
- platforms darwin-aarch64, linux-x86_64 (AppImage and deb) and linux-aarch64 (AppImage and deb);
- a signed update policy with `minimumVersion` 0.5.9 and `issuedAt` 1795450171;
- file sha256 `cad048d0b57f57f087ba8a37749c7ae9e778b366b93d6a1a2b9432ce97dd4b4f`, last-modified
  Wed, 25 Nov 2026 01:49:54 GMT.

At RC time the release lane saves the then-live copy and its headers to
`handoffs/060-rollback/latest.0.5.9.json` and `latest.0.5.9.headers`, before anything is published.

## What a rollback can and cannot do

The updater installs only newer versions. A signed `minimumVersion` gates older clients until a
newer policy with a later `issuedAt` reaches them (`docs/release/054-FORCED-UPDATE.md`, "Lowering or
rescinding a minimum"). So putting the 0.5.9 feed back stops new updates to 0.6.0, but it does not
bring 0.6.0 installs back to 0.5.9. For machines already on 0.6.0 the fix is forward, in 0.6.1.

## Triggers

Any one of these starts a rollback:
- a member reports a node that disagrees with r1007 (a block hash differs from `rpc.citrate.ai` at
  the same height);
- the crash-loop rate is above the 0.5.9 rate;
- a custody or ceremony defect;
- a data-loss report.

## Steps

1. Minutes:
   - Re-upload `handoffs/060-rollback/latest.0.5.9.json` to both feed endpoints.
   - Verify it on the plain URL above (no cache-buster).
   - While the doctl token is unauthorized, the CDN flush is skipped (E14.5), so the change can
     take up to 1 hour to be seen.
2. If a 0.6.0 minimum was signed, sign a lowering policy (`--min 0.5.9`) with a later `issuedAt`
   and merge it into the 0.5.9 feed (054-FORCED-UPDATE steps 1 to 3). Otherwise 0.5.9 clients stay
   gated with nothing to install.
3. Ship 0.6.1 forward for the installs that are already on 0.6.0.

## Never

- Never overwrite a runtime-deps asset.
- Never point the feed at a build that deletes 0.6.0 data or cannot read it (the 053-UPDATER hazard,
  "never point the feeds back").
- Never publish a mistaken policy's feed again after a newer policy replaced it.

## Forced update

Publish 0.6.0 with `[critical]` notes only if the owner wants the update forced. Set
`--policy-min 0.6.0` only after 72 h on the feed with no rollback trigger. Both are owner decisions
(open question 4).
