# ADR 0003: Explicit vault initialization and snapshot format version 2

- Status: accepted for the local snapshot MVP
- Date: 2026-12-14

## Context

Version 1 placed captured files beside `manifest.json`, which conflicted with a source file named `manifest.json`. A missing `snapshots/` directory was also indistinguishable from an empty vault. Absolute source paths in manifests disclosed local usernames and directory layout.

## Decision

Require `git-vault init --vault <DIR>` to create an explicit `.git-vault.json` vault marker, `.staging/`, and `snapshots/`. Snapshot schema version 2 stores payloads below `snapshots/<id>/data/` and keeps `manifest.json` beside `data/`. The source record stores a source kind only; it does not store a local absolute path.

Do not silently migrate or rewrite version 1 snapshots. Unmarked non-empty directories are rejected and left untouched. If a version 1 manifest is encountered in a marked vault, verification reports an unsupported legacy version. A future explicit migration tool may be designed separately.

## Consequences

- Missing, empty valid, uninitialized, incomplete, and corrupt vaults have distinct outcomes.
- A valid empty vault is listable/status-visible; `verify` returns a non-success result because no snapshot was checked.
- The format remains portable with UTF-8 paths, but rejects unsafe or non-portable names, duplicate NFC/case-insensitive keys, reparse points, and hard-linked payloads.
- Hashes provide integrity checking only, not authenticity.
