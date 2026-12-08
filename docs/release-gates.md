# Release gates and verification status

This page records what has been verified, and where, against the gates in section 19 of the [architecture plan](../Coverage_Guided_Fuzzing_Engine_Architecture.md). A gate passes only when it has been verified on its target platform. Compiling a check does not count as verifying it.

Status as of 2026-12-08. The latest pipeline passed three consecutive full runs on the same commit.

## CI evidence

| Job | What it established |
|---|---|
| `portable-and-native (windows-latest)` | fmt, clippy `-D warnings`, the portable test suite, the release build. Execution is correctly refused on Windows. |
| `portable-and-native (ubuntu-latest)` | Native tests against real instrumented fixtures: coverage reset; crash, hang, exit and log-flood classification; file and harness adapters; build tamper rejection. |
| `portable-and-native (ubuntu-latest)`, end-to-end smoke test | The README quick start: `build` and `run` (2000 executions, 16 confirmed / 0 flaky / 0 pending findings, exit 10); `status`; `replay` of every confirmed finding, original and minimized (exit 10); `export`; `compact`; `resume`; `gc`; `corpus verify`; refusal to overwrite an existing campaign. |
| `delegated-isolation` | Run as an unprivileged user inside a delegated cgroup v2 subtree on Ubuntu 24.04: namespace host-file read denial, socket denial (SIGSYS classified as `SandboxDenied`), cgroup OOM classified as `MemoryLimit`, fork bomb bounded by `pids.max`, ASan classification with a repeatable signature, reaping of an abandoned populated cgroup while a live one is preserved, and no leaked cgroups afterwards. |
| `formal-verification` | TLC: `CampaignStore` (94,035 distinct states), `CgroupReaper` (2,428), `FindingLifecycle` timeout and crash variants (544 each), all with no violation. Both negative models produced the required counterexamples. Lean 4: all five proof modules build, with no `sorry`, `admit` or axioms. |

## Roadmap gates

| Gate | Status |
|---|---|
| **M0**: contracts, fixtures, configuration validation | passed |
| **M1**: known branches discovered, controlled crash reproduced, no supervisor crash | passed (native tests and smoke test) |
| **M2**: resource limits, sandbox checks, calibration, dedup, minimization, checkpoints | passed for the single-worker reference engine (delegated-isolation job, portable suite, TLA+ models) |
| **M3**: forkserver, persistent mode, benchmarks, corpus compaction | compaction done; everything else not started |
| **M4**: multi-worker, telemetry, retention, security review | not started |

## Defects found by native verification and fixed

- With a delegated cgroup, `RLIMIT_AS` made allocations fail before the cgroup OOM killer ran, so memory exhaustion was reported as an ordinary exit instead of `MemoryLimit`. Fixed in `88037a0`.
- The build-tamper test wrote to a read-only build output. Builds are immutable by design, so the test now makes the file writable first, as a tamperer would have to. Fixed in `88037a0`.
- The log collector slept while the pipe was empty, stalling heavy writers until the deadline and producing false, non-reproducible timeout findings. It now waits with `poll()`, and a native test requires 20 consecutive floods to finish `Normal` under 100 ms.
- A target that terminated between the supervisor's exit check and its deadline check was reported as `Timeout`. Real termination now takes precedence.
- A deadline that expired during exec or dynamic loading (before the coverage handshake) was reported as `Infrastructure`, which aborts the campaign, so one slow process start under load could end a long run. It is now a `Timeout` with invalid coverage, judged by the tolerant replay oracle. A native test requires 20 runs with a 1 ms deadline to never yield `Infrastructure`.
- Native tests competed with concurrent clang builds for CPU and missed wall-clock deadlines. They now run one at a time, with realistic deadlines where timing is not what they test.

## Open gaps before a 1.0 or production designation

1. **Finding grouping.** Finding IDs are per input, so one bug can produce many confirmed records. The smoke test produced 16 records for the fixture's 2 bugs. Records can be grouped by their `signature` field, but `status` and the CLI do not do this yet.
2. **Independent security review** of the namespace profile and the syscall policy.
3. **UBSan and C++ native fixtures.** Both are built by the same code path as the tested ones, but neither has been executed in CI.
4. **Throughput.** Spawn-per-execution only; there are no benchmarks and no performance claims.
5. **Long-run soak testing.** CI runs are minutes long. Multi-day campaigns, disk-full behavior on real filesystems, and kernels other than Ubuntu 24.04 are untested.
6. M3 to M5 scope: forkserver and persistent backends, multiple workers, telemetry, a retention policy, ARM64.
