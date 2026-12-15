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

## Build 003 — provider boundary (GitHub implementation ready for review)

1. Implement GitHub read-only discovery and metadata export with pagination, rate-limit handling, and raw payload retention.
2. Implement Forgejo capability discovery and opt-in metadata restore; test against a disposable, version-pinned instance.
3. Add conflict reports, resumable synchronization, provider integration tests, and operational documentation.

Each phase should preserve the invariant that GitHub is never mutated and that restore writes are explicit and auditable.
