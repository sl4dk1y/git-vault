# Git Vault

> **Pre-alpha — not production-ready.** Git Vault does not encrypt vault contents. Anyone who can read the vault filesystem may read the backed-up data. Keep vaults on storage with appropriate access controls.

Git Vault is a local-first tool for backing up Git repositories and selected GitHub metadata for recovery to self-hosted Forgejo. GitHub is designed as a read-only source; no cloud account or telemetry service is required.

The local snapshot and restore engine and offline Git bundle flow are implemented. The tool requires explicit vault initialization, verifies content with SHA-256 manifests, restores only into new destinations, and uses the system Git executable for local repository bundles. GitHub metadata export and unified remote backup are read-only. Forgejo integration and synchronization remain planned.

## Project status

- Research and design: initial findings are recorded in [`docs/RESEARCH.md`](docs/RESEARCH.md) and the related design documents.
- Implementation: local directory snapshot creation, listing, status, verification, and no-clobber restore are available. Git repositories can be backed up and restored offline as bare mirrors. GitHub metadata export is available using read-only REST requests.
- Project name: Git Vault, confirmed by the owner.
- License: Apache License 2.0. See the [license text](LICENSE).

## Build

Requirements: stable Rust with Edition 2024 support, Cargo, rustfmt, Clippy, and system Git for `git backup`, `git restore`, and verification of Git bundle snapshots. The toolchain file selects `stable`; the minimum Rust version is 1.85. Local directory snapshots do not require Git.

```sh
cargo build --workspace
cargo run -p git-vault-cli -- --help
cargo run -p git-vault-cli -- --version
cargo run -p git-vault-cli -- init --vault ./backup
cargo run -p git-vault-cli -- snapshot create --source ./data --vault ./backup
cargo run -p git-vault-cli -- verify --vault ./backup
cargo run -p git-vault-cli -- restore --vault ./backup --snapshot <ID> --destination ./restored --dry-run
cargo run -p git-vault-cli -- restore --vault ./backup --snapshot <ID> --destination ./restored
cargo run -p git-vault-cli -- git backup --repo ./repository --vault ./backup
cargo run -p git-vault-cli -- git restore --vault ./backup --snapshot <ID> --destination ./restored-repository --dry-run
cargo run -p git-vault-cli -- git restore --vault ./backup --snapshot <ID> --destination ./restored-repository
```

## GitHub metadata

```sh
cargo run -p git-vault-cli -- github auth status
cargo run -p git-vault-cli -- github repos list
cargo run -p git-vault-cli -- github repo show --repo owner/repository
cargo run -p git-vault-cli -- github metadata backup --repo owner/repository --vault ./backup
```

Initialize the vault first. Public repositories can be read anonymously. Set
`GIT_VAULT_GITHUB_TOKEN` for authenticated access and repository listing.
See [authentication](docs/AUTHENTICATION.md) and [provider limits](docs/GITHUB_PROVIDER.md).
Metadata snapshots can be verified and extracted offline with `verify` and
`restore`. They may contain sensitive text and are not encrypted.

## Unified GitHub backup

```sh
git-vault github backup --repo owner/repository --vault ./backup
git-vault github restore --vault ./backup --snapshot ID --destination ./restored --dry-run
git-vault github restore --vault ./backup --snapshot ID --destination ./restored
```

See [coverage and restore layout](docs/REMOTE_BACKUP.md). Release assets are
bounded and required for complete publication. LFS payloads and submodule
repositories are excluded. Authenticated live validation remains owner-run.

## Planned scope

Local file snapshots capture regular files only and reject links, hard-linked payloads, and non-portable paths. Local restore requires an absent destination and does not restore filesystem metadata. Git bundle snapshots capture objects reachable from refs plus the recorded HEAD state; they omit uncommitted and untracked files, Git LFS payloads, submodule repositories, provider metadata, and local Git configuration. Snapshot format 2 remains readable; Git bundles use format 3. No automatic migration is performed. Hashes detect accidental changes but do not authenticate snapshots. A copied directory is not a point-in-time filesystem snapshot. See [`docs/RESTORE.md`](docs/RESTORE.md), [`docs/GIT_BACKUP.md`](docs/GIT_BACKUP.md), [`docs/BACKUP_FORMAT.md`](docs/BACKUP_FORMAT.md), and [`docs/audits/AUDIT_001.md`](docs/audits/AUDIT_001.md).

Vaults are not encrypted, signed, or authenticated. SHA-256 checks detect content changes relative to the manifest but do not protect data from a writer who can replace both. Do not store sensitive backups on shared or untrusted storage without separate encryption and access controls.

## Roadmap

BUILD 003 implements GitHub read-only discovery and metadata export. BUILD 004 adds unified remote backup and offline restore. Forgejo capability discovery, opt-in metadata restore, and resumable synchronization remain planned. Remaining BUILD 002 work includes validating filesystem durability and path behavior on Linux and Windows. See [`ROADMAP.md`](ROADMAP.md).

## Documentation

- [GitHub provider](docs/GITHUB_PROVIDER.md)
- [Authentication](docs/AUTHENTICATION.md)
- [Requirements](docs/REQUIREMENTS.md)
- [Research and sources](docs/RESEARCH.md)
- [Architecture](docs/ARCHITECTURE.md)
- [API capabilities](docs/API_CAPABILITIES.md)
- [Backup format](docs/BACKUP_FORMAT.md)
- [Local restore](docs/RESTORE.md)
- [Git bundle backup and restore](docs/GIT_BACKUP.md)
- [Threat model](docs/THREAT_MODEL.md)
- [Roadmap](ROADMAP.md)
- [Reconstructed development history](docs/HISTORY_RECONSTRUCTION.md)
- [Contributing](CONTRIBUTING.md)
- [Security policy](SECURITY.md)
- [Changelog](CHANGELOG.md)
- [Architecture decisions](docs/adr/)
- [Audit 001: storage and CLI hardening](docs/audits/AUDIT_001.md)

## Project boundaries

GitHub access is read-only. Git Vault must not modify GitHub. Forgejo writes are an explicit user-directed recovery/synchronization operation and must not silently change existing repositories or pull-mirror configuration. No remote repository, package, release, or published artifact is created by this project initialization.
