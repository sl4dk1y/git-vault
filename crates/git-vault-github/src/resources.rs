//! Resource discovery, normalization and metadata export orchestration.
use super::*;

impl Client {
    pub fn identity(&self) -> Result<Option<String>> {
        if self.token.is_none() {
            return Ok(None);
        }
        let mut budget = Budget::new();
        let (bytes, _, _) = self.get(self.url("/user")?, &mut budget, true, false)?;
        let value: Value = parse(&bytes)?;
        Ok(Some(string(&value, "login")?))
    }

    pub fn repositories(&self) -> Result<Vec<Repository>> {
        if self.token.is_none() {
            return Err(Error::MissingToken);
        }
        let mut budget = Budget::new();
        let mut repositories = Vec::new();
        let mut ids = BTreeSet::new();
        self.pages("/user/repos?per_page=100&visibility=all&affiliation=owner,collaborator,organization_member",
            None, &mut budget, |_, values| {
                for value in values {
                    let repo = repository(value)?;
                    if ids.insert(repo.id) { repositories.push(repo); }
                }
                Ok(())
            })?;
        Ok(repositories)
    }

    pub fn repository(&self, name: &str) -> Result<Repository> {
        let mut budget = Budget::new();
        self.repo_page(name, &mut budget).map(|(repo, _)| repo)
    }

    fn repo_page(&self, name: &str, budget: &mut Budget) -> Result<(Repository, RawPage)> {
        validate_name(name)?;
        let url = self.url(&format!("/repos/{name}"))?;
        let (bytes, _, final_url) = self.get(url, budget, false, true)?;
        let value: Value = parse(&bytes)?;
        let repo = repository(&value)?;
        validate_name(&repo.full_name)?;
        let page = RawPage {
            resource: Resource::Repository,
            endpoint: endpoint(&final_url),
            captured_at: timestamp()?,
            page: 1,
            record_count: 1,
            bytes,
        };
        Ok((repo, page))
    }

    pub fn export(&self, name: &str) -> Result<Export> {
        let started_at = timestamp()?;
        let mut budget = Budget::new();
        let (repo, page) = self.repo_page(name, &mut budget)?;
        let prefix = format!("/repos/{}", repo.full_name);
        let mut pages = vec![page];
        let mut records = Vec::new();
        let mut seen = BTreeSet::new();
        let mut releases = Vec::new();
        for (resource, suffix) in [
            (Resource::Labels, "/labels?per_page=100"),
            (Resource::Milestones, "/milestones?state=all&per_page=100"),
            (Resource::Issues, "/issues?state=all&per_page=100"),
            (Resource::IssueComments, "/issues/comments?per_page=100"),
            (Resource::PullRequests, "/pulls?state=all&per_page=100"),
            (Resource::Releases, "/releases?per_page=100"),
        ] {
            let path = format!("{prefix}{suffix}");
            self.pages(&path, Some(repo.id), &mut budget, |raw, values| {
                let page = pages.iter().filter(|p| p.resource == resource).count() + 1;
                for value in values {
                    if resource == Resource::Issues && value.get("pull_request").is_some() {
                        continue;
                    }
                    let record = record(resource, value, None)?;
                    if seen.insert((resource, record.id)) {
                        if resource == Resource::Releases {
                            releases.push(record.id);
                        }
                        records.push(record);
                    }
                }
                pages.push(RawPage {
                    resource,
                    page,
                    ..raw
                });
                Ok(())
            })?;
        }
        let mut asset_page = 0;
        for release_id in releases {
            let path = format!("{prefix}/releases/{release_id}/assets?per_page=100");
            self.pages(&path, Some(repo.id), &mut budget, |raw, values| {
                asset_page += 1;
                for value in values {
                    let item = record(Resource::ReleaseAssets, value, Some(release_id))?;
                    if seen.insert((Resource::ReleaseAssets, item.id)) {
                        records.push(item);
                    }
                }
                pages.push(RawPage {
                    resource: Resource::ReleaseAssets,
                    page: asset_page,
                    ..raw
                });
                Ok(())
            })?;
        }
        Ok(Export {
            document: MetadataDocument {
                repository: repo,
                records,
            },
            pages,
            started_at,
            completed_at: timestamp()?,
        })
    }
}

pub(super) fn validate_name(name: &str) -> Result<()> {
    let parts: Vec<_> = name.split('/').collect();
    if parts.len() != 2
        || parts.iter().any(|s| {
            s.is_empty()
                || s.len() > 100
                || *s == "."
                || *s == ".."
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        })
    {
        return Err(Error::InvalidInput);
    }
    Ok(())
}
pub(super) fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|_| Error::InvalidResponse)
}
pub(super) fn string(value: &Value, key: &str) -> Result<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or(Error::InvalidResponse)
}
pub(super) fn optional(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}
pub(super) fn id(value: &Value) -> Result<u64> {
    value
        .get("id")
        .and_then(Value::as_u64)
        .filter(|id| *id > 0)
        .ok_or(Error::InvalidResponse)
}
pub(super) fn repository(v: &Value) -> Result<Repository> {
    let full_name = string(v, "full_name")?;
    validate_name(&full_name).map_err(|_| Error::InvalidResponse)?;
    Ok(Repository {
        id: id(v)?,
        owner: string(&v["owner"], "login")?,
        name: string(v, "name")?,
        full_name,
        visibility: optional(v, "visibility").unwrap_or_else(|| {
            if v["private"] == true {
                "private".into()
            } else {
                "public".into()
            }
        }),
        default_branch: string(v, "default_branch")?,
        archived: v["archived"].as_bool().ok_or(Error::InvalidResponse)?,
        fork: v["fork"].as_bool().ok_or(Error::InvalidResponse)?,
        created_at: optional(v, "created_at"),
        updated_at: optional(v, "updated_at"),
        pushed_at: optional(v, "pushed_at"),
        size_kib: v["size"].as_u64(),
    })
}
pub(super) fn record(resource: Resource, v: &Value, release_id: Option<u64>) -> Result<Record> {
    let issue_number = if resource == Resource::IssueComments {
        let url = Url::parse(&string(v, "issue_url")?).map_err(|_| Error::InvalidResponse)?;
        Some(
            url.path_segments()
                .and_then(|mut s| s.next_back())
                .and_then(|s| s.parse().ok())
                .ok_or(Error::InvalidResponse)?,
        )
    } else {
        None
    };
    Ok(Record {
        resource,
        id: id(v)?,
        number: v["number"].as_u64(),
        name: optional(v, "name"),
        title: optional(v, "title"),
        state: optional(v, "state"),
        body: optional(v, "body"),
        author: v.get("user").and_then(|u| optional(u, "login")),
        description: optional(v, "description"),
        tag_name: optional(v, "tag_name"),
        draft: v["draft"].as_bool(),
        prerelease: v["prerelease"].as_bool(),
        size: v["size"].as_u64(),
        content_type: optional(v, "content_type"),
        issue_number,
        release_id,
        created_at: optional(v, "created_at"),
        updated_at: optional(v, "updated_at"),
    })
}
pub(super) fn timestamp() -> Result<String> {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(|_| Error::InvalidResponse)
}
