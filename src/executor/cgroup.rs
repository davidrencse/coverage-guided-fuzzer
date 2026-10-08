use crate::model::Manifest;
use anyhow::Result;

pub(super) struct Cgroup {
    path: std::path::PathBuf,
}

impl Cgroup {
    pub fn create(_config: &Manifest) -> Result<Option<Self>> {
        Ok(None)
    }
}
