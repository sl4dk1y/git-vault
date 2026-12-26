# Local backup format

## Explicit vault initialization

Run `git-vault init --vault <DIR>` before any snapshot/list/verify/status command. The vault root contains:

```text
vault/
  .git-vault.json       # vault format marker, vault UUID, schema version, UTC creation time
  .git-vault.lock       # transient process/operation record while a writer is active
  snapshots/
    <snapshot-uuid>/
      manifest.json     # snapshot metadata; reserved by Git Vault
      data/             # captured source tree; may contain a user file named manifest.json
  .staging/
    <operation-uuid>/   # incomplete operation retained after errors or interruption
```

An absent vault is not a valid empty vault. An initialized vault with an empty `snapshots/` directory is valid and listable, but `verify` returns exit code 4 because there is no snapshot whose integrity it can attest. Missing required directories, an invalid marker, unsafe links, and unexpected entries under `snapshots/` or `.staging/` are errors. `init` refuses to claim a non-empty unmarked directory and leaves its contents untouched.

On Unix, the vault root and newly created internal directories use mode `0700`; new files use `0600`. On Windows, ACLs inherit from the parent and must be restricted by the operator. Git Vault does not rewrite ACLs on Windows.

## Snapshot schema version 2

Each completed snapshot is an immutable directory:

```text
snapshots/<snapshot-uuid>/
  manifest.json
  data/<captured regular files, preserving relative paths>
```

The manifest includes `format` (`git-vault-local-snapshot`), `schema_version` (`2`), `snapshot_id`, UTC RFC 3339 `created_at`, a source `kind` (`local-directory`), and sorted `files` entries. Each entry contains a normalized relative UTF-8 path, byte size, and 64 hexadecimal SHA-256 characters. The manifest is limited to 16 MiB and 100,000 file entries; paths are limited to 4,096 bytes and 64 components. File contents are streamed in bounded buffers.

The manifest contains no absolute source path. Path validation rejects traversal, absolute paths, backslashes, Windows reserved names, alternate data streams, trailing dots/spaces, controls, duplicate paths, parent/file conflicts, and paths that collide after NFC normalization and lowercase comparison. Symbolic links, Windows reparse points, and hard-linked payloads are rejected. The implementation is not protected against an active local attacker racing path checks and file opens.

Version 1 snapshots used a different layout and have no vault marker. Git Vault does not automatically initialize, rewrite, migrate, or treat those snapshots as version 2. A non-empty unmarked directory is rejected. When a version 1 snapshot is presented inside an otherwise valid vault, verification reports an unsupported legacy schema version. No migration utility is currently provided.

## Git bundle schema version 3

Git repositories use a distinct snapshot format (`git-vault-git-snapshot`, `schema_version` `3`) and source kind (`git-repository`):

```text
snapshots/<snapshot-uuid>/
  manifest.json
  data/git/repository.bundle
```

The `git` manifest object records the relative bundle path, Git version, object format (`sha1` or `sha256`), sorted refs with direct and peeled object IDs, and symbolic or detached HEAD. The file table also records the bundle length and SHA-256. No absolute repository path, remote URL, credential, or local Git configuration is stored. Snapshot v2 remains readable without migration; v3 is currently reserved for Git bundle snapshots.

Bundles contain objects reachable from refs under `refs/`, including branches, tags, remote-tracking refs, and custom refs that the installed Git advertises. HEAD is recorded separately. A detached HEAD is accepted only when its commit is reachable from a captured ref. Empty, shallow, partial-clone, linked-worktree, grafted, and alternate-object-store sources are rejected. Git LFS payloads, submodule repositories, unreachable objects, reflogs, uncommitted changes, untracked files, GitHub metadata, hooks, and local/global configuration are not captured.

Only regular files are captured. Empty directories, permissions, ownership, timestamps, ACLs, sparse extents, hard-link identity, and Git-specific objects are not preserved. Source names that are not UTF-8 or not portable under the rules above are rejected.

