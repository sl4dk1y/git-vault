//! Shared normalization of GitHub response bodies for export and offline verification.

use super::{Record, Repository, Resource};
use serde_json::Value;
use url::Url;

pub fn valid_repository_name(name: &str) -> bool {
    let parts: Vec<_> = name.split('/').collect();
    parts.len() == 2
        && parts.iter().all(|s| {
            !s.is_empty()
                && s.len() <= 100
                && *s != "."
                && *s != ".."
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        })
}

fn string(value: &Value, key: &str) -> Option<String> {
    value.get(key)?.as_str().map(str::to_owned)
}

fn id(value: &Value) -> Option<u64> {
    value.get("id")?.as_u64().filter(|id| *id > 0)
}

pub fn repository(value: &Value) -> Option<Repository> {
    let full_name = string(value, "full_name")?;
    if !valid_repository_name(&full_name) {
        return None;
    }
    Some(Repository {
        id: id(value)?,
        owner: string(&value["owner"], "login")?,
        name: string(value, "name")?,
        full_name,
        visibility: string(value, "visibility").unwrap_or_else(|| {
            if value["private"] == true {
                "private"
            } else {
                "public"
            }
            .into()
        }),
        default_branch: string(value, "default_branch")?,
        archived: value["archived"].as_bool()?,
        fork: value["fork"].as_bool()?,
        created_at: string(value, "created_at"),
        updated_at: string(value, "updated_at"),
        pushed_at: string(value, "pushed_at"),
        size_kib: value["size"].as_u64(),
    })
}

pub fn record(resource: Resource, value: &Value, release_id: Option<u64>) -> Option<Record> {
    let issue_number = if resource == Resource::IssueComments {
        let url = Url::parse(&string(value, "issue_url")?).ok()?;
        Some(url.path_segments()?.next_back()?.parse().ok()?)
    } else {
        None
    };
    Some(Record {
        resource,
        id: id(value)?,
        number: value["number"].as_u64(),
        name: string(value, "name"),
        title: string(value, "title"),
        state: string(value, "state"),
        body: string(value, "body"),
        author: value.get("user").and_then(|u| string(u, "login")),
        description: string(value, "description"),
        tag_name: string(value, "tag_name"),
        draft: value["draft"].as_bool(),
        prerelease: value["prerelease"].as_bool(),
        size: value["size"].as_u64(),
        content_type: string(value, "content_type"),
        issue_number,
        release_id,
        created_at: string(value, "created_at"),
        updated_at: string(value, "updated_at"),
    })
}
