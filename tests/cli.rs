use std::process::Command;
#[test]
fn cli_exposes_campaign_commands_and_rejects_invalid_manifest_before_execution() {
    let help = Command::new(env!("CARGO_BIN_EXE_fuzz"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(help.status.success());
    let text = String::from_utf8(help.stdout).unwrap();
    for command in [
        "build", "run", "resume", "replay", "minimize", "corpus", "status", "findings", "doctor",
        "export",
    ] {
        assert!(text.contains(command));
    }
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("bad.toml");
    std::fs::write(&manifest, "schema_version = 99").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_fuzz"))
        .arg("run")
        .arg("--manifest")
        .arg(manifest)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(20));
    assert!(!dir.path().join("campaign").exists());
}
