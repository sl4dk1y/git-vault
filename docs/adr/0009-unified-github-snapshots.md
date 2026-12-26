# ADR 0009 — Unified GitHub snapshots

## Decision

Use version 5, `git-vault-github-backup`, with Git and GitHub metadata objects
plus a remote capture inventory. Keep v2, v3 and v4 readers unchanged in
meaning. Store a bundle at `git/repository.bundle`, the existing v4 metadata
layout under `github/`, and binary assets at `assets/<id>.bin`.

The manifest records the stable repository ID in the GitHub metadata, capture
boundaries, default branch, Git refs and HEAD, metadata pages, asset IDs,
release IDs, original names, sizes, content types, hashes and completeness.
File entries cover all payloads. Validate inventory correspondence and raw
metadata before publication and during offline verification. Verify the
bundle by importing it into an isolated repository and checking connectivity,
refs and peeled IDs.

Publish through the existing vault lock, staging and no-replace rename.
Preserve existing snapshots and failed staging for inspection. Report uncertain
post-publication durability distinctly. Restore into an absent destination
using sibling staging and hash checks. There is no cross-service transaction
and no automatic resume.
