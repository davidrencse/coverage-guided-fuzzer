# ADR 001: reference engine boundaries

Status: implemented, native release validation pending.

Use one Rust package with modules corresponding to model, core, scheduler, mutation, feedback, store, executor, instrumentation and triage. This keeps the initial dependency graph small while preserving the plan's component boundaries. Split crates when independent backends or worker deployment justify separate compilation and interfaces.

Use a fresh native target process per input. A small C launcher retains the target's raw wait status across bubblewrap's exit-code translation. A private inherited socket is replaced by the input descriptor before target exec. The C coverage runtime writes atomic presence bytes into a per-run mapped file with a fixed 32-byte header. Instrumented DSOs and over-capacity guard tables are rejected.

Use immutable SHA-256 blobs and checksummed atomic JSON checkpoints instead of SQLite for the first single-writer implementation. OS file locks exclude concurrent writers. Findings commit pending evidence before bounded synchronous replay; queue capacity is one and provides backpressure. This is durable single-worker reference behavior, not a distributed transaction model. Checkpoint schema and ABI versions are explicit.

Require namespaces plus a delegated cgroup for the default isolation profile. Process mode is explicit, restricted and reserved for trusted fixtures. Do not widen privileges or silently select that mode after a namespace/cgroup failure.
