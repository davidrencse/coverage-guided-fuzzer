# Coverage-Guided Fuzzing Engine
## Industrial engineering architecture and implementation specification
**Revision:** 1.0 · Proposed design · December 2026

This is a greenfield design for authorized testing of software owned by, or explicitly entrusted to, the operator. It is a specification, not a claim of implementation or demonstrated performance.

## 1. Product charter
Build a deterministic, observable, resource-bounded evolutionary testing engine for native software. The initial release targets Linux x86-64, source-available C/C++ libraries and CLI programs, with a Rust supervisor and C-compatible instrumentation runtime. ARM64, binary-only, stateful and distributed modes follow after the core is verified. The engine should find failures and provide actionable reproductions, not attempt exploitation.

### Non-goals
No internet-wide scanning, automatic exploitation, remote production testing, arbitrary plugin execution across trust boundaries, universal target compatibility, or promises of exhaustive correctness. Coverage is a heuristic, not proof of safety.

### Success criteria
- Correctly retain inputs introducing stable new features.
- Reproduce seeded memory safety, assertion, invariant and timeout failures in controlled fixtures.
- Keep target crashes independent of the supervisor lifecycle.
- Resume after interruption without losing acknowledged findings.
- Demonstrate statistically defensible coverage progress against baselines.
- Fail closed when isolation, protocol negotiation, or configuration validation fails.

## 2. Conceptual map
```mermaid
mindmap
  root((Fuzzing engine))
    Discovery
      Seed corpus
      Mutation
      Scheduling
      Coverage feedback
    Execution
      Instrumentation
      Harness
      Process isolation
      Resource limits
    Findings
      Failure oracles
      Reproduction
      Deduplication
      Minimization
    Operations
      Persistence
      Metrics
      Campaign control
      Workers
    Quality
      Benchmarks
      Regression
      Safety controls
      Reproducibility
```

## 3. System context and execution loop
```mermaid
flowchart TD
  O[Operator and CI] --> C[Campaign supervisor]
  C --> S[Seed scheduler]
  S --> M[Mutation pipeline]
  M --> E[Isolated executor]
  E --> F[Feedback and outcome]
  F --> N{Novel stable feature?}
  N -->|Yes| Q[Corpus admission]
  Q --> S
  N -->|No| S
  F --> T[Failure triage queue]
  T --> R[Reproduction and minimization]
  R --> A[Finding artifacts]
  C --> P[Metrics and checkpoint store]
```

The worker owns its hot loop. The supervisor starts campaigns, supervises workers, enforces quotas and aggregates reports. The target never owns campaign metadata. Keep target execution and triage out of the controller's process. No central service call is required per test iteration.

### Functional planes
| Plane | Responsibilities | Boundary |
|---|---|---|
| Control | Campaign lifecycle, configuration, authorization, budgets | No target execution |
| Execution | Harness invocation, lifecycle, timeouts, coverage capture | Sandboxed target |
| Search | Corpus, scheduling, mutation, feedback | Worker-owned state |
| Evidence | Reproduction, classification, minimization, artifact management | Separate bounded queue |
| Operations | Logs, metrics, persistence, worker coordination | Asynchronous |

## 4. Feature map and priorities
| Capability | MVP | Production hardening | Advanced |
|---|---|---|---|
| Target adapter | File/stdin, harness ABI | Persistent harness reset | Stateful sequences, custom adapters |
| Execution | Spawn per input | Forkserver, periodic recycling | VM snapshots, emulator |
| Coverage | Edge/guard presence | Hit-count buckets, map stability | Context/value/state feedback |
| Search | Byte mutations, seeded RNG | Dictionaries, adaptive scheduling | Grammar/AST and hybrid backends |
| Corpus | Local content-addressed seeds | Minimization, provenance, checkpoints | Cross-worker synchronization |
| Failure handling | Exit status, signals, timeout | Sanitizer normalization, replay | Differential and semantic oracles |
| Isolation | Dedicated unprivileged process | Namespaces, cgroups, policy profiles | Dedicated VM workers |
| Operations | CLI, JSON statistics | Prometheus, structured events, CI | Distributed coordinator and UI |
| Compatibility | Linux x86-64 Clang | Linux ARM64 and GCC adapters | Binary-only and cross-platform |
| Validation | Unit and fixture tests | Fault injection, fuzz own engine | Comparative benchmark suite |

