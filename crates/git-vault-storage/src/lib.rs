//! Local immutable snapshots with explicit vault initialization and verification.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

const VAULT_FORMAT: &str = "git-vault-vault";
const VAULT_VERSION: u32 = 1;
const SNAPSHOT_FORMAT: &str = "git-vault-local-snapshot";
const SNAPSHOT_VERSION: u32 = 2;
const VAULT_META: &str = ".git-vault.json";
const LOCK_FILE: &str = ".git-vault.lock";
const MANIFEST: &str = "manifest.json";
const DATA_DIR: &str = "data";
const STAGING_DIR: &str = ".staging";
const SNAPSHOTS_DIR: &str = "snapshots";
const MAX_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;
const MAX_FILES: usize = 100_000;
const MAX_PATH_BYTES: usize = 4096;
const MAX_PATH_DEPTH: usize = 64;
const MAX_DIRECTORY_ENTRIES: usize = 100_000;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VaultManifest {
    pub format: String,
    pub schema_version: u32,
    pub vault_id: String,
    pub created_at: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: String,
    pub schema_version: u32,
    pub snapshot_id: String,
    pub created_at: String,
    pub source: Source,
    pub files: Vec<FileEntry>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub kind: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Default)]
pub struct VerifyReport {
    /// True only after the manifest and all listed and discovered files were examined.
    pub verified: bool,
    pub checked: usize,
    pub damaged: Vec<String>,
    pub extra: Vec<String>,
}

