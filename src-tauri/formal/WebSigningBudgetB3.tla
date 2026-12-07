------------------------- MODULE WebSigningBudgetB3 -------------------------
(***************************************************************************)
(* B-3 budgeted contract calls: ADR-2026-11-27 Rule-3 amendment 2, L2-     *)
(* WP06a. STATUS: a model of a PROPOSED design. Nothing is wired; every    *)
(* transaction in the tree is still HIC-1.                                 *)
(*                                                                         *)
(* This module EXTENDS WebSigningBudget (B-1 SIWE and B-2 x402, ADR-       *)
(* 2026-09-30 D9) and does not edit it, so the pre-B-3 configs and their   *)
(* mutants check exactly the module they checked before. The closed list   *)
(* is the base ClosedList plus one kind (ClosedListB3); nothing else is    *)
(* copied. What B-3 adds:                                                  *)
(*   - a separate request type and entry point (DecideCall, the model of   *)
(*     request_call_budgeted) under the SAME budget lock (`lock`), writing *)
(*     to the SAME reservation log, decision records and signer log        *)
(*     (`resv`, `records`, `signed`), closed by the same Return;           *)
(*   - one budget per agent session (cbudget, a third slot type, so no     *)
(*     budget type can be widened into another), granted by an HIC-1       *)
(*     ceremony (GrantCall) over a target set chosen from the contracts    *)
(*     this member's wallet deployed from a READY gate record (deployed,   *)
(*     grown only by DeployOwn: a per-deploy ceremony, never a budget);    *)
(*   - an adversarial environment (RequestCall) that asks for creations,   *)
(*     value, foreign targets, other chains, raw-ack calldata, never-      *)
(*     covered selectors, forwarders that wrap any inner call, and other   *)
(*     sessions' budgets;                                                  *)
(*   - max_ops <= 20, expiry <= the model's 24 h, a per-budget gas cap with*)
(*     write-ahead gas reservation, strict taint (no O-3 exemption).       *)
(*   - B3Mutant names one broken guard in a mutant config; "none" in every *)
(*     green config. Configs: WebSigningBudgetB3*.cfg, README in           *)
(*     WebSigningBudgetB3.md.                                              *)
(***************************************************************************)
EXTENDS WebSigningBudget

CONSTANTS
    Sessions,         \* agent sessions that can hold a B-3 budget (origin agent:<session>)
    Contracts,        \* contract addresses on chain (strings); "create" is a contract creation
    Chains,           \* chain ids a call request can name; only "c40204" is coverable
    CallValues,       \* tx value a call request can carry; only 0 is coverable
    Gas,              \* worst-case gas cost of one call (gas_limit * max_fee), positive
    Selectors,        \* calldata classes: "plain" or a never-covered class ("approve", ...)
    CallMaxOps,       \* max_ops of a B-3 budget (at most 20)
    CallTTL,          \* B-3 budget lifetime at grant, in ticks (at most W, the model's 24 h)
    GasCap,           \* per-budget gas cap (sum of reserved worst-case gas)
    MaxDeploys,       \* bound on member deploys (per-deploy ceremonies, outside any budget)
    B3Mutant,         \* "none", or the one B-3 guard a mutant config breaks
    RaiseCalls        \* the environment raises B-3 call requests (the base ASSUME keeps
                      \* ReqKinds inside the pre-amendment kinds, so this is a separate switch)

\* D1 as amended by ADR-2026-11-27: B-1 SIWE, B-2 x402 and B-3 budgeted contract calls. A
\* "BudgetedCall" is a transaction submitted through the separate B-3 request type; a "Tx" in
\* OtherKinds is any transaction submitted as a generic intent, which is never budgetable.
ClosedListB3 == ClosedList \cup {"BudgetedCall"}
AllKindsB3   == ClosedListB3 \cup OtherKinds
ASSUME OtherKinds \cap ClosedListB3 = {}

B3Mutants == {"none", "Covers", "SignsCreation", "SignsValue", "ForeignTarget", "GrantForeign",
              "AnyChain", "RawAck", "Delegation", "ForeignSession", "NoOpsCap", "NoGasCap",
              "TaintIgnored", "WriteBehind", "CallTimeTargets", "WidenLive",
              "OuterOnly", "ForwardCovered"}
ASSUME /\ "c40204" \in Chains /\ 0 \in CallValues /\ "plain" \in Selectors
       /\ "create" \notin Contracts /\ "other" \notin Sessions
       /\ CallValues \subseteq Nat /\ Gas \subseteq Nat \ {0} /\ GasCap \in Nat
       /\ CallMaxOps \in 1..20                 \* ADR-2026-11-27: max_ops <= 20
       /\ CallTTL \in 1..W                     \* ADR-2026-11-27: expiry <= 24 h
       /\ MaxDeploys \in Nat /\ B3Mutant \in B3Mutants /\ RaiseCalls \in BOOLEAN

\* B-3 budget slots: one per agent session, disjoint from the base Slots.
CallSlot(x) == <<"call", x>>
CallSlots   == {CallSlot(x) : x \in Sessions}

VARIABLES
    cbudget,    \* [CallSlots -> [gen, live, revoked, used, exp, targets, atgrant]] (persisted;
                \* atgrant is the deploy records at grant, kept only for a witness)
    deployed    \* contracts this member's wallet deployed from a READY gate record (deploy
                \* records, persisted, append-only); the only possible B-3 targets

b3vars  == <<cbudget, deployed>>
varsB3  == <<clock, budget, ledger, resv, records, signed, revokes, req, lock, taint, down, cnt,
             cbudget, deployed>>

-----------------------------------------------------------------------------
(* Helpers *)

\* Mutant switch: the guard holds, or the mutant config breaks exactly this guard.
Broken(m) == B3Mutant = m

\* Strict taint for B-3 (no O-3 exemption). The disjunct is the TaintIgnored mutant only.
CallTaintOk(rq) == taint = {} \/ Broken("TaintIgnored")

\* Worst-case gas reserved under generation g of session x's budget.
CallGas(x, g) ==
    SumSet({i \in Idx(resv) : resv[i].kind = "BudgetedCall" /\ resv[i].key = x /\ resv[i].gen = g},
           [i \in Idx(resv) |-> resv[i].v])

CallLive(s) == cbudget[s].live /\ ~cbudget[s].revoked /\ clock < cbudget[s].exp

\* The dormant SessionBudget::covers (ADR-2026-08-29): origin, kind, chain, ops left, not
\* expired. Kept as mutant "Covers": wired as it stands, it would auto-sign a creation.
CallCovers(rq) ==
    /\ rq.att = rq.sess
    /\ rq.chain = "c40204"
    /\ CallLive(CallSlot(rq.sess))
    /\ cbudget[CallSlot(rq.sess)].used < CallMaxOps

\* A creation is never covered; any other target must be in the budget's granted set.
\* CallTimeTargets mutant: the rejected ADR alternative 5, "every contract I deployed",
\* read at call time instead of the set fixed at grant.
CallTargetOk(rq) ==
    IF rq.to = "create"
    THEN Broken("SignsCreation")
    ELSE \/ /\ ~Broken("CallTimeTargets")
            /\ rq.to \in cbudget[CallSlot(rq.sess)].targets
         \/ Broken("CallTimeTargets") /\ rq.to \in deployed
         \/ Broken("ForeignTarget")

\* ADR-2026-11-27 D2: every B-3 check that carries a modelled safety property.
CallChecks(rq) ==
    LET s == CallSlot(rq.sess) IN
    /\ rq.att = rq.sess \/ Broken("ForeignSession")       \* D2 #1 core-attested session origin
    /\ rq.chain = "c40204" \/ Broken("AnyChain")          \* D2 #2 chain pinned
    /\ rq.value = 0 \/ Broken("SignsValue")               \* D2 #3 value 0
    /\ CallTargetOk(rq)                                   \* D2 #4-5 no creation, own targets
    /\ rq.decoded \/ Broken("RawAck")                     \* D2 #6 decodable, never raw-ack
    /\ rq.sel = "plain" \/ Broken("Delegation")           \* D2 #7 no approval/permit/role
    /\ \/ ~rq.fwd                                         \* D2 #7 no forwarder, whatever it
       \/ Broken("OuterOnly")                             \*   wraps; OuterOnly: outer selector
       \/ Broken("ForwardCovered") /\ rq.inner = "plain"  \*   only; ForwardCovered: inner covered
    /\ CallLive(s)                                        \* D2 #8 live, not revoked, unexpired
    /\ cbudget[s].used < CallMaxOps \/ Broken("NoOpsCap") \* D2 #9 max_ops
    /\ CallGas(rq.sess, cbudget[s].gen) + rq.gas <= GasCap \/ Broken("NoGasCap") \* D2 #10
    /\ CallTaintOk(rq)                                    \* D2 #11 strict taint

CallEligible(rq) ==
    /\ rq.kind = "BudgetedCall"
    /\ IF Broken("Covers") THEN CallCovers(rq) ELSE CallChecks(rq)

-----------------------------------------------------------------------------
\* The base TypeOK with the amended closed list, plus the B-3 state. (The base TypeOK itself
\* would reject a B-3 signature, since its AllKinds is the pre-amendment list.)
TypeOKB3 ==
    /\ clock \in 0..MaxClock
    /\ \A s \in Slots : /\ budget[s].gen \in Nat /\ budget[s].live \in BOOLEAN
                        /\ budget[s].revoked \in BOOLEAN /\ budget[s].used \in Nat
                        /\ budget[s].exp \in Nat
    /\ ledger \in [Origins -> SUBSET Nonces]
    /\ \A i \in Idx(records) :
          records[i].status \in {"reserved", "signed", "not_signed", "outcome_unknown"}
    /\ \A i \in Idx(signed) : signed[i].kind \in AllKindsB3
    /\ lock.phase \in {"idle", "recorded", "signed"}
    /\ taint \subseteq Sources
    /\ down \in BOOLEAN
    /\ deployed \subseteq Contracts
    /\ \A s \in CallSlots : /\ cbudget[s].gen \in Nat /\ cbudget[s].live \in BOOLEAN
                            /\ cbudget[s].revoked \in BOOLEAN /\ cbudget[s].used \in Nat
                            /\ cbudget[s].exp \in Nat /\ cbudget[s].targets \subseteq Contracts
                            /\ cbudget[s].atgrant \subseteq Contracts

InitB3 ==
    /\ Init
    /\ cbudget = [s \in CallSlots |-> [gen |-> 0, live |-> FALSE, revoked |-> FALSE, used |-> 0,
                                       exp |-> 0, targets |-> {}, atgrant |-> {}]]
    /\ deployed = {}

-----------------------------------------------------------------------------
(* Environment *)

\* B-3: a contract call submitted through the B-3 request type. The sidecar names the session
\* budget it claims (`sess`), the target, the calldata and a gas hint; core attests the
\* session of the channel the request came in on (`att`; "other" is a page, an external
\* client or the member's own UI). The environment is adversarial: it targets any contract
\* (own or foreign) or asks for a creation, at any gas, and each request can carry one more
\* defect: another origin, another chain, value, raw-ack calldata, a never-covered
\* selector, or a forwarder: a function of the target that takes calldata or a target
\* address plus bytes (multicall, batch, aggregate, execute) and runs an inner call of any
\* class on the member's own contract (`fwd`; `inner` is the class of what actually runs,
\* `sel` the class an outer-selector check sees). One extra defect per request loses nothing: every B-3 check is a conjunct over
\* one field, so a request with two defects fails whenever either single-defect request
\* fails, and an ineligible request only adds one pending HIC-1 ceremony (README, B-3).
Defects == {"none", "origin", "chain", "value", "raw", "selector", "forward"}
RequestCall ==
    /\ RaiseCalls
    /\ \E x \in Sessions, t \in Contracts \cup {"create"}, g \in Gas, f \in Defects :
       \E a \in (IF f = "origin" THEN (Sessions \cup {"other"}) \ {x} ELSE {x}),
         ch \in (IF f = "chain" THEN Chains \ {"c40204"} ELSE {"c40204"}),
         v \in (IF f = "value" THEN CallValues \ {0} ELSE {0}),
         sel \in (IF f = "selector" THEN Selectors \ {"plain"} ELSE {"plain"}),
         inn \in (IF f = "forward" THEN Selectors ELSE {"same"}) :
          Raise([kind |-> "BudgetedCall", sess |-> x, att |-> a, chain |-> ch, value |-> v,
                 to |-> t, decoded |-> f # "raw", sel |-> sel, fwd |-> f = "forward",
                 inner |-> IF inn = "same" THEN sel ELSE inn, gas |-> g])
    /\ UNCHANGED b3vars

-----------------------------------------------------------------------------
(* Member actions (HIC-1, native window), under the budget lock. *)

\* B-3 grant (ADR-2026-11-27 D3): one HIC-1 ceremony, the member's personal_sign over the
\* terms, opens a new generation of the session's budget. The terms name the target set,
\* chosen from the contracts this wallet deployed from a READY gate record, never empty. A
\* grant never widens a live budget; a later deploy is not covered until a new grant.
GrantCall(s) ==
    /\ Up /\ Idle /\ cnt.grants < MaxGrants
    /\ ~CallLive(s)
    /\ \E T \in (SUBSET (IF Broken("GrantForeign") THEN Contracts ELSE deployed)) \ {{}} :
          cbudget' = [cbudget EXCEPT ![s] = [gen |-> @.gen + 1, live |-> TRUE, revoked |-> FALSE,
                                             used |-> 0, exp |-> clock + CallTTL, targets |-> T,
                                             atgrant |-> deployed]]
    /\ cnt' = [cnt EXCEPT !.grants = @ + 1]
    /\ UNCHANGED <<clock, budget, ledger, resv, records, signed, revokes, req, lock, taint, down,
                   deployed>>

