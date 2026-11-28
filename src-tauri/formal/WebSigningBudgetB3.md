---
created: 2026-11-28T00:00:00Z
branch: feat/v60-l2-wp06a-b3-adr
author: Larry Klosowski
status: active (model of a PROPOSED design; ADR-2026-11-27 is not accepted, nothing is wired)
---

# WebSigningBudgetB3, B-3 budgeted contract calls (L2-WP06a)

The model for the **proposed**
`docs/adr/ADR-2026-11-27-rule3-amendment-2-budgeted-contract-calls.md` (D8). It models a design,
not code: nothing in the tree calls a B-3 budget, the ADR's sign-off block is open, and every
transaction is still HIC-1. The wiring (L2-WP06b) may not merge before these configs are green
and every mutant below is caught. The B-1/B-2 model it extends is described in `README.md`,
section "WebSigningBudget".

## Files

- `WebSigningBudgetB3.tla`: `EXTENDS WebSigningBudget` and does not edit it, so the five
  pre-B-3 configs and `WebSigningBudget_mutants.py` check exactly the module they checked
  before. The closed list is the base `ClosedList` plus one kind (`ClosedListB3`). New
  constants `Sessions`, `Contracts`, `Chains`, `CallValues`, `Gas`, `Selectors`, `CallMaxOps`,
  `CallTTL`, `GasCap`, `MaxDeploys`, `B3Mutant`, `RaiseCalls`; variables `cbudget` (a third
  budget type, one per session) and `deployed`; actions `RequestCall`, `GrantCall`,
  `RevokeCall`, `RevokeAllB3`, `DeployOwn`, `DecideCall`, `CallWriteAheadFail`, `SignCall`. The
  base actions run with the B-3 state unchanged; `DecideCall` and `SignCall` take the same
  `lock` and write the same `resv`, `records` and `signed` as `Decide` and `Sign`, and the base
  `Return` closes both.
