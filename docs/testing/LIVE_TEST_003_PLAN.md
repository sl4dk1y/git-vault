# LIVE TEST 003 — Proposed unified backup validation

Status: proposed. No repository has been created and no live test has been run.
Execution requires separate owner authorization, including authorization for
any authenticated test. Never place a PAT in a report, command line or file.

## Fixture proposal

Use a dedicated public repository containing deterministic synthetic data.
Obtain owner approval before creating or modifying it. Seed multiple branches,
lightweight and annotated tags, issues, pull requests, releases and binary
assets with known SHA-256 values. Include two assets with the same original
filename on different releases. Create enough records to exceed one API page.
Record expected IDs, refs, object IDs, asset sizes and digests independently.
GitHub fixture creation is outside this plan's authorization.

## Proposed checks

1. Run anonymous backup into a fresh vault. Check the manifest identity, refs,
   HEAD, resource inventory, capture times and completeness.
2. With separate owner approval, repeat for the same public fixture using a
   short-lived, read-only fine-grained PAT supplied through the child process
   environment. Compare stable fields and explain changes between requests.
3. Compare all pages, issue and PR IDs, releases and asset IDs against
   independent read-only API responses. Verify advertised SHA-256 digests and
   downloaded bytes against the fixture's independent hashes.
4. Remove credentials and disable network access for verification and restore.
   Run full verification, dry-run and restore to an absent destination. Compare
   bare refs, HEAD, object connectivity, metadata files and asset hashes.
5. On disposable copies, corrupt an asset and a bundle, omit a file and
   attempt restore into an existing destination. Check nonzero exits, unchanged
   originals and no partial publication. Exercise interrupted transfers and
   resource limits with controlled fixtures.
6. Inspect diagnostic output, manifests, Git configuration and staged files
   for credential leakage using a safe synthetic marker in offline tests.
   For an authorized live PAT, the owner performs a private leakage check
   without sharing the token. Record only pass/fail and sanitized counts.

## Limits

LFS payloads and submodule repositories are excluded. API and Git capture
can observe different revisions. Record permission and rate-limit failures,
missing advertised digests and unavailable resources explicitly. Do not claim
live pagination or nonempty asset coverage unless the fixture exercises them.