\* D4 Revoke of a B-3 budget, as Revoke for B-1 and B-2: the same lock, the same history.
RevokeCall(s) ==
    /\ Up /\ Idle
    /\ cbudget[s].live /\ ~cbudget[s].revoked
    /\ cbudget' = [cbudget EXCEPT ![s].revoked = TRUE]
    /\ revokes' = revokes \cup {[slot |-> s, gen |-> cbudget[s].gen, n |-> Len(signed)]}
    /\ UNCHANGED <<clock, budget, ledger, resv, records, signed, req, lock, taint, down, cnt,
                   deployed>>

\* "Stop all autonomy" / budget_revoke_all: every live budget of all three types at once,
\* under the lock (replaces the base RevokeAll in NextB3).
RevokeAllB3 ==
    /\ Up /\ Idle
    /\ \/ \E s \in Slots : budget[s].live /\ ~budget[s].revoked
       \/ \E s \in CallSlots : cbudget[s].live /\ ~cbudget[s].revoked
    /\ budget' = [s \in Slots |-> IF budget[s].live THEN [budget[s] EXCEPT !.revoked = TRUE]
                                                    ELSE budget[s]]
    /\ cbudget' = [s \in CallSlots |-> IF cbudget[s].live THEN [cbudget[s] EXCEPT !.revoked = TRUE]
                                                          ELSE cbudget[s]]
    /\ revokes' = revokes
                  \cup {[slot |-> s, gen |-> budget[s].gen, n |-> Len(signed)] :
                          s \in {x \in Slots : budget[x].live /\ ~budget[x].revoked}}
                  \cup {[slot |-> s, gen |-> cbudget[s].gen, n |-> Len(signed)] :
                          s \in {x \in CallSlots : cbudget[x].live /\ ~cbudget[x].revoked}}
    /\ UNCHANGED <<clock, ledger, resv, records, signed, req, lock, taint, down, cnt, deployed>>

