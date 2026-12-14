# AUDIT 001: Storage and CLI hardening

**Status:** addressed for the current local snapshot implementation

**Scope:** workspace source, storage format, filesystem operations, CLI, tests, and documentation
**Test host:** macOS ARM64 (`Darwin arm64`)

This audit followed the defects listed in the audit request and reviewed adjacent storage and CLI behavior. The fixes apply to the current local-directory snapshot feature. GitHub and Forgejo providers remain design scaffolds; this audit does not implement provider APIs or restore.

## Confirmed defects and fixes

| ID / severity | Location and cause | Reproduction condition and consequence | Fix and regression coverage | Residual limitation |
| --- | --- | --- | --- | --- |
| A001 / High | `crates/git-vault-storage/src/lib.rs`, `create_snapshot_with_hook` and `VerifyReport`: publication treated `Ok(report)` as proof of a clean snapshot without checking `damaged` and `extra`. | Corrupt or add a staged payload after copy but before the verification result is consumed; a snapshot could be published even when the report described damage or unexpected data. | `VerifyReport::is_clean()` is the single success predicate; publication requires it. `corrupt_staging_is_never_published`, `verification_reports_damage_extra_and_empty_is_not_success`. | SHA-256 detects changes relative to the manifest; it does not authenticate the manifest or snapshot against an actor who can rewrite both. |
| A002 / High | Vault validation, `verify`, `list_snapshots`, and `status` previously treated absent storage structures like an empty collection. | Point a command at a missing vault, a root missing `snapshots`, an unmarked directory, or an invalid snapshot entry; success could be reported without checking a snapshot. | Added explicit `init`, a versioned `.git-vault.json` marker, structural validation, explicit empty-vault and missing-snapshot errors, and rejection of malformed entries. Covered by `rejects_missing_or_incomplete_vaults`, `refuses_to_initialize_nonempty_unmarked_directory`, `malformed_snapshot_entries_are_not_silently_skipped`, and CLI missing/empty-vault tests. | The marker is a format discriminator, not a cryptographic integrity mechanism. Empty initialized vaults are valid, but `verify` returns a distinct non-success result because it verified no snapshots. |
| A003 / High | Snapshot verification and filesystem traversal: manifest and payload paths were not consistently protected from static symlinks in path components. | Place a symlink at `manifest.json` or an intermediate payload directory that points outside the snapshot; opening it could read an external file. | Validate the manifest before payload access; reject symlink/reparse entries at the snapshot root, manifest, data directory, and every payload component. Covered by `manifest_symlink_and_intermediate_symlink_are_rejected_before_hashing`, `vault_internal_directory_links_are_rejected`, and source/vault link tests. | Metadata checks followed by opens are not race-free against an active local attacker changing paths concurrently. Descriptor-relative, no-follow traversal is not implemented. |
| A004 / High | Version 1 snapshot layout put `manifest.json` beside captured user files and stored an absolute source path. | A source containing a file named `manifest.json` collided with metadata; manifests also disclosed local usernames and source directory layout. | Snapshot format 2 separates `manifest.json` from `data/`, omits absolute source paths, and rejects unsupported format versions rather than rewriting old snapshots. Covered by `creates_new_layout_and_user_manifest_filename_is_data`, `legacy_snapshot_version_is_explicitly_rejected`. | There is no automatic v1 migration. Users must retain or separately export old vaults before adopting format 2. |
| A005 / High | Publication previously relied on an existence check followed by a replacing rename and did not report post-rename sync failures unambiguously. | Two writers choose the same destination, or a sync fails after rename; an existing snapshot could be replaced or the CLI could imply the snapshot was not published. | Create-new operation lock, UUID IDs, platform no-replace rename, staging preservation, sync requests, and explicit `Published` / `PublishedWithUncertainDurability` outcomes. Covered by `concurrent_snapshot_creation_is_serialized`, pre-publication failure tests, and `post_rename_failure_is_reported_as_published_uncertain`. | A stale lock is not auto-removed; PID reuse can make a stale lock appear active. Recovery is manual. OS sync requests cannot guarantee physical-media persistence on every storage stack. |
| A006 / High | Manifest validation accepted weakly checked timestamps, hashes, and paths and did not bound all relevant input. | Malformed JSON, invalid SHA-256, path traversal, duplicate or colliding paths, or oversized manifests could be accepted or cause unsafe/unbounded work. | Validate schema/version/UUID, UTC RFC 3339 timestamps, source kind, exact SHA-256 syntax, paths and path conflicts before opening payloads. Bound manifests to 16 MiB, files and total traversal entries to 100,000, paths to 4,096 bytes and 64 components. Covered by `version_hash_timestamp_duplicate_and_unsafe_paths_are_rejected` and verification tests. | Case collision checks use NFC plus Unicode lowercase mapping, not the full Unicode case-fold algorithm; unusual filesystem-specific equivalences may remain. |
| A007 / Medium | `crates/git-vault-cli/src/main.rs`: a manual argument parser overwrote duplicates and did not provide strict per-command help/argument validation. | Repeat an option, omit its value, pass an option to the wrong command, or request nested help; parsing could be ambiguous or fail poorly. | Replaced the parser with strict `clap` derive commands and arguments. Parser errors return 2; corruption returns 3; empty/no snapshots returns 4; busy/stale/I/O and other operational errors return 5; successful verified snapshots return 0. Covered by five CLI integration tests. | Invalid input and parser errors share exit code 2; consumers should use stderr diagnostics for the specific reason. |
| A008 / Medium | Recursive traversal bounded each directory but had no single cap on total entries across a deep/wide tree. | A tree with many individually small directories could exceed the intended traversal budget and consume excessive time or memory. | Added a checked global entry counter to source copy and snapshot verification, plus caps on snapshots/staging directory listings. Existing depth, file-count, path-length, and manifest-size bounds remain in force. | The total-entry cap is enforced by code; the suite does not allocate a 100,000-entry fixture to exercise the exact boundary. |

