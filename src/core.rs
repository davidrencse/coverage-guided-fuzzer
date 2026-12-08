use crate::{
    executor::SpawnExecutor,
    feedback::Feedback,
    model::{Execution, Manifest, Outcome},
    mutation::{Mutation, Mutator},
    scheduler::Scheduler,
    store::{Store, digest, import_seeds},
    triage::{Oracle, Reduction, reduce, signature},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub trait Backend {
    fn execute(&mut self, bytes: &[u8], run_id: u64, cancel: &AtomicBool) -> Result<Execution>;
}
impl Backend for SpawnExecutor {
    fn execute(&mut self, bytes: &[u8], run_id: u64, cancel: &AtomicBool) -> Result<Execution> {
        self.run(bytes, run_id, cancel)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub status: String,
    pub state: State,
    pub confirmed_findings: usize,
    pub flaky_findings: usize,
    pub pending_findings: usize,
    /// Distinct defects (signatures) with at least one confirmed record.
    #[serde(default)]
    pub confirmed_groups: usize,
    pub error: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct State {
    pub schema_version: u32,
    pub build_id: String,
    pub config_digest: String,
    pub stats: Stats,
    pub feedback: Feedback,
    pub rng_state: u64,
    pub seeds: Vec<Seed>,
    pub scheduler: Scheduler,
    pub initialized: bool,
    pub bootstrap_inputs: Vec<String>,
    pub bootstrap_cursor: usize,
    pub elapsed_ms: u64,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Stats {
    pub executions_total: u64,
    pub mutation_iterations: u64,
    pub target_elapsed_us: u64,
    pub last_novelty_execution: u64,
    pub outcomes: BTreeMap<String, u64>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Seed {
    pub blob: String,
    pub features: BTreeSet<u32>,
    pub parent: Option<String>,
    pub mutation: String,
    pub rng_state: u64,
    pub iteration: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
    pub schema_version: u32,
    pub id: String,
    pub signature: String,
    pub build_id: String,
    pub original: String,
    pub minimized: Option<String>,
    pub status: String,
    pub occurrences: u64,
    pub timestamp_unix: u64,
    pub execution: Execution,
    pub observations: Vec<Outcome>,
    pub parent: Option<String>,
    pub mutation: String,
    pub rng_state: u64,
}

pub fn config_identity(config: &Manifest) -> Result<String> {
    let mut identity = config.clone();
    // Operators may extend only total budgets when resuming, without changing target semantics.
    identity.max_iterations = 1;
    identity.max_duration_secs = 1;
    identity.storage_quota_mb = 1;
    Ok(digest(&serde_json::to_vec(&identity)?))
}

pub fn run(config: &Manifest, resume: bool, cancel: &AtomicBool) -> Result<Report> {
    let backend = SpawnExecutor::new(config)?;
    let build: crate::model::Build = serde_json::from_slice(&crate::store::read_bounded(
        &config.build_metadata,
        1024 * 1024,
    )?)?;
    run_with_backend(config, &build.identity()?, backend, resume, cancel)
}

pub fn run_with_backend<B: Backend>(
    config: &Manifest,
    build: &str,
    backend: B,
    resume: bool,
    cancel: &AtomicBool,
) -> Result<Report> {
    config.validate()?;
    let store = Store::open(&config.output, config.storage_quota_mb * 1024 * 1024)?;
    let restored = store.restore::<State>()?;
    ensure!(
        resume || restored.is_none(),
        "campaign already exists; use resume"
    );
    ensure!(!resume || restored.is_some(), "no checkpoint to resume");
    if !resume {
        ensure!(
            !store.root.join("manifest.json").exists(),
            "uncheckpointed campaign exists; inspect before recovery"
        );
    }
    let identity = config_identity(config)?;
    let (sequence, state) = if let Some((sequence, state)) = restored {
        ensure!(
            state.schema_version == 1 && state.build_id == build && state.config_digest == identity,
            "campaign/build identity mismatch"
        );
        for seed in &state.seeds {
            ensure!(
                store.blob(&seed.blob)?.len() <= config.max_input_size,
                "oversized persisted seed"
            );
        }
        (sequence, state)
    } else {
        (
            0,
            State {
                schema_version: 1,
                build_id: build.into(),
                config_digest: identity,
                stats: Stats::default(),
                feedback: Feedback::default(),
                rng_state: config.random_seed,
                seeds: vec![],
                scheduler: Scheduler::default(),
                initialized: false,
                bootstrap_inputs: vec![],
                bootstrap_cursor: 0,
                elapsed_ms: 0,
            },
        )
    };
    store.write_record("manifest.json", config)?;
    let prior_ms = state.elapsed_ms;
    let mut worker = Worker {
        config,
        store,
        mutator: Mutator::new(state.rng_state),
        state,
        sequence,
        backend,
        cancel,
        start: Instant::now(),
        prior_ms,
    };
    worker.checkpoint("running", None)?;
    let result = worker.search();
    let error = result.as_ref().err().map(|e| format!("{e:#}"));
    let status = if error.is_some() {
        "failed"
    } else if cancel.load(Ordering::Relaxed) {
        "cancelled"
    } else {
        "completed"
    };
    let report = worker.checkpoint(status, error)?;
    result?;
    Ok(report)
}

struct Worker<'a, B> {
    config: &'a Manifest,
    store: Store,
    state: State,
    mutator: Mutator,
    sequence: u64,
    backend: B,
    cancel: &'a AtomicBool,
    start: Instant,
    prior_ms: u64,
}

impl<B: Backend> Worker<'_, B> {
    fn budget(&self) -> bool {
        !self.cancel.load(Ordering::Relaxed)
            && self.state.stats.executions_total < self.config.max_iterations
            && Duration::from_millis(self.prior_ms) + self.start.elapsed()
                < Duration::from_secs(self.config.max_duration_secs)
    }
    fn execute(&mut self, bytes: &[u8]) -> Result<Option<Execution>> {
        if !self.budget() {
            return Ok(None);
        }
        self.state.stats.executions_total += 1;
        let id = self.state.stats.executions_total;
        let execution = self.backend.execute(bytes, id, self.cancel)?;
        ensure!(execution.run_id == id, "executor returned the wrong run ID");
        self.state.stats.target_elapsed_us = self
            .state
            .stats
            .target_elapsed_us
            .saturating_add(execution.elapsed_us);
        let kind = match execution.outcome {
            Outcome::Normal => "normal",
            Outcome::Rejected(_) => "rejected",
            Outcome::Signal(_) => "signal",
            Outcome::Sanitizer(_) => "sanitizer",
            Outcome::Timeout => "timeout",
            Outcome::MemoryLimit => "memory_limit",
            Outcome::SandboxDenied => "sandbox_denied",
            Outcome::Exit(_) => "exit",
            Outcome::Cancelled => "cancelled",
            Outcome::Infrastructure(_) => "infrastructure",
        };
        *self.state.stats.outcomes.entry(kind.into()).or_default() += 1;
        if let Outcome::Infrastructure(ref error) = execution.outcome {
            bail!("executor infrastructure failure: {error}");
        }
        Ok(Some(execution))
    }
    fn search(&mut self) -> Result<()> {
        // Recover acknowledged observations whose triage was interrupted.
        for mut finding in findings(&self.store)? {
            self.store.blob(&finding.original)?;
            if let Some(ref minimized) = finding.minimized {
                self.store.blob(minimized)?;
            }
            ensure!(
                finding.build_id == self.state.build_id,
                "foreign finding in campaign"
            );
            if finding.status == "pending" && self.budget() {
                let bytes = self.store.blob(&finding.original)?;
                self.confirm(&mut finding, &bytes)?;
            }
        }
        if !self.state.initialized {
            if self.state.bootstrap_inputs.is_empty() {
                for bytes in import_seeds(&self.config.seed_directory, self.config.max_input_size)?
                {
                    self.state
                        .bootstrap_inputs
                        .push(self.store.put_blob(&bytes)?);
                }
                self.checkpoint("running", None)?;
            }
            while self.state.bootstrap_cursor < self.state.bootstrap_inputs.len() && self.budget() {
                let seed = self
                    .store
                    .blob(&self.state.bootstrap_inputs[self.state.bootstrap_cursor])?;
                if !self.consider(&seed, None, "import", self.mutator.state())? {
                    break;
                }
                self.state.bootstrap_cursor += 1;
            }
            self.state.initialized =
                self.state.bootstrap_cursor == self.state.bootstrap_inputs.len();
            self.checkpoint("running", None)?;
        }
        if self.store.root.join("imports.json").exists() {
            let mut pending: Vec<String> = self.store.read_record("imports.json")?;
            while !pending.is_empty() && self.budget() {
                let bytes = self.store.blob(&pending[0])?;
                if !self.consider(&bytes, None, "import", self.mutator.state())? {
                    break;
                }
                // Commit corpus/feedback before acknowledging removal from the durable input queue.
                self.checkpoint("running", None)?;
                pending.remove(0);
                self.store.write_record("imports.json", &pending)?;
            }
        }
        ensure!(
            !self.state.seeds.is_empty() || !self.budget(),
            "no stable runnable seeds; stage a valid seed with corpus import"
        );
        let dictionary: Vec<_> = self
            .config
            .dictionary
            .iter()
            .map(|x| x.as_bytes().to_vec())
            .collect();
        while self.budget() && !self.state.seeds.is_empty() {
            let index = self.state.scheduler.next(self.state.seeds.len()).unwrap();
            let parent = self.state.seeds[index].blob.clone();
            let bytes = self.store.blob(&parent)?;
            let other = self
                .store
                .blob(&self.state.seeds[(index + 1) % self.state.seeds.len()].blob)?;
            let Mutation {
                bytes,
                family,
                rng_state,
            } = self
                .mutator
                .mutate(&bytes, &other, self.config.max_input_size, &dictionary);
            self.state.stats.mutation_iterations += 1;
            self.consider(&bytes, Some(parent), &family, rng_state)?;
            if self
                .state
                .stats
                .mutation_iterations
                .is_multiple_of(self.config.checkpoint_interval)
            {
                self.checkpoint("running", None)?;
            }
        }
        Ok(())
    }
    fn consider(
        &mut self,
        bytes: &[u8],
        parent: Option<String>,
        family: &str,
        rng_state: u64,
    ) -> Result<bool> {
        let Some(first) = self.execute(bytes)? else {
            return Ok(false);
        };
        if first.outcome.is_finding() {
            self.observe(bytes, first, parent, family, rng_state)?;
            return Ok(true);
        }
        if !first.coverage_valid {
            return Ok(first.outcome != Outcome::Cancelled);
        }
        if self.state.feedback.novelty(&first.features).is_empty() && !self.state.seeds.is_empty() {
            return Ok(true);
        }
        let mut samples = vec![first.features];
        for _ in 1..self.config.calibration_runs {
            let Some(next) = self.execute(bytes)? else {
                return Ok(false);
            };
            if next.outcome.is_finding() {
                self.observe(bytes, next, parent, family, rng_state)?;
                return Ok(true);
            }
            if !next.coverage_valid {
                return Ok(next.outcome != Outcome::Cancelled);
            }
            samples.push(next.features);
        }
        let stable = self.state.feedback.calibrate(&samples);
        if self.state.feedback.novelty(&stable).is_empty() && !self.state.seeds.is_empty() {
            return Ok(true);
        }
        let blob = self.store.put_blob(bytes)?;
        if self.state.seeds.iter().any(|s| s.blob == blob) {
            return Ok(true);
        }
        self.state.seeds.push(Seed {
            blob,
            features: stable.clone(),
            parent,
            mutation: family.into(),
            rng_state,
            iteration: self.state.stats.mutation_iterations,
        });
        self.state.feedback.commit(&stable);
        self.state.stats.last_novelty_execution = self.state.stats.executions_total;
        Ok(true)
    }
    fn observe(
        &mut self,
        bytes: &[u8],
        execution: Execution,
        parent: Option<String>,
        family: &str,
        rng_state: u64,
    ) -> Result<()> {
        let original = self.store.put_blob(bytes)?;
        let signature = signature(&self.state.build_id, &execution.outcome, &execution.stderr);
        let id = digest(format!("{}:{signature}:{original}", self.state.build_id).as_bytes());
        let record = format!("findings/{id}.json");
        if self.store.root.join(&record).exists() {
            let mut finding: Finding = self.store.read_record(&record)?;
            finding.occurrences = finding.occurrences.saturating_add(1);
            self.store.write_record(&record, &finding)?;
            return Ok(());
        }
        let mut finding = Finding {
            schema_version: 1,
            id,
            signature,
            build_id: self.state.build_id.clone(),
            original,
            minimized: None,
            status: "pending".into(),
            occurrences: 1,
            timestamp_unix: SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
            execution,
            observations: vec![],
            parent,
            mutation: family.into(),
            rng_state,
        };
        // Blob + pending evidence are durable before replay, independently of corpus novelty.
        self.store.write_record(&record, &finding)?;
        self.confirm(&mut finding, bytes)
    }
    fn confirm(&mut self, finding: &mut Finding, bytes: &[u8]) -> Result<()> {
        finding.observations.clear();
        // Every replay is recorded as evidence. Timeouts tolerate a minority of
        // non-reproducing replays (host load); all other findings must always match.
        let oracle = Oracle::confirmation(&finding.execution.outcome, self.config.replay_runs);
        let mut mismatches = 0;
        for _ in 0..self.config.replay_runs {
            let Some(result) = self.execute(bytes)? else {
                break;
            };
            if result.outcome == Outcome::Cancelled {
                break;
            }
            finding.observations.push(result.outcome.clone());
            if signature(&self.state.build_id, &result.outcome, &result.stderr) != finding.signature
            {
                mismatches += 1;
            }
        }
        if mismatches > oracle.attempts - oracle.required {
            finding.status = "flaky".into();
        } else if finding.observations.len() == self.config.replay_runs {
            finding.status = "confirmed".into();
        }
        if finding.status == "confirmed" && self.config.minimize_runs > 0 {
            let build_id = self.state.build_id.clone();
            let expected = finding.signature.clone();
            let reduction = reduce(
                bytes,
                &finding.execution.outcome,
                self.config.minimize_runs,
                self.config.replay_runs,
                |candidate| {
                    Ok(self.execute(candidate)?.and_then(|result| {
                        (result.outcome != Outcome::Cancelled).then(|| {
                            signature(&build_id, &result.outcome, &result.stderr) == expected
                        })
                    }))
                },
            )?;
            if let Reduction::Verified(minimized) = reduction {
                finding.minimized = Some(self.store.put_blob(&minimized)?);
            }
        }
        self.store
            .write_record(&format!("findings/{}.json", finding.id), finding)
    }
    fn checkpoint(&mut self, status: &str, error: Option<String>) -> Result<Report> {
        self.state.rng_state = self.mutator.state();
        self.state.elapsed_ms = self
            .prior_ms
            .saturating_add(self.start.elapsed().as_millis().min(u64::MAX as u128) as u64);
        self.sequence = self
            .sequence
            .checked_add(1)
            .context("checkpoint sequence overflow")?;
        self.store.checkpoint(self.sequence, &self.state)?;
        let findings = findings(&self.store)?;
        let report = Report {
            status: status.into(),
            state: self.state.clone(),
            confirmed_findings: findings.iter().filter(|f| f.status == "confirmed").count(),
            flaky_findings: findings.iter().filter(|f| f.status == "flaky").count(),
            pending_findings: findings.iter().filter(|f| f.status == "pending").count(),
            confirmed_groups: crate::grouping::confirmed_groups(&findings),
            error,
        };
        self.store.write_record("status.json", &report)?;
        Ok(report)
    }
}

pub fn findings(store: &Store) -> Result<Vec<Finding>> {
    let mut paths =
        std::fs::read_dir(store.root.join("findings"))?.collect::<std::io::Result<Vec<_>>>()?;
    paths.sort_by_key(|e| e.file_name());
    let mut result = Vec::new();
    for path in paths {
        let name = path.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".json") {
            continue;
        }
        let finding: Finding = store.read_record(&format!("findings/{name}"))?;
        ensure!(
            finding.schema_version == 1 && name == format!("{}.json", finding.id),
            "invalid finding identity"
        );
        result.push(finding);
    }
    Ok(result)
}
