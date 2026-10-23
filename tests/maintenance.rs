use fuzz_engine::{
    core::{Backend, State, run_with_backend},
    maintenance::{collect_garbage, compact, select_cover},
    model::{Execution, Manifest, Outcome},
    store::Store,
};
use std::{collections::BTreeSet, path::Path, sync::atomic::AtomicBool};

/// Each distinct leading byte is its own stable feature; "BUG" crashes.
struct ByteMachine;
impl Backend for ByteMachine {
    fn execute(&mut self, bytes: &[u8], run_id: u64, _: &AtomicBool) -> anyhow::Result<Execution> {
        let crash = bytes.starts_with(b"BUG");
        let mut features = BTreeSet::from([1]);
        features.extend(bytes.iter().take(2).map(|b| *b as u32 + 10));
        Ok(Execution {
            run_id,
            outcome: if crash {
                Outcome::Signal(6)
            } else {
                Outcome::Normal
            },
            elapsed_us: 1,
            features,
            coverage_valid: !crash,
            stdout: vec![],
            stderr: vec![],
            logs_truncated: false,
        })
    }
}

fn campaign(dir: &Path, seeds: &[(&str, &[u8])], iterations: u64) -> Manifest {
    let mut c = Manifest::parse(include_str!("../examples/campaign.toml")).unwrap();
    c.output = dir.join("campaign");
    c.seed_directory = dir.join("seeds");
    std::fs::create_dir_all(&c.seed_directory).unwrap();
    for (name, bytes) in seeds {
        std::fs::write(c.seed_directory.join(name), bytes).unwrap();
    }
    c.max_iterations = iterations;
    c.minimize_runs = 8;
    run_with_backend(&c, "build-a", ByteMachine, false, &AtomicBool::new(false)).unwrap();
    c
}
fn open(c: &Manifest) -> Store {
    Store::open(&c.output, c.storage_quota_mb * 1024 * 1024).unwrap()
}

#[test]
fn cover_selection_keeps_every_stable_feature_with_fewer_smaller_seeds() {
    let s = |v: &[u32]| v.iter().copied().collect::<BTreeSet<u32>>();
    let (a, b, c, d) = (s(&[1, 2]), s(&[1, 2, 3]), s(&[3, 4]), s(&[1]));
    let stable = s(&[1, 2, 3, 4]);
    // b covers the most; c adds 4. a and d are redundant.
    let picked = select_cover(&[(&a, 1), (&b, 5), (&c, 9), (&d, 1)], &stable);
    assert_eq!(picked, vec![1, 2]);
    // Equal gain prefers the smaller input.
    assert_eq!(select_cover(&[(&a, 9), (&a, 2)], &stable), vec![1]);
    // A feature later found unstable is not worth keeping a seed for.
    assert_eq!(select_cover(&[(&a, 1), (&c, 1)], &s(&[1, 2])), vec![0]);
    // A corpus with no stable features keeps its smallest seed.
    assert_eq!(select_cover(&[(&a, 3), (&c, 2)], &BTreeSet::new()), vec![1]);
    assert!(select_cover(&[], &stable).is_empty());
}

#[test]
fn compaction_preserves_coverage_commits_a_checkpoint_and_resumes() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = campaign(
        dir.path(),
        &[
            ("1", b"AB"),
            ("2", b"A"),
            ("3", b"B"),
            ("4", b"BA"),
            ("5", b"C"),
        ],
        40,
    );
    let store = open(&c);
    let (_, before) = store.restore::<State>().unwrap().unwrap();
    let preview = compact(&store, true).unwrap();
    assert!(preview.seeds_after < preview.seeds_before, "{preview:?}");
    assert_eq!(
        store.restore::<State>().unwrap().unwrap().1.seeds.len(),
        before.seeds.len()
    );
    let report = compact(&store, false).unwrap();
    assert_eq!(report.seeds_after, preview.seeds_after);
    let (_, after) = store.restore::<State>().unwrap().unwrap();
    assert_eq!(after.seeds.len(), report.seeds_after);
    let union = |s: &State| {
        s.seeds
            .iter()
            .flat_map(|x| x.features.iter().copied())
            .filter(|f| s.feedback.seen.contains(f))
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(union(&before), union(&after));
    assert_eq!(after.feedback.seen, before.feedback.seen);
    assert_eq!(after.stats.executions_total, before.stats.executions_total);
    drop(store);
    // The campaign continues from the compacted corpus.
    c.max_iterations = 60;
    let resumed =
        run_with_backend(&c, "build-a", ByteMachine, true, &AtomicBool::new(false)).unwrap();
    assert_eq!(resumed.state.stats.executions_total, 60);
}