## Additional confirmed behavior

- Snapshot payloads are regular files only. Symlinks, Windows reparse points, hard-linked payload files, non-UTF-8 names, and non-portable paths are rejected.
- Unix-created vault directories and files use `0700` and `0600`. Windows ACLs inherit from the parent and are not changed by the application.
- A source file's size and modification time are checked before and after copying. This detects common concurrent modifications but is not a point-in-time tree snapshot.
- Data files are streamed through SHA-256. Directory enumeration and manifest representation still use bounded in-memory collections.
- Create failures before publication preserve staging. No automatic cleanup or resume is performed. Failures after rename are reported as published with uncertain durability.
- The CLI does not implement restore. The GitHub and Forgejo crates do not yet perform network operations.

## Potential risks and design recommendations

| ID | Risk or recommendation | Current handling / follow-up |
| --- | --- | --- |
| P001 | Active local attacker races `symlink_metadata` with file open, or changes the source tree during traversal. | Documented in `docs/THREAT_MODEL.md` and `docs/BACKUP_FORMAT.md`; use descriptor-relative no-follow APIs or filesystem snapshots if this threat/consistency level becomes a requirement. |
| P002 | Windows access control depends on the parent directory ACL. | Documented; operator must secure the vault parent. Validate behavior in Windows CI and on representative filesystems before claiming durable Windows behavior. |
| P003 | Lock liveness is inferred from PID and vulnerable to PID reuse. | Stale locks are surfaced and left for manual recovery; consider OS advisory locks or a stronger process identity in a later design. |
| P004 | Format 2 intentionally rejects format 1, and metadata such as permissions, ownership, timestamps, empty directories, and Git objects is not preserved. | Explicitly documented; define a separately reviewed migration and restore contract before promising compatibility. |
| P005 | Local hashes are not authenticity proofs and backups are not encrypted by this implementation. | Documented in the threat model; encryption/key management and authenticated manifests need a separate design. |

## Verification performed

On macOS ARM64, all required workspace gates passed after the final code changes:

- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace --locked` — 27 tests passed (22 storage, 5 CLI)
- `cargo build --workspace --locked`

Manual smoke checks confirmed `--help` and `--version`, missing-vault failure (exit 2), empty initialized-vault verification failure (exit 4), snapshot creation (exit 0), and actual payload verification (exit 0 with one checked file). Automated CLI tests also verify stdout/stderr separation, malformed arguments, damaged snapshots, and empty/missing vault distinctions.

Linux and Windows were not run locally. Cross-platform CI is configured, but those platform results must be established by CI before claiming those hosts were tested. No GitHub, Forgejo, or other external infrastructure was modified. No repository was initialized, and no commit, push, tag, release, or package publication was performed.

## BUILD 002 addendum

The BUILD 002 implementation extended the original audit with restore and offline Git bundle flows. The original findings above remain scoped to the storage and CLI state at the time of Audit 001; the following regression checks and controls were added afterward:

- **VaultLock release/Drop race:** release now relinquishes ownership of the old lock path before unlinking it. A deterministic hook test recreates a replacement lock between those steps and confirms Drop does not remove the replacement.
- **`.backupignore`:** the UTF-8 file is bounded to 1 MiB, 256 rules, 4,096 bytes and 128 wildcards per pattern, with a 100,000,000 estimated character-operation budget. The supported `*`, `**`, and `?` matcher is Unicode-scalar aware. Negation, absolute paths, backslashes, character classes, and braces are rejected. The file remains included in the snapshot; restore never applies ignore rules.
- **Local restore:** verifies the whole snapshot and copy-time hashes, checks the staged tree, and publishes only to an absent destination with a no-replace rename. Tests cover dry-run, corrupt payload, changed data after initial verification, unsafe/overlapping/existing destinations, pre- and post-publication errors, and a destination race.
- **Git backup and restore:** schema 3 records bundle metadata, refs, object IDs, object format, and HEAD. System Git creates/verifies the bundle and reconstructs a bare mirror; refs and object IDs are compared and strict `git fsck` runs before publication. Tests cover ordinary and bare repositories, branches and tags, detached HEAD, SHA-256 repositories where supported, corrupt bundles, unsupported source types, and unchanged source state.

The BUILD 002 test host remains macOS ARM64. Linux and Windows have not been run locally. System Git operations have a 120-second command timeout and bounded captured output. The implementation does not claim race-free protection against an active local attacker or physical-media durability guarantees. See [ADR 0005](../adr/0005-local-restore.md), [ADR 0006](../adr/0006-git-bundle-snapshots.md), [local restore](../RESTORE.md), and [Git bundle backup](../GIT_BACKUP.md).
