----------------------------- MODULE CgroupReaper -----------------------------
(***************************************************************************)
(* Execution-cgroup leaves shared by several supervisors under one        *)
(* delegated root, with SIGKILL and PID reuse.                            *)
(*                                                                         *)
(* Models src/executor/cgroup.rs (Cgroup::create, finish, reap_abandoned) *)
(* and leaf_is_abandoned in src/executor.rs.                              *)
(*                                                                         *)
(* UseStartTime = TRUE is the implementation: a leaf records its          *)
(* supervisor's PID and process start time. FALSE is the rejected         *)
(* PID-only design; CgroupReaper_PidOnly.cfg must produce a counterexample *)
(* in which a dead supervisor's leaf survives a reap because its PID was  *)
(* reused.                                                                 *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS Pids,          \* PID space (small, to force reuse)
          MaxClock,      \* bound on process start times (state space)
          UseStartTime

VARIABLES alive,         \* [pid |-> start time of the live process, 0 if none]
          leaves,        \* set of [pid, start] leaf records under the root
          clock,         \* monotonic boot clock: start times are unique
          reapedLive,    \* history: some reap removed a live supervisor's leaf
          justReaped     \* the previous step was a reap

vars == <<alive, leaves, clock, reapedLive, justReaped>>

Leaf == [pid : Pids, start : 1..MaxClock]

TypeOK ==
  /\ alive \in [Pids -> 0..MaxClock]
  /\ leaves \subseteq Leaf
  /\ clock \in 1..(MaxClock + 1)
  /\ reapedLive \in BOOLEAN
  /\ justReaped \in BOOLEAN

Init ==
  /\ alive = [p \in Pids |-> 0]
  /\ leaves = {}
  /\ clock = 1
  /\ reapedLive = FALSE
  /\ justReaped = FALSE

\* Owned by a supervisor that is still running.
Live(l) == alive[l.pid] = l.start

Abandoned(l) ==
  IF UseStartTime THEN alive[l.pid] # l.start  \* PID gone, or reused by a later process
                  ELSE alive[l.pid] = 0        \* rejected: only "no such PID"

\* A process starts; a free PID may be one used before (reuse).
Spawn(p) ==
  /\ alive[p] = 0
  /\ clock <= MaxClock
  /\ alive' = [alive EXCEPT ![p] = clock]
  /\ clock' = clock + 1
  /\ UNCHANGED <<leaves, reapedLive>>
  /\ justReaped' = FALSE

\* Cgroup::create for one execution.
CreateLeaf(p) ==
  /\ alive[p] # 0
  /\ leaves' = leaves \cup {[pid |-> p, start |-> alive[p]]}
  /\ UNCHANGED <<alive, clock, reapedLive>>
  /\ justReaped' = FALSE

\* Cgroup::finish: kill, drain and remove the supervisor's own leaf.
FinishLeaf(l) ==
  /\ l \in leaves
  /\ Live(l)
  /\ leaves' = leaves \ {l}
  /\ UNCHANGED <<alive, clock, reapedLive>>
  /\ justReaped' = FALSE

\* SIGKILL of a supervisor: its leaves stay behind.
Die(p) ==
  /\ alive[p] # 0
  /\ alive' = [alive EXCEPT ![p] = 0]
  /\ UNCHANGED <<leaves, clock, reapedLive>>
  /\ justReaped' = FALSE

\* reap_abandoned at a supervisor's launch.
Reap(p) ==
  /\ alive[p] # 0
  /\ leaves' = {l \in leaves : ~Abandoned(l)}
  /\ reapedLive' = (reapedLive \/ \E l \in leaves : Live(l) /\ Abandoned(l))
  /\ UNCHANGED <<alive, clock>>
  /\ justReaped' = TRUE

Next ==
  \E p \in Pids :
    \/ Spawn(p) \/ CreateLeaf(p) \/ Die(p) \/ Reap(p)
    \/ \E l \in leaves : FinishLeaf(l)

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
(* Safety: a running supervisor's execution cgroup is never killed by another. *)
NeverReapsLive == ~reapedLive

(* No leak: right after a reap, every remaining leaf belongs to a live supervisor. *)
ReapLeavesNoOrphans == justReaped => \A l \in leaves : Live(l)
=============================================================================