impl VerifyReport {
    pub fn is_clean(&self) -> bool {
        self.verified && self.damaged.is_empty() && self.extra.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicationState {
    Published,
    PublishedWithUncertainDurability,
}

#[derive(Debug)]
pub struct SnapshotCreation {
    pub id: String,
    pub state: PublicationState,
    pub durability_detail: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StagingState {
    Active,
    Interrupted,
}

#[derive(Debug)]
pub struct StagingOperation {
    pub id: String,
    pub state: StagingState,
}

#[derive(Debug)]
pub enum OperationState {
    None,
    Active { id: String },
    Interrupted { id: String },
    Unknown,
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Invalid(String),
    Corrupt(String),
    EmptyVault,
    Busy(String),
    StaleLock(String),
    SnapshotNotFound(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "I/O error: {e}"),
            Self::Invalid(s) => write!(f, "invalid input: {s}"),
            Self::Corrupt(s) => write!(f, "corrupt vault or snapshot: {s}"),
            Self::EmptyVault => write!(f, "vault is valid but contains no snapshots to verify"),
            Self::Busy(s) => write!(f, "vault operation is active: {s}"),
            Self::StaleLock(s) => write!(f, "stale operation lock requires manual recovery: {s}"),
            Self::SnapshotNotFound(s) => write!(f, "snapshot not found: {s}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LockRecord {
    pid: u32,
    operation_id: String,
}

struct VaultLock {
    path: PathBuf,
    file: Option<File>,
}

impl VaultLock {
    fn acquire(root: &Path, operation_id: &str) -> Result<Self> {
        let path = root.join(LOCK_FILE);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(mut file) => {
                let record = LockRecord {
                    pid: std::process::id(),
                    operation_id: operation_id.to_owned(),
                };
                if let Err(error) = serde_json::to_writer(&mut file, &record) {
                    let _ = fs::remove_file(&path);
                    return Err(Error::Invalid(format!(
                        "cannot persist operation lock: {error}"
                    )));
                }
                if let Err(error) = file.sync_all() {
                    let _ = fs::remove_file(&path);
                    return Err(Error::Io(error));
                }
                Ok(Self {
                    path,
                    file: Some(file),
                })
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let record = read_lock_record(&path)?;
                if process_is_alive(record.pid) {
                    Err(Error::Busy(record.operation_id))
                } else {
                    Err(Error::StaleLock(record.operation_id))
                }
            }
            Err(error) => Err(Error::Io(error)),
        }
    }

    fn release(mut self) -> io::Result<()> {
        self.file.take();
        fs::remove_file(&self.path)
    }
}

impl Drop for VaultLock {
    fn drop(&mut self) {
        self.file.take();
        let _ = fs::remove_file(&self.path);
    }
}

pub fn init_vault(vault: &Path) -> Result<()> {
    let root = resolve_vault_path(vault)?;
    if !root.exists() {
        create_private_dir_all(&root)?;
    }
    let meta_path = root.join(VAULT_META);
    if meta_path.exists() {
        validate_vault(&root)?;
        return Ok(());
    }
    if fs::read_dir(&root)?.next().is_some() {
        return Err(Error::Corrupt(
            "uninitialized vault directory is not empty; existing data was not modified".into(),
        ));
    }
    set_private_dir_mode(&root)?;
    let operation_id = Uuid::new_v4().to_string();
    let _lock = VaultLock::acquire(&root, &operation_id)?;
    ensure_directory(&root, STAGING_DIR)?;
    ensure_directory(&root, SNAPSHOTS_DIR)?;
    let metadata = VaultManifest {
        format: VAULT_FORMAT.into(),
        schema_version: VAULT_VERSION,
        vault_id: Uuid::new_v4().to_string(),
        created_at: now_rfc3339()?,
    };
    write_new_private_file(
        &meta_path,
        &serde_json::to_vec_pretty(&metadata)
            .map_err(|e| Error::Invalid(format!("vault manifest serialization failed: {e}")))?,
    )?;
    sync_directory(&root)?;
    _lock.release().map_err(|e| {
        Error::Io(io::Error::other(format!(
            "vault initialized but lock cleanup failed: {e}"
        )))
    })?;
    Ok(())
}

pub fn create_snapshot(source: &Path, vault: &Path) -> Result<SnapshotCreation> {
    create_snapshot_with_hook(source, vault, |_, _, _| Ok(()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CreatePoint {
    BeforeCopy,
    BeforeManifestWrite,
    BeforeVerify,
    BeforePublish,
    AfterRenameBeforeSync,
}

fn create_snapshot_with_hook(
    source: &Path,
    vault: &Path,
    mut hook: impl FnMut(CreatePoint, &Path, &Path) -> io::Result<()>,
) -> Result<SnapshotCreation> {
    let root = validate_vault(vault)?;
    let src = source
        .canonicalize()
        .map_err(|e| Error::Invalid(format!("source directory unavailable: {e}")))?;
    let source_meta = fs::symlink_metadata(&src)?;
    if !source_meta.is_dir() || is_link_or_reparse(&source_meta) {
        return Err(Error::Invalid("source must be a real directory".into()));
    }
    if root.starts_with(&src) || src.starts_with(&root) {
        return Err(Error::Invalid(
            "source and vault must not contain one another".into(),
        ));
    }
    let id = Uuid::new_v4().to_string();
    let _lock = VaultLock::acquire(&root, &id)?;
    let staging_root = root.join(STAGING_DIR);
    let snapshots_root = root.join(SNAPSHOTS_DIR);
    ensure_directory(&root, STAGING_DIR)?;
    ensure_directory(&root, SNAPSHOTS_DIR)?;
    let stage = staging_root.join(&id);
    create_private_dir(&stage)?;
    let data = stage.join(DATA_DIR);
    create_private_dir(&data)?;

    let pre_publish = (|| {
        hook(CreatePoint::BeforeCopy, &stage, &data)?;
        let ignore_rules = read_ignore_rules(&src)?;
        let mut files = Vec::new();
        let mut visited_entries = 0usize;
        copy_tree(
            &src,
            &src,
            &data,
            &mut files,
            &ignore_rules,
            &mut visited_entries,
            0,
        )?;
        files.sort_by(|a, b| a.path.cmp(&b.path));
        if files.len() > MAX_FILES {
            return Err(Error::Invalid(format!(
                "snapshot exceeds {MAX_FILES} files"
            )));
        }
        let manifest = Manifest {
            format: SNAPSHOT_FORMAT.into(),
            schema_version: SNAPSHOT_VERSION,
            snapshot_id: id.clone(),
            created_at: now_rfc3339()?,
            source: Source {
                kind: "local-directory".into(),
            },
            files,
        };
        validate_manifest(&manifest, &id)?;
        hook(CreatePoint::BeforeManifestWrite, &stage, &data)?;
        let bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| Error::Invalid(format!("manifest serialization failed: {e}")))?;
        if bytes.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(Error::Invalid("manifest exceeds the size limit".into()));
        }
        write_new_private_file(&stage.join(MANIFEST), &bytes)?;
        sync_tree_dirs(&stage)?;
        sync_directory(&staging_root)?;
        hook(CreatePoint::BeforeVerify, &stage, &data)?;
        let report = verify_snapshot_dir(&stage, &id)?;
        if !report.is_clean() {
            return Err(Error::Corrupt(format!(
                "staged snapshot failed verification (checked {}, damaged {}, extra {})",
                report.checked,
                report.damaged.len(),
                report.extra.len()
            )));
        }
        hook(CreatePoint::BeforePublish, &stage, &data)?;
        Ok(())
    })();
    if let Err(error) = pre_publish {
        let _ = _lock.release();
        return Err(error);
    }

    let published = snapshots_root.join(&id);
    rename_noreplace(&stage, &published)?;
    let post_rename_hook = hook(CreatePoint::AfterRenameBeforeSync, &stage, &data);
    let sync_result = post_rename_hook
        .and_then(|_| sync_directory(&staging_root))
        .and_then(|_| sync_directory(&snapshots_root));
    let lock_result = _lock.release();
    let durability_detail = sync_result.err().map(|e| e.to_string()).or_else(|| {
        lock_result
            .err()
            .map(|e| format!("snapshot is published; operation lock cleanup failed: {e}"))
    });
    Ok(SnapshotCreation {
        id,
        state: if durability_detail.is_some() {
            PublicationState::PublishedWithUncertainDurability
        } else {
            PublicationState::Published
        },
        durability_detail,
    })
}

pub fn list_snapshots(vault: &Path) -> Result<Vec<String>> {
    let root = validate_vault(vault)?;
    let snapshots = root.join(SNAPSHOTS_DIR);
    let mut ids = Vec::new();
    for entry in fs::read_dir(&snapshots)? {
        if ids.len() >= MAX_DIRECTORY_ENTRIES {
            return Err(Error::Corrupt(
                "snapshots directory exceeds entry limit".into(),
            ));
        }
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let metadata = fs::symlink_metadata(entry.path())?;
        if is_link_or_reparse(&metadata) || !metadata.is_dir() || !is_safe_id(&name) {
            return Err(Error::Corrupt(format!(
                "unexpected entry in snapshots directory: {name}"
            )));
        }
        ids.push(name);
    }
    ids.sort();
    Ok(ids)
}

pub fn verify(vault: &Path, selected: Option<&str>) -> Result<Vec<(String, VerifyReport)>> {
    let root = validate_vault(vault)?;
    let ids = match selected {
        Some(id) => {
            if !is_safe_id(id) {
                return Err(Error::Invalid("invalid snapshot ID".into()));
            }
            vec![id.to_string()]
        }
        None => {
            let ids = list_snapshots(&root)?;
            if ids.is_empty() {
                return Err(Error::EmptyVault);
            }
            ids
        }
    };
    let mut reports = Vec::with_capacity(ids.len());
    for id in ids {
        let path = root.join(SNAPSHOTS_DIR).join(&id);
        match fs::symlink_metadata(&path) {
            Ok(meta) if !is_link_or_reparse(&meta) && meta.is_dir() => {}
            Ok(_) => {
                return Err(Error::Corrupt(format!(
                    "snapshot {id} is not a real directory"
                )));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(Error::SnapshotNotFound(id));
            }
            Err(error) => return Err(Error::Io(error)),
        }
        reports.push((id.clone(), verify_snapshot_dir(&path, &id)?));
    }
    Ok(reports)
}

fn verify_snapshot_dir(dir: &Path, expected_id: &str) -> Result<VerifyReport> {
    let dir_meta = fs::symlink_metadata(dir)?;
    if is_link_or_reparse(&dir_meta) || !dir_meta.is_dir() {
        return Err(Error::Corrupt(
            "snapshot path is not a real directory".into(),
        ));
    }
    let manifest_path = dir.join(MANIFEST);
    let manifest_meta = fs::symlink_metadata(&manifest_path)
        .map_err(|e| Error::Corrupt(format!("manifest missing/unreadable: {e}")))?;
    if is_link_or_reparse(&manifest_meta) || !manifest_meta.is_file() {
        return Err(Error::Corrupt("manifest is not a regular file".into()));
    }
    if manifest_meta.len() > MAX_MANIFEST_BYTES {
        return Err(Error::Corrupt("manifest exceeds the size limit".into()));
    }
    let raw = read_limited(&manifest_path, MAX_MANIFEST_BYTES)
        .map_err(|e| Error::Corrupt(format!("manifest unreadable: {e}")))?;
    let manifest: Manifest = serde_json::from_slice(&raw)
        .map_err(|e| Error::Corrupt(format!("invalid manifest JSON: {e}")))?;
    validate_manifest(&manifest, expected_id)?;

    // Validate the entire manifest before opening any payload path.
    let data = dir.join(DATA_DIR);
    let data_meta = fs::symlink_metadata(&data)
        .map_err(|e| Error::Corrupt(format!("snapshot data directory unavailable: {e}")))?;
    if is_link_or_reparse(&data_meta) || !data_meta.is_dir() {
        return Err(Error::Corrupt(
            "snapshot data is not a real directory".into(),
        ));
    }
    let mut report = VerifyReport::default();
    let declared: BTreeSet<String> = manifest.files.iter().map(|f| f.path.clone()).collect();
    for entry in &manifest.files {
        let path = data.join(entry.path.split('/').collect::<PathBuf>());
        let metadata = match check_regular_path(&data, &path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                report.damaged.push(entry.path.clone());
                continue;
            }
            Err(error) => {
                return Err(Error::Corrupt(format!(
                    "unsafe or unreadable snapshot path {}: {error}",
                    entry.path
                )));
            }
        };
        report.checked += 1;
        if metadata.len() != entry.size {
            report.damaged.push(entry.path.clone());
            continue;
        }
        let (size, hash) = hash_file(&path)?;
        if size != entry.size || !hash.eq_ignore_ascii_case(&entry.sha256) {
            report.damaged.push(entry.path.clone());
        }
    }
    let mut actual = Vec::new();
    let mut visited_entries = 0usize;
    collect_files(&data, &data, &mut actual, &mut visited_entries, 0)?;
    for path in actual {
        if !declared.contains(&path) {
            report.extra.push(path);
        }
    }
    // Files at the snapshot root other than manifest.json and data/ are never payloads.
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name != MANIFEST && name != DATA_DIR {
            report.extra.push(name);
        }
    }
    report.verified = true;
    Ok(report)
}

fn validate_manifest(manifest: &Manifest, expected_id: &str) -> Result<()> {
    if manifest.format != SNAPSHOT_FORMAT || manifest.schema_version != SNAPSHOT_VERSION {
        return Err(Error::Corrupt(format!(
            "unsupported snapshot format/version: {}/{} (expected {SNAPSHOT_FORMAT}/{SNAPSHOT_VERSION}; legacy snapshots are not migrated automatically)",
            manifest.format, manifest.schema_version
        )));
    }
    if !is_safe_id(&manifest.snapshot_id) || manifest.snapshot_id != expected_id {
        return Err(Error::Corrupt(
            "manifest snapshot ID does not match its directory".into(),
        ));
    }
    validate_utc_timestamp(&manifest.created_at)
        .map_err(|e| Error::Corrupt(format!("invalid created_at timestamp: {e}")))?;
    if manifest.source.kind != "local-directory" {
        return Err(Error::Corrupt("unsupported source kind".into()));
    }
    if manifest.files.len() > MAX_FILES {
        return Err(Error::Corrupt(format!(
            "manifest exceeds {MAX_FILES} file entries"
        )));
    }
    let mut keys = BTreeMap::<String, &str>::new();
    for entry in &manifest.files {
        let components = validate_manifest_path(&entry.path)?;
        if entry.sha256.len() != 64 || !entry.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::Corrupt(format!(
                "invalid SHA-256 digest for {}",
                entry.path
            )));
        }
        let key = entry.path.nfc().collect::<String>().to_lowercase();
        if let Some(previous) = keys.insert(key.clone(), &entry.path) {
            return Err(Error::Corrupt(format!(
                "duplicate or case/normalization-colliding paths: {previous} and {}",
                entry.path
            )));
        }
        if components.len() > MAX_PATH_DEPTH {
            return Err(Error::Corrupt(format!(
                "path exceeds depth limit: {}",
                entry.path
            )));
        }
    }
    for key in keys.keys() {
        let mut prefix = String::new();
        let parts: Vec<_> = key.split('/').collect();
        for part in parts.iter().take(parts.len().saturating_sub(1)) {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            if keys.contains_key(&prefix) {
                return Err(Error::Corrupt(format!(
                    "manifest file path conflicts with a parent path: {prefix}"
                )));
            }
        }
    }
    Ok(())
}

