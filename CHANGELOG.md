# Changelog

All notable changes are recorded here. This project has not made a release.

## Unreleased

- Bound Git helper lifetime with process groups or Windows Job Objects.
- Verify advertised release asset SHA-256 digests before publishing snapshots.

- Record authenticated and anonymous LIVE TEST 002 validation and its coverage limits.
- Fix local validation of restored GitHub paths and add safe stage diagnostics.

- Fixed Link parsing across multiple fields and added offline checks for GitHub inventory, raw JSON and normalized records.
- Added read-only GitHub discovery and bounded metadata export, with raw response preservation and version 4 snapshots.
- Bounded Git subprocess output collection when descendants retain pipes.

- Adopted Apache License 2.0 with a root license file and workspace-inherited crate metadata.
- Added repository workflow guidance, privacy-safe issue/PR templates, Dependabot configuration, and documentation of ZIP-based history reconstruction.
- Added local snapshot restore with verify-before-copy, copy-time SHA-256 checks, sibling staging, dry-run, and no-replace publication.
- Added `git-vault-git` for offline system-Git bundle backup and bare mirror restore, with format-3 Git metadata and ref/HEAD/fsck verification.
- Fixed a VaultLock release/Drop race and bounded `.backupignore` rule parsing and matching; wildcard matching treats `?` as one Unicode scalar.
- Added explicit vault initialization, snapshot format version 2, local directory capture, SHA-256 verification, no-clobber publication, and active/stale operation reporting.
- Hardened manifest validation, symlink/reparse traversal, path portability, file-count/size bounds, private Unix permissions, and source-path privacy.
- Replaced manual CLI parsing with clap and added CLI integration plus storage regression tests.
- Added `.gitignore`, audit findings, updated threat model, and ADRs for publication, schema versioning, and CLI parsing.
- Forgejo integration and synchronization remain unimplemented.
- Added initial Rust workspace and cross-platform CI workflow.
- Added research, requirements, architecture, backup format, API capability, threat model, and project governance documents.

## BUILD 004

- Add unified GitHub backup, bounded release downloads, version 5 verification and offline restore.
