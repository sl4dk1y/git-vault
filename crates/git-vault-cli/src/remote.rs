//! Unified GitHub backup orchestration. No stage is published independently.
use super::{map_error, map_git_error, map_github_error};
use git_vault_core::Resource;
use git_vault_github::Client;
use git_vault_storage::{self as storage, AssetSource, PublicationState};
use std::{
    path::Path,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, (i32, String)>;

pub fn backup(client: &Client, name: &str, vault: &Path) -> Result<()> {
    let started = git_vault_github::capture_timestamp().map_err(map_github_error)?;
    let identity = client
        .repository(name)
        .map_err(|e| stage("repository discovery", map_github_error(e)))?;
    let scratch = tempfile::Builder::new()
        .prefix("git-vault-remote-")
        .tempdir()
        .map_err(|_| (5, "could not create private temporary directory".into()))?;
    let (bundle, git) = git_vault_git::capture_github_bundle(&identity.full_name, scratch.path())
        .map_err(|e| stage("Git mirror and bundle", map_git_error(e)))?;
    let export = client
        .export(&identity.full_name)
        .map_err(|e| stage("metadata export", map_github_error(e)))?;
    if export.document.repository.id != identity.id
        || !export
            .document
            .repository
            .full_name
            .eq_ignore_ascii_case(&identity.full_name)
        || export.document.repository.default_branch != identity.default_branch
        || git.head.symbolic_ref.as_deref()
            != Some(&format!("refs/heads/{}", identity.default_branch))
    {
        return Err((
            5,
            "repository identity or default branch changed during capture".into(),
        ));
    }
    let records: Vec<_> = export
        .document
        .records
        .iter()
        .filter(|r| r.resource == Resource::ReleaseAssets)
        .collect();
    if records.len() > storage::MAX_ASSETS {
        return Err((5, "release asset count exceeds limit".into()));
    }
    let mut total = 0u64;
    let mut assets = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(1800);
    for record in records {
        let size = record.size.ok_or((5, "release asset lacks size".into()))?;
        total = total
            .checked_add(size)
            .ok_or((5, "release asset size overflow".into()))?;
        if size > storage::MAX_ASSET_BYTES
            || total > storage::MAX_ASSETS_BYTES
            || Instant::now() >= deadline
        {
            return Err((5, "release asset size or duration limit exceeded".into()));
        }
        let release_id = record
            .release_id
            .ok_or((5, "release asset lacks release ID".into()))?;
        let filename = record
            .name
            .clone()
            .ok_or((5, "release asset lacks filename".into()))?;
        let source = scratch.path().join(format!("asset-{}.bin", record.id));
        client
            .download_asset(&identity.full_name, record.id, size, &source)
            .map_err(|e| stage(&format!("release asset {}", record.id), map_github_error(e)))?;
        if Instant::now() >= deadline {
            return Err((5, "release asset duration limit exceeded".into()));
        }
        assets.push(AssetSource {
            release_id,
            asset_id: record.id,
            filename,
            declared_size: size,
            content_type: record.content_type.clone(),
            source,
        });
    }
    let completed = git_vault_github::capture_timestamp().map_err(map_github_error)?;
    let expected = git.clone();
    let capture = storage::RemoteCapture {
        bundle: &bundle,
        git,
        document: &export.document,
        pages: &export.pages,
        started_at: &started,
        metadata_started_at: &export.started_at,
        metadata_completed_at: &export.completed_at,
        completed_at: &completed,
        assets: &assets,
    };
    let result = storage::create_remote_snapshot(vault, capture, |path| {
        git_vault_git::verify_staged_bundle(path, &expected).map_err(|e| e.to_string())
    })
    .map_err(|e| stage("snapshot publication", map_error(e)))?;
    match result.state {
        PublicationState::Published => {
            println!("Created complete GitHub backup {}", result.id);
            Ok(())
        }
        PublicationState::PublishedWithUncertainDurability => Err((
            4,
            format!(
                "snapshot {} published with uncertain durability: {}",
                result.id,
                result
                    .durability_detail
                    .unwrap_or_else(|| "sync failed".into())
            ),
        )),
    }
}

fn stage(name: &str, (code, message): (i32, String)) -> (i32, String) {
    (code, format!("{name}: {message}"))
}
