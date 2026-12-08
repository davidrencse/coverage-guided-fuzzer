# Changelog

## Unreleased

### Added
- `fuzz findings` groups finding records into distinct defects by signature, with one representative per group (confirmed first, then the smallest reproducer). `status` reports the number of confirmed defects as `confirmed_groups`.
- Tolerant timeout oracle: majority confirmation, and two-of-three reduction for timeout findings. Timeout minimization is now supported.
- `fuzz corpus compact` (coverage-preserving greedy set cover) and `fuzz corpus gc` (reference-safe garbage collection across all retained checkpoint generations).
- Startup reaping of abandoned execution cgroups. Leaves are bound to supervisor PID and start time.
- Formal verification: TLA+ models of the campaign store, finding lifecycle and cgroup reaper, with negative models; Lean 4 proofs of the wait-status decoder, repeated oracle, minimizer, compaction and leaf ownership.
- CI: native Linux tests, a delegated-cgroup isolation/ASan job, and a formal-verification job.
- Documentation: architecture, feature map, operations guide, verification guide, ADR 002, security policy.

### Fixed
- Crash signatures of unsymbolized frames no longer include the per-run temporary image path.
- Output floods no longer turn into false timeout findings: the log collector waits with `poll()` instead of sleeping.
- A deadline that expires before the coverage runtime initializes is a `Timeout`, not an `Infrastructure` failure that aborts the campaign.
- A target that terminates as its deadline passes keeps its real status instead of `Timeout`.
- With a delegated cgroup, `RLIMIT_AS` is no longer applied. It made allocations fail before the cgroup OOM killer ran, so memory exhaustion was misreported as an ordinary exit instead of `MemoryLimit`.

## 0.1.0 (initial reference engine)

- Rust supervisor; C SanitizerCoverage runtime; trusted launcher with a private terminal-status channel.
- stdin, file and byte-harness adapters; namespace and process isolation profiles; delegated cgroup v2 limits.
- Calibrated coverage feedback, round-robin scheduling, deterministic mutator, dictionaries.
- Content-addressed store, checksummed checkpoints with fallback, writer lock, quotas, resume.
- Finding confirmation, normalized signatures, bounded minimization, replay and export.
