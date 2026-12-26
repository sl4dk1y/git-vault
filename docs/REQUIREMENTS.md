# Requirements

## Product goals

- Provide local-first backups of GitHub-hosted Git repositories and selected API metadata.
- Support recovery to a user-controlled Forgejo instance.
- Offer explicit backup, restore, verify, and synchronization workflows through a CLI.
- Preserve source API payloads as well as normalized records where those records are collected.

## Constraints

- Stable Rust, Edition 2024; macOS ARM64, Linux, and Windows are initial target platforms.
- CLI-first, few dependencies, no telemetry, and no mandatory cloud.
- Treat GitHub as read-only. All GitHub integration must use read-only operations and permissions.
- Never make changes to an existing Forgejo/Gitea Mirror/Zerobyte instance or other project as part of research or development setup.
- No remote repository, commit, push, package publication, or release without owner authorization.
- Documentation is English; reports to the project owner are Russian.
- Apache-2.0 is confirmed by the project owner and applies to the workspace crates through Cargo workspace inheritance.

## Capability expectations

- Back up repository Git history, refs, and selected provider metadata independently.
- Verify stored objects and metadata checksums without network access.
- Resume interrupted backups safely and avoid partially published snapshots.
- Restore to a new Forgejo repository by default; writes to existing repositories must require explicit selection and conflict policy.
- Report unsupported or lossy fields instead of claiming exact restoration.

## Current implementation boundary

The current implementation initializes a local vault, captures regular files, verifies local and Git bundle snapshots, restores local snapshots into absent destinations, and backs up/restores local Git repositories as bare mirrors using system Git. `.backupignore` supports a bounded Git Vault glob subset for snapshot creation only. GitHub read-only metadata export and offline verification are implemented. Forgejo integration, synchronization, encryption, a daemon, web UI, and package distribution remain unimplemented.

## Acceptance for this stage

- Missing, empty-valid, uninitialized, incomplete, and corrupt vaults have distinct outcomes.
- Verification succeeds only after a full manifest and payload check; empty vault verification fails explicitly.
- Snapshot publication rejects damaged staging content, uses no-replace semantics, and distinguishes post-rename uncertain durability.
- Local restore verifies the full snapshot, rechecks hashes while copying, writes only manifest-declared files into sibling staging, and publishes only to an absent destination.
- Git bundle backup and restore run offline through system Git, capture refs and HEAD, verify bundle contents and object connectivity, and restore to a new bare mirror.
- `.backupignore` parsing and matching are bounded; restore ignores these rules and follows the manifest's file list.
- Static symlinks/reparse points, unsafe paths, unsupported versions, malformed digests/timestamps, and duplicate/conflicting paths are rejected.
- GitHub export retains raw pages and normalized records and refuses incomplete publication.
- CI runs formatting, Clippy, tests, and builds on macOS, Linux, and Windows without publishing artifacts.
- Live metadata-write compatibility with an existing Forgejo pull mirror remains a Build 002 verification item for a disposable instance.

BUILD 004 adds a unified GitHub snapshot with a self-contained bundle, complete selected metadata and release assets. All components must pass verification before publication. LFS objects and submodule repositories remain excluded.
