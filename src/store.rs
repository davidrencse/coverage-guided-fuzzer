use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub struct Store {
    pub root: PathBuf,
    quota: u64,
    _lock: std::fs::File,
}

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

impl Store {
    pub fn open(path: &Path, quota: u64) -> Result<Self> {
        if path.exists() {
            fs::create_dir_all(path)?;
        } else {
            fs::create_dir_all(path)?;
        }
        let lock = OpenOptions::new().create(true).write(true).open(path.join("LOCK"))?;
        Ok(Self { root: path.to_path_buf(), quota, _lock: lock })
    }
}
