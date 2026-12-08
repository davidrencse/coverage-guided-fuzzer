# Coverage-guided fuzzing engine

A Rust supervisor and C-compatible LLVM SanitizerCoverage runtime for local native software testing. The implementation follows the reference-engine stage of [the architecture plan](Coverage_Guided_Fuzzing_Engine_Architecture.md), with selected correctness and isolation work from M2. This is an initial implementation, not a production-hardened release. See [release gates](docs/release-gates.md) for the exact verification status.

The engine supports Clang-instrumented Linux x86-64 executables, stdin and file adapters, and fresh-process `LLVMFuzzerTestOneInput` harnesses. It includes deterministic byte mutations and dictionaries, fair scheduling, repeated coverage calibration, content-addressed inputs, durable finding observations, fresh replay, bounded reduction, JSON status, and checkpoint/resume.

## Build and test

Rust 1.89 or later is required. Target builds and execution require Linux x86-64, Clang and a working C toolchain. Windows supports the portable core tests and artifact inspection. Linux execution is deliberately rejected on Windows.

```sh
cargo test --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked --release
```

Linux `cargo test` compiles and runs actual C fixtures. Tests requiring delegated cgroups, namespace isolation and ASan are explicitly ignored in the default suite. Run those separately after following [sandbox setup](docs/sandbox.md):

```sh
CGF_TEST_CGROUP_ROOT=/sys/fs/cgroup/fuzz-engine cargo test --test linux_engine -- --ignored
```

Do not interpret a Windows test run or a Linux cross-compilation check as evidence that native execution or sandboxing works.

## Run the reference fixture

For a local smoke test of the included, trusted single-threaded fixture, copy the manifest and explicitly select its process profile:

```sh
cargo run --release -- build --source fixtures/branch_target.c --output build/branch-target
cp examples/campaign.toml examples/local.toml
# In examples/local.toml: set isolation = "process" and remove cgroup_root.
cargo run --release -- run --manifest examples/local.toml
```

Paths in TOML resolve relative to the TOML file. The default example uses namespace isolation and requires a preconfigured delegated cgroup. There is no automatic fallback to the process profile. The process profile without a cgroup is for trusted fixtures; it denies target thread/process creation and process-group changes, but permits host file and network access. Use a dedicated account and the namespace profile for other targets.

`build` creates three immutable files: the executable, `<executable>.runner`, and `<executable>.build.json`. Keep them together. Rebuild to a new path rather than overwriting a campaign's build. Both executable digests are checked before execution. The runtime is compiled separately without instrumentation.

For C++, select `--compiler clang++`. Runtime and harness driver objects are still compiled as C. A C++ harness must export `extern "C" int LLVMFuzzerTestOneInput(const uint8_t *, size_t)`.

For a file consumer, use `adapter = "file"` and exactly one `"@@"` entry in `args`. For a byte harness, build with `--harness` and use `adapter = "harness"`. Use `--sanitizer address` or `--sanitizer undefined` when building, and select the same sanitizer in the campaign. ASan execution requires a delegated cgroup, since its large virtual address reservation is incompatible with a normal address-space limit.

## Campaign operations

```sh
fuzz doctor
fuzz run --manifest examples/local.toml --iterations 1000
fuzz status --campaign campaigns/demo --json
fuzz resume --campaign campaigns/demo --iterations 5000 --duration 300
fuzz corpus verify --campaign campaigns/demo
fuzz corpus import --campaign campaigns/demo --directory extra-seeds
fuzz corpus compact --campaign campaigns/demo [--dry-run]
fuzz corpus gc --campaign campaigns/demo [--dry-run]
fuzz replay --campaign campaigns/demo --finding FINDING_ID
fuzz minimize --campaign campaigns/demo --finding FINDING_ID
fuzz export --campaign campaigns/demo --finding FINDING_ID --output exported-finding
```

Find IDs in `findings/*.json`. Replay uses original bytes unless `--minimized` is specified. A minimized artifact is saved only after both original and reduced inputs reproduce the same signature repeatedly. Timeouts depend on host load, so they use a tolerant oracle. A timeout finding is confirmed when a majority of `replay_runs` time out, and replay exits `10` on the same majority. During reduction, a candidate preserves a timeout when two of three fresh runs time out, so `minimize_runs` buys about a third as many timeout candidates. Each timeout run can take the full `timeout_ms`. All other findings must reproduce on every replay. Ordinary nonzero exit codes are counted separately and are not automatically reported as defects.

`max_iterations` counts **all** target executions, including calibration, replay and reduction. Duration uses a monotonic clock and is cumulative across resumes; an in-flight run may finish after that deadline. The manifest's per-run timeout still applies. Ctrl-C stops dispatch, kills the active target tree and checkpoints. Interrupted replay remains pending. Pending findings are retried before new search on resume. Use `resume` after cancellation; there is no separate pause command in this release.

Resume may extend total execution, duration and storage budgets. After a quota stop, free physical disk space if necessary and use `fuzz resume ... --storage-quota-mb 128`. Target semantics, seed, limits and instrumentation identity must remain compatible. Metadata rewrites require temporary headroom; the input admission reserve helps preserve it but does not guarantee writes when the underlying filesystem is full.

Only one writer opens a campaign at a time, using an OS file lock that is released on process death. Checkpoints are checksummed, written atomically and retain preceding generations. Resume falls back from corrupt checkpoint files; it explicitly fails on corrupt referenced blobs. Findings and blobs commit independently of search checkpoints. Unreferenced blobs may remain after interrupted commits or compaction. Never delete blob files by hand: use `fuzz corpus gc`, which keeps every blob referenced by any retained checkpoint generation, finding (original, minimized and parent) or staged import. It also removes interrupted temporary writes, reports unknown files without deleting them, and refuses to run if a referenced blob is already missing.

`fuzz corpus compact` replaces the corpus with a greedy minimal subset of seeds that still covers every stable feature, preferring smaller inputs, and commits it as a new checkpoint. Feedback, statistics and findings are unchanged. The two older checkpoint generations still reference the dropped seeds, so `gc` frees them only after two more checkpoints, for example after a resume. Both commands take the campaign's writer lock and refuse to run alongside an active campaign.

Exit codes: `0` completed without confirmed findings (or an inspection succeeded), `10` confirmed findings/replay, `20` invalid manifest, `30` infrastructure failure, `130` cancellation. Clap usage errors use `2`. A replay mismatch returns `0` and reports its match count in JSON; it does not mark the stored finding confirmed. Pending/flaky findings remain visible and are not counted as confirmed.

## Scope and limitations

One worker, spawn per execution, local storage, one instrumented translation unit per build. Instrumented dynamic libraries are rejected by the runtime. The example build adapter does not snapshot shared libraries or resolve arbitrary build systems; run campaigns in a pinned worker image for reproducibility. Coverage features are guard-presence IDs for a particular build, not a source-line coverage percentage.

Forkserver/persistent backends, multiworker/distributed coordination, leases, Prometheus serving, automatic retention policy, stateful and binary-only adapters, ARM64, comparative performance claims and production release gates remain future work. No execution-rate or detection-completeness claims are made.

Relevant primary interfaces: [LLVM SanitizerCoverage](https://clang.llvm.org/docs/SanitizerCoverage.html), [bubblewrap](https://github.com/containers/bubblewrap), and [Linux cgroup v2](https://docs.kernel.org/admin-guide/cgroup-v2.html).
