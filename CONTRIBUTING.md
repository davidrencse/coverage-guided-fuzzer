# Contributing

## Before sending a change

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --target x86_64-unknown-linux-gnu --all-targets -- -D warnings   # from non-Linux hosts
cargo test --locked
```

On Linux with a delegated cgroup (see [docs/operations.md](docs/operations.md)):

```sh
CGF_TEST_CGROUP_ROOT=/sys/fs/cgroup/<delegated>/targets cargo test --locked --test linux_engine -- --ignored
```

If you change a modeled function or protocol, update its model and rerun the checks (see [verification/README.md](verification/README.md)):

| You changed | Update |
|---|---|
| `executor::decode_wait_status` | `verification/lean/FuzzVerify/WaitStatus.lean` |
| `triage::Oracle`, `Worker::confirm` | `Oracle.lean`, `verification/tla/FindingLifecycle.tla` |
| `triage::minimize` | `Minimize.lean` |
| `maintenance::select_cover` | `Cover.lean` |
| `store.rs` rotation or restore, `maintenance::collect_garbage` | `verification/tla/CampaignStore.tla` |
| `executor::leaf_is_abandoned`, `cgroup::reap_abandoned` | `Leaf.lean`, `verification/tla/CgroupReaper.tla` |

## Rules

- No automatic fallback from `namespace` to `process` isolation, and no silent state reset. Fail closed with a clear error.
- Every target-derived value (coverage, logs, status) is untrusted. Validate it before it influences the corpus.
- Any change to the on-disk format or ABI bumps its schema or ABI version.
- New behavior comes with a test. Native behavior gets a native test.
- Record design decisions in `docs/adr/`.