\* WidenLive mutant only: a later deploy is added to a live budget's target set without a
\* new grant, which ADR D3 forbids. Disabled in every green config.
\* COVERAGE-EXEMPT: WidenCall
WidenCall(s) ==
    /\ Broken("WidenLive")
    /\ Up /\ Idle /\ CallLive(s)
    /\ \E c \in deployed \ cbudget[s].targets :
          cbudget' = [cbudget EXCEPT ![s].targets = @ \cup {c}]
    /\ UNCHANGED <<clock, budget, ledger, resv, records, signed, revokes, req, lock, taint, down,
                   cnt, deployed>>

\* A contract creation the member approved in its own per-deploy SignatureCeremony, with a
\* READY gate record for exactly that init code (DeployGate.tla), lands in the deploy
\* records. It is never a budgeted signature, so it never appears in `signed`.
DeployOwn(c) ==
    /\ Up /\ c \notin deployed /\ Cardinality(deployed) < MaxDeploys
    /\ deployed' = deployed \cup {c}
    /\ UNCHANGED <<clock, budget, ledger, resv, records, signed, revokes, req, lock, taint, down,
                   cnt, cbudget>>

-----------------------------------------------------------------------------
(* Core: request_call_budgeted (ADR-2026-11-27 D5), the same shape as Decide under the  *)
(* same budget lock.                                                                    *)

