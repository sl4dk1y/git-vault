# Unified GitHub backup

Initialize a vault first, then run

```sh
git-vault github backup --repo owner/repository --vault ./vault
git-vault verify --vault ./vault --snapshot ID
git-vault github restore --vault ./vault --snapshot ID --destination ./recovered --dry-run
git-vault github restore --vault ./vault --snapshot ID --destination ./recovered
```

The backup discovers the repository, clones an isolated bare mirror, creates a
self-contained bundle, exports GitHub metadata, streams release assets, then
verifies and publishes one snapshot. No individual component is published as
a successful backup. A changed repository ID, name or default branch causes
failure. Concurrent ref changes and API edits can still produce different
observations. Git transport and REST are not a transactional point-in-time view.

The restore is entirely offline. Its destination must not exist and must be
outside the vault. The layout is `repository.git/` (bare mirror),
`github/records.json`, `github/raw/` and `assets/<id>.bin`. Original filenames
are inventory data and never filesystem paths. Restore does not recreate
GitHub collaboration objects or contact GitHub. Dry-run verifies without
creating the destination. Interrupted restore staging and vault staging may
contain sensitive data and require manual inspection.

## Coverage and limits

Git captures objects reachable from refs advertised to `git clone --mirror`,
including advertised branches, tags and other refs. GitHub may hide internal
refs. HEAD and object format are recorded and verified. Empty repositories,
shallow and partial repositories are rejected. Unreachable objects, reflogs,
working trees, hooks and configuration are excluded.

The existing GitHub provider captures repository, labels, milestones, issues,
issue comments, pull requests, releases and release-asset metadata. Binary
assets are required for every listed asset. Each is limited to 128 MiB, with
512 MiB total and 256 assets. Downloads are sequential, with a 120-second
per-asset deadline and a 30-minute asset phase budget. Asset downloads have
no automatic retries. Failure or an exceeded limit rejects the entire backup.
The API metadata client has its own documented limits and retry policy.

LFS pointer files and submodule gitlinks are Git objects and are preserved.
LFS payloads and separate submodule repositories are excluded. No submodule
URLs are followed. Actions artifacts, packages, wikis, reviews, discussions,
secrets and permissions are outside the capture. See [provider limits](GITHUB_PROVIDER.md).

## LFS and submodules

The bundle preserves LFS pointer blobs as ordinary Git objects. Git object
integrity is checked, but LFS payload availability, size and hashes are not
checked. No LFS network requests are made. Gitlinks preserve submodule commit
IDs. Missing submodule repositories are not fetched or restored, and
`.gitmodules` URLs are never followed. Git bundle size has no application-level
cap and requires adequate temporary and vault disk space. Separate LFS and
recursive submodule capture require an explicit future security design.


## Release asset integrity

GitHub's raw release-asset metadata may include a digest. A supported
`sha256:<64 hex digits>` is compared with the SHA-256 calculated while
copying the asset into staging. Hexadecimal case is ignored. Missing or null
digests are accepted with local integrity checks only. Malformed values,
unsupported algorithms, duplicate IDs and mismatches reject publication.
Zero-byte assets are supported. Offline verification repeats the comparison
using the raw metadata and verified file inventory. No schema fields were
added. Metadata is observed once per page and may change during capture.
A digest does not authenticate GitHub or prove a consistent capture.
