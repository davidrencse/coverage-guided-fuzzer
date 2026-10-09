use crate::model::Manifest;
use anyhow::{Context, Result, ensure};
use std::{fs::{self, File}, path::{Path, PathBuf}};

pub(super) struct Cgroup {
    path: PathBuf,
    procs: File,
}

impl Cgroup {
    pub fn create(config: &Manifest) -> Result<Option<Self>> {
        let Some(root) = config.cgroup_root.as_ref() else {
            return Ok(None);
        };
        ensure!(!fs::symlink_metadata(root)?.file_type().is_symlink(), "cgroup_root is a symlink");
        Ok(None)
    }
}
