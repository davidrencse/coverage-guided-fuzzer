use anyhow::{ensure, Result};

pub fn decode_wait_status(bytes: &[u8], run_id: u64, reject_codes: &[i32]) -> Result<crate::model::Outcome> {
    use crate::model::Outcome;
    ensure!(bytes.len() == 24, "missing or malformed private terminal status");
    Ok(Outcome::Normal)
}
