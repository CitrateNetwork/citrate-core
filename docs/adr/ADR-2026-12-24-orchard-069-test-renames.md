---
created: 2026-12-24
branch: codex/orchard-069-workspace
author: Codex
status: proposed for Core #2035
---

# Orchard 0.6.9 test names for node status, navigation and finality

## Decision

The removed-tests check compares test names. Eight Vitest cases have new names and updated
assertions in this change. All eight still run. The test count floor stays unchanged.

- Membership setup keeps Start available when a previously observed node stops. An enabled node that has caught up can show a historical block.
- The sidebar puts Dashboard before My home and preserves the ordering of Groups and the shortcuts.
- Node status separates enrollment, supervisor mode and the block sample. Only a synchronized, enabled node with a matching key in a complete sample at the current public head can say it is producing. A historical observation carries its window and last height.
- Dashboard and the built-in agent distinguish an unavailable reading from the genesis height. Neither infers an observed checkpoint from support for voting.

## Test mapping

Paths are relative to the Core repository. Each row pairs the old test with the replacement in the same file.

| Test file | Previous test | Current test |
| --- | --- | --- |
| `src/onboarding/onboardingSteps.test.ts` | `UI-RECONCILE-066: 'Producing blocks' is said only for an enrolled node seen producing` | `record a past block only for an enrolled, enabled node that has caught up` |
| `src/shell/placeView.render.test.tsx` | `opens with My home, Groups first, then the three shortcuts before Settings` | `opens with Dashboard, My home, Groups first, then the three shortcuts before Settings` |
| `src/surfaces/node/tok1bNodeStatus.test.tsx` | `Enrolled, waiting to produce: enrolled but not in the producer sample` | `keeps enrollment separate from the current production mode` |
| `src/surfaces/node/tok1bProducer.test.ts` | `enrolled and in the producer sample is Producing blocks, with the sample's window` | `records a matching key and the exact historical sample boundary` |
| `src/surfaces/node/tok1bProducer.test.ts` | `enrolled but not seen, or the sample unknown, is waiting to produce, never Producing` | `does not infer live production from enrollment or incomplete history` |
| `src/surfaces/node/tok1bProducer.test.ts` | `the sentence: Synced, not enrolled / enrolled, waiting to produce / producing blocks` | `the sentence needs live mode, sync and a matching sample at the current tip` |
| `src/surfaces/truthNotRunning.test.tsx` | `the Dashboard finality tile says it is not running, with no checkpoint cadence` | `the Dashboard distinguishes a missing reading from a finalized height of zero` |
| `src/surfaces/truthNotRunning.test.tsx` | `the built-in agent's network reply says finality is not running, never that a checkpoint settled` | `the built-in agent explains genesis without claiming a live checkpoint reading` |
