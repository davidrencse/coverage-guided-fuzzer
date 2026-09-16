use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mutation {
    pub bytes: Vec<u8>,
    pub family: String,
    pub rng_state: u64,
}