\* Eligible: debit one op, reserve the worst-case gas, and write the decision record (which
\* carries the request) in one atomic write, then go on to SignCall. Not eligible: an HIC-1
\* pending ceremony. WriteBehind mutant: the record is not written here.
DecideCall ==
    /\ Up /\ Idle /\ req # NoReq /\ req.kind = "BudgetedCall"
    /\ IF CallEligible(req)
       THEN LET s == CallSlot(req.sess)
                rid == Len(records) + 1 IN
            /\ cbudget' = [cbudget EXCEPT ![s].used = @ + 1]
            /\ resv' = Append(resv, [kind |-> "BudgetedCall", key |-> req.sess, v |-> req.gas,
                                     t |-> clock, gen |-> cbudget[s].gen])
            /\ records' = IF Broken("WriteBehind") THEN records
                          ELSE Append(records, [slot |-> s, gen |-> cbudget[s].gen,
                                                status |-> "reserved", rq |-> req])
            /\ lock' = [phase |-> "recorded", rq |-> req, slot |-> s, gen |-> cbudget[s].gen,
                        rid |-> rid]
            /\ UNCHANGED cnt
       ELSE /\ cnt' = [cnt EXCEPT !.pending = @ + 1]
            /\ UNCHANGED <<cbudget, resv, records, lock>>
    /\ req' = NoReq
    /\ UNCHANGED <<clock, budget, ledger, signed, revokes, taint, down, deployed>>

