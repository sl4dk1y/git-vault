# Security policy

Git Vault is not yet a released product. Security reports may be sent privately to the project maintainers once a public contact channel is established. Do not include credentials or private backup contents in public issues.

## Security design commitments

- Keep credentials out of command-line arguments, logs, repository URLs, manifests, and snapshots.
- Request only the provider permissions required for the selected operation.
- Default to read-only access on GitHub.
- Treat API payloads, repository names, URLs, archive paths, and remote Git content as untrusted input.
- For implemented restore operations, verify the full manifest and payload before copying, check file hashes while copying, and publish only to an absent destination with no-replace semantics.
- Invoke system Git without a shell, isolate inherited Git configuration and environment, avoid network operations for bundle flows, and verify restored refs and object connectivity before publication.
- Bound local `.backupignore` parsing and matching; these creation-time rules never affect restore.
- Create snapshots with owner-only Unix modes. On Windows, secure the inherited ACL on the vault's parent directory.
- Treat filesystem checks as protection against static links and malformed data, not against an active local attacker racing path changes.
- Never send backup data to an unconfigured service. Telemetry is out of scope.

See [`docs/THREAT_MODEL.md`](docs/THREAT_MODEL.md) for implemented controls, limitations, and provider protections that remain design requirements.
