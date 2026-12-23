---
created: 2026-12-23T16:53:00Z
branch: feat/v60-l0-wp24q-version-068
author: Codex
status: active, mandatory release candidate pending acceptance
---

# Sprint 068 · Citrate Core 0.6.8

## Owner decision · 2026-12-23

Ship one required update from **0.6.6 to 0.6.8**. The unshipped 0.6.7 candidate is superseded.
Keep #2012 in this release. Do not sign, distribute or repin the 0.6.7 build. Use the published
0.6.6 Windows and Linux baselines, with 0.6.5 as the Linux upgrade source. Reconfirm the live feed
before the cut and stop if it has changed. Stage the new release with `--policy-min 0.6.8` and
the approved `[critical]` copy. Verify the minimum again in the signed policy on the public feed.
Core remains in alpha, as in all earlier releases. Beta can begin only after the soak is complete.
The owner confirmed that the fresh audit runs in parallel and its completion does not block this
required update. Keep the post-release audit freeze, escalate confirmed blockers immediately,
and retain independent PR review, artifact verification and owner-controlled signing.

## Integration

The protected queue merged [Orchard #2015](https://github.com/CitrateNetwork/citrate-core/pull/2015)
at `d42c87eb`, then [hardening #2022](https://github.com/CitrateNetwork/citrate-core/pull/2022)
at `bb31fdd4`. Both merge trees match the reviewed changes. The version branch incorporates that
main commit. Cut the candidate only from the final version merge on main and repeat all release
checks there. Keep the normal Core identifier, service, network, updater, wallet and account storage.
Retain the 0.6.7 reliability work from #2012. Exclude settings used for side-by-side Mac QA.

| Work | Evidence required |
| --- | --- |
| WP-068-1 · Orchard | #2015 at its reviewed head. Check both layouts, keyboard navigation, setup, sign-out and account isolation, local export, chat drafts, cluster states and training status. |
| WP-068-1b · Hardening | Verify slow node commands, session changes during device and group operations, chat drafts and delivery, and local cleanup retry. Record the reviewed tree before the version bump. |
| WP-068-2 · Version | Land last on the reviewed base. Synchronize the six version files. Verify the published Windows upgrade source and the two Linux acceptance releases with their signatures. Pin changes require actual signed predecessor artifacts. |
| WP-068-3 · Acceptance | Track the audit separately. Record approval of the final wording and evidence of the required 0.6.8 policy. Run pinned CI on the final SHA. Verify Windows provenance and all six platform payloads, signed upgrade and relaunch, native account and wallet persistence, node restart and sustained memory, two accounts and live training. |
| WP-068-4 · Distribution | Stage the approved SHA, record digests and notarization, then obtain owner signatures over those exact bytes. Revalidate the stage before publication. Verify the unmodified CDN endpoint, payloads, signatures, minimum policy and installer access. Only then update the federation pin and landing page metadata. |

## Stop conditions

Stop for profile loss, a signing or authorization regression, a mismatched component, an
unexpected public file, a restart loop or a failed upgrade. Keep the previous feed and headers
with the stage evidence. A feed rollback cannot downgrade installed clients. A signed minimum
needs a separately approved, signed policy correction.

See the [candidate notes](../../../../docs/releases/v0.6.8.md) for the user-facing changes.