fn validate_manifest_path(value: &str) -> Result<Vec<&str>> {
    if value.is_empty()
        || value.len() > MAX_PATH_BYTES
        || value.contains('\\')
        || value.starts_with('/')
    {
        return Err(Error::Corrupt(format!(
            "unsafe or non-normalized path: {value}"
        )));
    }
    let parts: Vec<_> = value.split('/').collect();
    if parts.len() > MAX_PATH_DEPTH
        || parts.iter().any(|part| {
            part.is_empty()
                || *part == "."
                || *part == ".."
                || part.ends_with([' ', '.'])
                || part
                    .chars()
                    .any(|ch| ch.is_control() || "<>:\"|?*".contains(ch))
                || is_windows_reserved_name(part)
        })
    {
        return Err(Error::Corrupt(format!(
            "unsafe or non-portable path: {value}"
        )));
    }
    let path = Path::new(value);
    if path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(Error::Corrupt(format!("unsafe relative path: {value}")));
    }
    Ok(parts)
}

fn is_windows_reserved_name(component: &str) -> bool {
    let base = component
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            base.strip_prefix(prefix).is_some_and(|suffix| {
                suffix.len() == 1 && matches!(suffix.as_bytes()[0], b'1'..=b'9')
            })
        })
}

fn validate_vault(vault: &Path) -> Result<PathBuf> {
    let root = resolve_vault_path(vault)?;
    let root_meta = fs::symlink_metadata(&root)
        .map_err(|e| Error::Invalid(format!("vault is missing or unavailable: {e}")))?;
    if is_link_or_reparse(&root_meta) || !root_meta.is_dir() {
        return Err(Error::Corrupt("vault root is not a real directory".into()));
    }
    let metadata_path = root.join(VAULT_META);
    let metadata = read_json_file::<VaultManifest>(&metadata_path, 64 * 1024)
        .map_err(|e| Error::Corrupt(format!("vault format marker is missing or invalid: {e}")))?;
    if metadata.format != VAULT_FORMAT
        || metadata.schema_version != VAULT_VERSION
        || Uuid::parse_str(&metadata.vault_id).is_err()
    {
        return Err(Error::Corrupt(
            "unsupported vault format or invalid vault ID".into(),
        ));
    }
    validate_utc_timestamp(&metadata.created_at)
        .map_err(|e| Error::Corrupt(format!("invalid vault timestamp: {e}")))?;
    for name in [SNAPSHOTS_DIR, STAGING_DIR] {
        let path = root.join(name);
        let md = fs::symlink_metadata(&path).map_err(|e| {
            Error::Corrupt(format!("required vault directory {name} is missing: {e}"))
        })?;
        if is_link_or_reparse(&md) || !md.is_dir() {
            return Err(Error::Corrupt(format!(
                "vault entry {name} is not a real directory"
            )));
        }
    }
    let lock_path = root.join(LOCK_FILE);
    match fs::symlink_metadata(&lock_path) {
        Ok(meta) if is_link_or_reparse(&meta) || !meta.is_file() => {
            return Err(Error::Corrupt(
                "operation lock path is not a regular file".into(),
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(Error::Io(e)),
    }
    Ok(root)
}

fn read_json_file<T: for<'de> Deserialize<'de>>(path: &Path, limit: u64) -> Result<T> {
    let metadata = fs::symlink_metadata(path)?;
    if is_link_or_reparse(&metadata) || !metadata.is_file() || metadata.len() > limit {
        return Err(Error::Corrupt(
            "metadata file is not a bounded regular file".into(),
        ));
    }
    let bytes = read_limited(path, limit)?;
    serde_json::from_slice(&bytes).map_err(|e| Error::Corrupt(e.to_string()))
}

fn read_limited(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let file = File::open(path)?;
    let mut bytes = Vec::with_capacity(usize::try_from(limit.min(64 * 1024)).unwrap_or(0));
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "file exceeds size limit",
        ));
    }
    Ok(bytes)
}

