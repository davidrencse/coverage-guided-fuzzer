use fuzz_engine::{
    executor::decode_coverage,
    model::{ABI, HEADER_SIZE, MAGIC},
};

#[test]
fn private_status_channel_distinguishes_exit_134_from_sigabrt() {
    fn packet(status: u32) -> Vec<u8> {
        let mut p = vec![];
        p.extend_from_slice(&0x53574643u32.to_le_bytes());
        p.extend_from_slice(&1u32.to_le_bytes());
        p.extend_from_slice(&7u64.to_le_bytes());
        p.extend_from_slice(&status.to_le_bytes());
        p.extend_from_slice(&0u32.to_le_bytes());
        p
    }
    use fuzz_engine::{executor::decode_wait_status, model::Outcome};
    assert_eq!(
        decode_wait_status(&packet(134 << 8), 7, &[]).unwrap(),
        Outcome::Exit(134)
    );
    assert_eq!(
        decode_wait_status(&packet(6), 7, &[]).unwrap(),
        Outcome::Signal(6)
    );
    assert_eq!(
        decode_wait_status(&packet(31), 7, &[]).unwrap(),
        Outcome::SandboxDenied
    );
    assert_eq!(
        decode_wait_status(&packet(1 << 8), 7, &[1]).unwrap(),
        Outcome::Rejected(1)
    );
    assert!(decode_wait_status(&packet(0), 8, &[]).is_err());
    assert!(decode_wait_status(&packet(0)[..20], 7, &[]).is_err());
}
fn sample() -> Vec<u8> {
    let mut bytes = vec![0; HEADER_SIZE + 64];
    for (at, value) in [(0, MAGIC), (4, ABI), (8, 64), (12, 3), (24, 1)] {
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes[16..24].copy_from_slice(&17u64.to_le_bytes());
    bytes[HEADER_SIZE] = 1;
    bytes[HEADER_SIZE + 2] = 1;
    bytes
}
#[test]
fn coverage_rejects_wrong_version_run_id_length_overflow_and_non_boolean_slots() {
    assert_eq!(
        decode_coverage(&sample(), 64, 17).unwrap(),
        std::collections::BTreeSet::from([1, 3])
    );
    assert!(decode_coverage(&sample(), 64, 18).is_err());
    for (at, value) in [(0, 0u32), (4, 2), (8, 128), (12, 65), (24, 2)] {
        let mut bad = sample();
        bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
        assert!(decode_coverage(&bad, 64, 17).is_err());
    }
    assert!(decode_coverage(&sample()[..40], 64, 17).is_err());
    let mut bad = sample();
    bad[HEADER_SIZE + 63] = 1;
    assert!(decode_coverage(&bad, 64, 17).is_err());
    let mut bad = sample();
    bad[HEADER_SIZE] = 2;
    assert!(decode_coverage(&bad, 64, 17).is_err());
}

#[test]
fn execution_leaves_are_bound_to_a_live_supervisor_by_pid_and_start_time() {
    use fuzz_engine::executor::{leaf_is_abandoned, leaf_name, leaf_owner, proc_start_ticks};
    let name = leaf_name(4242, 987654, 1);
    assert_eq!(leaf_owner(&name), Some((4242, Some(987654))));
    // Same PID and start time: the supervisor is alive.
    assert!(!leaf_is_abandoned(&name, |pid| (pid == 4242).then_some(987654)));
    // PID reused by an unrelated, later process.
    assert!(leaf_is_abandoned(&name, |_| Some(1_000_000)));
    // No such process.
    assert!(leaf_is_abandoned(&name, |_| None));
    // Legacy name without a start time: only reaped when the PID is gone.
    assert!(!leaf_is_abandoned("cgf-17-123456789", |_| Some(5)));
    assert!(leaf_is_abandoned("cgf-17-123456789", |_| None));
    // Anything not created by the engine is never touched.
    for foreign in [
        "worker",
        "cgf-",
        "cgf-1-2-3-4",
        "cgf-x-1",
        "cgf-1--2",
        "other-1-2-3",
    ] {
        assert!(!leaf_is_abandoned(foreign, |_| None), "{foreign}");
    }
    // Command names may contain spaces and parentheses.
    let stat = "77 (evil) name) S 1 77 77 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 555666 1000 10";
    assert_eq!(proc_start_ticks(stat), Some(555666));
    assert_eq!(proc_start_ticks("77 (short) S 1"), None);
}
