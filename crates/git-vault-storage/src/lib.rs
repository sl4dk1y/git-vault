//! Local immutable snapshots with explicit vault initialization and verification.

use git_vault_core::GitHubMetadata;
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

mod github;
mod remote;
pub use github::create_github_snapshot;
use github::validate_github_metadata;
pub use remote::{
    AssetSource, MAX_ASSET_BYTES, MAX_ASSETS, MAX_ASSETS_BYTES, RemoteAsset, RemoteCapture,
    RemoteMetadata, RemoteSnapshot, create_remote_snapshot, restore_remote_payloads,
    verified_remote_snapshot,
};

const VAULT_FORMAT: &str = "git-vault-vault";
const VAULT_VERSION: u32 = 1;
const SNAPSHOT_FORMAT: &str = "git-vault-local-snapshot";
const SNAPSHOT_VERSION: u32 = 2;
const GIT_SNAPSHOT_FORMAT: &str = "git-vault-git-snapshot";
const GIT_SNAPSHOT_VERSION: u32 = 3;
const GITHUB_SNAPSHOT_FORMAT: &str = "git-vault-github-metadata";
const GITHUB_SNAPSHOT_VERSION: u32 = 4;
const REMOTE_FORMAT: &str = "git-vault-github-backup";
const REMOTE_VERSION: u32 = 5;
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
const MAX_IGNORE_RULES: usize = 256;
const MAX_IGNORE_PATTERN_BYTES: usize = 4096;
const MAX_IGNORE_WILDCARDS: usize = 128;
const MAX_IGNORE_MATCH_COST: u64 = 100_000_000;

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<GitSnapshotMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github: Option<GitHubMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<RemoteMetadata>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitSnapshotMetadata {
    pub bundle_path: String,
    pub git_version: String,
    pub object_format: String,
    pub refs: Vec<GitRef>,
    pub head: GitHead,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GitRef {
    pub name: String,
    pub object_id: String,
    pub peeled_object_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHead {
    pub symbolic_ref: Option<String>,
    pub object_id: String,
}

#[derive(Debug)]
pub struct VerifiedGitBundle {
    pub path: PathBuf,
    pub metadata: GitSnapshotMetadata,
    pub size: u64,
    pub sha256: String,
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
pub enum RestoreState {
    DryRunReady,
    Published,
    PublishedWithUncertainDurability,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RestorePoint {
    AfterVerify,
    BeforePublish,
    AfterRenameBeforeSync,
}

#[derive(Debug)]
pub struct RestoreResult {
    pub files: usize,
    pub bytes: u64,
    pub state: RestoreState,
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
    path: Option<PathBuf>,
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
                    path: Some(path),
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

    fn release(self) -> io::Result<()> {
        self.release_with_hook(|_| {})
    }

    fn release_with_hook(mut self, after_unlink: impl FnOnce(&Path)) -> io::Result<()> {
        self.file.take();
        // Clear ownership before unlinking. If another operation creates the same
        // pathname after unlink, Drop must not remove that new operation's lock.
        let path = self
            .path
            .take()
            .ok_or_else(|| io::Error::other("operation lock was already released"))?;
        fs::remove_file(&path)?;
        after_unlink(&path);
        Ok(())
    }
}

impl Drop for VaultLock {
    fn drop(&mut self) {
        self.file.take();
        if let Some(path) = self.path.take() {
            let _ = fs::remove_file(path);
        }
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

/// Store a self-contained Git bundle in snapshot schema v3. The caller validates
/// the bundle from its staged location before the manifest is written.
pub fn create_git_snapshot(
    vault: &Path,
    bundle_source: &Path,
    metadata: GitSnapshotMetadata,
    validate_bundle: impl FnOnce(&Path) -> std::result::Result<(), String>,
) -> Result<SnapshotCreation> {
    let root = validate_vault(vault)?;
    let source_meta = fs::symlink_metadata(bundle_source)?;
    if is_link_or_reparse(&source_meta)
        || !source_meta.is_file()
        || file_link_count(bundle_source, &source_meta)? > 1
    {
        return Err(Error::Invalid(
            "Git bundle source must be a regular single-link file".into(),
        ));
    }
    validate_git_metadata(&metadata)?;
    let id = Uuid::new_v4().to_string();
    let lock = VaultLock::acquire(&root, &id)?;
    let staging_root = root.join(STAGING_DIR);
    let snapshots_root = root.join(SNAPSHOTS_DIR);
    ensure_directory(&root, STAGING_DIR)?;
    ensure_directory(&root, SNAPSHOTS_DIR)?;
    let stage = staging_root.join(&id);
    create_private_dir(&stage)?;
    let data = stage.join(DATA_DIR);
    create_private_dir(&data)?;

    let prepared = (|| {
        let git_dir = data.join("git");
        create_private_dir(&git_dir)?;
        let bundle_relative = "git/repository.bundle";
        let bundle = git_dir.join("repository.bundle");
        let file = copy_and_hash_file(bundle_source, &bundle, bundle_relative)?;
        validate_bundle(&bundle).map_err(|detail| {
            Error::Corrupt(format!("staged Git bundle failed verification: {detail}"))
        })?;
        let manifest = Manifest {
            format: GIT_SNAPSHOT_FORMAT.into(),
            schema_version: GIT_SNAPSHOT_VERSION,
            snapshot_id: id.clone(),
            created_at: now_rfc3339()?,
            source: Source {
                kind: "git-repository".into(),
            },
            files: vec![file],
            git: Some(metadata),
            github: None,
            remote: None,
        };
        validate_manifest(&manifest, &id)?;
        let bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|error| Error::Invalid(format!("manifest serialization failed: {error}")))?;
        if bytes.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(Error::Invalid("manifest exceeds the size limit".into()));
        }
        write_new_private_file(&stage.join(MANIFEST), &bytes)?;
        sync_tree_dirs(&stage)?;
        sync_directory(&staging_root)?;
        let report = verify_snapshot_dir(&stage, &id)?;
        if !report.is_clean() {
            return Err(Error::Corrupt(
                "staged Git snapshot failed verification".into(),
            ));
        }
        Ok(())
    })();
    if let Err(error) = prepared {
        let _ = lock.release();
        return Err(error);
    }

    let published = snapshots_root.join(&id);
    rename_noreplace(&stage, &published)?;
    let sync_result = sync_directory(&staging_root).and_then(|_| sync_directory(&snapshots_root));
    let lock_result = lock.release();
    let durability_detail = sync_result
        .err()
        .map(|error| error.to_string())
        .or_else(|| {
            lock_result.err().map(|error| {
                format!("snapshot is published; operation lock cleanup failed: {error}")
            })
        })
        .or_else(directory_sync_warning);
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

fn copy_and_hash_file(source: &Path, target: &Path, relative_path: &str) -> Result<FileEntry> {
    let mut input = File::open(source)?;
    let before = input.metadata()?;
    if file_link_count(source, &before)? > 1 {
        return Err(Error::Invalid("Git bundle source is hard-linked".into()));
    }
    let mut output = create_new_private_file(target)?;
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
            .ok_or_else(|| Error::Invalid("Git bundle size overflow".into()))?;
    }
    output
        .sync_all()
        .map_err(|error| io_context(error, "sync Git bundle copy", target))?;
    let after = fs::symlink_metadata(source)?;
    if is_link_or_reparse(&after)
        || !after.is_file()
        || before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
        || size != after.len()
    {
        return Err(Error::Invalid("Git bundle changed while copying".into()));
    }
    Ok(FileEntry {
        path: relative_path.into(),
        size,
        sha256: format!("{:x}", hasher.finalize()),
    })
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
        let mut ignore_rules = read_ignore_rules(&src)?;
        let mut files = Vec::new();
        let mut visited_entries = 0usize;
        copy_tree(
            &src,
            &src,
            &data,
            &mut files,
            &mut ignore_rules,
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
            git: None,
            github: None,
            remote: None,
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
    let durability_detail = sync_result
        .err()
        .map(|e| e.to_string())
        .or_else(|| {
            lock_result
                .err()
                .map(|e| format!("snapshot is published; operation lock cleanup failed: {e}"))
        })
        .or_else(directory_sync_warning);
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

/// Restore a verified local snapshot into a new destination directory.
/// The destination's parent must already exist; failures before publication preserve staging.
pub fn restore_snapshot(
    vault: &Path,
    snapshot_id: &str,
    destination: &Path,
    dry_run: bool,
) -> Result<RestoreResult> {
    restore_snapshot_with_hook(vault, snapshot_id, destination, dry_run, |_, _, _| Ok(()))
}

fn restore_snapshot_with_hook(
    vault: &Path,
    snapshot_id: &str,
    destination: &Path,
    dry_run: bool,
    mut hook: impl FnMut(RestorePoint, &Path, &Path) -> io::Result<()>,
) -> Result<RestoreResult> {
    if !is_safe_id(snapshot_id) {
        return Err(Error::Invalid("invalid snapshot ID".into()));
    }
    let root = validate_vault(vault)?;
    let snapshot = root.join(SNAPSHOTS_DIR).join(snapshot_id);
    match fs::symlink_metadata(&snapshot) {
        Ok(metadata) if !is_link_or_reparse(&metadata) && metadata.is_dir() => {}
        Ok(_) => {
            return Err(Error::Corrupt(
                "snapshot path is not a real directory".into(),
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(Error::SnapshotNotFound(snapshot_id.to_owned()));
        }
        Err(error) => return Err(Error::Io(error)),
    }

    let initial_report = verify_snapshot_dir(&snapshot, snapshot_id)?;
    if !initial_report.is_clean() {
        return Err(Error::Corrupt(format!(
            "snapshot verification failed (checked {}, damaged {}, extra {})",
            initial_report.checked,
            initial_report.damaged.len(),
            initial_report.extra.len()
        )));
    }
    hook(RestorePoint::AfterVerify, &snapshot, destination)?;
    // Read and validate again after the full verify. Every payload is then hashed
    // while copying, so a change between verification and restore cannot pass silently.
    let manifest = read_snapshot_manifest(&snapshot, snapshot_id)?;
    if manifest.git.is_some() {
        return Err(Error::Invalid(
            "Git bundle snapshots must be restored with the Git restore command".into(),
        ));
    }
    let resolved_destination = resolve_new_destination(destination)?;
    if resolved_destination.starts_with(&root) || root.starts_with(&resolved_destination) {
        return Err(Error::Invalid(
            "destination and vault must not contain one another".into(),
        ));
    }
    let total_bytes = manifest.files.iter().try_fold(0u64, |total, file| {
        total
            .checked_add(file.size)
            .ok_or_else(|| Error::Corrupt("snapshot total size overflow".into()))
    })?;
    let files = manifest.files.len();
    if dry_run {
        return Ok(RestoreResult {
            files,
            bytes: total_bytes,
            state: RestoreState::DryRunReady,
            durability_detail: None,
        });
    }

    let parent = resolved_destination
        .parent()
        .ok_or_else(|| Error::Invalid("destination must have a parent directory".into()))?;
    let name = resolved_destination
        .file_name()
        .ok_or_else(|| Error::Invalid("destination must name a directory".into()))?
        .to_string_lossy();
    let stage = parent.join(format!(".{name}.git-vault-restore-{}", Uuid::new_v4()));
    create_private_dir(&stage)?;
    let data = snapshot.join(DATA_DIR);
    for entry in &manifest.files {
        restore_file(&data, &stage, entry)?;
    }
    verify_restored_tree(&stage, &manifest.files)?;
    hook(RestorePoint::BeforePublish, &stage, &resolved_destination)?;
    sync_tree_dirs(&stage)?;
    sync_directory(parent)?;
    match rename_noreplace(&stage, &resolved_destination) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            return Err(Error::Invalid(
                "destination was created concurrently; no data was overwritten".into(),
            ));
        }
        Err(error) => return Err(Error::Io(error)),
    }
    let durability_detail = hook(
        RestorePoint::AfterRenameBeforeSync,
        &stage,
        &resolved_destination,
    )
    .and_then(|_| sync_directory(parent))
    .err()
    .map(|error| error.to_string())
    .or_else(directory_sync_warning);
    Ok(RestoreResult {
        files,
        bytes: total_bytes,
        state: if durability_detail.is_some() {
            RestoreState::PublishedWithUncertainDurability
        } else {
            RestoreState::Published
        },
        durability_detail,
    })
}

fn read_snapshot_manifest(dir: &Path, expected_id: &str) -> Result<Manifest> {
    let path = dir.join(MANIFEST);
    let metadata = fs::symlink_metadata(&path)
        .map_err(|error| Error::Corrupt(format!("manifest unavailable: {error}")))?;
    if is_link_or_reparse(&metadata) || !metadata.is_file() || metadata.len() > MAX_MANIFEST_BYTES {
        return Err(Error::Corrupt(
            "manifest is unsafe or exceeds its size limit".into(),
        ));
    }
    let raw = read_limited(&path, MAX_MANIFEST_BYTES)
        .map_err(|error| Error::Corrupt(format!("manifest unreadable: {error}")))?;
    let manifest: Manifest = serde_json::from_slice(&raw)
        .map_err(|error| Error::Corrupt(format!("invalid manifest JSON: {error}")))?;
    validate_manifest(&manifest, expected_id)?;
    Ok(manifest)
}

fn resolve_new_destination(path: &Path) -> Result<PathBuf> {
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
    let parent = normalized
        .parent()
        .ok_or_else(|| Error::Invalid("destination must have a parent directory".into()))?;
    let name = normalized
        .file_name()
        .ok_or_else(|| Error::Invalid("destination must name a directory".into()))?;
    let portable_name = name
        .to_str()
        .ok_or_else(|| Error::Invalid("destination name must be Unicode".into()))?;
    validate_manifest_path(portable_name)
        .map_err(|error| Error::Invalid(format!("unsupported destination name: {error}")))?;
    let mut prefix = PathBuf::new();
    for component in parent.components() {
        prefix.push(component.as_os_str());
        // A Windows drive or UNC prefix is not a filesystem path until the root
        // separator is appended. Check the complete root on the next iteration.
        if matches!(component, Component::Prefix(_)) {
            continue;
        }
        let metadata = fs::symlink_metadata(&prefix)
            .map_err(|error| io_context(error, "inspect destination parent", &prefix))?;
        if is_link_or_reparse(&metadata) && !is_trusted_platform_path_alias(&prefix)? {
            return Err(Error::Invalid(format!(
                "destination parent contains a symbolic link or reparse point: {}",
                prefix.display()
            )));
        }
    }
    let resolved_parent = parent.canonicalize()?;
    if !resolved_parent.is_dir() {
        return Err(Error::Invalid(
            "destination parent is not a directory".into(),
        ));
    }
    let destination = resolved_parent.join(name);
    match fs::symlink_metadata(&destination) {
        Ok(_) => Err(Error::Invalid(
            "destination already exists; restore never overwrites".into(),
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(destination),
        Err(error) => Err(Error::Io(error)),
    }
}

fn is_trusted_platform_path_alias(path: &Path) -> io::Result<bool> {
    #[cfg(target_os = "macos")]
    {
        if path == Path::new("/var") || path == Path::new("/tmp") {
            return Ok(true);
        }
    }
    let _ = path;
    Ok(false)
}

fn restore_file(source_root: &Path, destination_root: &Path, entry: &FileEntry) -> Result<()> {
    let relative = entry.path.split('/').collect::<PathBuf>();
    let source = source_root.join(&relative);
    let metadata = check_regular_path(source_root, &source)
        .map_err(|error| Error::Corrupt(format!("unsafe snapshot file {}: {error}", entry.path)))?;
    let before = metadata;
    let mut input = File::open(&source)?;
    let mut parent = destination_root.to_path_buf();
    if let Some(relative_parent) = relative.parent() {
        for component in relative_parent.components() {
            let Component::Normal(part) = component else {
                return Err(Error::Corrupt("unsafe restore path component".into()));
            };
            parent.push(part);
            match fs::symlink_metadata(&parent) {
                Ok(metadata) if is_link_or_reparse(&metadata) || !metadata.is_dir() => {
                    return Err(Error::Invalid("unsafe restore staging directory".into()));
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    create_private_dir(&parent)?
                }
                Err(error) => return Err(Error::Io(error)),
            }
        }
    }
    let filename = relative
        .file_name()
        .ok_or_else(|| Error::Corrupt("empty restore path".into()))?;
    let output_path = parent.join(filename);
    let mut output = create_new_private_file(&output_path)?;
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
            .ok_or_else(|| Error::Corrupt("restored file size overflow".into()))?;
    }
    output.sync_all()?;
    let after = fs::symlink_metadata(&source)?;
    let digest = format!("{:x}", hasher.finalize());
    if is_link_or_reparse(&after)
        || !after.is_file()
        || before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
        || size != entry.size
        || !digest.eq_ignore_ascii_case(&entry.sha256)
    {
        return Err(Error::Corrupt(format!(
            "snapshot file changed or failed hash verification during restore: {}",
            entry.path
        )));
    }
    Ok(())
}

fn verify_restored_tree(root: &Path, entries: &[FileEntry]) -> Result<()> {
    let mut expected = BTreeSet::new();
    for entry in entries {
        let path = root.join(entry.path.split('/').collect::<PathBuf>());
        let metadata = check_regular_path(root, &path).map_err(|error| {
            Error::Corrupt(format!("restored file {} is unsafe: {error}", entry.path))
        })?;
        if metadata.len() != entry.size {
            return Err(Error::Corrupt(format!(
                "restored file size mismatch: {}",
                entry.path
            )));
        }
        let (size, hash) = hash_file(&path)?;
        if size != entry.size || !hash.eq_ignore_ascii_case(&entry.sha256) {
            return Err(Error::Corrupt(format!(
                "restored file hash mismatch: {}",
                entry.path
            )));
        }
        expected.insert(entry.path.clone());
    }
    let mut actual = Vec::new();
    let mut visited = 0;
    collect_files(root, root, &mut actual, &mut visited, 0)?;
    if actual.len() != expected.len() || actual.iter().any(|path| !expected.contains(path)) {
        return Err(Error::Corrupt(
            "restored staging tree differs from the manifest".into(),
        ));
    }
    Ok(())
}

pub fn verified_git_bundle(vault: &Path, snapshot_id: &str) -> Result<Option<VerifiedGitBundle>> {
    if !is_safe_id(snapshot_id) {
        return Err(Error::Invalid("invalid snapshot ID".into()));
    }
    let root = validate_vault(vault)?;
    let snapshot = root.join(SNAPSHOTS_DIR).join(snapshot_id);
    match fs::symlink_metadata(&snapshot) {
        Ok(metadata) if !is_link_or_reparse(&metadata) && metadata.is_dir() => {}
        Ok(_) => {
            return Err(Error::Corrupt(
                "snapshot path is not a real directory".into(),
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(Error::SnapshotNotFound(snapshot_id.to_owned()));
        }
        Err(error) => return Err(Error::Io(error)),
    }
    let report = verify_snapshot_dir(&snapshot, snapshot_id)?;
    if !report.is_clean() {
        return Err(Error::Corrupt(
            "Git snapshot has damaged or unexpected files".into(),
        ));
    }
    let manifest = read_snapshot_manifest(&snapshot, snapshot_id)?;
    let Some(metadata) = manifest.git else {
        return Ok(None);
    };
    let Some(bundle_file) = manifest
        .files
        .iter()
        .find(|entry| entry.path == metadata.bundle_path)
    else {
        return Err(Error::Corrupt(
            "Git bundle manifest entry is missing".into(),
        ));
    };
    Ok(Some({
        VerifiedGitBundle {
            path: snapshot
                .join(DATA_DIR)
                .join(metadata.bundle_path.split('/').collect::<PathBuf>()),
            metadata,
            size: bundle_file.size,
            sha256: bundle_file.sha256.clone(),
        }
    }))
}

/// Validate a destination for a restore without changing the filesystem.
pub fn prepare_restore_destination(destination: &Path) -> Result<PathBuf> {
    resolve_new_destination(destination)
}

pub fn prepare_restore_destination_for_vault(vault: &Path, destination: &Path) -> Result<PathBuf> {
    let root = validate_vault(vault)?;
    let resolved = resolve_new_destination(destination)?;
    if resolved.starts_with(&root) || root.starts_with(&resolved) {
        return Err(Error::Invalid(
            "destination and vault must not contain one another".into(),
        ));
    }
    Ok(resolved)
}

/// Create a unique sibling directory for a new restore operation.
pub fn create_restore_staging(destination: &Path) -> Result<PathBuf> {
    let resolved = resolve_new_destination(destination)?;
    let parent = resolved
        .parent()
        .ok_or_else(|| Error::Invalid("destination must have a parent directory".into()))?;
    let name = resolved
        .file_name()
        .ok_or_else(|| Error::Invalid("destination must name a directory".into()))?
        .to_string_lossy();
    let stage = parent.join(format!(".{name}.git-vault-restore-{}", Uuid::new_v4()));
    create_private_dir(&stage)?;
    Ok(stage)
}

/// Publish a prepared restore directory next to its absent destination using no-replace semantics.
pub fn publish_restore_staging(staging: &Path, destination: &Path) -> Result<RestoreState> {
    publish_restore_staging_with_sync(staging, destination, sync_tree_all)
}

fn publish_restore_staging_with_sync(
    staging: &Path,
    destination: &Path,
    sync: impl FnOnce(&Path) -> Result<()>,
) -> Result<RestoreState> {
    let resolved_destination = resolve_new_destination(destination)?;
    let stage_metadata = fs::symlink_metadata(staging)
        .map_err(|error| io_context(error, "read restore staging metadata", staging))?;
    if is_link_or_reparse(&stage_metadata) || !stage_metadata.is_dir() {
        return Err(Error::Invalid(
            "restore staging path must be a real directory".into(),
        ));
    }
    let resolved_stage = staging
        .canonicalize()
        .map_err(|error| io_context(error, "resolve restore staging directory", staging))?;
    let parent = resolved_destination
        .parent()
        .ok_or_else(|| Error::Invalid("destination must have a parent directory".into()))?;
    if resolved_stage.parent() != Some(parent) {
        return Err(Error::Invalid(
            "restore staging directory must be a sibling of the destination".into(),
        ));
    }
    sync(&resolved_stage)?;
    sync_directory(parent)?;
    match rename_noreplace(&resolved_stage, &resolved_destination) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            return Err(Error::Invalid(
                "destination was created concurrently; no data was overwritten".into(),
            ));
        }
        Err(error) => {
            return Err(Error::Io(io_context(
                error,
                "publish restore directory",
                &resolved_destination,
            )));
        }
    }
    if sync_directory(parent).is_err() || directory_sync_warning().is_some() {
        Ok(RestoreState::PublishedWithUncertainDurability)
    } else {
        Ok(RestoreState::Published)
    }
}

fn sync_tree_all(root: &Path) -> Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)?;
        if is_link_or_reparse(&metadata) {
            return Err(Error::Corrupt("link found in restore staging tree".into()));
        }
        if metadata.is_dir() {
            sync_tree_all(&path)?;
        } else if metadata.is_file() {
            sync_file(&path).map_err(|error| {
                Error::Io(io::Error::new(
                    error.kind(),
                    format!(
                        "could not sync restore staging file {}: {error}",
                        path.display()
                    ),
                ))
            })?;
        } else {
            return Err(Error::Corrupt(
                "unsupported file in restore staging tree".into(),
            ));
        }
    }
    sync_directory(root)?;
    Ok(())
}

#[cfg_attr(windows, allow(clippy::permissions_set_readonly_false))]
fn sync_file(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        File::open(path)?.sync_all()
    }
    #[cfg(windows)]
    {
        // Git marks pack indexes read-only. Windows requires a writable handle
        // for FlushFileBuffers, so restore the original attribute after flushing.
        let permissions = fs::metadata(path)?.permissions();
        if !permissions.readonly() {
            return OpenOptions::new().write(true).open(path)?.sync_all();
        }
        let mut writable = permissions.clone();
        writable.set_readonly(false);
        fs::set_permissions(path, writable)?;
        let sync = OpenOptions::new()
            .write(true)
            .open(path)
            .and_then(|file| file.sync_all());
        let restore = fs::set_permissions(path, permissions);
        match (sync, restore) {
            (Err(sync), Err(restore)) => Err(io::Error::new(
                sync.kind(),
                format!(
                    "file sync failed: {sync}; restoring read-only attribute failed: {restore}"
                ),
            )),
            (Err(error), _) | (_, Err(error)) => Err(error),
            (Ok(()), Ok(())) => Ok(()),
        }
    }
}

fn io_context(error: io::Error, operation: &str, path: &Path) -> io::Error {
    io::Error::new(
        error.kind(),
        format!("{operation} {}: {error}", path.display()),
    )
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
    if let Some(metadata) = manifest
        .github
        .as_ref()
        .filter(|_| report.damaged.is_empty() && report.extra.is_empty())
    {
        github::verify_github_payloads(&data, metadata, &manifest.files)?;
    }
    if let Some(remote) = &manifest.remote {
        if report.damaged.is_empty() && report.extra.is_empty() {
            remote::verify_payloads(
                &data,
                remote,
                manifest
                    .github
                    .as_ref()
                    .ok_or_else(|| Error::Corrupt("missing GitHub metadata".into()))?,
            )?;
        }
    }
    report.verified = true;
    Ok(report)
}

fn validate_manifest(manifest: &Manifest, expected_id: &str) -> Result<()> {
    match (
        manifest.schema_version,
        manifest.format.as_str(),
        manifest.source.kind.as_str(),
    ) {
        (SNAPSHOT_VERSION, SNAPSHOT_FORMAT, "local-directory")
            if manifest.git.is_none() && manifest.github.is_none() && manifest.remote.is_none() => {
        }
        (GIT_SNAPSHOT_VERSION, GIT_SNAPSHOT_FORMAT, "git-repository")
            if manifest.git.is_some() && manifest.github.is_none() && manifest.remote.is_none() => {
        }
        (GITHUB_SNAPSHOT_VERSION, GITHUB_SNAPSHOT_FORMAT, "github-metadata")
            if manifest.git.is_none() && manifest.github.is_some() && manifest.remote.is_none() => {
        }
        (REMOTE_VERSION, REMOTE_FORMAT, "github-repository")
            if manifest.git.is_some() && manifest.github.is_some() && manifest.remote.is_some() => {
        }
        _ => {
            return Err(Error::Corrupt(format!(
                "unsupported or inconsistent snapshot format/version/source: {}/{}/{}",
                manifest.format, manifest.schema_version, manifest.source.kind
            )));
        }
    }
    if !is_safe_id(&manifest.snapshot_id) || manifest.snapshot_id != expected_id {
        return Err(Error::Corrupt(
            "manifest snapshot ID does not match its directory".into(),
        ));
    }
    validate_utc_timestamp(&manifest.created_at)
        .map_err(|e| Error::Corrupt(format!("invalid created_at timestamp: {e}")))?;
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
    if let Some(github) = &manifest.github {
        if let Some(remote) = &manifest.remote {
            remote::validate(remote, github, &manifest.files)?;
            let files: Vec<_> = manifest
                .files
                .iter()
                .filter(|f| f.path.starts_with("github/"))
                .map(|f| FileEntry {
                    path: f.path.clone(),
                    size: f.size,
                    sha256: f.sha256.clone(),
                })
                .collect();
            validate_github_metadata(github, &files)?;
        } else {
            validate_github_metadata(github, &manifest.files)?;
        }
    }
    if let (Some(remote), Some(git)) = (&manifest.remote, &manifest.git) {
        if git.head.symbolic_ref.as_deref()
            != Some(&format!("refs/heads/{}", remote.default_branch))
        {
            return Err(Error::Corrupt(
                "unified Git HEAD and default branch disagree".into(),
            ));
        }
    }
    if let Some(git) = &manifest.git {
        validate_git_metadata(git)?;
        if !manifest
            .files
            .iter()
            .any(|entry| entry.path == git.bundle_path)
        {
            return Err(Error::Corrupt(
                "Git bundle is not declared in the file manifest".into(),
            ));
        }
    }
    Ok(())
}

fn validate_git_metadata(metadata: &GitSnapshotMetadata) -> Result<()> {
    if metadata.bundle_path != "git/repository.bundle" {
        return Err(Error::Corrupt(
            "unsupported Git bundle path in manifest".into(),
        ));
    }
    if metadata.git_version.is_empty()
        || metadata.git_version.len() > 512
        || metadata.git_version.chars().any(char::is_control)
    {
        return Err(Error::Corrupt("invalid Git version metadata".into()));
    }
    let oid_len = match metadata.object_format.as_str() {
        "sha1" => 40,
        "sha256" => 64,
        _ => return Err(Error::Corrupt("unsupported Git object format".into())),
    };
    let valid_oid =
        |oid: &str| oid.len() == oid_len && oid.bytes().all(|byte| byte.is_ascii_hexdigit());
    if metadata.refs.is_empty() || metadata.refs.len() > MAX_FILES {
        return Err(Error::Corrupt(
            "Git snapshot has no refs or too many refs".into(),
        ));
    }
    let mut previous = None::<&str>;
    let mut refs = BTreeSet::new();
    for reference in &metadata.refs {
        if !reference.name.starts_with("refs/")
            || reference
                .name
                .chars()
                .any(|ch| ch.is_control() || ch.is_whitespace())
            || reference.name.contains("..")
            || reference.name.contains("//")
            || reference.name.contains("@{")
            || reference.name.ends_with('/')
            || reference.name.ends_with('.')
            || !valid_oid(&reference.object_id)
            || reference
                .peeled_object_id
                .as_deref()
                .is_some_and(|oid| !valid_oid(oid))
            || !refs.insert(reference.name.as_str())
            || previous.is_some_and(|prior| prior >= reference.name.as_str())
        {
            return Err(Error::Corrupt(
                "invalid or non-canonical Git ref metadata".into(),
            ));
        }
        previous = Some(&reference.name);
    }
    if !valid_oid(&metadata.head.object_id) {
        return Err(Error::Corrupt("invalid Git HEAD object ID".into()));
    }
    if let Some(symbolic_ref) = &metadata.head.symbolic_ref {
        if !symbolic_ref.starts_with("refs/heads/") || !refs.contains(symbolic_ref.as_str()) {
            return Err(Error::Corrupt("invalid symbolic Git HEAD metadata".into()));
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
    ignore_rules: &mut IgnoreRules,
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
        if is_ignored(relative, is_directory, ignore_rules)? {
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
            if file_link_count(&path, &before)? > 1 {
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

struct IgnoreRules {
    patterns: Vec<String>,
    evaluated_cost: u64,
}

fn read_ignore_rules(root: &Path) -> Result<IgnoreRules> {
    let path = root.join(".backupignore");
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(IgnoreRules {
            patterns: Vec::new(),
            evaluated_cost: 0,
        }),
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
            let mut patterns = Vec::new();
            for (index, line) in content.lines().enumerate() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                validate_ignore_pattern(line).map_err(|detail| {
                    Error::Invalid(format!(
                        "unsupported .backupignore rule at line {}: {detail}",
                        index + 1
                    ))
                })?;
                patterns.push(line.to_owned());
                if patterns.len() > MAX_IGNORE_RULES {
                    return Err(Error::Invalid(format!(
                        ".backupignore exceeds the {MAX_IGNORE_RULES}-rule limit"
                    )));
                }
            }
            Ok(IgnoreRules {
                patterns,
                evaluated_cost: 0,
            })
        }
    }
}

fn validate_ignore_pattern(pattern: &str) -> std::result::Result<(), &'static str> {
    if pattern.len() > MAX_IGNORE_PATTERN_BYTES {
        return Err("pattern is longer than 4,096 bytes");
    }
    if pattern.starts_with('/') || pattern.starts_with('!') {
        return Err("absolute and negation patterns are not supported");
    }
    if pattern.contains(['\\', '[', ']', '{', '}', '\0']) {
        return Err("only `*`, `?`, `/`, and literal characters are supported");
    }
    let path_pattern = pattern.trim_end_matches('/');
    if path_pattern.is_empty()
        || path_pattern
            .split('/')
            .any(|component| component.is_empty() || component == "." || component == "..")
    {
        return Err("empty, `.` and `..` path components are not supported");
    }
    if pattern.chars().filter(|ch| matches!(ch, '*' | '?')).count() > MAX_IGNORE_WILDCARDS {
        return Err("pattern contains more than 128 wildcards");
    }
    Ok(())
}

fn is_ignored(path: &Path, is_directory: bool, rules: &mut IgnoreRules) -> Result<bool> {
    let Some(relative) = path
        .to_str()
        .map(|s| s.replace(std::path::MAIN_SEPARATOR, "/"))
    else {
        return Ok(false);
    };
    for rule in &rules.patterns {
        let directory_only = rule.ends_with('/');
        if directory_only && !is_directory {
            continue;
        }
        let pattern = rule.trim_end_matches('/');
        let cost = (pattern.chars().count() as u64)
            .saturating_mul(relative.chars().count() as u64)
            .max(1);
        rules.evaluated_cost = rules.evaluated_cost.saturating_add(cost);
        if rules.evaluated_cost > MAX_IGNORE_MATCH_COST {
            return Err(Error::Invalid(format!(
                ".backupignore matching exceeds the {MAX_IGNORE_MATCH_COST} operation budget"
            )));
        }
        if pattern.contains('/') {
            if glob_matches(pattern, &relative) {
                return Ok(true);
            }
        } else if relative
            .rsplit('/')
            .next()
            .is_some_and(|component| glob_matches(pattern, component))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn glob_matches(pattern: &str, value: &str) -> bool {
    fn match_at(
        pattern: &[char],
        value: &[char],
        memo: &mut [Vec<Option<bool>>],
        p: usize,
        v: usize,
    ) -> bool {
        if let Some(result) = memo[p][v] {
            return result;
        }
        let result = if p == pattern.len() {
            v == value.len()
        } else if pattern[p] == '*' {
            let globstar = pattern.get(p + 1) == Some(&'*');
            let next_pattern = p + if globstar { 2 } else { 1 };
            match_at(pattern, value, memo, next_pattern, v)
                || (v < value.len()
                    && (globstar || value[v] != '/')
                    && match_at(pattern, value, memo, p, v + 1))
        } else if v < value.len()
            && (pattern[p] == '?' && value[v] != '/' || pattern[p] == value[v])
        {
            match_at(pattern, value, memo, p + 1, v + 1)
        } else {
            false
        };
        memo[p][v] = Some(result);
        result
    }

    let pattern = pattern.chars().collect::<Vec<_>>();
    let value = value.chars().collect::<Vec<_>>();
    let mut memo = vec![vec![None; value.len() + 1]; pattern.len() + 1];
    match_at(&pattern, &value, &mut memo, 0, 0)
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
            if !metadata.is_file() || file_link_count(&current, &metadata)? > 1 {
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
        } else if metadata.is_file() && file_link_count(&path, &metadata)? <= 1 {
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
    file.sync_all()
        .map_err(|error| io_context(error, "sync new file", path))?;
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
    sync_directory_inner(path).map_err(|error| io_context(error, "sync directory", path))
}

fn sync_directory_inner(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        File::open(path)?.sync_all()
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        OpenOptions::new()
            .write(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
            .and_then(|directory| directory.sync_all())
            .or_else(|error| {
                // ERROR_INVALID_FUNCTION means this Windows filesystem cannot open or flush directory handles.
                if error.raw_os_error() == Some(1) {
                    Ok(())
                } else {
                    Err(error)
                }
            })
    }
}

fn directory_sync_warning() -> Option<String> {
    #[cfg(windows)]
    {
        Some(
                "Windows file and directory flush support varies by filesystem; namespace durability is reported as uncertain".into(),
        )
    }
    #[cfg(not(windows))]
    None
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
        use std::os::windows::ffi::OsStrExt;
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
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        metadata.file_type().is_symlink()
            || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    metadata.file_type().is_symlink()
}

fn file_link_count(path: &Path, metadata: &fs::Metadata) -> io::Result<u64> {
    #[cfg(unix)]
    {
        let _ = path;
        use std::os::unix::fs::MetadataExt;
        Ok(metadata.nlink())
    }
    #[cfg(windows)]
    {
        let _ = metadata;
        use std::os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, FromRawHandle},
        };
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE, GetFileInformationByHandle, OPEN_EXISTING,
        };

        let encoded_path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // Request metadata access only so verification does not need read access to the payload.
        // SAFETY: the UTF-16 path is terminated and all pointer arguments remain valid for the call.
        let handle = unsafe {
            CreateFileW(
                encoded_path.as_ptr(),
                FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            let error = io::Error::last_os_error();
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "cannot open file metadata for hard-link check {}: {error}",
                    path.display()
                ),
            ));
        }
        // SAFETY: CreateFileW returned a valid owned handle, which File closes on drop.
        let file = unsafe { File::from_raw_handle(handle) };
        let mut information = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::zeroed();
        // SAFETY: the handle is valid for this call and the output pointer is writable.
        let succeeded =
            unsafe { GetFileInformationByHandle(file.as_raw_handle(), information.as_mut_ptr()) };
        if succeeded == 0 {
            let error = io::Error::last_os_error();
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "cannot query file metadata for hard-link check {}: {error}",
                    path.display()
                ),
            ));
        }
        // SAFETY: GetFileInformationByHandle initialized the structure on success.
        Ok(u64::from(
            unsafe { information.assume_init() }.nNumberOfLinks,
        ))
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
        true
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
            git: None,
            github: None,
            remote: None,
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
                git: None,
                github: None,
                remote: None,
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
    fn releasing_lock_does_not_remove_a_replacement_lock_in_drop() {
        let temp = tempdir().unwrap();
        let lock_path = temp.path().join(LOCK_FILE);
        let lock = VaultLock::acquire(temp.path(), "first-operation").unwrap();

        lock.release_with_hook(|path| {
            let mut replacement = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .unwrap();
            replacement.write_all(b"second-operation").unwrap();
            replacement.sync_all().unwrap();
        })
        .unwrap();

        assert_eq!(fs::read(&lock_path).unwrap(), b"second-operation");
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

    #[test]
    fn backupignore_matches_unicode_wildcards_and_nested_directory_patterns() {
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        fs::create_dir_all(source.join("nested/cache/deeper")).unwrap();
        fs::write(source.join("nested/cache/deeper/hidden"), "skip").unwrap();
        fs::write(source.join("é.tmp"), "skip").unwrap();
        fs::write(source.join("notes.log"), "skip").unwrap();
        fs::write(source.join("ab.tmp"), "keep").unwrap();
        fs::write(
            source.join(".backupignore"),
            "nested/cache/\n?.tmp\n*.log\n",
        )
        .unwrap();
        let id = create(&source, &vault);
        let snapshot_data = vault.join(SNAPSHOTS_DIR).join(&id).join(DATA_DIR);
        assert!(!snapshot_data.join("nested/cache").exists());
        assert!(!snapshot_data.join("é.tmp").exists());
        assert!(!snapshot_data.join("notes.log").exists());
        assert_eq!(fs::read(snapshot_data.join("ab.tmp")).unwrap(), b"keep");
    }

    #[test]
    fn unsupported_backupignore_rules_and_excessive_rule_counts_are_rejected() {
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        fs::write(source.join(".backupignore"), "!important.txt\n").unwrap();
        assert!(matches!(
            create_snapshot(&source, &vault),
            Err(Error::Invalid(_))
        ));

        let too_many = std::iter::repeat_n("*.tmp", MAX_IGNORE_RULES + 1)
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(source.join(".backupignore"), too_many).unwrap();
        assert!(matches!(
            create_snapshot(&source, &vault),
            Err(Error::Invalid(_))
        ));
    }

    #[test]
    fn restore_recreates_declared_files_and_user_manifest_filename() {
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        fs::create_dir_all(source.join("вложенный каталог")).unwrap();
        fs::write(source.join("manifest.json"), "user manifest").unwrap();
        fs::write(source.join("вложенный каталог/файл.txt"), "данные").unwrap();
        let id = create(&source, &vault);
        let destination = temp.path().join("restored");
        let result = restore_snapshot(&vault, &id, &destination, false).unwrap();
        assert_eq!(
            result.state,
            if cfg!(windows) {
                RestoreState::PublishedWithUncertainDurability
            } else {
                RestoreState::Published
            }
        );
        assert_eq!(result.files, 2);
        assert_eq!(
            fs::read(destination.join("manifest.json")).unwrap(),
            b"user manifest"
        );
        assert_eq!(
            fs::read(destination.join("вложенный каталог/файл.txt")).unwrap(),
            "данные".as_bytes()
        );
        assert!(verify(&vault, Some(&id)).unwrap()[0].1.is_clean());
    }

    #[test]
    fn restore_empty_snapshot_and_dry_run_do_not_create_destination() {
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        let id = create(&source, &vault);
        let destination = temp.path().join("dry-run-destination");
        let result = restore_snapshot(&vault, &id, &destination, true).unwrap();
        assert_eq!(result.state, RestoreState::DryRunReady);
        assert_eq!(result.files, 0);
        assert!(!destination.exists());
        let result = restore_snapshot(&vault, &id, &destination, false).unwrap();
        assert_eq!(
            result.state,
            if cfg!(windows) {
                RestoreState::PublishedWithUncertainDurability
            } else {
                RestoreState::Published
            }
        );
        assert!(destination.is_dir());
        assert_eq!(fs::read_dir(destination).unwrap().count(), 0);
    }

    #[test]
    fn restore_rejects_existing_destination_and_vault_overlap() {
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        fs::write(source.join("file"), "content").unwrap();
        let id = create(&source, &vault);
        let existing = temp.path().join("existing");
        fs::create_dir(&existing).unwrap();
        fs::write(existing.join("keep"), "keep").unwrap();
        assert!(matches!(
            restore_snapshot(&vault, &id, &existing, false),
            Err(Error::Invalid(_))
        ));
        assert_eq!(fs::read(existing.join("keep")).unwrap(), b"keep");
        assert!(matches!(
            restore_snapshot(&vault, &id, &vault.join("inside"), true),
            Err(Error::Invalid(_))
        ));
        assert!(!vault.join("inside").exists());
    }

    #[test]
    fn restore_rejects_corruption_and_rechecks_payload_during_copy() {
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        fs::write(source.join("file"), "original").unwrap();
        let id = create(&source, &vault);
        let data_file = vault
            .join(SNAPSHOTS_DIR)
            .join(&id)
            .join(DATA_DIR)
            .join("file");
        let destination = temp.path().join("restored");
        fs::write(&data_file, "damaged").unwrap();
        assert!(matches!(
            restore_snapshot(&vault, &id, &destination, false),
            Err(Error::Corrupt(_))
        ));
        assert!(!destination.exists());

        fs::write(&data_file, "original").unwrap();
        let result =
            restore_snapshot_with_hook(&vault, &id, &destination, false, |point, snapshot, _| {
                if point == RestorePoint::AfterVerify {
                    fs::write(snapshot.join(DATA_DIR).join("file"), "changed!")?;
                }
                Ok(())
            });
        assert!(matches!(result, Err(Error::Corrupt(_))));
        assert!(!destination.exists());
    }

    #[test]
    fn restore_dry_run_rejects_symlink_parent_without_writing() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let temp = tempdir().unwrap();
            let (source, vault) = initialized(temp.path());
            let id = create(&source, &vault);
            let real_parent = temp.path().join("real-parent");
            fs::create_dir(&real_parent).unwrap();
            let linked_parent = temp.path().join("linked-parent");
            symlink(&real_parent, &linked_parent).unwrap();
            assert!(matches!(
                restore_snapshot(&vault, &id, &linked_parent.join("dest"), true),
                Err(Error::Invalid(_))
            ));
            assert_eq!(fs::read_dir(&real_parent).unwrap().count(), 0);
        }
    }

    #[test]
    #[cfg(windows)]
    #[allow(clippy::permissions_set_readonly_false)]
    fn sync_file_restores_readonly_attribute() {
        let temp = tempdir().unwrap();
        let path = temp.path().join("pack.idx");
        fs::write(&path, "index").unwrap();
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions).unwrap();

        let result = sync_file(&path);
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        let was_readonly = permissions.readonly();
        permissions.set_readonly(false);
        fs::set_permissions(&path, permissions).unwrap();
        result.unwrap();
        assert!(was_readonly);
        assert_eq!(fs::read_to_string(path).unwrap(), "index");
    }

    #[test]
    fn canonical_destination_can_be_resolved_and_published_again() {
        let temp = tempdir().unwrap();
        let destination = temp.path().canonicalize().unwrap().join("destination");
        let resolved = resolve_new_destination(&destination).unwrap();
        assert_eq!(resolve_new_destination(&resolved).unwrap(), resolved);

        let staging = create_restore_staging(&resolved).unwrap();
        fs::write(staging.join("payload"), "content").unwrap();
        let state = publish_restore_staging(&staging, &resolved).unwrap();
        assert!(matches!(
            state,
            RestoreState::Published | RestoreState::PublishedWithUncertainDurability
        ));
        assert_eq!(
            fs::read_to_string(resolved.join("payload")).unwrap(),
            "content"
        );
    }

    #[test]
    fn restore_sync_error_never_publishes_staging() {
        let temp = tempdir().unwrap();
        let staging = temp.path().join("staging");
        let destination = temp.path().join("destination");
        fs::create_dir(&staging).unwrap();
        fs::write(staging.join("payload"), "content").unwrap();

        let result = publish_restore_staging_with_sync(&staging, &destination, |_| {
            Err(Error::Io(io::Error::from_raw_os_error(1)))
        });
        assert!(matches!(result, Err(Error::Io(error)) if error.raw_os_error() == Some(1)));
        assert!(!destination.exists());
        assert_eq!(
            fs::read_to_string(staging.join("payload")).unwrap(),
            "content"
        );
    }

    #[test]
    fn restore_preserves_staging_on_prepublication_error_and_reports_postpublication_uncertainty() {
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        fs::write(source.join("file"), "content").unwrap();
        let id = create(&source, &vault);
        let destination = temp.path().join("restore-failed");
        let failure =
            restore_snapshot_with_hook(&vault, &id, &destination, false, |point, _, _| {
                if point == RestorePoint::BeforePublish {
                    return Err(io::Error::other("injected pre-publication failure"));
                }
                Ok(())
            });
        assert!(failure.is_err());
        assert!(!destination.exists());
        assert!(fs::read_dir(temp.path()).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".restore-failed.git-vault-restore-")
        }));

        let published = temp.path().join("restore-uncertain");
        let result = restore_snapshot_with_hook(&vault, &id, &published, false, |point, _, _| {
            if point == RestorePoint::AfterRenameBeforeSync {
                return Err(io::Error::other("injected post-publication sync failure"));
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(result.state, RestoreState::PublishedWithUncertainDurability);
        assert!(published.is_dir());
    }

    #[test]
    fn restore_does_not_replace_destination_created_concurrently() {
        let temp = tempdir().unwrap();
        let (source, vault) = initialized(temp.path());
        let id = create(&source, &vault);
        let destination = temp.path().join("raced-destination");
        let result =
            restore_snapshot_with_hook(&vault, &id, &destination, false, |point, _, dest| {
                if point == RestorePoint::BeforePublish {
                    fs::create_dir(dest)?;
                    fs::write(dest.join("keep"), "other operation")?;
                }
                Ok(())
            });
        assert!(matches!(result, Err(Error::Invalid(_))));
        assert_eq!(
            fs::read(destination.join("keep")).unwrap(),
            b"other operation"
        );
    }
}
