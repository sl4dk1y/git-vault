//! Unified version 5 snapshots. Publication uses the same vault transaction as v2–v4.
use super::*;
use git_vault_core::{CapturedPage, Completeness, InventoryPage, MetadataDocument, Resource};

pub const MAX_ASSET_BYTES: u64 = 128 * 1024 * 1024;
pub const MAX_ASSETS_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_ASSETS: usize = 256;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteAsset {
    pub release_id: u64,
    pub asset_id: u64,
    pub filename: String,
    pub declared_size: u64,
    pub actual_size: u64,
    pub content_type: Option<String>,
    pub sha256: String,
    pub path: String,
    pub completeness: Completeness,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteMetadata {
    pub started_at: String,
    pub completed_at: String,
    pub default_branch: String,
    pub completeness: Completeness,
    pub assets: Vec<RemoteAsset>,
}

pub struct AssetSource {
    pub release_id: u64,
    pub asset_id: u64,
    pub filename: String,
    pub declared_size: u64,
    pub content_type: Option<String>,
    pub source: PathBuf,
}

#[derive(Debug)]
pub struct RemoteSnapshot {
    pub bundle: VerifiedGitBundle,
    pub files: Vec<FileEntry>,
}

fn asset_path(id: u64) -> String {
    format!("assets/{id}.bin")
}

pub(super) fn validate(
    remote: &RemoteMetadata,
    github: &GitHubMetadata,
    files: &[FileEntry],
) -> Result<()> {
    let bad = || Error::Corrupt("invalid unified backup inventory".into());
    if remote.completeness != Completeness::Complete
        || validate_utc_timestamp(&remote.started_at).is_err()
        || validate_utc_timestamp(&remote.completed_at).is_err()
        || time::OffsetDateTime::parse(&remote.started_at, &Rfc3339).ok()
            > time::OffsetDateTime::parse(&remote.completed_at, &Rfc3339).ok()
        || time::OffsetDateTime::parse(&github.started_at, &Rfc3339).ok()
            > time::OffsetDateTime::parse(&github.completed_at, &Rfc3339).ok()
        || time::OffsetDateTime::parse(&remote.started_at, &Rfc3339).ok()
            > time::OffsetDateTime::parse(&github.started_at, &Rfc3339).ok()
        || time::OffsetDateTime::parse(&remote.completed_at, &Rfc3339).ok()
            < time::OffsetDateTime::parse(&github.completed_at, &Rfc3339).ok()
        || remote.default_branch.is_empty()
        || remote.default_branch.len() > 1024
        || remote.assets.len() > MAX_ASSETS
    {
        return Err(bad());
    }
    let mut ids = BTreeSet::new();
    let mut total = 0u64;
    for asset in &remote.assets {
        total = total.checked_add(asset.actual_size).ok_or_else(bad)?;
        if asset.asset_id == 0
            || asset.release_id == 0
            || !ids.insert(asset.asset_id)
            || asset.path != asset_path(asset.asset_id)
            || asset.filename.is_empty()
            || asset.filename.len() > 4096
            || asset.completeness != Completeness::Complete
            || asset.declared_size != asset.actual_size
            || asset.actual_size > MAX_ASSET_BYTES
            || total > MAX_ASSETS_BYTES
            || !files.iter().any(|f| {
                f.path == asset.path && f.size == asset.actual_size && f.sha256 == asset.sha256
            })
        {
            return Err(bad());
        }
    }
    if files.len() != github.inventory.len() + 2 + remote.assets.len() {
        return Err(bad());
    }
    Ok(())
}

fn advertised_digest(value: Option<&serde_json::Value>) -> Result<Option<String>> {
    let bad = || Error::Corrupt("invalid or unsupported release asset digest".into());
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let text = value.as_str().ok_or_else(bad)?;
    let (algorithm, hex) = text.split_once(':').ok_or_else(bad)?;
    if !algorithm.eq_ignore_ascii_case("sha256")
        || hex.len() != 64
        || !hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(bad());
    }
    Ok(Some(hex.to_ascii_lowercase()))
}

