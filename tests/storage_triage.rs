use fuzz_engine::model::Outcome;
use fuzz_engine::{
    store::{Store, digest, import_seeds},
    triage::{minimize, signature},
};
use serde_json::json;

#[test]
fn blobs_are_deduplicated_verified_and_quota_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), 8192).unwrap();
    let first = store.put_blob(b"hello").unwrap();
    assert_eq!(
        first,
        "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
    );
    assert_eq!(store.put_blob(b"hello").unwrap(), first);
    assert_eq!(store.blob(&first).unwrap(), b"hello");
    assert!(store.blob("../../outside").is_err());
    assert!(store.put_blob(&[0; 8192]).is_err());
    std::fs::write(dir.path().join("blobs").join(&first), b"wrong").unwrap();
    assert!(store.blob(&first).is_err());
}

#[test]
fn only_one_writer_can_open_a_campaign() {
    let dir = tempfile::tempdir().unwrap();
    let first = Store::open(dir.path(), 8192).unwrap();
    assert!(Store::open(dir.path(), 8192).is_err());
    drop(first);
    assert!(Store::open(dir.path(), 8192).is_ok());
}

#[test]
fn checkpoints_fall_back_to_verified_previous_generation() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), 16384).unwrap();
    store.checkpoint(1, &json!({"iteration":1})).unwrap();
    store.checkpoint(2, &json!({"iteration":2})).unwrap();
    std::fs::write(
        dir.path().join("checkpoints/00000000000000000002.json"),
        b"broken",
    )
    .unwrap();
    let (generation, data) = store.restore::<serde_json::Value>().unwrap().unwrap();
    assert_eq!(generation, 1);
    assert_eq!(data["iteration"], 1);
}

#[test]
fn corpus_import_keeps_empty_and_malformed_inputs_but_rejects_oversize() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a"), []).unwrap();
    std::fs::write(dir.path().join("b"), [255, 0]).unwrap();
    assert_eq!(
        import_seeds(dir.path(), 4).unwrap(),
        vec![vec![], vec![255, 0]]
    );
    std::fs::write(dir.path().join("c"), [0; 5]).unwrap();
    assert!(import_seeds(dir.path(), 4).is_err());
}

#[cfg(unix)]
#[test]
fn corpus_import_refuses_symlink_entries() {
    let dir = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink("/etc/passwd", dir.path().join("escape")).unwrap();
    assert!(import_seeds(dir.path(), 4096).is_err());
}

#[test]
fn minimization_preserves_the_oracle_with_a_strict_execution_budget() {
    let mut calls = 0;
    let reduced = minimize(b"paddingBUGtrailing", 100, |bytes| {
        calls += 1;
        bytes.windows(3).any(|x| x == b"BUG")
    })
    .unwrap();
    assert_eq!(reduced, b"BUG");
    assert!(calls <= 100);
    let mut calls = 0;
    let _ = minimize(b"paddingBUGtrailing", 2, |_| {
        calls += 1;
        false
    })
    .unwrap();
    assert_eq!(calls, 2);
}

