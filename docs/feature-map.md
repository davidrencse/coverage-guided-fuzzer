# Feature map

Every capability, where it lives, and what evidence backs it. Status as of 2026-12-08.

**Evidence levels**

| Mark | Meaning |
|---|---|
| **N** | Native: exercised against real instrumented targets on Linux CI (`portable-and-native` or `delegated-isolation` job) |
| **U** | Unit/integration: exercised by the portable suite, with a deterministic in-memory backend where execution is involved |
| **P** | Proven in Lean 4 over a model of the algorithm (`verification/lean`) |
| **M** | Model-checked with TLC over a TLA+ model of the protocol (`verification/tla`) |
| — | Not yet covered by that kind of evidence |

```mermaid
mindmap
  root((fuzz))
    Build
      SanitizerCoverage guards
      ASan / UBSan
      Byte harness
      C and C++
      Immutable digested artifacts
    Execute
      Fresh process per input
      stdin / file / harness adapters
      Private terminal status
      Coverage ABI v1
      Namespace profile
      Process profile
      cgroup v2 limits
      Abandoned cgroup reaping
    Search
      Calibrated stable features
      Round-robin scheduler
      Deterministic mutator
      Dictionaries
      Budgets and resume
    Triage
      Normalized signatures
      Confirmation oracle
      Tolerant timeout oracle
      Bounded minimization
    Store
      Content-addressed blobs
      Checkpoint generations
      Writer lock
      Quotas
      Compaction
      Garbage collection
    Operate
      status / replay / export
      corpus verify / import
      doctor
      Exit codes
```

## Build

| Feature | Code | Evidence | Notes |
|---|---|---|---|
| `fuzz build` with trace-pc-guard instrumentation | `src/instrument.rs` | N | uninstrumented runtime; one translation unit per build |
| ASan / UBSan builds | `src/instrument.rs` | N (ASan) | UBSan is built the same way, but no native test exercises it yet |
| `LLVMFuzzerTestOneInput` harness driver | `runtime/harness.c` | N | fresh process per input |
| C++ targets (`--compiler clang++`) | `src/instrument.rs` | — | runtime compiled as C; no native C++ fixture yet |
| Immutable outputs, metadata, digests, build identity | `src/instrument.rs`, `model::Build::identity` | N, U | target and launcher digests checked before every executor start |

## Execution

| Feature | Code | Evidence | Notes |
|---|---|---|---|
| Fresh process per input, coverage reset | `executor/linux.rs` | N | |
| stdin, file (`@@`), harness adapters | `executor/linux.rs`, `runtime/runner.c` | N | |
| Crash / hang / exit / log-flood classification | `executor/linux.rs` | N | |
| Private terminal-status channel (bubblewrap-proof) | `runtime/runner.c`, `executor::decode_wait_status` | N, U, P | `WaitStatus.lean`: exits and signals never confused; SIGSYS is a sandbox denial |
| Coverage ABI v1 handshake and validation | `runtime/coverage.c`, `executor::decode_coverage` | N, U | rejects foreign run IDs, out-of-range guards, non-boolean bytes |
| Namespace profile (bubblewrap + seccomp) | `executor/linux.rs`, `executor/seccomp.rs` | N | host-file read and socket denial verified in CI |
| Delegated cgroup v2 limits, OOM as `MemoryLimit` | `executor/cgroup.rs` | N | |
| Process tree limit (`pids.max`) | `executor/cgroup.rs` | N | fork-bomb fixture |
| Process profile for trusted fixtures | `executor/linux.rs`, `runtime/runner.c` | N | denies descendants; no filesystem or network isolation |
| Abandoned-cgroup reaping (PID + start time) | `executor/cgroup.rs`, `executor::leaf_is_abandoned` | N, U, P, M | `Leaf.lean`, `CgroupReaper.tla` (negative model: PID-only leaks) |
| Cancellation (Ctrl-C) | `main.rs`, `core.rs`, `executor/linux.rs` | U | the native kill path is used by the timeout tests |

## Search

| Feature | Code | Evidence | Notes |
|---|---|---|---|
| Stable-feature calibration, unstable quarantine | `feedback.rs`, `core::consider` | U | |
| Round-robin scheduler | `scheduler.rs` | U | |
| Deterministic SplitMix64 mutator, 9 families | `mutation.rs` | U (property tests) | RNG state checkpointed |
| Dictionaries | `mutation.rs` | U | |
| Iteration, duration and storage budgets; resume extension | `core.rs`, `main.rs` | U | |
| Seed import and staged corpus import | `store::import_seeds`, `core::search` | U | |

## Triage

| Feature | Code | Evidence | Notes |
|---|---|---|---|
| Normalized crash signatures | `triage::signature` | N (ASan repeat), U | addresses, PIDs and private image paths removed |
| Durable pending finding before replay | `core::observe` | U, M | `FindingLifecycle.tla` |
| Strict confirmation (crash / sanitizer) | `core::confirm`, `triage::Oracle` | U, P, M | |
| Tolerant timeout confirmation (majority) | `core::confirm`, `triage::Oracle` | U, P, M | |
| Early-stopping repeated oracle | `triage::Oracle::decide` | U, P | `Oracle.lean`: early stop equals full evaluation |
| Bounded minimization with reconfirmation | `triage::{minimize, reduce}` | U, P | `Minimize.lean`: preserves reproduction, subsequence, budget |
| Timeout minimization (two of three) | `triage::reduce` | U | |
| `fuzz replay`, `fuzz export` | `main.rs` | N (smoke test) | |
| `fuzz minimize` (CLI) | `main.rs` | U | same `triage::reduce` path as the worker; the CLI command is not in the smoke test |
| Grouping findings by signature | `grouping::group_findings`, `fuzz findings` | U, N (smoke test) | one representative per defect: confirmed first, then smallest reproducer |

## Store and maintenance

| Feature | Code | Evidence | Notes |
|---|---|---|---|
| Content-addressed, verified blobs | `store.rs` | U, M | |
| Atomic records, checksummed checkpoints, three generations | `store.rs` | U, M | `CampaignStore.tla` |
| Corrupt-checkpoint fallback | `store::restore` | U, M | |
| Exclusive writer lock | `store::open` | U, M | |
| Storage quota and admission reserve | `store.rs` | U | |
| `corpus compact` | `maintenance::compact` | N (smoke test), U, P | `Cover.lean`: coverage preserved, picks are corpus seeds |
| `corpus gc` | `maintenance::collect_garbage` | N (smoke test), U, M | negative model: newest-only GC breaks fallback |
| `corpus verify` / `corpus import` | `main.rs` | N (verify in smoke test), U | |

## Operations

| Feature | Code | Evidence |
|---|---|---|
| `status --json` | `main.rs` | N (smoke test) |
| `doctor` | `main.rs` | — |
| Exit codes 0 / 10 / 20 / 30 / 130 | `main.rs` | N (10 via smoke test), U (20 via CLI test) |

## Planned (not implemented)

| Feature | Plan milestone |
|---|---|
| Forkserver and persistent execution backends | M3 |
| Performance benchmarks against a controlled baseline | M3 |
| Multi-worker and distributed coordination, leases | M4 |
| Prometheus metrics endpoint, dashboards | M4 |
| Automatic retention policy | M4 |
| Independent security review | M4 |
| Structured or grammar inputs, ARM64, binary-only targets | M5 |
