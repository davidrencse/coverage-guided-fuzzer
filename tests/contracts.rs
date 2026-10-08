use fuzz_engine::{feedback::Feedback, model::Manifest, mutation::Mutator, scheduler::Scheduler};
use proptest::prelude::*;
use std::collections::BTreeSet;

#[test]
fn configuration_rejects_unbounded_limits_and_unknown_fields() {
    let base = include_str!("../examples/campaign.toml");
    assert!(Manifest::parse(base).is_ok());
    assert!(Manifest::parse(&base.replace("max_input_size = 4096", "max_input_size = 0")).is_err());
    assert!(Manifest::parse(&base.replace("timeout_ms = 100", "timeout_ms = 0")).is_err());
    assert!(Manifest::parse(&format!("unknown = 1\n{base}")).is_err());
    assert!(
        Manifest::parse(&base.replace("isolation = \"namespace\"", "isolation = \"none\""))
            .is_err()
    );
}

#[test]
fn unstable_features_never_enter_the_global_feature_set() {
    let mut feedback = Feedback::default();
    let a = BTreeSet::from([1, 2, 3]);
    let b = BTreeSet::from([1, 3, 4]);
    assert_eq!(feedback.calibrate(&[a, b]), BTreeSet::from([1, 3]));
    assert_eq!(
        feedback.commit(&BTreeSet::from([1, 2, 3, 4])),
        BTreeSet::from([1, 3])
    );
    assert!(feedback.commit(&BTreeSet::from([1, 3])).is_empty());
}

#[test]
fn scheduler_rotates_without_starvation_and_rejects_empty_corpus() {
    let mut scheduler = Scheduler::default();
    assert_eq!(scheduler.next(0), None);
    let selected: Vec<_> = (0..8).map(|_| scheduler.next(3).unwrap()).collect();
    assert_eq!(selected, [0, 1, 2, 0, 1, 2, 0, 1]);
}

proptest! {
    #[test]
    fn mutations_are_bounded_and_replayable(seed in any::<u64>(), bytes in prop::collection::vec(any::<u8>(), 0..128), max in 1usize..128) {
        let mut left = Mutator::new(seed);
        let mut right = Mutator::new(seed);
        for _ in 0..32 {
            let a = left.mutate(&bytes, &bytes, max, &[b"MAGIC".to_vec()]);
            let b = right.mutate(&bytes, &bytes, max, &[b"MAGIC".to_vec()]);
            prop_assert!(a.bytes.len() <= max);
            prop_assert_eq!(a, b);
        }
        let mut restored = Mutator::new(left.state());
        prop_assert_eq!(left.mutate(&bytes, &[], max, &[]), restored.mutate(&bytes, &[], max, &[]));
    }
}
