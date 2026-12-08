# fuzz: a verified coverage-guided fuzzing engine

[![CI](https://github.com/davidrencse/coverage-guided-fuzzer/actions/workflows/ci.yml/badge.svg)](https://github.com/davidrencse/coverage-guided-fuzzer/actions/workflows/ci.yml)
![Rust 1.89+](https://img.shields.io/badge/rust-1.89%2B-orange)
![Platform: Linux x86-64](https://img.shields.io/badge/execution-Linux%20x86--64-blue)
![License: MIT](https://img.shields.io/badge/license-MIT-green)

`fuzz` finds crashes, sanitizer errors and hangs in native C and C++ programs. It compiles a target with LLVM SanitizerCoverage, runs every input in a fresh, sandboxed process, and keeps the inputs that reach new code. Findings are confirmed by replay, minimized, and stored so they can be reproduced exactly.

It is built to be **trustworthy**:

- crashes are never misclassified, even through the sandbox;
- results can't be corrupted by crashes or disk damage without the engine noticing;
- the sandbox fails closed rather than silently weakening.

The storage, triage and cleanup protocols are model-checked in **TLA+**, and the core algorithms are proven in **Lean 4**.

> **Status: pre-1.0 reference engine.** Single worker, spawn-per-execution backend. It is verified on Linux CI, but it has not had an independent security review and has no performance claims yet. See [release gates](docs/release-gates.md) for exactly what has and has not been verified.

## Highlights

- **Fresh process per input**, with stdin, file (`@@`) and `LLVMFuzzerTestOneInput` harness adapters, for C and C++, optionally with ASan or UBSan.
- **Fail-closed isolation.** bubblewrap namespaces, a seccomp policy and a delegated cgroup v2 leaf per execution bound memory, processes and CPU. Abandoned cgroups are reaped safely at startup.
- **Exact outcomes.** A trusted launcher reports the raw wait status over a private channel, so SIGABRT is never mistaken for `exit(134)` and seccomp denials are never mistaken for crashes.
- **Calibrated feedback.** Coverage features must repeat across runs before they count, and flaky features are quarantined.
- **Durable campaigns.** Content-addressed inputs, checksummed checkpoints with three-generation fallback, an exclusive writer lock, quotas, and resume after crash or Ctrl-C.
- **Trustworthy triage.** Normalized signatures, replay confirmation (strict for crashes, majority for timeouts), bounded minimization that publishes only a reconfirmed result, and export bundles.
- **Corpus maintenance.** Coverage-preserving compaction and reference-safe garbage collection.

## Quick start

Requires Linux x86-64, Clang and Rust 1.89+.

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
fuzz replay --campaign campaigns/demo --finding <id from campaigns/demo/findings/>
```

Exit code `10` means confirmed findings. The full command reference, manifest keys, exit codes and recovery procedures are in the [operations guide](docs/operations.md). Isolation setup is in [sandbox](docs/sandbox.md).

## How it works

```mermaid
flowchart LR
  seeds[(Seeds)] --> sched[Scheduler] --> mut[Mutator] --> exec
  subgraph exec[Fresh sandboxed process]
    launcher[Trusted launcher] --> target[Instrumented target]
  end
  exec -->|status + coverage| feedback{New stable<br/>coverage?}
  feedback -->|yes, after calibration| corpus[(Corpus)]
  corpus --> sched
  exec -->|crash / sanitizer / hang| triage[Confirm, minimize, sign]
  triage --> findings[(Findings)]
  corpus & findings --> store[(Durable store:<br/>blobs + checkpoints)]
```

The [system architecture](docs/architecture.md) covers components, the execution sequence, the ABIs, the isolation profiles, the finding lifecycle, the store layout and failure handling.

## Verification

| Layer | What runs | Where |
|---|---|---|
| Portable tests | protocol decoders, store, worker state machine, triage, maintenance (fake backends) | Linux and Windows CI |
| Native tests | real instrumented fixtures: crash, hang, log flood, adapters, build tamper detection | Linux CI |
| End-to-end | the quick start above, then replay, export, compact, resume, gc and verify | Linux CI |
| Isolation tests | namespace host-read and socket denial, cgroup OOM, fork-bomb limit, ASan, abandoned-cgroup reaping, run as an unprivileged user in a delegated cgroup | Linux CI (`delegated-isolation`) |
| TLA+ / TLC | `CampaignStore`, `FindingLifecycle`, `CgroupReaper`, plus **negative models** that must produce a counterexample | CI (`formal-verification`) |
| Lean 4 | wait-status decoder, repeated oracle (early stopping is exact), minimizer (preserves reproduction, only deletes), compaction (preserves coverage), leaf ownership. No `sorry`, no axioms | CI (`formal-verification`) |

The models mirror the Rust code by hand rather than being extracted from it. The [verification guide](verification/README.md) explains exactly what each result does and does not establish.

```sh
cargo test --locked                                    # portable + native suite
bash verification/run-tlc.sh path/to/tla2tools.jar     # TLA+ models
(cd verification/lean && lake build)                   # Lean proofs
```

## Documentation

| Document | Contents |
|---|---|
| [Architecture](docs/architecture.md) | system design: components, data flow, ABIs, store, failure handling |
| [Feature map](docs/feature-map.md) | every capability with its code, tests and formal evidence |
| [Operations guide](docs/operations.md) | requirements, cgroup setup, manifest reference, commands, exit codes, recovery |
| [Sandbox](docs/sandbox.md) | isolation profiles, syscall policy, residual risks |
| [Verification](verification/README.md) | TLA+ models, Lean theorems, model-to-code correspondence |
| [Release gates](docs/release-gates.md) | verification status against the roadmap |
| [ADRs](docs/adr/) | design decisions |
| [Architecture plan](Coverage_Guided_Fuzzing_Engine_Architecture.md) | the long-range design and roadmap (M0–M5) |
| [Security](SECURITY.md) · [Contributing](CONTRIBUTING.md) · [Changelog](CHANGELOG.md) | |

## Limitations

- One worker, with a spawn-per-execution backend (no forkserver or persistent mode yet), so throughput is modest.
- One instrumented translation unit per build. Instrumented shared libraries are rejected. Build-system integration is out of scope.
- Coverage features are guard IDs for one build, not a source-line coverage percentage.
- Findings are recorded per crashing input. Group them by their `signature` field; the CLI does not do this for you yet.
- The `process` profile is for trusted fixtures only. Only `namespace` with a delegated cgroup isolates untrusted targets.
- Not yet built: multiple workers, metrics serving, a retention policy, ARM64, binary-only targets. See the [feature map](docs/feature-map.md#planned-not-implemented).

## License

[MIT](LICENSE)
