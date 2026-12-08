use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub struct Store {
    pub root: PathBuf,
    quota: u64,
    _lock: File,
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    schema_version: u32,
    checksum: String,
    payload: String,
}

impl Store {
    pub fn open(path: &Path, quota: u64) -> Result<Self> {
        if path.exists() {
            ensure!(
                !fs::symlink_metadata(path)?.file_type().is_symlink(),
                "store root is a symlink"
            );
        }
        fs::create_dir_all(path)?;
        let root = path.canonicalize()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
        }
        for name in ["blobs", "findings", "checkpoints"] {
            let dir = root.join(name);
            if dir.exists() {
                ensure!(
                    fs::symlink_metadata(&dir)?.is_dir(),
                    "unsafe store directory"
                );
            }
            fs::create_dir_all(dir)?;
        }
        let lock_path = root.join("writer.lock");
        if lock_path.exists() {
            ensure!(
                fs::symlink_metadata(&lock_path)?.is_file(),
                "unsafe lock file"
            );
        }
        let lock = open_regular(&lock_path, true)?;
        lock.try_lock()
            .context("campaign already has an active writer")?;
        let store = Self {
            root,
            quota,
            _lock: lock,
        };
        ensure!(tree_size(&store.root)? <= quota, "store exceeds quota");
        Ok(store)
    }
    pub fn put_blob(&self, bytes: &[u8]) -> Result<String> {
        ensure!(bytes.len() <= 16 * 1024 * 1024, "input blob exceeds 16 MiB");
        let id = digest(bytes);
        let path = self.root.join("blobs").join(&id);
        if path.exists() {
            ensure!(self.blob(&id)? == bytes, "corrupt existing blob");
        } else {
            let reserve = (self.quota / 4).min(1024 * 1024);
            ensure!(
                tree_size(&self.root)?
                    .saturating_add(bytes.len() as u64)
                    .saturating_add(reserve)
                    <= self.quota,
                "storage admission reserve reached; extend quota before resume"
            );
            self.atomic(&path, bytes)?;
        }
        Ok(id)
    }
    pub fn blob(&self, id: &str) -> Result<Vec<u8>> {
        ensure!(valid_id(id), "invalid content ID");
        let bytes = read_bounded(
            &self.root.join("blobs").join(id),
            self.quota.min(16 * 1024 * 1024),
        )?;
        ensure!(digest(&bytes) == id, "blob checksum mismatch: {id}");
        Ok(bytes)
    }
    pub fn write_record<T: Serialize>(&self, name: &str, value: &T) -> Result<()> {
        ensure!(safe_record(name), "invalid metadata path");
        self.atomic(&self.root.join(name), &serde_json::to_vec_pretty(value)?)
    }
    pub fn read_record<T: DeserializeOwned>(&self, name: &str) -> Result<T> {
        ensure!(safe_record(name), "invalid metadata path");
        Ok(serde_json::from_slice(&read_bounded(
            &self.root.join(name),
            self.quota.min(64 * 1024 * 1024),
        )?)?)
    }
    fn atomic(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        ensure!(
            tree_size(&self.root)?
                .checked_add(bytes.len() as u64)
                .is_some_and(|n| n <= self.quota),
            "storage quota reached; stopping admission"
        );
        if path.exists() {
            ensure!(fs::symlink_metadata(path)?.is_file(), "unsafe destination");
        }
        let parent = path.parent().context("missing destination directory")?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(bytes)?;
        temp.as_file().sync_all()?;
        temp.persist(path).map_err(|e| e.error)?;
        sync_dir(parent)?;
        Ok(())
    }
    pub fn checkpoint<T: Serialize>(&self, sequence: u64, value: &T) -> Result<()> {
        let payload = serde_json::to_string(value)?;
        let envelope = Envelope {
            schema_version: 1,
            checksum: digest(payload.as_bytes()),
            payload,
        };
        let name = format!("checkpoints/{sequence:020}.json");
        self.write_record(&name, &envelope)?;
        let mut paths = checkpoint_paths(&self.root)?;
        paths.sort();
        // Retain two preceding generations as crash/corruption recovery points.
        let excess = paths.len().saturating_sub(3);
        for (_, path) in paths.into_iter().take(excess) {
            fs::remove_file(path)?;
        }
        sync_dir(&self.root.join("checkpoints"))?;
        Ok(())
    }
    pub fn restore<T: DeserializeOwned>(&self) -> Result<Option<(u64, T)>> {
        let generations = self.checkpoints::<T>()?;
        if generations.is_empty() {
            return Ok(None);
        }
        for (sequence, value) in generations {
            if let Some(value) = value {
                return Ok(Some((sequence, value)));
            }
        }
        bail!("no valid checkpoint; refusing silent state reset")
    }
    /// Every retained checkpoint generation, newest first. Invalid generations
    /// (corrupt, wrong schema) are `None`: restore would skip them too.
    pub fn checkpoints<T: DeserializeOwned>(&self) -> Result<Vec<(u64, Option<T>)>> {
        let mut paths = checkpoint_paths(&self.root)?;
        paths.sort_by_key(|b| std::cmp::Reverse(b.0));
        Ok(paths
            .into_iter()
            .map(|(sequence, path)| (sequence, self.load_checkpoint(&path).ok()))
            .collect())
    }
    fn load_checkpoint<T: DeserializeOwned>(&self, path: &Path) -> Result<T> {
        let record: Envelope =
            serde_json::from_slice(&read_bounded(path, self.quota.min(64 * 1024 * 1024))?)?;
        ensure!(record.schema_version == 1, "unsupported checkpoint schema");
        ensure!(
            digest(record.payload.as_bytes()) == record.checksum,
            "checkpoint checksum mismatch"
        );
        Ok(serde_json::from_str(&record.payload)?)
    }
    /// Content IDs stored in `blobs/`, plus names of interrupted temporary writes.
    pub fn blob_listing(&self) -> Result<BlobListing> {
        let mut listing = BlobListing::default();
        for entry in fs::read_dir(self.root.join("blobs"))? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            ensure!(
                fs::symlink_metadata(entry.path())?.is_file(),
                "unexpected non-file in blob store: {name}"
            );
            if valid_id(&name) {
                listing.blobs.push(name);
            } else if name.starts_with(".tmp") {
                listing.temporaries.push(name);
            } else {
                listing.unknown.push(name);
            }
        }
        listing.blobs.sort();
        listing.temporaries.sort();
        listing.unknown.sort();
        Ok(listing)
    }
    /// Deletes one blob or interrupted temporary write. The caller must have proven
    /// that no committed record references it; the writer lock excludes new references.
    pub fn remove_blob_file(&self, name: &str) -> Result<u64> {
        ensure!(
            valid_id(name)
                || (name.starts_with(".tmp")
                    && name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))),
            "invalid blob file name"
        );
        let path = self.root.join("blobs").join(name);
        let meta = fs::symlink_metadata(&path)?;
        ensure!(meta.is_file(), "not a regular blob file");
        fs::remove_file(&path)?;
        Ok(meta.len())
    }
    pub fn sync_blobs(&self) -> Result<()> {
        sync_dir(&self.root.join("blobs"))
    }
}

