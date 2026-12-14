# Local Git bundle backup

## Commands

```sh
git-vault git backup --repo <DIR> --vault <DIR>
git-vault verify --vault <DIR> [--snapshot <ID>]
git-vault git restore --vault <DIR> --snapshot <ID> --destination <DIR> [--dry-run]
```

The system `git` executable is required for these operations. Git Vault invokes it through argument arrays, never through a shell. It clears inherited Git-specific environment, disables system/global config and prompts, disables lazy fetching, uses an empty template directory, captures bounded output, and kills a command after 120 seconds. Backup and restore use only local paths and Git bundle commands; they do not call `fetch`, `pull`, `push`, remotes, hooks, credential helpers, or filters.

Git process configuration is isolated from user global/system config. Repository-local config is read only for repository structure and partial-clone detection. Repository hooks are not executed. No remote URLs or credentials are written to the manifest.

## Captured state

Backup creates a complete bundle of refs under `refs/`, records symbolic or detached HEAD, Git version, and SHA-1/SHA-256 object format in snapshot format 3, then verifies the staged bundle and manifest before no-replace publication. Backup supports ordinary repositories and bare repositories. All advertised refs must be representable and included; the engine compares bundle-advertised refs with the captured list.

Shallow and partial clones, linked worktrees, empty repositories, legacy grafts, and alternate object databases are rejected. A detached HEAD is rejected if its commit is not reachable from a captured ref. Git SHA-256 object format is supported when the installed Git supports it. No incremental bundles are created.

Restore produces a bare mirror. It verifies the bundle from an isolated empty repository, restores all refs and HEAD, compares object IDs, and runs `git fsck` before publishing to a new destination. The source repository and bundle are not modified.

## Data not included

- Uncommitted working-tree or index changes and untracked files.
- GitHub Issues, pull requests, releases/assets, Actions artifacts, or other provider metadata.
- Git LFS payload objects. Git LFS pointer blobs may be present, but their large-file contents are not downloaded or captured.
- Contents of submodule repositories. A superproject's gitlink commit is recorded as a tree entry, but the submodule object database is separate.
- Unreachable objects, reflogs, local hooks, remotes, credential helpers, filters, and complete local Git configuration.
- Working-tree permissions, timestamps, sparse-checkout state, and filesystem metadata.

Use a separate backup for these items. Git bundle hashes detect accidental changes; they do not authenticate the bundle against an actor who can rewrite both data and manifest.
