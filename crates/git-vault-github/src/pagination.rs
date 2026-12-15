//! Validate and follow GitHub pagination links.
use super::*;

impl Client {
    pub(super) fn pages(
        &self,
        path: &str,
        repo_id: Option<u64>,
        budget: &mut Budget,
        mut consume: impl FnMut(RawPage, &[Value]) -> Result<()>,
    ) -> Result<()> {
        let mut url = self.url(path)?;
        let original_path = url.path().to_owned();
        let original_query: BTreeMap<String, String> = url
            .query_pairs()
            .filter(|(key, _)| key != "page")
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect();
        let mut visited = HashSet::new();
        for page in 1..=MAX_PAGES {
            if !visited.insert(url.as_str().to_owned()) {
                return Err(Error::UnsafeLink);
            }
            let (bytes, link, final_url) = self.get(url, budget, false, false)?;
            let values: Vec<Value> = parse(&bytes)?;
            budget.records = budget
                .records
                .checked_add(values.len())
                .ok_or(Error::Limit)?;
            if budget.records > MAX_RECORDS {
                return Err(Error::Limit);
            }
            let next = next_link(link.as_deref())?;
            let raw = RawPage {
                resource: Resource::Repository,
                endpoint: endpoint(&final_url),
                captured_at: timestamp()?,
                page,
                record_count: values.len(),
                bytes,
            };
            consume(raw, &values)?;
            match next {
                None => return Ok(()),
                Some(next) => {
                    let candidate = Url::parse(&next).map_err(|_| Error::UnsafeLink)?;
                    self.validate_page(&candidate, &original_path, repo_id)?;
                    let query: BTreeMap<String, String> = candidate
                        .query_pairs()
                        .map(|(key, value)| (key.into_owned(), value.into_owned()))
                        .collect();
                    if query.get("page").and_then(|v| v.parse::<usize>().ok()) != Some(page + 1)
                        || query
                            .iter()
                            .filter(|(key, _)| key.as_str() != "page")
                            .any(|(key, value)| original_query.get(key) != Some(value))
                        || original_query.keys().any(|key| !query.contains_key(key))
                    {
                        return Err(Error::UnsafeLink);
                    }
                    url = candidate;
                }
            }
        }
        Err(Error::Limit)
    }

    pub(super) fn validate_page(
        &self,
        url: &Url,
        original_path: &str,
        repo_id: Option<u64>,
    ) -> Result<()> {
        self.same_origin(url)?;
        let path_ok = url.path() == original_path
            || repo_id.is_some_and(|id| {
                let suffix = original_path
                    .strip_prefix("/repos/")
                    .and_then(|s| s.splitn(3, '/').nth(2));
                suffix.is_some_and(|s| url.path() == format!("/repositories/{id}/{s}"))
            });
        if !path_ok {
            return Err(Error::UnsafeLink);
        }
        let mut keys = BTreeSet::new();
        for (key, value) in url.query_pairs() {
            if !matches!(
                key.as_ref(),
                "page" | "per_page" | "state" | "visibility" | "affiliation" | "sort" | "direction"
            ) || !keys.insert(key.to_string())
                || value.len() > 100
            {
                return Err(Error::UnsafeLink);
            }
            if matches!(key.as_ref(), "page" | "per_page")
                && !value.parse::<usize>().is_ok_and(|n| n > 0)
            {
                return Err(Error::UnsafeLink);
            }
        }
        Ok(())
    }
}

fn next_link(header: Option<&str>) -> Result<Option<String>> {
    let Some(header) = header else {
        return Ok(None);
    };
    let mut parts = Vec::new();
    let (mut start, mut angle, mut quoted) = (0, false, false);
    for (index, ch) in header.char_indices() {
        match ch {
            '<' if !quoted => angle = true,
            '>' if !quoted => angle = false,
            '"' if !angle => quoted = !quoted,
            ',' if !angle && !quoted => {
                parts.push(&header[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    if angle || quoted {
        return Err(Error::UnsafeLink);
    }
    parts.push(&header[start..]);
    let mut next = None;
    for part in parts.into_iter().filter(|p| !p.trim().is_empty()) {
        let (url, params) = part.trim().split_once('>').ok_or(Error::UnsafeLink)?;
        let url = url.strip_prefix('<').ok_or(Error::UnsafeLink)?;
        if params.split(';').any(|p| p.trim() == "rel=\"next\"")
            && next.replace(url.to_owned()).is_some()
        {
            return Err(Error::UnsafeLink);
        }
    }
    Ok(next)
}
