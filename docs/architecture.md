# System architecture

This document describes the engine as built. The [architecture plan](../Coverage_Guided_Fuzzing_Engine_Architecture.md) is the longer-range design. Where the two differ, this document describes the current code. The feature-by-feature status is in [feature map](feature-map.md).

## 1. Context

```mermaid
flowchart LR
  op([Operator]) -->|fuzz build| build[Build adapter]
  op -->|fuzz run / resume / replay / corpus| sup[Supervisor]
  build -->|clang + SanitizerCoverage| art[(Immutable build:<br/>target, target.runner,<br/>target.build.json)]
  sup -->|reads, verifies digests| art
  sup -->|one fresh process per input| sandbox[[Execution boundary:<br/>bubblewrap + seccomp + cgroup v2]]
  sandbox --> launcher[Trusted launcher] --> target[Instrumented target]
  target -->|coverage presence bytes| covfile[(Per-run coverage file)]
  launcher -->|raw wait status| sup
  sup <-->|atomic writes, writer lock| store[(Campaign store)]
```

The engine is one Rust binary, `fuzz`, plus three small C programs compiled into each build:

| Component | Source | Trust |
|---|---|---|
| Supervisor: CLI, search loop, triage, store, maintenance | `src/` | trusted |
| Coverage runtime (`__sanitizer_cov_trace_pc_guard*`) | `runtime/coverage.c` | runs inside the target, so its output is an observation, not proof |
| Byte-harness driver (`LLVMFuzzerTestOneInput`) | `runtime/harness.c` | runs inside the target |
| Launcher (fork, exec, report the wait status) | `runtime/runner.c` | trusted, but runs inside the sandbox |
| Target program | operator-supplied | untrusted |

## 2. Module map

```mermaid
flowchart TB
  main[main.rs<br/>CLI, exit codes] --> core[core.rs<br/>Worker: search, observe, confirm, checkpoint]
  main --> maint[maintenance.rs<br/>compact, collect_garbage]
  main --> instr[instrument.rs<br/>build adapter]
  core --> sched[scheduler.rs<br/>round-robin]
  core --> mut[mutation.rs<br/>SplitMix64 mutator]
  core --> fb[feedback.rs<br/>calibrated features]
  core --> tri[triage.rs<br/>signature, Oracle, reduce]
  core --> store[store.rs<br/>blobs, records, checkpoints, lock]
  core --> exec[executor.rs<br/>Backend trait, protocol decoders]
  maint --> store
  exec --> linux[executor/linux.rs<br/>SpawnExecutor]
  linux --> cg[executor/cgroup.rs<br/>leaf lifecycle, reaper]
  linux --> sc[executor/seccomp.rs<br/>namespace syscall policy]
  model[model.rs<br/>Manifest, Build, Outcome, Execution] -.-> core & exec & main
```

`core::Backend` is the only boundary between search and execution. Tests drive the worker through deterministic in-memory backends; production uses `SpawnExecutor`. The executor exists only on Linux. On other platforms `SpawnExecutor::new` fails explicitly, so portable builds can never run a target by accident.

## 3. Build pipeline

`fuzz build --source X.c --output build/t [--compiler clang++] [--sanitizer address|undefined] [--harness]`

1. Refuses to overwrite: the output and its metadata must not exist yet.
2. Compiles `runtime/coverage.c` **without** instrumentation, and `runtime/harness.c` when `--harness` is given. Both are compiled as C, even when the target is C++.
3. Compiles the target with `-fsanitize-coverage=trace-pc-guard` (plus the sanitizer) and links it with the runtime.
4. Compiles the launcher `runner.c` separately, as `<output>.runner`.
5. Writes `<output>.build.json`: target digest, launcher digest, runtime digest, source digest, compiler identity, flags, platform, ABI, sanitizer and harness mode.

`Build::identity()` hashes the whole metadata record. That identity scopes coverage features, campaign checkpoints and finding signatures, so features or findings from different builds never mix.

## 4. Execution of one input

```mermaid
sequenceDiagram
  participant W as Worker
  participant E as SpawnExecutor
  participant C as Cgroup leaf
  participant B as bwrap
  participant R as Launcher
  participant T as Target
  W->>E: run(bytes, run_id)
  E->>E: scratch dir: input file, coverage file (header + map), seccomp policy
  E->>C: create cgf-pid-start-nonce, set memory/pids/cpu limits
  E->>B: spawn; pre_exec joins the cgroup, setsid, no_new_privs, rlimits
  B->>R: new namespaces, read-only /usr, private /proc,/dev,/tmp, seccomp
  R->>T: fork, then the child execs the target (stdin = input or /dev/null)
  T->>T: guard init maps the coverage file, handshake word = 1
  T-->>R: exit or signal
  R-->>E: 24-byte status packet on fd 0 (private socket)
  E->>C: read memory.events (OOM), cgroup.kill, wait until drained, rmdir
  E->>E: decode status, decode coverage, collect capped logs
  E-->>W: Execution { outcome, features, coverage_valid, logs }
```

