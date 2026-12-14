# Security policy

Git Vault is not yet a released product. Security reports may be sent privately to the project maintainers once a public contact channel is established. Do not include credentials or private backup contents in public issues.

## Security design commitments

- Keep credentials out of command-line arguments, logs, repository URLs, manifests, and snapshots.
- Request only the provider permissions required for the selected operation.
- Default to read-only access on GitHub.
- Treat API payloads, repository names, URLs, archive paths, and remote Git content as untrusted input.
- Verify snapshot manifests and hashes before any future restore; current code has no restore operation.
- Create snapshots with owner-only Unix modes. On Windows, secure the inherited ACL on the vault's parent directory.
- Treat filesystem checks as protection against static links and malformed data, not against an active local attacker racing path changes.
- Never send backup data to an unconfigured service. Telemetry is out of scope.

See [`docs/THREAT_MODEL.md`](docs/THREAT_MODEL.md). These are design requirements, not implemented protections.
