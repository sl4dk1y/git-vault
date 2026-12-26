//! Version 4 GitHub metadata snapshots. Only generated paths are written.

use super::*;
use git_vault_core::{
    CapturedPage, Completeness, GitHubMetadata, InventoryPage, MetadataDocument, Resource, github,
};

const MAX_PAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_CAPTURE_BYTES: usize = 64 * 1024 * 1024;
const MAX_RESOURCE_PAGES: usize = 1_000;
const MAX_RECORDS: usize = 100_000;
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

// Check the captured endpoint against the repository and resource, including the
// per-release page number that differs from the inventory's global asset index.
fn endpoint_page(
    metadata: &GitHubMetadata,
    resource: Resource,
    endpoint: &str,
) -> Option<(Option<u64>, usize)> {
    let (path, query) = endpoint
        .split_once('?')
        .map_or((endpoint, None), |(p, q)| (p, Some(q)));
    let parts: Vec<_> = path.split('/').collect();
    let (suffix, (owner, name)) = if let ["", "repos", owner, name, suffix @ ..] = parts.as_slice()
    {
        let (expected_owner, expected_name) = metadata.full_name.split_once('/')?;
        if !owner.eq_ignore_ascii_case(expected_owner) || !name.eq_ignore_ascii_case(expected_name)
        {
            return None;
        }
        (suffix, (expected_owner, expected_name))
    } else if let ["", "repositories", id, suffix @ ..] = parts.as_slice() {
        if id.parse::<u64>().ok()? != metadata.repository_id {
            return None;
        }
        (suffix, metadata.full_name.split_once('/')?)
    } else {
        return None;
    };
    if !github::valid_repository_name(&format!("{owner}/{name}")) {
        return None;
    }
    let release = match (resource, suffix) {
        (Resource::Repository, []) => None,
        (Resource::Labels, ["labels"])
        | (Resource::Milestones, ["milestones"])
        | (Resource::Issues, ["issues"])
        | (Resource::IssueComments, ["issues", "comments"])
        | (Resource::PullRequests, ["pulls"])
        | (Resource::Releases, ["releases"]) => None,
        (Resource::ReleaseAssets, ["releases", id, "assets"]) => {
            Some(id.parse::<u64>().ok().filter(|id| *id > 0)?)
        }
        _ => return None,
    };
    if resource == Resource::Repository {
        return query.is_none().then_some((None, 1));
    }
    let mut params = BTreeMap::new();
    for pair in query?.split('&') {
        let (key, value) = pair.split_once('=')?;
        if params.insert(key, value).is_some() {
            return None;
        }
    }
    let page = match params.remove("page") {
        Some(value) => value.parse::<usize>().ok().filter(|n| *n > 0)?,
        None => 1,
    };
    if params.remove("per_page") != Some("100") {
        return None;
    }
    if matches!(
        resource,
        Resource::Milestones | Resource::Issues | Resource::PullRequests
    ) && params.remove("state") != Some("all")
    {
        return None;
    }
    params.is_empty().then_some((release, page))
}

