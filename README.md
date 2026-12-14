# Git Vault

Git Vault is a proposed local-first, privacy-first tool for backing up GitHub repositories and recovering code and selected metadata to self-hosted Forgejo. GitHub is a read-only source; no cloud account or telemetry service is required by the design.

The local snapshot and restore engine and offline Git bundle flow are implemented. The tool requires explicit vault initialization, verifies content with SHA-256 manifests, restores only into new destinations, and uses the system Git executable for local repository bundles. GitHub/Forgejo integration and synchronization are not implemented.

## Project status

- Research and design: initial findings are recorded in [`docs/RESEARCH.md`](docs/RESEARCH.md) and the related design documents.
- Implementation: local directory snapshot creation, listing, status, verification, and no-clobber restore are available. Git repositories can be backed up and restored offline as bare mirrors.
- Project name: provisional. An existing GitHub repository uses the exact name `git-vault`; see the name check in the research report. The owner must resolve naming before publication.
- License: Apache-2.0 is a proposal only and requires confirmation by the project owner. No license grant is made by this repository yet.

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

## Planned scope

Local file snapshots capture regular files only and reject links, hard-linked payloads, and non-portable paths. Local restore requires an absent destination and does not restore filesystem metadata. Git bundle snapshots capture objects reachable from refs plus the recorded HEAD state; they omit uncommitted and untracked files, Git LFS payloads, submodule repositories, provider metadata, and local Git configuration. Snapshot format 2 remains readable; Git bundles use format 3. No automatic migration is performed. Hashes detect accidental changes but do not authenticate snapshots. A copied directory is not a point-in-time filesystem snapshot. See [`docs/RESTORE.md`](docs/RESTORE.md), [`docs/GIT_BACKUP.md`](docs/GIT_BACKUP.md), [`docs/BACKUP_FORMAT.md`](docs/BACKUP_FORMAT.md), and [`docs/audits/AUDIT_001.md`](docs/audits/AUDIT_001.md).

## Documentation

- [Requirements](docs/REQUIREMENTS.md)
- [Research and sources](docs/RESEARCH.md)
- [Architecture](docs/ARCHITECTURE.md)
- [API capabilities](docs/API_CAPABILITIES.md)
- [Backup format](docs/BACKUP_FORMAT.md)
- [Local restore](docs/RESTORE.md)
- [Git bundle backup and restore](docs/GIT_BACKUP.md)
- [Threat model](docs/THREAT_MODEL.md)
- [Roadmap](ROADMAP.md)
- [Contributing](CONTRIBUTING.md)
- [Security policy](SECURITY.md)
- [Changelog](CHANGELOG.md)
- [Architecture decisions](docs/adr/)
- [Audit 001: storage and CLI hardening](docs/audits/AUDIT_001.md)

## Project boundaries

GitHub access is read-only. Git Vault must not modify GitHub. Forgejo writes are an explicit user-directed recovery/synchronization operation and must not silently change existing repositories or pull-mirror configuration. No remote repository, package, release, or published artifact is created by this project initialization.
