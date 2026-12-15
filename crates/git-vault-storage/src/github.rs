//! Version 4 GitHub metadata snapshots. Only generated paths are written.

use super::*;
use git_vault_core::{
    CapturedPage, Completeness, GitHubMetadata, InventoryPage, MetadataDocument, Resource,
};

const MAX_PAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_CAPTURE_BYTES: usize = 64 * 1024 * 1024;
const MAX_RESOURCE_PAGES: usize = 1_000;
const DOCUMENT_PATH: &str = "github/records.json";

fn raw_path(resource: Resource, page: usize) -> String {
    format!("github/raw/{}-{page:06}.json", resource.name())
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn write_exact(path: &Path, relative: String, bytes: &[u8]) -> Result<FileEntry> {
    let mut file = create_new_private_file(path)?;
    file.write_all(bytes)?;
    file.sync_all()
        .map_err(|e| io_context(e, "sync new file", path))?;
    Ok(FileEntry {
        path: relative,
        size: bytes.len() as u64,
        sha256: digest(bytes),
    })
}

pub(super) fn validate_github_metadata(
    metadata: &GitHubMetadata,
    files: &[FileEntry],
) -> Result<()> {
    let invalid = || Error::Corrupt("invalid or incomplete GitHub metadata inventory".into());
    if metadata.repository_id == 0
        || metadata.full_name.is_empty()
        || metadata.full_name.len() > 201
        || metadata.completeness != Completeness::Complete
        || metadata.api_version != "2026-03-10"
        || validate_utc_timestamp(&metadata.started_at).is_err()
        || validate_utc_timestamp(&metadata.completed_at).is_err()
        || metadata.inventory.len() > MAX_RESOURCE_PAGES * Resource::ALL.len()
    {
        return Err(invalid());
    }
    let mut pages = BTreeMap::<Resource, usize>::new();
    let mut releases = 0usize;
    for page in &metadata.inventory {
        let expected = pages.entry(page.resource).or_default();
        *expected += 1;
        if page.page != *expected
            || page.page > MAX_RESOURCE_PAGES
            || page.path != raw_path(page.resource, page.page)
            || page.completeness != Completeness::Complete
            || page.api_version != metadata.api_version
            || validate_utc_timestamp(&page.captured_at).is_err()
            || !(page.endpoint.starts_with("/repos/")
                || page.endpoint.starts_with("/repositories/"))
            || page.endpoint.len() > 1024
            || page.endpoint.contains("..")
            || page.endpoint.contains(['#', '@', '\\'])
            || page.record_count > 100_000
            || !files.iter().any(|f| {
                f.path == page.path && f.sha256 == page.sha256 && f.size <= MAX_PAGE_BYTES as u64
            })
        {
            return Err(invalid());
        }
        if page.resource == Resource::Releases {
            releases = releases.saturating_add(page.record_count);
        }
    }
    for resource in Resource::ALL {
        if resource != Resource::ReleaseAssets && !pages.contains_key(&resource) {
            return Err(invalid());
        }
    }
    if releases > 0 && !pages.contains_key(&Resource::ReleaseAssets) {
        return Err(invalid());
    }
    if pages.get(&Resource::Repository) != Some(&1)
        || files.len() != metadata.inventory.len() + 1
        || !files.iter().any(|f| f.path == DOCUMENT_PATH)
    {
        return Err(invalid());
    }
    Ok(())
}

pub fn create_github_snapshot(
    vault: &Path,
    document: &MetadataDocument,
    pages: &[CapturedPage],
    started_at: &str,
    completed_at: &str,
) -> Result<SnapshotCreation> {
    let mut total = 0usize;
    for page in pages {
        total = total
            .checked_add(page.bytes.len())
            .ok_or_else(|| Error::Invalid("capture size overflow".into()))?;
        if page.bytes.len() > MAX_PAGE_BYTES || total > MAX_CAPTURE_BYTES {
            return Err(Error::Invalid("GitHub capture exceeds size limits".into()));
        }
        let value: serde_json::Value = serde_json::from_slice(&page.bytes)
            .map_err(|_| Error::Invalid("invalid captured JSON".into()))?;
        let count = if page.resource == Resource::Repository {
            usize::from(value.is_object())
        } else {
            value
                .as_array()
                .map(Vec::len)
                .ok_or_else(|| Error::Invalid("expected a JSON array".into()))?
        };
        if count != page.record_count {
            return Err(Error::Invalid("captured record count mismatch".into()));
        }
    }
    let document_bytes = serde_json::to_vec_pretty(document)
        .map_err(|_| Error::Invalid("metadata serialization failed".into()))?;
    if document_bytes.len() > MAX_CAPTURE_BYTES {
        return Err(Error::Invalid(
            "normalized metadata exceeds size limit".into(),
        ));
    }
    let mut inventory = Vec::new();
    let mut files = Vec::new();
    for page in pages {
        let path = raw_path(page.resource, page.page);
        let sha256 = digest(&page.bytes);
        files.push(FileEntry {
            path: path.clone(),
            size: page.bytes.len() as u64,
            sha256: sha256.clone(),
        });
        inventory.push(InventoryPage {
            resource: page.resource,
            endpoint: page.endpoint.clone(),
            api_version: "2026-03-10".into(),
            captured_at: page.captured_at.clone(),
            page: page.page,
            record_count: page.record_count,
            path,
            sha256,
            completeness: Completeness::Complete,
        });
    }
    files.push(FileEntry {
        path: DOCUMENT_PATH.into(),
        size: document_bytes.len() as u64,
        sha256: digest(&document_bytes),
    });
    let metadata = GitHubMetadata {
        repository_id: document.repository.id,
        full_name: document.repository.full_name.clone(),
        started_at: started_at.into(),
        completed_at: completed_at.into(),
        api_version: "2026-03-10".into(),
        completeness: Completeness::Complete,
        inventory,
    };
    validate_github_metadata(&metadata, &files)?;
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
        let github = data.join("github");
        create_private_dir(&github)?;
        let raw = github.join("raw");
        create_private_dir(&raw)?;
        for (page, entry) in pages.iter().zip(&files) {
            write_exact(&data.join(&entry.path), entry.path.clone(), &page.bytes)?;
        }
        write_exact(
            &data.join(DOCUMENT_PATH),
            DOCUMENT_PATH.into(),
            &document_bytes,
        )?;
        let manifest = Manifest {
            format: GITHUB_SNAPSHOT_FORMAT.into(),
            schema_version: GITHUB_SNAPSHOT_VERSION,
            snapshot_id: id.clone(),
            created_at: now_rfc3339()?,
            source: Source {
                kind: "github-metadata".into(),
            },
            files,
            git: None,
            github: Some(metadata),
        };
        validate_manifest(&manifest, &id)?;
        let bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|_| Error::Invalid("manifest serialization failed".into()))?;
        if bytes.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(Error::Invalid("manifest exceeds size limit".into()));
        }
        write_new_private_file(&stage.join(MANIFEST), &bytes)?;
        sync_tree_dirs(&stage)?;
        sync_directory(&staging_root)?;
        if !verify_snapshot_dir(&stage, &id)?.is_clean() {
            return Err(Error::Corrupt(
                "staged GitHub snapshot failed verification".into(),
            ));
        }
        Ok(())
    })();
    if let Err(error) = prepared {
        let _ = lock.release();
        return Err(error);
    }
    rename_noreplace(&stage, &snapshots_root.join(&id))?;
    let sync_result = sync_directory(&staging_root).and_then(|_| sync_directory(&snapshots_root));
    let lock_result = lock.release();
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
