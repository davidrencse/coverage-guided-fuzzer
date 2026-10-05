use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand, ValueEnum};
use fuzz_engine::{
    core::{self, Finding, Report},
    executor::SpawnExecutor,
    instrument::build_target,
    maintenance,
    model::{Build, Manifest, Sanitizer},
    store::{Store, read_bounded, valid_id},
    triage,
};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Parser)]
#[command(
    name = "fuzz",
    version,
    about = "Linux-first coverage-guided native fuzzing engine"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Compile one C/C++ translation unit with the ABI v1 coverage runtime.
    Build {
        #[arg(long)]
        source: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long, default_value = "clang")]
        compiler: String,
        #[arg(long, value_enum, default_value = "none")]
        sanitizer: SanitizerArg,
        #[arg(long)]
        harness: bool,
    },
    /// Start a new campaign. Existing campaign data is never overwritten.
    Run {
        #[arg(long)]
        manifest: PathBuf,
        #[arg(long)]
        iterations: Option<u64>,
        #[arg(long)]
        duration: Option<u64>,
    },
    /// Resume a committed campaign; budgets are cumulative and can be extended.
    Resume {
        #[arg(long)]
        campaign: PathBuf,
        #[arg(long)]
        iterations: Option<u64>,
        #[arg(long)]
        duration: Option<u64>,
        #[arg(long)]
        storage_quota_mb: Option<u64>,
    },
    /// Read the last committed status snapshot.
    Status {
        #[arg(long)]
        campaign: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// List findings grouped into distinct defects by signature.
    Findings {
        #[arg(long)]
        campaign: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Replay original or verified minimized bytes in fresh target processes.
    Replay {
        #[arg(long)]
        campaign: PathBuf,
        #[arg(long)]
        finding: String,
        #[arg(long)]
        minimized: bool,
    },
    /// Reduce a finding with a bounded number of executions and reconfirm it.
    Minimize {
        #[arg(long)]
        campaign: PathBuf,
        #[arg(long)]
        finding: String,
    },
    /// Verify, stage, compact or garbage-collect the campaign corpus.
    Corpus {
        #[command(subcommand)]
        command: CorpusCommands,
    },
    /// Export one finding and its reproduction manifest into a new directory.
    Export {
        #[arg(long)]
        campaign: PathBuf,
        #[arg(long)]
        finding: String,
        #[arg(long)]
        output: PathBuf,
    },
    /// Inspect platform and required execution tools.
    Doctor,
}

#[derive(Subcommand)]
enum CorpusCommands {
    /// Check every referenced seed and finding blob against its content ID.
    Verify {
        #[arg(long)]
        campaign: PathBuf,
    },
    /// Stage raw seeds for calibrated import on the next resume.
    Import {
        #[arg(long)]
        campaign: PathBuf,
        #[arg(long)]
        directory: PathBuf,
    },
    /// Keep a minimal seed subset that covers every stable feature; commits a new checkpoint.
    Compact {
        #[arg(long)]
        campaign: PathBuf,
        #[arg(long)]
        dry_run: bool,
    },
    /// Delete blobs that no retained checkpoint, finding or staged import references.
    Gc {
        #[arg(long)]
        campaign: PathBuf,
        #[arg(long)]
        dry_run: bool,
    },
}
#[derive(Clone, Copy, ValueEnum)]
enum SanitizerArg {
    None,
    Address,
    Undefined,
}
impl From<SanitizerArg> for Sanitizer {
    fn from(value: SanitizerArg) -> Self {
        match value {
            SanitizerArg::None => Self::None,
            SanitizerArg::Address => Self::Address,
            SanitizerArg::Undefined => Self::Undefined,
        }
    }
}
#[derive(Debug)]
struct InvalidConfiguration(String);
impl std::fmt::Display for InvalidConfiguration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for InvalidConfiguration {}

fn main() {
    let cli = Cli::parse();
    let cancel = Arc::new(AtomicBool::new(false));
    let handler_flag = cancel.clone();
    if let Err(error) = ctrlc::set_handler(move || handler_flag.store(true, Ordering::Relaxed)) {
        eprintln!("cannot install cancellation handler: {error}");
        std::process::exit(30);
    }
    let code = match dispatch(cli.command, &cancel) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("{error:#}");
            if error.downcast_ref::<InvalidConfiguration>().is_some() {
                20
            } else {
                30
            }
        }
    };
    std::process::exit(code);
}

