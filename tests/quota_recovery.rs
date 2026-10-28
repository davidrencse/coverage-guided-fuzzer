use fuzz_engine::{
    core::{Backend, run_with_backend},
    model::{Execution, Manifest, Outcome},
    store::Store,
};
use std::{collections::BTreeSet, sync::atomic::AtomicBool};
struct Clean;
impl Backend for Clean {
    fn execute(&mut self, _bytes: &[u8], run_id: u64, _: &AtomicBool) -> anyhow::Result<Execution> {
        Ok(Execution {
            run_id,
            outcome: Outcome::Normal,
            elapsed_us: 1,
            features: BTreeSet::from([1]),
            coverage_valid: true,
            stdout: vec![],
            stderr: vec![],
            logs_truncated: false,
        })
    }
}
#[test]
fn campaign_can_extend_storage_quota_without_changing_its_target_identity() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Manifest::parse(include_str!("../examples/campaign.toml")).unwrap();
    c.output = dir.path().join("campaign");
    c.seed_directory = dir.path().join("seeds");
    std::fs::create_dir(&c.seed_directory).unwrap();
    c.storage_quota_mb = 1;
    c.max_iterations = 5;
    let cancel = AtomicBool::new(false);
    run_with_backend(&c, "build", Clean, false, &cancel).unwrap();
    // Fill artifact space up to the admission reserve. Existing checkpoints remain readable.
    {
        let store = Store::open(&c.output, 1024 * 1024).unwrap();
        store.put_blob(&vec![7; 700_000]).unwrap();
        assert!(store.put_blob(&vec![8; 100_000]).is_err());
    }
    c.storage_quota_mb = 2;
    c.max_iterations = 10;
    let report = run_with_backend(&c, "build", Clean, true, &cancel).unwrap();
    assert_eq!(report.state.stats.executions_total, 10);
    assert_eq!(report.status, "completed");
}