pub(super) fn verify_payloads(
    data: &Path,
    remote: &RemoteMetadata,
    github: &GitHubMetadata,
) -> Result<()> {
    let bytes = read_limited(&data.join("github/records.json"), 64 * 1024 * 1024)?;
    let document: MetadataDocument = serde_json::from_slice(&bytes)
        .map_err(|_| Error::Corrupt("invalid unified metadata".into()))?;
    if document.repository.default_branch != remote.default_branch {
        return Err(Error::Corrupt("unified default branch mismatch".into()));
    }
    let records: BTreeMap<_, _> = document
        .records
        .iter()
        .filter(|r| r.resource == Resource::ReleaseAssets)
        .map(|r| (r.id, r))
        .collect();
    if records.len() != remote.assets.len() {
        return Err(Error::Corrupt("incomplete release asset capture".into()));
    }
    // The raw release-assets pages retain the advertised digest without a
    // schema extension. Reject duplicate IDs even if normalized records were deduplicated.
    let mut advertised = BTreeMap::new();
    for page in github
        .inventory
        .iter()
        .filter(|p| p.resource == Resource::ReleaseAssets)
    {
        let bytes = read_limited(&data.join(&page.path), 8 * 1024 * 1024)?;
        let values: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|_| Error::Corrupt("invalid release asset page".into()))?;
        for value in values
            .as_array()
            .ok_or_else(|| Error::Corrupt("invalid release asset page".into()))?
        {
            let id = value
                .get("id")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| Error::Corrupt("invalid release asset id".into()))?;
            let digest = advertised_digest(value.get("digest"))?;
            if advertised.insert(id, digest).is_some() {
                return Err(Error::Corrupt("duplicate release asset id".into()));
            }
        }
    }
    if advertised.len() != remote.assets.len() {
        return Err(Error::Corrupt(
            "incomplete raw release asset inventory".into(),
        ));
    }
    for asset in &remote.assets {
        let digest = advertised
            .get(&asset.asset_id)
            .ok_or_else(|| Error::Corrupt("missing raw release asset".into()))?;
        if digest
            .as_ref()
            .is_some_and(|expected| expected != &asset.sha256)
        {
            return Err(Error::Corrupt("release asset digest mismatch".into()));
        }
        let r = records
            .get(&asset.asset_id)
            .ok_or_else(|| Error::Corrupt("unknown release asset".into()))?;
        if r.release_id != Some(asset.release_id)
            || r.name.as_ref() != Some(&asset.filename)
            || r.size != Some(asset.declared_size)
            || r.content_type != asset.content_type
        {
            return Err(Error::Corrupt("release asset metadata mismatch".into()));
        }
    }
    Ok(())
}

pub struct RemoteCapture<'a> {
    pub bundle: &'a Path,
    pub git: GitSnapshotMetadata,
    pub document: &'a MetadataDocument,
    pub pages: &'a [CapturedPage],
    pub started_at: &'a str,
    pub metadata_started_at: &'a str,
    pub metadata_completed_at: &'a str,
    pub completed_at: &'a str,
    pub assets: &'a [AssetSource],
}

