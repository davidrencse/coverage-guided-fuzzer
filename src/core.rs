use crate::model::Execution;
use anyhow::Result;
use serde::{Deserialize, Serialize};

pub trait Backend {
    fn execute(&mut self, bytes: &[u8], run_id: u64, cancel: &std::sync::atomic::AtomicBool) -> Result<Execution>;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Seed {
    pub id: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
    pub id: String,
    pub signature: String,
    pub input: Vec<u8>,
}
