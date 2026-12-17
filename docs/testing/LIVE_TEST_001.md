# LIVE TEST 001 — Anonymous GitHub API validation

Date 2026-12-17. Baseline `24f136a9f26c546b856461eb80b6588b93fa3f6d`.
Target `sl4dk1y/git-vault`, repository ID 1496845874, default branch `main`.

## Results

The CLI reported anonymous access (exit 0). Repository listing required a token
(exit 6). The first repository lookup timed out (exit 5); a subsequent lookup
succeeded (exit 0). Version and help succeeded. The environment excluded
Git Vault and GitHub token variables for live access. No authenticated
discovery was performed.

Snapshot `5dfc93d1-d02f-4fe4-8633-c90c1b68ec8e` was published successfully.
Format 4, source `github-metadata`, API version `2026-03-10`, complete.
Capture ran from 19:34:53.448724Z to 19:34:56.598790Z (3.15 seconds).
The payload contained 291,037 bytes across eight files, including seven raw
pages and one normalized document. All file SHA-256 digests matched.

Independent anonymous REST GET responses were compared by stable ID and
selected fields including numbers, names, state, title, body and timestamps
where present. No differences were observed in the compared fields.

| Resource | Raw | Control | Normalized |
| --- | ---: | ---: | ---: |
| Repository | 1 | 1 | 1 |
| Labels | 22 | 22 | 22 |
| Milestones | 2 | 2 | 2 |
| Issues endpoint | 12 | 12 | 7 issues |
| Issue comments | 0 | 0 | 0 |
| Pull requests | 5 | 5 | 5 |
| Releases | 0 | 0 | 0 |
| Release assets | No release | No release | Not exercised |

The Issues endpoint included five pull requests. Empty comments and releases
were confirmed by the API. Nonempty comments, releases and assets were not
validated. All responses fit one page. No live multi-page or authenticated
discovery test was performed. Changes between requests can affect comparisons.

## Offline verification and restore

Verification returned exit 0 with eight checked files, zero damaged files and
zero extras. Verification uses local snapshot data. Dry-run left the destination
absent. Restore succeeded, and a recursive comparison found all eight files
identical to the payload. A repeated restore returned exit 2 without overwrite.

Separate vault copies with malformed JSON, modified payload, missing file,
extra file and modified normalized records each returned exit 3. The original
snapshot remained unchanged. Modified records were detected by file integrity
checks; this experiment did not isolate semantic validation after recomputing
manifest hashes.

## Negative requests and limits

An invalid repository argument returned exit 2. A backup of a nonexistent
repository returned HTTP 404 and exit 6 without publishing another snapshot.
No rate-limit exhaustion was observed. Control requests ended with 36
remaining in the reported anonymous quota.

The export succeeded without credentials. Raw payloads and local vaults are
excluded from this report. A comprehensive secret audit was not performed.

## Follow-up

All local formatting, Clippy, workspace tests and build gates passed on macOS
(67 tests). These automated tests include mock coverage and do not establish
live pagination. Baseline CI run 49557915703 succeeded. `cargo-audit` was
unavailable; Issue #6 records the blocker. No advisory safety conclusion is
available.

LIVE TEST 002 is required for authenticated repository discovery. Use a
fine-grained PAT restricted to the target repository with Metadata, Issues,
Pull requests and Contents read permissions, with a short expiration. Supply it
through `GIT_VAULT_GITHUB_TOKEN` in the process environment using a secure
interactive mechanism. Do not write it to files or command history.

Proceed to BUILD 004 after authenticated validation and review of remaining
coverage limits. Issues #1 and #2 remain open.
