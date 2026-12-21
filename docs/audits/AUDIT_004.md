# AUDIT 004 — Unified backup security and reliability

Baseline `4ca35bfd636e1e66eb7f1487cda84ce80e4ff221`, feature
`ce9cfe2a0c5404c64e1b01b0d13c6fe58560e5cd`. Reviewed the BUILD 004
diff, orchestration, transport, storage and restore paths. Local tests use
synthetic repositories and HTTP fixtures. No authenticated live test was run.

## Findings

| ID | Severity | Component | Status |
| --- | --- | --- | --- |
| A004-01 | LOW | Timestamp ordering | FIXED |
| A004-02 | MEDIUM | Git subprocess descendants | ACCEPTED LIMITATION |
| A004-03 | INFORMATIONAL | Bundle disk usage | ACCEPTED LIMITATION |
| A004-04 | INFORMATIONAL | Asset retries and integrity | ACCEPTED LIMITATION |
| A004-05 | INFORMATIONAL | Filesystem races and cross-service consistency | ACCEPTED LIMITATION |
| A004-06 | INFORMATIONAL | Dependency advisories | BLOCKED |

### A004-01 — Timestamp ordering

In `crates/git-vault-storage/src/remote.rs::validate`, individually valid
timestamps could describe a reversed interval. This permits contradictory
capture provenance. Require the outer and metadata intervals to be ordered
as well as nested. The remote pipeline regression modifies a disposable
manifest and checks rejection. Existing formats remain unchanged.

### A004-02 — Process lifetime

`crates/git-vault-git/src/lib.rs::collect_process_output_with_timeout`
terminates the primary process on timeout. Descendants can retain pipes and
reader threads can outlive the deadline. The inherited-pipe test establishes
bounded collection, not process-tree termination. A descendant could retain
resources or continue network activity. Full process-group and Windows Job
Object management needs separate platform implementation and tests. Treat
this as an operational limitation for owner review before live testing.

### A004-03 — Disk usage

Git bundles have no application size cap. The temporary mirror, bundle,
staging copy and verification imports can coexist. Large repositories can
exhaust disk space. Temporary capture cleanup is best effort and failed vault
staging is preserved. No arbitrary bundle cap was introduced.

### A004-04 — Assets

`Client::download_asset` streams a bounded response, checks declared length,
uses generated paths and drops authorization after a validated redirect.
Storage checks actual sizes and SHA-256 against its file inventory and
cross-checks release IDs and names against normalized metadata. Limits are
128 MiB per asset, 512 MiB total, 256 assets, 120 seconds per asset and
30 minutes for the asset phase. No automatic retries are performed.
Local SHA-256 detects subsequent changes and does not authenticate the
download. GitHub may provide a digest in raw metadata; it is not currently
compared with the downloaded bytes. Assess that additional integrity check
before relying on server-provided digests.

### A004-05 — Consistency and filesystem boundary

Git and REST observe independent times. The CLI compares repository ID,
canonical name and default branch and checks symbolic HEAD. It cannot prove
that a name was never reassigned between requests. Publication uses private
staging, a vault lock and no-replace rename. Restore verifies and copies
into an absent destination via sibling staging. Nested uncertainty propagates
to the outer result. Windows directory sync remains uncertain. Static links
are rejected, but active filesystem races remain possible.

### A004-06 — Advisory review

Cargo audit was unavailable locally. Issue #6 remains open. The documented
maintainer procedure is in `docs/DEPENDENCY_AUDIT.md`. No advisory or license
clearance is claimed. BUILD 004 adds base64 as a direct dependency, already
present in the lockfile, for Git's process-local authorization header.
No new transitive packages were introduced in the lockfile diff.

## Authentication and integrity

Git runs with a cleared environment, isolated configuration and home,
disabled credential helpers, redirects and prompts, and HTTPS-only network
transport. The process-local Git configuration contains the encoded token
while cloning. Privileged process inspection can reveal it. Offline commands
clear the environment. API requests use GET and a fixed origin. Asset
redirects use a host allowlist without the original authorization header.
Raw repository content can itself contain secrets.

Bundle verification imports into an isolated repository and checks refs,
HEAD and connectivity. Version 5 retains version 2–4 readers. LFS pointers
and gitlinks are preserved without downloading their external contents.
Unsupported resources and visibility restrictions remain documented.

## Verification

Baseline and after changes on macOS ARM64 both passed 69 Rust tests and
9 Python tests. Formatting, Clippy, locked build and diff checks passed.
The targeted remote pipeline test covers reversed capture timestamps.
Existing tests cover offline restore, corrupt assets, incomplete inventory,
redirect isolation and inherited pipes. No authenticated live test was run.

## Open review items

Issue #15 covers unified capture and identity, #16 bounded assets, and #17
offline restore. Existing fixture coverage exercises these paths. Issues #5,
#6 and #7 remain open for platform evidence, advisory review and LFS policy
follow-up. Further process-tree failure injection, independent asset digest
verification and platform-specific durability evidence remain open.

**Verdict — CHANGES REQUIRED.** Owner review should decide whether the
process-tree and digest limitations are acceptable before merge. This review
does not establish production readiness. CI for the audit commit must pass
on all three operating systems before merge.