**Fresh process per input.** No state carries over between executions, and the coverage file is re-created for each run.

**Terminal status.** bubblewrap reports a target signal as exit code `128 + signal`. That would make SIGABRT indistinguishable from `exit(134)`, and SIGSYS from `exit(159)`. The launcher therefore sends the raw `waitpid` status in a 24-byte packet (magic `CFWS`, version 1, run ID, status, reserved) over a socketpair inherited as fd 0. The target's fd 0 is replaced before exec, so the target cannot forge the packet. Decoding rules are in `executor::decode_wait_status` and are proven in `verification/lean/FuzzVerify/WaitStatus.lean`.

**Outcome classification.**

| Wait status | Outcome | Counts as finding |
|---|---|---|
| exit 0 | `Normal` | no |
| exit 86–88 (runtime/launcher/harness setup) | `Infrastructure`, which aborts the campaign | no |
| exit in `reject_exit_codes` | `Rejected` | no |
| other exit | `Exit(code)`, counted separately | no |
| SIGSYS (31) | `SandboxDenied`, a policy denial rather than a defect | no |
| other signal | `Signal(n)` | yes |
| sanitizer report on stderr | `Sanitizer(diagnostic)` | yes |
| wall-clock deadline | `Timeout` | yes |
| `memory.events` oom_kill > 0 | `MemoryLimit` | no |
| cancellation | `Cancelled` | no |

**Coverage ABI v1.** The coverage file is a 32-byte little-endian header (magic `CGFZ`, ABI, map size, guard count, run ID, handshake word, reserved) followed by one presence byte per guard. The runtime numbers guards 1..N, rejects a second instrumented DSO and any guard count above the map size, and sets the handshake to 1. The supervisor rejects any mismatch in size, magic, ABI or run ID, a missing handshake, any byte other than 0 or 1, and coverage outside the negotiated guard range. In those cases `coverage_valid = false`, and nothing from that run can enter the corpus.

## 5. Isolation profiles

| | `namespace` (default) | `process` (trusted fixtures) |
|---|---|---|
| Namespaces | user, mount, PID, IPC, net, UTS, cgroup via bubblewrap | none |
| Filesystem | read-only `/usr` and loader dirs, private `/proc` `/dev`, 1 MiB `/tmp`, read-only input | host filesystem |
| Syscall policy | deny sockets, ptrace, process-memory access, mount, namespace changes, BPF/perf, keyring, io_uring, module/kexec (SIGSYS) | without a cgroup: deny fork/vfork/clone/clone3, unshare/setns, setsid/setpgid |
| Resources | delegated cgroup leaf: `memory.max`, `swap.max=0`, `oom.group`, `pids.max`, one CPU; rlimits CPU, FSIZE, NOFILE, CORE | rlimits CPU, FSIZE, NOFILE, CORE, and `RLIMIT_AS` = `memory_mb` when there is no cgroup; optional cgroup as in the namespace profile |

With a cgroup, `RLIMIT_AS` is deliberately not set. Virtual size always exceeds resident size, so an address-space limit would make allocations fail before the cgroup's OOM killer could report `MemoryLimit`, and it conflicts with ASan's address-space reservation.
| Cleanup | `cgroup.kill`, drain, `rmdir`; fail closed | process-group kill (descendants denied) |

The engine never falls back from `namespace` to `process`. A namespace launch requires an unprivileged user and passes a bubblewrap probe first. Details and residual risks: [sandbox](sandbox.md).

**Abandoned leaves.** Leaves are named `cgf-<pid>-<start ticks>-<nonce>`. At launch, `reap_abandoned` kills, drains and removes the leaves whose (PID, start time) no longer identifies a running process. Leaves of live supervisors and foreign directories are untouched. This is model-checked in `verification/tla/CgroupReaper.tla` and proven in `verification/lean/FuzzVerify/Leaf.lean`.

## 6. Search loop

```mermaid
stateDiagram-v2
  [*] --> RecoverFindings: run / resume
  RecoverFindings --> Bootstrap: retry pending findings first
  Bootstrap --> StagedImports: seeds calibrated (cursor persisted)
  StagedImports --> Mutate: imports.json drained
  Mutate --> Mutate: schedule, mutate, execute, consider
  Mutate --> Checkpoint: every checkpoint_interval
  Checkpoint --> Mutate
  Mutate --> [*]: budget, duration or cancellation
```

For each candidate, `Worker::consider`:

1. Executes the candidate once. A finding outcome goes to `observe` (section 7).
2. Discards it if the coverage is invalid or there are no new features.
3. Otherwise re-runs it `calibration_runs` times. Features present in every run are **stable**. Features that vary are marked **unstable** and never count as novelty again.
4. Admits the candidate if its stable features are still novel. The blob is stored before the seed is referenced.

