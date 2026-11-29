---
created: 2026-11-27T00:00:00Z
branch: feat/v60-l2-wp06a-b3-adr
author: Larry Klosowski + Claude Opus 5.5
status: proposed (owner decision D-4 of 2026-11-27 chose this scope; the text awaits owner review and the sign-off block; nothing is wired)
planset: 2026-11-07-v060
wp: L2-WP06a (AR-E2.3, D7)
amends: ADR-2026-09-30-rule3-budgetable-signatures.md D1 (accepted 2026-10-01; that file is not edited)
reads_with: ADR-2026-10-04-rule3-amendment-1-budget-ambiguities.md, ADR-2026-08-29-session-ceremony-budget.md
formal: src-tauri/formal/WebSigningBudgetB3.tla (EXTENDS WebSigningBudget.tla, which is not edited), src-tauri/formal/WebSigningBudgetB3Serial.tla (EXTENDS WebSigningBudgetB3.tla), src-tauri/formal/WebSigningBudgetB3*.cfg, src-tauri/formal/WebSigningBudgetB3.md
blocks: L2-WP06b (wiring, private, owner sign-off)
---

# ADR-2026-11-27: Rule-3 amendment 2, budgeted contract calls (B-3)

## Status

**Proposed, 2026-11-27.** The owner chose the scope on 2026-11-27 (decision D-4 in the 0.6.0
owner decision queue, `citrate-federation/.agentile/planset/2026-11-07-v060/10_OWNER_QUESTIONS.md`):
a chain HIC-2 budget covers zero-value calls to the member's own deployed contracts only, within
a budget and an expiry, and deploys and value always go through the SignatureCeremony. This ADR
writes that decision down as an amendment to the closed list, with the checks, the grant, the
records and the formal obligation. It is binding only when the sign-off block at the end is
complete. Owner decision D-1 makes the owner the human reviewer for this class of change.

Nothing is implemented. The wiring is L2-WP06b, which is private, starts only after this ADR is
accepted, and ships behind a flag that is compiled off by default. Until then every transaction
stays HIC-1 and the two Rule-3 tripwires
(`core_g2_session_budget_is_not_wired_into_the_production_signer`,
`rule3_tripwire_no_ceremony_bypass_except_budgeted_web_sign_in`) stay as they are.

The threat notes for this amendment are kept in the private federation security repository.
This ADR states the design response without restating them.

## Context

### Rule 3 after ADR-2026-09-30

ADR-2026-09-30 D1 allows exactly two budgetable kinds: B-1 hardened SIWE and B-2 capped x402.
Everything else is HIC-1, explicitly "every transaction (including value-0 and gasless ones)".
D1 also says that adding a kind needs a new ADR with its own sign-off, and that no flag, setting
or constant can widen the list. This is that ADR. It adds one kind and changes nothing else in
ADR-2026-09-30 or its amendment 1.

### What 0.6.0 needs

The 0.6.0 HIC model gives an agent session an HIC-2 envelope: a member-granted set of action
classes, scope, budget and expiry inside which the agent acts without a card per action
(L2-WP05). For chain work the common loop after a deploy is many small calls to the contract the
member just published: set a parameter, mint a test item, call a view-changing function while
iterating on a front end. Today each one is a SignatureCeremony card. The 0.6.0 lane file
proposed budgeted calls to the member's own contracts as the narrow fix (L2-WP06a, question Q-3)
and the owner accepted it (D-4).

### What exists in the tree

- `SessionBudget` (`kit/src/ceremony.rs`), the dormant generic primitive of ADR-2026-08-29. Its
  `covers` checks origin, kind, chain, ops left and expiry. It does not look at the transaction:
  a budget over `Transaction` would cover a creation, a value transfer or an approval. The model
  keeps that reading as mutant `Covers`, and TLC shows it auto-signing a creation.
- `request_siwe_budgeted` (`kit/src/ceremony.rs`) and `kit/src/web_budget.rs`: the B-1 shape this
  ADR copies (one lock, write-ahead reservation and record, re-read the clock, one gated signer,
  any failure is an ordinary pending ceremony).
- Durable deploy records (`src-tauri/src/deploy_records.rs`, CORE-A3): for each confirmed
  creation, the address, deployer, init code and its hash, the ABI from the forge artifact, and
  the READY gate record for exactly that init code.
- The deploy gate (`src-tauri/src/deploy_gate.rs`, `DeployGate.tla`): a 40204 deploy opens a
  ceremony only with a READY record for exactly the init code.

## Decision

### D1. The closed list, amended

ADR-2026-09-30 D1 gains one row:

| # | Kind | Wire form | Signed by | Budget object |
|---|---|---|---|---|
| B-3 | **Budgeted contract call** | EIP-155 transaction on chain 40204, `value = 0`, `to` = a contract in the budget's target set, calldata that decodes under that contract's ABI | member wallet key, via the ceremony | `CallBudget` (per agent session) |

**Still HIC-1, always**, and never coverable by a B-3 budget:

- every contract creation (every 40204 publish is its own per-deploy ceremony behind a READY
  gate record, unchanged);
