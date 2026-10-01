use anyhow::Result;

pub trait Backend {
    fn execute(&mut self, bytes: &[u8], run_id: u64, cancel: &std::sync::atomic::AtomicBool) -> Result<crate::model::Execution>;
}
