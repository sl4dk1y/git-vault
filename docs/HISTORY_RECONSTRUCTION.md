# Reconstructed development history

The repository's early Git history was reconstructed from preserved ZIP snapshots on 2026-12-14. The ZIP timestamps identify the snapshot capture sequence; commits use their actual creation dates and are not backdated.

## Available snapshots

- `gitvault_BACKUP_20261214-220923.zip` is the earliest available snapshot found in the project archive locations searched for this reconstruction. It contains the local snapshot/verification implementation and Audit 001 state.
- `gitvault_BACKUP_20261214-225617.zip` contains BUILD 002: local restore and offline Git bundle backup/restore.
- `gitvault_BACKUP_20261214-213206.zip` and a separate INIT archive were not found in the searched locations.

Both archives were inspected in isolated temporary directories before use. Their ZIP entries contained no path traversal or symbolic-link entries. The baseline commit therefore represents the earliest preserved complete project state, not a separately recreated INIT or BUILD 001 commit. The next commit represents the BUILD 002 snapshot. No earlier dates or changes are invented.

Local Codebase Memory indexes, build output, and `.backupignore` are excluded from Git history. The owner-specific `.backupignore` remains a local file and is ignored by `.gitignore`.
