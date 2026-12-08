# Operations guide

How to install, configure, run and recover campaigns. For design background see [architecture](architecture.md). For the isolation setup see [sandbox](sandbox.md).

## Requirements

| | Required for |
|---|---|
| Linux x86-64, kernel ≥ 5.14 (`cgroup.kill`), cgroup v2 | executing targets |
| Clang (with `libclang-rt` for ASan/UBSan) and a C toolchain | `fuzz build` |
| bubblewrap, unprivileged user namespaces | `isolation = "namespace"` |
| A delegated cgroup v2 subtree with `cpu memory pids` | namespace profile, ASan, multi-threaded targets |
| Rust 1.89+ | building the engine |

Windows and macOS can build the engine, run the portable tests and inspect campaigns (`status`), but they refuse to execute targets.

`fuzz doctor` reports the platform, Clang and bubblewrap. Tool presence alone does not prove the sandbox works; every launch probes it and fails closed.

## Set up a delegated cgroup

Run the engine as a dedicated unprivileged account inside a service manager unit with delegation, for example a systemd service with `Delegate=cpu memory pids`. Put the engine process in a leaf beside the subtree that `cgroup_root` names. The `delegated-isolation` job in `.github/workflows/ci.yml` shows the same layout created by hand on a disposable machine:

```
/sys/fs/cgroup/<delegated>/            owned by the worker: dir, cgroup.procs, cgroup.subtree_control
├── worker/                            the engine process runs here
└── targets/                           cgroup_root; subtree_control = +cpu +memory +pids
    └── cgf-<pid>-<start>-<nonce>/     one per execution, created and removed by the engine
```

Do not chmod `/sys/fs/cgroup` broadly. Ubuntu 24.04 restricts unprivileged user namespaces through AppArmor. Allow bubblewrap with an AppArmor profile rather than disabling the restriction system-wide on shared hosts.

## Build a target

```sh
fuzz build --source fixtures/branch_target.c --output build/branch-target
fuzz build --source harness.cc --output build/h --compiler clang++ --harness --sanitizer address
```

A build produces `build/t`, `build/t.runner` and `build/t.build.json`. Keep all three together and never overwrite them: rebuild to a new path. A changed target or launcher is rejected before execution.

## Campaign manifest

Paths resolve relative to the manifest file. Unknown keys are rejected.

| Key | Range / values | Meaning |
|---|---|---|
| `schema_version` | `1` | |
| `target`, `build_metadata` | paths | the build outputs |
| `seed_directory`, `output` | paths | seeds (an empty directory means one empty seed); campaign directory |
| `adapter` | `stdin` \| `file` \| `harness` | `file` needs exactly one `"@@"` in `args` |
| `args` | ≤ 128 strings | target arguments |
| `random_seed` | u64 | mutator seed |
| `max_input_size` | 1 B – 16 MiB | |
| `timeout_ms` | 1 – 60000 | wall-clock limit per execution |
| `memory_mb` | 16 – 262144 | cgroup `memory.max`, or `RLIMIT_AS` without a cgroup |
| `max_iterations` | ≥ 1 | all executions, including calibration, replay and reduction |
| `max_duration_secs` | 1 – 31536000 | cumulative across resumes |
| `storage_quota_mb` | 1 – 1048576 | campaign directory size |
| `map_size` | power of two, 64 – 16 Mi | coverage slots; must be ≥ the target's guard count |
| `calibration_runs` | 2 – 16 | runs to establish stable features |
| `replay_runs` | 1 – 16 | confirmation replays |
| `minimize_runs` | 0 – 10000 | reduction budget in executions (0 disables) |
| `checkpoint_interval` | ≥ 1 | mutations between checkpoints |
| `log_limit` | 1 KiB – 1 MiB | stdout and stderr capture per execution |
| `isolation` | `namespace` \| `process` | no automatic fallback |
| `cgroup_root` | under `/sys/fs/cgroup/` | required for `namespace` and ASan |
| `pid_limit` | 4 – 4096 (default 64) | cgroup `pids.max` |
| `sanitizer` | `none` \| `address` \| `undefined` | must match the build |
| `dictionary` | ≤ 1024 strings | |
| `reject_exit_codes` | 1 – 125, not 86–88 | exits treated as "input rejected" |

## Commands

| Command | Effect |
|---|---|
| `fuzz run --manifest M [--iterations N] [--duration S]` | start a new campaign; refuses if one exists |
| `fuzz resume --campaign D [--iterations N] [--duration S] [--storage-quota-mb Q]` | continue; budgets can only be extended |
| `fuzz status --campaign D [--json]` | last committed snapshot |
| `fuzz findings --campaign D [--json]` | finding records grouped into distinct defects by signature, with a representative per group |
| `fuzz replay --campaign D --finding ID [--minimized]` | fresh replays; exit 10 when the confirmation threshold is met |
| `fuzz minimize --campaign D --finding ID` | reduce a confirmed finding; publishes only a reconfirmed result |
| `fuzz export --campaign D --finding ID --output DIR` | inputs, finding, campaign, build and reproduce argv |
| `fuzz corpus verify --campaign D` | verify every referenced blob |
| `fuzz corpus import --campaign D --directory S` | stage seeds; calibrated on the next resume |
| `fuzz corpus compact --campaign D [--dry-run]` | minimal covering corpus, committed as a checkpoint |
| `fuzz corpus gc --campaign D [--dry-run]` | delete unreferenced blobs and interrupted writes |
| `fuzz doctor` | report platform and tools |

Finding IDs are the file names in `findings/`.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | completed without confirmed findings, inspection succeeded, or a replay did not reproduce |
| 10 | confirmed findings exist, or replay reproduced |
| 20 | invalid manifest or configuration |
| 30 | infrastructure failure (sandbox probe, executor, storage, integrity) |
| 130 | cancelled |
| 2 | command-line usage error |

## Recovery

| Situation | Action |
|---|---|
| Ctrl-C or SIGKILL | `fuzz resume`. Pending findings are replayed first, and abandoned cgroups are reaped at launch. |
| `storage quota reached` | free physical disk space if needed, then `fuzz resume --storage-quota-mb <larger>`. Optionally run `corpus compact` and then `corpus gc`. |
| `no valid checkpoint` | every retained generation is damaged. Restore the campaign directory from backup; the engine will not reset state silently. |
| `blob checksum mismatch` / `referenced blob is missing` | storage damage. Restore from backup and run `corpus verify`. Never delete blob files by hand. |
| `campaign/build identity mismatch` | the build or the target semantics changed. Start a new campaign for the new build. |
| `execution cgroup did not drain` | inspect the leaf under `cgroup_root` for stuck processes; the engine refuses to continue until it is clean. |
| `campaign already has an active writer` | another process holds the lock. Wait for it; the lock is released automatically if that process dies. |

## Disk maintenance

`compact` rewrites the corpus. The two older checkpoint generations keep the dropped seeds alive, so `gc` frees them only after two more checkpoints, for example after the next `resume`. A typical sequence:

```sh
fuzz corpus compact --campaign D
fuzz resume --campaign D --iterations <more>
fuzz corpus gc --campaign D --dry-run
fuzz corpus gc --campaign D
```

## Reproducibility

Run campaigns in a pinned worker image: compiler, libc and shared libraries are not snapshotted. Results are reproducible for the same build identity, manifest, seed corpus and RNG state, up to target nondeterminism. Calibration and replay guard against that nondeterminism.
