use fuzz_engine::{
    core::{Backend, Finding, findings, run_with_backend},
    grouping::{confirmed_groups, group_findings},
    model::{Execution, Manifest, Outcome},
    store::Store,
};
use std::{collections::BTreeSet, sync::atomic::AtomicBool};

fn record(id: &str, signature: &str, status: &str, size: u64, occurrences: u64) -> (Finding, u64) {
    let outcome = if signature.starts_with("hang") {
        Outcome::Timeout
    } else {
        Outcome::Signal(6)
    };
    (
        Finding {
            schema_version: 1,
            id: id.into(),
            signature: signature.into(),
            build_id: "build".into(),
            original: format!("blob-{id}"),
            minimized: None,
            status: status.into(),
            occurrences,
            timestamp_unix: size * 10,
            execution: Execution {
                run_id: 1,
                outcome,
                elapsed_us: 1,
                features: BTreeSet::new(),
                coverage_valid: false,
                stdout: vec![],
                stderr: vec![],
                logs_truncated: false,
            },
            observations: vec![],
            parent: None,
            mutation: "import".into(),
            rng_state: 0,
        },
        size,
    )
}

#[test]
fn records_with_one_signature_form_one_group_with_the_best_representative() {
    let input = [
        record("a1", "abort", "confirmed", 9, 1),
        record("a2", "abort", "confirmed", 3, 2),
        record("a3", "abort", "flaky", 1, 1), // smallest, but not confirmed
        record("h1", "hang", "pending", 5, 1),
        record("h2", "hang", "flaky", 2, 4),
        record("z1", "zebra", "flaky", 1, 1),
    ];
    let sizes: std::collections::HashMap<String, u64> =
        input.iter().map(|(f, s)| (f.id.clone(), *s)).collect();
    let records: Vec<Finding> = input.into_iter().map(|(f, _)| f).collect();
    let groups = group_findings(&records, |f| sizes[&f.id]);

    assert_eq!(groups.len(), 3);
    // Confirmed groups first, then pending, then flaky.
    let abort = &groups[0];
    assert_eq!(abort.signature, "abort");
    assert_eq!(abort.status, "confirmed");
    assert_eq!(
        (abort.findings, abort.confirmed, abort.flaky, abort.pending),
        (3, 2, 1, 0)
    );
    assert_eq!(abort.occurrences, 4);
    assert_eq!(abort.representative, "a2", "confirmed before smaller flaky");
    assert_eq!(abort.representative_size, 3);
    assert_eq!(abort.ids, vec!["a1", "a2", "a3"]);
    assert_eq!((abort.first_seen_unix, abort.last_seen_unix), (10, 90));

    let hang = &groups[1];
    assert_eq!(
        (hang.signature.as_str(), hang.status.as_str()),
        ("hang", "pending")
    );
    assert_eq!(hang.representative, "h1", "pending before flaky");
    assert_eq!(hang.outcome, Outcome::Timeout);
    assert_eq!(groups[2].status, "flaky");

    assert_eq!(confirmed_groups(&records), 1);
    assert!(group_findings(&[], |_| 0).is_empty());
}

/// Every input containing 'X' aborts (one defect); every input containing 'Y'
/// fails a different way (a second defect).
struct TwoBugs;
impl Backend for TwoBugs {
    fn execute(&mut self, bytes: &[u8], run_id: u64, _: &AtomicBool) -> anyhow::Result<Execution> {
        let outcome = if bytes.contains(&b'X') {
            Outcome::Signal(6)
        } else if bytes.contains(&b'Y') {
            Outcome::Signal(11)
        } else {
            Outcome::Normal
        };
        let crashed = outcome != Outcome::Normal;
        Ok(Execution {
            run_id,
            outcome,
            elapsed_us: 1,
            features: bytes.iter().take(2).map(|b| *b as u32 + 1).collect(),
            coverage_valid: !crashed,
            stdout: vec![],
            stderr: vec![],
            logs_truncated: false,
        })
    }
}

#[test]
fn many_crashing_inputs_collapse_into_their_distinct_defects() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Manifest::parse(include_str!("../examples/campaign.toml")).unwrap();
    c.output = dir.path().join("campaign");
    c.seed_directory = dir.path().join("seeds");
    std::fs::create_dir(&c.seed_directory).unwrap();
    for (name, bytes) in [
        ("a", &b"ab"[..]),
        ("x1", b"X"),
        ("x2", b"aX"),
        ("x3", b"Xbc"),
        ("y1", b"Y"),
        ("y2", b"bY"),
    ] {
        std::fs::write(c.seed_directory.join(name), bytes).unwrap();
    }
    c.max_iterations = 200;
    c.minimize_runs = 0;
    c.dictionary = vec![];
    let report = run_with_backend(&c, "build-a", TwoBugs, false, &AtomicBool::new(false)).unwrap();
    assert!(report.confirmed_findings >= 5, "{report:?}");
    assert_eq!(report.confirmed_groups, 2);

    let store = Store::open(&c.output, 64 * 1024 * 1024).unwrap();
    let records = findings(&store).unwrap();
    let groups = group_findings(&records, |f| store.blob(&f.original).unwrap().len() as u64);
    assert_eq!(groups.len(), 2);
    let outcomes: BTreeSet<String> = groups.iter().map(|g| format!("{:?}", g.outcome)).collect();
    assert_eq!(
        outcomes,
        BTreeSet::from(["Signal(11)".into(), "Signal(6)".into()])
    );
    // The smallest confirmed reproducer represents each defect.
    for g in &groups {
        assert_eq!(g.representative_size, 1, "{g:?}");
        assert_eq!(g.findings, g.ids.len());
    }

    // Inspection uses persisted records and requires no native executor.
    drop(store);
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_fuzz"))
        .args(["findings", "--campaign"])
        .arg(&c.output)
        .arg("--json")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let listed: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let listed = listed.as_array().unwrap();
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().all(|g| g["status"] == "confirmed"));
    assert!(listed.iter().all(|g| g["representative_size"] == 1));
    assert_eq!(
        listed
            .iter()
            .map(|g| g["findings"].as_u64().unwrap())
            .sum::<u64>(),
        report.confirmed_findings as u64
    );
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_fuzz"))
        .args(["findings", "--campaign"])
        .arg(&c.output)
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("2 group(s)"));
    for g in &groups {
        assert!(text.contains(&g.representative));
    }

    // Older status snapshots without the new field still load.
    let mut legacy: serde_json::Value =
        serde_json::from_slice(&std::fs::read(c.output.join("status.json")).unwrap()).unwrap();
    legacy.as_object_mut().unwrap().remove("confirmed_groups");
    let parsed: fuzz_engine::core::Report = serde_json::from_value(legacy).unwrap();
    assert_eq!(parsed.confirmed_groups, 0);
}
