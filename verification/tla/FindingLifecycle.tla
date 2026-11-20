--------------------------- MODULE FindingLifecycle ---------------------------
(***************************************************************************)
(* Finding triage across replay, cancellation and supervisor crashes.     *)
(*                                                                         *)
(* Models Worker::observe and Worker::confirm (src/core.rs): a finding is *)
(* committed as "pending" before any replay; replays are recorded; the   *)
(* status is decided only after all replays, or as "flaky" once enough   *)
(* mismatches make confirmation impossible. Resume retries pending        *)
(* findings before new search. Required = Replays models crashes;         *)
(* Required = Replays \div 2 + 1 models timeouts.                         *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS Findings, Replays, Required, None

ASSUME Replays \in Nat \ {0} /\ Required \in 1..Replays /\ None \notin Findings

VARIABLES status,      \* durable finding record status
          recMatches,  \* durable record: matching replays when decided
          active,      \* finding being replayed in memory, or None
          matches,     \* volatile replay counters (lost on crash)
          misses

vars == <<status, recMatches, active, matches, misses>>

Statuses == {"absent", "pending", "confirmed", "flaky"}

TypeOK ==
  /\ status \in [Findings -> Statuses]
  /\ recMatches \in [Findings -> 0..Replays]
  /\ active \in Findings \cup {None}
  /\ matches \in 0..Replays /\ misses \in 0..Replays

Init ==
  /\ status = [f \in Findings |-> "absent"]
  /\ recMatches = [f \in Findings |-> 0]
  /\ active = None /\ matches = 0 /\ misses = 0

Tolerance == Replays - Required
Impossible == misses > Tolerance

\* observe(): pending record and blob are durable before replay starts.
Discover(f) ==
  /\ active = None /\ status[f] = "absent"
  /\ status' = [status EXCEPT ![f] = "pending"]
  /\ active' = f /\ matches' = 0 /\ misses' = 0
  /\ UNCHANGED recMatches

\* search(): pending findings are retried on resume.
Retry(f) ==
  /\ active = None /\ status[f] = "pending"
  /\ active' = f /\ matches' = 0 /\ misses' = 0
  /\ UNCHANGED <<status, recMatches>>

Replay(hit) ==
  /\ active # None /\ matches + misses < Replays
  /\ IF hit THEN matches' = matches + 1 /\ UNCHANGED misses
            ELSE misses' = misses + 1 /\ UNCHANGED matches
  /\ UNCHANGED <<status, recMatches, active>>

\* All replays done: decide and write the record.
Finish ==
  /\ active # None /\ matches + misses = Replays
  /\ status' = [status EXCEPT ![active] = IF Impossible THEN "flaky" ELSE "confirmed"]
  /\ recMatches' = [recMatches EXCEPT ![active] = matches]
  /\ active' = None /\ matches' = 0 /\ misses' = 0

\* Budget exhaustion or Ctrl-C: the record is written; still pending unless
\* the mismatches already rule confirmation out.
Cancel ==
  /\ active # None /\ matches + misses < Replays
  /\ status' = [status EXCEPT ![active] = IF Impossible THEN "flaky" ELSE "pending"]
  /\ recMatches' = [recMatches EXCEPT ![active] = matches]
  /\ active' = None /\ matches' = 0 /\ misses' = 0

\* SIGKILL: volatile progress is lost; durable records are unchanged.
Crash ==
  /\ active # None
  /\ active' = None /\ matches' = 0 /\ misses' = 0
  /\ UNCHANGED <<status, recMatches>>

Next ==
  \/ \E f \in Findings : Discover(f) \/ Retry(f)
  \/ \E hit \in BOOLEAN : Replay(hit)
  \/ Finish \/ Cancel \/ Crash

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
\* A confirmed finding reproduced on at least Required replays.
ConfirmedHasEvidence == \A f \in Findings : status[f] = "confirmed" => recMatches[f] >= Required

\* Decisions are final, and an acknowledged finding is never lost.
DecisionsFinal ==
  [][\A f \in Findings :
       /\ status[f] \in {"confirmed", "flaky"} => status'[f] = status[f]
       /\ status[f] # "absent" => status'[f] # "absent"]_vars

\* A finding is confirmed only by completing every replay, never by an
\* interruption.
ConfirmOnlyByFinish ==
  [][\A f \in Findings :
       (status[f] # "confirmed" /\ status'[f] = "confirmed") => (matches + misses = Replays)]_vars
=============================================================================