pub(super) fn validate_github_metadata(
    metadata: &GitHubMetadata,
    files: &[FileEntry],
) -> Result<()> {
    let invalid = || Error::Corrupt("invalid or incomplete GitHub metadata inventory".into());
    if metadata.repository_id == 0
        || !github::valid_repository_name(&metadata.full_name)
        || metadata.completeness != Completeness::Complete
        || metadata.api_version != "2026-03-10"
        || validate_utc_timestamp(&metadata.started_at).is_err()
        || validate_utc_timestamp(&metadata.completed_at).is_err()
        || metadata.inventory.len() > MAX_RESOURCE_PAGES * Resource::ALL.len()
    {
        return Err(invalid());
    }
    let mut pages = BTreeMap::<Resource, usize>::new();
    let mut asset_pages = BTreeMap::<u64, usize>::new();
    let mut releases = 0usize;
    for page in &metadata.inventory {
        let expected = pages.entry(page.resource).or_default();
        *expected += 1;
        let (release, endpoint_number) =
            endpoint_page(metadata, page.resource, &page.endpoint).ok_or_else(invalid)?;
        let expected_endpoint_number = if let Some(release) = release {
            let number = asset_pages.entry(release).or_default();
            *number += 1;
            *number
        } else {
            page.page
        };
        if page.page != *expected
            || endpoint_number != expected_endpoint_number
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
    if (releases > 0 && !pages.contains_key(&Resource::ReleaseAssets))
        || (releases == 0 && pages.contains_key(&Resource::ReleaseAssets))
    {
        return Err(invalid());
    }
    if pages.get(&Resource::Repository) != Some(&1)
        || files.len() != metadata.inventory.len() + 1
        || !files
            .iter()
            .any(|f| f.path == DOCUMENT_PATH && f.size <= MAX_CAPTURE_BYTES as u64)
    {
        return Err(invalid());
    }
    Ok(())
}

// Reconstruct the normalized document from the captured bodies. File hashes alone
// cannot establish that the inventory, raw JSON and records describe the same data.
pub(super) fn verify_github_payloads(
    data: &Path,
    metadata: &GitHubMetadata,
    files: &[FileEntry],
) -> Result<()> {
    let invalid = || Error::Corrupt("inconsistent GitHub metadata payloads".into());
    let entries: BTreeMap<_, _> = files
        .iter()
        .map(|file| (file.path.as_str(), file))
        .collect();
    let read = |path: &str, limit: usize| -> Result<Vec<u8>> {
        let entry = entries.get(path).ok_or_else(invalid)?;
        if entry.size > limit as u64 {
            return Err(invalid());
        }
        let absolute = data.join(path);
        check_regular_path(data, &absolute).map_err(|_| invalid())?;
        let bytes = read_limited(&absolute, limit as u64).map_err(|_| invalid())?;
        if bytes.len() as u64 != entry.size || !digest(&bytes).eq_ignore_ascii_case(&entry.sha256) {
            return Err(invalid());
        }
        Ok(bytes)
    };
    let document: MetadataDocument =
        serde_json::from_slice(&read(DOCUMENT_PATH, MAX_CAPTURE_BYTES)?).map_err(|_| invalid())?;
    let mut repository = None;
    let mut records = BTreeMap::new();
    let mut releases = BTreeSet::new();
    let mut asset_releases = BTreeSet::new();
    let mut total_bytes = 0usize;
    let mut total_records = 0usize;
    for page in &metadata.inventory {
        let bytes = read(&page.path, MAX_PAGE_BYTES)?;
        total_bytes = total_bytes.checked_add(bytes.len()).ok_or_else(invalid)?;
        if total_bytes > MAX_CAPTURE_BYTES {
            return Err(invalid());
        }
        let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        let (release_id, _) =
            endpoint_page(metadata, page.resource, &page.endpoint).ok_or_else(invalid)?;
        if let Some(id) = release_id {
            asset_releases.insert(id);
        }
        if page.resource == Resource::Repository {
            if page.record_count != 1 || repository.is_some() {
                return Err(invalid());
            }
            repository = Some(github::repository(&value).ok_or_else(invalid)?);
            continue;
        }
        let values = value.as_array().ok_or_else(invalid)?;
        total_records = total_records
            .checked_add(values.len())
            .ok_or_else(invalid)?;
        if values.len() != page.record_count || total_records > MAX_RECORDS {
            return Err(invalid());
        }
        for value in values {
            // GitHub's issues endpoint also includes pull requests.
            if page.resource == Resource::Issues && value.get("pull_request").is_some() {
                continue;
            }
            let record = github::record(page.resource, value, release_id).ok_or_else(invalid)?;
            if page.resource == Resource::Releases {
                releases.insert(record.id);
            }
            if records
                .insert((record.resource, record.id), record.clone())
                .is_some_and(|previous| previous != record)
            {
                return Err(invalid());
            }
        }
    }
    let repository = repository.ok_or_else(invalid)?;
    if repository.id != metadata.repository_id
        || repository.full_name != metadata.full_name
        || document.repository != repository
        || releases != asset_releases
    {
        return Err(invalid());
    }
    let mut normalized = BTreeMap::new();
    for record in document.records {
        if normalized
            .insert((record.resource, record.id), record)
            .is_some()
        {
            return Err(invalid());
        }
    }
    if normalized != records {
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
            remote: None,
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const TIME: &str = "2026-01-01T00:00:00Z";

    fn fixture(release_count: usize) -> (MetadataDocument, Vec<CapturedPage>) {
        let repo = json!({
            "id": 42, "name": "repo", "full_name": "owner/repo",
            "owner": {"login": "owner"}, "default_branch": "main",
            "archived": false, "fork": false, "private": false
        });
        let repository = github::repository(&repo).unwrap();
        let mut pages = Vec::new();
        let mut records = Vec::new();
        let mut add = |resource, endpoint: String, page, value: Value| {
            let record_count = if resource == Resource::Repository {
                1
            } else {
                value.as_array().unwrap().len()
            };
            pages.push(CapturedPage {
                resource,
                endpoint,
                captured_at: TIME.into(),
                page,
                record_count,
                bytes: serde_json::to_vec(&value).unwrap(),
            });
        };
        add(Resource::Repository, "/repos/owner/repo".into(), 1, repo);
        for (resource, suffix) in [
            (Resource::Labels, "labels?per_page=100"),
            (Resource::Milestones, "milestones?state=all&per_page=100"),
            (Resource::Issues, "issues?state=all&per_page=100"),
            (Resource::IssueComments, "issues/comments?per_page=100"),
            (Resource::PullRequests, "pulls?state=all&per_page=100"),
        ] {
            add(
                resource,
                format!("/repos/owner/repo/{suffix}"),
                1,
                json!([]),
            );
        }
        let releases: Vec<_> = (0..release_count)
            .map(|i| json!({"id": 7 + i, "name": format!("v{i}")}))
            .collect();
        for release in &releases {
            records.push(github::record(Resource::Releases, release, None).unwrap());
        }
        add(
            Resource::Releases,
            "/repos/owner/repo/releases?per_page=100".into(),
            1,
            json!(releases),
        );
        for i in 0..release_count {
            add(
                Resource::ReleaseAssets,
                format!("/repos/owner/repo/releases/{}/assets?per_page=100", 7 + i),
                i + 1,
                json!([]),
            );
        }
        (
            MetadataDocument {
                repository,
                records,
            },
            pages,
        )
    }

    #[test]
    fn empty_releases_and_empty_assets_have_distinct_inventories() {
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        init_vault(&vault).unwrap();
        for count in [0, 2] {
            let (document, pages) = fixture(count);
            let created = create_github_snapshot(&vault, &document, &pages, TIME, TIME).unwrap();
            assert!(verify(&vault, Some(&created.id)).unwrap()[0].1.is_clean());
        }
        let (document, mut pages) = fixture(2);
        pages.pop(); // The second release still needs an empty assets response.
        assert!(create_github_snapshot(&vault, &document, &pages, TIME, TIME).is_err());
        assert_eq!(list_snapshots(&vault).unwrap().len(), 2);
    }

    // Rewrite the hashes as well as the payload, so these checks exercise
    // semantic verification rather than the ordinary checksum check.
    fn rewrite(snapshot: &Path, path: &str, bytes: &[u8]) {
        let manifest_path = snapshot.join(MANIFEST);
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        let hash = digest(bytes);
        let files = manifest["files"].as_array_mut().unwrap();
        let file = files.iter_mut().find(|f| f["path"] == path).unwrap();
        file["sha256"] = json!(hash);
        file["size"] = json!(bytes.len());
        for page in manifest["github"]["inventory"].as_array_mut().unwrap() {
            if page["path"] == path {
                page["sha256"] = json!(hash);
            }
        }
        fs::write(snapshot.join(DATA_DIR).join(path), bytes).unwrap();
        fs::write(manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    }

    #[test]
    fn offline_verification_checks_raw_json_and_normalized_records() {
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        init_vault(&vault).unwrap();
        let (document, pages) = fixture(1);
        let created = create_github_snapshot(&vault, &document, &pages, TIME, TIME).unwrap();
        let snapshot = vault.join(SNAPSHOTS_DIR).join(&created.id);
        let manifest = fs::read(snapshot.join(MANIFEST)).unwrap();
        let document_path = snapshot.join(DATA_DIR).join(DOCUMENT_PATH);
        let original_document = fs::read(&document_path).unwrap();
        let mut changed: Value = serde_json::from_slice(&original_document).unwrap();
        changed["records"][0]["name"] = json!("incorrect");
        rewrite(
            &snapshot,
            DOCUMENT_PATH,
            &serde_json::to_vec(&changed).unwrap(),
        );
        assert!(verify(&vault, Some(&created.id)).is_err());
        fs::write(&document_path, original_document).unwrap();
        fs::write(snapshot.join(MANIFEST), &manifest).unwrap();
        let release_path = raw_path(Resource::Releases, 1);
        rewrite(&snapshot, &release_path, b"[]");
        assert!(verify(&vault, Some(&created.id)).is_err()); // Count mismatch.
        rewrite(&snapshot, &release_path, b"{invalid");
        assert!(verify(&vault, Some(&created.id)).is_err());
    }

    #[test]
    fn rejects_wrong_endpoints_and_noncontiguous_pages() {
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        init_vault(&vault).unwrap();
        let (document, mut pages) = fixture(1);
        pages[1].endpoint = "/repos/other/repo/labels?per_page=100".into();
        assert!(create_github_snapshot(&vault, &document, &pages, TIME, TIME).is_err());
        pages[1].endpoint = "/repos/owner/repo/labels?per_page=100&page=3".into();
        assert!(create_github_snapshot(&vault, &document, &pages, TIME, TIME).is_err());
        let (_, mut pages) = fixture(1);
        pages.last_mut().unwrap().endpoint =
            "/repos/owner/repo/releases/99/assets?per_page=100".into();
        assert!(create_github_snapshot(&vault, &document, &pages, TIME, TIME).is_err());
        assert!(list_snapshots(&vault).unwrap().is_empty());
    }
}
