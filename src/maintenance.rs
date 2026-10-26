//! Offline corpus maintenance: compaction and blob garbage collection.
//!
//! Both operations require the campaign's writer lock (held by an open [`Store`]),
//! so they never race a running worker.
use crate::{
    core::{Report, Seed, State, findings},
    store::Store,
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::collections::BTreeSet;

/// Greedy set cover over stable features. Returns indices of seeds to keep, in
/// their original order. Each step keeps the seed adding the most uncovered
/// features; ties prefer the smaller input, then the earlier seed. Features no
/// longer in `stable` (later found unstable) are not counted. A non-empty corpus
/// always keeps at least one seed.
pub fn select_cover(seeds: &[(&BTreeSet<u32>, u64)], stable: &BTreeSet<u32>) -> Vec<usize> {
    let mut uncovered: BTreeSet<u32> = seeds
        .iter()
        .flat_map(|(features, _)| features.iter().copied())
        .filter(|f| stable.contains(f))
        .collect();
    let mut kept = BTreeSet::new();
    while !uncovered.is_empty() {
        let best = seeds
            .iter()
            .enumerate()
            .filter(|(i, _)| !kept.contains(i))
            .map(|(i, (features, size))| {
                let gain = features.iter().filter(|f| uncovered.contains(f)).count();
                (i, gain, *size)
            })
            .filter(|(_, gain, _)| *gain > 0)
            .max_by(|a, b| a.1.cmp(&b.1).then(b.2.cmp(&a.2)).then(b.0.cmp(&a.0)));
        let Some((index, _, _)) = best else { break };
        uncovered.retain(|f| !seeds[index].0.contains(f));
        kept.insert(index);
    }
    if kept.is_empty() && !seeds.is_empty() {
        let smallest = (0..seeds.len()).min_by_key(|&i| (seeds[i].1, i)).unwrap();
        kept.insert(smallest);
    }
    kept.into_iter().collect()
}

#[derive(Debug, Serialize)]
pub struct CompactReport {
    pub dry_run: bool,
    pub seeds_before: usize,
    pub seeds_after: usize,
    pub features_covered: usize,
    pub removed: Vec<String>,
    pub checkpoint: Option<u64>,
}

/// Rewrites the corpus to a covering subset and commits it as a new checkpoint.
/// The removed seeds' blobs stay referenced by the two retained older checkpoint
/// generations, so `collect_garbage` frees them only after those rotate out.
pub fn compact(store: &Store, dry_run: bool) -> Result<CompactReport> {
    let (sequence, mut state) = store
        .restore::<State>()?
        .context("campaign has no checkpoint to compact")?;
    let mut sized = Vec::with_capacity(state.seeds.len());
    for seed in &state.seeds {
        // Verifies every seed before the corpus is rewritten.
        sized.push(store.blob(&seed.blob)?.len() as u64);
    }
    let input: Vec<_> = state
        .seeds
        .iter()
        .zip(&sized)
        .map(|(seed, size)| (&seed.features, *size))
        .collect();
    let keep = select_cover(&input, &state.feedback.seen);
    let covered_before = covered(&state.seeds, &state.feedback.seen);
    let kept: Vec<Seed> = keep.iter().map(|&i| state.seeds[i].clone()).collect();
    ensure!(
        covered(&kept, &state.feedback.seen) == covered_before,
        "compaction would lose coverage"
    );
    let removed: Vec<String> = state
        .seeds
        .iter()
        .enumerate()
        .filter(|(i, _)| !keep.contains(i))
        .map(|(_, s)| s.blob.clone())
        .collect();
    let mut report = CompactReport {
        dry_run,
        seeds_before: state.seeds.len(),
        seeds_after: kept.len(),
        features_covered: covered_before.len(),
        removed,
        checkpoint: None,
    };
    if dry_run || report.removed.is_empty() {
        return Ok(report);
    }
    state.seeds = kept;
    state.scheduler.cursor = 0;
    let next = sequence
        .checked_add(1)
        .context("checkpoint sequence overflow")?;
    store.checkpoint(next, &state)?;
    report.checkpoint = Some(next);
    // Keep the status snapshot consistent with the committed corpus.
    if store.root.join("status.json").exists() {
        let mut status: Report = store.read_record("status.json")?;
        status.state = state;
        store.write_record("status.json", &status)?;
    }
    Ok(report)
}

fn covered(seeds: &[Seed], stable: &BTreeSet<u32>) -> BTreeSet<u32> {
    seeds
        .iter()
        .flat_map(|s| s.features.iter().copied())
        .filter(|f| stable.contains(f))
        .collect()
}

#[derive(Debug, Serialize)]
pub struct GcReport {
    pub dry_run: bool,
    pub referenced: usize,
    pub retained: usize,
    pub removed_blobs: usize,
    pub removed_temporaries: usize,
    pub reclaimed_bytes: u64,
    pub skipped_invalid_checkpoints: Vec<u64>,
    pub unknown_files: Vec<String>,
}

/// Every blob a committed record can still need: seeds, pending bootstrap inputs
/// in all retained checkpoint generations (so checkpoint fallback stays complete),
/// finding originals, minimized inputs and recorded finding parents, and staged imports.
pub fn referenced_blobs(store: &Store) -> Result<(BTreeSet<String>, Vec<u64>)> {
    let generations = store.checkpoints::<State>()?;
    ensure!(
        generations.iter().any(|(_, state)| state.is_some()),
        "no valid checkpoint; refusing to collect garbage"
    );
    let mut referenced = BTreeSet::new();
    let mut invalid = Vec::new();
    for (sequence, state) in generations {
        let Some(state) = state else {
            invalid.push(sequence);
            continue;
        };
        referenced.extend(state.seeds.into_iter().map(|s| s.blob));
        if !state.initialized {
            referenced.extend(state.bootstrap_inputs);
        }
    }
    for finding in findings(store)? {
        referenced.insert(finding.original);
        referenced.extend(finding.minimized);
        referenced.extend(finding.parent);
    }
    if store.root.join("imports.json").exists() {
        let staged: Vec<String> = store.read_record("imports.json")?;
        referenced.extend(staged);
    }
    Ok((referenced, invalid))
}

pub fn collect_garbage(store: &Store, dry_run: bool) -> Result<GcReport> {
    let (referenced, skipped) = referenced_blobs(store)?;
    let listing = store.blob_listing()?;
    let present: BTreeSet<&String> = listing.blobs.iter().collect();
    for id in &referenced {
        ensure!(
            present.contains(id),
            "referenced blob is missing: {id}; refusing to collect garbage"
        );
    }
    let garbage: Vec<&String> = listing
        .blobs
        .iter()
        .filter(|id| !referenced.contains(*id))
        .collect();
    let mut report = GcReport {
        dry_run,
        referenced: referenced.len(),
        retained: listing.blobs.len() - garbage.len(),
        removed_blobs: garbage.len(),
        removed_temporaries: listing.temporaries.len(),
        reclaimed_bytes: 0,
        skipped_invalid_checkpoints: skipped,
        unknown_files: listing.unknown.clone(),
    };
    for name in garbage.into_iter().chain(&listing.temporaries) {
        report.reclaimed_bytes += if dry_run {
            std::fs::symlink_metadata(store.root.join("blobs").join(name))?.len()
        } else {
            store.remove_blob_file(name)?
        };
    }
    if !dry_run {
        store.sync_blobs()?;
    }
    Ok(report)
}
