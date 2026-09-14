use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

pub const ABI: u32 = 1;
pub const HEADER_SIZE: usize = 32;
pub const MAGIC: u32 = 0x5a464743;
fn default_pid_limit() -> u32 {
    64
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Adapter {
    Stdin,
    File,
    Harness,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Isolation {
    Namespace,
    Process,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sanitizer {
    None,
    Address,
    Undefined,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema_version: u32,
    pub target: PathBuf,
    pub build_metadata: PathBuf,
    pub seed_directory: PathBuf,
    pub output: PathBuf,
    pub adapter: Adapter,
    pub args: Vec<String>,
    pub random_seed: u64,
    pub max_input_size: usize,
    pub timeout_ms: u64,
    pub memory_mb: u64,
    pub max_iterations: u64,
    pub max_duration_secs: u64,
    pub storage_quota_mb: u64,
    pub map_size: usize,
    pub calibration_runs: usize,
    pub replay_runs: usize,
    pub minimize_runs: usize,
    pub checkpoint_interval: u64,
    pub log_limit: usize,
    pub isolation: Isolation,
    #[serde(default)]
    pub cgroup_root: Option<PathBuf>,
    #[serde(default = "default_pid_limit")]
    pub pid_limit: u32,
    pub sanitizer: Sanitizer,
    pub dictionary: Vec<String>,
    pub reject_exit_codes: Vec<i32>,
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self> {
        let value: Self = toml::from_str(text)?;
        value.validate()?;
        Ok(value)
    }
    pub fn load(path: &Path) -> Result<Self> {
        let absolute = path.canonicalize()?;
        let mut value = Self::parse(&std::fs::read_to_string(&absolute)?)?;
        let base = absolute.parent().unwrap();
        for p in [
            &mut value.target,
            &mut value.build_metadata,
            &mut value.seed_directory,
            &mut value.output,
        ] {
            if p.is_relative() {
                *p = base.join(&*p);
            }
        }
        Ok(value)
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (4..=4096).contains(&self.pid_limit),
            "pid_limit must be 4..4096"
        );
        if self.isolation == Isolation::Namespace {
            ensure!(
                self.cgroup_root
                    .as_ref()
                    .is_some_and(|p| p.to_string_lossy().starts_with("/sys/fs/cgroup/")),
                "namespace isolation requires an absolute delegated Linux cgroup_root"
            );
        }
        ensure!(self.schema_version == 1, "unsupported manifest schema");
        ensure!(
            (1..=16 * 1024 * 1024).contains(&self.max_input_size),
            "max_input_size must be 1..16 MiB"
        );
        ensure!(
            (1..=60_000).contains(&self.timeout_ms),
            "timeout_ms must be 1..60000"
        );
        ensure!(
            (16..=262144).contains(&self.memory_mb),
            "invalid memory budget"
        );
        ensure!(
            (1..=1_000_000_000_000).contains(&self.max_iterations),
            "invalid iteration budget"
        );
        ensure!(
            (1..=31_536_000).contains(&self.max_duration_secs),
            "invalid duration budget"
        );
        ensure!(
            (1..=1_048_576).contains(&self.storage_quota_mb),
            "invalid storage quota"
        );
        ensure!(
            (64..=16 * 1024 * 1024).contains(&self.map_size) && self.map_size.is_power_of_two(),
            "invalid coverage map size"
        );
        ensure!(
            (2..=16).contains(&self.calibration_runs),
            "calibration_runs must be 2..16"
        );
        ensure!(
            (1..=16).contains(&self.replay_runs),
            "replay_runs must be 1..16"
        );
        ensure!(self.minimize_runs <= 10000, "minimize_runs too large");
        ensure!(
            self.checkpoint_interval > 0,
            "checkpoint_interval must be positive"
        );
        ensure!(
            (1024..=1024 * 1024).contains(&self.log_limit),
            "invalid log_limit"
        );
        ensure!(
            self.args.len() <= 128
                && self
                    .args
                    .iter()
                    .all(|a| a.len() <= 4096 && !a.contains('\0')),
            "invalid target args"
        );
        ensure!(
            self.dictionary.len() <= 1024
                && self
                    .dictionary
                    .iter()
                    .all(|x| x.len() <= self.max_input_size),
            "invalid dictionary"
        );
        ensure!(
            self.reject_exit_codes
                .iter()
                .all(|x| (1..=125).contains(x) && ![86, 87, 88].contains(x)),
            "reserved or invalid rejection code"
        );
        if self.adapter == Adapter::File {
            ensure!(
                self.args.iter().filter(|a| a.as_str() == "@@").count() == 1,
                "file adapter requires exactly one @@ argument"
            );
        } else if self.args.iter().any(|a| a == "@@") {
            bail!("@@ requires file adapter");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Build {
    pub schema_version: u32,
    pub digest: String,
    pub compiler: String,
    pub flags: Vec<String>,
    pub platform: String,
    pub abi: u32,
    pub runtime_digest: String,
    pub runner_digest: String,
    pub source_digest: String,
    pub sanitizer: Sanitizer,
    pub harness: bool,
}
impl Build {
    /// Feature namespace includes the launcher and build provenance, not only target bytes.
    pub fn identity(&self) -> Result<String> {
        Ok(crate::store::digest(&serde_json::to_vec(self)?))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum Outcome {
    Normal,
    Rejected(i32),
    Signal(i32),
    Sanitizer(String),
    Timeout,
    MemoryLimit,
    SandboxDenied,
    Exit(i32),
    Cancelled,
    Infrastructure(String),
}
impl Outcome {
    pub fn is_finding(&self) -> bool {
        matches!(self, Self::Signal(_) | Self::Sanitizer(_) | Self::Timeout)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Execution {
    pub run_id: u64,
    pub outcome: Outcome,
    pub elapsed_us: u64,
    pub features: BTreeSet<u32>,
    pub coverage_valid: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub logs_truncated: bool,
}