#[test]
fn garbage_collection_keeps_every_reference_and_removes_only_orphans() {
    let dir = tempfile::tempdir().unwrap();
    let c = campaign(dir.path(), &[("1", b"A"), ("2", b"BUGBUG")], 30);
    let store = open(&c);
    let orphan = store.put_blob(b"never referenced").unwrap();
    std::fs::write(store.root.join("blobs").join(".tmpABC123"), b"partial").unwrap();
    std::fs::write(store.root.join("blobs").join("README"), b"operator note").unwrap();
    let staged = store.put_blob(b"staged import").unwrap();
    store
        .write_record("imports.json", &vec![staged.clone()])
        .unwrap();

    let preview = collect_garbage(&store, true).unwrap();
    assert_eq!((preview.removed_blobs, preview.removed_temporaries), (1, 1));
    assert!(store.root.join("blobs").join(&orphan).exists());

    let report = collect_garbage(&store, false).unwrap();
    assert_eq!((report.removed_blobs, report.removed_temporaries), (1, 1));
    assert_eq!(report.unknown_files, vec!["README".to_string()]);
    assert!(!store.root.join("blobs").join(&orphan).exists());
    assert!(!store.root.join("blobs").join(".tmpABC123").exists());
    assert!(store.root.join("blobs").join("README").exists());
    assert_eq!(store.blob(&staged).unwrap(), b"staged import");
    // Everything a resume, replay or export can need is still readable.
    let (_, state) = store.restore::<State>().unwrap().unwrap();
    for seed in &state.seeds {
        store.blob(&seed.blob).unwrap();
    }
    let findings = fuzz_engine::core::findings(&store).unwrap();
    assert!(!findings.is_empty());
    for f in &findings {
        store.blob(&f.original).unwrap();
        if let Some(m) = &f.minimized {
            store.blob(m).unwrap();
        }
    }
    // Idempotent.
    assert_eq!(collect_garbage(&store, false).unwrap().removed_blobs, 0);
}

#[test]
fn garbage_collection_honors_older_checkpoint_generations_after_compaction() {
    let dir = tempfile::tempdir().unwrap();
    let c = campaign(
        dir.path(),
        &[("1", b"AB"), ("2", b"A"), ("3", b"B"), ("4", b"BA")],
        30,
    );
    let store = open(&c);
    let removed = compact(&store, false).unwrap().removed;
    assert!(!removed.is_empty());
    // Fallback generations still reference the dropped seeds, so they survive.
    collect_garbage(&store, false).unwrap();
    for id in &removed {
        store.blob(id).unwrap();
    }
    // Once the older generations rotate out, the dropped seeds are collectable.
    let (sequence, state) = store.restore::<State>().unwrap().unwrap();
    store.checkpoint(sequence + 1, &state).unwrap();
    store.checkpoint(sequence + 2, &state).unwrap();
    let report = collect_garbage(&store, false).unwrap();
    assert!(report.removed_blobs >= removed.len());
    for id in &removed {
        assert!(!store.root.join("blobs").join(id).exists());
    }
}

#[test]
fn garbage_collection_refuses_when_a_referenced_blob_is_missing_or_no_checkpoint_exists() {
    let dir = tempfile::tempdir().unwrap();
    let c = campaign(dir.path(), &[("1", b"A")], 10);
    let store = open(&c);
    let orphan = store.put_blob(b"orphan").unwrap();
    let (_, state) = store.restore::<State>().unwrap().unwrap();
    std::fs::remove_file(store.root.join("blobs").join(&state.seeds[0].blob)).unwrap();
    assert!(collect_garbage(&store, false).is_err());
    assert!(store.root.join("blobs").join(&orphan).exists());

    let empty = tempfile::tempdir().unwrap();
    let fresh = Store::open(empty.path(), 1024 * 1024).unwrap();
    fresh.put_blob(b"x").unwrap();
    assert!(collect_garbage(&fresh, false).is_err());
}
