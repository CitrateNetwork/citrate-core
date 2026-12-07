----------------------------- MODULE FlTogether -----------------------------
(***************************************************************************)
(* L8-WP10: Train together's one consent. Mirrors                          *)
(* src-tauri/src/lanes/l8/fl_together_consent.rs (apply, withdraw) and     *)
(* fl_together_records.rs (the real records).                              *)
(*                                                                         *)
(* Core builds a plan from the round list read now and keeps it; the       *)
(* member approves that plan's card; apply re-reads the list and refuses a *)
(* round that changed, then writes the data consent, the share and the     *)
(* per-round consent LAST. Any write may fail: the earlier ones are taken  *)
(* back (all or none). The worker reads only the per-round consent and     *)
(* checks it on every tick. Withdraw removes the per-round consent first;  *)
(* the worker is stopped by the next tick at the latest. The coordinator   *)
(* changes a round's version at any time.                                  *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS Rounds, Versions

Steps == {"idle", "data", "share"}

VARIABLES
    cat,        \* cat[r]: the round's version in the coordinator's list now
    planned,    \* planned[r]: the version core's plan read, 0 when there is no plan
    approvedV,  \* approvedV[r]: the version of the card the member approved, 0 = none
    step,       \* step[r]: how far an apply has written
    data,       \* data[r]: the data consent (switch on, or the dataset's round consent)
    share,      \* share[r]: the compute share in the sealed terms
    consent,    \* consent[r]: the round in fl_consent.json (what the worker reads)
    worker,     \* worker[r]: "on" while the worker trains round r
    pending,    \* pending[r]: consent withdrawn while the worker ran, until the next tick
    appliedV,   \* ghost: the version apply re-read when it wrote consent[r]
    snapData, snapShare \* ghost: data and share before the current apply began

vars == <<cat, planned, approvedV, step, data, share, consent, worker, pending, appliedV,
          snapData, snapShare>>

Vs0 == Versions \cup {0}

TypeOK ==
    /\ cat \in [Rounds -> Versions]
    /\ planned \in [Rounds -> Vs0]
    /\ approvedV \in [Rounds -> Vs0]
    /\ step \in [Rounds -> Steps]
    /\ data \in [Rounds -> BOOLEAN]
    /\ share \in [Rounds -> BOOLEAN]
    /\ consent \in [Rounds -> BOOLEAN]
    /\ worker \in [Rounds -> {"off", "on"}]
    /\ pending \in [Rounds -> BOOLEAN]
    /\ appliedV \in [Rounds -> Vs0]
    /\ snapData \in [Rounds -> BOOLEAN]
    /\ snapShare \in [Rounds -> BOOLEAN]

Init ==
    /\ cat \in [Rounds -> Versions]
    /\ planned = [r \in Rounds |-> 0]
    /\ approvedV = [r \in Rounds |-> 0]
    /\ step = [r \in Rounds |-> "idle"]
    /\ data = [r \in Rounds |-> FALSE]
    /\ share = [r \in Rounds |-> FALSE]
    /\ consent = [r \in Rounds |-> FALSE]
    /\ worker = [r \in Rounds |-> "off"]
    /\ pending = [r \in Rounds |-> FALSE]
    /\ appliedV = [r \in Rounds |-> 0]
    /\ snapData = [r \in Rounds |-> FALSE]
    /\ snapShare = [r \in Rounds |-> FALSE]

(* The coordinator publishes a new version of round r (base model, adapter, config...). *)
Change(r) ==
    /\ \E v \in Versions \ {cat[r]} : cat' = [cat EXCEPT ![r] = v]
    /\ UNCHANGED <<planned, approvedV, step, data, share, consent, worker, pending, appliedV,
                   snapData, snapShare>>

(* fl_together_plan: core reads the list now and keeps the plan; nothing is written. *)
Plan(r) ==
    /\ step[r] = "idle" /\ ~consent[r]
    /\ planned' = [planned EXCEPT ![r] = cat[r]]
    /\ approvedV' = [approvedV EXCEPT ![r] = 0]
    /\ UNCHANGED <<cat, step, data, share, consent, worker, pending, appliedV, snapData, snapShare>>

(* The member approves the core-rendered card of core's plan. *)
Approve(r) ==
    /\ planned[r] # 0 /\ step[r] = "idle" /\ ~consent[r]
    /\ approvedV' = [approvedV EXCEPT ![r] = planned[r]]
    /\ UNCHANGED <<cat, planned, step, data, share, consent, worker, pending, appliedV,
                   snapData, snapShare>>

(* fl_together_consent_apply: the plan is taken out (one approval applies once), the list is
   re-read and must still hold the reviewed version, then the data consent is written. *)
BeginApply(r) ==
    /\ step[r] = "idle" /\ ~consent[r]
    /\ approvedV[r] # 0 /\ planned[r] = approvedV[r]
    /\ cat[r] = planned[r]
    /\ planned' = [planned EXCEPT ![r] = 0]
    /\ appliedV' = [appliedV EXCEPT ![r] = cat[r]]
    /\ snapData' = [snapData EXCEPT ![r] = data[r]]
    /\ snapShare' = [snapShare EXCEPT ![r] = share[r]]
    /\ data' = [data EXCEPT ![r] = TRUE]
    /\ step' = [step EXCEPT ![r] = "data"]
    /\ UNCHANGED <<cat, approvedV, share, consent, worker, pending>>

WriteShare(r) ==
    /\ step[r] = "data"
    /\ share' = [share EXCEPT ![r] = TRUE]
    /\ step' = [step EXCEPT ![r] = "share"]
    /\ UNCHANGED <<cat, planned, approvedV, data, consent, worker, pending, appliedV,
                   snapData, snapShare>>

(* The per-round consent, written last. *)
WriteConsent(r) ==
    /\ step[r] = "share"
    /\ consent' = [consent EXCEPT ![r] = TRUE]
    /\ step' = [step EXCEPT ![r] = "idle"]
    /\ UNCHANGED <<cat, planned, approvedV, data, share, worker, pending, appliedV,
                   snapData, snapShare>>

(* A write fails: every earlier write of this apply is taken back. *)
Fail(r) ==
    /\ step[r] \in {"data", "share"}
    /\ data' = [data EXCEPT ![r] = snapData[r]]
    /\ share' = [share EXCEPT ![r] = snapShare[r]]
    /\ step' = [step EXCEPT ![r] = "idle"]
    /\ UNCHANGED <<cat, planned, approvedV, consent, worker, pending, appliedV,
                   snapData, snapShare>>

(* fl_together_withdraw: the per-round consent goes first, then the data consent; the worker,
   if running, stops at the next tick. The share stays in the member's terms. *)
Withdraw(r) ==
    /\ consent[r] /\ step[r] = "idle"
    /\ consent' = [consent EXCEPT ![r] = FALSE]
    /\ data' = [data EXCEPT ![r] = FALSE]
    /\ pending' = [pending EXCEPT ![r] = (worker[r] = "on")]
    /\ snapData' = [snapData EXCEPT ![r] = FALSE]
    /\ snapShare' = [snapShare EXCEPT ![r] = share[r]]
    /\ UNCHANGED <<cat, planned, approvedV, step, share, worker, appliedV>>

(* The worker starts a round only from the consent file. *)
WorkerStart(r) ==
    /\ consent[r] /\ worker[r] = "off"
    /\ worker' = [worker EXCEPT ![r] = "on"]
    /\ UNCHANGED <<cat, planned, approvedV, step, data, share, consent, pending, appliedV,
                   snapData, snapShare>>

(* The worker's tick: it re-reads the consent file and stops every round no longer in it. *)
Tick ==
    /\ worker' = [r \in Rounds |-> IF consent[r] THEN worker[r] ELSE "off"]
    /\ pending' = [r \in Rounds |-> FALSE]
    /\ UNCHANGED <<cat, planned, approvedV, step, data, share, consent, appliedV,
                   snapData, snapShare>>

Next ==
    \/ Tick
    \/ \E r \in Rounds :
        \/ Change(r) \/ Plan(r) \/ Approve(r) \/ BeginApply(r) \/ WriteShare(r)
        \/ WriteConsent(r) \/ Fail(r) \/ Withdraw(r) \/ WorkerStart(r)

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
(* The worker never sees a round without its data and share (D-29 written last). *)
ConsentOnlyWithDataAndShare == \A r \in Rounds : consent[r] => data[r] /\ share[r]

(* Consent is written only for the version of the round the member approved, re-read at apply. *)
AppliedOnlyWhatWasApproved == \A r \in Rounds : consent[r] => appliedV[r] = approvedV[r]

(* All or none: outside an apply, a round with no consent holds the data and share it had
   before the apply began (a failed apply leaves nothing behind). *)
NoHalfJoin ==
    \A r \in Rounds :
        (step[r] = "idle" /\ ~consent[r]) => (data[r] = snapData[r] /\ share[r] = snapShare[r])

(* WorkerRunsOnlyWithConsent and WithdrawStopsWithinOneTick: a running round has consent, or
   its consent was withdrawn since the last tick (which stops it). *)
WorkerRunsOnlyWithConsent ==
    \A r \in Rounds : worker[r] = "on" => (consent[r] \/ pending[r])

(* Reachability witness: a member can join (TLC is expected to report this violated). *)
NeverJoins == \A r \in Rounds : ~consent[r]

(* Reachability witness: a withdrawal while the worker runs happens. *)
NeverPendingStop == \A r \in Rounds : ~pending[r]

=============================================================================