#[derive(Debug, Default)]
pub struct BlobListing {
    pub blobs: Vec<String>,
    pub temporaries: Vec<String>,
    pub unknown: Vec<String>,
}

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn safe_record(name: &str) -> bool {
    let parts: Vec<_> = name.split('/').collect();
    (parts.len() == 1 || (parts.len() == 2 && ["findings", "checkpoints"].contains(&parts[0])))
        && parts.iter().all(|p| {
            !p.is_empty()
                && *p != "."
                && *p != ".."
                && p.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        })
}
pub fn read_bounded(path: &Path, max: u64) -> Result<Vec<u8>> {
    let mut file = open_regular(path, false)?;
    ensure!(
        file.metadata()?.len() <= max,
        "file exceeds size limit: {}",
        path.display()
    );
    let mut bytes = Vec::new();
    (&mut file).take(max + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= max, "file grew beyond limit");
    Ok(bytes)
}
fn open_regular(path: &Path, create: bool) -> Result<File> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        ensure!(
            meta.is_file() && !meta.file_type().is_symlink(),
            "not a regular file: {}",
            path.display()
        );
    }
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(create)
        .create(create)
        .truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    ensure!(file.metadata()?.is_file(), "not a regular file");
    Ok(file)
}
fn tree_size(path: &Path) -> Result<u64> {
    let mut size = 0u64;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let meta = fs::symlink_metadata(entry.path())?;
        ensure!(!meta.file_type().is_symlink(), "symlink in campaign store");
        let n = if meta.is_dir() {
            tree_size(&entry.path())?
        } else {
            ensure!(meta.is_file(), "special file in store");
            meta.len()
        };
        size = size.checked_add(n).context("storage size overflow")?;
    }
    Ok(size)
}
pub fn sync_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}
fn checkpoint_paths(root: &Path) -> Result<Vec<(u64, PathBuf)>> {
    let mut paths = Vec::new();
    for e in fs::read_dir(root.join("checkpoints"))? {
        let e = e?;
        let name = e.file_name();
        let name = name.to_string_lossy();
        if let Some(stem) = name.strip_suffix(".json")
            && let Ok(n) = stem.parse::<u64>()
        {
            paths.push((n, e.path()));
        }
    }
    Ok(paths)
}
pub fn import_seeds(path: &Path, max: usize) -> Result<Vec<Vec<u8>>> {
    ensure!(
        fs::symlink_metadata(path)?.is_dir(),
        "seed directory must not be a symlink"
    );
    let mut entries = fs::read_dir(path)?
        .take(10001)
        .map(|e| e.map(|x| x.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort();
    ensure!(entries.len() <= 10000, "too many imported seeds");
    let mut total = 0usize;
    let mut seeds = Vec::new();
    for entry in entries {
        let bytes = read_bounded(&entry, max as u64)?;
        total = total
            .checked_add(bytes.len())
            .context("seed import size overflow")?;
        ensure!(total <= 64 * 1024 * 1024, "seed import exceeds 64 MiB");
        seeds.push(bytes);
    }
    if seeds.is_empty() {
        seeds.push(Vec::new());
    }
    Ok(seeds)
}
