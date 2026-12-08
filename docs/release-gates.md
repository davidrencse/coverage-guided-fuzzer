# Release gates and verification status

This file records what has been verified, and where, against the gates in section 19 of the [architecture plan](../Coverage_Guided_Fuzzing_Engine_Architecture.md). A gate passes only when it has been verified on its target platform. Compilation alone is not verification.

Status as of 2026-12-08.

## Verified on Windows (portable suite)

| Check | Result |
|---|---|
| `cargo fmt --check` | pass |
| `cargo clippy --locked --all-targets -- -D warnings` (Windows host) | pass |
| `cargo clippy --locked --target x86_64-unknown-linux-gnu --all-targets -- -D warnings` | pass (type check only, nothing executed) |
| `cargo test --locked` | 30 passed, 0 failed |
| `cargo build --locked --release` | pass |
| `runtime/runner.c`, `coverage.c`, `harness.c` with `-std=c11 -Wall -Wextra -Werror` for `x86_64-linux-gnu` (zig cc) | compile clean (not executed) |
| `.github/workflows/ci.yml` | parses as YAML (not run) |

The portable suite covers:

- **Configuration:** manifest and limit validation.
- **Search:** mutation bounds and replayability, scheduler fairness, stable-feature calibration.
- **Execution protocol:** the coverage-file ABI and the private terminal-status channel (`exit(134)` vs `SIGABRT`).
- **Storage:** blob deduplication and quota, checkpoint fallback, the single-writer lock, corpus import, quota extension on resume.
- **Triage:** crash signature stability, bounded minimization, the repeated timeout oracle, and flaky-timeout confirmation and minimization.
- **Corpus maintenance:** compaction coverage preservation and resume, garbage collection across checkpoint generations, refusal to collect when a referenced blob is missing.
- **Cgroup leaves:** ownership and PID-reuse logic for execution leaves.
- **Worker state machine,** run against a fake backend: cancellation, pending replay, infrastructure failure, staged imports.

## Not yet verified: native Linux

None of the following has run. WSL wasn't available in the development environment.

| Gate | Test | Requirement |
|---|---|---|
| M1: coverage reset, crash, hang, exit, and log-flood classification | `linux_engine::fresh_execution_resets_coverage_and_classifies_crash_hang_exit_and_log_flood` | Linux x86-64, Clang |
| M1: file and harness adapters | `linux_engine::file_and_harness_adapters_consume_bytes_and_preserve_failures` | Linux x86-64, Clang |
| M1: build identity check | `linux_engine::changed_build_is_rejected_before_execution` | Linux x86-64, Clang |
| M2: namespace isolation, host-read, socket and tree limits | `linux_engine::namespace_profile_denies_host_reads_network_and_enforces_tree_limits` (ignored) | delegated cgroup |
| M2: abandoned cgroup reaping, live leaves preserved | `linux_engine::startup_reaps_abandoned_execution_cgroups_but_not_live_ones` (ignored) | delegated cgroup |
| M2: ASan classification and repeatable signature | `linux_engine::asan_failure_is_classified_and_its_signature_repeats` (ignored) | delegated cgroup |
| M1: known fixture branches discovered end to end | manual `fuzz run` on `fixtures/branch_target.c` | Linux x86-64, Clang |
| M2: `corpus compact` and `corpus gc` through the CLI on a real campaign | manual | Linux x86-64, Clang |

CI has two jobs. `portable-and-native` runs the non-ignored tests on Ubuntu and Windows. `delegated-isolation` runs the ignored tests on Ubuntu 24.04 as the unprivileged runner user inside a delegated cgroup v2 subtree, then fails if any execution cgroup leaked. That job relaxes Ubuntu's AppArmor restriction on unprivileged user namespaces, which is acceptable on a disposable runner only. Neither job has run yet, because the project hasn't been pushed to a repository.

## Open release gaps

- A first green run of both CI jobs.
- M3 and later: forkserver and persistent backends, performance benchmarks, multiple workers, telemetry, an automatic retention policy, and a security review.