fn read_lock_record(path: &Path) -> Result<LockRecord> {
    read_json_file(path, 4096).map_err(|e| Error::Corrupt(format!("invalid operation lock: {e}")))
}

pub fn operation_state(vault: &Path) -> Result<OperationState> {
    let root = validate_vault(vault)?;
    let path = root.join(LOCK_FILE);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(OperationState::None),
        Err(error) => Err(Error::Io(error)),
        Ok(metadata) if is_link_or_reparse(&metadata) || !metadata.is_file() => Err(
            Error::Corrupt("operation lock is not a regular file".into()),
        ),
        Ok(_) => match read_lock_record(&path) {
            Ok(record) if process_is_alive(record.pid) => Ok(OperationState::Active {
                id: record.operation_id,
            }),
            Ok(record) => Ok(OperationState::Interrupted {
                id: record.operation_id,
            }),
            Err(_) => Ok(OperationState::Unknown),
        },
    }
}

pub fn staging_operations(vault: &Path) -> Result<Vec<StagingOperation>> {
    let root = validate_vault(vault)?;
    let state = operation_state(&root)?;
    let active_id = match state {
        OperationState::Active { id } => Some(id),
        _ => None,
    };
    let directory = root.join(STAGING_DIR);
    let mut operations = Vec::new();
    for entry in fs::read_dir(directory)? {
        if operations.len() >= MAX_DIRECTORY_ENTRIES {
            return Err(Error::Corrupt(
                "staging directory exceeds entry limit".into(),
            ));
        }
        let entry = entry?;
        let id = entry.file_name().to_string_lossy().into_owned();
        let metadata = fs::symlink_metadata(entry.path())?;
        if is_link_or_reparse(&metadata) || !metadata.is_dir() || !is_safe_id(&id) {
            return Err(Error::Corrupt(format!(
                "unexpected entry in staging directory: {id}"
            )));
        }
        operations.push(StagingOperation {
            state: if active_id.as_deref() == Some(&id) {
                StagingState::Active
            } else {
                StagingState::Interrupted
            },
            id,
        });
    }
    operations.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(operations)
}

fn copy_tree(
    root: &Path,
    current: &Path,
    destination: &Path,
    files: &mut Vec<FileEntry>,
    ignore_rules: &[String],
    visited_entries: &mut usize,
    depth: usize,
) -> Result<()> {
    if depth > MAX_PATH_DEPTH {
        return Err(Error::Invalid(
            "source tree exceeds directory depth limit".into(),
        ));
    }
    let mut children = Vec::new();
    for entry in fs::read_dir(current)? {
        *visited_entries = visited_entries
            .checked_add(1)
            .ok_or_else(|| Error::Invalid("source entry count overflow".into()))?;
        if *visited_entries > MAX_DIRECTORY_ENTRIES {
            return Err(Error::Invalid(format!(
                "source tree exceeds {MAX_DIRECTORY_ENTRIES} entries"
            )));
        }
        children.push(entry?);
        if children.len() > MAX_DIRECTORY_ENTRIES {
            return Err(Error::Invalid(
                "source directory exceeds entry limit".into(),
            ));
        }
    }
    children.sort_by_key(|entry| entry.file_name());
    for child in children {
        let path = child.path();
        let metadata = fs::symlink_metadata(&path)?;
        let relative = path
            .strip_prefix(root)
            .map_err(|_| Error::Invalid("source path escaped root".into()))?;
        let is_directory = metadata.is_dir() && !is_link_or_reparse(&metadata);
        if is_ignored(relative, is_directory, ignore_rules) {
            continue;
        }
        if is_link_or_reparse(&metadata) {
            return Err(Error::Invalid(format!(
                "symbolic links and reparse points are unsupported: {}",
                relative.display()
            )));
        }
        let relative_string = relative
            .to_str()
            .ok_or_else(|| Error::Invalid("non-Unicode filenames are unsupported".into()))?
            .replace(std::path::MAIN_SEPARATOR, "/");
        validate_manifest_path(&relative_string).map_err(|e| {
            Error::Invalid(format!("unsupported source path {relative_string}: {e}"))
        })?;
        let target = destination.join(relative);
        if metadata.is_dir() {
            create_private_dir(&target)?;
            copy_tree(
                root,
                &path,
                destination,
                files,
                ignore_rules,
                visited_entries,
                depth + 1,
            )?;
        } else if metadata.is_file() {
            let mut input = File::open(&path)?;
            let before = input.metadata()?;
            if file_link_count(&before) > 1 {
                return Err(Error::Invalid(format!(
                    "hard-linked source files are unsupported: {}",
                    path.display()
                )));
            }
            let mut output = create_new_private_file(&target)?;
            let mut hasher = Sha256::new();
            let mut size = 0u64;
            let mut buffer = [0u8; 64 * 1024];
            loop {
                let amount = input.read(&mut buffer)?;
                if amount == 0 {
                    break;
                }
                output.write_all(&buffer[..amount])?;
                hasher.update(&buffer[..amount]);
                size = size
                    .checked_add(amount as u64)
                    .ok_or_else(|| Error::Invalid("file size overflow".into()))?;
            }
            output.sync_all()?;
            let after = fs::symlink_metadata(&path)?;
            if is_link_or_reparse(&after)
                || !after.is_file()
                || before.len() != after.len()
                || before.modified().ok() != after.modified().ok()
                || size != after.len()
            {
                return Err(Error::Invalid(format!(
                    "source changed while copying: {relative_string}"
                )));
            }
            files.push(FileEntry {
                path: relative_string,
                size,
                sha256: format!("{:x}", hasher.finalize()),
            });
            if files.len() > MAX_FILES {
                return Err(Error::Invalid(format!(
                    "snapshot exceeds {MAX_FILES} files"
                )));
            }
        } else {
            return Err(Error::Invalid(format!(
                "unsupported filesystem entry: {relative_string}"
            )));
        }
    }
    Ok(())
}

