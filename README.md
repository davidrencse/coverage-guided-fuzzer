# fuzz: a verified coverage-guided fuzzing engine

[![CI](https://github.com/davidrencse/coverage-guided-fuzzer/actions/workflows/ci.yml/badge.svg)](https://github.com/davidrencse/coverage-guided-fuzzer/actions/workflows/ci.yml)
![Rust 1.89+](https://img.shields.io/badge/rust-1.89%2B-orange)
![Execution: Linux x86-64](https://img.shields.io/badge/execution-Linux%20x86--64-blue)
![Verified: TLA+ · Lean 4](https://img.shields.io/badge/verified-TLA%2B%20%C2%B7%20Lean%204-purple)
![License: MIT](https://img.shields.io/badge/license-MIT-green)

`fuzz` finds crashes, sanitizer errors and hangs in native C and C++ programs. It compiles a target with LLVM SanitizerCoverage, runs every input in a fresh, sandboxed process, and keeps the inputs that reach new code. Findings are confirmed by replay, minimized, and stored so they can be reproduced exactly.

It is built to be **trustworthy**:

- crashes are never misclassified, even through the sandbox;
- results can't be corrupted by crashes or disk damage without the engine noticing;
- the sandbox fails closed rather than silently weakening.

Its storage, triage and cleanup protocols are model-checked in **TLA+**, and its core algorithms are proven in **Lean 4**.

> **Status: pre-1.0 reference engine.** Single worker, spawn-per-execution backend. Verified on Linux CI, including unprivileged runs inside a delegated cgroup. It has not had an independent security review and makes no throughput claims yet. [Release gates](docs/release-gates.md) records exactly what has and has not been verified.

## Contents

[Highlights](#highlights) · [Quick start](#quick-start) · [Product map](#product-map) · [System design](#system-design) · [Feature map](#feature-map) · [Verification](#verification) · [Roadmap](#roadmap) · [Documentation](#documentation) · [Limitations](#limitations)

## Highlights

- **Fresh process per input**, with stdin, file (`@@`) and `LLVMFuzzerTestOneInput` harness adapters, for C and C++, optionally with ASan or UBSan.
- **Fail-closed isolation.** bubblewrap namespaces, a seccomp policy and a delegated cgroup v2 leaf per execution bound memory, processes and CPU. Abandoned cgroups are reaped safely at startup.
- **Exact outcomes.** A trusted launcher reports the raw wait status over a private channel, so SIGABRT is never mistaken for `exit(134)` and seccomp denials are never mistaken for crashes.
- **Calibrated feedback.** Coverage features must repeat across runs before they count, and flaky features are quarantined.
- **Durable campaigns.** Content-addressed inputs, checksummed checkpoints with three-generation fallback, an exclusive writer lock, quotas, and resume after crash or Ctrl-C.
- **Trustworthy triage.** Normalized signatures, replay confirmation (strict for crashes, majority for timeouts), bounded minimization that publishes only a reconfirmed result, and export bundles.
- **Corpus maintenance.** Coverage-preserving compaction and reference-safe garbage collection.

## Quick start

Requires Linux x86-64, Clang and Rust 1.89+. CI runs exactly this sequence on every push.

```sh
cargo build --release
alias fuzz=target/release/fuzz

# 1. Build an instrumented target (immutable: target, target.runner, target.build.json)
fuzz build --source fixtures/branch_target.c --output build/branch-target

# 2. Configure a campaign. The trusted fixture can use the process profile;
#    real targets should use isolation = "namespace" with a delegated cgroup_root.
cp examples/campaign.toml examples/local.toml
sed -i 's/^isolation = .*/isolation = "process"/; /^cgroup_root/d' examples/local.toml

# 3. Fuzz, inspect, reproduce
fuzz run --manifest examples/local.toml --iterations 2000
fuzz status --campaign campaigns/demo
fuzz findings --campaign campaigns/demo   # records grouped into distinct defects
fuzz replay --campaign campaigns/demo --finding <representative id from fuzz findings>
```

Exit code `10` means confirmed findings. The [operations guide](docs/operations.md) covers the command reference, manifest keys, exit codes and recovery procedures. Isolation setup is in [sandbox](docs/sandbox.md).

## Product map

Who uses `fuzz`, for what, and which commands serve each job.

```mermaid
flowchart LR
  subgraph Prepare
    B[fuzz build<br/>instrument + sanitize] --> D[fuzz doctor<br/>check host]
  end
  subgraph Discover
    R[fuzz run] --> S[fuzz status] --> FG[fuzz findings]
    S --> RS[fuzz resume<br/>extend budgets]
    I[fuzz corpus import] --> RS
  end
  subgraph Triage
    RP[fuzz replay] --> M[fuzz minimize] --> E[fuzz export<br/>repro bundle]
  end
  subgraph Maintain
    V[fuzz corpus verify] --> C[fuzz corpus compact] --> G[fuzz corpus gc]
  end
  Prepare --> Discover --> Triage
  Discover --> Maintain
```

| User | Goal | Capabilities |
|---|---|---|
| Security engineer | find memory-safety bugs in a parser or decoder | ASan/UBSan builds, harness adapter, namespace isolation, confirmed and minimized findings |
| Developer | reproduce and fix a reported crash | `replay` (original or minimized), `export` bundle with build identity and reproduce argv |
| CI / release owner | gate releases on fuzzing results | deterministic budgets, exit codes (`0`, `10`, `20`, `30`, `130`), `status --json` |
| Platform operator | run long campaigns on shared hosts | delegated cgroup limits, resume after crash, quotas, compaction, garbage collection |
| Researcher | extend search or execution | `Backend` trait, deterministic mutator, checkpointed RNG, formal models to extend |

## System design

```mermaid
flowchart TB
  subgraph Trusted["Trusted supervisor (Rust)"]
    CLI[CLI and exit codes] --> W[Worker<br/>search, observe, confirm]
    W --> SCH[Scheduler] & MUT[Mutator] & FB[Calibrated feedback] & TRI[Triage<br/>signature, oracle, reduce]
    W --> ST[(Campaign store<br/>blobs, records, checkpoints, lock)]
    MNT[Maintenance<br/>compact, gc] --> ST
    W --> EX[SpawnExecutor]
    EX --> CG[cgroup leaf lifecycle<br/>and reaper]
  end
  subgraph Boundary["Execution boundary (per input)"]
    BW[bubblewrap namespaces<br/>+ seccomp + cgroup v2] --> LN[Trusted launcher]
    LN --> TG[Instrumented target<br/>+ coverage runtime]
  end
  EX -->|spawn| BW
  LN -->|24-byte raw wait status,<br/>private socket| EX
  TG -->|coverage presence bytes,<br/>validated ABI v1| EX
```

| Concern | Design | Why |
|---|---|---|
| Execution model | one fresh process per input | an oracle with no state carried between runs, before any forkserver optimization ([ADR 001](docs/adr/001-reference-engine.md)) |
| Outcome fidelity | launcher reports the raw `waitpid` status over an inherited socket that is replaced before `exec` | bubblewrap rewrites signals into exit codes; the target cannot forge the channel |
| Untrusted observations | coverage, logs and status are validated (magic, ABI, run ID, guard range, boolean bytes) | the target controls its own memory; invalid coverage never enters the corpus |
| Isolation | namespace profile by default, no automatic fallback, delegated cgroup per execution | fail closed; bounded memory, PIDs and CPU; OOM reported as `MemoryLimit` |
| Durability | content-addressed blobs, atomic writes, checksummed checkpoints, three generations, OS writer lock | survive SIGKILL and single-file corruption without silent state loss |
| Triage | build-scoped signatures; strict confirmation for crashes, majority for timeouts; reconfirmed minimization | reported findings reproduce; host load can't erase real hangs |
| Maintenance | offline compaction (set cover) and GC over every retained generation | reclaim space without breaking checkpoint fallback ([ADR 002](docs/adr/002-timeouts-maintenance-and-reaping.md)) |

The full design is in [architecture](docs/architecture.md): module map, execution sequence, ABIs, isolation profiles, search loop, finding lifecycle, store layout, failure handling and extension points.

## Feature map

Evidence: **N** native Linux CI · **U** unit/integration tests · **P** Lean proof · **M** TLA+ model check. The [feature map](docs/feature-map.md) covers every capability with code locations.

| Area | Capability | Evidence |
|---|---|---|
| Build | SanitizerCoverage instrumentation, ASan, harness driver, immutable digested artifacts | N |
| Build | UBSan, C++ targets | built by the same path; no native fixture yet |
| Execute | fresh process, stdin/file/harness adapters, crash/hang/exit/flood classification | N |
| Execute | private terminal-status channel | N · U · P |
| Execute | namespace isolation, seccomp denial, cgroup OOM and PID limits | N |
| Execute | abandoned-cgroup reaping (PID + start time) | N · U · P · M |
| Search | calibration, round-robin scheduling, deterministic mutator, dictionaries, budgets, resume | U |
| Triage | normalized signatures, strict and majority confirmation | N · U · P · M |
| Triage | grouping findings into defects by signature (`fuzz findings`) | N · U |
| Triage | bounded minimization with reconfirmation, including timeouts | U · P |
| Store | content-addressed blobs, checkpoint fallback, writer lock, quotas | U · M |
| Maintain | `corpus compact` / `corpus gc` | N · U · P · M |
| Operate | `status`, `findings`, `replay`, `export`, `corpus verify`, exit codes | N |

## Verification

| Layer | What runs | Where |
|---|---|---|
| Portable tests | protocol decoders, store, worker state machine, triage, maintenance (deterministic fake backends) | Linux and Windows CI |
| Native tests | real instrumented fixtures: crash, hang, log flood, adapters, build tamper detection | Linux CI |
| End-to-end | the quick start, then replay of every confirmed finding, export, compact, resume, gc, verify | Linux CI |
| Isolation | host-read and socket denial, cgroup OOM, fork-bomb limit, ASan, abandoned-cgroup reaping, as an unprivileged user in a delegated cgroup | Linux CI (`delegated-isolation`) |
| TLA+ / TLC | `CampaignStore` (94,035 states), `FindingLifecycle`, `CgroupReaper`, plus **negative models** that must yield a counterexample | CI (`formal-verification`) |
| Lean 4 | wait-status decoder, repeated oracle (early stopping is exact), minimizer (preserves reproduction, only deletes), compaction (preserves coverage), leaf ownership; no `sorry`, no axioms | CI (`formal-verification`) |

The models mirror the Rust code by hand rather than being extracted from it. The [verification guide](verification/README.md) explains exactly what each result does and does not establish.

```sh
cargo test --locked                                    # portable + native suite
bash verification/run-tlc.sh path/to/tla2tools.jar     # TLA+ models
(cd verification/lean && lake build)                   # Lean proofs
```

## Roadmap

```mermaid
flowchart LR
  M0[M0 Contracts<br/>✅] --> M1[M1 Reference engine<br/>✅] --> M2[M2 Correctness<br/>and isolation ✅] --> M3[M3 Performance<br/>◐] --> M4[M4 Production<br/>operations] --> M5[M5 Research<br/>extensions]
```

| Milestone | Scope | Status |
|---|---|---|
| **M0** Contracts | manifest schema, target ABI, fixtures, threat model | ✅ done |
| **M1** Reference engine | spawn executor, guard coverage, mutation, scheduler, corpus, CLI, replay | ✅ done, native CI |
| **M2** Correctness and isolation | resource limits, sandbox, calibration, dedup, minimization, checkpoints, formal models | ✅ done for a single worker |
| **M3** Performance | corpus compaction ✅ · finding grouping by signature ✅ · forkserver and persistent backends · controlled benchmarks | ◐ in progress |
| **M4** Production operations | multiple workers and leases, Prometheus metrics, retention policy, independent security review, multi-day soak tests | planned |
| **M5** Research | structured/grammar inputs, extra feedback signals, ARM64, binary-only targets | planned |

Next up, in priority order: UBSan and C++ native fixtures; a forkserver backend behind `core::Backend` with equivalence tests against the spawn oracle; a benchmark harness.

## Documentation

| Document | Contents |
|---|---|
| [Architecture](docs/architecture.md) | system design: components, data flow, ABIs, store, failure handling |
| [Feature map](docs/feature-map.md) | every capability with its code, tests and formal evidence |
| [Operations guide](docs/operations.md) | requirements, cgroup setup, manifest reference, commands, exit codes, recovery |
| [Sandbox](docs/sandbox.md) | isolation profiles, syscall policy, residual risks |
| [Verification](verification/README.md) | TLA+ models, Lean theorems, model-to-code correspondence |
| [Release gates](docs/release-gates.md) | CI evidence and verification status against the roadmap |
| [ADRs](docs/adr/) | design decisions |
| [Architecture plan](Coverage_Guided_Fuzzing_Engine_Architecture.md) | long-range design (M0–M5) |
| [Security](SECURITY.md) · [Contributing](CONTRIBUTING.md) · [Changelog](CHANGELOG.md) | policies and history |

## Limitations

- One worker, with a spawn-per-execution backend (no forkserver or persistent mode yet), so throughput is modest.
- One instrumented translation unit per build. Instrumented shared libraries are rejected. Build-system integration is out of scope.
- Coverage features are guard IDs for one build, not a source-line coverage percentage.
- Findings are grouped by signature within a build; cross-build or cross-version deduplication is not attempted.
- The `process` profile is for trusted fixtures only. Only `namespace` with a delegated cgroup isolates untrusted targets.

## License

[MIT](LICENSE)
