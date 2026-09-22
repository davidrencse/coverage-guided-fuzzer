use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Feedback {
    pub seen: BTreeSet<u32>,
    pub unstable: BTreeSet<u32>,
}
impl Feedback {
    pub fn calibrate(&mut self, samples: &[BTreeSet<u32>]) -> BTreeSet<u32> {
        let mut intersection = samples.first().cloned().unwrap_or_default();
        let mut union = BTreeSet::new();
        for sample in samples {
            intersection.retain(|f| sample.contains(f));
            union.extend(sample);
        }
        self.unstable.extend(union.difference(&intersection));
        self.seen.retain(|f| !self.unstable.contains(f));
        intersection.retain(|f| !self.unstable.contains(f));
        intersection
    }
    pub fn novelty(&self, features: &BTreeSet<u32>) -> BTreeSet<u32> {
        features
            .iter()
            .filter(|f| !self.seen.contains(f) && !self.unstable.contains(f))
            .copied()
            .collect()
    }
    pub fn commit(&mut self, features: &BTreeSet<u32>) -> BTreeSet<u32> {
        let novel = self.novelty(features);
        self.seen.extend(&novel);
        novel
    }
}
