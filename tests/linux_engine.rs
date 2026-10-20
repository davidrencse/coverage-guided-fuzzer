#![cfg(target_os = "linux")]
use fuzz_engine::{
    executor::SpawnExecutor,
    instrument::build_target,
    model::{Adapter, Isolation, Manifest, Outcome, Sanitizer},
};
use std::{
    path::Path,
    sync::{Mutex, MutexGuard, atomic::AtomicBool},
};

/// Native tests measure wall-clock deadlines. Running them one at a time keeps a
/// concurrent clang build in another test from starving a timed execution.
fn serial() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn config(dir: &Path, source: &str, harness: bool) -> Manifest {
    let mut c = Manifest::parse(include_str!("../examples/campaign.toml")).unwrap();
    c.target = dir.join("target");
    c.build_metadata = dir.join("target.build.json");
    c.isolation = Isolation::Process; // Explicit trusted-fixture mode, never automatic fallback.
    c.cgroup_root = None;
    c.adapter = if harness {
        Adapter::Harness
    } else {
        Adapter::Stdin
    };
    build_target(
        Path::new(source),
        &c.target,
        "clang",
        Sanitizer::None,
        harness,
    )
    .unwrap();
    c
}

#[test]
fn fresh_execution_resets_coverage_and_classifies_crash_hang_exit_and_log_flood() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let mut c = config(dir.path(), "fixtures/branch_target.c", false);
    c.timeout_ms = 2000; // headroom for slow runners; HANG still times out
    let mut executor = SpawnExecutor::new(&c).unwrap();
    let cancel = AtomicBool::new(false);
    let a = executor.run(b"a", 1, &cancel).unwrap();
    let b = executor.run(b"FUZ", 2, &cancel).unwrap();
    let again = executor.run(b"a", 3, &cancel).unwrap();
    assert_eq!(a.outcome, Outcome::Normal);
    assert!(a.coverage_valid);
    assert_ne!(a.features, b.features);
    assert_eq!(a.features, again.features);
    let crash = executor.run(b"CRASH", 4, &cancel).unwrap();
    assert_eq!(crash.outcome, Outcome::Signal(6));
    assert!(!crash.coverage_valid);
    assert_eq!(
        executor.run(b"HANG", 5, &cancel).unwrap().outcome,
        Outcome::Timeout
    );
    assert_eq!(
        executor.run(b"EXIT", 6, &cancel).unwrap().outcome,
        Outcome::Exit(42)
    );
    let flood = executor.run(b"FLOOD", 7, &cancel).unwrap();
    assert_eq!(flood.outcome, Outcome::Normal);
    assert!(flood.logs_truncated);
    assert!(flood.stdout.len() <= c.log_limit);
}

#[test]
fn heavy_output_is_drained_promptly_and_never_reported_as_a_hang() {
    let _serial = serial();
    // Regression: the collector used to sleep while the pipe was empty, stalling a
    // writer with a full pipe until the 100 ms deadline produced false timeouts.
    let dir = tempfile::tempdir().unwrap();
    let c = config(dir.path(), "fixtures/branch_target.c", false);
    assert_eq!(c.timeout_ms, 100);
    let mut executor = SpawnExecutor::new(&c).unwrap();
    let cancel = AtomicBool::new(false);
    for run_id in 1..=20 {
        let flood = executor.run(b"FLOOD", run_id, &cancel).unwrap();
        assert_eq!(
            flood.outcome,
            Outcome::Normal,
            "run {run_id}: {} us",
            flood.elapsed_us
        );
        assert!(flood.logs_truncated);
    }
}

#[test]
fn deadline_before_runtime_initialization_is_a_timeout_not_an_infrastructure_failure() {
    let _serial = serial();
    // Regression: a deadline that expired during exec/loading (no coverage handshake)
    // was reported as Infrastructure, which aborts the whole campaign.
    let dir = tempfile::tempdir().unwrap();
    let mut c = config(dir.path(), "fixtures/branch_target.c", false);
    c.timeout_ms = 1;
    let mut executor = SpawnExecutor::new(&c).unwrap();
    let cancel = AtomicBool::new(false);
    for run_id in 1..=20 {
        let result = executor.run(b"a", run_id, &cancel).unwrap();
        assert!(
            matches!(result.outcome, Outcome::Timeout | Outcome::Normal),
            "run {run_id}: {:?}",
            result.outcome
        );
        if result.outcome == Outcome::Timeout {
            assert!(!result.coverage_valid);
        }
    }
}

#[test]
fn file_and_harness_adapters_consume_bytes_and_preserve_failures() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let mut c = config(dir.path(), "fixtures/branch_target.c", false);
    c.timeout_ms = 2000;
    c.adapter = Adapter::File;
    c.args = vec!["@@".into()];
    let mut executor = SpawnExecutor::new(&c).unwrap();
    assert_eq!(
        executor
            .run(b"CRASH", 1, &AtomicBool::new(false))
            .unwrap()
            .outcome,
        Outcome::Signal(6)
    );
    let mut c = config(
        &dir.path().join("harness-build"),
        "fixtures/harness_target.c",
        true,
    );
    c.timeout_ms = 2000;
    let mut executor = SpawnExecutor::new(&c).unwrap();
    assert_eq!(
        executor
            .run(b"BUG", 1, &AtomicBool::new(false))
            .unwrap()
            .outcome,
        Outcome::Signal(6)
    );
}

