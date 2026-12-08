use fuzz_engine::{
    core::{Backend, run_with_backend},
    model::{Execution, Manifest, Outcome},
    store::Store,
};
use std::{collections::BTreeSet, sync::atomic::AtomicBool};

// A deterministic reference machine for search/store tests. Native execution has separate fixtures.
struct BranchMachine;
impl Backend for BranchMachine {
    fn execute(
        &mut self,
        bytes: &[u8],
        run_id: u64,
        _cancel: &AtomicBool,
    ) -> anyhow::Result<Execution> {
        let crash = bytes.starts_with(b"BUG");
        let mut features = BTreeSet::from([1]);
        if bytes.first() == Some(&b'B') {
            features.insert(2);
        }
        Ok(Execution {
            run_id,
            outcome: if crash {
                Outcome::Signal(6)
            } else {
                Outcome::Normal
            },
            elapsed_us: 10,
            features,
            coverage_valid: !crash,
            stdout: vec![],
            stderr: vec![],
            logs_truncated: false,
        })
    }
}

#[test]
fn interrupted_bootstrap_retries_unfinished_calibration_on_resume() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Manifest::parse(include_str!("../examples/campaign.toml")).unwrap();
    c.output = dir.path().join("campaign");
    c.seed_directory = dir.path().join("seeds");
    std::fs::create_dir(&c.seed_directory).unwrap();
    std::fs::write(c.seed_directory.join("start"), b"B").unwrap();
    c.max_iterations = 1;
    let cancel = AtomicBool::new(false);
    let partial = run_with_backend(&c, "build-a", BranchMachine, false, &cancel).unwrap();
    assert!(!partial.state.initialized);
    c.max_iterations = 12;
    let resumed = run_with_backend(&c, "build-a", BranchMachine, true, &cancel).unwrap();
    assert!(resumed.state.initialized);
    assert_eq!(resumed.state.stats.executions_total, 12);
    assert!(!resumed.state.seeds.is_empty());
}

