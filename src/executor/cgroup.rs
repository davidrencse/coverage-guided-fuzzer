//! Delegated cgroup v2 leaf per execution; no writes to administrator-owned parents.
use crate::model::Manifest;
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File, OpenOptions},
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub(super) struct Cgroup {
    path: PathBuf,
    procs: File,
    finished: bool,
}
impl Cgroup {
    pub fn create(config: &Manifest) -> Result<Option<Self>> {
        let Some(root) = config.cgroup_root.as_ref() else {
            return Ok(None);
        };
        ensure!(
            !fs::symlink_metadata(root)?.file_type().is_symlink(),
            "cgroup_root is a symlink"
        );
        let root = root.canonicalize()?;
        ensure!(
            root.starts_with("/sys/fs/cgroup"),
            "cgroup_root must be under /sys/fs/cgroup"
        );
        let controllers = fs::read_to_string(root.join("cgroup.subtree_control"))
            .context("a delegated cgroup v2 subtree is required")?;
        for needed in ["memory", "pids", "cpu"] {
            ensure!(
                controllers.split_whitespace().any(|c| c == needed),
                "enable {needed} in delegated cgroup.subtree_control before launch"
            );
        }
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let pid = std::process::id();
        let start = start_ticks(pid).context("cannot read supervisor start time")?;
        let path = root.join(super::leaf_name(pid, start, nonce));
        fs::create_dir(&path).context("cannot create delegated cgroup")?;
        let setup = (|| -> Result<Self> {
            fs::write(
                path.join("memory.max"),
                (config.memory_mb * 1024 * 1024).to_string(),
            )?;
            fs::write(path.join("memory.swap.max"), "0")?;
            fs::write(path.join("memory.oom.group"), "1")?;
            fs::write(path.join("pids.max"), config.pid_limit.to_string())?;
            fs::write(path.join("cpu.max"), "100000 100000")?;
            ensure!(
                path.join("cgroup.kill").exists(),
                "kernel must support cgroup.kill"
            );
            let procs = OpenOptions::new()
                .write(true)
                .open(path.join("cgroup.procs"))?;
            Ok(Self {
                path: path.clone(),
                procs,
                finished: false,
            })
        })();
        if setup.is_err() {
            let _ = fs::remove_dir(&path);
        }
        setup.map(Some)
    }
    pub fn join_fd(&self) -> i32 {
        self.procs.as_raw_fd()
    }
    pub fn finish(&mut self) -> Result<bool> {
        let events = fs::read_to_string(self.path.join("memory.events"))?;
        let oom = events.lines().any(|line| {
            line.strip_prefix("oom_kill ")
                .and_then(|s| s.parse::<u64>().ok())
                .is_some_and(|n| n > 0)
        });
        fs::write(self.path.join("cgroup.kill"), "1").context("cannot kill execution cgroup")?;
        let deadline = Instant::now() + Duration::from_secs(2);
        while fs::read_to_string(self.path.join("cgroup.events"))?
            .lines()
            .any(|l| l == "populated 1")
        {
            ensure!(
                Instant::now() < deadline,
                "execution cgroup did not drain; refusing next run"
            );
            thread::sleep(Duration::from_millis(2));
        }
        fs::remove_dir(&self.path).context("cannot remove drained execution cgroup")?;
        self.finished = true;
        Ok(oom)
    }
}
impl Drop for Cgroup {
    fn drop(&mut self) {
        if !self.finished {
            let _ = fs::write(self.path.join("cgroup.kill"), "1");
            let _ = fs::remove_dir(&self.path);
        }
    }
}

pub(super) fn probe(config: &Manifest) -> Result<()> {
    if let Some(root) = config.cgroup_root.as_ref() {
        let reaped = reap_abandoned(root)?;
        if reaped > 0 {
            eprintln!(
                "removed {reaped} abandoned execution cgroup(s) from {}",
                root.display()
            );
        }
    }
    if let Some(mut cgroup) = Cgroup::create(config)? {
        cgroup.finish()?;
    }
    Ok(())
}

fn start_ticks(pid: u32) -> Option<u64> {
    super::proc_start_ticks(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

/// Kills, drains and removes execution leaves whose supervisor no longer exists,
/// such as after the supervisor was killed with SIGKILL. Leaves owned by live
/// supervisors (including concurrent campaigns sharing the root) are left alone.
/// Fails closed: a leaf that cannot be drained stops the launch.
pub(super) fn reap_abandoned(root: &Path) -> Result<usize> {
    ensure!(
        !fs::symlink_metadata(root)?.file_type().is_symlink(),
        "cgroup_root is a symlink"
    );
    let mut reaped = 0;
    for entry in fs::read_dir(root).context("cannot list delegated cgroup")? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.file_type()?.is_dir() || !super::leaf_is_abandoned(&name, start_ticks) {
            continue;
        }
        let leaf = entry.path();
        // The leaf may already be gone if another supervisor reaped it concurrently.
        if fs::write(leaf.join("cgroup.kill"), "1").is_err() && !leaf.exists() {
            continue;
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        while fs::read_to_string(leaf.join("cgroup.events"))
            .map(|events| events.lines().any(|l| l == "populated 1"))
            .unwrap_or(false)
        {
            ensure!(
                Instant::now() < deadline,
                "abandoned execution cgroup {} did not drain; refusing launch",
                leaf.display()
            );
            thread::sleep(Duration::from_millis(2));
        }
        match fs::remove_dir(&leaf) {
            Ok(()) => reaped += 1,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(e).with_context(|| {
                    format!(
                        "cannot remove abandoned execution cgroup {}",
                        leaf.display()
                    )
                });
            }
        }
    }
    Ok(reaped)
}
