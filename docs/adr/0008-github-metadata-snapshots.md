# ADR 0008: Store GitHub metadata in version 4 snapshots

- Status: Accepted
- Date: 2026-12-15

## Decision

Introduce the distinct `git-vault-github-metadata` format with schema version 4
and source kind `github-metadata`. Store the normalized document and the
original decoded JSON response bytes in generated paths under `data/github/`.
The manifest records the stable repository ID, name at capture, UTC times,
API version, per-page inventory and SHA-256 digests, and completeness. The file
table covers every payload. Validate the entire inventory before opening paths.

Export all required resources before acquiring the storage lock. Publish only
after staging, synchronization, complete verification and no-replace rename.
A post-rename sync failure returns the existing uncertain-durability state.
A failed capture is never published. Storage failures retain staging for
operator inspection under the existing recovery policy.

## Consequences

Versions 2 and 3 remain readable without migration. Generic local restore extracts
the declared metadata files into a new directory. It does not recreate GitHub
resources. The snapshot is unencrypted, unauthenticated and not a point-in-time
transaction. The original response may contain sensitive text. Windows namespace
durability remains uncertain where directory synchronization is unavailable.