#[test]
fn staged_imports_are_calibrated_on_resume_before_mutation() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Manifest::parse(include_str!("../examples/campaign.toml")).unwrap();
    c.output = dir.path().join("campaign");
    c.seed_directory = dir.path().join("seeds");
    std::fs::create_dir(&c.seed_directory).unwrap();
    std::fs::write(c.seed_directory.join("start"), b"a").unwrap();
    c.max_iterations = 3;
    let cancel = AtomicBool::new(false);
    run_with_backend(&c, "build-a", BranchMachine, false, &cancel).unwrap();
    let imported;
    {
        let store = Store::open(&c.output, 64 * 1024 * 1024).unwrap();
        imported = store.put_blob(b"B").unwrap();
        store
            .write_record("imports.json", &vec![imported.clone()])
            .unwrap();
    }
    c.max_iterations = 6;
    let report = run_with_backend(&c, "build-a", BranchMachine, true, &cancel).unwrap();
    assert!(report.state.seeds.iter().any(|s| s.blob == imported));
    let store = Store::open(&c.output, 64 * 1024 * 1024).unwrap();
    assert!(
        store
            .read_record::<Vec<String>>("imports.json")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn cancellation_during_replay_keeps_finding_pending_for_resume() {
    struct CancelReplay<'a>(&'a AtomicBool);
    impl Backend for CancelReplay<'_> {
        fn execute(
            &mut self,
            bytes: &[u8],
            run_id: u64,
            cancel: &AtomicBool,
        ) -> anyhow::Result<Execution> {
            let mut result = BranchMachine.execute(bytes, run_id, cancel)?;
            if run_id == 2 {
                self.0.store(true, std::sync::atomic::Ordering::Relaxed);
                result.outcome = Outcome::Cancelled;
            }
            Ok(result)
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let mut c = Manifest::parse(include_str!("../examples/campaign.toml")).unwrap();
    c.output = dir.path().join("campaign");
    c.seed_directory = dir.path().join("seeds");
    std::fs::create_dir(&c.seed_directory).unwrap();
    std::fs::write(c.seed_directory.join("crash"), b"BUG").unwrap();
    let cancel = AtomicBool::new(false);
    let report = run_with_backend(&c, "build-a", CancelReplay(&cancel), false, &cancel).unwrap();
    assert_eq!(report.pending_findings, 1);
    assert_eq!(report.flaky_findings, 0);
    cancel.store(false, std::sync::atomic::Ordering::Relaxed);
    c.max_iterations = report.state.stats.executions_total + c.replay_runs as u64;
    let resumed = run_with_backend(&c, "build-a", BranchMachine, true, &cancel).unwrap();
    assert_eq!(resumed.confirmed_findings, 1);
}

#[test]
fn campaign_retains_stable_seeds_confirms_findings_and_resumes_its_rng_stream() {
    let dir = tempfile::tempdir().unwrap();
    let seeds = dir.path().join("seeds");
    std::fs::create_dir(&seeds).unwrap();
    std::fs::write(seeds.join("start"), b"B").unwrap();
    std::fs::write(seeds.join("crash"), b"paddingBUG").unwrap();
    std::fs::write(seeds.join("bug"), b"BUG").unwrap();
    let mut c = Manifest::parse(include_str!("../examples/campaign.toml")).unwrap();
    c.output = dir.path().join("campaign");
    c.seed_directory = seeds;
    c.max_iterations = 30;
    c.dictionary = vec!["BUG".into()];
    c.checkpoint_interval = 5;
    c.minimize_runs = 4;
    let cancel = AtomicBool::new(false);
    let report = run_with_backend(&c, "build-a", BranchMachine, false, &cancel).unwrap();
    assert_eq!(report.state.stats.executions_total, 30);
    assert!(report.confirmed_findings >= 1);
    assert!(report.state.feedback.seen.contains(&2));
    assert!(report.state.seeds.iter().any(|s| s.features.contains(&2)));
    assert!(run_with_backend(&c, "build-a", BranchMachine, false, &cancel).is_err());
    let original_rng = report.state.rng_state;
    c.max_iterations = 40;
    let resumed = run_with_backend(&c, "build-a", BranchMachine, true, &cancel).unwrap();
    assert_eq!(resumed.state.stats.executions_total, 40);
    assert_ne!(original_rng, resumed.state.rng_state);
    assert!(run_with_backend(&c, "build-b", BranchMachine, true, &cancel).is_err());
    let store = Store::open(&c.output, 64 * 1024 * 1024).unwrap();
    for seed in &resumed.state.seeds {
        store.blob(&seed.blob).unwrap();
    }
}

#[test]
fn infrastructure_failure_cannot_admit_coverage_or_complete_successfully() {
    struct Broken;
    impl Backend for Broken {
        fn execute(
            &mut self,
            _bytes: &[u8],
            run_id: u64,
            _cancel: &AtomicBool,
        ) -> anyhow::Result<Execution> {
            Ok(Execution {
                run_id,
                outcome: Outcome::Infrastructure("bad ABI".into()),
                elapsed_us: 1,
                features: BTreeSet::from([99]),
                coverage_valid: false,
                stdout: vec![],
                stderr: vec![],
                logs_truncated: false,
            })
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let mut c = Manifest::parse(include_str!("../examples/campaign.toml")).unwrap();
    c.output = dir.path().join("campaign");
    c.seed_directory = dir.path().join("seeds");
    std::fs::create_dir(&c.seed_directory).unwrap();
    assert!(run_with_backend(&c, "build-a", Broken, false, &AtomicBool::new(false)).is_err());
    let status: serde_json::Value =
        serde_json::from_slice(&std::fs::read(c.output.join("status.json")).unwrap()).unwrap();
    assert_eq!(status["status"], "failed");
    assert_eq!(status["state"]["feedback"]["seen"], serde_json::json!([]));
}

#[test]
fn flaky_timeouts_are_confirmed_by_majority_and_minimized() {
    // Inputs containing 'H' hang; every third such run completes normally.
    struct FlakyHang(u64);
    impl Backend for FlakyHang {
        fn execute(
            &mut self,
            bytes: &[u8],
            run_id: u64,
            _cancel: &AtomicBool,
        ) -> anyhow::Result<Execution> {
            let mut hang = false;
            if bytes.contains(&b'H') {
                self.0 += 1;
                hang = !self.0.is_multiple_of(3);
            }
            Ok(Execution {
                run_id,
                outcome: if hang {
                    Outcome::Timeout
                } else {
                    Outcome::Normal
                },
                elapsed_us: 10,
                features: BTreeSet::from([1]),
                coverage_valid: !hang,
                stdout: vec![],
                stderr: vec![],
                logs_truncated: false,
            })
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let mut c = Manifest::parse(include_str!("../examples/campaign.toml")).unwrap();
    c.output = dir.path().join("campaign");
    c.seed_directory = dir.path().join("seeds");
    std::fs::create_dir(&c.seed_directory).unwrap();
    std::fs::write(c.seed_directory.join("a"), b"a").unwrap();
    std::fs::write(c.seed_directory.join("hang"), b"paddingHpadding").unwrap();
    c.max_iterations = 400;
    c.minimize_runs = 300;
    c.dictionary = vec![];
    let cancel = AtomicBool::new(false);
    let report = run_with_backend(&c, "build-a", FlakyHang(0), false, &cancel).unwrap();
    assert!(report.confirmed_findings >= 1);
    let store = Store::open(&c.output, 64 * 1024 * 1024).unwrap();
    let seed = fuzz_engine::store::digest(b"paddingHpadding");
    let finding = fuzz_engine::core::findings(&store)
        .unwrap()
        .into_iter()
        .find(|f| f.original == seed)
        .expect("finding for the hanging seed");
    assert_eq!(finding.status, "confirmed");
    assert_eq!(finding.execution.outcome, Outcome::Timeout);
    assert!(finding.observations.contains(&Outcome::Normal));
    let minimized = finding.minimized.expect("verified minimized timeout input");
    assert_eq!(store.blob(&minimized).unwrap(), b"H");
}
