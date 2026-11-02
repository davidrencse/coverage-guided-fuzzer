//! Group finding records into distinct defects.
//!
//! A finding record is per crashing input: its ID hashes the build, the
//! signature and the original bytes. Many inputs usually trigger the same
//! defect, so records sharing a signature (build identity, outcome category and
//! normalized top frames) are reported as one group with one representative.
use crate::{core::Finding, model::Outcome};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FindingGroup {
    pub signature: String,
    /// Outcome of the representative record.
    pub outcome: Outcome,
    /// `confirmed` if any record is confirmed, else `pending` if any is pending, else `flaky`.
    pub status: String,
    pub findings: usize,
    pub confirmed: usize,
    pub flaky: usize,
    pub pending: usize,
    /// Total observations across the group's records.
    pub occurrences: u64,
    /// The record to triage first: confirmed before others, then the smallest
    /// reproducer (verified minimized size if present), then the lowest ID.
    pub representative: String,
    pub representative_size: u64,
    pub first_seen_unix: u64,
    pub last_seen_unix: u64,
    pub ids: Vec<String>,
}

fn rank(status: &str) -> u8 {
    match status {
        "confirmed" => 0,
        "pending" => 1,
        _ => 2,
    }
}

/// Groups records by signature. `size` returns a record's reproducer size: the
/// verified minimized input if present, else the original. Groups are ordered
/// confirmed first, then by number of records (descending), then by signature.
pub fn group_findings(findings: &[Finding], size: impl Fn(&Finding) -> u64) -> Vec<FindingGroup> {
    let mut by_signature: BTreeMap<&str, Vec<&Finding>> = BTreeMap::new();
    for finding in findings {
        by_signature
            .entry(finding.signature.as_str())
            .or_default()
            .push(finding);
    }
    let mut groups: Vec<FindingGroup> = by_signature
        .into_iter()
        .map(|(signature, members)| {
            let count = |s: &str| members.iter().filter(|f| f.status == s).count();
            let representative = members
                .iter()
                .min_by_key(|f| (rank(&f.status), size(f), f.id.as_str()))
                .expect("a group has at least one record");
            let mut ids: Vec<String> = members.iter().map(|f| f.id.clone()).collect();
            ids.sort();
            FindingGroup {
                signature: signature.to_string(),
                outcome: representative.execution.outcome.clone(),
                status: members
                    .iter()
                    .map(|f| f.status.as_str())
                    .min_by_key(|s| rank(s))
                    .unwrap_or("flaky")
                    .to_string(),
                findings: members.len(),
                confirmed: count("confirmed"),
                flaky: count("flaky"),
                pending: count("pending"),
                occurrences: members
                    .iter()
                    .fold(0u64, |n, f| n.saturating_add(f.occurrences)),
                representative: representative.id.clone(),
                representative_size: size(representative),
                first_seen_unix: members.iter().map(|f| f.timestamp_unix).min().unwrap_or(0),
                last_seen_unix: members.iter().map(|f| f.timestamp_unix).max().unwrap_or(0),
                ids,
            }
        })
        .collect();
    groups.sort_by(|a, b| {
        rank(&a.status)
            .cmp(&rank(&b.status))
            .then(b.findings.cmp(&a.findings))
            .then(a.signature.cmp(&b.signature))
    });
    groups
}

/// Number of distinct defects with at least one confirmed record.
pub fn confirmed_groups(findings: &[Finding]) -> usize {
    let mut signatures: Vec<&str> = findings
        .iter()
        .filter(|f| f.status == "confirmed")
        .map(|f| f.signature.as_str())
        .collect();
    signatures.sort_unstable();
    signatures.dedup();
    signatures.len()
}