fn print(value: &impl Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}
fn validate(config: &Manifest) -> Result<()> {
    config
        .validate()
        .map_err(|e| InvalidConfiguration(format!("invalid configuration: {e:#}")).into())
}
fn load_manifest(path: &Path) -> Result<Manifest> {
    Manifest::load(path)
        .map_err(|e| InvalidConfiguration(format!("invalid configuration: {e:#}")).into())
}
fn saved_config(path: &Path) -> Result<Manifest> {
    let config: Manifest =
        serde_json::from_slice(&read_bounded(&path.join("manifest.json"), 1024 * 1024)?)?;
    validate(&config)?;
    ensure!(
        config.output.canonicalize()? == path.canonicalize()?,
        "campaign location differs from saved manifest"
    );
    Ok(config)
}
fn store_for(config: &Manifest) -> Result<Store> {
    Store::open(&config.output, config.storage_quota_mb * 1024 * 1024)
}
fn load_finding(store: &Store, id: &str) -> Result<Finding> {
    ensure!(valid_id(id), "invalid finding ID");
    let finding: Finding = store.read_record(&format!("findings/{id}.json"))?;
    ensure!(
        finding.schema_version == 1 && finding.id == id,
        "finding schema/identity mismatch"
    );
    Ok(finding)
}

fn dispatch(command: Commands, cancel: &AtomicBool) -> Result<i32> {
    match command {
        Commands::Build {
            source,
            output,
            compiler,
            sanitizer,
            harness,
        } => {
            print(&build_target(
                &source,
                &output,
                &compiler,
                sanitizer.into(),
                harness,
            )?)?;
            Ok(0)
        }
        Commands::Run {
            manifest,
            iterations,
            duration,
        } => {
            let mut config = load_manifest(&manifest)?;
            if let Some(n) = iterations {
                config.max_iterations = n;
            }
            if let Some(n) = duration {
                config.max_duration_secs = n;
            }
            validate(&config)?;
            let report = core::run(&config, false, cancel)?;
            print(&report)?;
            Ok(report_code(&report))
        }
        Commands::Resume {
            campaign,
            iterations,
            duration,
            storage_quota_mb,
        } => {
            let mut config = saved_config(&campaign)?;
            if let Some(n) = iterations {
                config.max_iterations = n;
            }
            if let Some(n) = duration {
                config.max_duration_secs = n;
            }
            if let Some(n) = storage_quota_mb {
                ensure!(
                    n >= config.storage_quota_mb,
                    "resume may only increase the storage quota"
                );
                config.storage_quota_mb = n;
            }
            validate(&config)?;
            let report = core::run(&config, true, cancel)?;
            print(&report)?;
            Ok(report_code(&report))
        }
        Commands::Status { campaign, json } => {
            let report: Report = serde_json::from_slice(&read_bounded(
                &campaign.join("status.json"),
                64 * 1024 * 1024,
            )?)?;
            if json {
                print(&report)?;
            } else {
                println!(
                    "{}: {} executions, {} stable features, {} seeds, {} confirmed / {} flaky / {} pending findings in {} confirmed defect(s)",
                    report.status,
                    report.state.stats.executions_total,
                    report.state.feedback.seen.len(),
                    report.state.seeds.len(),
                    report.confirmed_findings,
                    report.flaky_findings,
                    report.pending_findings,
                    report.confirmed_groups
                );
            }
            Ok(0)
        }
        Commands::Findings { campaign, json } => {
            let config = saved_config(&campaign)?;
            let store = store_for(&config)?;
            let records = core::findings(&store)?;
            let mut sizes = std::collections::BTreeMap::new();
            for finding in &records {
                let blob = finding.minimized.as_ref().unwrap_or(&finding.original);
                sizes.insert(finding.id.clone(), store.blob(blob)?.len() as u64);
            }
            let groups = fuzz_engine::grouping::group_findings(&records, |f| sizes[&f.id]);
            if json {
                print(&groups)?;
            } else {
                println!(
                    "{} finding record(s) in {} group(s)",
                    records.len(),
                    groups.len()
                );
                for g in &groups {
                    println!(
                        "{:<9} {:<28} records={:<4} occurrences={:<5} representative={} ({} bytes)",
                        g.status,
                        format!("{:?}", g.outcome),
                        g.findings,
                        g.occurrences,
                        g.representative,
                        g.representative_size
                    );
                }
            }
            Ok(0)
        }
        Commands::Replay {
            campaign,
            finding,
            minimized,
        } => {
            let config = saved_config(&campaign)?;
            let store = store_for(&config)?;
            let finding = load_finding(&store, &finding)?;
            let build: Build =
                serde_json::from_slice(&read_bounded(&config.build_metadata, 1024 * 1024)?)?;
            ensure!(
                finding.build_id == build.identity()?,
                "finding belongs to another build"
            );
            let blob = if minimized {
                finding
                    .minimized
                    .as_ref()
                    .context("no verified minimized input")?
            } else {
                &finding.original
            };
            let bytes = store.blob(blob)?;
            let mut executor = SpawnExecutor::new(&config)?;
            let mut samples = Vec::new();
            let mut matches = 0;
            for id in 1..=config.replay_runs as u64 {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let result = executor.run(&bytes, id, cancel)?;
                matches += usize::from(
                    triage::signature(&finding.build_id, &result.outcome, &result.stderr)
                        == finding.signature,
                );
                samples.push(result);
            }
            let required =
                triage::Oracle::confirmation(&finding.execution.outcome, config.replay_runs)
                    .required;
            print(
                &serde_json::json!({"finding": finding.id, "matches": matches, "required": required, "runs": config.replay_runs, "samples": samples}),
            )?;
            Ok(if cancel.load(Ordering::Relaxed) {
                130
            } else if matches >= required {
                10
            } else {
                0
            })
        }
        Commands::Minimize { campaign, finding } => minimize_finding(&campaign, &finding, cancel),
        Commands::Corpus { command } => match command {
            CorpusCommands::Verify { campaign } => {
                let config = saved_config(&campaign)?;
                let store = store_for(&config)?;
                let (_, state) = store.restore::<core::State>()?.context("no checkpoint")?;
                for seed in &state.seeds {
                    store.blob(&seed.blob)?;
                }
                let findings = core::findings(&store)?;
                for finding in &findings {
                    store.blob(&finding.original)?;
                    if let Some(id) = &finding.minimized {
                        store.blob(id)?;
                    }
                }
                print(
                    &serde_json::json!({"verified_seeds":state.seeds.len(),"verified_findings": findings.len()}),
                )?;
                Ok(0)
            }
            CorpusCommands::Import {
                campaign,
                directory,
            } => {
                let config = saved_config(&campaign)?;
                let store = store_for(&config)?;
                let seeds = fuzz_engine::store::import_seeds(&directory, config.max_input_size)?;
                let mut pending: Vec<String> = if store.root.join("imports.json").exists() {
                    store.read_record("imports.json")?
                } else {
                    vec![]
                };
                for bytes in seeds {
                    let id = store.put_blob(&bytes)?;
                    if !pending.contains(&id) {
                        pending.push(id);
                    }
                }
                store.write_record("imports.json", &pending)?;
                print(
                    &serde_json::json!({"staged_inputs":pending.len(),"calibration":"next resume"}),
                )?;
                Ok(0)
            }
            CorpusCommands::Compact { campaign, dry_run } => {
                let config = saved_config(&campaign)?;
                let store = store_for(&config)?;
                print(&maintenance::compact(&store, dry_run)?)?;
                Ok(0)
            }
            CorpusCommands::Gc { campaign, dry_run } => {
                let config = saved_config(&campaign)?;
                let store = store_for(&config)?;
                print(&maintenance::collect_garbage(&store, dry_run)?)?;
                Ok(0)
            }
        },
        Commands::Export {
            campaign,
            finding,
            output,
        } => {
            let config = saved_config(&campaign)?;
            let store = store_for(&config)?;
            let finding = load_finding(&store, &finding)?;
            ensure!(!output.exists(), "export destination already exists");
            std::fs::create_dir_all(&output)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&output, std::fs::Permissions::from_mode(0o700))?;
            }
            std::fs::write(output.join("original.bin"), store.blob(&finding.original)?)?;
            if let Some(id) = &finding.minimized {
                std::fs::write(output.join("minimized.bin"), store.blob(id)?)?;
            }
            std::fs::write(
                output.join("finding.json"),
                serde_json::to_vec_pretty(&finding)?,
            )?;
            std::fs::write(
                output.join("campaign.json"),
                serde_json::to_vec_pretty(&config)?,
            )?;
            std::fs::write(
                output.join("build.json"),
                read_bounded(&config.build_metadata, 1024 * 1024)?,
            )?;
            std::fs::write(
                output.join("reproduce.argv.json"),
                serde_json::to_vec_pretty(&vec![
                    "fuzz".into(),
                    "replay".into(),
                    "--campaign".into(),
                    campaign.to_string_lossy().into_owned(),
                    "--finding".into(),
                    finding.id,
                ])?,
            )?;
            println!("{}", output.display());
            Ok(0)
        }
        Commands::Doctor => {
            let linux = cfg!(all(target_os = "linux", target_arch = "x86_64"));
            let clang = std::process::Command::new("clang")
                .arg("--version")
                .output()
                .ok()
                .is_some_and(|o| o.status.success());
            let bwrap = std::process::Command::new("bwrap")
                .arg("--version")
                .output()
                .ok()
                .is_some_and(|o| o.status.success());
            print(
                &serde_json::json!({"platform":std::env::consts::OS,"architecture":std::env::consts::ARCH,
                "linux_x86_64":linux,"clang":clang,"bubblewrap":bwrap,"abi":fuzz_engine::model::ABI,
                "note":"Tool presence is not sandbox validation. Campaign launch probes namespaces and fails closed."}),
            )?;
            Ok(if linux && clang && bwrap { 0 } else { 30 })
        }
    }
}
fn report_code(report: &Report) -> i32 {
    if report.status == "cancelled" {
        130
    } else if report.confirmed_findings > 0 {
        10
    } else {
        0
    }
}

