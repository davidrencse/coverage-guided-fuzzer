use crate::{
    model::{ABI, Build, Sanitizer},
    store::{digest, read_bounded, sync_dir},
};
use anyhow::{Context, Result, ensure};
use std::path::Path;

pub fn build_target(
    source: &Path,
    output: &Path,
    compiler: &str,
    sanitizer: Sanitizer,
    harness: bool,
) -> Result<Build> {
    ensure!(
        cfg!(all(target_os = "linux", target_arch = "x86_64")),
        "instrumented builds require Linux x86-64"
    );
    let source = source.canonicalize()?;
    ensure!(
        !output.exists(),
        "build outputs are immutable; choose a new output path"
    );
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let parent = parent.canonicalize()?;
    let output = parent.join(output.file_name().context("missing build name")?);
    let metadata = output.with_file_name(format!(
        "{}.build.json",
        output.file_name().unwrap().to_string_lossy()
    ));
    ensure!(!metadata.exists(), "build metadata already exists");
    let version = std::process::Command::new(compiler)
        .arg("--version")
        .output()
        .context("cannot invoke Clang")?;
    ensure!(version.status.success(), "compiler version probe failed");
    let compiler_version = String::from_utf8_lossy(&version.stdout).to_string();
    ensure!(
        compiler_version.to_ascii_lowercase().contains("clang"),
        "Clang is required for trace-pc-guard"
    );
    let temp = tempfile::tempdir_in(&parent)?;
    let runtime = include_str!("../runtime/coverage.c");
    std::fs::write(temp.path().join("coverage.c"), runtime)?;
    let flags = vec![
        "-g".to_string(),
        "-O1".into(),
        "-fno-omit-frame-pointer".into(),
        "-fno-optimize-sibling-calls".into(),
    ];
    let sanitizer_flag = match sanitizer {
        Sanitizer::None => None,
        Sanitizer::Address => Some("-fsanitize=address"),
        Sanitizer::Undefined => Some("-fsanitize=undefined"),
    };
    let mut object = std::process::Command::new(compiler);
    object
        .args(&flags)
        .arg("-fsanitize-coverage=trace-pc-guard");
    if let Some(flag) = sanitizer_flag {
        object.arg(flag).arg("-fno-sanitize-recover=all");
    }
    object
        .arg("-c")
        .arg(&source)
        .arg("-o")
        .arg(temp.path().join("target.o"));
    checked(&mut object)?;
    let mut runtime_command = std::process::Command::new(compiler);
    runtime_command
        .args([
            "-x", "c", "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-c",
        ])
        .arg(temp.path().join("coverage.c"))
        .arg("-o")
        .arg(temp.path().join("coverage.o"));
    checked(&mut runtime_command)?;
    let mut link = std::process::Command::new(compiler);
    link.args(&flags)
        .arg(temp.path().join("target.o"))
        .arg(temp.path().join("coverage.o"));
    if harness {
        std::fs::write(
            temp.path().join("harness.c"),
            include_str!("../runtime/harness.c"),
        )?;
        let mut driver = std::process::Command::new(compiler);
        driver
            .args(["-x", "c", "-std=c11", "-O2", "-c"])
            .arg(temp.path().join("harness.c"))
            .arg("-o")
            .arg(temp.path().join("harness.o"));
        checked(&mut driver)?;
        link.arg(temp.path().join("harness.o"));
    }
    if let Some(flag) = sanitizer_flag {
        link.arg(flag);
    }
    link.arg("-o").arg(temp.path().join("target"));
    checked(&mut link)?;
    let binary = read_bounded(&temp.path().join("target"), 512 * 1024 * 1024)?;
    std::fs::write(
        temp.path().join("runner.c"),
        include_str!("../runtime/runner.c"),
    )?;
    let mut runner_command = std::process::Command::new(compiler);
    runner_command
        .args(["-x", "c", "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror"])
        .arg(temp.path().join("runner.c"))
        .arg("-o")
        .arg(temp.path().join("runner"));
    checked(&mut runner_command)?;
    let runner = read_bounded(&temp.path().join("runner"), 16 * 1024 * 1024)?;
    let mut recorded_flags = flags;
    recorded_flags.push("-fsanitize-coverage=trace-pc-guard (target object only)".into());
    if let Some(flag) = sanitizer_flag {
        recorded_flags.push(flag.into());
    }
    let build = Build {
        schema_version: 1,
        digest: digest(&binary),
        compiler: compiler_version,
        flags: recorded_flags,
        platform: "linux-x86_64".into(),
        abi: ABI,
        runtime_digest: digest(runtime.as_bytes()),
        runner_digest: digest(&runner),
        source_digest: digest(&read_bounded(&source, 64 * 1024 * 1024)?),
        sanitizer,
        harness,
    };
    use std::io::Write;
    let mut executable = tempfile::NamedTempFile::new_in(&parent)?;
    executable.write_all(&binary)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        executable
            .as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o500))?;
    }
    executable.as_file().sync_all()?;
    executable.persist_noclobber(&output).map_err(|e| e.error)?;
    let mut launcher = tempfile::NamedTempFile::new_in(&parent)?;
    launcher.write_all(&runner)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        launcher
            .as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o500))?;
    }
    launcher.as_file().sync_all()?;
    launcher
        .persist_noclobber(output.with_file_name(format!(
            "{}.runner",
            output.file_name().unwrap().to_string_lossy()
        )))
        .map_err(|e| e.error)?;
    let mut manifest = tempfile::NamedTempFile::new_in(&parent)?;
    manifest.write_all(&serde_json::to_vec_pretty(&build)?)?;
    manifest.as_file().sync_all()?;
    manifest.persist_noclobber(metadata).map_err(|e| e.error)?;
    sync_dir(&parent)?;
    Ok(build)
}

fn checked(command: &mut std::process::Command) -> Result<()> {
    let output = command.output()?;
    ensure!(
        output.status.success(),
        "compiler failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}
