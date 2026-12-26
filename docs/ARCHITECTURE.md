# Architecture

## Architecture overview

```text
CLI
 ├─ backup / verify / restore / sync orchestration (core)
 ├─ GitHub read-only API provider ── raw payload capture + normalized records
 ├─ system Git process ──────────── repository objects, refs, bundles
 ├─ local storage ───────────────── snapshots, manifest, checkpoints
 └─ Forgejo API + Git provider ──── explicit recovery/synchronization writes
```

GitHub read-only metadata is implemented; Forgejo APIs remain planned. `git-vault-storage` implements explicit vault initialization, local snapshot format v2, Git bundle snapshot format v3 metadata, verification, staging, lock reporting, and no-replace publication/restore primitives. `git-vault-git` uses the system Git executable to create and restore offline bundles; it does not contact remotes.

## Responsibilities

- `git-vault-cli`: argument parsing and human-readable command output. Later commands: `backup`, `verify`, `restore`, `sync`.
- `git-vault-core`: provider-neutral IDs, manifest types, orchestration, state transitions, conflict reporting, and errors.
- `git-vault-github`: read-only source discovery and API payload collection. It exposes no mutation methods.
- `git-vault-forgejo`: capability/version discovery and explicit, opt-in destination writes.
- `git-vault-storage`: local paths, staged snapshot writes, hashes, manifest validation, and snapshot reads. The MVP currently accepts regular files only.
- `git-vault-git`: system Git process isolation, repository eligibility checks, bundle creation/verification, mirror restore, and refs/HEAD comparison. It depends on storage for versioned Git metadata and safe publication; storage does not depend on the Git crate.

Keep crate boundaries only while they prevent accidental writes or clarify provider-specific responsibilities. Avoid a generic plugin framework, event bus, database, or direct async runtime integration without measured need.

## Backup, restore, verify, synchronization

- **Backup**: discover selected repositories; fetch Git refs; capture selected API pages as raw response payloads; normalize supported fields; write a temporary snapshot; verify its checksums; atomically publish with no-replace semantics; Future resumable synchronization would advance a checkpoint after publication.
- **Verify**: operate offline; require a valid initialized vault and at least one selected snapshot; validate manifest schema and paths before opening payloads, then check file lengths and SHA-256 hashes. An empty vault is explicitly reported as “no snapshots to verify,” not successful verification.
- **Local restore**: verify the complete snapshot, copy only manifest-declared files into a sibling staging directory, hash while copying, verify staged output, then publish to an absent destination with a no-replace rename. `--dry-run` performs read-only validation.
- **Git backup/restore**: create a self-contained bundle of all refs under `refs/`, record symbolic or detached HEAD and Git object format in schema v3, then restore as a bare mirror. Verify refs, object IDs, bundle integrity, and `git fsck` before publication. User configuration, provider metadata, and LFS/submodule payloads are outside this scope.
- **Sync**: compare source snapshot identity and destination mappings; use deterministic idempotency keys; distinguish source updates, destination edits, and deletions. Require explicit deletion behavior. A conflict is a reportable state, never silently last-write-wins.

## Git transport decision

Use the system `git` executable for clone/fetch/bundle/fsck operations in the first implementation. It avoids embedding a second Git protocol/config implementation and reduces Rust dependency footprint. Invoke with argument arrays (never a shell), control environment and credential helpers, redact diagnostics, and validate repository paths. This makes Git a requirement for future Git-backed commands; local file snapshots do not require Git. See [ADR 0002](adr/0002-system-git.md).

## API provider design

Keep GitHub and Forgejo HTTP clients separate at the boundary, with shared provider-neutral records in core. Save original API JSON payloads separately from normalized schema versions to retain unknown fields and support re-normalization. Do not serialize access tokens or response headers containing credentials. Target Forgejo's live OpenAPI document at runtime or support a tested major-version range; don't assume all Forgejo instances run the same release or settings.

## Dependency decisions

| Dependency | Decision | Rationale |
| --- | --- | --- |
| `clap` | Include | Strict subcommands/options, duplicate rejection, contextual help, and predictable parse errors. |
| `tokio` | Transitive | Reqwest uses Tokio internally; the public client is synchronous. |
| `reqwest` | Include | Blocking HTTPS with rustls and streaming gzip decoding. |
| `octocrab` | Defer | Evaluate against direct REST needs, endpoint coverage, rate-limit control, and raw-response preservation. |
| `serde`, `serde_json` | Include | Serialize and validate versioned vault and snapshot manifests. Raw GitHub bodies are stored separately from normalized records. |
| `thiserror` | Defer | Add when core/provider error enums exist. |
| `anyhow` | Defer | CLI-only context can be useful, but avoid before there are fallible operations. |
| `tracing` | Defer | Add when there are operational events; ensure secrets are redacted. |
| `sha2` | Include | Stream snapshot SHA-256 and re-check bundle digests around Git verification and restoration. |
| `uuid` | Include | Snapshot/vault IDs, Git temporary operation paths, and restore staging names. |
| `time` | Include | Parse and format RFC 3339 UTC timestamps. |
| `unicode-normalization` | Include | Detect NFC-equivalent manifest paths before filesystem access. |
| `libc` / `windows-sys` | Include, target-specific | Platform no-replace rename and process liveness checks, plus Windows hard-link metadata queries. |
| `tempfile` | Development only | Isolated storage and CLI integration tests; runtime Git scratch directories use private UUID paths and are removed after the operation. |
| `sqlx` | Reject for initial design | No relational database is needed for portable snapshot metadata/checkpoints; reconsider only with demonstrated query/state needs. |
| `wiremock` | Defer | Isolated tests use a small local HTTP server. |
| `keyring` | Defer | Prefer native credential helper/keyring integration after threat-model and platform behavior tests; no plaintext token store in the scaffold. |

The GitHub client uses reqwest and its transitive runtime. No database or provider SDK is included. System Git is required only for Git bundle commands and Git snapshot verification.


## GitHub metadata implementation

The CLI calls the synchronous read-only GitHub client, which separates HTTP
transport, credentials, response normalization, pagination and retry policy.
The client returns captured pages and a normalized document to storage. Storage
generates paths, hashes exact body bytes, validates the inventory and publishes
through the existing staging and no-replace protocol. Core owns shared records
and GitHub normalization so offline verification can reconstruct the document
from raw pages without an HTTP client. The URL parser handles issue URLs in
both export and verification.

Reqwest with rustls and gzip provides verified HTTPS and streaming decompression;
its blocking interface fits the CLI. Serde/serde_json parse records and preserve
the original body separately. Time formats UTC timestamps. See
[ADR 0007](adr/0007-github-http-client.md) and
[ADR 0008](adr/0008-github-metadata-snapshots.md).
No database or persistent credential store is used.

## Unified GitHub pipeline

The CLI coordinates the Git and GitHub providers, then passes their outputs to storage for one staged transaction. No database or new HTTP SDK is required. The Git crate adds the existing transitive base64 dependency for the GitHub HTTPS authorization header. See [ADR 0009](adr/0009-unified-github-snapshots.md) and [ADR 0010](adr/0010-github-transport-and-assets.md).

See [dependency advisory review](DEPENDENCY_AUDIT.md) for the repeatable check.


The Git process wrapper uses target-specific libc calls for Unix process
groups and nonblocking pipes. On Windows, windows-sys supplies Job Objects,
suspended process assignment and pipe inspection. These APIs are used
directly to keep shutdown bounded without a process framework.
