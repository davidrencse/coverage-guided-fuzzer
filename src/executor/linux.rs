use super::{decode_coverage, decode_wait_status};
use crate::{
    model::*,
    store::{digest, read_bounded},
};
use anyhow::{Context, Result, bail, ensure};
use std::collections::BTreeSet;
use std::{
    fs,
    io::Read,
    os::{
        fd::AsRawFd,
        unix::{net::UnixStream, process::CommandExt},
    },
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub struct SpawnExecutor {
    config: Manifest,
    target: PathBuf,
    runner: PathBuf,
    _image: tempfile::TempDir,
}

impl SpawnExecutor {
    pub fn new(config: &Manifest) -> Result<Self> {
        config.validate()?;
        ensure!(
            config.sanitizer != Sanitizer::Address || config.cgroup_root.is_some(),
            "ASan execution requires a delegated cgroup for physical memory limits"
        );
        super::cgroup::probe(config)?;
        ensure!(
            std::env::consts::ARCH == "x86_64",
            "only Linux x86-64 execution is supported"
        );
        let build: Build =
            serde_json::from_slice(&read_bounded(&config.build_metadata, 1024 * 1024)?)?;
        ensure!(
            build.schema_version == 1 && build.abi == ABI && build.platform == "linux-x86_64",
            "incompatible target build"
        );
        ensure!(
            build.sanitizer == config.sanitizer,
            "sanitizer profile differs from build"
        );
        ensure!(
            build.harness == (config.adapter == Adapter::Harness),
            "adapter differs from build"
        );
        let binary = read_bounded(&config.target, 512 * 1024 * 1024)?;
        ensure!(digest(&binary) == build.digest, "target digest changed");
        let runner_path = config.target.with_file_name(format!(
            "{}.runner",
            config
                .target
                .file_name()
                .context("missing target filename")?
                .to_string_lossy()
        ));
        let runner_bytes = read_bounded(&runner_path, 16 * 1024 * 1024)?;
        ensure!(
            digest(&runner_bytes) == build.runner_digest,
            "trusted launcher digest changed"
        );
        ensure!(
            binary.starts_with(b"\x7fELF\x02\x01") && binary.get(18..20) == Some(&[62, 0]),
            "target is not Linux x86-64 ELF"
        );
        if config.isolation == Isolation::Namespace {
            ensure!(
                unsafe { libc::geteuid() } != 0,
                "namespace campaigns must run as an unprivileged user"
            );
            let status = Command::new("bwrap")
                .args([
                    "--unshare-all",
                    "--die-with-parent",
                    "--ro-bind",
                    "/usr",
                    "/usr",
                    "--symlink",
                    "usr/lib",
                    "/lib",
                    "--symlink",
                    "usr/lib64",
                    "/lib64",
                    "--",
                    "/usr/bin/true",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .output()
                .context("bubblewrap is required; no isolation fallback")?;
            ensure!(
                status.status.success(),
                "namespace isolation probe failed: {}",
                String::from_utf8_lossy(&status.stderr)
            );
        }
        let image = tempfile::tempdir()?;
        let target = image.path().join("target");
        let runner = image.path().join("runner");
        fs::write(&target, binary)?;
        fs::write(&runner, runner_bytes)?;
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&target, fs::Permissions::from_mode(0o500))?;
            fs::set_permissions(&runner, fs::Permissions::from_mode(0o500))?;
        }
        Ok(Self {
            config: config.clone(),
            target,
            runner,
            _image: image,
        })
    }

    pub fn run(&mut self, bytes: &[u8], run_id: u64, cancel: &AtomicBool) -> Result<Execution> {
        ensure!(
            bytes.len() <= self.config.max_input_size,
            "candidate exceeds input limit"
        );
        let scratch = tempfile::tempdir()?;
        let mut cgroup = super::cgroup::Cgroup::create(&self.config)?;
        let cgroup_fd = cgroup.as_ref().map(|g| g.join_fd());
        fs::write(scratch.path().join("input"), bytes)?;
        let mut region = vec![0; HEADER_SIZE + self.config.map_size];
        region[0..4].copy_from_slice(&MAGIC.to_le_bytes());
        region[4..8].copy_from_slice(&ABI.to_le_bytes());
        region[8..12].copy_from_slice(&(self.config.map_size as u32).to_le_bytes());
        region[16..24].copy_from_slice(&run_id.to_le_bytes());
        let coverage_path = scratch.path().join("coverage");
        fs::write(&coverage_path, &region)?;
        let isolated = self.config.isolation == Isolation::Namespace;
        let seccomp = if isolated {
            Some(super::seccomp::policy_file()?)
        } else {
            None
        };
        let seccomp_fd = seccomp.as_ref().map(|f| f.as_file().as_raw_fd());
        let input_path = if isolated {
            PathBuf::from("/work/input")
        } else {
            scratch.path().join("input")
        };
        let mut command = if isolated {
            let mut cmd = Command::new("bwrap");
            cmd.args([
                "--unshare-all",
                "--unshare-user",
                "--die-with-parent",
                "--new-session",
                "--cap-drop",
                "ALL",
                "--ro-bind",
                "/usr",
                "/usr",
            ]);
            for path in ["/lib", "/lib64"] {
                if std::path::Path::new(path).exists() {
                    cmd.args(["--ro-bind", path, path]);
                }
            }
            cmd.args([
                "--proc",
                "/proc",
                "--dev",
                "/dev",
                "--size",
                "1048576",
                "--tmpfs",
                "/tmp",
                "--dir",
                "/work",
                "--ro-bind",
            ])
            .arg(scratch.path())
            .arg("/work");
            cmd.arg("--bind").arg(&coverage_path).arg("/work/coverage");
            if let Some(fd) = seccomp_fd {
                cmd.arg("--seccomp").arg(fd.to_string());
            }
            cmd.arg("--ro-bind").arg(&self.runner).arg("/runner");
            cmd.arg("--ro-bind").arg(&self.target).arg("/target").args([
                "--chdir",
                "/work",
                "--",
                "/runner",
                "/target",
                "/work/input",
            ]);
            cmd
        } else {
            let mut cmd = Command::new(&self.runner);
            cmd.arg(&self.target).arg(scratch.path().join("input"));
            cmd.current_dir(scratch.path());
            cmd
        };
        command
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LANG", "C")
            .env("TZ", "UTC");
        command.env(
            "CGF_COVERAGE",
            if isolated {
                PathBuf::from("/work/coverage")
            } else {
                coverage_path.clone()
            },
        );
        command.env(
            "ASAN_OPTIONS",
            "abort_on_error=1:detect_leaks=0:symbolize=1:allocator_may_return_null=1",
        );
        command.env("UBSAN_OPTIONS", "halt_on_error=1:print_stacktrace=1");
        command.env("CGF_RUN_ID", run_id.to_string());
        if cgroup.is_none() {
            command.env("CGF_NO_PROCESSES", "1");
        }
        command.arg(if self.config.adapter == Adapter::File {
            "0"
        } else {
            "1"
        });
        for arg in &self.config.args {
            command.arg(if arg == "@@" {
                input_path.as_os_str()
            } else {
                std::ffi::OsStr::new(arg)
            });
        }
        let (mut terminal_channel, child_channel) = UnixStream::pair()?;
        terminal_channel.set_nonblocking(true)?;
        let child_fd: std::os::fd::OwnedFd = child_channel.into();
        command.stdin(Stdio::from(child_fd));
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let memory = self.config.memory_mb * 1024 * 1024;
        let cpu_secs = (self.config.timeout_ms / 1000 + 2) as libc::rlim_t;
        let file_size = (self
            .config
            .max_input_size
            .max(self.config.map_size + HEADER_SIZE)
            .max(self.config.log_limit) as u64)
            .max(1024 * 1024);
        // A delegated cgroup bounds physical memory and reports OOM kills as
        // MemoryLimit. RLIMIT_AS would fail allocations first (virtual size always
        // exceeds resident size), hiding that classification, and is incompatible
        // with ASan's address-space reservation. Without a cgroup it is the only bound.
        let limit_address_space =
            cgroup_fd.is_none() && self.config.sanitizer != Sanitizer::Address;
        // SAFETY: after fork, only async-signal-safe libc calls with stack-owned data.
        unsafe {
            command.pre_exec(move || {
                if let Some(fd) = seccomp_fd {
                    let flags = libc::fcntl(fd, libc::F_GETFD);
                    if flags < 0 || libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                if let Some(fd) = cgroup_fd
                    && libc::write(fd, b"0".as_ptr().cast(), 1) != 1
                {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::setsid() < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                for (resource, value) in [
                    (libc::RLIMIT_CORE, 0),
                    (libc::RLIMIT_CPU, cpu_secs),
                    (libc::RLIMIT_FSIZE, file_size),
                    (libc::RLIMIT_NOFILE, 64),
                ] {
                    let limit = libc::rlimit {
                        rlim_cur: value,
                        rlim_max: value,
                    };
                    if libc::setrlimit(resource, &limit) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                if limit_address_space {
                    let limit = libc::rlimit {
                        rlim_cur: memory,
                        rlim_max: memory,
                    };
                    if libc::setrlimit(libc::RLIMIT_AS, &limit) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
        let start = Instant::now();
        let child = command.spawn().context("target launch failed")?;
        let mut guard = ChildGuard {
            child,
            killed: false,
        };
        let done = Arc::new(AtomicBool::new(false));
        let out = capture(
            guard.child.stdout.take().unwrap(),
            self.config.log_limit,
            done.clone(),
        )?;
        let err = capture(
            guard.child.stderr.take().unwrap(),
            self.config.log_limit,
            done.clone(),
        )?;
        let mut forced = None;
        let _status = loop {
            if exited_without_reaping(guard.child.id())? {
                guard.kill();
                break guard.child.wait()?;
            }
            if cancel.load(Ordering::Relaxed) {
                forced = Some(Outcome::Cancelled);
            } else if start.elapsed() >= Duration::from_millis(self.config.timeout_ms) {
                // A target that terminated after the exit check but before the
                // deadline check keeps its real status instead of a false Timeout.
                if exited_without_reaping(guard.child.id())? {
                    guard.kill();
                    break guard.child.wait()?;
                }
                forced = Some(Outcome::Timeout);
            }
            if forced.is_some() {
                guard.kill();
                break guard.child.wait()?;
            }
            thread::sleep(Duration::from_millis(1));
        };
        guard.kill(); // Includes surviving children in process mode; PID namespace also drains descendants.
        let oom = if let Some(group) = &mut cgroup {
            group.finish()?
        } else {
            false
        };
        done.store(true, Ordering::Release);
        let (stdout, out_truncated) = out
            .join()
            .map_err(|_| anyhow::anyhow!("stdout collector failed"))??;
        let (stderr, err_truncated) = err
            .join()
            .map_err(|_| anyhow::anyhow!("stderr collector failed"))??;
        let text = String::from_utf8_lossy(&stderr);
        let mut packet = Vec::with_capacity(25);
        match (&mut terminal_channel).take(25).read_to_end(&mut packet) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e.into()),
        }
        let outcome = if forced == Some(Outcome::Cancelled) {
            Outcome::Cancelled
        } else if oom {
            Outcome::MemoryLimit
        } else if let Some(outcome) = forced {
            outcome
        } else if let Some(line) = text
            .lines()
            .find(|l| l.contains("ERROR: AddressSanitizer:") || l.contains("runtime error:"))
        {
            Outcome::Sanitizer(crate::triage::sanitizer_category(line))
        } else {
            decode_wait_status(&packet, run_id, &self.config.reject_exit_codes)
                .unwrap_or_else(|e| Outcome::Infrastructure(e.to_string()))
        };
        let region = read_bounded(&coverage_path, (HEADER_SIZE + self.config.map_size) as u64)?;
        let decoded = decode_coverage(&region, self.config.map_size, run_id);
        let mut result = Execution {
            run_id,
            outcome,
            elapsed_us: start.elapsed().as_micros().min(u64::MAX as u128) as u64,
            features: BTreeSet::new(),
            coverage_valid: false,
            stdout,
            stderr,
            logs_truncated: out_truncated || err_truncated,
        };
        match decoded {
            Ok(features) => {
                if matches!(result.outcome, Outcome::Normal | Outcome::Rejected(_)) {
                    result.features = features;
                    result.coverage_valid = true;
                }
            }
            Err(error) => {
                // A crash, sanitizer report or deadline can occur before the coverage
                // runtime initializes (for example, a slow exec or loader under host
                // load). The outcome is still factual, and its coverage is discarded.
                // Repeated replays decide whether a pre-initialization timeout is real.
                // Only a run that *completed* without a valid handshake indicates a
                // broken runtime. (Runtime setup failures also exit 86, which decodes
                // to Infrastructure on its own.)
                if !result.outcome.is_finding()
                    && !matches!(
                        result.outcome,
                        Outcome::Cancelled | Outcome::MemoryLimit | Outcome::SandboxDenied
                    )
                {
                    result.outcome = Outcome::Infrastructure(error.to_string());
                }
            }
        }
        Ok(result)
    }
}

struct ChildGuard {
    child: std::process::Child,
    killed: bool,
}
impl ChildGuard {
    fn kill(&mut self) {
        if self.killed {
            return;
        }
        self.killed = true;
        // SAFETY: child is session leader; a negative PID addresses its process group.
        unsafe {
            libc::kill(-(self.child.id() as i32), libc::SIGKILL);
        }
        let _ = self.child.kill();
    }
}
impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.kill();
        let _ = self.child.wait();
    }
}

fn exited_without_reaping(pid: u32) -> Result<bool> {
    // SAFETY: zeroed siginfo_t is valid output storage; WNOWAIT keeps the PID reserved for cleanup.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let rc = libc::waitid(
            libc::P_PID,
            pid,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        );
        if rc < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                return Ok(false);
            }
            return Err(error.into());
        }
        Ok(info.si_pid() != 0)
    }
}

