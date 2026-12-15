//! Environment-only credentials with redacted diagnostics.
use super::*;

pub(super) struct Token(pub(super) String);
impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

impl Client {
    pub fn from_environment() -> Result<Self> {
        let token = match env::var("GIT_VAULT_GITHUB_TOKEN") {
            Ok(value) if value.is_empty() => None,
            Ok(value) if value.bytes().all(|b| b.is_ascii_graphic()) => Some(Token(value)),
            Ok(_) | Err(env::VarError::NotUnicode(_)) => return Err(Error::InvalidToken),
            Err(env::VarError::NotPresent) => None,
        };
        Self::build(Url::parse(ORIGIN).map_err(|_| Error::InvalidInput)?, token)
    }
}
