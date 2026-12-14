# ADR 0005: Restore local snapshots into new destinations

- **Status:** Accepted
- **Date:** 2026-12-14

## Context

Local snapshot verification alone does not provide a recovery workflow. Restore must not overwrite an existing directory, trust only an earlier verification pass, or apply creation-time ignore rules to the saved file set.

## Decision

Restore only into a destination that does not exist and whose parent already exists. Require the destination to be separate from the vault. Verify the complete snapshot, validate the manifest before opening payload paths, then reread and hash every file while copying only manifest-declared files into a private sibling staging directory. Verify the staged tree and publish with a no-replace rename. `--dry-run` performs read-only validation. Preserve staging on pre-publication errors and report post-publication sync uncertainty distinctly. Restore does not restore filesystem metadata or create parent directories.

The storage crate owns the common safe publication primitives. Git restore uses those primitives but performs Git-specific bundle verification and repository reconstruction in `git-vault-git`.

## Consequences

- Existing user data is never merged with or replaced by restore.
- A changed payload between initial verification and copying is detected by copy-time hashing.
- Interrupted operations may leave staging for manual inspection; automatic cleanup and resume are not provided.
- Static path checks do not defend against an active local attacker racing filesystem changes.
- Local and Git restore have different outputs: a file tree and a bare mirror respectively.
