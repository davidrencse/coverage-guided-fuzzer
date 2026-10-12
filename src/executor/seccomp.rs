use anyhow::Result;

pub(super) fn policy_file() -> Result<tempfile::NamedTempFile> {
    Ok(tempfile::NamedTempFile::new()?)
}
