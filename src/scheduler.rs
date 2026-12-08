use serde::{Deserialize, Serialize};
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Scheduler {
    pub cursor: usize,
}
impl Scheduler {
    /// One candidate per visit bounds consecutive energy and guarantees fairness.
    pub fn next(&mut self, len: usize) -> Option<usize> {
        if len == 0 {
            return None;
        }
        let selected = self.cursor % len;
        self.cursor = selected + 1;
        Some(selected)
    }
}