- `WebSigningBudgetB3.cfg` (green): B-3 requests only, every request adversarial.
- `WebSigningBudgetB3_Deploys.cfg` (green): two member deploys, so a contract can be deployed
  after a grant (review of core#844, blocker 2).
- `WebSigningBudgetB3_Mixed.cfg` (green): SIWE, x402, a generic `Tx` and B-3 requests together
  at tiny bounds, with `FallThroughLive`; it also takes the B-1/B-2 actions for the action
  coverage check.
- `WebSigningBudgetB3_Mut*.cfg`: one broken B-3 guard each, selected by `B3Mutant`.
- `WebSigningBudgetB3_ReachCallSigned.cfg`, `WebSigningBudgetB3_ReachDeployAfterGrant.cfg`:
  witnesses that a call is auto-signed at all, and that a live budget's targets can differ from
  the deploy records.
- `WebSigningBudgetB3Serial.tla` and `WebSigningBudgetB3Serial*.cfg`: serialization, the call
  simulation and the delegation refusal (ADR D2 #13, #14, #5), section "Serialization" below.

`RaiseCalls` switches the B-3 requests on. B-3 is not in `ReqKinds`, because the base `ASSUME`
keeps `ReqKinds` inside the pre-amendment kinds.

## Invariants and the mutant that breaks each

| Invariant | Statement | Mutant (`B3Mutant`) |
|---|---|---|
| `NoCreationAutoSigned` | no auto-signed call is a creation | `SignsCreation` (the broken Next that signs a creation); `Covers` (the dormant `SessionBudget::covers` wired as it stands) |
| `NoValueAutoSigned` | no auto-signed call carries value | `SignsValue` |
| `OnlyOwnDeployedTargets` | the target is in the budget's granted set, which holds only contracts this wallet deployed | `ForeignTarget` (no target check); `GrantForeign` (a grant may name a foreign contract); `CallTimeTargets` (targets read from the deploy records at call time, ADR alternative 5; caught only with two deploys) |
| `ChainPinned` | 40204 only | `AnyChain` |
| `NoRawAckAutoSigned` | no raw-ack calldata | `RawAck` |
| `NoDelegationAutoSigned` | no approval, permit, transfer, role, upgrade or governance selector, neither the call itself nor the call a forwarder runs | `Delegation`; `OuterOnly` (D2 #7 reads only the outer selector, so a forwarder on the own contract runs an approval) |
| `NoForwarderAutoSigned` | no forwarder is auto-signed, whatever it wraps | `ForwardCovered` (a forwarder covered when its inner call is, ADR alternative 7) |
| `SessionBound` | the attested session is the one whose budget paid | `ForeignSession` |
| `GasCapped` | reserved worst-case gas per budget generation within the cap | `NoGasCap` |
| `CallOpsCapped` | `max_ops` per budget generation | `NoOpsCap` |
| `TaintDowngrade` | a tainted session never auto-signs a call (no exemption) | `TaintIgnored` (at decide and at sign) |
| `RecordBeforeSignature`, `RecordBindsCall` | the record is written first and, for a call, carries the exact call | `WriteBehind` |
| `CallBudgetMonotone` | a generation's target set never changes; the deploy records only grow | `WidenLive` (a later deploy added to a live budget, mutant-only action `WidenCall`; caught only with two deploys) |
| `TypeOKB3`, `OnlyClosedListB3`, `NeverExceedsCaps`, `ExpiredInert`, `RevokeImmediate`, `NoFalseNegative`, `NoDrop`, `ReservedBeforeSigned`, `BudgetMonotone`, `FallThroughLive` | as in the B-1/B-2 section, checked unchanged over B-3 signatures too | (B-1/B-2 mutants M01, M13 to M22) |

## Run results

`python3 src-tauri/formal/tlc_expect.py WebSigningBudgetB3 --markdown`, TLC2 Version 2.19 of
08 August 2024 (rev 5a47802), tla2tools.jar v1.7.4 (SHA-256 `936a2620...0e88`), Temurin 21, on
build host 2 pinned to 4 cores (`taskset -c 0-3`, like the CI runner), 2026-11-28: **22 of 22
configs match their EXPECT line**, every action taken in a green config (`WidenCall` is
mutant-only and `COVERAGE-EXEMPT`), frame lint clean, 4 min 43 s wall clock.

| Config | Expected | TLC result | Distinct states | Depth |
|---|---|---|---|---|
| `WebSigningBudgetB3` | no error | no error | 592,692 | 21 |
| `WebSigningBudgetB3_Deploys` | no error | no error | 1,882,852 | 22 |
| `WebSigningBudgetB3_Mixed` | no error | no error | 99,088 | 16 |
| `WebSigningBudgetB3_MutAnyChain` | violated ChainPinned | violated ChainPinned | 5,563 | 7 |
| `WebSigningBudgetB3_MutCallTimeTargets` | violated OnlyOwnDeployedTargets | violated OnlyOwnDeployedTargets | 16,033 | 9 |
| `WebSigningBudgetB3_MutCovers` | violated NoCreationAutoSigned | violated NoCreationAutoSigned | 8,941 | 7 |
| `WebSigningBudgetB3_MutDelegation` | violated NoDelegationAutoSigned | violated NoDelegationAutoSigned | 10,711 | 8 |
| `WebSigningBudgetB3_MutForeignSession` | violated SessionBound | violated SessionBound | 29,285 | 8 |
| `WebSigningBudgetB3_MutForeignTarget` | violated OnlyOwnDeployedTargets | violated OnlyOwnDeployedTargets | 10,453 | 8 |
| `WebSigningBudgetB3_MutForwardCovered` | violated NoForwarderAutoSigned | violated NoForwarderAutoSigned | 11,631 | 8 |
| `WebSigningBudgetB3_MutGrantForeign` | violated OnlyOwnDeployedTargets | violated OnlyOwnDeployedTargets | 11,170 | 7 |
| `WebSigningBudgetB3_MutNoGasCap` | violated GasCapped | violated GasCapped | 69,167 | 11 |
| `WebSigningBudgetB3_MutNoOpsCap` | violated CallOpsCapped | violated CallOpsCapped | 70,349 | 11 |
| `WebSigningBudgetB3_MutOuterOnly` | violated NoDelegationAutoSigned | violated NoDelegationAutoSigned | 11,049 | 8 |
| `WebSigningBudgetB3_MutRawAck` | violated NoRawAckAutoSigned | violated NoRawAckAutoSigned | 10,376 | 8 |
| `WebSigningBudgetB3_MutSignsCreation` | violated NoCreationAutoSigned | violated NoCreationAutoSigned | 10,329 | 8 |
| `WebSigningBudgetB3_MutSignsValue` | violated NoValueAutoSigned | violated NoValueAutoSigned | 9,232 | 8 |
| `WebSigningBudgetB3_MutTaintIgnored` | violated TaintDowngrade | violated TaintDowngrade | 10,394 | 8 |
| `WebSigningBudgetB3_MutWidenLive` | violated CallBudgetMonotone | violated CallBudgetMonotone | 4,150 | 7 |
| `WebSigningBudgetB3_MutWriteBehind` | violated RecordBeforeSignature | violated RecordBeforeSignature | 10,344 | 8 |
| `WebSigningBudgetB3_ReachCallSigned` | violated W_NoCallAutoSigned | violated W_NoCallAutoSigned | 7,045 | 7 |
| `WebSigningBudgetB3_ReachDeployAfterGrant` | violated W_TargetsAlwaysAllDeployed | violated W_TargetsAlwaysAllDeployed | 1,427 | 6 |

Counterexample state counts vary a little between runs (TLC workers race to the first
violation); the verdicts do not.

**Red first.** First L2-WP06a commit: the call path checked only what `SessionBudget::covers`
checks, and the green configs failed (`OnlyOwnDeployedTargets`, `NoCreationAutoSigned`; CI run
46109206356). Review of `eef9afb1`, red commit `95837855`: with forwarder requests in the
environment, both green configs failed `NoForwarderAutoSigned` against the outer-selector-only
D2 #7 guard; and on the one-deploy constants, `CallTimeTargets` and `WidenLive` were not caught
(no error, 1,631,412 states). The green commit refuses forwarders and adds the two-deploy
configs.

**Split from the B-1/B-2 module.** Before the review the B-3 part was written into
`WebSigningBudget.tla`, an L0 file. It now lives here and the base module is byte-for-byte
main's. On the split commit `eea583d3`, before the review fixes, the green `WebSigningBudgetB3`
config had 466,860 distinct states, depth 21, the same as the in-place model. `_Mixed` went from
106,536 to 88,928 because B-1/B-2 signature events no longer carry the B-3 fields.

## Abstractions (what the B-3 part does not prove)

- **One extra defect per request.** `RequestCall` raises any target (own, foreign, or a
  creation) at any gas, plus at most one of: another origin, another chain, value, raw-ack
  calldata, a never-covered selector, or a forwarder wrapping a call of any class. This loses
  no behaviour that matters: every B-3 check is a conjunct over one field, so a request with two
  defects is refused whenever either single-defect request is, and a refused request only adds
  one pending HIC-1 ceremony, the same successor as a single-defect refusal.
- Selector classes and the granted function list are one abstract value (`"plain"` is granted
  and not excluded, `"approve"` stands for every other class). A forwarder is a flag on the
  request plus the class of the one inner call that runs; nesting depth and multi-call batches
  add nothing, since any forwarder is refused. The names and argument shapes in ADR D2 #7, the
  function list of D2 #6, ABI decoding, the code-hash pin and the proxy refusal (D2 #5), the
  no-standing-approval check (D2 #12) and the call simulation of O-6 are unit and property
  test obligations for WP06b; they read the ABI or chain state per request.
- Gas is one worst-case number per call. Fee markets, nonce assignment, broadcast and mining
  are not modelled; ADR D7 says what the records show for each.
- One wallet. Sessions stand for principals; cross-wallet isolation is not here.
- Voiding on session end, envelope revoke, an HIC level raise, a wallet change or a code-hash
  change is modelled only as `RevokeCall` and `RevokeAllB3`.
- The grant's `personal_sign` over the terms (ADR D3) is the HIC-1 member action `GrantCall`;
  the signature itself is not modelled.

## Serialization (`WebSigningBudgetB3Serial`, after security#201)

The security#201 review (P1) found that the pre-sign simulation sees one state: budgeted call 1
`setPlugin(evil)` (a ticked plain function) unmined, call 2 `run()` simulated against the old
plugin, on chain it runs `evil`. `WebSigningBudgetB3Serial.tla` `EXTENDS WebSigningBudgetB3`
(not edited) and models the fix the ADR now states.

- Constants `Pointing` (contracts that CALL an address held in storage), `Delegating` (contracts
  that DELEGATECALL one), `ThirdPartyWrites`, `SMutant`. Variables `ptr` (what each held address
  points to: `"seen"`, code the simulation accepts, or `"evil"`), `mined` (record ids final on
  chain), `simlog` (what the simulation saw), `ranlog` (what the call reached on chain).
- `DecideCallS` is `DecideCall` behind `ExtraOk`: no unsettled budgeted call of the wallet (D2
  #13), the target is not `Delegating` (D2 #5), and the simulated trace stays in the target set
  (D2 #14). A request that fails one of these is an ordinary pending ceremony.
- `MineCall` makes signed calls final in nonce order; the call reaches what its target's held
  address points to at that moment and may rewrite it. `ThirdPartyWrite` lets anyone write a held
  address at any time when `ThirdPartyWrites` is on.
- B-3 only: B-1 SIWE and B-2 x402 are not wallet transactions, take no nonce and run no contract
  code; their composition with B-3 is checked by `WebSigningBudgetB3_Mixed`.

| Invariant | Statement | Mutant (`SMutant`) |
|---|---|---|
| `SerialInFlight` | at most one budgeted call of the wallet is unsettled (reserved, signed and not final, or of unknown outcome) | (checked in both green configs) |
| `NoStorageDelegationTarget` | no auto-signed call targets a `Delegating` contract | (checked in both green configs) |
| `NoUnseenDelegatedCode` | no budgeted call runs delegated code the simulation did not accept, even with third-party writes | `StorageDelegation` (delegating targets allowed, serialization and simulation kept, third-party writes on); `SimOnLatest` (the pre-review design: no serialization, delegation allowed; the review's two-call path, no third party) |
| `RanAsSimulated` | without third-party writes, each call reaches on chain what its simulation saw | `NoSerial` |
| `NoOutOfSetCallee` | without third-party writes, no call reaches code outside the target set | `NoSim` |

Witnesses: `_ReachTwoMined` (two budgeted calls become final one after the other) and
`_ReachThirdParty`, the residual, stated rather than hidden: with green guards and third-party
writes on, a `Pointing` target's CALL reaches a contract outside the target set
(`NoOutOfSetCallee` violated). The green `_ThirdParty` config checks everything except
`RanAsSimulated` and `NoOutOfSetCallee`.

`python3 src-tauri/formal/tlc_expect.py WebSigningBudgetB3Serial --markdown`, same TLC and jar
as above, build host 2 pinned to 4 cores, 2026-11-28: **8 of 8 configs match**, every action
taken in a green config, frame lint clean, 46 s wall clock.

| Config | Expected | TLC result | Distinct states | Depth |
|---|---|---|---|---|
| `WebSigningBudgetB3Serial` | no error | no error | 67,596 | 20 |
| `WebSigningBudgetB3Serial_ThirdParty` | no error | no error | 307,344 | 23 |
| `WebSigningBudgetB3Serial_MutNoSerial` | violated RanAsSimulated | violated RanAsSimulated | 35,928 | 14 |
| `WebSigningBudgetB3Serial_MutNoSim` | violated NoOutOfSetCallee | violated NoOutOfSetCallee | 33,981 | 14 |
| `WebSigningBudgetB3Serial_MutSimOnLatest` | violated NoUnseenDelegatedCode | violated NoUnseenDelegatedCode | 64,741 | 14 |
| `WebSigningBudgetB3Serial_MutStorageDelegation` | violated NoUnseenDelegatedCode | violated NoUnseenDelegatedCode | 17,538 | 9 |
| `WebSigningBudgetB3Serial_ReachThirdParty` | violated NoOutOfSetCallee | violated NoOutOfSetCallee | 16,894 | 10 |
| `WebSigningBudgetB3Serial_ReachTwoMined` | violated W_AtMostOneCallMined | violated W_AtMostOneCallMined | 33,296 | 13 |

Abstractions: one wallet and one session (per-wallet and per-grant serialization coincide
here; the ADR picks per wallet). The member's own HIC-1 transactions are not modelled as writers;
ADR D2 #13 makes them block budgeted calls until final, so they add no state the simulation misses. A held address is one abstract value per contract; the
simulation's value rule, the event and balance checks of D2 #14, finality depth, fee
replacement (D2 #15) and the bytecode scan of D2 #5 are WP06b test obligations, not modelled.