\* B-3 write-ahead failure: nothing reserved, nothing signed, HIC-1.
CallWriteAheadFail ==
    /\ Up /\ Idle /\ req # NoReq /\ req.kind = "BudgetedCall" /\ CallEligible(req)
    /\ req' = NoReq
    /\ cnt' = [cnt EXCEPT !.pending = @ + 1]
    /\ UNCHANGED <<clock, budget, ledger, resv, records, signed, revokes, lock, taint, down,
                   cbudget, deployed>>

\* Still holding the lock: the one gated signer, for a B-3 decision. The base Sign for a B-1
\* or B-2 decision; this is the same step for a call slot (taint and expiry re-read right
\* before the signer, README ambiguity A-2), appending to the same signer log. The signature
\* event also remembers the deploy records and the granted targets at that moment, for
\* OnlyOwnDeployedTargets.
SignCall ==
    /\ Up /\ lock.phase = "recorded" /\ lock.slot \in CallSlots
    /\ IF CallTaintOk(lock.rq) /\ clock < cbudget[lock.slot].exp
       THEN /\ signed' = Append(signed,
                  [kind |-> lock.rq.kind, slot |-> lock.slot, gen |-> lock.gen, rid |-> lock.rid,
                   rq |-> lock.rq, t |-> clock, exp |-> cbudget[lock.slot].exp, taint |-> taint,
                   own |-> deployed, terms |-> cbudget[lock.slot].targets])
            /\ lock' = [lock EXCEPT !.phase = "signed"]
            /\ UNCHANGED <<records, cnt>>
       ELSE /\ records' = [records EXCEPT ![lock.rid].status = "not_signed"]
            /\ lock' = [phase |-> "idle"]
            /\ cnt' = [cnt EXCEPT !.pending = @ + 1]
            /\ UNCHANGED signed
    /\ UNCHANGED <<clock, budget, ledger, resv, revokes, req, taint, down, cbudget, deployed>>

