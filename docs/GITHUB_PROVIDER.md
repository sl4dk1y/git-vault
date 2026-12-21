# GitHub read-only provider

Git Vault reads selected GitHub REST resources from `https://api.github.com`. It never writes to GitHub. BUILD 003 automated tests use a local mock server. See [LIVE TEST 001](testing/LIVE_TEST_001.md) for anonymous API validation and [LIVE TEST 002](testing/LIVE_TEST_002.md) for authenticated validation and coverage limits.

## Commands

```sh
git-vault github auth status
git-vault github repos list
git-vault github repo show --repo owner/repository
git-vault init --vault ./vault
git-vault github metadata backup --repo owner/repository --vault ./vault
git-vault verify --vault ./vault --snapshot <ID>
git-vault restore --vault ./vault --snapshot <ID> --destination ./metadata
```

Repository listing requires a token and returns only repositories visible to it. An explicit repository can be read anonymously when public. A 404 can also mean the token cannot see a private repository. The stable numeric repository ID identifies a repository across renames and transfers. A validated repository redirect is followed at most twice.

## Resources and permissions

| Endpoint | Fine-grained read permission |
| --- | --- |
| `GET /user` | Authenticated user identity; no additional repository permission |
| `GET /user/repos`, `GET /repos/{owner}/{repo}` | Metadata |
| `GET /repos/{owner}/{repo}/labels`, `/milestones` | Issues or Pull requests |
| `GET /repos/{owner}/{repo}/issues` | Issues |
| `GET /repos/{owner}/{repo}/issues/comments` | Issues or Pull requests |
| `GET /repos/{owner}/{repo}/pulls` | Pull requests |
| `GET /repos/{owner}/{repo}/releases`, `/releases/{id}/assets` | Contents |

Issues and pull requests include open and closed records. Pull request entries in the Issues response remain in the raw page and are excluded from normalized issues. Repository-level issue comments include comments on pull requests. Assets are recorded as metadata only. Asset bytes, upload availability and
original asset URLs cannot be guaranteed on restore. PR records do not restore
original authors, numbers, timestamps, review state or branch relationships. Reviews, review comments, timeline events, reactions, binary assets, Actions data, packages, projects, wikis, LFS, and Git objects are outside this export. Visibility, organization policy, token permissions, and GitHub's treatment of drafts may limit results.

## Transport and completeness

The client pins REST version `2026-03-10`, sends the GitHub JSON Accept header and an explicit User-Agent, verifies TLS certificates, and disables automatic redirects and environment proxies. It uses serial GET requests. Connection timeout is 10 seconds, request timeout 30 seconds, and the overall operation deadline 120 seconds. Decoded response bodies are streamed with an 8 MiB per-response and 64 MiB total limit. An export is limited to 100,000 records and 1,000 pages per resource. Large repositories can exceed these limits.

Pagination follows the next relation in all Link fields. The parser accepts token and quoted-string parameter values, additional parameters and multiple relation types under [RFC 8288](https://www.rfc-editor.org/rfc/rfc8288). Malformed or ambiguous links, duplicate next relations and next links with an anchor are rejected. A response with only prev or last links ends pagination. Scheme, host, port, userinfo, fragment, endpoint path, query scope, sequential page numbers and repeated URLs are checked. Redirects are allowed only for repository lookup to validated GitHub repository paths. A failed resource, invalid response, limit, or unsafe link aborts export before storage publication. Empty arrays are successful empty resources. There is no resume or incremental export.

HTTP 401 is an invalid credential, 403 without rate-limit evidence is a permission denial, and 404 can conceal inaccessible resources. Rate-limit responses honor `Retry-After` or the primary reset time. Secondary limits without a delay use a minimum 60-second wait. Transient 5xx responses use bounded exponential backoff with jitter. At most two retries are made, with a 60-second maximum delay and the overall deadline; a longer required wait returns a rate-limit error. Invalid credentials are never retried. Conditional requests and persistent ETags are deferred.

In version 4, Complete means the selected endpoints were requested successfully and every next page declared by the responses was followed within the limits. It does not establish a point-in-time transaction or coverage of every GitHub resource. Issues, pull requests and releases may change while pages are read, causing duplicates or omissions. Stable IDs are deduplicated in normalized records, while raw pages remain available. Conflicting normalized values for a repeated ID prevent publication during verification.

Offline verification checks the inventory, endpoint scope, sequential page indices, per-release asset coverage, raw JSON counts, normalized records and hashes. An empty releases response needs no asset pages. Each returned release needs at least one assets response, even when it contains an empty array. Version 4 does not retain response Link headers, so offline verification cannot prove that the server advertised no further page or that the server exposed every resource. See [the snapshot format](BACKUP_FORMAT.md) and [authentication](AUTHENTICATION.md).

## References

Official documentation checked 2026-12-15.

- [REST API](https://docs.github.com/en/rest)
- [API versions](https://docs.github.com/en/rest/about-the-rest-api/api-versions)
- [Repository endpoints](https://docs.github.com/en/rest/repos/repos)
- [Issues](https://docs.github.com/en/rest/issues/issues), [comments](https://docs.github.com/en/rest/issues/comments), [labels](https://docs.github.com/en/rest/issues/labels), [milestones](https://docs.github.com/en/rest/issues/milestones)
- [Pull requests](https://docs.github.com/en/rest/pulls/pulls), [releases](https://docs.github.com/en/rest/releases/releases), [assets](https://docs.github.com/en/rest/releases/assets)
- [Pagination](https://docs.github.com/en/rest/using-the-rest-api/using-pagination-in-the-rest-api), [rate limits](https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api)
- [HTTP Link serialization, RFC 8288](https://www.rfc-editor.org/rfc/rfc8288)
- [Best practices](https://docs.github.com/en/rest/using-the-rest-api/best-practices-for-using-the-rest-api), [conditional requests](https://docs.github.com/en/rest/using-the-rest-api/using-conditional-requests-in-the-rest-api)
- [Troubleshooting](https://docs.github.com/en/rest/using-the-rest-api/troubleshooting-the-rest-api)

## Unified backup

The separate metadata export remains available. The unified command additionally captures a Git mirror and streams all listed release assets under explicit limits. Download redirects omit authorization. See [unified backup](REMOTE_BACKUP.md) for coverage and failure policy.
