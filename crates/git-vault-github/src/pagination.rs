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
                    let candidate = final_url.join(&next).map_err(|_| Error::UnsafeLink)?;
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
    if header.len() > 64 * 1024 {
        return Err(Error::UnsafeLink);
    }
    let mut parser = LinkParser {
        bytes: header.as_bytes(),
        pos: 0,
    };
    let mut next = None;
    loop {
        parser.ows();
        parser.expect(b'<')?;
        let start = parser.pos;
        while let Some(byte) = parser.peek() {
            if byte == b'>' {
                break;
            }
            if byte <= b' ' || byte >= 0x7f || byte == b'<' {
                return Err(Error::UnsafeLink);
            }
            parser.pos += 1;
        }
        let target =
            std::str::from_utf8(&parser.bytes[start..parser.pos]).map_err(|_| Error::UnsafeLink)?;
        parser.expect(b'>')?;
        let mut rel = None;
        let mut anchored = false;
        loop {
            parser.ows();
            if parser.peek() != Some(b';') {
                break;
            }
            parser.pos += 1;
            parser.ows();
            let name = parser.token()?;
            parser.ows();
            let value = if parser.peek() == Some(b'=') {
                parser.pos += 1;
                parser.ows();
                Some(parser.value()?)
            } else {
                None
            };
            if name.eq_ignore_ascii_case("rel") {
                if rel.is_some() {
                    return Err(Error::UnsafeLink);
                }
                rel = Some(value.ok_or(Error::UnsafeLink)?);
            } else if name.eq_ignore_ascii_case("anchor") {
                anchored = true;
            }
        }
        let rel = rel.ok_or(Error::UnsafeLink)?;
        if rel.split_ascii_whitespace().next().is_none() {
            return Err(Error::UnsafeLink);
        }
        for relation in rel.split_ascii_whitespace() {
            let registered = relation
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphabetic)
                && relation
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
            if !registered && Url::parse(relation).is_err() {
                return Err(Error::UnsafeLink);
            }
            if relation.eq_ignore_ascii_case("next")
                && (anchored || next.replace(target.to_owned()).is_some())
            {
                return Err(Error::UnsafeLink);
            }
        }
        match parser.peek() {
            None => break,
            Some(b',') => parser.pos += 1,
            _ => return Err(Error::UnsafeLink),
        }
    }
    Ok(next)
}

// RFC 8288 permits token and quoted-string parameter values, including quoted pairs.
struct LinkParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl LinkParser<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn ows(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, byte: u8) -> Result<()> {
        if self.peek() != Some(byte) {
            return Err(Error::UnsafeLink);
        }
        self.pos += 1;
        Ok(())
    }

    fn token(&mut self) -> Result<String> {
        let start = self.pos;
        while self
            .peek()
            .is_some_and(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_|\x60~".contains(&b))
        {
            self.pos += 1;
        }
        if self.pos == start {
            return Err(Error::UnsafeLink);
        }
        String::from_utf8(self.bytes[start..self.pos].to_vec()).map_err(|_| Error::UnsafeLink)
    }

    fn value(&mut self) -> Result<String> {
        if self.peek() != Some(b'"') {
            return self.token();
        }
        self.pos += 1;
        let mut value = Vec::new();
        loop {
            let byte = self.peek().ok_or(Error::UnsafeLink)?;
            self.pos += 1;
            match byte {
                b'"' => break,
                b'\\' => {
                    let escaped = self.peek().ok_or(Error::UnsafeLink)?;
                    if !(b' '..0x7f).contains(&escaped) {
                        return Err(Error::UnsafeLink);
                    }
                    self.pos += 1;
                    value.push(escaped);
                }
                b' '..=b'~' | b'\t' => value.push(byte),
                _ => return Err(Error::UnsafeLink),
            }
        }
        String::from_utf8(value).map_err(|_| Error::UnsafeLink)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_relations_follow_rfc_8288() {
        for header in [
            r#"<https://api.github.com/x?page=2>; rel="next""#,
            "<https://api.github.com/x?page=2>; rel=next",
            r#"<https://api.github.com/x?page=2>; title="a, b; \"c\""; REL = "prev NEXT"; type="application/json""#,
            r#"<https://api.github.com/x?page=1>; rel=prev, <https://api.github.com/x?page=2>; rel=next, <https://api.github.com/x?page=9>; rel=last"#,
        ] {
            assert_eq!(
                next_link(Some(header)).unwrap().as_deref(),
                Some("https://api.github.com/x?page=2")
            );
        }
        assert_eq!(next_link(None).unwrap(), None);
        assert_eq!(
            next_link(Some("<x>; rel=prev, <y>; rel=last")).unwrap(),
            None
        );
    }

    #[test]
    fn malformed_or_ambiguous_links_fail_closed() {
        for header in [
            "",
            "<x>; rel=\"next",
            "<x>; rel=next,",
            "<x>; rel=next, <y>; rel=next",
            "<x>; rel=next; rel=prev",
            "<x>; rel=\"next,prev\"",
            "<x>; rel=next; anchor=\"/other\"",
            "<x>; title=\"missing relation\"",
            "<x>; rel=next garbage",
            "<x<y>; rel=next",
        ] {
            assert!(
                matches!(next_link(Some(header)), Err(Error::UnsafeLink)),
                "{header}"
            );
        }
    }
}
