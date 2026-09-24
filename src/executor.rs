use crate::model::{ABI, HEADER_SIZE, MAGIC};
pub fn decode_wait_status(
    bytes: &[u8],
    run_id: u64,
    reject_codes: &[i32],
) -> Result<crate::model::Outcome> {
    use crate::model::Outcome;
    ensure!(
        bytes.len() == 24,
        "missing or malformed private terminal status"
    );
    let word = |at| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    ensure!(
        word(0) == 0x53574643 && word(4) == 1 && word(20) == 0,
        "terminal status ABI mismatch"
    );
    ensure!(
        u64::from_le_bytes(bytes[8..16].try_into().unwrap()) == run_id,
        "terminal status run ID mismatch"
    );
    let status = word(16);
    ensure!(
        status <= 0xffff && status & 0x7f != 0x7f,
        "invalid terminal wait status"
    );
    Ok(if status & 0x7f == 0 {
        let code = ((status >> 8) & 255) as i32;
        match code {
            0 => Outcome::Normal,
            86..=88 => Outcome::Infrastructure("runtime or launcher setup failed".into()),
            code if reject_codes.contains(&code) => Outcome::Rejected(code),
            code => Outcome::Exit(code),
        }
    } else {
        let signal = (status & 0x7f) as i32;
        if signal == 31 {
            Outcome::SandboxDenied
        } else {
            Outcome::Signal(signal)
        }
    })
}
use anyhow::{Result, ensure};
use std::collections::BTreeSet;

pub fn decode_coverage(bytes: &[u8], size: usize, run_id: u64) -> Result<BTreeSet<u32>> {
    ensure!(
        bytes.len() == HEADER_SIZE + size,
        "coverage region length mismatch"
    );
    let word = |at| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    ensure!(
        word(0) == MAGIC && word(4) == ABI && word(8) as usize == size,
        "coverage ABI mismatch"
    );
    ensure!(
        u64::from_le_bytes(bytes[16..24].try_into().unwrap()) == run_id,
        "coverage run ID mismatch"
    );
    ensure!(
        word(24) == 1,
        "coverage handshake failed or runtime overflow"
    );
    let guards = word(12) as usize;
    ensure!(guards > 0 && guards <= size, "invalid guard count");
    let mut features = BTreeSet::new();
    for (i, byte) in bytes[HEADER_SIZE..].iter().enumerate() {
        ensure!(*byte <= 1, "invalid coverage presence value");
        if *byte != 0 {
            ensure!(i < guards, "coverage outside negotiated guards");
            features.insert(i as u32 + 1);
        }
    }
    Ok(features)
}

#[cfg(target_os = "linux")]
mod cgroup;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod seccomp;
#[cfg(target_os = "linux")]
pub use linux::SpawnExecutor;

#[cfg(not(target_os = "linux"))]
pub struct SpawnExecutor;
#[cfg(not(target_os = "linux"))]
impl SpawnExecutor {
    pub fn new(_config: &crate::model::Manifest) -> Result<Self> {
        anyhow::bail!("target execution requires Linux x86-64; use WSL2 or a Linux host")
    }
    pub fn run(
        &mut self,
        _bytes: &[u8],
        _run_id: u64,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<crate::model::Execution> {
        anyhow::bail!("Linux required")
    }
}
