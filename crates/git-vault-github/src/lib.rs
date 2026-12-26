//! Read-only GitHub REST access and bounded metadata capture.

pub use git_vault_core::CapturedPage as RawPage;
use git_vault_core::{MetadataDocument, Record, Repository, Resource};
use reqwest::{
    Url,
    blocking::Client as HttpClient,
    header::{ACCEPT, AUTHORIZATION, HeaderValue, LINK, LOCATION, RETRY_AFTER},
    redirect::Policy,
};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    env, fmt,
    io::Read,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub const API_VERSION: &str = "2026-03-10";
const ORIGIN: &str = "https://api.github.com";
const MAX_RESPONSE: usize = 8 * 1024 * 1024;
const MAX_TOTAL: usize = 64 * 1024 * 1024;
const MAX_PAGES: usize = 1_000;
const MAX_RECORDS: usize = 100_000;
const MAX_RETRIES: usize = 2;

#[derive(Debug)]
pub enum Error {
    MissingToken,
    InvalidToken,
    InvalidInput,
    Transport,
    Timeout,
    Unauthorized,
    Forbidden,
    NotFound,
    RateLimited {
        retry_after: Option<u64>,
        limit: Option<u64>,
    },
    RetryExhausted,
    Http(u16),
    InvalidResponse,
    UnsafeLink,
    Limit,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingToken => write!(f, "authentication requires GIT_VAULT_GITHUB_TOKEN"),
            Self::InvalidToken => write!(f, "invalid GitHub token environment variable"),
            Self::InvalidInput => write!(f, "expected a valid GitHub owner/repository"),
            Self::Transport => write!(f, "GitHub connection or response transfer failed"),
            Self::Timeout => write!(f, "GitHub operation deadline or request timeout exceeded"),
            Self::Unauthorized => write!(f, "GitHub rejected the token (401)"),
            Self::Forbidden => write!(
                f,
                "GitHub denied access; check token permissions and organization policy (403)"
            ),
            Self::NotFound => write!(
                f,
                "repository or resource not found or not visible to this token (404)"
            ),
            Self::RateLimited { retry_after, limit } => write!(
                f,
                "GitHub rate limit reached (limit: {}, retry after seconds: {})",
                limit.map_or_else(|| "unknown".into(), |v| v.to_string()),
                retry_after.map_or_else(|| "unknown".into(), |v| v.to_string())
            ),
            Self::RetryExhausted => write!(f, "GitHub retry limit exhausted"),
            Self::Http(code) => write!(f, "GitHub returned HTTP {code}"),
            Self::InvalidResponse => write!(f, "invalid GitHub response"),
            Self::UnsafeLink => write!(f, "refused an unsafe GitHub link or redirect"),
            Self::Limit => write!(
                f,
                "GitHub response or export exceeds configured safety limits"
            ),
        }
    }
}
impl std::error::Error for Error {}

type Result<T> = std::result::Result<T, Error>;

mod auth;
mod pagination;
mod resources;
mod transport;

use auth::Token;
use resources::{parse, timestamp, validate_name};
use transport::{Budget, endpoint};

pub struct Client {
    http: HttpClient,
    origin: Url,
    token: Option<Token>,
    #[cfg(test)]
    no_wait: bool,
}
impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitHubClient")
            .field("authenticated", &self.token.is_some())
            .finish()
    }
}

pub struct Export {
    pub document: MetadataDocument,
    pub pages: Vec<RawPage>,
    pub started_at: String,
    pub completed_at: String,
}

/// UTC timestamp for a capture boundary.
pub fn capture_timestamp() -> Result<String> {
    timestamp()
}

#[cfg(test)]
mod tests;
