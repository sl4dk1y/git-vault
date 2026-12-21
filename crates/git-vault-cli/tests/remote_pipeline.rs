//! Offline end-to-end fixtures for unified snapshots. No GitHub credentials or network.
use git_vault_core::{CapturedPage, MetadataDocument, Resource, github};
use git_vault_storage::{self as storage, AssetSource};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_TERMINAL_PROMPT", "0")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "fixture Git command failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn metadata() -> (MetadataDocument, Vec<CapturedPage>) {
    let repo = json!({"id":42,"name":"repo","full_name":"owner/repo","owner":{"login":"owner"},
        "visibility":"public","default_branch":"main","archived":false,"fork":false});
    let release = json!({"id":70,"name":"v1"});
    let asset1 = json!({"id":81,"name":"../same.bin","size":3,"content_type":"application/octet-stream","digest":"sha256:BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"});
    let asset2 = json!({"id":82,"name":"../same.bin","size":0,"content_type":"application/octet-stream","digest":"sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"});
    let mut records = vec![github::record(Resource::Releases, &release, None).unwrap()];
    for asset in [&asset1, &asset2] {
        records.push(github::record(Resource::ReleaseAssets, asset, Some(70)).unwrap());
    }
    let timestamp = "2026-12-17T12:00:00Z";
    let mut pages = Vec::new();
    for (resource, suffix, value) in [
        (Resource::Repository, "", repo.clone()),
        (Resource::Labels, "/labels?per_page=100", json!([])),
        (
            Resource::Milestones,
            "/milestones?per_page=100&state=all",
            json!([]),
        ),
        (
            Resource::Issues,
            "/issues?per_page=100&state=all",
            json!([]),
        ),
        (
            Resource::IssueComments,
            "/issues/comments?per_page=100",
            json!([]),
        ),
        (
            Resource::PullRequests,
            "/pulls?per_page=100&state=all",
            json!([]),
        ),
        (
            Resource::Releases,
            "/releases?per_page=100",
            json!([release]),
        ),
        (
            Resource::ReleaseAssets,
            "/releases/70/assets?per_page=100",
            json!([asset1, asset2]),
        ),
    ] {
        let count = if resource == Resource::Repository {
            1
        } else {
            value.as_array().unwrap().len()
        };
        pages.push(CapturedPage {
            resource,
            endpoint: format!("/repos/owner/repo{suffix}"),
            captured_at: timestamp.into(),
            page: 1,
            record_count: count,
            bytes: serde_json::to_vec(&value).unwrap(),
        });
    }
    (
        MetadataDocument {
            repository: github::repository(&repo).unwrap(),
            records,
        },
        pages,
    )
}

