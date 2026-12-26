# AUDIT 004 — Unified backup security and reliability

Baseline `4ca35bfd636e1e66eb7f1487cda84ce80e4ff221`, feature
`ce9cfe2a0c5404c64e1b01b0d13c6fe58560e5cd`. Reviewed the BUILD 004
diff, orchestration, transport, storage and restore paths. Local tests use
synthetic repositories and HTTP fixtures. No authenticated live test was run.

## Findings

| ID | Severity | Component | Status |
| --- | --- | --- | --- |
| A004-01 | LOW | Timestamp ordering | FIXED |
| A004-02 | MEDIUM | Git subprocess descendants | FIXED WITH LIMITS |
| A004-03 | INFORMATIONAL | Bundle disk usage | ACCEPTED LIMITATION |
| A004-04 | INFORMATIONAL | Asset retries and integrity | FIXED WITH LIMITS |
| A004-05 | INFORMATIONAL | Filesystem races and cross-service consistency | ACCEPTED LIMITATION |
| A004-06 | INFORMATIONAL | Dependency advisories | BLOCKED |

### A004-01 — Timestamp ordering

In `crates/git-vault-storage/src/remote.rs::validate`, individually valid
timestamps could describe a reversed interval. This permits contradictory
capture provenance. Require the outer and metadata intervals to be ordered
as well as nested. The remote pipeline regression modifies a disposable
manifest and checks rejection. Existing formats remain unchanged.

### A004-02 — Process lifetime

The original timeout killed only the Git leader, leaving helpers and inherited
pipes alive. Each invocation now creates a Unix process group or Windows Job
Object. Windows starts Git suspended, assigns it to the job, then resumes its
initial thread. Assignment failure aborts the invocation. Unix retains the
leader until the group is signalled, avoiding reuse of its group ID. Darwin
can report EPERM for a group containing only a zombie leader. On that platform
an exited leader with EPERM is treated as cleaned up. An unsignalable member
cannot be ruled out. Pipes are polled without reader threads and collection and
reaping have deadlines.

Synthetic tests exercise normal completion, repeated timeouts, an exited
leader with a descendant holding both pipes, and descendant marker cleanup.
Unix descendants can leave the group, and abrupt parent termination does not
run cleanup. Windows kill-on-close applies after assignment; an abrupt crash
between suspended creation and assignment can leave a suspended process.
Job restrictions may prevent assignment. These mechanisms do not guarantee
containment of hostile processes.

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
Raw release-asset pages retain GitHub's advertised digest. Version 5
verification compares supported SHA-256 digests with the staged file hash
before publication and on offline verification. Missing or null digests
permit size and local hash checks only. Malformed or unsupported digests and
duplicate asset IDs reject the snapshot. Hexadecimal case is ignored.
GitHub metadata can change between requests. A digest mismatch rejects changed
bytes when a digest was advertised. No point-in-time guarantee is made.
See [GitHub release assets](https://docs.github.com/en/rest/releases/assets).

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

The remediation adds synthetic process lifetime and release digest regression
coverage. See [the build report](../BUILD_004_REPORT.md) for current gate
results and platform evidence. No authenticated live test was run.

## Open review items

Issue #6 remains open for advisory and license review. Issue #7 tracks LFS
and submodule policy. Cross-service consistency and filesystem races remain
accepted limitations. Windows durability remains uncertain where directory
sync cannot be established.

**Verdict — READY FOR OWNER REVIEW.** Owner approval and successful
three-platform CI remain necessary before merge.
