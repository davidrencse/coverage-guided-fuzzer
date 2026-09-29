use crate::model::Outcome;
use anyhow::Result;

pub fn minimize(
    original: &[u8],
    budget: usize,
    mut preserves: impl FnMut(&[u8]) -> bool,
) -> Result<Vec<u8>> {
    Ok(original.to_vec())
}