fn read_ignore_rules(root: &Path) -> Result<Vec<String>> {
    let path = root.join(".backupignore");
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(Error::Io(error)),
        Ok(metadata) if is_link_or_reparse(&metadata) || !metadata.is_file() => Err(
            Error::Invalid(".backupignore must be a regular non-symlink file".into()),
        ),
        Ok(metadata) if metadata.len() > 1024 * 1024 => Err(Error::Invalid(
            ".backupignore exceeds the 1 MiB size limit".into(),
        )),
        Ok(_) => {
            let content = fs::read_to_string(path)
                .map_err(|e| Error::Invalid(format!(".backupignore must be UTF-8: {e}")))?;
            Ok(content
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
                .map(str::to_owned)
                .collect())
        }
    }
}

fn is_ignored(path: &Path, is_directory: bool, rules: &[String]) -> bool {
    let Some(relative) = path
        .to_str()
        .map(|s| s.replace(std::path::MAIN_SEPARATOR, "/"))
    else {
        return false;
    };
    rules.iter().any(|rule| {
        let directory_only = rule.ends_with('/');
        if directory_only && !is_directory {
            return false;
        }
        let pattern = rule.trim_end_matches('/');
        if pattern.contains('/') {
            glob_matches(pattern.as_bytes(), relative.as_bytes())
        } else {
            relative
                .split('/')
                .any(|component| glob_matches(pattern.as_bytes(), component.as_bytes()))
        }
    })
}

fn glob_matches(pattern: &[u8], value: &[u8]) -> bool {
    let (mut p, mut v, mut star, mut retry) = (0, 0, None, 0);
    while v < value.len() {
        if p < pattern.len() && (pattern[p] == b'?' || pattern[p] == value[v]) {
            p += 1;
            v += 1;
        } else if p < pattern.len() && pattern[p] == b'*' {
            star = Some(p);
            p += 1;
            retry = v;
        } else if let Some(star_position) = star {
            p = star_position + 1;
            retry += 1;
            v = retry;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == b'*' {
        p += 1;
    }
    p == pattern.len()
}

fn check_regular_path(root: &Path, path: &Path) -> io::Result<fs::Metadata> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path escaped snapshot data"))?;
    let mut current = root.to_path_buf();
    let components: Vec<_> = relative.components().collect();
    for (index, component) in components.iter().enumerate() {
        let Component::Normal(part) = component else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unsafe path component",
            ));
        };
        current.push(part);
        let metadata = fs::symlink_metadata(&current)?;
        if is_link_or_reparse(&metadata) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "symbolic link or reparse point",
            ));
        }
        if index + 1 < components.len() && !metadata.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "parent component is not a directory",
            ));
        }
        if index + 1 == components.len() {
            if !metadata.is_file() || file_link_count(&metadata) > 1 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "not a regular single-link file",
                ));
            }
            return Ok(metadata);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "empty file path",
    ))
}

fn collect_files(
    root: &Path,
    current: &Path,
    output: &mut Vec<String>,
    visited_entries: &mut usize,
    depth: usize,
) -> Result<()> {
    if depth > MAX_PATH_DEPTH {
        return Err(Error::Corrupt(
            "snapshot directory tree exceeds depth limit".into(),
        ));
    }
    let mut count = 0;
    for entry in fs::read_dir(current)? {
        *visited_entries = visited_entries
            .checked_add(1)
            .ok_or_else(|| Error::Corrupt("snapshot entry count overflow".into()))?;
        if *visited_entries > MAX_DIRECTORY_ENTRIES {
            return Err(Error::Corrupt(format!(
                "snapshot tree exceeds {MAX_DIRECTORY_ENTRIES} entries"
            )));
        }
        count += 1;
        if count > MAX_DIRECTORY_ENTRIES || output.len() >= MAX_FILES {
            return Err(Error::Corrupt("snapshot exceeds traversal limits".into()));
        }
        let entry = entry?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)?;
        if is_link_or_reparse(&metadata) {
            return Err(Error::Corrupt(format!(
                "symbolic link or reparse point in snapshot: {}",
                path.display()
            )));
        }
        if metadata.is_dir() {
            collect_files(root, &path, output, visited_entries, depth + 1)?;
        } else if metadata.is_file() && file_link_count(&metadata) <= 1 {
            let relative = path
                .strip_prefix(root)
                .map_err(|_| Error::Corrupt("snapshot path escaped data root".into()))?;
            let value = relative
                .to_str()
                .ok_or_else(|| Error::Corrupt("non-Unicode path in snapshot".into()))?
                .replace(std::path::MAIN_SEPARATOR, "/");
            output.push(value);
        } else {
            return Err(Error::Corrupt(
                "unsupported or hard-linked filesystem entry".into(),
            ));
        }
    }
    Ok(())
}

fn hash_file(path: &Path) -> Result<(u64, String)> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut size = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let amount = file.read(&mut buffer)?;
        if amount == 0 {
            break;
        }
        size = size
            .checked_add(amount as u64)
            .ok_or_else(|| Error::Corrupt("file size overflow".into()))?;
        hasher.update(&buffer[..amount]);
    }
    Ok((size, format!("{:x}", hasher.finalize())))
}