#[test]
fn changed_build_is_rejected_before_execution() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let c = config(dir.path(), "fixtures/branch_target.c", false);
    // Builds are written read-only; a tamperer must first make the file writable.
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&c.target, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(&c.target, b"changed").unwrap();
    assert!(SpawnExecutor::new(&c).is_err());
}

#[test]
#[ignore = "requires an unprivileged Linux user and CGF_TEST_CGROUP_ROOT with delegated cpu,memory,pids controllers"]
fn namespace_profile_denies_host_reads_network_and_enforces_tree_limits() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let mut c = config(dir.path(), "fixtures/isolation_target.c", false);
    c.cgroup_root = Some(
        std::env::var_os("CGF_TEST_CGROUP_ROOT")
            .expect("set delegated cgroup root")
            .into(),
    );
    c.isolation = Isolation::Namespace;
    c.memory_mb = 64;
    c.pid_limit = 16;
    c.timeout_ms = 1000;
    let secret = dir.path().join("host-secret");
    std::fs::write(&secret, b"secret").unwrap();
    c.args = vec![secret.to_string_lossy().into_owned()];
    let mut executor = SpawnExecutor::new(&c).unwrap();
    let cancel = AtomicBool::new(false);
    assert_eq!(
        executor.run(b"H", 1, &cancel).unwrap().outcome,
        Outcome::Normal
    );
    assert_eq!(
        executor.run(b"N", 2, &cancel).unwrap().outcome,
        Outcome::SandboxDenied
    );
    assert_eq!(
        executor.run(b"M", 3, &cancel).unwrap().outcome,
        Outcome::MemoryLimit
    );
    assert_eq!(
        executor.run(b"P", 4, &cancel).unwrap().outcome,
        Outcome::Timeout
    );
    assert_eq!(
        executor.run(b"H", 5, &cancel).unwrap().outcome,
        Outcome::Normal
    );
}

#[test]
#[ignore = "ASan requires a delegated cgroup to bound RSS instead of virtual address reservations"]
fn asan_failure_is_classified_and_its_signature_repeats() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let mut c = Manifest::parse(include_str!("../examples/campaign.toml")).unwrap();
    c.target = dir.path().join("asan");
    c.build_metadata = dir.path().join("asan.build.json");
    c.cgroup_root = Some(
        std::env::var_os("CGF_TEST_CGROUP_ROOT")
            .expect("set delegated cgroup root")
            .into(),
    );
    c.sanitizer = Sanitizer::Address;
    c.timeout_ms = 5000; // ASan startup and symbolization on one CPU
    build_target(
        Path::new("fixtures/asan_target.c"),
        &c.target,
        "clang",
        Sanitizer::Address,
        false,
    )
    .unwrap();
    let build: fuzz_engine::model::Build =
        serde_json::from_slice(&std::fs::read(&c.build_metadata).unwrap()).unwrap();
    let mut executor = SpawnExecutor::new(&c).unwrap();
    let a = executor.run(b"X", 1, &AtomicBool::new(false)).unwrap();
    let b = executor.run(b"X", 2, &AtomicBool::new(false)).unwrap();
    assert!(matches!(a.outcome, Outcome::Sanitizer(_)));
    assert_eq!(
        fuzz_engine::triage::signature(&build.identity().unwrap(), &a.outcome, &a.stderr),
        fuzz_engine::triage::signature(&build.identity().unwrap(), &b.outcome, &b.stderr)
    );
}

#[test]
#[ignore = "requires an unprivileged Linux user and CGF_TEST_CGROUP_ROOT with delegated cpu,memory,pids controllers"]
fn startup_reaps_abandoned_execution_cgroups_but_not_live_ones() {
    let _serial = serial();
    use fuzz_engine::executor::{leaf_name, proc_start_ticks};
    let root: std::path::PathBuf = std::env::var_os("CGF_TEST_CGROUP_ROOT")
        .expect("set delegated cgroup root")
        .into();
    // A leaf whose supervisor PID cannot exist, still holding a running process.
    let abandoned = root.join(leaf_name(u32::MAX, 1, 1));
    std::fs::create_dir(&abandoned).unwrap();
    let mut orphan = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    std::fs::write(abandoned.join("cgroup.procs"), orphan.id().to_string()).unwrap();
    // A leaf owned by this live test process must survive.
    let me = std::process::id();
    let start = proc_start_ticks(&std::fs::read_to_string("/proc/self/stat").unwrap()).unwrap();
    let live = root.join(leaf_name(me, start, 2));
    std::fs::create_dir(&live).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let mut c = config(dir.path(), "fixtures/branch_target.c", false);
    c.cgroup_root = Some(root.clone());
    let result = SpawnExecutor::new(&c);
    let _ = std::fs::remove_dir(&live);
    result.unwrap();
    assert!(!abandoned.exists(), "abandoned leaf was not removed");
    // cgroup.kill delivered SIGKILL to the orphan.
    let status = orphan.wait().unwrap();
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(status.signal(), Some(9));
}
