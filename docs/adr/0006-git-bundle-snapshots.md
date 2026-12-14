# ADR 0006: Use system Git bundles for local repository snapshots

- **Status:** Accepted
- **Date:** 2026-12-14

## Context

BUILD 002 needs a self-contained, offline representation of local Git history that can be verified and restored without network access. Embedding Git object, bundle, and transport implementations would add dependencies and duplicate Git behavior.

## Decision

Use the installed system `git` executable through argument arrays and without a shell. Clear inherited Git-specific environment, disable system/global configuration and prompts, use private scratch directories, and run only local repository inspection, bundle, clone, and verification operations. Backup captures all representable refs under `refs/` and symbolic or detached HEAD, then verifies the bundle before publishing. Restore creates a new bare mirror, checks refs, object IDs, object format, and strict `git fsck`, then publishes to an absent destination.

Use snapshot schema version 3 and a distinct Git snapshot format to store the bundle path, Git version, object format, refs, and HEAD. Continue reading and verifying local file snapshots in schema version 2. Reject shallow and partial repositories, linked worktrees, empty repositories, grafts, alternate object databases, and detached commits not reachable from captured refs.

## Consequences

- Git commands require system Git; local file snapshots do not.
- Bundle backup and restore do not contact remotes and do not capture uncommitted or untracked files, provider metadata, LFS payloads, submodule object databases, reflogs, unreachable objects, or local configuration.
- Git execution is bounded by an operation timeout and output limits; a timeout can leave preserved snapshot staging for inspection.
- A bundle hash detects accidental changes but does not authenticate data if an actor can rewrite both data and manifest.
- Git bundle restore creates a bare mirror, not a checked-out working tree.
