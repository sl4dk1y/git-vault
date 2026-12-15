# ADR 0001: Local snapshot publication and durability

- Status: accepted for MVP, subject to the limits below
- Date: 2026-12-14

## Decision

Create snapshots under a unique `.staging/<operation-id>` directory on the vault filesystem. Copy regular files while calculating SHA-256 and byte lengths, synchronize copied files and staging directories, write the manifest last, perform a complete verification, and publish with an atomic no-replace rename. Synchronize both rename parent directories where supported. Never replace an existing snapshot. Preserve failed staging operations and report them through `status`; never delete staging automatically.

A create operation takes an exclusive create-new lock file containing the process ID and operation ID. A live PID marks an active operation; a dead PID leaves a stale lock and requires manual recovery. Snapshot publication returns `Published` or `PublishedWithUncertainDurability` so a post-rename sync failure cannot be mistaken for an unpublished result.

## Guarantees and limits

- The implementation uses the platform's no-replace rename primitive on Linux (`renameat2`), macOS (`renameatx_np`), and Windows (`MoveFileW`). A failed no-replace rename does not overwrite a published snapshot.
- Files and directories are synchronized before publication where supported; `.staging` and `snapshots` parents are synchronized after rename. Windows directory flush support varies by filesystem, so publication there reports uncertain namespace durability while preserving the published state.
- `sync_all` requests synchronization through the OS but cannot guarantee physical-media persistence across every filesystem, device cache, or controller.
- The lock prevents concurrent Git Vault operations that honor the lock. PID reuse can make a stale lock appear active; lock recovery is deliberately manual.
- Static symbolic links and Windows reparse points in vault internals are rejected. The implementation is not race-safe against an active local attacker changing paths concurrently.
- Source files are copied one at a time and checked for size/mtime changes. The format does not provide a point-in-time filesystem snapshot; changes to the source tree during traversal can yield a best-effort capture.

## Consequences

Only directories beneath `snapshots/` with a supported manifest and fully verified payloads count as clean snapshots. Failed staging data remains available for inspection. The backup root is private on Unix (directories `0700`, files `0600`); on Windows, ACLs inherit from the parent directory and must be protected by the operator. SHA-256 detects content changes but does not authenticate data.
