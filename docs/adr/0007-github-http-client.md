# ADR 0007: Use a thin read-only GitHub REST client

- Status: Accepted
- Date: 2026-12-15

## Decision

Use reqwest's blocking client with rustls and gzip decoding. The existing CLI
is synchronous and needs serial requests. The client owns a fixed production
origin, explicit version and headers, streaming size limits, redirect and
pagination validation, and bounded retries. The private test constructor
accepts a loopback mock origin. TLS validation remains enabled. No proxy
environment settings are used.

Use serde and serde_json for normalized records and response validation, and
time for UTC capture timestamps. Preserve the decoded JSON body bytes separately
from normalized records. A small token wrapper has redacted Debug output and
is never serialized. Credentials come from an environment variable only.
No persistent credential store or telemetry is introduced.

## Alternatives and consequences

Octocrab offers higher-level GitHub models and pagination but adds abstractions
around raw response capture and request policy. A thin client keeps these
boundaries explicit. Reqwest uses Tokio internally; the public interface remains
synchronous. The dependency graph is larger than the previous offline-only
workspace. Review Cargo.lock and dependency advisories when updating it.
GitHub App authentication, conditional requests and persistent ETags are deferred.
