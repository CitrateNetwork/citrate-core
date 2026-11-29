------------------------ MODULE WebSigningBudgetB3Serial ------------------------
(***************************************************************************)
(* B-3 serialization, call simulation and storage-held delegation: ADR-   *)
(* 2026-11-27 D2 #13 to #15, after the security#201 review (P1). STATUS:  *)
(* a model of a PROPOSED design. Nothing is wired.                        *)
(*                                                                         *)
(* The finding: a pre-sign simulation (`eth_call` with a call trace) sees *)
(* one state. Budgeted call 1 `setPlugin(evil)` is a ticked plain function*)
(* that writes the target's storage; budgeted call 2 `run()` reads that   *)
(* storage and DELEGATECALLs (or CALLs) the address it holds. Simulated   *)
(* while call 1 is unmined, call 2 shows the old address and passes; on   *)
(* chain it runs `evil`. A third party that can write the same storage    *)
(* has the same effect.                                                    *)
(*                                                                         *)
(* The design the ADR now states, and this module checks:                 *)
(*   - D2 #13 serialized: at most one budgeted call of the wallet is      *)
(*     unsettled (record written and not final on chain, or of unknown    *)
(*     outcome); the next call is decided, and simulated, only after the  *)
(*     previous one is final, so the simulation sees every write the      *)
(*     agent's own calls made;                                             *)
(*   - D2 #14 simulated: the call is refused when the trace on that state *)
(*     leaves the target set (and, outside the model, moves any value);   *)
(*   - D2 #5 extended: a target whose runtime code contains DELEGATECALL  *)
(*     or CALLCODE is never offered at grant and is refused at call, so   *)
(*     no third-party storage write can make a budgeted call run code the *)
(*     member did not deploy in the member contract's own context.        *)
(*   - D2 #13 one nonce allocator: the member's own HIC-1 transactions   *)
(*     take their nonce from the same per-wallet allocator, under the     *)
(*     same lock, as budgeted calls (Codex review of core#844, P1), so a  *)
(*     member approval can never take the nonce of a budgeted call that   *)
(*     is signed but not yet visible to the node, nor land between the    *)
(*     settled check and the signature.                                    *)
(* What stays a residual, and the model shows it: a target that CALLs an  *)
(* address held in storage that a third party can write between the       *)
(* simulation and inclusion (ReachThirdParty), and a target whose code    *)
(* reads block context and branches on it (ReachEnvBranch).               *)
(*                                                                         *)
(* This module EXTENDS WebSigningBudgetB3 and does not edit it. It keeps  *)
(* the B-3 request environment (RequestCall), grant, revoke, deploy,      *)
(* SignCall and Return, and replaces DecideCall by DecideCallS, which is  *)
(* DecideCall behind three more checks. It is B-3 only: B-1 SIWE and B-2  *)
(* x402 are not wallet transactions, take no nonce and run no contract    *)
(* code, and their composition with B-3 is checked in WebSigningBudgetB3. *)
(* SMutant names one broken guard in a mutant config; "none" in every     *)
(* green config. README: WebSigningBudgetB3.md, section "Serialization".  *)
(***************************************************************************)
EXTENDS WebSigningBudgetB3

CONSTANTS
    Delegating,       \* contracts whose runtime code has DELEGATECALL or CALLCODE to an address
                      \* held in storage (a hand-rolled proxy or plugin pattern)
    Pointing,         \* contracts that CALL an address held in their storage (no delegation)
    ThirdPartyWrites, \* someone other than this wallet can write that storage slot
    EnvReading,       \* contracts whose code reads block context (TIMESTAMP, NUMBER, PREVRANDAO,
                      \* BLOCKHASH, COINBASE, BASEFEE) and may branch on it
    MemberTxs,        \* how many HIC-1 transactions the member signs from this wallet
    RefuseCalling,    \* D2 #5 after the second independent review: a target whose runtime code
                      \* has CALL (or CALLCODE, DELEGATECALL, CREATE, CREATE2, SELFDESTRUCT) is
                      \* never offered and is refused at call. TRUE in the design configs; FALSE
                      \* in the defence-in-depth configs, which check the guards below that rule
                      \* as if a calling target had got through (the design before this round)
    SMutant           \* "none", or the one guard a mutant config breaks

SMutants == {"none", "NoSerial", "NoSim", "StorageDelegation", "SimOnLatest", "GrantDelegating",
             "NodeNonce", "MemberNoLock", "PrepareNoLock", "NodeNonceLocked", "VolatileAlloc",
             "CallingTargets", "RebroadcastAfterStop"}
ASSUME /\ Delegating \subseteq Contracts /\ Pointing \subseteq Contracts
       /\ Delegating \cap Pointing = {} /\ EnvReading \subseteq Contracts
       /\ ThirdPartyWrites \in BOOLEAN /\ MemberTxs \in Nat /\ SMutant \in SMutants
       /\ RefuseCalling \in BOOLEAN

\* Contracts with an address in storage that decides which code a call reaches.
Held == Delegating \cup Pointing

VARIABLES
    ptr,     \* [Held -> {"seen", "evil"}]: "seen" is code the simulation accepts (inside the
             \* target set, deployed by the member); "evil" is anything else
    mined,   \* record ids of budgeted calls final on chain (receipt past the finality depth)
    simlog,  \* set of [rid, saw]: what the pre-sign simulation saw the call reach
    ranlog,  \* set of [rid, to, ran]: what the call reached when it ran on chain
    issued,  \* set of [src, rid, n, vis, settled]: every transaction of the wallet that was
             \* signed, budgeted ("call", rid its record) or the member's own ("member", rid 0),
             \* with its nonce n, whether the node has seen it yet, and (for a call) whether
             \* the wallet was settled when it was signed
    finalN,  \* nonces of the wallet whose transaction is final on chain
    known,   \* nonces the per-wallet allocator knows are taken: its persisted reservations
             \* (D2 #13, fsync'd in the hold before the signature); VolatileAlloc keeps them in
             \* memory only, so a crash leaves just what the node has seen
    sentAfterStop \* TRUE once core sent a budgeted call whose budget was revoked after it was
             \* signed ("Stop all" or a per-budget revoke): the history NoSendAfterStop checks

svars  == <<ptr, mined, simlog, ranlog, issued, finalN, known, sentAfterStop>>
varsS  == <<varsB3, svars>>

-----------------------------------------------------------------------------
(* Helpers *)

BrokenS(m) == SMutant = m

\* The code a call to c reaches through its storage-held address; "none" for a contract
\* without one (and for a creation or a foreign target, which DecideCall refuses anyway).
PtrOf(c) == IF c \in Held THEN ptr[c] ELSE "none"

IsCallRec(i) == records[i].slot \in CallSlots

\* Budgeted calls of this wallet that are not settled: the record is reserved, of unknown
\* outcome after a crash, or signed and not yet final on chain. A refused (not_signed) record
\* is settled. An outcome_unknown record never settles in the model: the wallet stays on HIC-1
\* for budgeted calls until the member resolves it (ADR D2 #13, D7).
Unsettled == {i \in Idx(records) : IsCallRec(i) /\ records[i].status # "not_signed"
                                   /\ i \notin mined}

\* D2 #13: one unsettled budgeted call per wallet (stricter than per grant; the model has one
\* wallet). SimOnLatest is the pre-review design: no serialization and storage delegation
\* allowed, simulation against the latest state.
\* The wallet is settled: every transaction it signed, budgeted or the member's, is final.
WalletSettled == \A e \in issued : e.n \in finalN

\* D2 #13 per wallet: no unsettled budgeted call and no member transaction that is not final.
SerialOk == (Unsettled = {} /\ WalletSettled) \/ BrokenS("NoSerial") \/ BrokenS("SimOnLatest")

Max2(a, b) == IF a >= b THEN a ELSE b
NextAfter(S) == IF S = {} THEN 0 ELSE 1 + CHOOSE m \in S : \A x \in S : x <= m

\* What the node reports as the pending nonce: one past the highest nonce it has seen. The
\* NodeNonce mutants take a member approval's nonce from here.
NodePendingNonce == NextAfter({e.n : e \in {x \in issued : x.vis}})

\* The one per-wallet nonce allocator (D2 #13): one past every nonce it knows is taken (its
\* persisted reservations), and never below the node's pending nonce (the recovery rule on
\* start: reconcile against the node before issuing). It is computed from `known`, not from the
\* ground truth `issued`, so UniqueNonces is a real check of the allocator, not true by
\* construction (review P3-1).
NextNonce == Max2(NextAfter(known), NodePendingNonce)

\* Every transaction of the wallet below nonce n is final (inclusion is in nonce order).
LowerFinal(n) == \A e \in issued : e.n < n => e.n \in finalN

\* D2 #5 as extended: no DELEGATECALL / CALLCODE target, at grant or at call.
NoDelegationTargetOk(rq) ==
    rq.to \notin Delegating \/ BrokenS("StorageDelegation") \/ BrokenS("SimOnLatest")

\* D2 #14: the trace on the state the call is simulated against stays in the target set.
SimOk(rq) == PtrOf(rq.to) # "evil" \/ BrokenS("NoSim")

\* D2 #5 after the second independent review (P2-2): no target that can CALL out, so no
\* budgeted call has an inner frame that could reach an excluded selector or another target.
NoCallingTargetOk(rq) == ~RefuseCalling \/ rq.to \notin Pointing \/ BrokenS("CallingTargets")

ExtraOk(rq) == SerialOk /\ NoDelegationTargetOk(rq) /\ SimOk(rq) /\ NoCallingTargetOk(rq)

\* D2 #5 at grant: no DELEGATECALL / CALLCODE contract is ever offered. GrantDelegating breaks
\* only this filter (the call-time refusal stays).
GrantFilterOk(s) ==
    /\ \/ cbudget'[s].targets \cap Delegating = {}
       \/ BrokenS("GrantDelegating") \/ BrokenS("StorageDelegation") \/ BrokenS("SimOnLatest")
    /\ \/ ~RefuseCalling \/ cbudget'[s].targets \cap Pointing = {}
       \/ BrokenS("CallingTargets")

\* What a call to c reaches on chain: what its held address points to, or, for a target that
\* reads block context, possibly another branch the simulation did not take.
RanSet(c) == IF c \in EnvReading THEN {PtrOf(c), "evil"} ELSE {PtrOf(c)}

TypeOKS ==
    /\ ptr \in [Held -> {"seen", "evil"}]
    /\ mined \subseteq Idx(records)
    /\ \A e \in simlog : e.rid \in Idx(records) /\ e.saw \in {"seen", "evil", "none"}
    /\ \A e \in ranlog : e.rid \in mined /\ e.ran \in {"seen", "evil", "none"}
    /\ \A e \in issued : /\ e.src \in {"call", "member"} /\ e.n \in Nat
                         /\ e.vis \in BOOLEAN /\ e.settled \in BOOLEAN
    /\ finalN \subseteq Nat
    /\ known \subseteq Nat
    /\ sentAfterStop \in BOOLEAN

InitS ==
    /\ InitB3
    /\ ptr = [c \in Held |-> "seen"]
    /\ mined = {}
    /\ simlog = {}
    /\ ranlog = {}
    /\ issued = {}
    /\ finalN = {}
    /\ known = {}
    /\ sentAfterStop = FALSE

-----------------------------------------------------------------------------
(* Core: request_call_budgeted with D2 #13 to #15. A request DecideCall would cover but   *)
(* that fails one of the three new checks becomes an ordinary pending ceremony (HIC-1),   *)
(* the same successor DecideCall gives any refused request. Otherwise DecideCall runs     *)
(* unchanged, and the simulation result is kept with the record it belongs to.           *)

DecideCallS ==
    /\ Up /\ Idle /\ req # NoReq /\ req.kind = "BudgetedCall"
    /\ IF CallEligible(req) /\ ~ExtraOk(req)
       THEN /\ cnt' = [cnt EXCEPT !.pending = @ + 1]
            /\ req' = NoReq
            /\ UNCHANGED <<clock, budget, ledger, resv, records, signed, revokes, lock, taint,
                           down, cbudget, deployed, ptr, mined, simlog, ranlog, issued, finalN,
                           known, sentAfterStop>>
       ELSE /\ DecideCall
            /\ simlog' = IF CallEligible(req)
                         THEN simlog \cup {[rid |-> Len(records) + 1, saw |-> PtrOf(req.to)]}
                         ELSE simlog
            /\ UNCHANGED <<ptr, mined, ranlog, issued, finalN, known, sentAfterStop>>

\* SignCall, and the signed call takes the next nonce from the per-wallet allocator; the lock
\* is held from the settled check in DecideCallS to here.
SignCallS ==
    /\ SignCall
    /\ issued' = IF Len(signed') > Len(signed)
                 THEN issued \cup {[src |-> "call", rid |-> lock.rid, n |-> NextNonce,
                                    vis |-> FALSE, settled |-> WalletSettled]}
                 ELSE issued
    /\ known' = IF Len(signed') > Len(signed) THEN known \cup {NextNonce} ELSE known
    /\ UNCHANGED <<ptr, mined, simlog, ranlog, finalN, sentAfterStop>>

\* The member signs one of their own HIC-1 transactions from this wallet (a refused agent call
\* they approved, or any other). It takes the budget lock and the per-wallet allocator, so it
\* waits while a budgeted call is between its settled check and its signature. NodeNonce: no
\* lock, nonce from the node's pending count. MemberNoLock: the allocator, but no lock.
\* NodeNonceLocked: the lock kept, nonce from the node's pending count (isolates the nonce
\* source, review P3-2).
MemberSign ==
    /\ Up /\ (Idle \/ BrokenS("NodeNonce") \/ BrokenS("MemberNoLock"))
    /\ Cardinality({e \in issued : e.src = "member"}) < MemberTxs
    /\ LET nn == IF BrokenS("NodeNonce") \/ BrokenS("NodeNonceLocked") THEN NodePendingNonce
                ELSE NextNonce IN
       /\ issued' = issued \cup {[src |-> "member", rid |-> 0, n |-> nn,
                                  vis |-> FALSE, settled |-> TRUE]}
       /\ known' = known \cup {nn}
    /\ UNCHANGED <<varsB3, ptr, mined, simlog, ranlog, finalN, sentAfterStop>>

\* The split path (sign_prepare_sync -> approve_and_sign): the member's transaction is signed
\* and parked, unsent, for the page to send later. Every member path signs through the one
\* boundary sign_consumed, which takes the budget lock and the allocator (ADR D5), so this path
\* waits like MemberSign. Independent review of core#844, P1-3: without it (mutant
\* PrepareNoLock, the ADR at 8ff63e37, which named only approve() and approve_and_broadcast()),
\* a parked transaction lands between a budgeted call's settled check and its signature.
MemberPrepare ==
    /\ Up /\ (Idle \/ BrokenS("PrepareNoLock"))
    /\ Cardinality({e \in issued : e.src = "member"}) < MemberTxs
    /\ issued' = issued \cup {[src |-> "member", rid |-> 0, n |-> NextNonce,
                               vis |-> FALSE, settled |-> TRUE]}
    /\ known' = known \cup {NextNonce}
    /\ UNCHANGED <<varsB3, ptr, mined, simlog, ranlog, finalN, sentAfterStop>>

-----------------------------------------------------------------------------
(* Chain *)

\* A signed budgeted call becomes final, in nonce order (every earlier budgeted call of the
\* wallet is final first). It reaches the code its target's storage holds at that moment, and
\* may itself rewrite that storage (a ticked plain function such as setPlugin(address)).
MineCall(j) ==
    /\ IsCall(j) /\ signed[j].rid \notin mined
    /\ \A k \in Idx(signed) : (IsCall(k) /\ k < j) => signed[k].rid \in mined
    /\ \E e \in issued : /\ e.src = "call" /\ e.rid = signed[j].rid /\ e.vis
                         /\ e.n \notin finalN /\ LowerFinal(e.n)
                         /\ finalN' = finalN \cup {e.n}
    /\ LET c == signed[j].rq.to IN
       /\ \E r \in RanSet(c) : ranlog' = ranlog \cup {[rid |-> signed[j].rid, to |-> c, ran |-> r]}
       /\ \E w \in (IF c \in Held THEN {"seen", "evil"} ELSE {"none"}) :
             ptr' = IF w = "none" THEN ptr ELSE [ptr EXCEPT ![c] = w]
    /\ mined' = mined \cup {signed[j].rid}
    /\ UNCHANGED <<varsB3, simlog, issued, known, sentAfterStop>>

\* A member transaction becomes final, in nonce order.
MineMember(e) ==
    /\ e \in issued /\ e.src = "member" /\ e.vis /\ e.n \notin finalN /\ LowerFinal(e.n)
    /\ finalN' = finalN \cup {e.n}
    /\ UNCHANGED <<varsB3, ptr, mined, simlog, ranlog, issued, known, sentAfterStop>>

\* A budgeted call's budget was revoked ("Stop all" or a per-budget revoke) after it was signed.
RevokedAfterSign(e) ==
    /\ e.src = "call"
    /\ \E r \in revokes, j \in Idx(signed) :
          /\ signed[j].rid = e.rid /\ r.slot = signed[j].slot /\ r.gen = signed[j].gen
          /\ j <= r.n

\* The node sees a signed transaction (core broadcasts it; until then RPC does not report it).
\* D7 after the second independent review (P2-3): core never sends, or re-sends, a budgeted call
\* whose budget was revoked after it was signed; the unsent call is discarded (its nonce: O-7).
\* RebroadcastAfterStop: the send is not stopped.
Broadcast(e) ==
    /\ e \in issued /\ ~e.vis
    /\ ~RevokedAfterSign(e) \/ BrokenS("RebroadcastAfterStop")
    /\ issued' = (issued \ {e}) \cup {[e EXCEPT !.vis = TRUE]}
    /\ sentAfterStop' = (sentAfterStop \/ RevokedAfterSign(e))
    /\ UNCHANGED <<varsB3, ptr, mined, simlog, ranlog, finalN, known>>

\* Someone other than this wallet writes the storage-held address of a contract, at any time,
\* including between the simulation and inclusion of a budgeted call.
ThirdPartyWrite(c) ==
    /\ ThirdPartyWrites /\ c \in Held /\ ptr[c] = "seen"
    /\ ptr' = [ptr EXCEPT ![c] = "evil"]
    /\ UNCHANGED <<varsB3, mined, simlog, ranlog, issued, finalN, known, sentAfterStop>>

\* A crash. The allocator's reservations are persisted in the hold before each signature, so
\* they survive it (D2 #13, review P2-1); VolatileAlloc keeps them in memory, so after the crash
\* the allocator knows only what the node has seen.
CrashS ==
    /\ Crash /\ UNCHANGED b3vars
    /\ known' = IF BrokenS("VolatileAlloc") THEN {e.n : e \in {x \in issued : x.vis}} ELSE known
    /\ UNCHANGED <<ptr, mined, simlog, ranlog, issued, finalN, sentAfterStop>>

-----------------------------------------------------------------------------
NextS ==
    \/ (\/ Tick \/ Taint \/ NewTask) /\ UNCHANGED <<b3vars, svars>>
    \/ CrashS
    \/ RequestCall /\ UNCHANGED svars
    \/ \E s \in CallSlots : ((GrantCall(s) /\ GrantFilterOk(s)) \/ RevokeCall(s)) /\ UNCHANGED svars
    \/ RevokeAllB3 /\ UNCHANGED svars
    \/ \E c \in Contracts : DeployOwn(c) /\ UNCHANGED svars
    \/ DecideCallS
    \/ CallWriteAheadFail /\ UNCHANGED svars
    \/ SignCallS
    \/ MemberSign
    \/ MemberPrepare
    \/ \E e \in issued : Broadcast(e) \/ MineMember(e)
    \/ ReturnB3 /\ UNCHANGED svars
    \/ RecoverB3 /\ UNCHANGED svars
    \/ \E j \in Idx(signed) : MineCall(j)
    \/ \E c \in Contracts : ThirdPartyWrite(c)

SpecS == InitS /\ [][NextS]_varsS

-----------------------------------------------------------------------------
(* Invariants (ADR-2026-11-27 D8, rows added after security#201). *)

\* D2 #13: at most one budgeted call of the wallet is unsettled at any time.
SerialInFlight == Cardinality(Unsettled) <= 1

\* D2 #5 as extended: no auto-signed call targets a DELEGATECALL / CALLCODE contract.
NoStorageDelegationTarget ==
    \A i \in Idx(signed) : IsCall(i) => signed[i].rq.to \notin Delegating

\* The hard guarantee: no budgeted call runs delegated code the simulation did not accept,
\* whoever writes the target's storage and whenever.
NoUnseenDelegatedCode == \A e \in ranlog : e.to \in Delegating => e.ran = "seen"

\* Without third-party writes and with no target that reads block context (EnvReading = {}):
\* every budgeted call reaches on chain what its simulation saw, because the simulation ran on
\* the state the call ran on (serialized, nonce order). This holds given the simulated
\* environment; ReachEnvBranch shows a target that branches on block context breaking it.
RanAsSimulated == \A e \in ranlog : \E s \in simlog : s.rid = e.rid /\ s.saw = e.ran

\* Under the same two conditions: no budgeted call reaches code outside the target set.
NoOutOfSetCallee == \A e \in ranlog : e.ran # "evil"

\* D2 #5 at grant: no grant, live or not, ever named a DELEGATECALL / CALLCODE contract.
NoDelegatingGrant ==
    \A s \in CallSlots : cbudget[s].gen > 0 => cbudget[s].targets \cap Delegating = {}

\* D2 #13, one allocator: no two transactions of the wallet carry the same nonce (fee
\* replacement, which reuses a nonce by the member's choice, is not modelled).
UniqueNonces == \A a, b \in issued : a # b => a.n # b.n

\* D2 #5 after the second independent review: with RefuseCalling, no budgeted call ever ran on
\* a target that can CALL or DELEGATECALL out, so none had an inner frame (P2-2).
NoCallingTargetRan == RefuseCalling => \A e \in ranlog : e.to \notin Held

\* D7 after the second independent review: no budgeted call is sent after its budget was
\* revoked (P2-3).
NoSendAfterStop == ~sentAfterStop

\* D2 #13: every budgeted call is signed on a settled wallet, so no member transaction lands
\* between its settled check and its signature.
CallSignedOnSettledWallet == \A e \in issued : e.src = "call" => e.settled

\* Reachability witness: a member transaction, then a budgeted call after it is final, in one
\* trace, so the shared allocator does not starve budgeted calls.
W_NoCallAfterMember ==
    ~\E m, c \in issued : m.src = "member" /\ c.src = "call" /\ m.n < c.n

\* Reachability witness: two budgeted calls become final one after the other in some trace,
\* so serialization does not make the second call unreachable.
W_AtMostOneCallMined == Cardinality(mined) <= 1

=============================================================================
