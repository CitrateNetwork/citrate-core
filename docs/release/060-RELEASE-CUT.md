---
created: 2026-11-30
branch: feat/v60-l0-wp24-release-cut-draft
author: Larry Klosowski
status: draft (L0-WP24; four lead decisions recorded 2026-11-30T10:06Z under owner-delegated authority, for the owner to confirm; nothing here is a go)
---

# 0.6.0 release cut and forced update (draft)

Planset 2026-11-07-v060, `lanes/L0_INTEGRATION_SEAMS.md` L0-WP24. This page is the order of the
cut. It does not repeat what other pages own:

- Readiness gate and canary: `docs/release/060-READINESS.md` (LQ-WP20).
- Rollback plan: `docs/release/060-ROLLBACK.md` (LQ-WP20).
- How a signed minimum version works on clients: `docs/release/054-FORCED-UPDATE.md`.
- Windows in the feed: L0-WP23 (signing stays core #49).

## What is different about 0.6.0

The owner decided on 2026-11-30 that 0.6.0 ships together with the network reroll onto the TOK1B
genesis (1B SALT live from the new block 0; planset 08 F-26). Two pages above were written before
that and assume the r1007 network stays. Three things follow:

1. **The node check in the canary changes.** "The block hash at a recent height equals
   rpc.citrate.ai's" has to be read against the new network's block 0 and RPC, not r1007. Until the
   new genesis exists, the canary can only check the RC against a devnet built from the TOK1B
   genesis builder.
2. **Rollback cannot cross the reroll.** Putting the 0.5.9 feed back (060-ROLLBACK step 1) gives
   members a client for a network that no longer produces blocks after the switch. Before the
   switch, rollback works as written. After it, every fix goes forward in 0.6.x.
3. **A 0.5.x client is on the old network after the switch.** It can still open, but its node
   follows r1007, which stops. So the forced update is not optional in the usual sense: it should
   land with the switch, not 72 h after it (060-ROLLBACK, "Forced update", proposes 72 h; that
   proposal was for an r1007 release).

## Order of the cut (proposed)

Each step names its evidence. A step does not start until the previous one is green.

1. **Freeze.** Every lane's G8-INTAKE criteria met, or deferred with an owner reason (board #8). The
   readiness gate answers READY at the RC commit (060-READINESS, all twelve lines).
2. **Pins at one rev.** The bundled node, wallet-core and commd at the TOK1B genesis rev (one chain
   rev, the component-pins rule; core #1422 waits for this), the sidecars at their pinned revs with
   reproducible digests (`lq / repro`, `scripts/ci/lq/repro-expect.json`), and the runtime-deps uploads done by the owner.
   The node's binary is confirmed by its consensus fingerprint until the toolchain fix lands (the
   dated exception in `scripts/ci/lq/repro-expect.json`).
3. **Address book.** The app book generated from the TOK1B block-0 book (`scripts/sync-addresses.py`).
   Contracts not in block 0 are absent and the app says "Not available on this network" for them
   (core #1444).
4. **Rehearsal.** `scripts/release-local.sh --rehearsal --version <throwaway x.y.z> --app <RC app>
   --linux-dir <dir> --out <dir> --publish-target spaces --publish`, then `--cleanup`. A rehearsal is
   a draft under its own prefix and can never be the feed. Linux builds on the build host (x86_64)
   and GitHub arm64; Windows per L0-WP23.
5. **Upgrade tests.** `linux-native-acceptance` update-e2e on both Linux arches (N installs N+1;
   refuses an altered signature, another key, an altered artifact and a feed that is not newer). The
   0.5.9 to 0.6.0 move on a non-owner Mac is the owner's hands-on QA. An agent never launches the
   built app.
6. **Canary** on the owner's machines (060-READINESS, "Canary"), with the node check from point 1
   above.
7. **Version bump PR** with the release notes (test counts per Rule 2; `[critical]` if the owner
   forces the update), then the signed cut on the release Mac. `src-tauri/tauri.conf.json` is the
   one version authority (B16, owner 2026-12-09): set it, run
   `node scripts/component-pins.mjs sync-release` (writes `release/components.json` `release`,
   which macOS packaged acceptance expects), and bump the hand-kept copies (package.json,
   package-lock.json, src-tauri/Cargo.toml, the citrate-core entry of Cargo.lock).
   `node scripts/component-pins.mjs check` (CI) fails while any copy differs.
8. **Save the rollback copy first:** the live `latest.json` and its headers to
   `handoffs/060-rollback/latest.0.5.9.json` and `.headers` (060-ROLLBACK).
9. **Publish, timed with the network switch** (owner go, Rule 10):
   `scripts/release-local.sh --version 0.6.0 --linux-dir <dir> --out <dir> --publish-target spaces
   --publish [--policy-min 0.6.0]`. The feed step verifies the plain URL (no query string). If doctl
   is not authorized, the script now says so, checks the origin copy and prints the re-check
   (core #1421).
10. **Federation pin bump** to the released revs (L0-WP20).

## Forced update for the switch (proposed)

- Publish 0.6.0 with `[critical]` in the notes. That is the strongest push 0.5.3 and older read
  (054-FORCED-UPDATE).
- Sign `--policy-min 0.6.0` (`scripts/updater-feed.mjs policy --min 0.6.0`, signed with the updater
  key) and merge it into the same feed, so 0.5.4 to 0.5.9 clients show the blocking update screen.
  The policy's `reason` says the network moved, in plain words.
- Publish this at the switch, not 72 h later. Before the switch, a canary or rollback trigger stops
  the cut; after it, a lowering policy (`--min none` or `--min 0.5.9`) would only send members back
  to a stopped network, so it is not a rollback path.
- Support copy for a member whose device clock is more than 24 h behind (054-FORCED-UPDATE,
  "Support: check the device clock") goes into the support notes for the switch day.

## Code still owed before the cut (L0)

From the L0-WP24 spec, red tests first:
- `scripts/release-local.test.mjs` `policy_min_cannot_exceed_version`: add the 0.6.0 case.
- `release_requires_rollback_copy`: `--publish` refuses unless the saved rollback copy exists.
- `release_refuses_when_ratchets_report_not_ok`: reads the L0-WP11 ratchet report.

## Decisions for the owner to confirm

The four questions this draft asked were decided by the Claude lead on 2026-11-30T10:06Z under the
owner's delegated overnight authority (LOG.md, "LEAD DECISIONS (OWNER-DELEGATED)"). They stand
until the owner confirms or overrules them; the owner's answer replaces the line, and this page
then drops "draft".

1. **Forced update at the switch.** The forced update is tied to the network switch: 0.6.0 ships
   with `[critical]` in the notes plus a signed `--policy-min 0.6.0`, both published at the switch,
   not 72 h later (060-ROLLBACK open question 4 proposed 72 h for an r1007 release). Reason: the
   reroll makes a 0.5.x client useless after the switch anyway. Steps 7 and 9 and "Forced update for
   the switch" above already follow this. LQ aligns 060-ROLLBACK.
   Owner: [ ] confirm  [ ] overrule: ______
2. **Canary.** The owner's three devices plus both build hosts (`citrate-core-linux-build`,
   `citrate-core-linux-build-2`) running as headless nodes, soaked 48 h on a REHEARSAL network built
   from the final TOK1B genesis with test keys, not on r1007. This replaces the r1007 node check in
   point 1 of "What is different": the canary's block-hash check reads the rehearsal network's RPC
   and block 0. LQ aligns 060-READINESS.
   Owner: [ ] confirm  [ ] overrule: ______
3. **Windows in the first feed** only if the Authenticode certificate exists (REL-5, core #49).
   Otherwise Windows ships as unsigned QA builds outside the feed and is recorded in the release
   notes as deferred; the L0-WP23 feed entry stays off until then.
   Owner: [ ] confirm  [ ] overrule: ______
4. **Who runs switch day.** The owner executes every key, signing and broadcast step (the signed
   cut on the release Mac, the `--policy-min` signature, the publish, the genesis ceremony). The
   Claude release lead runs cut steps 7 to 9 up to each owner step: pins, the version PR, the
   rollback copy and the feed preparation. The TOK1B lead runs the genesis and the `tok1b` network
   profile. Each step is recorded in the reroll-day runbook as it happens.
   Owner: [ ] confirm  [ ] overrule: ______
