---
created: 2026-12-11
branch: feat/v60-l0-wp09r-network-cut
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (go-day F2, the TOK1B network cut, core#1654; lead decision 2026-12-11)
---

# ADR 2026-12-11: tests renamed at the TOK1B network cut (r1007 names to TOK1B names)

## Context

core#1654 is the network cut onto the TOK1B genesis (go-day F2): the shipped cut, profile and
address book move from r1007 to genesis-2026-12 (TOK1B), r1007 is retired, payouts open, WorkMarket
and the round ledger are in the book, and the r1007-only contracts are not. Lead decision (go-day,
2026-12-11): the tests that asserted r1007 through the shipped files are converted to assert the
TOK1B facts with the same strength, and no test is deleted.

Some converted tests had names that state an r1007 fact ("no shipped profile opens payouts",
"r1007 (0.5.3) is the active, ready profile", "Not deployed (ship default)"). Keeping those names
over TOK1B assertions would make the names false, so the tests were renamed to say what they now
check. `lq / ratchet` counts a rename as the removal of the old name; this ADR records each one.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down: the PR adds tests (Rust lib 5244 to 5246, vitest 8978 to over 9000) and
deletes none. Each test below is the same test under a new name, in the same file, with its
assertion converted (or kept on an explicit r1007 fixture where its subject is the r1007 state).

Renamed tests (old name, then new name):

- `scripts/ci/lq/consensus-source-fingerprint.test.mjs`
  - old: the cut's chain rev is the base the evidence compares with
  - new: the cut's chain rev is the base the evidence compares with (skipped: no source fingerprint for the TOK1B cut rev yet, https://github.com/CitrateNetwork/citrate-core/issues/1695)
- `scripts/component-pins.test.mjs`
  - old: pin the node at a target rev with both fingerprints and the smoke run, and pass the check
  - new: pin the node at the cut's own rev on Windows (no target rev), and pass the check
- `scripts/network-cut.test.mjs`
  - old: is the complete r1007 cut, applied: nothing pending, every node target built (0.5.9 adds Linux aarch64), r1007 active
  - new: is the complete TOK1B cut, applied: nothing pending, every node target built, genesis-2026-12 active, r1007 retired
- `scripts/network-cut.test.mjs`
  - old: --release --require-active r1007 passes on this build (the cut is applied)
  - new: --release --require-active genesis-2026-12 passes on this build (the cut is applied)
- `scripts/network-cut.test.mjs`
  - old: a pre-cut build with active flipped to r1007 by hand fails the release check, naming the unset values and the cut
  - new: a pre-cut build with active flipped to the cut's profile by hand fails the release check, naming the unset values and the cut
- `scripts/seams-snapshot.test.mjs`
  - old: pins the literal r1007 genesis hash, and it is the only netKey the fixtures hold
  - new: pins the literal r1007 and TOK1B genesis hashes, and the TOK1B one is the only netKey the fixtures hold
- `scripts/sync-addresses.test.mjs`
  - old: the shipped book carries all three at the chain-main (r1007) addresses
  - new: the shipped book carries FederatedRoundLedger at the TOK1B address and neither PatronageLedger nor LoRAFactory
- `src/agent/flPayoutTools.test.ts`
  - old: on this network every tool says WorkMarket is not available and proposes nothing
  - new: on the r1007 book every tool says WorkMarket is not available and proposes nothing
- `src/agent/flPayoutTools.test.ts`
  - old: the gate opens the tools even though no shipped profile sets the flag
  - new: the gate opens the tools whatever the profile flag says (core's gate is authoritative)
- `src/agent/flPrompt.test.ts`
  - old: say what the shipped book has (Today, 0.5.4)
  - new: say what the shipped TOK1B book and profile have (0.6.0: WorkMarket pinned, payouts opened by the profile)
- `src/agent/flRoundOpenTool.test.ts`
  - old: on this network says group rounds are not live, keeps the draft and proposes nothing (handleTool)
  - new: on the r1007 book says group rounds are not live, keeps the draft and proposes nothing (handleTool)
- `src/agent/flRoundTools.test.ts`
  - old: says group rounds are not live from the book, and reads a round record from the live FRL
  - new: reads the offer from the book's WorkMarket and a round record from the book's live FRL (rounds are live: no not-live words)
- `src/fl/flFoundation.test.tsx`
  - old: payouts open only on a profile that says payoutsOpen: true (no shipped profile does)
  - new: payouts open only on a profile that says payoutsOpen: true (the shipped TOK1B profile does)
- `src/fl/groupRoundCards.test.tsx`
  - old: today's book (r1007) pins both ledgers at their block-0 addresses (#653)
  - new: the r1007 book pins FederatedRoundLedger at its block-0 address and no WorkMarket (#653)
- `src/fl/groupRoundCards.test.tsx`
  - old: today's book (both pinned): code is read at the book addresses
  - new: the shipped TOK1B book (both pinned): code is read at the TOK1B addresses, and both deployed
- `src/fl/groupRoundCards.test.tsx`
  - old: one ledger pinned is still not live, and still no read
  - new: the r1007 book (no WorkMarket): not live, and nothing is read from the chain
- `src/fl/groupRoundCards.test.tsx`
  - old: both pinned with code: deployed, no rounds, with the code sizes read
  - new: both pinned with code: deployed, with the code sizes read
- `src/fl/groupRoundCards.test.tsx`
  - old: #676: deployed ledgers say Group rounds not live yet with deployed, no rounds, never dormant
  - new: #676: deployed, but this build cannot join: the next update, never not live and never dormant
- `src/fl/groupRoundCards.test.tsx`
  - old: mounted with today's book (both pinned), the card reads code at the r1007 addresses
  - new: mounted with the r1007 book (no WorkMarket), the card never calls the chain and says not live
- `src/fl/groupRoundCards.test.tsx`
  - old: mounted with both pins, the card reads code size and shows deployed, no rounds
  - new: mounted with both pins where this build can join, the card reads code size and shows deployed
- `src/fl/matches.test.tsx`
  - old: Not deployed (ship default): Group rounds not live yet, contract rows, no Join anywhere
  - new: Not deployed (the r1007 book fixture; 0.6.0 ships WorkMarket): Group rounds not live yet, contract rows, no Join anywhere
- `src/fl/openRound.test.tsx`
  - old: Not deployed (ship default): no Open button, Save draft only
  - new: Not deployed (the r1007 book fixture; 0.6.0 ships WorkMarket): no Open button, Save draft only
- `src/fl/payouts.test.tsx`
  - old: Not deployed (ship default): the exact words, no amount, nothing to sign
  - new: Not deployed (the r1007 book fixture; 0.6.0 ships WorkMarket): the exact words, no amount, nothing to sign
- `src/network/profile.test.ts`
  - old: the next genesis is explicitly not set, with a reason for each value
  - new: a genesis not set yet is explicitly not set, with a reason for each value
- `src/network/profile.test.ts`
  - old: r1007 (0.5.3) is the active, ready profile after the genesis cut; r1006 is retired; a retired profile is refused
  - new: genesis-2026-12 (TOK1B, 0.6.0) is the active, ready profile after the reroll; r1007 and r1006 are retired; a retired profile is refused
- `src/network/profile.test.ts`
  - old: r1007 ships payoutsOpen false, typed, and no profile opens payouts
  - new: genesis-2026-12 ships payoutsOpen true (owner R8.4, CUT-266), r1007 false, and no other profile opens payouts
- `src/surfaces/clusterBoard.surface.test.tsx`
  - old: Today: eligibility is Not known because Group rounds are not live, with this machine's receipt
  - new: Today (the r1007 book, no WorkMarket): eligibility is Not known because Group rounds are not live, with this machine's receipt
- `src/surfaces/groups/groupChatModel.test.ts`
  - old: today's book: Group rounds not live yet, both ledgers deployed, no rounds
  - new: the shipped TOK1B book (WorkMarket and FRL pinned) with code at both: rounds can be offered
- `src/surfaces/truthNotRunning.test.tsx`
  - old: the shipped book pins both ledgers (#653), and rounds still read as not live
  - new: the r1007 book pins both ledgers (#653) and the shipped TOK1B book lacks PatronageLedger; rounds read as not live on both
- `src/surfaces/truthNotRunning.test.tsx`
  - old: the group rounds card shows 'Group rounds not live yet' with both ledgers deployed, and never reads training status
  - new: the group rounds card on the r1007 book (no WorkMarket) shows 'Group rounds not live yet', names WorkMarket, and never reads training status

## Consequences

- The coverage is unchanged or larger: every renamed test still runs, and the r1007 "not
  deployed" and dark-payouts paths keep their coverage on the r1007 book fixture
  (`src/fl/fixtures/r1007-book.json`) or a test-only dark clone of the shipped profile.
- Two tests are skipped with a reason and issue #1695 (owner exception for the TOK1B chain
  evidence tools); they are listed in the PR body and are not renames.
- The next record PR advances `.agentile/coverage/ratchet.json` as usual.