pub fn create_remote_snapshot(
    vault: &Path,
    capture: RemoteCapture<'_>,
    validate_bundle: impl FnOnce(&Path) -> std::result::Result<(), String>,
) -> Result<SnapshotCreation> {
    let RemoteCapture {
        bundle,
        git,
        document,
        pages,
        started_at,
        metadata_started_at,
        metadata_completed_at,
        completed_at,
        assets,
    } = capture;
    if assets.len() > MAX_ASSETS {
        return Err(Error::Invalid("too many assets".into()));
    }
    validate_git_metadata(&git)?;
    let root = validate_vault(vault)?;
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
        create_private_dir(&data.join("git"))?;
        create_private_dir(&data.join("github"))?;
        create_private_dir(&data.join("github/raw"))?;
        create_private_dir(&data.join("assets"))?;
        let mut files = vec![copy_and_hash_file(
            bundle,
            &data.join(&git.bundle_path),
            &git.bundle_path,
        )?];
        validate_bundle(&data.join(&git.bundle_path))
            .map_err(|e| Error::Corrupt(format!("staged bundle verification failed: {e}")))?;
        let mut inventory = Vec::new();
        let mut total = 0usize;
        for page in pages {
            total = total
                .checked_add(page.bytes.len())
                .ok_or_else(|| Error::Invalid("metadata size overflow".into()))?;
            if page.bytes.len() > 8 * 1024 * 1024 || total > 64 * 1024 * 1024 {
                return Err(Error::Invalid("metadata exceeds capture limit".into()));
            }
            let path = format!("github/raw/{}-{:06}.json", page.resource.name(), page.page);
            let hash = format!("{:x}", Sha256::digest(&page.bytes));
            let mut file = create_new_private_file(&data.join(&path))?;
            file.write_all(&page.bytes)?;
            file.sync_all()?;
            files.push(FileEntry {
                path: path.clone(),
                size: page.bytes.len() as u64,
                sha256: hash.clone(),
            });
            inventory.push(InventoryPage {
                resource: page.resource,
                endpoint: page.endpoint.clone(),
                api_version: "2026-03-10".into(),
                captured_at: page.captured_at.clone(),
                page: page.page,
                record_count: page.record_count,
                path,
                sha256: hash,
                completeness: Completeness::Complete,
            });
        }
        let bytes = serde_json::to_vec_pretty(document)
            .map_err(|_| Error::Invalid("metadata serialization failed".into()))?;
        if bytes.len() > 64 * 1024 * 1024 {
            return Err(Error::Invalid("metadata exceeds limit".into()));
        }
        let mut file = create_new_private_file(&data.join("github/records.json"))?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        files.push(FileEntry {
            path: "github/records.json".into(),
            size: bytes.len() as u64,
            sha256: format!("{:x}", Sha256::digest(&bytes)),
        });
        let mut inventory_assets = Vec::new();
        let mut total = 0u64;
        for asset in assets {
            let meta = fs::symlink_metadata(&asset.source)?;
            if is_link_or_reparse(&meta)
                || !meta.is_file()
                || meta.len() != asset.declared_size
                || meta.len() > MAX_ASSET_BYTES
            {
                return Err(Error::Invalid("invalid asset source".into()));
            }
            total = total
                .checked_add(meta.len())
                .ok_or_else(|| Error::Invalid("asset size overflow".into()))?;
            if total > MAX_ASSETS_BYTES {
                return Err(Error::Invalid("asset size limit exceeded".into()));
            }
            let path = asset_path(asset.asset_id);
            let entry = copy_and_hash_file(&asset.source, &data.join(&path), &path)?;
            let record = RemoteAsset {
                release_id: asset.release_id,
                asset_id: asset.asset_id,
                filename: asset.filename.clone(),
                declared_size: asset.declared_size,
                actual_size: entry.size,
                content_type: asset.content_type.clone(),
                sha256: entry.sha256.clone(),
                path,
                completeness: Completeness::Complete,
            };
            files.push(entry);
            inventory_assets.push(record);
        }
        inventory_assets.sort_by_key(|a| a.asset_id);
        let github = GitHubMetadata {
            repository_id: document.repository.id,
            full_name: document.repository.full_name.clone(),
            started_at: metadata_started_at.into(),
            completed_at: metadata_completed_at.into(),
            api_version: "2026-03-10".into(),
            completeness: Completeness::Complete,
            inventory,
        };
        let remote = RemoteMetadata {
            started_at: started_at.into(),
            completed_at: completed_at.into(),
            default_branch: document.repository.default_branch.clone(),
            completeness: Completeness::Complete,
            assets: inventory_assets,
        };
        let manifest = Manifest {
            format: REMOTE_FORMAT.into(),
            schema_version: REMOTE_VERSION,
            snapshot_id: id.clone(),
            created_at: now_rfc3339()?,
            source: Source {
                kind: "github-repository".into(),
            },
            files,
            git: Some(git),
            github: Some(github),
            remote: Some(remote),
        };
        validate_manifest(&manifest, &id)?;
        let bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|_| Error::Invalid("manifest serialization failed".into()))?;
        if bytes.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(Error::Invalid("manifest exceeds limit".into()));
        }
        write_new_private_file(&stage.join(MANIFEST), &bytes)?;
        sync_tree_dirs(&stage)?;
        sync_directory(&staging_root)?;
        if !verify_snapshot_dir(&stage, &id)?.is_clean() {
            return Err(Error::Corrupt("unified staging verification failed".into()));
        }
        Ok(())
    })();
    if let Err(error) = prepared {
        let _ = lock.release();
        return Err(error);
    }
    rename_noreplace(&stage, &snapshots_root.join(&id))?;
    let sync = sync_directory(&staging_root).and_then(|_| sync_directory(&snapshots_root));
    let release = lock.release();
    let detail = sync
        .err()
        .map(|e| e.to_string())
        .or_else(|| {
            release
                .err()
                .map(|e| format!("published; lock cleanup failed: {e}"))
        })
        .or_else(directory_sync_warning);
    Ok(SnapshotCreation {
        id,
        state: if detail.is_some() {
            PublicationState::PublishedWithUncertainDurability
        } else {
            PublicationState::Published
        },
        durability_detail: detail,
    })
}

pub fn verified_remote_snapshot(vault: &Path, id: &str) -> Result<Option<RemoteSnapshot>> {
    let Some(bundle) = verified_git_bundle(vault, id)? else {
        return Ok(None);
    };
    let root = validate_vault(vault)?;
    let snapshot = root.join(SNAPSHOTS_DIR).join(id);
    let manifest = read_snapshot_manifest(&snapshot, id)?;
    if manifest.remote.is_none() {
        return Ok(None);
    }
    Ok(Some(RemoteSnapshot {
        bundle,
        files: manifest.files,
    }))
}

/// Copy only the verified metadata and assets into a private restore stage.
pub fn restore_remote_payloads(vault: &Path, id: &str, stage: &Path) -> Result<()> {
    let remote = verified_remote_snapshot(vault, id)?
        .ok_or_else(|| Error::Invalid("not a unified GitHub snapshot".into()))?;
    let data = remote
        .bundle
        .path
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| Error::Corrupt("invalid bundle location".into()))?;
    for entry in remote
        .files
        .iter()
        .filter(|f| f.path != "git/repository.bundle")
    {
        restore_file(data, stage, entry)?;
    }
    Ok(())
}

#[cfg(test)]
mod digest_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn advertised_digest_policy() {
        assert_eq!(advertised_digest(None).unwrap(), None);
        assert_eq!(advertised_digest(Some(&json!(null))).unwrap(), None);
        let hex = "A".repeat(64);
        assert_eq!(
            advertised_digest(Some(&json!(format!("SHA256:{hex}")))).unwrap(),
            Some("a".repeat(64))
        );
        for value in [
            json!(42),
            json!(""),
            json!("sha256:abc"),
            json!(format!("sha256:{}", "g".repeat(64))),
            json!(format!("sha512:{hex}")),
            json!(format!("sha256:{hex}:extra")),
        ] {
            assert!(advertised_digest(Some(&value)).is_err());
        }
    }
}
