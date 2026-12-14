# Git Vault

Git Vault is a proposed local-first, privacy-first tool for backing up GitHub repositories and recovering code and selected metadata to self-hosted Forgejo. GitHub is a read-only source; no cloud account or telemetry service is required by the design.

The local snapshot MVP is implemented. It requires explicit vault initialization, snapshots regular files from a local directory, records a versioned manifest with SHA-256 hashes, and verifies published snapshots offline. GitHub/Forgejo integration, Git repository bundle capture, restore, and synchronization are not implemented.

## Project status

- Research and design: initial findings are recorded in [`docs/RESEARCH.md`](docs/RESEARCH.md) and the related design documents.
- Implementation: local directory snapshot creation, listing, status, and verification are available through the CLI.
- Project name: provisional. An existing GitHub repository uses the exact name `git-vault`; see the name check in the research report. The owner must resolve naming before publication.
- License: Apache-2.0 is a proposal only and requires confirmation by the project owner. No license grant is made by this repository yet.

## Build

Requirements: stable Rust with Edition 2024 support, Cargo, rustfmt, and Clippy. The toolchain file selects `stable`; the minimum Rust version is 1.85. Local snapshot operations do not require system Git.

```sh
cargo build --workspace
cargo run -p git-vault-cli -- --help
cargo run -p git-vault-cli -- --version
cargo run -p git-vault-cli -- init --vault ./backup
cargo run -p git-vault-cli -- snapshot create --source ./data --vault ./backup
cargo run -p git-vault-cli -- verify --vault ./backup
```

## Planned scope

The current format captures regular files only and rejects symbolic links, reparse points, hard-linked payloads, and non-portable paths. It does not preserve permissions, ownership, timestamps, empty directories, or Git semantics. Hashes detect accidental content changes but do not authenticate snapshots. Snapshot format 2 is not backward-migrated automatically. A copied directory is not a point-in-time filesystem snapshot. See [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md), [`docs/API_CAPABILITIES.md`](docs/API_CAPABILITIES.md), [`docs/BACKUP_FORMAT.md`](docs/BACKUP_FORMAT.md), and [`docs/audits/AUDIT_001.md`](docs/audits/AUDIT_001.md).

## Documentation

- [Requirements](docs/REQUIREMENTS.md)
- [Research and sources](docs/RESEARCH.md)
- [Architecture](docs/ARCHITECTURE.md)
- [API capabilities](docs/API_CAPABILITIES.md)
- [Backup format](docs/BACKUP_FORMAT.md)
- [Threat model](docs/THREAT_MODEL.md)
- [Roadmap](ROADMAP.md)
- [Contributing](CONTRIBUTING.md)
- [Security policy](SECURITY.md)
- [Changelog](CHANGELOG.md)
- [Architecture decisions](docs/adr/)

## Project boundaries

GitHub access is read-only. Git Vault must not modify GitHub. Forgejo writes are an explicit user-directed recovery/synchronization operation and must not silently change existing repositories or pull-mirror configuration. No remote repository, package, release, or published artifact is created by this project initialization.
