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

Only regular files are captured. Empty directories, permissions, ownership, timestamps, ACLs, sparse extents, hard-link identity, and Git-specific objects are not preserved. Source names that are not UTF-8 or not portable under the rules above are rejected.

If the source root contains `.backupignore`, snapshot creation reads it as UTF-8, up to 1 MiB. Blank lines and lines beginning with `#` are ignored. Patterns support `*` and `?`; a trailing `/` limits a rule to directory names and excludes that directory tree. Patterns without `/` match names at any depth; patterns with `/` match relative paths from the source root. Negation rules are not supported. The `.backupignore` file itself is included in the snapshot.

## Verification

Verification validates the vault marker and directory structure, validates the complete manifest before opening any payload path, rejects links/reparse points in every path component, and checks each file's size and SHA-256. It also walks the data directory to find unlisted payloads. A missing file is reported as damage; malformed manifests and unsafe entries are errors. Unreadable files return an error and never yield a successful report. `VerifyReport::is_clean()` is true only after a complete walk with no damaged or extra files. An empty vault is not a successful verification.

SHA-256 detects accidental changes but does not authenticate data. A local writer who can alter both a payload and its manifest can recompute hashes. No signature or encryption is provided.

## Publication and recovery

Creation uses an exclusive create-new operation lock, writes under `.staging/<operation-id>`, synchronizes payload files and directories, writes the manifest last, and verifies the staged snapshot. Publication uses a platform no-replace rename so an existing snapshot ID cannot be overwritten. It then synchronizes both rename parent directories where supported.

Errors before rename mean **not published**; staging is preserved. After a successful rename, a failed/unsupported parent sync means **published with uncertain durability**, not “not published.” On common filesystems, the rename is atomically visible on the same volume; OS sync requests cannot promise physical-media persistence on every storage stack.

The lock stores an operation UUID and process ID. A live process is reported active; a dead process leaves a stale lock and staging data for manual inspection. PID reuse can make a stale lock look active. Nothing removes or resumes staging automatically. The local lock serializes Git Vault writers but does not protect against unrelated processes or an active attacker changing vault paths.

## Source consistency

The implementation copies each file and compares its size and modification time before and after the read. This can detect common concurrent file changes, but does not make the entire source tree a point-in-time snapshot. Files added or removed during traversal, same-size changes with restored timestamps, or concurrent directory edits may produce a best-effort capture. Use a filesystem snapshot or quiesce the source when point-in-time consistency is required.