pub fn is_safe_id(value: &str) -> bool {
    Uuid::parse_str(value).is_ok() && value.len() == 36
}

fn now_rfc3339() -> Result<String> {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(|e| Error::Invalid(format!("system time formatting failed: {e}")))
}

fn validate_utc_timestamp(value: &str) -> std::result::Result<(), String> {
    let timestamp = OffsetDateTime::parse(value, &Rfc3339).map_err(|e| e.to_string())?;
    if !timestamp.offset().is_utc() {
        return Err("timestamp must use UTC (Z or +00:00)".into());
    }
    Ok(())
}

fn resolve_vault_path(path: &Path) -> Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    match fs::symlink_metadata(&normalized) {
        Ok(metadata) if is_link_or_reparse(&metadata) => {
            return Err(Error::Invalid(
                "vault root may not be a symbolic link or reparse point".into(),
            ));
        }
        Ok(metadata) if !metadata.is_dir() => {
            return Err(Error::Invalid("vault path is not a directory".into()));
        }
        Ok(_) => return Ok(normalized.canonicalize()?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(Error::Io(error)),
    }
    let mut ancestor = normalized.clone();
    let mut missing = Vec::new();
    while !ancestor.exists() {
        let name = ancestor
            .file_name()
            .ok_or_else(|| Error::Invalid("vault path has no existing ancestor".into()))?
            .to_os_string();
        missing.push(name);
        if !ancestor.pop() {
            return Err(Error::Invalid("vault path has no existing ancestor".into()));
        }
    }
    let mut resolved = ancestor.canonicalize()?;
    for component in missing.into_iter().rev() {
        resolved.push(component);
    }
    Ok(resolved)
}

fn create_private_dir_all(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700).create(path)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(path)
    }
}

fn create_private_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700).create(path)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir(path)
    }
}

fn set_private_dir_mode(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(path)?.permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(path, permissions)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

fn create_new_private_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn write_new_private_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = create_new_private_file(path)?;
    file.write_all(bytes)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    Ok(())
}

fn ensure_directory(parent: &Path, name: &str) -> Result<()> {
    let path = parent.join(name);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if is_link_or_reparse(&metadata) || !metadata.is_dir() => {
            Err(Error::Corrupt(format!("{name} is not a real directory")))
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            create_private_dir(&path)?;
            Ok(())
        }
        Err(error) => Err(Error::Io(error)),
    }
}

fn sync_tree_dirs(root: &Path) -> Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let metadata = fs::symlink_metadata(entry.path())?;
        if is_link_or_reparse(&metadata) {
            return Err(Error::Corrupt(
                "link found while synchronizing snapshot tree".into(),
            ));
        }
        if metadata.is_dir() {
            sync_tree_dirs(&entry.path())?;
        }
    }
    Ok(sync_directory(root)?)
}

fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        File::open(path)?.sync_all()
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?
            .sync_all()
    }
}

fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let from = CString::new(from.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in source path"))?;
        let to = CString::new(to.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in destination path"))?;
        // SAFETY: pointers are valid C strings; AT_FDCWD resolves the absolute paths.
        let result = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
    #[cfg(target_os = "macos")]
    {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let from = CString::new(from.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in source path"))?;
        let to = CString::new(to.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in destination path"))?;
        // SAFETY: pointers are valid C strings; RENAME_EXCL prevents destination replacement.
        let result = unsafe {
            libc::renameatx_np(
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                libc::RENAME_EXCL,
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
    #[cfg(windows)]
    {
        use std::{os::windows::ffi::OsStrExt, ptr};
        use windows_sys::Win32::Storage::FileSystem::MoveFileW;
        let from: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
        let to: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: both UTF-16 buffers are NUL-terminated and live for the call.
        let result = unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) };
        if result != 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

fn is_link_or_reparse(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        return metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0;
    }
    #[allow(unreachable_code)]
    false
}

fn file_link_count(metadata: &fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        metadata.nlink()
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        u64::from(metadata.number_of_links())
    }
}

fn process_is_alive(pid: u32) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    #[cfg(unix)]
    {
        use std::io::ErrorKind;
        // SAFETY: kill(pid, 0) only probes process existence and has no signal side effects.
        let result = unsafe { libc::kill(pid as libc::pid_t, 0) };
        if result == 0 {
            return true;
        }
        io::Error::last_os_error().kind() == ErrorKind::PermissionDenied
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: this opens a query-only handle for the given process and closes it below.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return io::Error::last_os_error().raw_os_error() == Some(5);
        }
        // SAFETY: handle is non-null and returned by OpenProcess.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };
        return true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, thread, time::Duration};
    use tempfile::tempdir;

    fn initialized(temp: &Path) -> (PathBuf, PathBuf) {
        let source = temp.join("source");
        let vault = temp.join("vault");
        fs::create_dir(&source).unwrap();
        init_vault(&vault).unwrap();
        (source, vault)
    }

    fn create(source: &Path, vault: &Path) -> String {
        create_snapshot(source, vault).unwrap().id
    }

    #[test]
    fn init_is_explicit_and_idempotent() {
        let temp = tempdir().unwrap();
        let vault = temp.path().join("vault");
        assert!(matches!(list_snapshots(&vault), Err(Error::Invalid(_))));
        init_vault(&vault).unwrap();
        init_vault(&vault).unwrap();
        assert_eq!(list_snapshots(&vault).unwrap(), Vec::<String>::new());
        assert!(matches!(verify(&vault, None), Err(Error::EmptyVault)));
    }

    #[test]
    fn refuses_to_initialize_nonempty_unmarked_directory() {
        let temp = tempdir().unwrap();
        let vault = temp.path().join("vault");
        fs::create_dir(&vault).unwrap();
        fs::write(vault.join("user-data"), "keep").unwrap();
        assert!(matches!(init_vault(&vault), Err(Error::Corrupt(_))));
        assert_eq!(fs::read_to_string(vault.join("user-data")).unwrap(), "keep");
    }

    #[test]
    fn rejects_missing_or_incomplete_vaults() {
        let temp = tempdir().unwrap();
        let missing = temp.path().join("missing");
        assert!(verify(&missing, None).is_err());
        let (source, vault) = initialized(temp.path());
        fs::remove_dir(vault.join(SNAPSHOTS_DIR)).unwrap();
        assert!(list_snapshots(&vault).is_err());
        assert!(create_snapshot(&source, &vault).is_err());
    }

    #[test]
    fn creates_new_layout_and_user_manifest_filename_is_data() {
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        fs::write(source.join(MANIFEST), "user content").unwrap();
        let id = create(&source, &vault);
        let root = vault.join(SNAPSHOTS_DIR).join(id);
        assert_eq!(
            fs::read_to_string(root.join(DATA_DIR).join(MANIFEST)).unwrap(),
            "user content"
        );
        assert!(root.join(MANIFEST).is_file());
        assert!(verify(&vault, None).unwrap()[0].1.is_clean());
    }

    #[test]
    fn verification_reports_damage_extra_and_empty_is_not_success() {
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        fs::write(source.join("file"), "original").unwrap();
        let id = create(&source, &vault);
        let data = vault.join(SNAPSHOTS_DIR).join(id).join(DATA_DIR);
        fs::write(data.join("file"), "changed").unwrap();
        fs::write(data.join("extra"), "unexpected").unwrap();
        let report = &verify(&vault, None).unwrap()[0].1;
        assert!(report.verified);
        assert!(!report.is_clean());
        assert_eq!(report.damaged, vec!["file"]);
        assert_eq!(report.extra, vec!["extra"]);
        assert!(matches!(
            verify(&vault, Some("00000000-0000-4000-8000-000000000000")),
            Err(Error::SnapshotNotFound(_))
        ));
    }

    #[test]
    fn malformed_snapshot_entries_are_not_silently_skipped() {
        let temp = tempdir().unwrap();
        let (_source, vault) = initialized(temp.path());
        fs::write(vault.join(SNAPSHOTS_DIR).join("not-a-snapshot"), "x").unwrap();
        assert!(matches!(list_snapshots(&vault), Err(Error::Corrupt(_))));
    }

    #[test]
    fn missing_snapshot_files_are_reported_as_damage() {
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        fs::write(source.join("file"), "contents").unwrap();
        let id = create(&source, &vault);
        fs::remove_file(
            vault
                .join(SNAPSHOTS_DIR)
                .join(&id)
                .join(DATA_DIR)
                .join("file"),
        )
        .unwrap();
        let report = verify(&vault, Some(&id)).unwrap().remove(0).1;
        assert!(report.verified);
        assert_eq!(report.damaged, vec!["file"]);
        assert!(!report.is_clean());
    }

    #[test]
    fn corrupt_staging_is_never_published() {
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        fs::write(source.join("file"), "intact").unwrap();
        let error = create_snapshot_with_hook(&source, &vault, |point, _stage, data| {
            if point == CreatePoint::BeforeVerify {
                fs::write(data.join("file"), "corrupt").unwrap();
            }
            Ok(())
        });
        assert!(matches!(error, Err(Error::Corrupt(_))));
        assert!(list_snapshots(&vault).unwrap().is_empty());
        assert_eq!(staging_operations(&vault).unwrap().len(), 1);
    }

    #[test]
    fn prepublication_failure_is_not_published_and_stage_is_preserved() {
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        let result = create_snapshot_with_hook(&source, &vault, |point, _, _| {
            if point == CreatePoint::BeforePublish {
                return Err(io::Error::other("injected pre-publish failure"));
            }
            Ok(())
        });
        assert!(result.is_err());
        assert!(list_snapshots(&vault).unwrap().is_empty());
        assert_eq!(staging_operations(&vault).unwrap().len(), 1);
    }

    #[test]
    fn manifest_write_failure_is_not_published_and_stage_is_preserved() {
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        let result = create_snapshot_with_hook(&source, &vault, |point, _, _| {
            if point == CreatePoint::BeforeManifestWrite {
                return Err(io::Error::other("injected manifest write failure"));
            }
            Ok(())
        });
        assert!(result.is_err());
        assert!(list_snapshots(&vault).unwrap().is_empty());
        assert_eq!(staging_operations(&vault).unwrap().len(), 1);
    }

    #[test]
    fn post_rename_failure_is_reported_as_published_uncertain() {
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        let result = create_snapshot_with_hook(&source, &vault, |point, _, _| {
            if point == CreatePoint::AfterRenameBeforeSync {
                return Err(io::Error::other("injected directory sync failure"));
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(
            result.state,
            PublicationState::PublishedWithUncertainDurability
        );
        assert_eq!(list_snapshots(&vault).unwrap(), vec![result.id]);
    }

    #[test]
    fn version_hash_timestamp_duplicate_and_unsafe_paths_are_rejected() {
        let valid_hash = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let id = Uuid::new_v4().to_string();
        let manifest = |created_at: &str, paths: Vec<(&str, &str)>| Manifest {
            format: SNAPSHOT_FORMAT.into(),
            schema_version: SNAPSHOT_VERSION,
            snapshot_id: id.clone(),
            created_at: created_at.into(),
            source: Source {
                kind: "local-directory".into(),
            },
            files: paths
                .into_iter()
                .map(|(path, hash)| FileEntry {
                    path: path.into(),
                    size: 0,
                    sha256: hash.into(),
                })
                .collect(),
        };
        assert!(validate_manifest(&manifest("2026-02-31T00:00:00Z", vec![]), &id).is_err());
        assert!(
            validate_manifest(&manifest("2026-01-01T00:00:00Z", vec![("a", "bad")]), &id).is_err()
        );
        assert!(
            validate_manifest(
                &manifest("2026-01-01T00:00:00Z", vec![("../escape", valid_hash)]),
                &id
            )
            .is_err()
        );
        assert!(
            validate_manifest(
                &manifest(
                    "2026-01-01T00:00:00Z",
                    vec![("A", valid_hash), ("a", valid_hash)]
                ),
                &id
            )
            .is_err()
        );
        assert!(
            validate_manifest(
                &manifest(
                    "2026-01-01T00:00:00Z",
                    vec![("a", valid_hash), ("a/b", valid_hash)]
                ),
                &id
            )
            .is_err()
        );
        assert!(
            validate_manifest(
                &manifest("2026-01-01T00:00:00Z", vec![("file:stream", valid_hash)]),
                &id
            )
            .is_err()
        );
        assert!(
            validate_manifest(
                &manifest("2026-01-01T00:00:00Z", vec![("file\\name", valid_hash)]),
                &id
            )
            .is_err()
        );
        assert!(
            validate_manifest(
                &manifest("2026-01-01T00:00:00Z", vec![("CON.txt", valid_hash)]),
                &id
            )
            .is_err()
        );
        assert!(
            validate_manifest(
                &manifest(
                    "2026-01-01T00:00:00Z",
                    vec![("é", valid_hash), ("e\u{301}", valid_hash)]
                ),
                &id
            )
            .is_err()
        );
    }

    #[test]
    fn manifest_symlink_and_intermediate_symlink_are_rejected_before_hashing() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let temp = tempdir().unwrap();
            let (source, vault) = initialized(temp.path());
            let id = create(&source, &vault);
            let snapshot = vault.join(SNAPSHOTS_DIR).join(&id);
            let outside = temp.path().join("outside");
            fs::write(&outside, "secret").unwrap();
            fs::remove_file(snapshot.join(MANIFEST)).unwrap();
            symlink(&outside, snapshot.join(MANIFEST)).unwrap();
            assert!(matches!(verify(&vault, Some(&id)), Err(Error::Corrupt(_))));

            fs::remove_file(snapshot.join(MANIFEST)).unwrap();
            let mut m = Manifest {
                format: SNAPSHOT_FORMAT.into(),
                schema_version: SNAPSHOT_VERSION,
                snapshot_id: id.clone(),
                created_at: now_rfc3339().unwrap(),
                source: Source {
                    kind: "local-directory".into(),
                },
                files: vec![FileEntry {
                    path: "linked/secret".into(),
                    size: 6,
                    sha256: format!("{:x}", Sha256::digest(b"secret")),
                }],
            };
            let bytes = serde_json::to_vec(&m).unwrap();
            fs::write(snapshot.join(MANIFEST), bytes).unwrap();
            symlink(temp.path(), snapshot.join(DATA_DIR).join("linked")).unwrap();
            assert!(matches!(verify(&vault, Some(&id)), Err(Error::Corrupt(_))));
            m.files.clear();
        }
    }

    #[test]
    fn legacy_snapshot_version_is_explicitly_rejected() {
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        let id = create(&source, &vault);
        let path = vault.join(SNAPSHOTS_DIR).join(&id).join(MANIFEST);
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        value["schema_version"] = serde_json::json!(1);
        fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(matches!(verify(&vault, Some(&id)), Err(Error::Corrupt(_))));
    }

    #[test]
    fn source_links_and_vault_links_are_rejected() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let temp = tempdir().unwrap();
            let (source, vault) = initialized(temp.path());
            fs::write(temp.path().join("outside"), "secret").unwrap();
            symlink(temp.path().join("outside"), source.join("link")).unwrap();
            assert!(create_snapshot(&source, &vault).is_err());
            let link = temp.path().join("vault-link");
            symlink(&vault, &link).unwrap();
            assert!(list_snapshots(&link).is_err());
        }
    }

    #[test]
    fn vault_internal_directory_links_are_rejected() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let temp = tempdir().unwrap();
            let (_source, vault) = initialized(temp.path());
            fs::remove_dir(vault.join(SNAPSHOTS_DIR)).unwrap();
            symlink(temp.path(), vault.join(SNAPSHOTS_DIR)).unwrap();
            assert!(matches!(list_snapshots(&vault), Err(Error::Corrupt(_))));
        }
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_snapshot_files_do_not_verify_successfully() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        fs::write(source.join("file"), "contents").unwrap();
        let id = create(&source, &vault);
        let file = vault
            .join(SNAPSHOTS_DIR)
            .join(&id)
            .join(DATA_DIR)
            .join("file");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o0)).unwrap();
        let result = verify(&vault, Some(&id));
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(result.is_err());
    }

    #[cfg(unix)]
    #[test]
    fn hard_linked_snapshot_payload_is_rejected() {
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        fs::write(source.join("file"), "contents").unwrap();
        let id = create(&source, &vault);
        let snapshot = vault.join(SNAPSHOTS_DIR).join(&id);
        let payload = snapshot.join(DATA_DIR).join("file");
        fs::hard_link(&payload, snapshot.join(DATA_DIR).join("second-link")).unwrap();
        assert!(matches!(verify(&vault, Some(&id)), Err(Error::Corrupt(_))));
    }

    #[test]
    fn concurrent_snapshot_creation_is_serialized() {
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        let source_thread = source.clone();
        let vault_thread = vault.clone();
        let (ready_tx, ready_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let thread = thread::spawn(move || {
            create_snapshot_with_hook(&source_thread, &vault_thread, |point, _, _| {
                if point == CreatePoint::BeforeManifestWrite {
                    ready_tx.send(()).unwrap();
                    resume_rx.recv().unwrap();
                }
                Ok(())
            })
        });
        ready_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(
            create_snapshot(&source, &vault),
            Err(Error::Busy(_))
        ));
        resume_tx.send(()).unwrap();
        assert!(thread.join().unwrap().is_ok());
        assert_eq!(list_snapshots(&vault).unwrap().len(), 1);
    }

    #[test]
    fn reports_abandoned_staging_and_stale_lock() {
        let temp = tempdir().unwrap();
        let (_source, vault) = initialized(temp.path());
        let id = Uuid::new_v4().to_string();
        create_private_dir(&vault.join(STAGING_DIR).join(&id)).unwrap();
        fs::write(
            vault.join(LOCK_FILE),
            serde_json::to_vec(&LockRecord {
                pid: u32::MAX,
                operation_id: id.clone(),
            })
            .unwrap(),
        )
        .unwrap();
        assert!(matches!(
            operation_state(&vault).unwrap(),
            OperationState::Interrupted { .. }
        ));
        assert_eq!(
            staging_operations(&vault).unwrap()[0].state,
            StagingState::Interrupted
        );
    }

    #[test]
    fn source_vault_overlap_is_rejected_without_mutating_source() {
        let temp = tempdir().unwrap();
        let source = temp.path().join("source");
        fs::create_dir(&source).unwrap();
        assert!(create_snapshot(&source, &source.join("vault")).is_err());
        assert_eq!(fs::read_dir(&source).unwrap().count(), 0);
    }

    #[test]
    fn ignore_patterns_apply_during_snapshot_creation() {
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        fs::create_dir(source.join("cache")).unwrap();
        fs::write(source.join("cache/tmp"), "skip").unwrap();
        fs::write(source.join("keep"), "keep").unwrap();
        fs::write(source.join(".backupignore"), "cache/\n").unwrap();
        let id = create(&source, &vault);
        let report = verify(&vault, Some(&id)).unwrap().remove(0).1;
        assert!(report.is_clean());
        assert_eq!(report.checked, 2);
    }
}