## 5. Component contracts
| Component | Inputs | Outputs | Invariants |
|---|---|---|---|
| Campaign supervisor | Validated manifest | Worker assignments | Immutable campaign identity |
| Scheduler | Seed metadata and budget | Seed ID, iteration allocation | No starvation; bounded allocations |
| Mutator | Seed bytes, RNG, max length | Candidate bytes, provenance | Size bound; no shared buffer races |
| Executor | Candidate, build, limits | Execution result | Exactly one terminal outcome per run ID |
| Instrumentation | Target execution events | Coverage snapshot | Campaign-local feature identity |
| Feedback evaluator | Snapshot, global feature set | Novelty decision | Compare before committing; stable features |
| Corpus manager | Candidate, features, metadata | Seed record | Content identity and atomic admission |
| Triage | Failure observation | Confirmed or flaky finding | Reproduce before confirmed status |
| Store | Versioned records and blobs | Durable references | No dangling acknowledged references |
| Telemetry | Aggregated counters | Events and metrics | No synchronous logging on hot path |

### Recommended repository structure
```
fuzz-engine/
  crates/
    model/          # IDs, schemas, validated configuration
    core/           # worker loop and orchestration
    scheduler/      # scheduling policies
    mutation/       # bounded mutation operators
    feedback/       # feature normalization and admission
    corpus/         # corpus index, content storage
    executor/       # target execution abstraction
    sandbox/       # Linux isolation policy
    triage/         # reproduction, minimization
    instrument/    # compiler and build adapters
    coordinator/   # optional distributed control
    telemetry/     # metrics and structured events
    cli/           # operator command interface
  runtime/         # C ABI coverage runtime
  fixtures/        # synthetic vulnerable and clean targets
  benchmarks/
  schemas/
  docs/adr/
  tests/integration/
```
Prevent circular dependencies: model is shared; core composes interfaces; backends implement interfaces; CLI invokes core. FFI and unsafe operations belong in reviewed adapter modules.

## 6. Target and build lifecycle
Every campaign references an immutable target build recording digest, compiler version, flags, harness revision, architecture, operating system, instrumentation ABI, coverage map layout, sanitizer configuration and dependency provenance. Refuse incompatible corpus feature metadata; raw seeds may be imported and recalibrated.

Initial adapters:
- File argument: executable consumes one generated file from a private directory.
- Standard input: pipe or controlled input file; close the input stream.
- Harness: a C-compatible entry point receiving bytes and length.
- Later: protocol sequences using a local isolated service, deterministic reset, length-prefixed messages and explicit state boundaries.

Build source with LLVM SanitizerCoverage without linking an existing fuzzing driver when implementing your own driver. Keep ASan and UBSan builds separate from release-like builds where overhead or behavior differences matter. Validate sanitizers actually report failures using synthetic fixtures. Do not assume all exit codes represent defects.

## 7. Coverage instrumentation
Coverage distinguishes executions, not correctness. Begin with stable compiler guard IDs and a bounded per-execution coverage region. A target build publishes map size and ABI revision. The worker clears the region before dispatch and consumes it only after target completion and child cleanup. Use atomic counters or thread-local merge for concurrent instrumentation; avoid wrapping counters silently. Dynamic libraries require registry negotiation or explicit rejection.

| Feedback | Advantage | Tradeoff |
|---|---|---|
| Basic block | Simpler mapping | Cannot distinguish some transitions |
| Edge | Useful control-flow distinction | More features and overhead |
| Bucketed hits | Captures loop behavior | More noise |
| Context-sensitive | Distinguishes calling context | Larger feature space |
| Value/state features | Additional search signal | Cost and potentially inflated corpus |

Store observed features separately from coverage reporting against source line/branch denominators. Colliding bitmap slots are approximations, not exact source coverage. Prefer dense stable IDs for initial source mode; monitor map saturation and reject out-of-bounds indices. Mask persistently unstable features from novelty decisions without suppressing failure reports.

## 8. Execution backends
| Backend | Isolation and speed | Appropriate use |
|---|---|---|
| Spawn/exec | Fresh process; highest startup overhead | Initial reference and replay |
| Forkserver | Reuses initialized parent; child isolation | Stable native targets |
| Persistent harness | Reuses target process | Audited reset-safe libraries |
| VM snapshot | Stronger boundary; extra setup and memory | High-risk or OS targets |
| Emulator | Instrumentation without source | Later offline binary testing |

