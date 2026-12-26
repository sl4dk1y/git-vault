# LIVE TEST 002 — Authenticated GitHub validation

Status: completed. The first owner-run session failed in the harness; the corrected retry passed all 11 stages.
Baseline: merge of PR #13. Results were merged in PR #14.

## Run locally

Use a fine-grained PAT restricted to `sl4dk1y/git-vault` with read access to
Metadata, Issues, Pull requests and Contents. Use a short expiration. Ensure
the token has no access to private repositories. Repository discovery is
limited to what GitHub exposes to the token. The CLI lists repositories
visible to the token; the harness makes no further requests to other repos.

From the repository root, build and run the offline checks first.

```sh
cargo build --workspace --locked
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s scripts -p 'test_live_authenticated.py'
```

In a private interactive **zsh** terminal, enter the PAT at the hidden prompt.
The subshell keeps the variable out of the parent environment. Disable shell
tracing before entering it. The report path must be new.

```zsh
(
  set +x
  read -rs 'GIT_VAULT_GITHUB_TOKEN?GitHub PAT: '
  print
  export GIT_VAULT_GITHUB_TOKEN
  PYTHONDONTWRITEBYTECODE=1 python3 scripts/live_authenticated.py \
    --report "$HOME/git-vault-live-002-retry.json"
  unset GIT_VAULT_GITHUB_TOKEN
)
```

The token is supplied through the child environment only. Do not paste it into
a command, chat, or a file. Avoid shared machines and debugging traces. The
script uses a private temporary directory, checks CLI output and snapshot
files for the supplied token, and removes its temporary files on exit. A
crash or forced termination may leave temporary data; inspect and remove it
securely. Snapshots can contain sensitive repository text.

The JSON report contains counts, snapshot IDs, timings and pass/fail flags.
It excludes raw API bodies, login and token. Review it before sharing its
contents with Codex for analysis. On failure it may contain partial results.
A mismatch can reflect changes between requests or authorization-dependent
fields. A failed run must be investigated before claiming success.

## Scope

The harness exercises authenticated identity and discovery, public repository
lookup, authenticated and anonymous exports, independent read-only control
GETs, local verification and restore with the token removed, a rehashed
normalized-record mutation on a copy, and invalid-token and missing-token
errors. It does not measure HTTP retry counts. Mock tests cover retry policy.
Live pagination and nonempty comments, releases and assets depend on the
target repository's current contents. Empty resources do not establish
nonempty coverage. SHA-256 provides integrity checks and does not authenticate
a snapshot against coordinated replacement.

Issues #1 and #2 were recommended for closure after PR #14. Issue #6
tracks the dependency audit when cargo-audit is unavailable.

## Preparation checks (before the successful retry)

On baseline `baca131841b8f5b6ce9520fa1147021c43773de1`, formatting,
Clippy, workspace tests and build passed on macOS. Four offline harness tests
passed. A local anonymous snapshot verified cleanly without a token. A separate
copy with a changed normalized ID and updated file hash and size was rejected
with the inconsistent GitHub metadata payloads error (exit 3). The original
snapshot was unchanged. This establishes semantic checking for that mutation.

The missing-token guard returned exit 2 without creating a report.
`cargo-audit` was unavailable; Issue #6 remains open. No advisory conclusion
was made. At that point authenticated access, actual PAT leakage checks and live
comparisons were pending the successful owner-run session recorded below.

## First authenticated run and harness correction

The owner confirmed successful PAT authentication, repository discovery,
repository ID 1496845874, authenticated and anonymous exports, all control
comparisons, and matching normalized records and counts. The final status
was failed before offline restore, semantic verification and negative results
were recorded.

Reproduction with a real anonymous v4 snapshot showed that restore creates
`DEST/github/records.json` and `DEST/github/raw/...`. The harness incorrectly
removed the `github/` prefix and attempted to read `DEST/records.json`.
This raised FileNotFoundError after a successful restore. The correct path's
SHA-256 matched the manifest. The harness now retains the prefix and checks
the entire restored file inventory and hashes.

Each stage records a status. Failures report fixed diagnostic codes, the last
completed stage, the failed stage and a CLI exit code where applicable.
Raw process output and exception messages are excluded. Mock integration tests
cover a complete run, restore failure, hash mismatch, control mismatch and
credential redaction. These tests do not establish authenticated live success.

Run the hidden-input command above from the updated branch after rebuilding.
The retry report uses a new filename and cannot overwrite the previous report.

## Successful owner-run validation

The retry completed with all 11 stages passed. Authentication and discovery
succeeded for repository ID 1496845874. All control comparisons and the
anonymous/authenticated count and normalized comparisons matched.

| Export | Snapshot | Duration | Payload bytes |
| --- | --- | ---: | ---: |
| Authenticated | `6ff8e44c-0ca9-42e1-8b7a-41e56afaf999` | 3.877 s | 346,947 |
| Anonymous | `9dce1f2e-a0a6-4962-ab47-5a1276b0f9ec` | 3.614 s | 346,888 |

These are single observations and do not establish a performance benchmark.
Both exports contained seven raw pages. Normalized counts were one repository,
seven issues, seven pull requests, three issue comments, 22 labels, two
milestones and zero releases. The Issues API returned 14 entries including
seven pull requests.

Offline verification, local restore, restored hashes and semantic rejection
passed. Invalid authentication and anonymous listing returned exit 6.
Invalid-token backup published no snapshot. The credential audit passed.
The final repeated invocation refused to overwrite the existing successful
report, as intended.

Live multi-page pagination, nonempty releases and release assets remain
unverified. Local restore extracts snapshot files and does not restore GitHub
resources. SHA-256 detects integrity mismatches and cannot authenticate a
coherently replaced snapshot. `cargo-audit` remains unavailable; Issue #6
tracks the blocker.

## Issue review

Issue #1's read-only provider, credential redaction and visibility-boundary
mock tests satisfy its acceptance criteria. The live discovery result covers
only repositories visible to the supplied credential. PR #14 merged and issue #1 was closed.

Issue #2's fixtures cover pagination, rate limits, partial failures and
unknown fields. Incomplete inventories are rejected before publication.
The provider documentation describes release asset metadata and visibility
limits and PR fidelity limitations. PR #14 merged and issue #2 was closed.
Live multi-page and nonempty release coverage remain follow-up validation
opportunities. No resumable checkpoint or remote restore is implemented.

The BUILD 003 milestone remains open. Review its remaining issues before
closing the milestone.
