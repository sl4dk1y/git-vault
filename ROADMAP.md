# Roadmap

This roadmap is directional and subject to owner review.

## Research and initialization (complete)

- Document APIs, competing tools, naming conflict, requirements, architecture, and security boundaries.
- Create a minimal stable Rust 2024 workspace and CI for macOS, Linux, and Windows.
- Resolve the project name and license before public publication.

## Build 001 — local snapshots (implemented; hardening in Audit 001)

- Explicit vault initialization, versioned manifests, local directory capture, staging, checksums, no-replace publication, and offline verification.
- Remaining: explicit operator recovery workflow for stale lock files and interrupted staging; broader durability validation on Linux and Windows.

## Build 002 — local restore and Git bundles (implemented)

- Restore clean local snapshots into absent destinations using staging and no-replace publication.
- Back up local repositories to self-contained Git bundles and restore them as bare mirrors.
- Verify stored refs, commit IDs, Git object format, bundle integrity, and restored object connectivity.
- Remaining hardening: validate durability and filesystem edge cases on Linux and Windows; local CI results are not a substitute for running those platforms.

## BUILD 003 — GitHub Read-Only Provider (implemented)

Read-only discovery and bounded metadata export with pagination, rate-limit
handling and raw payload retention.

## LIVE TEST 001 — Anonymous GitHub API Validation

See [validation results](docs/testing/LIVE_TEST_001.md) for coverage and limits.

## LIVE TEST 002 — Authenticated Validation

Completed for the target repository with a restricted read-only credential.
See [validation results and limits](docs/testing/LIVE_TEST_002.md).

## BUILD 004 — Remote GitHub Backup Pipeline

Unified GitHub capture and offline restore implemented on the feature branch. Completion requires review, successful CI and owner-approved merge. See [coverage](docs/REMOTE_BACKUP.md).

## BUILD 005 — Forgejo Integration

Planned capability discovery and opt-in metadata restore against a disposable instance.

## BUILD 006 — Incremental Backup

Planned.

## BUILD 007 — Docker and Automation

Planned.

GitHub remains read-only throughout these phases.