Protocol: handshake -> ready -> dispatch(run ID, input length) -> completion(run ID, outcome) -> coverage snapshot -> reset. Version messages and bound every length. On wrong ID, malformed response, unexpected child exit or timeout, invalidate worker session and restart; never treat invalid samples as successful coverage.

Persistent mode must pass A-B-A and repeated-seed equivalence tests against fresh execution. Recycle after configurable iterations, memory growth, failure or health degradation. Do not fork an unsafe multithreaded parent. Flush coverage only after all relevant target threads finish; otherwise use fresh execution.

### Outcome model
Normal, rejected input, target signal, sanitizer failure, assertion/invariant failure, timeout, memory limit, infrastructure error, cancelled. Distinguish watchdog kill and sandbox denial from application failures. Collect bounded stdout/stderr, elapsed time and available resource usage; mark truncated logs.

## 9. Search and corpus lifecycle
```mermaid
stateDiagram-v2
  [*] --> Imported
  Imported --> Calibrated
  Calibrated --> Active: Stable useful seed
  Calibrated --> Quarantined: Unstable or invalid
  Active --> Archived: Redundant
  Archived --> Active: Recalibration
  Quarantined --> Calibrated: Retest
```

A candidate records parent seed ID, mutation family, RNG stream/iteration, build ID and content digest. Empty inputs are valid if accepted by the harness. Corpus import rejects oversized entries, symlinks and traversal, but does not reject merely malformed test contents. Admission retains stable new features or independently useful failure evidence; failure evidence is never discarded because coverage is redundant.

Scheduling should balance execution cost, feature rarity, input size, age and fairness. Start with round-robin plus bounded energy; compare alternatives through experiments. Limit each seed's consecutive budget and preserve a small exploration quota. Avoid using raw throughput alone to reward seed selection.

Mutation families: bounded byte replacement, insertion, deletion, arithmetic on fixed-width values, bit flips, duplication, crossover, dictionary insertion and optional structured transformations. Each operation supports zero-length inputs, overflow-safe arithmetic, reproducible random selection and a configured maximum size. Structure-aware plugins must validate output length and should operate on local test grammars. The default mutator never depends on network access.

Corpus minimization uses a deterministic greedy feature-cover selection, then validates equivalence before replacing the active index. Input minimization separately reduces bytes while preserving required observed behavior. Preserve original artifacts and never delete the only representative of a stable feature.

## 10. Failure triage
```mermaid
flowchart TD
  A[Observed abnormal result] --> B[Save immutable original]
  B --> C[Fresh isolated replay]
  C --> D{Reproduces?}
  D -->|No| E[Flaky finding]
  D -->|Yes| F[Classify and symbolize]
  F --> G[Deduplicate]
  G --> H[Bounded minimization]
  H --> I[Verify original and minimized]
  I --> J[Regression artifact]
```

A signature combines oracle kind, normalized diagnostic category and selected symbolized application frames; strip ASLR addresses and unrelated runtime frames. Keep build ID in identity and track cross-build relationships separately. Identical signatures are candidate clusters, not proof of identical root causes. Keep representative and occurrence count; allow human split/merge. Failed symbolization preserves raw evidence.

Replay with identical build, sanitizer options, input transport and resource limits. A configurable default of three fresh reproductions is a proposed policy, not a statistical guarantee. Record observed outcomes, flaky ratio and environmental differences. Timeout minimization uses a tolerant threshold and repeated confirmation; memory-limit and watchdog failures are distinct from confirmed defects. Triage never generates exploit payloads.

Finding artifacts: original bytes, minimized bytes if verified, manifest, bounded diagnostic logs, stack signature, reproduction command, timestamps, build digest, engine revision, status, and regression fixture reference. Redact secrets and restrict access before export.

## 11. Data model and persistence
Single-machine mode needs no external database. Use content-addressed files plus a small transactional metadata store (SQLite is a reasonable production option). A volatile mode can be offered explicitly, but cannot claim resumability. Distributed mode can use PostgreSQL and immutable object storage if required.

| Entity | Key | Important fields |
|---|---|---|
| Build | build digest | ABI, target, flags, platform |
| Campaign | UUID | build digest, manifest digest, status, budget |
| Seed | content digest + build namespace | size, features, parent, stability |
| Run sample | run ID | worker, outcome, timings, seed ID |
| Finding | finding ID | signature, original and minimized blob, confidence |
| Worker | worker ID | lease, heartbeat, capabilities, generation |
| Checkpoint | campaign ID + sequence | RNG state, counters, corpus revision |