- any transaction with non-zero value;
- approvals, allowances, permits and operator grants of any standard;
- asset transfers of any standard, ownership and role changes, upgrades, and governance calls
  (D2 #7 lists the selector classes);
- forwarders on the target, whatever they wrap: multicall, batch, aggregate and
  arbitrary-call functions (D2 #7);
- a transaction to any contract outside the budget's target set, on any chain other than 40204,
  or submitted as a generic `Transaction` intent rather than through the B-3 request type;
- calldata that does not decode under the target's ABI (there is no raw-ack inside a budget).

The closed list is now B-1, B-2 and B-3. Adding a fourth kind still needs a new ADR.

### D2. The B-3 checks

A B-3 request is covered only if every check holds at decision time, under the budget lock.
Any failure gives an ordinary pending ceremony carrying the same transaction (HIC-1). Checks 1
to 11 match the comments in `WebSigningBudgetB3.tla` (`CallChecks`); checks 13 to 15 and the
delegation part of #5 are in `WebSigningBudgetB3Serial.tla` (`ExtraOk`).

| # | Check | Notes |
|---|---|---|
| 1 | **Origin.** The request came in on the authenticated channel of the agent session whose envelope holds the budget (`agent:<session>`), as core attests it. | The sidecar names the budget it claims; core compares it with the session it attests. Pages, external MCP clients, other sessions and the member's own UI are never covered. A budget is never inherited across sessions or principals. |
| 2 | **Chain 40204.** | Core sets the chain id itself. The request type has no chain field. |
| 3 | **Value 0.** | Core sets `value = 0` itself. The request type has no value field. |
| 4 | **No creation.** | The request type has a required `to`; a transaction with an empty `to` cannot be expressed. A decoded transaction without `to` is HIC-1. |
| 5 | **Own target, granted.** `to` is in the budget's target set. | The set is chosen at grant (D3) from the deploy records where the deployer is this wallet, the creation succeeded on 40204 and a READY gate record exists for exactly that init code. A contract deployed later is not covered until a new grant. Core also re-reads the runtime code hash at `to` and refuses a call when it differs from the hash recorded at grant. A proxy is never offered at grant: a contract whose ABI has an upgrade function, or whose EIP-1967 implementation, admin or beacon slot is non-zero, since a code-hash pin does not see an implementation change behind it (O-2, confirmed by owner 2026-11-28). **No storage-held delegation:** a contract whose runtime code contains a `DELEGATECALL` (0xF4) or `CALLCODE` (0xF2) instruction is never offered at grant and is refused at call (the code-hash pin keeps the grant-time scan valid). The scan walks the whole runtime code linearly, skipping `PUSH` immediates, the same walk the EVM's `JUMPDEST` analysis does, so a reachable instruction cannot hide inside push data. It does not strip the metadata tail: a tail whose length is only declared by the last two bytes can hide reachable code (code built without metadata, or a jump into author-chosen hash bytes; independent re-check 7251120728, P2-E). Bytes in metadata or unreachable code can therefore cause false refusals, a usability cost this ADR accepts; a validated strip (the tail parses as solc CBOR, a terminating instruction precedes it at an instruction boundary, and it holds no valid `JUMPDEST`) may be proposed in WP06b with the test `metadata_strip_never_hides_reachable_code`. This refuses hand-rolled proxies and plugin patterns whose delegate address lives in an arbitrary storage slot, which neither the EIP-1967 check nor a simulation can bound (Alternative 8), and also contracts that link external libraries, a usability cost this ADR accepts. **No outgoing calls (second independent review of core#844, P2-2):** the same scan refuses, at grant and at call, a contract whose runtime code contains `CALL` (0xF1), `CREATE` (0xF0), `CREATE2` (0xF5) or `SELFDESTRUCT` (0xFF). `STATICCALL` (0xFA) passes this scan: it cannot change state, emit an event or move value. What it may reach is the job of #14: a `STATICCALL` frame is allowed only to a target in the set or to a standard precompile (0x01 to 0x0a), and any other callee refuses the call. So a budgeted call has exactly one state-changing frame, the target's own function the member ticked; no inner frame exists that could reach a selector the member excluded, another target, or a contract outside the set, and the selector checks of #6 and #7 hold for every frame the budget covers. This is stricter than checking each frame of the trace (#14), which is a point-in-time signal (Alternative 10). Cost: only self-contained contracts (their own storage and events, read-only calls out) can be targets; a contract that calls a token, another of the member's contracts or any other address stays HIC-1 per call. |
| 6 | **Decodable and granted.** The selector is a function of the target's ABI from its deploy record, the arguments decode under it, and the function is in the budget's function list for that target. | No raw-ack inside a budget. The grant card lists the target's state-changing functions, minus the never-covered classes of #7, and only the functions the member ticks are covered. A function of the member's own contract that moves funds the contract holds (a `withdraw(to)`, say) can be ticked, but a call to it is refused by #14 whenever its trace moves value, so in practice such calls are HIC-1. A selector that is not in the ABI (dispatch through `fallback` or `receive`) does not decode, so it is never covered. |
| 7 | **Never-covered selector classes.** | Approvals and allowances (`approve`, `increaseAllowance`, `decreaseAllowance`, `setApprovalForAll`, `permit`, operator functions), asset transfers (`transfer`, `transferFrom`, `safeTransferFrom` and batch forms), ownership and roles (`transferOwnership`, `renounceOwnership`, `acceptOwnership`, `grantRole`, `revokeRole`, `renounceRole`), upgrades (`upgradeTo`, `upgradeToAndCall`, `changeAdmin`), and governance (`propose`, `castVote*`, `queue`, `execute`, `delegate`, `delegateBySig`). **Forwarders**, whatever they wrap: `multicall`, `batch`, `aggregate` and their variants, and any function whose ABI takes calldata (`bytes` or `bytes[]` meant to be dispatched, `Call[]`-style structs) or a target address plus bytes (`execute(address,bytes)`, `call`, `functionCall`, `delegate`-style dispatch). A forwarder on the member's own contract can wrap any call above, and checking only the outer selector would let it through. Forwarders are refused outright, at grant (not offered on the card) and at call; core never decodes the inner calls to cover them (Alternative 7). The list is a constant in the signer's module and only grows; a function with one of these names or selectors, or with a forwarder's argument shape, is refused whatever its arguments. |
| 8 | **Budget live.** Granted, not revoked, not expired. | Expiry at most 24 h after the grant. |
| 9 | **max_ops.** Fewer than `max_ops` calls signed under this budget. | `max_ops` at most 20. |
| 10 | **Gas cap.** The worst-case cost of this call (`gas_limit * max_fee_per_gas`, both set by core from its own estimate and a per-call ceiling) plus what is already reserved under this budget stays within the budget's gas cap. | Reserved write-ahead, never refunded (over-count is the safe direction). Gas is paid from the member's balance. |
| 11 | **Taint, strict.** The session's context holds no untrusted content. | No exemption of the O-3 kind. A tainted session's calls are HIC-1 for the rest of the task. |
| 12 | **No standing approval to any target.** The wallet holds no live allowance or operator approval naming any contract in the budget's target set. | With an approval in place, a call to the member's own contract could move the member's assets, which D1 excludes. All targets, not only `to`: with D2 #5 a call cannot reach another target, so this is defence in depth, kept in case a target's code ever gets past that scan. **Inventory:** every log on 40204, from any contract and from genesis of the current chain, with `owner` = the wallet and the spender or operator = a target: (a) `Approval(address indexed owner, address indexed spender, ...)`, where two indexed topics is ERC-20 and three (indexed `tokenId`) is ERC-721; (b) `ApprovalForAll(owner, operator, bool)` (ERC-721 and ERC-1155); (c) Permit2's `Approval(owner, token, spender, amount, expiration)` and `Permit(owner, token, spender, amount, expiration, nonce)`, the second emitted when an allowance is set by a signed `permit`. The query filters on topics, not on a token list, so an asset core never saw is found. **Confirmation** by the current value, per standard: ERC-20 `allowance(wallet, target)`; ERC-721 `getApproved(tokenId)` equal to the target while `ownerOf(tokenId)` is the wallet; `isApprovedForAll(wallet, target)`; Permit2 `allowance(wallet, token, target)` with an unexpired expiration. A live approval refuses. **Incomplete means HIC-1:** a failed or partial log query, logs not served back to genesis (pruned node), or a confirmation call that fails, reverts or returns a non-standard value. Not covered: a token that grants allowances without emitting these events, and signed permits never submitted (both stay residual; #14 still refuses a call whose trace moves any token). |
| 13 | **Serialized, wallet settled.** No transaction of this wallet is unsettled: the wallet's next nonce equals its nonce at the latest final block, and no budgeted-call record is reserved or `outcome_unknown`. | This covers budgeted calls and the member's own HIC-1 transactions alike (a refused agent call the member then approved included), per wallet across all of the wallet's B-3 budgets (stricter than per grant, since the nonce is per wallet). So the next budgeted call is decided, and simulated (#14), only when every earlier transaction of the wallet is final. **Settling:** a budgeted call settles when it is final, or when another transaction at its nonce is final. Core rebroadcasts a signed budgeted call that is not included; if it is still not included after a bounded wait (a WP06b value), the budget card offers the member a cancel (an HIC-1 zero-value self-transfer at that nonce, higher fee). Whichever transaction at that nonce becomes final is recorded; if the budgeted call wins the race, it is recorded as mined, with the op and gas it already reserved. An `outcome_unknown` record keeps the wallet on HIC-1 for budgeted calls until the member resolves it on the card (the same cancel). **One nonce allocator (Codex review of core#844, P1).** Core keeps one nonce allocator per wallet, under the budget lock. **Durable (second independent review, P2-1):** each nonce the allocator hands out is a reservation `(wallet, nonce, path, record id)` written and fsync'd in the same hold, before the signature; it ends only when a transaction at that nonce is final (or under O-7). On start, before it issues any nonce, core rebuilds the allocator from those reservations and the fsync'd `submitted_log`, reads the node's pending and latest nonces for the wallet, and takes the next nonce as the larger of one past the highest reservation and the node's pending nonce; until every reservation found on start is resolved (final, or released under O-7), budgeted calls for the wallet are HIC-1. A reservation that cannot be read means no budgeted calls for the wallet (HIC-1) and the member path signs only with the member's confirmation of the nonce shown. Model: `known` in `WebSigningBudgetB3Serial.tla` survives `CrashS`; mutant `VolatileAlloc` (reservations in memory only) is caught by `UniqueNonces`. Every transaction of the wallet that core signs takes the lock, takes its nonce from the allocator and is signed before the lock is released: a budgeted call (the settled check, the simulation of #14, the nonce and the signature in one hold) and the member's own HIC-1 transactions alike, on every path that signs one: `approve_and_broadcast()` (through `approve_and_broadcast_gated`) and the split path `sign_prepare_sync` -> `approve_and_sign` (a signed transaction parked, unsent, for the page to send). Both sign through one boundary, `sign_consumed`, and the hold is taken there (independent review of core#844, P1-3). **Hold bound (review P3-5):** a budgeted call holds the lock for at most the timeout of the #14 simulation plus the bounded log read of #12 (both WP06b values; an incomplete read is HIC-1, so neither waits longer), so a member's approval waits at most that long behind one budgeted call. The allocator counts every transaction signed here, broadcast or not; on each hold it takes the larger of its own next nonce and the node's pending nonce, never the node's alone, so a signed transaction the node has not seen yet still holds its nonce. A nonce is held from the signature until a transaction at that nonce is final, or until it is released under O-7. A signing that fails before a signature exists releases the nonce in the same hold. **Release and cancel (O-7, decided by the owner 2026-11-29):** a reserved nonce whose signed transaction no node ever accepted (a parked transaction that expires after `PREPARED_TTL` or that the member rejects, a send every node refuses definitively, a crash after signing with no accepted send in the fsync'd `submitted_log`, a call discarded by a revoke) is released in a hold of the lock; the allocator then offers the lowest nonce at or above the wallet's nonce at the latest final block that no transaction which may still land holds, and never below the node's pending nonce when no held transaction explains it (a send the allocator does not know about), so a released nonce below a sent transaction is reused and the gap is filled by the wallet's next transaction. A transaction a node accepted that does not land is offered to the member as "Cancel pending": a zero-value self-transfer at the same nonce with a higher fee, an HIC-1 signature. **Page-supplied nonce (O-8, decided by the owner 2026-11-29):** for every wallet, a nonce the requesting page supplies (`NonceSource::Supplied` in `sign_consumed`) is refused unless it equals the allocator's next nonce for that wallet, and is never overridden silently (the page gets an error naming the expected nonce); a lower nonce only as the member's explicit replace of the named pending transaction, shown on the card (#15). One way around the allocator remains: a second install of the same wallet restored from the recovery phrase, which runs its own allocator (out of scope here; #13's settled check sees that install's broadcast transactions, not its unbroadcast ones). |
| 14 | **Simulated on that state, no value movement.** `eth_call` of the exact transaction (same from, nonce, gas, calldata) with a call tracer on 40204, against the current head, once #13 holds (so every transaction of the wallet is final and in that state). Refused when the trace: calls (`CALL` or `STATICCALL`) or creates any contract outside the target set, the standard precompiles 0x01 to 0x0a excepted for `STATICCALL`; contains `DELEGATECALL`, `CALLCODE` or `SELFDESTRUCT` at any depth; carries non-zero value on any internal call (also between targets); emits `Transfer`, `TransferSingle`, `TransferBatch`, `Approval` or `ApprovalForAll` from any contract; changes the native balance of the wallet other than by gas, or of any target; or reverts. | The simulation is a point-in-time signal, not an execution-time guarantee. With #13 the state it sees includes every write of this wallet's transactions; it does not include writes a third party makes between the simulation and inclusion (a reorg of head blocks below finality widens that window to the reorged blocks). A simulation that cannot run (node error, tracer unavailable, timeout) means HIC-1. The trace is kept in the decision record. **Block context is a separate residual (Codex review of core#844, P1).** Serialization covers the wallet's own earlier writes, not the block the call lands in: a target whose code reads `TIMESTAMP` (0x42), `NUMBER` (0x43), `PREVRANDAO` (0x44), `BLOCKHASH` (0x40), `COINBASE` (0x41), `GASLIMIT` (0x45), `BASEFEE` (0x48), and `BLOBHASH` (0x49) or `BLOBBASEFEE` (0x4A) where 40204 enables them, can take another branch at inclusion than in the simulation, with no transaction in between, and that branch can change what the target's own code does (with D2 #5 it cannot call out or move value). The same holds for a value a `STATICCALL` reads from another target in the set, which a third party can change by calling that target's public functions between the simulation and inclusion (a target cannot call out, so only its own storage and events can come out differently). Such targets are not refused (deadline and epoch logic is common in the member's own contracts); the grant card says so for each one, found by the same instruction scan as #5 (`GAS` is not counted), and for each target whose code has a `STATICCALL`. The no-value and in-set rules of this check are therefore guarantees about the simulated environment, not about execution. |
| 15 | **Member transactions first.** No HIC-1 transaction of the same wallet is pending (implied by #13, stated for the other arrival order). | The member's transaction takes the lock and the allocator of #13, so it never lands between a budgeted call's settled check and its signature, and an allocator nonce never collides with one a signed budgeted call holds unless the member chooses replacement (a page-supplied nonce must equal the allocator's next nonce, O-8). If the member signs an HIC-1 transaction while a budgeted call is unsettled, core gives the member's card the choice to replace the budgeted call (same nonce, higher fee, the member's transaction takes that nonce; if it is final first the budgeted call is recorded as replaced, its op and gas stay charged) or to queue behind it. With #13 a member transaction waits behind at most one budgeted call. |

Budget values (default `max_ops`, default gas cap, per-call gas ceiling) are not set here. They
come from the default budget values WP, as ADR-2026-09-30 O-2 did for B-1 and B-2. Until that
WP sets them, a grant with no gas cap, a zero cap, an empty target set or an empty function list
is refused (fail closed); no code path supplies a default.

**Voiding.** Besides `budget_revoke` and "Stop all", a B-3 budget is voided when: its session
ends; its envelope is revoked; the session's HIC level is raised to HIC-1 or HIC-0 (raising
control applies at once, 04_HIC_MODEL L-1); the wallet is unlinked or changes; the chain
allowlist entry changes (for example after a reroll); or a target's runtime code hash changes.

### D3. Grant

A B-3 budget is created by **one HIC-1 ceremony in the native window: the member signs one
`personal_sign` message over the budget's terms** (the ADR-2026-08-29 pattern). The card shows
the session, each target with its contract name and address and its ticked functions,
`max_ops`, the gas cap and the expiry in plain language. For each target whose code reads block
context (D2 #14) it says that the call can behave differently on chain than in its pre-sign
check; a target whose code contains a `CALL` is never on the card (D2 #5). The terms message is domain-separated
(`Citrate B-3 call budget v1`), names the budget id, the wallet, chain 40204, the session, each
target with its runtime code hash and its function selectors, `max_ops`, the gas cap and the
expiry, and is accepted once.
It is not a valid EIP-4361 message and cannot be a transaction.

This differs on purpose from ADR-2026-09-30 O-4, where a B-1 or B-2 grant is an approval-card
decision with no signature. B-3 budgets spend gas from the member's balance and act on chain, so
the signed terms are kept with the budget as the member's own evidence of what was authorized,
and go into the nightly anchor batch with the records. Question O-1 below asks the owner to
confirm this or to use the card-only grant.

A grant never widens a live budget: a new target set, a higher cap or a later expiry needs a
new grant, which starts a new generation. Rolling counts and gas reservations are kept per
generation and are never reset by a regrant of the same generation.

### D4. Storage, revocation and records

The same rules as ADR-2026-09-30 D4 apply, with `CallBudget` as a third, separate budget type
so that none of the three can be widened into another:

```text
CallBudget { id, session, wallet, chain_id: 40204,
             targets: [(address, code_hash, selectors)],
             max_ops, used_ops, gas_cap, gas_reserved, expires_at,
             terms_signature, revoked_at }
```

- Storage in core only, integrity-protected like the B-1 and B-2 budgets. Missing, unreadable
  or failing the integrity check means no budgets (HIC-1). Counters and reservations persist
  across restarts, and so do the nonce allocator's reservations (D2 #13, written before each
  signature).
- Revocation is immediate and takes the same budget lock as every auto-signature (amendment 1,
  A-5 and A-8 apply unchanged).
- Every auto-signed call writes a decision record **before** the signature (write-ahead; no
  record, no signature). The record carries the call itself: budget id, session, target,
  function name and decoded arguments, calldata digest, gas reserved, signer address, nonce, and
  after broadcast the transaction hash. Records are hash-chained with the B-1 and B-2 records,
  shown in Settings, Budgets and in the HIC decisions view, and included in the nightly anchor.
- The "Signed for you" notification for a call carries the summary and a deep link only. It
  never carries an approve or reject action (the F-13 contract with the notification layer).

### D5. Where it hooks into the ceremony

- A new entry point `SignatureCeremony::request_call_budgeted(vault, gate, req, clock) ->
  BudgetedOutcome` (L2-WP06b), mirroring `request_siwe_budgeted`: evaluate every D2 check and
  the budget under the budget lock, reserve write-ahead (op, gas, record), re-read the clock and
  the revocation state, sign through the one gated transaction signer, close the record. Any
  failure returns an ordinary pending ceremony with the same transaction.
- Core builds the transaction: chain id, nonce, `value = 0`, gas limit and fee fields. The
  sidecar supplies only `{session, target, calldata, gas hint}`.
- `request()`, `approve()` and `approve_and_broadcast()` keep their semantics, with one change:
  for a wallet transaction, the budget lock and the per-wallet nonce allocator of D2 #13 are taken
  in `sign_consumed`, the one boundary that `approve_and_broadcast()` and the split path
  `sign_prepare_sync` -> `approve_and_sign` both sign through (`approve()` signs only
  `personal_sign` and refuses a transaction), and the signature is made
  before the lock is released. So no member path and the B-3 path sign two allocator nonces at
  once (a page-supplied nonce must equal the allocator's next nonce, O-8). WP06b tests:
  `page_supplied_nonce_other_than_next_is_refused_on_every_wallet`,
  `never_accepted_nonce_is_released_and_gap_filled`, `cancel_pending_is_same_nonce_zero_value_higher_fee`,
  `prepared_unsent_member_tx_holds_its_nonce_and_b3_falls_through_to_hic1` (prepare, leave
  unsent, the next budgeted call is HIC-1), next to `member_approval_and_budgeted_call_never_share_a_nonce`. `IntentKind`
  gains no budgeted variant; a generic `Transaction` intent can never reach the B-3 path.
- The HIC engine is unchanged in kind: chain effects still return `Ask{SignatureCeremony}` at
  every level (engine invariant H-1). The budget decision is inside the ceremony, not in the
  engine and not in any notification path.
- The two Rule-3 tripwires are **replaced by stricter ones in the same reviewed change** that
  wires the path, never deleted: `session_budget_reaches_the_signer_only_through_request_call_budgeted`
  and `rule3_tripwire_no_ceremony_bypass_except_siwe_and_budgeted_calls`, plus the WP06b set
  (`creation_is_never_budget_covered`, `value_transfer_is_never_budget_covered`,
  `raw_ack_intent_is_never_budget_covered`, `forwarder_is_never_budget_covered`,
  `foreign_target_falls_through_to_hic1`, `delegatecall_target_is_never_offered_or_covered`,
  `calling_target_is_never_offered_or_covered`, `allocator_rebuilt_from_reservations_on_start`,
  `stop_all_discards_unsent_budgeted_calls_and_stops_rebroadcast`,
  `second_call_waits_until_first_is_final`, `agent_write_before_inclusion_is_seen_by_next_simulation`,
  `member_tx_not_final_blocks_budgeted_call`, `unincluded_budgeted_call_offers_cancel`,
  `replacement_race_records_the_final_transaction`, `third_party_write_after_simulation_is_recorded`,
  `token_transfer_inside_target_set_is_refused`, `withdraw_ticked_but_moving_value_is_refused`,
  `approval_for_all_naming_target_falls_through_to_hic1`, `erc721_single_approval_is_confirmed_by_get_approved`,
  `permit2_allowance_naming_target_falls_through_to_hic1`,
  `value_transfer_inside_target_set_is_refused`, `approval_outside_any_token_list_is_found`,
  `approval_read_failure_falls_through_to_hic1`, `member_tx_pending_first_then_budgeted_call`,
  `budgeted_call_pending_first_then_member_tx`,
  `record_written_before_signature`, `revoke_wins_over_concurrent_sign`,
  `member_approval_and_budgeted_call_never_share_a_nonce`,
  `member_approval_waits_while_budgeted_call_is_between_check_and_signature`,
  `unbroadcast_signed_call_keeps_its_nonce`, `allocator_takes_max_of_local_and_node_pending`,
  `block_context_target_is_disclosed_on_grant_card`).
- The path ships behind `CITRATE_HIC2_CHAIN_CALLS`, compiled default **off**, turned on only
  after owner sign-off of WP06b.

### D6. What the sidecar may request, and what it never does

| The sidecar MAY | The sidecar NEVER |
|---|---|
| submit `{session, target, calldata, gas hint}` and receive a transaction hash or a pending CeremonyId | supply the chain id, the value, the nonce, the fee fields or raw transaction bytes |
| read its own session's budget status (exists, remaining ops and gas, expiry) | create, widen, extend or un-revoke a budget, or add a target |
| ask the member for a budget (raises the HIC-1 grant card in the native window) | approve or reject any ceremony, or name "the latest" one |
| see its own session's records | read another session's budget or records, or the budget store |

### D7. Failure modes

| Failure | Behaviour |
|---|---|
| Vault locked | No signature; the pending ceremony also fails closed until unlocked. |
| Budget store or deploy records missing, unreadable or failing integrity | No B-3 budgets, no own targets: HIC-1. |
| Any D2 check fails, cap or count exhausted | HIC-1 with the reason on the card. |
| Target code hash changed since the grant | The budget is voided; HIC-1. |
| An earlier transaction of the wallet (budgeted or the member's) is not final, or a budgeted call's outcome is unknown | HIC-1 for this call (D2 #13); a budgeted call settles when it or another transaction at its nonce is final; the card offers a cancel when it is stuck. |
| Simulation or approval read cannot run, or is incomplete | HIC-1 (D2 #12, #14). |
| Decision-record write fails | No signature (write-ahead). |
| Crash after reservation, before signing | Reservation stays counted; the record becomes `outcome_unknown` on recovery (amendment 1, A-3). |
| Crash after signing, before broadcast | Record exists; the signed transaction may be lost to the caller; op and gas stay charged. With no accepted send its nonce is released and the gap filled (O-7). |
| Broadcast fails or the transaction is never mined | Record shows the failure; op and gas stay charged; a retry is a new request against the budget. A nonce no node accepted is released and the gap filled; an accepted transaction that does not land gets "Cancel pending" (O-7). |
| Revoke races an auto-sign | Linearized on the budget lock; after the revoke commits, no auto-sign for that budget. |
| Sidecar compromised | Bounded by the session, the granted targets, the selector exclusions, `max_ops`, the gas cap and the expiry; every call recorded; "Stop all" ends it, including sends core still holds (next row). |
| "Stop all" or a revoke while a budgeted call is signed but not yet sent, or sent and waiting for a rebroadcast (second independent review, P2-3) | In the same hold as the revoke, core discards every signed budgeted call of the revoked budgets that no node has accepted (never sent, or every send refused) and stops rebroadcasting the rest; it never sends or re-sends a call of a revoked budget. A call a node already accepted can still be included, and is recorded if it is. The discarded call's reserved nonce is released and the gap is filled by the next transaction of the wallet (O-7). Model: `Broadcast` refuses a call revoked after its signature; mutant `RebroadcastAfterStop` is caught by `NoSendAfterStop`. |

### D8. Formal obligation: `WebSigningBudgetB3.tla`

`WebSigningBudgetB3.tla` `EXTENDS WebSigningBudget` and does not edit it, so the B-1 and B-2
configs and their mutants still check exactly the accepted model. The closed list is the base
`ClosedList` plus one kind (`ClosedListB3`), and `OnlyClosedListB3` ranges over
`{Siwe, X402, BudgetedCall}`. The B-3 path is a separate action (`DecideCall`, the model of
`request_call_budgeted`) under the same budget lock as `Decide`, writing the same reservation
log, decision records and signer log, closed by the same `Return`. The environment raises
adversarial call requests: creations, foreign targets, value, other chains, raw-ack calldata,
approval-class selectors, forwarders that wrap any call, another session's budget, any gas.
One green config has two member deploys, so a contract deployed after a grant is in the
state space (and a witness shows it is reached).

`WebSigningBudgetB3Serial.tla` `EXTENDS WebSigningBudgetB3` and adds D2 #13 and #14 and the
delegation refusal of #5 (after security#201, P1). It replaces `DecideCall` by `DecideCallS`
(the same step behind `ExtraOk`) and adds the chain: `MineCall` makes signed calls final in
nonce order, and a mined call may rewrite its target's storage-held address (the
`setPlugin(evil)` then `run()` path); `ThirdPartyWrite` lets anyone else write that address at
any time (both are refused targets in the design configs, D2 #5, and callable only in the
defence-in-depth configs, `RefuseCalling = FALSE`). Contracts are `Pointing` (they CALL an address in storage) or `Delegating` (they
DELEGATECALL one). After the Codex review of core#844 it also models the member's own
transactions (`MemberSign`, and `MemberPrepare` for the split path, both under the lock and the shared allocator), broadcast (a signed
transaction the node has not seen yet), mining in nonce order across both kinds, the grant-time
delegation filter, and targets that read block context (`EnvReading`).

| Invariant | Statement |
|---|---|
| `OnlyClosedList` | every auto-sign is SIWE, x402 or a B-3 call; a generic `Tx` or `Permit` never is |
| `NoCreationAutoSigned` | no auto-signed call is a contract creation |
| `NoValueAutoSigned` | no auto-signed call carries value |
| `OnlyOwnDeployedTargets` | an auto-signed call's target is in its budget's granted set, and that set holds only contracts this wallet deployed (as of the signature) |
| `ChainPinned` | 40204 only |
| `NoRawAckAutoSigned` | no auto-signed call needs a raw-mode ack |
| `NoDelegationAutoSigned` | no auto-signed call has a never-covered selector or a function outside the granted list (one abstract class in the model), neither itself nor as the call a forwarder runs |
| `NoForwarderAutoSigned` | no auto-signed call is a forwarder, whatever it wraps |
| `SessionBound` | the attested session is the session whose budget paid |
| `GasCapped` | reserved worst-case gas per budget generation never exceeds the cap |
| `CallOpsCapped` | `max_ops` per budget generation (`NeverExceedsCaps` keeps the B-1 and B-2 caps) |
| `RecordBeforeSignature`, `RecordBindsCall` | every auto-sign has its record written first; for a call the record carries the exact call |
| `CallBudgetMonotone` | within a generation a B-3 budget's target set never changes (a later deploy needs a new grant) and the deploy records only grow |
| `TaintDowngrade`, `ExpiredInert`, `RevokeImmediate`, `NoFalseNegative`, `NoDrop`, `BudgetMonotone`, `FallThroughLive` | as in ADR-2026-09-30 D9, checked unchanged over B-3 too |
| `SerialInFlight` (B3Serial) | at most one budgeted call of the wallet is unsettled |
| `NoStorageDelegationTarget`, `NoUnseenDelegatedCode` (B3Serial) | no auto-signed call targets a DELEGATECALL / CALLCODE contract, so no budgeted call runs delegated code the simulation did not accept, even with third-party writes |
| `NoDelegatingGrant` (B3Serial) | no grant ever names a DELEGATECALL / CALLCODE contract (D2 #5 at grant; mutant `GrantDelegating`), and with that filter off the call-time refusal alone still holds the two rows above (`_CallFilterAlone`) |
| `UniqueNonces`, `CallSignedOnSettledWallet` (B3Serial) | no two transactions of the wallet share a nonce, and every budgeted call is signed on a settled wallet, with member transactions in the state space (mutants `NodeNonce`, `NodeNonceLocked` (the nonce source alone), `MemberNoLock`, `PrepareNoLock`, `VolatileAlloc` (reservations lost on a crash); the split path is the action `MemberPrepare`). The allocator is computed from its persisted reservations (`known`), not from the ground truth, so `UniqueNonces` is a check of the allocator, not true by construction. Not modelled: the O-7 release and cancel and the O-8 refusal (decided rules, tested in WP06b by the named tests in D5) |
| `RanAsSimulated`, `NoOutOfSetCallee` (B3Serial; no target reading block context) | every budgeted call reaches on chain what its simulation saw, and nothing outside the target set, given the simulated environment. With the D2 #5 call refusal on they hold by the abstraction (no grantable target holds an address); with it off they are checked positively in the green `_DefenceInDepth` (no third-party writes), and third-party writes break them (`ReachThirdParty`); a target reading block context breaks them as encoded (`ReachEnvBranch`). `NoUnseenDelegatedCode` is checked with the refusal off and third-party writes on in the green `_DefenceInDepthThirdParty` |
| `NoCallingTargetRan` (B3Serial) | no budgeted call ran on a target that can CALL or DELEGATECALL out, so none had an inner frame (D2 #5, P2-2; mutant `CallingTargets`) |
| `NoSendAfterStop` (B3Serial) | core never sends a budgeted call whose budget was revoked after it was signed (D7, P2-3; mutant `RebroadcastAfterStop`) |

TLC must be green on the B-3 configs before any WP06b code merges, and every B-3 mutant must
be caught by the invariant it targets. The configs carry EXPECT lines and run in CI
(`.github/workflows/tla-models.yml`, `tlc_expect.py`). Results and abstractions are in
`src-tauri/formal/WebSigningBudgetB3.md`.

## Alternatives considered

1. **Keep chain HIC-2 as prompts only for 0.6.0.** The safest option, and the behaviour until
   WP06b ships with its flag on. Not chosen as the target because the owner chose budgeted calls
   (D-4), and a card per routine call trains members to click through cards.
2. **Wire the generic `SessionBudget` over `Transaction`.** Rejected. `covers` does not look at
   the transaction. Mutant `Covers` in the model shows it auto-signing a creation.
3. **Any contract, not only the member's own.** Rejected. A third-party contract's behaviour is
   not bounded by anything the member reviewed; the member's own contract passed the full gate
   and a per-deploy ceremony.
4. **Allow value or creations inside the budget.** Rejected by D-4: deploys and value always go
   through the SignatureCeremony.
5. **Targets as "every contract I ever deployed", evaluated at call time.** Rejected in favour of
   a target set fixed at grant, so the member sees every target on the grant card and a later
   deploy is never covered silently.
6. **Smart-account session keys (ERC-4337, ERC-7715).** Deferred, as in ADR-2026-09-30: 40204 has
   no native paymaster or bundler path today.
7. **Cover a forwarder when every inner call is itself covered and decoded.** Rejected. It puts a
   recursive decoder for nested, contract-specific encodings in the signing path, and the inner
   calls run with the forwarder's context (`msg.sender`, or the caller's storage under
   `delegatecall`), which the outer checks do not describe. Refusing forwarders costs the
   member one card per batch. The model keeps the alternative as mutant `ForwardCovered`.

8. **Allow storage-held delegation; record the delegation slot and the code hash at grant and
   refuse when either changed.** Rejected as not implementable: for a hand-rolled proxy or plugin
   pattern core cannot tell which storage slot selects the delegate without reasoning about the
   contract's code, and re-reading one slot per call is still a point-in-time read that a write
   between the read and inclusion defeats (mutant `StorageDelegation`: caught even with
   serialization). Refusing DELEGATECALL / CALLCODE targets outright is stricter and decidable
   from the code.
9. **Simulate on top of the wallet's pending budgeted calls in nonce order instead of
   serializing.** Rejected. It needs a pending-state fork in the signer path, still misses any
   reordering or replacement, and gives the member no nonce isolation. Serializing costs latency
   (one call per finality interval) and is the simpler invariant (mutant `NoSerial`).

10. **Allow targets that CALL out and check the selector of every frame in the trace (D2 #14).**
   Rejected after the second independent review (P2-2). The trace is a point-in-time signal: a
   third-party write or the block context can send the inner call elsewhere at inclusion, so a
   per-frame selector check cannot bound what runs. Refusing `CALL` in the target's code is
   decided from the code, holds at execution, and is buildable with the scan D2 #5 already does.

## Consequences

- Rule 3 reads: every signature needs a per-signature human approval, except the three kinds of
  ADR-2026-09-30 D1 as amended here, inside a member-granted, capped, revocable, recorded budget.
  The custody boundary is unchanged: one gated signer reachable only from the ceremony module, no
  key outside core.
- B-3 bounds which contracts and which functions a budget reaches. It does not bound what the
  member's own contract does when called. That is the job of the deploy gate and the per-deploy
  ceremony, and it is why D2 #5 pins the code hash and refuses delegation, D2 #12 refuses targets
  the wallet has approved, and D2 #14 refuses a call whose trace leaves the target set or moves
  value.
- The simulation (D2 #14) is a point-in-time signal. Serializing (D2 #13) makes it see every write
  of the wallet's transactions, budgeted or not, and refusing delegation (D2 #5) means no storage write can
  make a budgeted call run code the member did not deploy in the member contract's context (as delegated code). Refusing targets that can `CALL` out (D2 #5, second independent review) also closes the residual earlier drafts stated: a target that CALLs an address held in storage that a third party can write between the simulation and inclusion could reach a contract outside the target set. With no `CALL` in any target that cannot happen (in the green `_ThirdParty` config those invariants hold by the abstraction, since every grantable target there has no storage-held address; the lower guards are still checked positively by the green defence-in-depth configs `_DefenceInDepth` and `_DefenceInDepthThirdParty`, which turn the refusal off); the old residual is kept as the defence-in-depth witness `ReachThirdParty`, which runs with the refusal off.
- A second residual, independent of any write: a target whose code reads block context
  (D2 #14) can branch differently at inclusion than in the simulation, so the trace rules of
  D2 #14 hold for the simulated block, not for execution (witness `ReachEnvBranch`, which shows
  the residual as encoded with the D2 #5 call refusal off; it is a witness of the encoding, not a
  derivation). With that refusal on, such a branch stays inside the target's own code: it can
  change the target's own storage and events differently, and cannot call out, create or move
  value (no `CALL`). The member's own code decides what such a branch does; the grant card names
  every such target.
- Budgeted calls are slower: one per wallet per finality interval (the chain's finality depth),
  and none while a member transaction of the wallet is not final.
- Targets are created by the member's EOA with `CREATE`, so a target cannot be re-created at the
  same address after a `SELFDESTRUCT`; a destroyed target changes its code hash and voids the
  budget (D2 voiding).
- New work: L2-WP06b (private): `CallBudget`, `request_call_budgeted`, the grant card, the
  records, the stricter tripwires, the flag. CLAUDE.md Rule 3 gets a pointer to this ADR only in
  the WP that wires it.

## Owner decisions requested

| Id | Question | Proposed answer |
|---|---|---|
| O-1 | Is the B-3 grant a `personal_sign` over the terms (D3) or an approval-card decision with no signature, as for B-1 and B-2? | `personal_sign` over the terms, for the reasons in D3. |
| O-2 | May a proxy contract the member deployed be a target? | No, as D2 #5 now states: a target whose ABI has an upgrade function, or whose EIP-1967 implementation, admin or beacon slot is set, is not offered at grant. **O-2 confirmed by owner 2026-11-28**: proxies are refused at grant. |
| O-3 | Default `max_ops`, default gas cap, per-call gas ceiling | From the default budget values WP; the hard limits here are `max_ops <= 20` and expiry `<= 24 h`. |
| O-4 | D2 #12 reads approvals from chain on every call. Accept the latency, or read at grant and on every block that touches the wallet? | Read on every call; the cost is three topic-filtered log queries and one view call per hit. |
| O-5 | Function list at grant (D2 #6): pre-tick every state-changing function, or none? | None pre-ticked; the member ticks each function. |
| O-6 | Simulate each budgeted call (`eth_call` with a call trace on 40204) before signing, and refuse when the trace calls a contract outside the target set or moves value? | Decided into D2 #14 after the security#201 review, together with #13 (serialized, so the simulation runs on the state the call runs on) and the delegation refusal in #5. The owner confirms with the sign-off. |
| O-7 | **Nonce gap (independent review of core#844, P1-1).** A nonce held until final can never land when its signed transaction never reaches a node: a parked `approve_and_sign` transaction that expires after `PREPARED_TTL` (120 s) or that the member rejects, a send the node refuses definitively, a crash after signing. Every later transaction of the wallet, the member's included, would then wait forever. What releases such a nonce, and what can the member do about a transaction the node accepted that does not land? | **Recommended default:** (a) a broadcast failure, an expiry or a crash releases the reserved nonce when the transaction was never accepted by a node (core holds the only copy of the raw bytes and the fsync'd `submitted_log` shows no accepted send); the allocator then offers the lowest nonce at or above the wallet's nonce at the latest final block that no transaction which may still land holds (parked, sent, or `outcome_unknown`), and never below the node's pending nonce when no held transaction explains it (a send the allocator does not know about, from before a restart or a second install), so a released nonce below a sent transaction is reused first and the gap is filled. This default replaces the `max(own next, node pending)` rule of D2 #13 once decided; until it is filled, B-3 stays off for the wallet (#13). A plain max (node pending, 1 + highest held) would skip the hole and leave the wallet stuck. (b) For a transaction the node accepted that is stuck, core offers the member "Cancel pending" on the wallet card, for member and budgeted transactions alike: a zero-value self-transfer at the same nonce with a higher fee, an HIC-1 signature. **O-7 decided by owner 2026-11-29: the recommended default (a) and (b) is accepted.** Implementation is WP06b. |
| O-8 | **Page-supplied nonce (independent review of core#844, P1-2).** `sign_consumed` signs at a nonce the requesting page names (`NonceSource::Supplied`), outside the allocator, so a page could sign a competing transaction at the nonce of a signed budgeted call the node has not seen yet. | **Recommended default:** refuse a page-supplied nonce unless it equals the allocator's next nonce for that wallet; never override it silently (the page gets an error naming the expected nonce). Scope to decide: every wallet (simplest, one rule), or only wallets with a live B-3 budget (keeps today's unbounded page nonce elsewhere, `kit/src/submitted_log_tests.rs`). Recommended: every wallet. A lower nonce only as the member's explicit replace of the named pending transaction, shown on the card (#15). **O-8 decided by owner 2026-11-29: the recommended default is accepted, for every wallet.** Implementation is WP06b. |

## Sign-off

This ADR is **not accepted** until every row below is signed. Signatures are added by the
named people, not by an agent.

| Role | Name | Decision (accept / accept-with-changes / reject) | Date | Signature / commit |
|---|---|---|---|---|
| Federation lead / owner (D-1 human reviewer) | | pending | | |
| @rule8 security reviewer (T1 signing path) | | pending | | |
| citrate-core maintainer (ceremony and custody) | | pending | | |
| citrate-agent-runtime maintainer (sidecar boundary) | | pending | | |
| Formal-methods reviewer (`WebSigningBudgetB3.tla`) | | pending | | |
