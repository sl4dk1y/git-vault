# Local snapshot restore

## Commands

```sh
git-vault restore --vault <DIR> --snapshot <ID> --destination <DIR> --dry-run
git-vault restore --vault <DIR> --snapshot <ID> --destination <DIR>
```

The destination must not exist, and its parent directory must already exist. Restore does not merge with or overwrite user data. The destination must be outside and separate from the vault. Existing parent symlinks/reparse points are rejected, apart from the standard `/var` and `/tmp` aliases on macOS, which are canonicalized before publication.

## Restore sequence

1. Validate the initialized vault, published snapshot ID, manifest, and every declared payload; reject any damaged, missing, extra, linked, or unsupported item.
2. Resolve and validate the absent destination. Dry-run returns after read-only validation and creates no restore staging directory.
3. Create a private sibling staging directory and copy only paths declared in the manifest. Hash each file during the copy and compare its size and SHA-256 with the manifest.
4. Walk and verify the completed staging tree, synchronize files/directories where supported, then atomically publish with the platform no-replace rename.
5. If the rename succeeded but the final parent sync fails, report that the destination is published with uncertain durability. Do not retry into or remove that destination.

The source snapshot is never modified. The implementation rereads and validates the manifest after the initial verification and checks hashes during copy, so successful preliminary verification is not treated as proof that later reads are unchanged. Static path checks are not race-free against an active local attacker changing filesystem entries concurrently.

Restore staging is preserved on errors before publication for inspection. No automatic cleanup or resume is performed. Parent-directory creation is not supported. Filesystem metadata (permissions, owners, timestamps, ACLs, empty directories, sparse layout, and hard-link identity) is not restored.

## Git restore

Git bundle snapshots use:

```sh
git-vault git restore --vault <DIR> --snapshot <ID> --destination <DIR> --dry-run
git-vault git restore --vault <DIR> --snapshot <ID> --destination <DIR>
```

The result is a new bare mirror repository. Before publication, Git Vault checks bundle SHA-256, verifies that the bundle has no missing prerequisites, clones it into sibling staging, restores symbolic or detached HEAD, compares all refs/object IDs with the manifest, verifies the object format, and runs `git fsck --full --strict --no-reflogs`. The bundle snapshot is read-only. Git restore dry-run may create a short-lived private scratch directory for Git's bundle verifier; it removes that scratch directory before returning and leaves the vault and destination unchanged.

## Unified GitHub restore

Use `github restore` for v5. It restores a bare mirror, metadata and assets into an absent destination. Dry-run verifies without writing. See [layout](REMOTE_BACKUP.md).