fn minimize_finding(campaign: &Path, id: &str, cancel: &AtomicBool) -> Result<i32> {
    let config = saved_config(campaign)?;
    let store = store_for(&config)?;
    let mut finding = load_finding(&store, id)?;
    ensure!(
        finding.status == "confirmed",
        "only confirmed findings can be minimized"
    );
    let build: Build = serde_json::from_slice(&read_bounded(&config.build_metadata, 1024 * 1024)?)?;
    ensure!(
        finding.build_id == build.identity()?,
        "finding belongs to another build"
    );
    let original = store.blob(&finding.original)?;
    let mut executor = SpawnExecutor::new(&config)?;
    let mut run_id = 0u64;
    let reduction = triage::reduce(
        &original,
        &finding.execution.outcome,
        config.minimize_runs,
        config.replay_runs,
        |bytes| {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            run_id += 1;
            let result = executor.run(bytes, run_id, cancel)?;
            if result.outcome == fuzz_engine::model::Outcome::Cancelled {
                return Ok(None);
            }
            Ok(Some(
                triage::signature(&finding.build_id, &result.outcome, &result.stderr)
                    == finding.signature,
            ))
        },
    )?;
    if cancel.load(Ordering::Relaxed) {
        return Ok(130);
    }
    let minimized = match reduction {
        triage::Reduction::Verified(bytes) => bytes,
        triage::Reduction::Unverified => {
            anyhow::bail!("reconfirmation failed; preserving original finding")
        }
        triage::Reduction::Unchanged => {
            print(
                &serde_json::json!({"finding":finding.id,"original_size":original.len(),"minimized_size":null,"executions":run_id}),
            )?;
            return Ok(10);
        }
    };
    finding.minimized = Some(store.put_blob(&minimized)?);
    store.write_record(&format!("findings/{}.json", finding.id), &finding)?;
    print(
        &serde_json::json!({"finding":finding.id,"original_size":original.len(),"minimized_size":minimized.len(),"executions":run_id}),
    )?;
    Ok(10)
}
