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
(*     member did not deploy.                                              *)
(* What stays a residual, and the model shows it (ReachThirdParty): a     *)
(* target that CALLs an address held in storage that a third party can    *)
(* write between the simulation and inclusion.                            *)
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
    SMutant           \* "none", or the one guard a mutant config breaks

SMutants == {"none", "NoSerial", "NoSim", "StorageDelegation", "SimOnLatest"}
ASSUME /\ Delegating \subseteq Contracts /\ Pointing \subseteq Contracts
       /\ Delegating \cap Pointing = {}
       /\ ThirdPartyWrites \in BOOLEAN /\ SMutant \in SMutants

\* Contracts with an address in storage that decides which code a call reaches.
Held == Delegating \cup Pointing

VARIABLES
    ptr,     \* [Held -> {"seen", "evil"}]: "seen" is code the simulation accepts (inside the
             \* target set, deployed by the member); "evil" is anything else
    mined,   \* record ids of budgeted calls final on chain (receipt past the finality depth)
    simlog,  \* set of [rid, saw]: what the pre-sign simulation saw the call reach
    ranlog   \* set of [rid, to, ran]: what the call reached when it ran on chain

svars  == <<ptr, mined, simlog, ranlog>>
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
SerialOk == Unsettled = {} \/ BrokenS("NoSerial") \/ BrokenS("SimOnLatest")

\* D2 #5 as extended: no DELEGATECALL / CALLCODE target, at grant or at call.
NoDelegationTargetOk(rq) ==
    rq.to \notin Delegating \/ BrokenS("StorageDelegation") \/ BrokenS("SimOnLatest")

\* D2 #14: the trace on the state the call is simulated against stays in the target set.
SimOk(rq) == PtrOf(rq.to) # "evil" \/ BrokenS("NoSim")

ExtraOk(rq) == SerialOk /\ NoDelegationTargetOk(rq) /\ SimOk(rq)

TypeOKS ==
    /\ ptr \in [Held -> {"seen", "evil"}]
    /\ mined \subseteq Idx(records)
    /\ \A e \in simlog : e.rid \in Idx(records) /\ e.saw \in {"seen", "evil", "none"}
    /\ \A e \in ranlog : e.rid \in mined /\ e.ran \in {"seen", "evil", "none"}

InitS ==
    /\ InitB3
    /\ ptr = [c \in Held |-> "seen"]
    /\ mined = {}
    /\ simlog = {}
    /\ ranlog = {}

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
                           down, cbudget, deployed, ptr, mined, simlog, ranlog>>
       ELSE /\ DecideCall
            /\ simlog' = IF CallEligible(req)
                         THEN simlog \cup {[rid |-> Len(records) + 1, saw |-> PtrOf(req.to)]}
                         ELSE simlog
            /\ UNCHANGED <<ptr, mined, ranlog>>

-----------------------------------------------------------------------------
(* Chain *)

\* A signed budgeted call becomes final, in nonce order (every earlier budgeted call of the
\* wallet is final first). It reaches the code its target's storage holds at that moment, and
\* may itself rewrite that storage (a ticked plain function such as setPlugin(address)).
MineCall(j) ==
    /\ IsCall(j) /\ signed[j].rid \notin mined
    /\ \A k \in Idx(signed) : (IsCall(k) /\ k < j) => signed[k].rid \in mined
    /\ LET c == signed[j].rq.to IN
       /\ ranlog' = ranlog \cup {[rid |-> signed[j].rid, to |-> c, ran |-> PtrOf(c)]}
       /\ \E w \in (IF c \in Held THEN {"seen", "evil"} ELSE {"none"}) :
             ptr' = IF w = "none" THEN ptr ELSE [ptr EXCEPT ![c] = w]
    /\ mined' = mined \cup {signed[j].rid}
    /\ UNCHANGED <<varsB3, simlog>>

\* Someone other than this wallet writes the storage-held address of a contract, at any time,
\* including between the simulation and inclusion of a budgeted call.
ThirdPartyWrite(c) ==
    /\ ThirdPartyWrites /\ c \in Held /\ ptr[c] = "seen"
    /\ ptr' = [ptr EXCEPT ![c] = "evil"]
    /\ UNCHANGED <<varsB3, mined, simlog, ranlog>>

-----------------------------------------------------------------------------
NextS ==
    \/ (\/ Tick \/ Taint \/ NewTask \/ Crash) /\ UNCHANGED <<b3vars, svars>>
    \/ RequestCall /\ UNCHANGED svars
    \/ \E s \in CallSlots : (GrantCall(s) \/ RevokeCall(s)) /\ UNCHANGED svars
    \/ RevokeAllB3 /\ UNCHANGED svars
    \/ \E c \in Contracts : DeployOwn(c) /\ UNCHANGED svars
    \/ DecideCallS
    \/ CallWriteAheadFail /\ UNCHANGED svars
    \/ SignCall /\ UNCHANGED svars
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

\* Without third-party writes: every budgeted call reaches on chain what its simulation saw,
\* because the simulation ran on the state the call ran on (serialized, nonce order).
RanAsSimulated == \A e \in ranlog : \E s \in simlog : s.rid = e.rid /\ s.saw = e.ran

\* Without third-party writes: no budgeted call reaches code outside the target set.
NoOutOfSetCallee == \A e \in ranlog : e.ran # "evil"

\* Reachability witness: two budgeted calls become final one after the other in some trace,
\* so serialization does not make the second call unreachable.
W_AtMostOneCallMined == Cardinality(mined) <= 1

=============================================================================
