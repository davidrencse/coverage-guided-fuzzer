---------------------------- MODULE CampaignStore ----------------------------
(***************************************************************************)
(* Durable campaign storage: content-addressed blobs, retained checkpoint *)
(* generations, finding records, staged imports, corpus compaction,       *)
(* garbage collection, supervisor crashes and checkpoint corruption.      *)
(*                                                                         *)
(* Models src/store.rs (atomic writes, generation rotation, restore       *)
(* fallback, writer lock), src/core.rs (blob-before-reference ordering)   *)
(* and src/maintenance.rs (compact, collect_garbage).                     *)
(*                                                                         *)
(* GcAllGenerations = TRUE is the implemented design: GC keeps blobs      *)
(* referenced by ANY intact retained generation. FALSE is the rejected    *)
(* design (newest checkpoint only); CampaignStore_NewestOnly.cfg must     *)
(* produce a counterexample in which checkpoint fallback hits a deleted   *)
(* blob.                                                                   *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS Blobs,            \* finite universe of content IDs
          MaxSeq,           \* bound on checkpoint sequence numbers (state space)
          Retained,         \* generations kept by Store::checkpoint (3)
          GcAllGenerations  \* TRUE: implementation; FALSE: rejected design

ASSUME Retained \in Nat \ {0} /\ MaxSeq \in Nat /\ GcAllGenerations \in BOOLEAN

VARIABLES stored,    \* blob IDs present in blobs/
          ckpt,      \* retained checkpoint files: [seq |-> referenced blobs]
          valid,     \* sequence numbers whose checkpoint file is intact
          findings,  \* blobs referenced by committed finding records
          imports,   \* blobs listed in imports.json
          lock,      \* OS writer lock holder
          nextSeq

vars == <<stored, ckpt, valid, findings, imports, lock, nextSeq>>

Holders == {"none", "worker", "maintainer"}

TypeOK ==
  /\ stored \subseteq Blobs
  /\ DOMAIN ckpt \subseteq 1..MaxSeq
  /\ \A s \in DOMAIN ckpt : ckpt[s] \subseteq Blobs
  /\ valid \subseteq DOMAIN ckpt
  /\ findings \subseteq Blobs
  /\ imports \subseteq Blobs
  /\ lock \in Holders
  /\ nextSeq \in 1..(MaxSeq + 1)

Init ==
  /\ stored = {}
  /\ ckpt = [s \in {} |-> {}]
  /\ valid = {}
  /\ findings = {}
  /\ imports = {}
  /\ lock = "none"
  /\ nextSeq = 1

\* Store::restore returns the newest intact generation.
Latest == CHOOSE s \in valid : \A t \in valid : t <= s

\* Store::checkpoint keeps the Retained highest-numbered files, intact or not.
Keep(S) == {s \in S : Cardinality({t \in S : t > s}) < Retained}

\* Atomic write (temp file + fsync + rename), then rotation. A crash between
\* the write and the rotation only retains extra generations, which is safe.
DoCommit(refs) ==
  LET D == Keep(DOMAIN ckpt \cup {nextSeq})
  IN /\ nextSeq <= MaxSeq
     /\ ckpt' = [s \in D |-> IF s = nextSeq THEN refs ELSE ckpt[s]]
     /\ valid' = (valid \cap D) \cup {nextSeq}
     /\ nextSeq' = nextSeq + 1

\* The OS lock is exclusive and is released when the holder exits or is killed.
Acquire(who) ==
  /\ lock = "none"
  /\ lock' = who
  /\ UNCHANGED <<stored, ckpt, valid, findings, imports, nextSeq>>

ReleaseOrCrash ==
  /\ lock # "none"
  /\ lock' = "none"
  /\ UNCHANGED <<stored, ckpt, valid, findings, imports, nextSeq>>

\* put_blob by the worker (seeds, findings) or the import command. An
\* interrupted commit leaves an unreferenced blob: PutBlob followed by a crash.
PutBlob(b) ==
  /\ lock # "none"
  /\ stored' = stored \cup {b}
  /\ UNCHANGED <<ckpt, valid, findings, imports, lock, nextSeq>>

\* The worker references only blobs it has already stored.
WorkerCheckpoint(refs) ==
  /\ lock = "worker"
  /\ refs \subseteq stored
  /\ DoCommit(refs)
  /\ UNCHANGED <<stored, findings, imports, lock>>

RecordFinding(b) ==
  /\ lock = "worker"
  /\ b \in stored
  /\ findings' = findings \cup {b}
  /\ UNCHANGED <<stored, ckpt, valid, imports, lock, nextSeq>>

StageImport(b) ==
  /\ lock = "maintainer"
  /\ b \in stored
  /\ imports' = imports \cup {b}
  /\ UNCHANGED <<stored, ckpt, valid, findings, lock, nextSeq>>

\* The worker removes an import from imports.json after the checkpoint that
\* calibrated it. Whether the input was admitted is WorkerCheckpoint's choice.
ConsumeImport(b) ==
  /\ lock = "worker"
  /\ b \in imports
  /\ imports' = imports \ {b}
  /\ UNCHANGED <<stored, ckpt, valid, findings, lock, nextSeq>>

\* maintenance::compact: a subset of the newest intact corpus, as a new generation.
Compact(refs) ==
  /\ lock = "maintainer"
  /\ valid # {}
  /\ refs \subseteq ckpt[Latest]
  /\ DoCommit(refs)
  /\ UNCHANGED <<stored, findings, imports, lock>>

GcRoots ==
  LET gens == IF GcAllGenerations THEN valid ELSE {Latest}
  IN UNION {ckpt[s] : s \in gens} \cup findings \cup imports

\* maintenance::collect_garbage: refuses without an intact checkpoint or when a
\* referenced blob is already missing; otherwise deletes every unreferenced blob.
Gc ==
  /\ lock = "maintainer"
  /\ valid # {}
  /\ GcRoots \subseteq stored
  /\ stored' = stored \cap GcRoots
  /\ UNCHANGED <<ckpt, valid, findings, imports, lock, nextSeq>>

\* Disk damage to one checkpoint file, at any time. Restore will skip it.
Corrupt(s) ==
  /\ s \in valid
  /\ valid' = valid \ {s}
  /\ UNCHANGED <<stored, ckpt, findings, imports, lock, nextSeq>>

Next ==
  \/ \E who \in {"worker", "maintainer"} : Acquire(who)
  \/ ReleaseOrCrash
  \/ \E b \in Blobs : PutBlob(b) \/ RecordFinding(b) \/ StageImport(b) \/ ConsumeImport(b)
  \/ \E refs \in SUBSET Blobs : WorkerCheckpoint(refs) \/ Compact(refs)
  \/ Gc
  \/ \E s \in 1..MaxSeq : Corrupt(s)

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
(* Safety properties *)

\* Every intact generation can be restored completely, so checkpoint fallback
\* never meets a missing blob (resume "fails explicitly on corrupt referenced blobs").
FallbackComplete == \A s \in valid : ckpt[s] \subseteq stored

\* Whatever restore returns is complete.
RestoreComplete == valid # {} => ckpt[Latest] \subseteq stored

\* Finding evidence and staged imports are never collected.
FindingsDurable == findings \subseteq stored
ImportsDurable == imports \subseteq stored

Safety == FallbackComplete /\ RestoreComplete /\ FindingsDurable /\ ImportsDurable
=============================================================================
