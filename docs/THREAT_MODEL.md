# Threat model

This document describes both implemented MVP controls and planned controls. It does not claim protection against an active local attacker.

## Assets

- GitHub/Forgejo credentials and account access.
- Private repository Git objects, metadata, comments, and attachments.
- Backup manifests, content, and integrity metadata.
- Destination repositories and existing Forgejo state.

## Trust boundaries and actors

- Git Vault process and local filesystem: user-controlled but may be compromised or shared.
- GitHub and Forgejo APIs: remote services; response bodies and headers are untrusted.
- Git transport and Git configuration: external executable plus repository-controlled content/configuration.
- Backup media: may be copied, lost, tampered with, or read by another local account.
- Operators: may select a wrong repository, destination, restore mode, or deletion policy.

## Main threats and planned controls

| Threat | Planned controls |
| --- | --- |
| Token leakage via process list, logs, remote URL, manifest, or crash report | Avoid token CLI arguments; use native credential helpers/keyring or protected environment handoff; redact headers and errors; never persist authorization data. |
| Accidental source mutation | GitHub provider exposes read-only operations only; least-privilege token scope; review/test HTTP methods and Git refspecs. |
| Malicious API payload or path traversal | Treat remote names/paths/JSON as untrusted; validate identifiers and canonical paths; enforce snapshot-root confinement and size limits. GitHub paths, links, redirects, decoded response sizes and query scope are validated. The client permits GET requests only to its fixed origin. |
| Malicious Git config/hooks/filter behavior | Implemented for local bundle operations: invoke Git with argument arrays, clear inherited Git environment, disable system/global config and prompts, use an empty template, avoid network commands, and use private scratch/staging directories. Repository-local config is inspected only for eligibility checks; hooks and filters are not run. |
| Snapshot corruption or tampering | SHA-256 integrity checks, immutable finalized snapshots, offline verify, optional future signatures. Hashes alone do not authenticate data. |
| Partial writes after crash | Implemented: staging directories, manifest-last protocol, file/directory sync requests, atomic same-filesystem no-replace rename, and preserved operation data. Post-rename sync failures are returned as published with uncertain durability. Staging resume/cleanup is not implemented. |
| Data loss from restore/sync conflicts or destructive mirror behavior | Dry-run, destination identity confirmation, new-repository default, explicit conflict/deletion policy, audit report, never silently force push. |
| Rate-limit response interpreted as complete backup | GitHub export uses bounded retries and aborts before publication if any required page fails. Durable checkpoints and resume remain unimplemented. |
| Sensitive data left in backups | Local snapshot source is user-selected; Unix vault files/directories are created `0600`/`0700`. Windows inherits ACLs. Encryption-at-rest remains an open design question. |
| Compromised destination or API mismatch | Verify instance/version/capabilities and OpenAPI, least-privilege destination token, test against disposable instance, report unsupported fields. |
| Malformed local snapshot manifest or accidental content change | Implemented: size/count limits; strict schema and UTC timestamp validation; path, digest, duplicate/collision, and version checks before payload reads; regular-file checks; lengths; and SHA-256 verification. |
| Symlink escape or special file encountered during snapshot | Implemented: reject static symbolic links and Windows reparse points in vault internals and payload paths. Not implemented: race-free descriptor-relative traversal against a process concurrently changing the source/vault tree. |
| Concurrent writers or interrupted publication | Implemented: exclusive create-new lock, UUID operation IDs, stale-process reporting, atomic no-replace rename, and explicit published/uncertain result. PID reuse may make a stale lock appear active; lock recovery remains manual. |
| Source tree changes while being copied | Per-file size/mtime changes are checked. The whole source is not point-in-time consistent; quiesce the source or use a filesystem snapshot when that guarantee matters. |
| Restore overwrites user data or accepts changing/corrupt snapshot content | Implemented: require an absent destination outside the vault, verify the full manifest and payload first, revalidate paths, hash each copied file, verify staging, and publish with no-replace semantics. Destination parent symlink/reparse ancestors are rejected, with macOS `/var` and `/tmp` aliases canonicalized. Path checks are not race-free against an active local attacker. |
| Git bundle omits reachable state or restores a different repository | Implemented: record all advertised refs and symbolic/detached HEAD, compare bundle-advertised refs and restored object IDs, check the object format, verify the bundle, and run strict `git fsck` before publication. Uncommitted/untracked files, LFS payloads, submodule object databases, reflogs, unreachable objects, and provider metadata are outside the bundle contract. |
| Pathological `.backupignore` input consumes unbounded resources or hides restore files | Implemented: cap file/rule/pattern/wildcard sizes and matching work; reject unsupported syntax. Rules apply only during local snapshot creation. Restore reads the manifest and never applies ignore rules. |

## Open security decisions

- Whether snapshot encryption is in scope, and how recovery keys are managed without a mandatory cloud.
- Credential handoff strategy consistent across macOS, Linux, and Windows.
- Safe handling policy for Git LFS, submodules, symlinks, and potentially large API attachments.
- Filesystem-specific restore durability and path behavior on Linux and Windows; macOS was the only local test host for this build.
- Signature format and key rotation, if authenticity is required beyond corruption detection.
- Privacy-preserving diagnostic and redaction policy.

The current local snapshot format does not preserve filesystem metadata or authenticate data. A local process with write access to both snapshot data and manifest can replace content and recompute hashes. Windows ACLs are inherited, not set by the application.

GitHub raw bodies can contain secrets embedded in issue text or comments. They are retained verbatim and cannot be guaranteed secret-free. Environment tokens can leak through the host environment. See [authentication](AUTHENTICATION.md).

## Remote capture boundary

Git uses an isolated configuration and HTTPS-only transport with redirects disabled. Authorization is process-local and never intentionally persisted. Asset redirects use a fixed host allowlist and omit authorization. Untrusted filenames never select output paths. Size limits and complete inventory checks reject partial captures. Hashes do not authenticate a maliciously rewritten snapshot. See ADR 0010 for process-environment exposure and limitations.


## Git process lifetime

Git runs in an isolated Unix process group or a Windows kill-on-close Job
Object. Timeout and normal completion trigger group/job cleanup. Unix
processes can escape their group, and abrupt parent termination bypasses
cleanup. Darwin may report EPERM for a zombie-only group; an unsignalable
descendant cannot be excluded. Windows assignment occurs while the initial
thread is suspended. A crash before assignment may leave a suspended process.
Pipe polling has a deadline and does not leave reader threads behind.
GitHub asset digests detect a mismatch against the captured API metadata when
available. Missing digests provide only local integrity evidence. Neither
hashes nor the API response authenticate a snapshot.
