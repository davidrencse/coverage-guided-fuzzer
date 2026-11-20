# Formal verification

Two complementary techniques check the parts of the engine where a subtle error would silently corrupt results:

- **TLA+ / TLC** model-checks the **protocols**: concurrent and crash-prone sequences of storage writes, garbage collection, finding triage and cgroup cleanup. TLC explores every reachable state of a bounded model.
- **Lean 4** proves properties of the **algorithms**: pure functions such as the status decoder, the repeated oracle, the minimizer and corpus compaction. The proofs hold for all inputs, not just a bounded set.

Both run in CI (`formal-verification` job) on every push.

## What these results mean, and what they don't

Each model is written by hand to mirror the Rust function or protocol named next to it. Nothing is extracted from the Rust code, so the results establish that **the design is correct**. They do not prove that the Rust implementation matches the model. That correspondence is checked by review and by the Rust tests that exercise the same properties, listed under each item below. TLC results are exhaustive only up to the stated bounds.

## TLA+ models (`tla/`)

| Spec | Models | Properties | Bounds |
|---|---|---|---|
| `CampaignStore.tla` | `store.rs` atomic writes, three-generation rotation, restore fallback, writer lock; `maintenance.rs` compaction and GC; supervisor crashes; checkpoint corruption at any time | `FallbackComplete`: every intact generation can be restored without a missing blob. `RestoreComplete`, `FindingsDurable`, `ImportsDurable`, `TypeOK` | 2 blobs, 5 sequence numbers, 3 retained |
| `CgroupReaper.tla` | `executor/cgroup.rs` leaf create, finish and reap; several supervisors; SIGKILL; PID reuse | `NeverReapsLive`: a running supervisor's leaf is never killed. `ReapLeavesNoOrphans`: after a reap, no dead supervisor's leaf remains | 2 PIDs, 5 process start times |
| `FindingLifecycle.tla` | `core.rs` observe, confirm, cancellation, crash, resume retry | `ConfirmedHasEvidence`, `DecisionsFinal` (confirmed and flaky are final; an acknowledged finding is never lost), `ConfirmOnlyByFinish` | 2 findings, 3 replays; required 2 (timeout) and 3 (crash) |

**Negative models.** Each design decision has a configuration that models the rejected alternative, and `run-tlc.sh` *requires* TLC to find a counterexample for it:

| Config | Rejected design | Required counterexample |
|---|---|---|
| `CampaignStore_NewestOnly.cfg` | GC keeps only the newest checkpoint's references | `FallbackComplete` violated: after the newest generation is corrupted, fallback reaches a deleted blob |
| `CgroupReaper_PidOnly.cfg` | identify leaf owners by PID only | `ReapLeavesNoOrphans` violated: a dead supervisor's leaf survives because its PID was reused |

These negative runs show that each model can detect the failure it is meant to prevent, so a passing model is not passing trivially.

Run locally (Java 11+):

```sh
curl -fsSL -o tla2tools.jar https://github.com/tlaplus/tlaplus/releases/download/v1.7.4/tla2tools.jar
bash verification/run-tlc.sh tla2tools.jar
```

## Lean 4 proofs (`lean/`)

Core Lean only, with no Mathlib. The toolchain is pinned in `lean-toolchain`. The build contains no `sorry`, no `admit` and no added axioms. CI fails if any of them appear.

| Module | Models | Main theorems |
|---|---|---|
| `WaitStatus.lean` | `executor::decode_wait_status` | `exit134_ne_sigabrt`; `exited_never_signal`; `signaled_is_signal` (SIGSYS → sandbox denial, core-dump bit ignored); `signaled_never_exit`; `launcher_codes_are_infrastructure`; `malformed_rejected` |
| `Oracle.lean` | `triage::Oracle::decide`, `Worker::confirm` status rule | `run_complete` / `decide_exact`: **early stopping returns the same verdict as running every trial**; `strict_iff_all`; `decide_sound` (an accepting verdict saw ≥ `required` matches, even with interrupted trials); `interrupted_rejects`; `confirmed_crash_never_mismatched`; `confirmed_timeout_majority`; `interrupted_never_confirmed` |
| `Minimize.lean` | `triage::minimize` | `minimize_preserves` (if the original reproduces, so does the result); `minimize_sublist` (only deletions); `minimize_length_le`; budget accounting; `minimize_zero_budget` |
| `Cover.lean` | `maintenance::select_cover` | `compaction_preserves_coverage`: for **any** choice rule that picks a seed adding coverage, including the Rust argmax with tie-breaking, every stable feature stays covered, and only corpus seeds are kept |
| `Leaf.lean` | `executor::leaf_is_abandoned` | `live_owner_never_reaped`, `foreign_never_reaped`, `reused_pid_reaped`, `dead_owner_reaped`, `legacy_live_never_reaped`, `concurrent_supervisors_safe` |

Build locally (requires [elan](https://github.com/leanprover/elan)):

```sh
cd verification/lean && lake build
```

## Correspondence with Rust tests

| Property | Formal evidence | Rust test |
|---|---|---|
| Exit 134 ≠ SIGABRT | `WaitStatus.lean` | `protocol::private_status_channel_distinguishes_exit_134_from_sigabrt` |
| Oracle stops early, tolerates timeout noise | `Oracle.lean` | `storage_triage::repeated_oracle_tolerates_a_minority_of_misses_and_stops_once_decided` |
| Minimization preserves the oracle within budget | `Minimize.lean` | `storage_triage::minimization_preserves_the_oracle_with_a_strict_execution_budget`, `timeout_reduction_survives_flaky_trials_and_reconfirms_both_inputs` |
| Compaction keeps coverage | `Cover.lean` | `maintenance::cover_selection_keeps_every_stable_feature_with_fewer_smaller_seeds`, `compaction_preserves_coverage_commits_a_checkpoint_and_resumes` |
| GC never breaks fallback | `CampaignStore.tla` | `maintenance::garbage_collection_honors_older_checkpoint_generations_after_compaction` |
| Checkpoint fallback | `CampaignStore.tla` | `storage_triage::checkpoints_fall_back_to_verified_previous_generation` |
| Leaf ownership and PID reuse | `Leaf.lean`, `CgroupReaper.tla` | `protocol::execution_leaves_are_bound_to_a_live_supervisor_by_pid_and_start_time`, native `linux_engine::startup_reaps_abandoned_execution_cgroups_but_not_live_ones` |
| Pending findings survive cancellation | `FindingLifecycle.tla` | `worker::cancellation_during_replay_keeps_finding_pending_for_resume` |
| Majority timeout confirmation | `Oracle.lean`, `FindingLifecycle.tla` | `worker::flaky_timeouts_are_confirmed_by_majority_and_minimized` |

## Not covered

The models do not cover the coverage-runtime memory model, filesystem `fsync` semantics on specific kernels or filesystems, the seccomp filter's completeness, or bubblewrap itself. The isolation boundary is covered by native tests and by the residual-risk statement in [sandbox](../docs/sandbox.md), not by proofs.