type CapturedLog = thread::JoinHandle<Result<(Vec<u8>, bool)>>;
fn capture<T: Read + AsRawFd + Send + 'static>(
    mut pipe: T,
    limit: usize,
    done: Arc<AtomicBool>,
) -> Result<CapturedLog> {
    // SAFETY: descriptor is valid for the lifetime of the owned pipe.
    unsafe {
        let flags = libc::fcntl(pipe.as_raw_fd(), libc::F_GETFL);
        if flags < 0 || libc::fcntl(pipe.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            bail!("cannot make diagnostic pipe nonblocking");
        }
    }
    Ok(thread::spawn(move || {
        let mut output = Vec::new();
        let mut truncated = false;
        let mut buffer = [0; 4096];
        loop {
            match pipe.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    let keep = n.min(limit - output.len());
                    output.extend_from_slice(&buffer[..keep]);
                    truncated |= keep < n;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if done.load(Ordering::Acquire) {
                        break;
                    }
                    // Wake as soon as data arrives. Sleeping here stalled targets that
                    // write heavily (full pipe), turning output floods into false
                    // timeouts. The bounded wait lets the loop notice `done` even if
                    // a surviving descendant holds the pipe open.
                    let mut ready = libc::pollfd {
                        fd: pipe.as_raw_fd(),
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    // SAFETY: `ready` is a valid pollfd for the duration of the call.
                    unsafe { libc::poll(&mut ready, 1, 5) };
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Ok((output, truncated))
    }))
}