#[test]
fn signatures_ignore_addresses_but_separate_builds_and_signal_kinds() {
    let a = signature(
        "build-a",
        &Outcome::Signal(11),
        b"#0 0x1234 in parse /src/a.c:4\n",
    );
    let b = signature(
        "build-a",
        &Outcome::Signal(11),
        b"#0 0xabcdef in parse /src/a.c:4\n",
    );
    assert_eq!(a, b);
    assert_ne!(
        a,
        signature(
            "build-b",
            &Outcome::Signal(11),
            b"#0 0x1234 in parse /src/a.c:4\n"
        )
    );
    assert_ne!(
        a,
        signature(
            "build-a",
            &Outcome::Signal(6),
            b"#0 0x1234 in parse /src/a.c:4\n"
        )
    );
    assert_eq!(
        digest(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

#[test]
fn sanitizer_signatures_ignore_process_ids_and_raw_addresses() {
    let a = Outcome::Sanitizer(
        "==123==ERROR: AddressSanitizer: heap-buffer-overflow on address 0xabcd".into(),
    );
    let b = Outcome::Sanitizer(
        "==456==ERROR: AddressSanitizer: heap-buffer-overflow on address 0x1234".into(),
    );
    assert_eq!(
        signature("build", &a, b"#0 0x123 in parse /src/a.c:4"),
        signature("build", &b, b"#0 0x987 in parse /src/a.c:4")
    );
}

#[test]
fn unsymbolized_frames_are_stable_across_private_target_image_directories() {
    let outcome = Outcome::Sanitizer("AddressSanitizer:heap-buffer-overflow".into());
    assert_eq!(
        signature("build", &outcome, b"#0 0x123 (/tmp/.tmpOLD/target+0xabc)\n"),
        signature("build", &outcome, b"#0 0x456 (/tmp/.tmpNEW/target+0xabc)\n")
    );
}

#[test]
fn repeated_oracle_tolerates_a_minority_of_misses_and_stops_once_decided() {
    use fuzz_engine::triage::Oracle;
    let timeout = Oracle::reduction(&Outcome::Timeout);
    assert_eq!((timeout.attempts, timeout.required), (3, 2));
    let mut calls = 0;
    let mut answers = [true, true, true].into_iter();
    assert!(
        timeout
            .decide(|| {
                calls += 1;
                Ok(answers.next())
            })
            .unwrap()
    );
    assert_eq!(calls, 2, "a decided verdict runs no further trials");
    let mut answers = [false, true, true].into_iter();
    assert!(timeout.decide(|| Ok(answers.next())).unwrap());
    let mut calls = 0;
    assert!(
        !timeout
            .decide(|| {
                calls += 1;
                Ok(Some(false))
            })
            .unwrap()
    );
    assert_eq!(calls, 2, "an unreachable verdict stops early");
    // Budget exhaustion or cancellation never counts as reproduction.
    assert!(!timeout.decide(|| Ok(None)).unwrap());
    let crash = Oracle::confirmation(&Outcome::Signal(11), 3);
    assert_eq!((crash.attempts, crash.required), (3, 3));
    let mut answers = [true, true, false].into_iter();
    assert!(!crash.decide(|| Ok(answers.next())).unwrap());
    assert_eq!(Oracle::confirmation(&Outcome::Timeout, 3).required, 2);
    assert_eq!(Oracle::confirmation(&Outcome::Timeout, 1).required, 1);
    assert_eq!(Oracle::confirmation(&Outcome::Timeout, 4).required, 3);
}

#[test]
fn timeout_reduction_survives_flaky_trials_and_reconfirms_both_inputs() {
    use fuzz_engine::triage::{Reduction, reduce};
    // Inputs containing 'H' hang, but every third hanging run completes (host noise).
    let mut hangs = 0u32;
    let mut runs = 0;
    let result = reduce(b"xxHxx", &Outcome::Timeout, 300, 3, |bytes| {
        runs += 1;
        if !bytes.contains(&b'H') {
            return Ok(Some(false));
        }
        hangs += 1;
        Ok(Some(!hangs.is_multiple_of(3)))
    })
    .unwrap();
    assert_eq!(result, Reduction::Verified(b"H".to_vec()));
    assert!(runs <= 300);
    // An oracle that never reconfirms the reduced input publishes nothing.
    let mut calls = 0;
    let unverified = reduce(b"ab", &Outcome::Signal(6), 10, 2, |bytes| {
        calls += 1;
        Ok(Some(calls <= 1 || bytes.len() == 2))
    })
    .unwrap();
    assert_eq!(unverified, Reduction::Unverified);
    assert_eq!(
        reduce(b"ab", &Outcome::Signal(6), 10, 2, |b| Ok(Some(
            b.len() == 2
        )))
        .unwrap(),
        Reduction::Unchanged
    );
}