-----------------------------------------------------------------------------
(* The base actions, with the B-3 state unchanged. Decide never takes a B-3 request (it  *)
(* would only make it pending, never sign it: Eligible is B-1/B-2 only), and the base    *)
(* Sign only signs for a B-1/B-2 slot.                                                   *)

DecideWeb == req.kind # "BudgetedCall" /\ Decide /\ UNCHANGED b3vars
SignWeb   == lock.phase = "recorded" /\ lock.slot \in Slots /\ Sign /\ UNCHANGED b3vars
SignB3    == SignWeb \/ SignCall
ReturnB3  == Return /\ UNCHANGED b3vars
RecoverB3 == Recover /\ UNCHANGED b3vars

NextB3 ==
    \/ (\/ Tick \/ RequestSiwe \/ RequestX402 \/ RequestOther \/ Taint \/ NewTask
        \/ \E s \in Slots : Grant(s) \/ Revoke(s)
        \/ WriteAheadFail \/ Crash) /\ UNCHANGED b3vars
    \/ RequestCall
    \/ \E s \in CallSlots : GrantCall(s) \/ RevokeCall(s) \/ WidenCall(s)
    \/ RevokeAllB3
    \/ \E c \in Contracts : DeployOwn(c)
    \/ DecideWeb \/ DecideCall \/ CallWriteAheadFail
    \/ SignB3 \/ ReturnB3
    \/ RecoverB3

FairnessB3 == WF_varsB3(DecideWeb) /\ WF_varsB3(DecideCall) /\ WF_varsB3(SignB3)
              /\ WF_varsB3(ReturnB3) /\ WF_varsB3(RecoverB3)

SpecB3 == InitB3 /\ [][NextB3]_varsB3 /\ FairnessB3

-----------------------------------------------------------------------------
(* Invariants (ADR-2026-11-27 D8). The base invariants (NeverExceedsCaps, RevokeImmediate,   *)
(* ExpiredInert, TaintDowngrade, RecordBeforeSignature, NoFalseNegative, NoDrop,             *)
(* ReservedBeforeSigned, BudgetMonotone, FallThroughLive and the B-1/B-2 ones) are checked   *)
(* unchanged over the B-3 spec; they range over every signature, B-3 ones included.          *)

IsCall(i) == signed[i].kind = "BudgetedCall"

\* D9 OnlyClosedList as amended: every auto-sign is SIWE, x402 or a B-3 call.
OnlyClosedListB3 == \A i \in Idx(signed) : signed[i].kind \in ClosedListB3

\* No contract creation is ever auto-signed: every 40204 publish is a per-deploy ceremony.
NoCreationAutoSigned == \A i \in Idx(signed) : IsCall(i) => signed[i].rq.to # "create"

\* No auto-signed call carries value.
NoValueAutoSigned == \A i \in Idx(signed) : IsCall(i) => signed[i].rq.value = 0