**Scheduling** is round-robin, one mutation per visit, so no seed is starved. **Mutation** uses SplitMix64. The generator state is checkpointed, so the mutation stream can be replayed exactly across resumes. The mutation families are `bit_flip`, `replace`, `insert`, `delete`, `arithmetic` (±1..35 on a 1-, 2-, 4- or 8-byte little-endian word), `duplicate`, `crossover` with the next seed, `dictionary` insertion and `interesting_byte` (0, 1, 127, 128, 255). Every mutation respects `max_input_size`.

**Budgets.** `max_iterations` counts every execution, including calibration, replay and reduction. Duration uses a monotonic clock and accumulates across resumes.

## 7. Findings

```mermaid
stateDiagram-v2
  [*] --> pending: observe(): blob + record durable before replay
  pending --> confirmed: all replays done, matches >= required
  pending --> flaky: mismatches > replays - required
  pending --> pending: cancelled or crashed mid-replay (retried on resume)
  confirmed --> confirmed: minimization adds a verified minimized blob
```

- **Signature:** a SHA-256 of the build identity, the outcome category and the top eight normalized stack frames. Addresses, PIDs and private image paths are removed, so the same defect gets the same signature across runs.
- **Finding ID:** a SHA-256 of build, signature and original input. A repeat observation increments `occurrences`.
- **Confirmation oracle:** crashes and sanitizer findings must match on every one of `replay_runs`. Timeouts need a strict majority (`replay_runs/2 + 1`) because they depend on host load.
- **Reduction** (`triage::reduce`): bounded chunk deletion. Each candidate is judged by a repeated oracle: one run for crashes, two of three for timeouts. If the result is smaller, the original and the reduced input are both reconfirmed before the minimized blob is published.

The Lean proofs cover the oracle's early stopping, the confirmation rule, and the minimizer's preservation, subsequence and budget properties. `FindingLifecycle.tla` model-checks the lifecycle across cancellation and crashes.

## 8. Campaign store

```
campaigns/demo/                      (mode 0700)
├── writer.lock                      OS file lock, released on process death
├── manifest.json                    resolved manifest
├── status.json                      last Report snapshot (for `status`)
├── imports.json                     staged import queue (optional)
├── blobs/<sha256>                   immutable, content-addressed inputs (≤ 16 MiB)
├── findings/<id>.json               finding records
└── checkpoints/<seq:020>.json       {schema_version, checksum, payload}; newest 3 kept
```

- **Atomic writes:** write a temp file in the destination directory, `fsync`, `rename`, then `fsync` the directory.
- **Ordering:** a blob is written before any record references it, and a finding record is written before its replay starts.
- **Restore:** tries generations newest first. It skips a corrupt or wrong-schema generation, and fails rather than resetting state if none is valid.
- **Quotas:** every write is checked against the store quota, and new inputs keep a headroom reserve. Resume can raise the quota but not lower it.
- **Identity:** resume requires the same build identity and the same config identity. Total budgets are excluded from the config identity, so they can be extended.
- **Path safety:** symlinks, special files, unsafe record names and over-limit reads are rejected.

**Maintenance** takes the writer lock, so it never runs alongside a campaign:

- `corpus compact`: greedy set cover over stable features (proven to preserve coverage in `Cover.lean`), committed as a new checkpoint.
- `corpus gc`: the roots are every intact retained generation, finding originals, minimized inputs and parents, and staged imports. It refuses to run if any root is missing. `CampaignStore.tla` model-checks that checkpoint fallback can never meet a deleted blob. Its negative model shows that collecting from the newest generation alone would break this.

## 9. Failure handling

| Failure | Behavior |
|---|---|
| Supervisor SIGKILL | lock released by the OS; durable state intact; next launch reaps abandoned cgroups; `resume` continues from the newest intact checkpoint and retries pending findings |
| Ctrl-C | dispatch stops, the active target tree is killed, checkpoint written, exit 130 |
| Corrupt checkpoint file | fallback to an older generation |
| Corrupt or missing referenced blob | explicit failure (never silently dropped); GC refuses |
| Storage quota reached | admission stops with an error; resume with `--storage-quota-mb` |
| Executor infrastructure failure | campaign fails with status `failed`; no coverage admitted from that run |
| Cgroup will not drain in 2 s | the run fails, and no further run starts |
| Changed target or launcher bytes | rejected before execution (digest check) |

## 10. Decisions

| ADR | Decision |
|---|---|
| [001](adr/001-reference-engine.md) | Single crate, spawn per execution, private status channel, JSON checkpoints instead of SQLite, namespace profile by default |
| [002](adr/002-timeouts-maintenance-and-reaping.md) | Tolerant timeout oracle, offline compaction and all-generation GC, PID + start-time leaf ownership |

## 11. Extension points

- **Backend:** implement `core::Backend` (a forkserver or persistent mode, for example). It must return `coverage_valid = false` rather than partial coverage, and must preserve the outcome classification.
- **Mutator:** families are selected in `Mutator::mutate`. Any new family must stay deterministic for a given RNG state.
- **Adapter:** `model::Adapter` together with the launcher's stdin/file selection.
