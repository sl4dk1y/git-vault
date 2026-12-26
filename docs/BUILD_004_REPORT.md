# BUILD 004 implementation report

Baseline: `4ca35bfd636e1e66eb7f1487cda84ce80e4ff221`, merged PR #14.
[Baseline CI](https://github.com/sl4dk1y/git-vault/actions/runs/50668532080)
succeeded. Main was fast-forwarded and the work uses
`feature/github-remote-backup`.

## Implementation

The unified command captures a temporary Git mirror, a self-contained bundle,
the existing GitHub metadata export and all listed release assets. Storage
publishes one version 5 snapshot after verification. Versions 2, 3 and 4 remain
readable. Offline restore produces a bare mirror and the metadata and asset
files in a new destination. See [coverage and layout](REMOTE_BACKUP.md).

[ADR 0009](adr/0009-unified-github-snapshots.md) explains the format and
publication decision. [ADR 0010](adr/0010-github-transport-and-assets.md)
documents credential isolation and asset redirects.
[Research sources](BUILD_004_RESEARCH.md) record the official references.

## Boundaries

GitHub is read-only. Asset names are retained as data and numeric IDs select
storage paths. Downloads are bounded and any failed asset rejects publication.
Git LFS payloads and submodule repositories are excluded. Git and API capture
cannot establish a transactional point-in-time view. SHA-256 does not provide
authenticity. Git bundle size is bounded by available disk space and process
timeouts, without a separate byte cap. No authenticated live test was run.

## Validation

The macOS baseline passed formatting, Clippy, build, 67 Rust tests and 9 Python
harness tests. The feature branch passed formatting, Clippy, build, 69 Rust
tests and 9 Python tests locally. The unified integration fixture uses local
Git and nonempty release assets, including colliding filenames, incomplete
capture and corruption. HTTP tests use controlled loopback fixtures, including
pagination and bounded asset downloads. These are mock results, not live
GitHub validation. Cross-platform results are recorded in the pull request.

Cargo audit was unavailable. [Dependency review](DEPENDENCY_AUDIT.md) describes
the repeatable check and issue #6 tracks the outstanding advisory review.
Issue #7 records the LFS and submodule boundary.

## Status

Review and owner-approved merge remain necessary. AUDIT 004 and an explicitly
authorized LIVE TEST 003 follow this work. No Forgejo integration, incremental
backup or Docker automation is included.


## AUDIT 004 remediation

Process groups and Windows Job Objects limit ordinary Git helper lifetimes.
Release asset verification now compares advertised SHA-256 values with
staged hashes. See [AUDIT 004](audits/AUDIT_004.md) for limits and regression
coverage. No authenticated live test was performed. Issue #6 remains open
for an actual advisory review. A separate scheduled advisory check could
provide timely results, but needs a pinned tool and database access review.
CI has not been changed for advisory scanning.


On macOS ARM64, the remediation passed all required local gates with
73 Rust tests and 9 Python tests. The full platform matrix is recorded
in PR #18 CI. Cargo audit is unavailable locally. No advisory clearance
is claimed.
