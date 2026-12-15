//! Provider-neutral records for versioned Git Vault metadata snapshots.

pub mod github;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Repository {
    pub id: u64,
    pub owner: String,
    pub name: String,
    pub full_name: String,
    pub visibility: String,
    pub default_branch: String,
    pub archived: bool,
    pub fork: bool,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub pushed_at: Option<String>,
    pub size_kib: Option<u64>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Resource {
    Repository,
    Labels,
    Milestones,
    Issues,
    IssueComments,
    PullRequests,
    Releases,
    ReleaseAssets,
}

impl Resource {
    pub const ALL: [Self; 8] = [
        Self::Repository,
        Self::Labels,
        Self::Milestones,
        Self::Issues,
        Self::IssueComments,
        Self::PullRequests,
        Self::Releases,
        Self::ReleaseAssets,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Repository => "repository",
            Self::Labels => "labels",
            Self::Milestones => "milestones",
            Self::Issues => "issues",
            Self::IssueComments => "issue_comments",
            Self::PullRequests => "pull_requests",
            Self::Releases => "releases",
            Self::ReleaseAssets => "release_assets",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub resource: Resource,
    pub id: u64,
    pub number: Option<u64>,
    pub name: Option<String>,
    pub title: Option<String>,
    pub state: Option<String>,
    pub body: Option<String>,
    pub author: Option<String>,
    pub description: Option<String>,
    pub tag_name: Option<String>,
    pub draft: Option<bool>,
    pub prerelease: Option<bool>,
    pub size: Option<u64>,
    pub content_type: Option<String>,
    pub issue_number: Option<u64>,
    pub release_id: Option<u64>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MetadataDocument {
    pub repository: Repository,
    pub records: Vec<Record>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Completeness {
    Complete,
    Unavailable,
    Unsupported,
    Skipped,
    Partial,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InventoryPage {
    pub resource: Resource,
    pub endpoint: String,
    pub api_version: String,
    pub captured_at: String,
    pub page: usize,
    pub record_count: usize,
    pub path: String,
    pub sha256: String,
    pub completeness: Completeness,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GitHubMetadata {
    pub repository_id: u64,
    pub full_name: String,
    pub started_at: String,
    pub completed_at: String,
    pub api_version: String,
    pub completeness: Completeness,
    pub inventory: Vec<InventoryPage>,
}

/// An exact response body and its capture provenance. Bodies may contain sensitive data.
pub struct CapturedPage {
    pub resource: Resource,
    pub endpoint: String,
    pub captured_at: String,
    pub page: usize,
    pub record_count: usize,
    pub bytes: Vec<u8>,
}
