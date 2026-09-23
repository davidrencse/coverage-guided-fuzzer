use anyhow::Result;

pub struct SpawnExecutor {
    pub timeout: std::time::Duration,
}

impl SpawnExecutor {
    pub fn run(&mut self, _bytes: &[u8], _run_id: u64, _cancel: &std::sync::atomic::AtomicBool) -> Result<crate::model::Execution> {
        todo!("spawn backend")
    }
}
