# ADR 002: timeout oracle, corpus maintenance and cgroup reaping

Status: implemented. Portable tests pass. The cgroup reaper's native test runs only in the `delegated-isolation` CI job.

## Tolerant timeout oracle

A timeout depends on host load as well as on the input, so requiring every replay to time out would discard real hangs. Timeout findings are confirmed by a majority of `replay_runs`. During reduction, a candidate preserves a timeout when two of three fresh runs time out. Trials stop as soon as the verdict is decided. Budget exhaustion and cancellation count as non-reproduction. Original and reduced inputs are both reconfirmed before a minimized artifact is published, as for crashes. Crashes and sanitizer reports keep the strict rule: every replay must match.

Rejected alternative: treating any completed run as decisive. It is cheaper, but one fast run under load would discard a real hang.

## Corpus compaction and garbage collection

Compaction is an explicit, offline command, not an automatic search-loop policy. Automatic culling would interact with scheduling fairness and would be hard to reproduce. It runs a greedy set cover over stable features and commits a new checkpoint. Feedback and findings are unchanged.

Garbage collection computes references from every retained checkpoint generation, not only the newest. Deleting blobs that only a fallback generation references would make checkpoint fallback fail on missing blobs. Finding parents count as references because they are lineage evidence. Seed parents do not, because keeping them would defeat compaction. GC refuses to run if a referenced blob is already missing, since that indicates damage that deleting more would compound.

## Abandoned cgroup reaping

Leaves are named after the supervisor's PID and its process start time. A leaf is abandoned only when no process with that PID and start time exists. This allows several campaigns to share one delegated root without reaping each other's leaves. PID-only matching was rejected because PID reuse could make an abandoned leaf look live, or make a live leaf look abandoned after a restart.
