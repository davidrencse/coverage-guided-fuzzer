use anyhow::Result;
use std::path::Path;

pub fn build_target(source: &Path, output: &Path, compiler: &str, sanitizer: crate::model::Sanitizer, harness: bool) -> Result<crate::model::Build> {
    todo!("instrumented build")
}
