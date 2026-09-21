use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Feedback {
    pub seen: BTreeSet<u32>,
    pub unstable: BTreeSet<u32>,
}