Do not store every candidate by default. Retain admitted seeds, findings, checkpoints and sampled execution summaries only. Write blobs to temporary paths, fsync where durability is promised, atomically rename, then transactionally commit metadata. Startup performs consistency checks and quarantines orphan data. GC only unreferenced artifacts after grace period, with backup policy and explicit retention quotas. Schema migrations have version checks, backup and rollback plan.

## 12. Threat model and isolation
Treat target, inputs, sanitizer diagnostics, imported seeds and plugins as untrusted. The worker should not possess deployment credentials. Assume target may read files, spawn descendants, consume resources or emit malformed messages.

| Threat | Control |
|---|---|
| Target filesystem access | Read-only target image, private writable scratch, no host secrets |
| Network access | No egress or ingress by default; isolated loopback for local protocol tests |
| CPU/memory exhaustion | cgroups, watchdog, quotas, bounded input |
| Fork bomb | PID limits and process-group/cgroup cleanup |
| Log/disk exhaustion | Bounded capture, quotas, retention and backpressure |
| IPC corruption | Length and ID validation, separate target writable region |
| Path escape | No symlink following, generated names, validated paths |
| Unauthorized campaign | Explicit target allowlist, operator roles, audit records |
| Worker compromise | Short-lived scoped credentials, mTLS, restricted artifact access |
| Kernel attack surface | VM isolation for high-risk targets; containers not equivalent to VMs |

Use non-root execution, dropped capabilities, no-new-privileges, namespace isolation and compatible syscall policy. Validate sandbox capabilities at launch and fail closed when mandated. Never mount Docker socket, host credentials or broad home directory. Provide sanitizer-specific memory budgeting, since virtual address reservation differs from resident memory use. Cleanup must cover grandchildren and abandoned scratch directories. Document residual risk: kernel vulnerabilities, side channels, malicious builds and toolchain compromise.

## 13. Concurrency and distributed architecture
```mermaid
flowchart TD
  API[Campaign API] --> CO[Coordinator]
  CO --> DB[Metadata and leases]
  CO --> W1[Worker A]
  CO --> W2[Worker B]
  CO --> W3[Worker C]
  W1 --> B[Artifact store]
  W2 --> B
  W3 --> B
  CO --> B
```

Workers use independent PRNG streams derived from campaign seed and worker identity. One target process at a time per executor instance initially; scale across cores with independent worker loops. Batch admission announcements and synchronize only useful candidates. Recalibrate received seeds locally; never merge feature sets across incompatible build IDs. Keep local working corpus resilient to brief coordinator outage.

Assign jobs via renewable leases with generation fencing. Delivery is at least once; use idempotent campaign/run/artifact keys and conditional commits. Reject stale worker writes. Heartbeat expiry triggers reassignment subject to retry limits; progress metrics may be approximate. Bounded queues separate hot loop from triage and uploads. Under pressure throttle new work, preserve findings and report degraded state. No unlimited buffering.

Coordinator API (proposed): create campaign, start/pause/stop, list workers, acquire/renew/release lease, publish seed metadata, submit finding, fetch checkpoint, list metrics. Authenticate every request, enforce campaign scope, version request schema, use pagination and retry backoff. Artifacts require checksum and size verification.

## 14. Operator interface
Example proposed commands (not implemented):
- fuzz build --manifest target.toml
- fuzz run --manifest campaign.toml
- fuzz status --campaign ID --json
- fuzz replay --finding ID
- fuzz minimize --finding ID
- fuzz corpus import --campaign ID --directory PATH
- fuzz corpus verify --campaign ID
- fuzz export --finding ID
- fuzz resume --campaign ID
- fuzz doctor

Manifest fields: target path/digest, adapter, seed directory, engine revision, instrumentation ABI, random seed, input size limit, per-run timeout, memory/CPU/PID budget, worker count, total duration, storage quota, isolation profile, sanitizer profile, checkpoint interval, triage policy. Validate combinations before execution. Configuration precedence: explicit CLI overrides manifest; environment only for documented defaults; output effective redacted config.

Campaign states: created, validating, ready, running, pausing, paused, stopping, completed, failed, cancelled. Pause drains in-flight tests and checkpoints; cancellation terminates target process trees. Exit codes distinguish normal completion, confirmed findings, invalid configuration and infrastructure failure; document CI behavior.