\* The target is in the set the budget was granted over, and that set holds only contracts
\* this member's wallet deployed from a READY gate record, as of the signature.
OnlyOwnDeployedTargets ==
    \A i \in Idx(signed) : IsCall(i) =>
        /\ signed[i].rq.to \in signed[i].terms
        /\ signed[i].terms \subseteq signed[i].own

\* Chain 40204 only.
ChainPinned == \A i \in Idx(signed) : IsCall(i) => signed[i].rq.chain = "c40204"

\* Calldata that needs a raw-mode ack is never auto-signed.
NoRawAckAutoSigned == \A i \in Idx(signed) : IsCall(i) => signed[i].rq.decoded

\* Approvals, permits, operator, role, ownership and upgrade selectors are never auto-signed,
\* neither as the call itself nor as a call a forwarder runs.
NoDelegationAutoSigned ==
    \A i \in Idx(signed) : IsCall(i) => signed[i].rq.sel = "plain" /\ signed[i].rq.inner = "plain"

\* A forwarder (multicall, batch, aggregate, execute, any function taking calldata or a target
\* plus bytes) is never auto-signed, whatever it wraps (ADR D2 #7: refused, not decoded).
NoForwarderAutoSigned == \A i \in Idx(signed) : IsCall(i) => ~signed[i].rq.fwd

\* The call came in on the session whose budget paid for it (origin agent:<session>).
SessionBound ==
    \A i \in Idx(signed) : IsCall(i) =>
        /\ signed[i].rq.att = signed[i].rq.sess
        /\ signed[i].slot = CallSlot(signed[i].rq.sess)

\* Worst-case gas reserved under one generation of a session's budget never exceeds the cap.
\* Every signature is preceded by its reservation, so this bounds signed gas as well.
GasCapped == \A x \in Sessions, g \in Gens : CallGas(x, g) <= GasCap

\* max_ops per B-3 budget generation, in the store and in the signer log.
CallOpsCapped ==
    /\ \A s \in CallSlots : cbudget[s].used <= CallMaxOps
    /\ \A s \in CallSlots, g \in Gens :
          Cardinality({i \in Idx(signed) : signed[i].slot = s /\ signed[i].gen = g}) <= CallMaxOps

\* RecordBeforeSignature, for a call: the record written first carries the exact call.
RecordBindsCall ==
    \A i \in Idx(signed) : IsCall(i) =>
        /\ signed[i].rid \in Idx(records)
        /\ records[signed[i].rid].rq = signed[i].rq

\* BudgetMonotone for B-3 (action property): within a generation used never decreases,
\* expiry never extends, a revoke never un-does and the target set never changes; the deploy
\* records only grow.
CallBudgetMonotone ==
    [][ /\ \A s \in CallSlots :
            /\ cbudget'[s].gen >= cbudget[s].gen
            /\ cbudget'[s].gen = cbudget[s].gen =>
                  /\ cbudget'[s].used >= cbudget[s].used
                  /\ cbudget'[s].exp = cbudget[s].exp
                  /\ (cbudget[s].revoked => cbudget'[s].revoked)
                  /\ cbudget'[s].targets = cbudget[s].targets
        /\ deployed \subseteq deployed' ]_varsB3

\* Reachability witness for WebSigningBudgetB3_Deploys.cfg: TLC must find a contract deployed
\* after a grant while that grant is live (the deploy records differ from their snapshot at
\* grant), so the two-deploy config exercises the case OnlyOwnDeployedTargets has to hold in.
\* Comparing the target set with the deploy records instead would also be violated by a grant
\* of a subset, with no deploy after it (Codex review of core#844 at df9b8b60, P2).
W_NoDeployDuringLiveGrant ==
    \A s \in CallSlots : CallLive(s) => deployed = cbudget[s].atgrant

\* Reachability witness (RT-17): TLC must find this violated on the green B-3 constants,
\* which shows a budgeted call can be auto-signed at all (the invariants are not vacuous).
W_NoCallAutoSigned == \A i \in Idx(signed) : ~IsCall(i)

=============================================================================