If the source root contains `.backupignore`, snapshot creation reads it as UTF-8, up to 1 MiB. It accepts at most 256 rules, each at most 4,096 bytes and 128 wildcards, with a total matching-work budget of 100 million estimated character operations. Blank lines and lines beginning with `#` are ignored. `?` matches one Unicode scalar; `*` matches any number of non-slash characters and `**` may cross slashes. A trailing `/` limits a rule to directories and excludes that directory tree. Patterns without `/` match a component at any depth; patterns with `/` are relative to the source root. Negation, absolute, character-class, brace, and backslash patterns are rejected. Windows path separators are normalized to `/` before matching. These rules are Git Vault's own bounded glob subset and are not compatible with gitignore. The `.backupignore` file itself is included in local snapshots. Restore never reads or applies `.backupignore`.

## GitHub metadata schema version 4

The format `git-vault-github-metadata` uses source kind `github-metadata`.
`data/github/records.json` contains the normalized repository and records.
`data/github/raw/<resource>-<page>.json` contains exact decoded response body
bytes, including unknown fields. Names are generated from a fixed resource enum
and sequential page numbers. The `github` manifest object records repository
ID and name, start and completion timestamps, API version, completeness, and a
page inventory with endpoint, capture time, count, path and SHA-256. The file
table also contains lengths and hashes. No HTTP headers are stored.

Complete describes successful retrieval of all pages declared by the selected
endpoints, subject to visibility and limits. It does not imply a consistent
point in time or coverage of all GitHub resources. The v4 inventory does not
retain Link headers and cannot independently prove the absence of a further page.
Verification checks raw JSON counts, repository and resource endpoints,
normalized records and per-release asset responses against the inventory and
file hashes. Empty releases need no asset response, while each release requires
at least one response even when its assets array is empty.

Only complete exports can be published. A failed network export creates no
staging directory. A storage failure can leave sensitive staging data for
manual inspection under the existing recovery policy. Generic local restore
extracts the metadata files into an absent directory. It does not restore
resources to GitHub or Forgejo. Versions 2 and 3 remain readable without
migration. See [GitHub provider](GITHUB_PROVIDER.md) for limits and omissions.

## Verification

Verification validates the vault marker and directory structure, validates the complete manifest before opening any payload path, rejects links/reparse points in every path component, and checks each file's size and SHA-256. It also walks the data directory to find unlisted payloads. A missing file is reported as damage; malformed manifests and unsafe entries are errors. Unreadable files return an error and never yield a successful report. `VerifyReport::is_clean()` is true only after a complete walk with no damaged or extra files. An empty vault is not a successful verification.

Git bundle snapshots receive the same complete manifest and payload verification; the CLI then runs system `git bundle verify` against an isolated empty repository and compares the advertised refs with the manifest. Git bundle verification requires the system Git executable.

SHA-256 detects accidental changes but does not authenticate data. A local writer who can alter both a payload and its manifest can recompute hashes. No signature or encryption is provided.

## Publication and recovery

Creation uses an exclusive create-new operation lock, writes under `.staging/<operation-id>`, synchronizes payload files and directories where supported, writes the manifest last, and verifies the staged snapshot. Publication uses a platform no-replace rename so an existing snapshot ID cannot be overwritten. It then synchronizes both rename parent directories where supported. On Windows, payload files are synced individually and namespace durability is reported as uncertain because directory flush support varies by filesystem.

Errors before rename mean **not published**; staging is preserved. After a successful rename, a failed/unsupported parent sync means **published with uncertain durability**, not “not published.” On common filesystems, the rename is atomically visible on the same volume; OS sync requests cannot promise physical-media persistence on every storage stack.

The lock stores an operation UUID and process ID. A live process is reported active; a dead process leaves a stale lock and staging data for manual inspection. PID reuse can make a stale lock look active. Nothing removes or resumes staging automatically. The local lock serializes Git Vault writers but does not protect against unrelated processes or an active attacker changing vault paths.

## Source consistency

The implementation copies each file and compares its size and modification time before and after the read. This can detect common concurrent file changes, but does not make the entire source tree a point-in-time snapshot. Files added or removed during traversal, same-size changes with restored timestamps, or concurrent directory edits may produce a best-effort capture. Use a filesystem snapshot or quiesce the source when point-in-time consistency is required.

## Unified GitHub schema version 5

The `git-vault-github-backup` format combines the v3 Git object, v4 GitHub inventory and a remote completeness and asset inventory. Generated asset paths use numeric IDs. File sizes and SHA-256 cover the bundle, metadata and assets. See [ADR 0009](adr/0009-unified-github-snapshots.md) and [restore layout](REMOTE_BACKUP.md).
