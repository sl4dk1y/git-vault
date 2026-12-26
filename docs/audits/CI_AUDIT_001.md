# CI AUDIT 001 — Cross-platform CI and development workflow

## Scope and evidence

This audit uses the Actions run list and all available job attempts returned by
`gh api --paginate repos/sl4dk1y/git-vault/actions/runs?per_page=100` and the
per-run jobs endpoint with `filter=all`. Counts are a point-in-time inventory
before this maintenance PR. Deleted or inaccessible runs cannot be counted.
The API returns the latest conclusion for each run. Job counts include reruns
and are therefore not directly comparable with run counts.

| Measure | Count |
| --- | ---: |
| Available runs | 86 |
| CI runs | 79 |
| CI successful / failed / cancelled | 24 / 55 / 0 |
| Other successful Dependabot runs | 7 |
| CI push / pull request runs | 42 / 37 |
| SHAs with both push and PR runs | 37 |
| CI matrix attempts, including retries | 84 |
| Failed job logs inspected | 64 |

| Platform | Success | Failure | Cancelled |
| --- | ---: | ---: | ---: |
| Linux | 75 | 9 | 0 |
| macOS | 52 | 6 | 26 |
| Windows | 35 | 49 | 0 |

The 37 shared SHAs represent duplicated push and PR coverage, not 37 proven
simultaneous executions. Main pushes remain necessary. Dependabot runs are
excluded from the matrix table. Failed job logs were retrieved for all 64
failed jobs in this inventory.

## Failure analysis

Windows accounted for 34 test-step failures and 15 Clippy-step failures.
The logs and PR #11 history show recurring filesystem flush errors, Git
verbatim path handling and incorrect expectations for uncertain Windows
durability. These include product platform defects and test expectation
corrections. They are not all CI configuration errors. Examples include
`326a415` (read-only pack sync), `1fe206a` (Git clone path), and
`d918819` (test expectation).

Linux and macOS failures occurred in Clippy steps, including compilation
errors from dependency API changes such as the `LowerHex` bound. Windows
also reported unstable Windows APIs and missing Windows API features.
The 26 cancelled macOS jobs had no executed steps in the sampled cancellation
cases. Cancellation alone is not evidence of a test failure. No general
flaky-test diagnosis is established by these counts.

The repository history contains two explicitly CI/Clippy-focused corrective
subjects, `a685f3a` and `3105381`. Other Windows fixes and test changes
in PR #11 address behavior or expectations and should not be counted as
CI-only commits. Feature and documentation commits are excluded.

## Current PR evidence

PR #18 remains open. Its head is
`4cc47b3f66d8e449c2f647de6e5eefad35d0a070` and the inspected synthetic merge
commit is `162fdaf85d706a53128d0f298533ffe2f586b47e`. The successful
[PR run](https://github.com/sl4dk1y/git-vault/actions/runs/50861492549)
checked out the merge commit, as shown in the macOS checkout log. Its macOS
job completed formatting, Clippy, 73 Rust tests with zero failures, and build.
Linux and Windows also passed. The [push run](https://github.com/sl4dk1y/git-vault/actions/runs/50861480656)
passed on all three platforms. Earlier attempts had cancelled macOS jobs
with no steps or downloadable logs. Their precise cancellation cause remains
unknown. No Rust change is justified by those cancellations.

## Workflow changes

Before, every push and PR ran the matrix. After, PRs, pushes to main, and
manual dispatch run it. Feature branches without an open PR can use manual
dispatch. The three existing job names and all platform gates remain.
PR runs share a group per PR and may cancel a superseded run. Main and
manual runs use unique IDs and are never cancelled by a PR. A 60-minute
job timeout bounds execution after scheduling and does not guarantee runner
availability. Matrix fail-fast remains disabled. Permissions remain
contents read, and checkout does not persist credentials.

The hosted `*-latest` labels can change images. macOS labels do not imply
all machines have the same architecture. Record runner architecture in
future investigations when it matters. The Windows and Unix tests retain
their existing assertions. The local entry point runs the same Rust gates,
Git whitespace checks and Python harness unit tests as CI. It needs Python,
Git and the Rust components already specified by the toolchain file.

## Actions and toolchain

Checkout moved from v4 to v7.0.1, pinned to its full commit SHA. The old
macOS log warned that Node.js 20 was forced onto Node.js 24. The selected
checkout and rust-cache revisions declare Node.js 24. The Rust toolchain
action is pinned to the reviewed stable-branch revision and explicitly
selects stable. Rust-cache remains on v2, pinned to a full SHA. Review
Dependabot action updates before changing these SHAs. Pinning protects
against moving tags, but does not independently audit action source or
its downloaded dependencies.

Edition 2024 requires Rust 1.85 or newer. The workspace declares 1.85;
`rust-toolchain.toml` selects rolling stable with rustfmt and Clippy.
The lockfile is used in all build gates. Local Rust was 1.98.0. Declared
Rust versions in the local macOS dependency metadata did not exceed 1.85,
which is not proof of an MSRV build. A pinned development toolchain plus
a separate latest-stable check would improve repeatability at the cost of
another installed toolchain and CI coverage. Retain stable for now and
consider a separately verified pin and MSRV job later.

## Dependency review

Issue [#6](https://github.com/sl4dk1y/git-vault/issues/6) remains open.
The BUILD 004 dependency audit document describes an explicit `cargo audit`
run against Cargo.lock. Cargo-audit was unavailable locally. RustSec provides
the advisory database. Cargo-deny can additionally enforce license and
source policies. Dependabot proposes updates and does not establish that
all locked dependencies are free of advisories. GitHub dependency review
compares dependency changes in PRs and depends on repository features and
configuration. No advisory or license clearance is claimed. A scheduled,
pinned advisory job should be reviewed separately before enabling network
access or installation in CI.

## Verification and limitations

Local macOS ARM64 validation used `python3 scripts/check.py`: 67 Rust tests,
9 Python tests, formatting, Clippy, build and whitespace checks passed.
The removed Forgejo dependency was unused by the documentation-only crate.
No product behavior or test assertions changed. Maintenance PR CI is
required for Linux, macOS and Windows. Owner approval is required before
merge. Squash merge of completed feature PRs can reduce corrective-commit
noise where repository policy permits.

## References

- [GitHub workflow syntax](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax)
- [GitHub secure use](https://docs.github.com/en/actions/reference/security/secure-use)
- [GitHub hosted runners](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)
- [Checkout changelog](https://github.com/actions/checkout/blob/main/CHANGELOG.md)
- [Rust toolchain action](https://github.com/dtolnay/rust-toolchain)
- [Rust cache action](https://github.com/Swatinem/rust-cache)
- [Rust 2024 edition](https://doc.rust-lang.org/edition-guide/rust-2024/index.html)
- [Cargo rust-version](https://doc.rust-lang.org/cargo/reference/rust-version.html)
- [RustSec advisory database](https://github.com/RustSec/advisory-db)
- [GitHub dependency review](https://docs.github.com/en/code-security/supply-chain-security/understanding-your-software-supply-chain/about-dependency-review)
