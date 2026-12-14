# Architecture

## Proposed flow

```text
CLI
 ├─ backup / verify / restore / sync orchestration (core)
 ├─ GitHub read-only API provider ── raw payload capture + normalized records
 ├─ system Git process ──────────── repository objects, refs, bundles
 ├─ local storage ───────────────── snapshots, manifest, checkpoints
 └─ Forgejo API + Git provider ──── explicit recovery/synchronization writes
```

The provider operations remain planned. `git-vault-storage` implements explicit vault initialization, provider-neutral local directory snapshots, manifest checksums, staging, publication, lock reporting, and verification. It deliberately does not yet capture Git bundles or provider metadata.

## Responsibilities

- `git-vault-cli`: argument parsing and human-readable command output. Later commands: `backup`, `verify`, `restore`, `sync`.
- `git-vault-core`: provider-neutral IDs, manifest types, orchestration, state transitions, conflict reporting, and errors.
- `git-vault-github`: read-only source discovery and API payload collection. It must not expose mutation methods.
- `git-vault-forgejo`: capability/version discovery and explicit, opt-in destination writes.
- `git-vault-storage`: local paths, staged snapshot writes, hashes, manifest validation, and snapshot reads. The MVP currently accepts regular files only.

Keep crate boundaries only while they prevent accidental writes or clarify provider-specific responsibilities. Do not add a generic plugin framework, event bus, database, or async runtime before measured need.

## Backup, restore, verify, synchronization

- **Backup**: discover selected repositories; fetch Git refs; capture selected API pages as raw response payloads; normalize supported fields; write a temporary snapshot; verify its checksums; atomically publish with no-replace semantics; then advance the checkpoint.
- **Verify**: operate offline; require a valid initialized vault and at least one selected snapshot; validate manifest schema and paths before opening payloads, then check file lengths and SHA-256 hashes. An empty vault is explicitly reported as “no snapshots to verify,” not successful verification.
- **Restore**: default to creating a new destination repository or restoring to a new local directory. Existing destination updates require an explicit policy and dry-run preview. Keep Git data and metadata phases separate and report partial results.
- **Sync**: compare source snapshot identity and destination mappings; use deterministic idempotency keys; distinguish source updates, destination edits, and deletions. Require explicit deletion behavior. A conflict is a reportable state, never silently last-write-wins.

## Git transport decision

Use the system `git` executable for clone/fetch/bundle/fsck operations in the first implementation. It avoids embedding a second Git protocol/config implementation and reduces Rust dependency footprint. Invoke with argument arrays (never a shell), control environment and credential helpers, redact diagnostics, and validate repository paths. This makes Git a requirement for future Git-backed commands; local file snapshots do not require Git. See [ADR 0002](adr/0002-system-git.md).

## API provider design

Keep GitHub and Forgejo HTTP clients separate at the boundary, with shared provider-neutral records in core. Save original API JSON payloads separately from normalized schema versions to retain unknown fields and support re-normalization. Do not serialize access tokens or response headers containing credentials. Target Forgejo's live OpenAPI document at runtime or support a tested major-version range; don't assume all Forgejo instances run the same release or settings.

## Dependencies under consideration

| Dependency | Decision | Rationale |
| --- | --- | --- |
| `clap` | Include | Strict subcommands/options, duplicate rejection, contextual help, and predictable parse errors. |
| `tokio` | Defer | No async I/O exists yet; choose when API concurrency is designed. |
| `reqwest` | Defer | Add when HTTP transport is implemented; decide TLS/backend features deliberately. |
| `octocrab` | Defer | Evaluate against direct REST needs, endpoint coverage, rate-limit control, and raw-response preservation. |
| `serde`, `serde_json` | Include | Serialize and validate versioned vault and snapshot manifests. Provider raw payload capture remains future work. |
| `thiserror` | Defer | Add when core/provider error enums exist. |
| `anyhow` | Defer | CLI-only context can be useful, but avoid before there are fallible operations. |
| `tracing` | Defer | Add when there are operational events; ensure secrets are redacted. |
| `sha2` | Include | Stream SHA-256 calculation and offline snapshot verification. |
| `time` | Include | Parse and format RFC 3339 UTC timestamps; replaces handwritten calendar math. |
| `uuid` | Include | Generate collision-resistant operation, snapshot, and vault IDs. |
| `unicode-normalization` | Include | Detect NFC-equivalent manifest paths before filesystem access. |
| `libc` / `windows-sys` | Include, target-specific | Platform no-replace rename and process liveness checks for the operation lock. |
| `tempfile` | Development only | Isolated storage and CLI integration tests; not a runtime dependency. |
| `sqlx` | Reject for initial design | No relational database is needed for portable snapshot metadata/checkpoints; reconsider only with demonstrated query/state needs. |
| `wiremock` | Defer | Add with isolated HTTP provider tests. |
| `keyring` | Defer | Prefer native credential helper/keyring integration after threat-model and platform behavior tests; no plaintext token store in the scaffold. |

The runtime dependency set is limited to the implemented CLI and local snapshot format. No async runtime, HTTP client, database, or provider SDK is included.
