use crate::model::Outcome;
use anyhow::Result;
/// Deterministic chunk deletion, capped by oracle invocations; caller reconfirms result.
pub fn minimize(
    original: &[u8],
    budget: usize,
    mut preserves: impl FnMut(&[u8]) -> bool,
) -> Result<Vec<u8>> {
    let mut bytes = original.to_vec();
    let mut calls = 0;
    let mut chunk = bytes.len().max(1);
    while chunk > 0 && calls < budget {
        let mut at = 0;
        while at < bytes.len() && calls < budget {
            let end = (at + chunk).min(bytes.len());
            let mut candidate = bytes[..at].to_vec();
            candidate.extend_from_slice(&bytes[end..]);
            calls += 1;
            if preserves(&candidate) {
                bytes = candidate;
            } else {
                at = end;
            }
        }
        chunk /= 2;
    }
    Ok(bytes)
}
/// How many fresh executions decide whether an input still reproduces a finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Oracle {
    pub attempts: usize,
    pub required: usize,
}
impl Oracle {
    /// Per-candidate oracle during reduction. Timeouts depend on host load, so a
    /// candidate preserves a timeout when two of three fresh runs time out.
    pub fn reduction(outcome: &Outcome) -> Self {
        match outcome {
            Outcome::Timeout => Self {
                attempts: 3,
                required: 2,
            },
            _ => Self {
                attempts: 1,
                required: 1,
            },
        }
    }
    /// Confirmation and reconfirmation oracle. Timeouts need a majority of
    /// `replay_runs`; every other finding must reproduce every time.
    pub fn confirmation(outcome: &Outcome, replay_runs: usize) -> Self {
        let attempts = replay_runs.max(1);
        let required = match outcome {
            Outcome::Timeout => attempts / 2 + 1,
            _ => attempts,
        };
        Self { attempts, required }
    }
    /// Runs trials until the verdict is decided. A trial returns `None` when the
    /// execution budget or cancellation stopped it, which counts as "not preserved".
    pub fn decide(&self, mut trial: impl FnMut() -> Result<Option<bool>>) -> Result<bool> {
        let mut hits = 0;
        for done in 0..self.attempts {
            if hits >= self.required {
                break;
            }
            if hits + (self.attempts - done) < self.required {
                return Ok(false);
            }
            match trial()? {
                None => return Ok(false),
                Some(hit) => hits += usize::from(hit),
            }
        }
        Ok(hits >= self.required)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Reduction {
    /// No smaller input preserved the signature.
    Unchanged,
    /// A smaller input was found, but original and reduced did not both reconfirm.
    Unverified,
    /// Smaller input; original and reduced both reconfirmed.
    Verified(Vec<u8>),
}

/// Bounded reduction with a repeated oracle, followed by reconfirmation of both
/// artifacts. `run` executes one input once and reports whether the signature
/// matched (`None`: budget exhausted or cancelled). `budget` counts executions.
pub fn reduce(
    original: &[u8],
    outcome: &Outcome,
    budget: usize,
    replay_runs: usize,
    mut run: impl FnMut(&[u8]) -> Result<Option<bool>>,
) -> Result<Reduction> {
    let search = Oracle::reduction(outcome);
    let mut failure = None;
    let reduced = minimize(original, budget / search.attempts, |candidate| {
        if failure.is_some() {
            return false;
        }
        match search.decide(|| run(candidate)) {
            Ok(verdict) => verdict,
            Err(error) => {
                failure = Some(error);
                false
            }
        }
    })?;
    if let Some(error) = failure {
        return Err(error);
    }
    if reduced.len() >= original.len() {
        return Ok(Reduction::Unchanged);
    }
    let confirm = Oracle::confirmation(outcome, replay_runs);
    for candidate in [original, reduced.as_slice()] {
        if !confirm.decide(|| run(candidate))? {
            return Ok(Reduction::Unverified);
        }
    }
    Ok(Reduction::Verified(reduced))
}

pub fn signature(build: &str, outcome: &Outcome, stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let frames: Vec<String> = text
        .lines()
        .filter(|l| {
            let line = l.trim_start();
            (line.starts_with('#') || line.contains("SUMMARY:") || line.contains("runtime error:"))
                && !line.contains("sanitizer_")
                && !line.contains("libc_start")
        })
        .take(8)
        .map(|line| {
            line.split_whitespace()
                .map(|word| {
                    if word.starts_with("0x") && word[2..].bytes().all(|c| c.is_ascii_hexdigit()) {
                        "<address>".to_string()
                    } else {
                        module_relative(word).unwrap_or_else(|| word.to_string())
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    let category = match outcome {
        Outcome::Sanitizer(diagnostic) => sanitizer_category(diagnostic),
        _ => format!("{outcome:?}"),
    };
    crate::store::digest(format!("{build}|{category}|{}", frames.join("\n")).as_bytes())
}

/// Unsymbolized frames name the module by path, e.g. `(/tmp/.tmpXYZ/target+0xabc)`.
/// Each run uses a private image directory, so keep only the module file name and offset.
fn module_relative(word: &str) -> Option<String> {
    let inner = word.strip_prefix('(')?.strip_suffix(')')?;
    let (module, offset) = inner.rsplit_once("+0x")?;
    if offset.is_empty() || !offset.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let name = module.rsplit(['/', '\\']).next().unwrap_or(module);
    Some(format!("({name}+0x{offset})"))
}

pub fn sanitizer_category(diagnostic: &str) -> String {
    if let Some((_, detail)) = diagnostic.split_once("AddressSanitizer:") {
        return format!(
            "AddressSanitizer:{}",
            detail.split_whitespace().next().unwrap_or("unknown")
        );
    }
    if let Some((_, detail)) = diagnostic.split_once("runtime error:") {
        return format!(
            "UndefinedBehaviorSanitizer:{}",
            detail.split("0x").next().unwrap_or(detail).trim()
        );
    }
    diagnostic
        .split("0x")
        .next()
        .unwrap_or(diagnostic)
        .trim()
        .into()
}