## 15. Reliability and observability
| Metric | Meaning |
|---|---|
| executions_total / executions_per_second | Work volume and throughput |
| stable_features_total | Stable discovery signal |
| corpus_entries / corpus_bytes | Search state cost |
| last_novelty_age_seconds | Stagnation indicator |
| execution_latency_histogram | Target and adapter performance |
| outcomes_total by class | Errors, timeouts, findings |
| replay_confirmations / flaky_findings | Finding quality |
| coverage_map_saturation | Potential map capacity issue |
| triage_queue_depth / artifact_backlog | Backpressure |
| worker_restarts / heartbeat_age | Health |
| checkpoint_age / storage_bytes | Recoverability |

Use monotonic clocks for timeouts, wall clocks for audit timestamps. Avoid high-cardinality labels (seed IDs in logs rather than metrics). Sample ordinary runs and preserve significant errors. Emit explicit progress and known degradation signals. Configure dashboards and alerts on worker absence, unexpected failure rate, no checkpoint, quota near limit and triage backlog. Proposed SLOs must be benchmarked; no fake availability numbers.

## 16. Performance engineering
Measure before optimizing: target initialization, input copying, system calls, coverage scan, mutation time, scheduler cost, queue contention, sanitizer overhead, checkpoint time. Prefer reusable bounded buffers, dense feature representations, batched metadata updates and asynchronous telemetry. Avoid shared locks in per-run paths. Optimize only against verified reference semantics.

Performance budget example: for an illustrative 1 ms complete iteration, a single worker has a theoretical ceiling of 1,000 executions/s; actual rate depends on target, isolation and instrumentation. Benchmark slow, fast, structured and asynchronous targets separately. Do not compare different sanitizer or coverage configurations as though identical.

Your Dell i7-13650HX / 16 GB RAM is sufficient for local development. Begin with 2–4 workers and adjust from measured RSS and CPU thermal behavior; the Arch machine is a good Linux host. GPU acceleration is not needed for ordinary native fuzzing. Mac mini ARM64 is better reserved for later portability tests, not treated as a drop-in Linux worker.

## 17. Test and verification matrix
| Layer | Required validation |
|---|---|
| Mutation | Property tests: length bounds, no panic, deterministic seeded output |
| Coverage | Known branch fixture, reset correctness, invalid index, threaded updates |
| Scheduler | Fairness, bounded energy, empty corpus handling |
| Corpus | Duplicate admission, redundant coverage, corrupt blobs, concurrent updates |
| Executor | Normal, crash, timeout, abnormal exit, descendants, stdout flood |
| Persistent | A-B-A equivalence, memory leaks, reset and periodic recycle |
| Triage | Reproducible, flaky, duplicate, divergent minimized result |
| Sandbox | Attempted host access, network denial, PID exhaustion, cleanup |
| Store | Kill during commit, power-loss model, quota/disk full, restore |
| Distributed | Duplicate events, expired leases, stale generation, partition |
| Compatibility | ABI mismatch, changed build, dynamic library, unsupported arch |
| CI | Regression fixtures, deterministic smoke test, sanitizer test build |

Use synthetic fixtures with intentional controlled failures and clean counterparts. Test the fuzzing engine itself (manifest parsers, IPC decoders, corpus import, file names, serialization). Run Rust clippy, formatting, dependency audit, property tests and appropriate sanitizers for C runtime. Use reviewed unsafe blocks and document invariant at each boundary.

Benchmark with time-matched repeated trials and the same hardware, build, seeds, sanitizer, timeout and worker count. Use median and spread across independent runs, coverage-over-time, area under coverage curve and verified findings. Separate warm-up and resource overhead. Compare against a random mutator and established reference fuzzers without claiming superiority from a single campaign.