#[test]
fn unified_round_trip_and_reject_incomplete_or_corrupt_assets() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("repo");
    let vault = temp.path().join("vault");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "--template=", "--initial-branch=main"]);
    fs::write(repo.join("a"), b"content").unwrap();
    git(&repo, &["add", "a"]);
    git(
        &repo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-m",
            "initial",
        ],
    );
    git(&repo, &["branch", "feature"]);
    git(&repo, &["tag", "v1"]);
    git(&repo, &["update-ref", "refs/pull/1/head", "HEAD"]);
    storage::init_vault(&vault).unwrap();
    let local = git_vault_git::backup_repository(&repo, &vault).unwrap();
    let bundle = storage::verified_git_bundle(&vault, &local.id)
        .unwrap()
        .unwrap();
    let (document, pages) = metadata();
    let mut assets = Vec::new();
    for id in [81, 82] {
        let source = temp.path().join(format!("{id}"));
        fs::write(
            &source,
            if id == 81 {
                b"abc".as_slice()
            } else {
                b"".as_slice()
            },
        )
        .unwrap();
        assets.push(AssetSource {
            release_id: 70,
            asset_id: id,
            filename: "../same.bin".into(),
            declared_size: if id == 81 { 3 } else { 0 },
            content_type: Some("application/octet-stream".into()),
            source,
        });
    }
    let t = "2026-12-17T12:00:00Z";
    let publish = |assets: &[AssetSource]| {
        storage::create_remote_snapshot(
            &vault,
            storage::RemoteCapture {
                bundle: &bundle.path,
                git: bundle.metadata.clone(),
                document: &document,
                pages: &pages,
                started_at: t,
                metadata_started_at: t,
                metadata_completed_at: t,
                completed_at: t,
                assets,
            },
            |path| {
                git_vault_git::verify_staged_bundle(path, &bundle.metadata)
                    .map_err(|e| e.to_string())
            },
        )
    };
    for digest in [
        "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        "sha256:abc",
        "sha256:zzzz",
        "sha512:abcd",
        "",
    ] {
        let mut changed: Vec<_> = pages
            .iter()
            .map(|p| CapturedPage {
                resource: p.resource,
                endpoint: p.endpoint.clone(),
                captured_at: p.captured_at.clone(),
                page: p.page,
                record_count: p.record_count,
                bytes: p.bytes.clone(),
            })
            .collect();
        let page = changed
            .iter_mut()
            .find(|p| p.resource == Resource::ReleaseAssets)
            .unwrap();
        let mut body: Value = serde_json::from_slice(&page.bytes).unwrap();
        body[0]["digest"] = json!(digest);
        page.bytes = serde_json::to_vec(&body).unwrap();
        let result = storage::create_remote_snapshot(
            &vault,
            storage::RemoteCapture {
                bundle: &bundle.path,
                git: bundle.metadata.clone(),
                document: &document,
                pages: &changed,
                started_at: t,
                metadata_started_at: t,
                metadata_completed_at: t,
                completed_at: t,
                assets: &assets,
            },
            |path| {
                git_vault_git::verify_staged_bundle(path, &bundle.metadata)
                    .map_err(|e| e.to_string())
            },
        );
        let error = result.unwrap_err().to_string();
        assert!(!error.contains("test-only-token"));
        assert!(
            error.contains("digest"),
            "unexpected failure for {digest}: {error}"
        );
        assert_eq!(fs::read_dir(vault.join("snapshots")).unwrap().count(), 1);
    }
    assert!(publish(&assets[..1]).is_err());
    let snapshot = publish(&assets).unwrap();
    let manifest_path = vault
        .join("snapshots")
        .join(&snapshot.id)
        .join("manifest.json");
    let original_manifest = fs::read(&manifest_path).unwrap();
    let mut reversed: Value = serde_json::from_slice(&original_manifest).unwrap();
    reversed["remote"]["completed_at"] = json!("2026-12-16T12:00:00Z");
    fs::write(&manifest_path, serde_json::to_vec(&reversed).unwrap()).unwrap();
    assert!(storage::verified_remote_snapshot(&vault, &snapshot.id).is_err());
    fs::write(&manifest_path, original_manifest).unwrap();
    let dest = temp.path().join("restored");
    let result =
        git_vault_git::restore_remote_repository(&vault, &snapshot.id, &dest, true).unwrap();
    assert_eq!(result.state, storage::RestoreState::DryRunReady);
    assert!(!dest.exists());
    let restored =
        git_vault_git::restore_remote_repository(&vault, &snapshot.id, &dest, false).unwrap();
    #[cfg(windows)]
    assert_eq!(
        restored.state,
        storage::RestoreState::PublishedWithUncertainDurability
    );
    #[cfg(not(windows))]
    assert_eq!(restored.state, storage::RestoreState::Published);
    assert!(dest.join("repository.git/HEAD").exists());
    assert_eq!(fs::read(dest.join("assets/81.bin")).unwrap(), b"abc");
    assert_eq!(fs::read(dest.join("assets/82.bin")).unwrap(), b"");
    assert!(dest.join("github/records.json").exists());
    assert!(git_vault_git::restore_remote_repository(&vault, &snapshot.id, &dest, false).is_err());
    let asset = vault
        .join("snapshots")
        .join(&snapshot.id)
        .join("data/assets/81.bin");
    fs::write(asset, b"bad").unwrap();
    assert!(git_vault_git::verify_snapshot_bundle(&vault, &snapshot.id).is_err());
    let mut report: Value = serde_json::from_slice(
        &fs::read(
            vault
                .join("snapshots")
                .join(&snapshot.id)
                .join("manifest.json"),
        )
        .unwrap(),
    )
    .unwrap();
    report["remote"]["completeness"] = json!("partial");
    fs::write(
        vault
            .join("snapshots")
            .join(&snapshot.id)
            .join("manifest.json"),
        serde_json::to_vec(&report).unwrap(),
    )
    .unwrap();
    assert!(storage::verified_remote_snapshot(&vault, &snapshot.id).is_err());
}
