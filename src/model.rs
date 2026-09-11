use serde::{Deserialize, Serialize};

pub const ABI: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Adapter { Stdin, File, Harness }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Isolation { Process, Namespace }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome { Normal, Crash, Timeout, MemoryLimit, Signal(i32) }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sanitizer { None, Address, Undefined }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Build {
    pub path: String,
    pub digest: String,
    pub adapter: Adapter,
    pub sanitizer: Sanitizer,
}
