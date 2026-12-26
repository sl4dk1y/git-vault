//! Verified HTTPS transport, bounded retries and redirect policy.
use super::*;

pub(super) struct Budget {
    pub(super) deadline: Instant,
    pub(super) bytes: usize,
    pub(super) records: usize,
}
impl Budget {
    pub(super) fn new() -> Self {
        Self {
            deadline: Instant::now() + Duration::from_secs(120),
            bytes: 0,
            records: 0,
        }
    }
    pub(super) fn remaining(&self) -> Result<Duration> {
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|v| !v.is_zero())
            .ok_or(Error::Timeout)
    }
}

impl Client {
    pub(super) fn build(origin: Url, token: Option<Token>) -> Result<Self> {
        let http = HttpClient::builder()
            .no_proxy()
            .user_agent(concat!("git-vault/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .redirect(Policy::none())
            .build()
            .map_err(|_| Error::Transport)?;
        Ok(Self {
            http,
            origin,
            token,
            #[cfg(test)]
            no_wait: false,
        })
    }

    pub(super) fn url(&self, path: &str) -> Result<Url> {
        self.origin.join(path).map_err(|_| Error::UnsafeLink)
    }

    pub(super) fn same_origin(&self, url: &Url) -> Result<()> {
        if url.scheme() != self.origin.scheme()
            || url.host_str() != self.origin.host_str()
            || url.port_or_known_default() != self.origin.port_or_known_default()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(Error::UnsafeLink);
        }
        Ok(())
    }

    pub(super) fn get(
        &self,
        mut url: Url,
        budget: &mut Budget,
        identity: bool,
        repo_redirect: bool,
    ) -> Result<(Vec<u8>, Option<String>, Url)> {
        let mut redirects = 0;
        let mut retries = 0;
        loop {
            self.same_origin(&url)?;
            let remaining = budget.remaining()?;
            let mut request = self
                .http
                .get(url.clone())
                .timeout(remaining.min(Duration::from_secs(30)))
                .header(ACCEPT, "application/vnd.github+json")
                .header("X-GitHub-Api-Version", API_VERSION);
            if let Some(token) = &self.token {
                let mut header = HeaderValue::from_str(&format!("Bearer {}", token.0))
                    .map_err(|_| Error::InvalidToken)?;
                header.set_sensitive(true);
                request = request.header(AUTHORIZATION, header);
            } else if identity {
                return Err(Error::MissingToken);
            }
            let mut response = request.send().map_err(|e| {
                if e.is_timeout() {
                    Error::Timeout
                } else {
                    Error::Transport
                }
            })?;
            let status = response.status().as_u16();
            if (300..400).contains(&status) {
                if !repo_redirect || redirects >= 2 {
                    return Err(Error::UnsafeLink);
                }
                let location = response
                    .headers()
                    .get(LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or(Error::UnsafeLink)?;
                let target = url.join(location).map_err(|_| Error::UnsafeLink)?;
                self.same_origin(&target)?;
                let parts: Vec<_> = target.path().trim_start_matches('/').split('/').collect();
                let valid = match parts.as_slice() {
                    ["repositories", id] => id.parse::<u64>().is_ok_and(|n| n > 0),
                    ["repos", owner, repo] => validate_name(&format!("{owner}/{repo}")).is_ok(),
                    _ => false,
                };
                if !valid || target.query().is_some() {
                    return Err(Error::UnsafeLink);
                }
                redirects += 1;
                url = target;
                continue;
            }
            if status == 401 {
                return Err(Error::Unauthorized);
            }
            if status == 404 {
                return Err(Error::NotFound);
            }
            let header = |name: &str| {
                response
                    .headers()
                    .get(name)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned)
            };
            let retry_after = response
                .headers()
                .get(RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let limit = header("x-ratelimit-limit").and_then(|v| v.parse::<u64>().ok());
            let primary = header("x-ratelimit-remaining").as_deref() == Some("0");
            let reset = header("x-ratelimit-reset").and_then(|v| v.parse::<u64>().ok());
            let mut limited =
                status == 429 || (status == 403 && (primary || retry_after.is_some()));
            if status == 403 && !limited {
                let mut body = Vec::new();
                response
                    .by_ref()
                    .take(4096)
                    .read_to_end(&mut body)
                    .map_err(read_error)?;
                let text = String::from_utf8_lossy(&body).to_lowercase();
                limited = text.contains("secondary rate limit") || text.contains("abuse detection");
            }
            if limited || (500..600).contains(&status) {
                let delay = if limited {
                    if let Some(value) = retry_after {
                        value.parse::<u64>().ok().map(Duration::from_secs).ok_or(
                            Error::RateLimited {
                                retry_after: None,
                                limit,
                            },
                        )?
                    } else if primary {
                        let now = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs();
                        Duration::from_secs(
                            reset
                                .unwrap_or(now.saturating_add(60))
                                .saturating_sub(now)
                                .max(1),
                        )
                    } else {
                        Duration::from_secs(60 * (1 << retries))
                    }
                } else {
                    let jitter = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .subsec_millis() as u64
                        % 200;
                    Duration::from_millis((500 << retries) + jitter)
                };
                if retries >= MAX_RETRIES
                    || delay > Duration::from_secs(60)
                    || delay >= budget.remaining()?
                {
                    return Err(if limited {
                        Error::RateLimited {
                            retry_after: Some(delay.as_secs()),
                            limit,
                        }
                    } else {
                        Error::RetryExhausted
                    });
                }
                retries += 1;
                #[cfg(test)]
                if self.no_wait {
                    continue;
                }
                std::thread::sleep(delay);
                continue;
            }
            if status == 403 {
                return Err(Error::Forbidden);
            }
            if !(200..300).contains(&status) {
                return Err(Error::Http(status));
            }
            let links = response
                .headers()
                .get_all(LINK)
                .iter()
                .map(|value| {
                    value
                        .to_str()
                        .map(str::to_owned)
                        .map_err(|_| Error::UnsafeLink)
                })
                .collect::<Result<Vec<_>>>()?;
            let link = (!links.is_empty()).then(|| links.join(","));
            let limit = MAX_RESPONSE.min(MAX_TOTAL.saturating_sub(budget.bytes));
            let mut bytes = Vec::new();
            response
                .take(limit as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(read_error)?;
            if bytes.len() > limit {
                return Err(Error::Limit);
            }
            budget.bytes += bytes.len();
            budget.remaining()?;
            return Ok((bytes, link, url));
        }
    }
}
pub(super) fn endpoint(url: &Url) -> String {
    let mut result = url.path().to_owned();
    if let Some(query) = url.query() {
        result.push('?');
        result.push_str(query);
    }
    result
}

fn read_error(error: std::io::Error) -> Error {
    if matches!(
        error.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    ) || error
        .get_ref()
        .and_then(|e| e.downcast_ref::<reqwest::Error>())
        .is_some_and(reqwest::Error::is_timeout)
    {
        Error::Timeout
    } else {
        Error::Transport
    }
}

impl Client {
    /// Download a release asset from its canonical API endpoint. Redirects never
    /// receive authorization, including redirects back to the API origin.
    pub fn download_asset(
        &self,
        repository: &str,
        asset_id: u64,
        size: u64,
        path: &std::path::Path,
    ) -> Result<()> {
        validate_name(repository)?;
        if asset_id == 0 || size > 128 * 1024 * 1024 {
            return Err(Error::Limit);
        }
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut url = self.url(&format!("/repos/{repository}/releases/assets/{asset_id}"))?;
        let mut initial = true;
        for _ in 0..=2 {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .ok_or(Error::Timeout)?;
            let mut request = self
                .http
                .get(url.clone())
                .timeout(remaining.min(Duration::from_secs(30)))
                .header(ACCEPT, "application/octet-stream")
                .header("X-GitHub-Api-Version", API_VERSION);
            if initial {
                self.same_origin(&url)?;
                if let Some(token) = &self.token {
                    let mut header = HeaderValue::from_str(&format!("Bearer {}", token.0))
                        .map_err(|_| Error::InvalidToken)?;
                    header.set_sensitive(true);
                    request = request.header(AUTHORIZATION, header);
                }
            }
            let mut response = request.send().map_err(|e| {
                if e.is_timeout() {
                    Error::Timeout
                } else {
                    Error::Transport
                }
            })?;
            let status = response.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let location = response
                    .headers()
                    .get(LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or(Error::UnsafeLink)?;
                let target = url.join(location).map_err(|_| Error::UnsafeLink)?;
                if target.scheme() != "https"
                    || target.port_or_known_default() != Some(443)
                    || !target.username().is_empty()
                    || target.password().is_some()
                    || target.fragment().is_some()
                    || !matches!(
                        target.host_str(),
                        Some(
                            "github.com"
                                | "release-assets.githubusercontent.com"
                                | "objects.githubusercontent.com"
                                | "github-releases.githubusercontent.com"
                        )
                    )
                {
                    return Err(Error::UnsafeLink);
                }
                url = target;
                initial = false;
                continue;
            }
            match status {
                200 => {}
                401 => return Err(Error::Unauthorized),
                403 => return Err(Error::Forbidden),
                404 => return Err(Error::NotFound),
                _ => return Err(Error::Http(status)),
            }
            if response.content_length().is_some_and(|n| n != size) {
                return Err(Error::InvalidResponse);
            }
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(path).map_err(|_| Error::Transport)?;
            let copied = std::io::copy(&mut response.by_ref().take(size + 1), &mut file)
                .map_err(read_error)?;
            if copied != size {
                return Err(Error::InvalidResponse);
            }
            file.sync_all().map_err(|_| Error::Transport)?;
            return Ok(());
        }
        Err(Error::UnsafeLink)
    }
}
