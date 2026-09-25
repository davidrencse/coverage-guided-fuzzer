use anyhow::Result;
use std::path::{Path, PathBuf};

pub struct Store {
    pub root: PathBuf,
    quota: u64,
}

impl Store {
    pub fn open(path: &Path, quota: u64) -> Result<Self> {
        Ok(Self { root: path.to_path_buf(), quota })
    }
}