## 18. Failure-mode inventory
| Failure | Required recovery |
|---|---|
| Setup handshake timeout | Stop worker; report build/ABI error |
| Crash before coverage flush | Save failure; coverage marked incomplete |
| Target hang | Kill process tree; classify timeout |
| OOM | Record limit event; restart target |
| Coverage map overflow | Reject sample; require rebuilt compatible map |
| Nondeterministic coverage | Calibrate and quarantine unstable features |
| Persistent state leakage | Fall back to fresh mode |
| Corpus missing or empty | Seed with empty candidate if valid, otherwise require seed |
| Storage full | Stop admission safely; preserve existing findings |
| Corrupt checkpoint | Recover prior valid checkpoint or fail explicitly |
| Lost worker | Reclaim lease; resume from committed state |
| Coordinator partition | Bounded offline work; reconcile idempotently |
| Flaky finding | Retain evidence without confirmed status |
| Triage saturation | Throttle campaign rather than silently dropping evidence |
| Target build changes | New campaign namespace; recalibrate imported bytes |
| Clock jump | Use monotonic deadlines |
| Malicious plugin | Reject unsigned/untrusted code or isolate plugin |
| Cancellation | Terminate descendants, flush bounded checkpoint |

## 19. Implementation roadmap and release gates
### M0 — contracts and reference target (1–2 weeks estimated)
Define manifest/schema, target ABI, error types, fixture suite, threat model, architecture decisions. Gate: deterministic fixture and configuration validation.
### M1 — reference engine (2–4 weeks)
Spawn executor, guard coverage, simple mutation, round-robin scheduler, corpus admission, CLI, replay. Gate: known test branches discovered, controlled crash reproduced, no supervisor crash.
### M2 — correctness and isolation (2–4 weeks)
Resource limits, sandbox checks, stable-feature calibration, dedup, minimization, checkpoints, structured metrics. Gate: full matrix for resource limits, crash recovery and artifact consistency.
### M3 — performance (3–6 weeks)
Forkserver, persistent adapter, profiling, fair scheduling, dictionaries, corpus compaction. Gate: equivalent outcomes and measurable improvement under controlled benchmark.
### M4 — production operations (3–6 weeks)
Multiworker coordination, leases, CI, telemetry dashboards, retention, documentation, security review. Gate: partition/recovery exercises and stable long runs.
### M5 — research extensions (ongoing)
Structured inputs, additional feedback, alternative backends, binary-only offline experimentation, ARM64. Each new mode requires separate compatibility and isolation validation.

These estimates are planning assumptions for a solo developer, not deadlines. Avoid beginning with a distributed architecture before single-worker correctness is proven.

## 20. Architecture decision records
| ADR | Decision | Rationale |
|---|---|---|
| 001 | Rust supervisor + C runtime | Strong ownership model, native toolchain interface |
| 002 | Linux first | Mature process APIs and instrumentation ecosystem |
| 003 | Reference spawn before optimization | Establish correctness oracle |
| 004 | Content-addressed immutable input blobs | Deduplication and reproducibility |
| 005 | Stable build-scoped coverage identity | Prevent incompatible merges |
| 006 | Local-first, optional coordinator | Reduce hot-path dependency and operational complexity |
| 007 | Default-deny target permissions | Separate trust domains |
| 008 | Replay before confirmed finding | Reduce false positives |
| 009 | Versioned adapters | Extend independently |
| 010 | Benchmarks before acceleration | Avoid unsupported performance claims |

## 21. Engineering workflow
Keep specifications close to code. For each milestone, write invariants, acceptance tests, implementation plan and evidence before marking complete. Use small PRs; CI rejects failing tests. Keep ADRs for changed decisions. Require a threat-model update for every new execution mode and review unsafe/FFI code independently. Maintain a release checklist: dependency audit, reproducible build, regression suite, migration test, rollback notes, documented limitations, and benchmark evidence. An AI coding agent should work on one issue at a time and never silently widen sandbox privileges.

## 22. Reference material
- LLVM libFuzzer: https://llvm.org/docs/LibFuzzer.html — corpus, sanitizer integration, dictionaries and feedback concepts.
- AFL++ feature overview: https://github.com/AFLplusplus/AFLplusplus/blob/stable/docs/features.md — comparative execution and instrumentation capabilities.
- AFL++ persistent mode: https://github.com/AFLplusplus/AFLplusplus/blob/stable/instrumentation/README.persistent_mode.md — reset and process lifecycle considerations.
- AFL++ best practices: https://github.com/AFLplusplus/AFLplusplus/blob/stable/docs/best_practices.md — instrumentation compatibility caveats.

## 23. Final recommendation
Build a small reference worker with an instrumented synthetic target first. Prove coverage admission and replay, then establish isolation and durable evidence. Optimize through measurement. A reliable single-machine fuzzing engine with transparent benchmark evidence is a stronger engineering project than a sprawling unverified platform.
