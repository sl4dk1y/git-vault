# Research findings

Research reviewed on 2026-12-14. Provider behavior, rate limits, package registries, and project availability can change; re-check before implementation or publication.

## Findings

### GitHub REST and GraphQL

The REST API exposes repository metadata and the Issues, Pull Requests, Releases, Labels, Milestones, and other resource families through separate endpoints. Git data itself is best transported through Git's smart HTTP/SSH protocols, not API file-by-file calls. REST pagination uses `Link` headers; implementation should follow the server-provided `rel="next"` URL and avoid assuming fixed page counts. Fine-grained PAT permissions are endpoint-specific: repository metadata, contents, issues, and pull requests need read access appropriate to the requested endpoints. Private organization resources may also require organization approval or policy allowance.

GitHub documents a 60 requests/hour unauthenticated REST primary limit and typically 5,000 requests/hour for authenticated users. Secondary limits apply independently; the docs state no more than 100 concurrent REST+GraphQL requests. Honor `Retry-After`, `X-RateLimit-Remaining`, and `X-RateLimit-Reset`; use bounded concurrency and exponential backoff with jitter. Limits can change, and headers are the runtime authority.

GraphQL connections require cursor pagination (`first`/`last`, `after`/`before`) and are capped at 100 objects per connection page. GraphQL has distinct point and node/query limits. REST is the proposed first implementation because its resources are individually documented and raw responses map naturally to append-only capture. GraphQL may be evaluated later for read-efficient nested queries; it must not be assumed to provide every REST field or eliminate throttling.

GitHub's REST migration APIs principally support migrations to GitHub Enterprise Server and source imports to GitHub. They are not a general-purpose GitHub-to-Forgejo migration protocol and must not be conflated with recurring synchronization.

### Forgejo API and mirroring

Forgejo exposes a REST API and a generated OpenAPI document at `/swagger.v1.json` on each instance. API compatibility is stated within a Forgejo major version; breaking changes may occur across major versions. Therefore, provider behavior should be negotiated/documented against the target instance version and its own OpenAPI document rather than a single vendored schema. API pagination uses `page`/`limit`, `Link`, and `x-total-count`; defaults and maximum page sizes are instance-configurable.

Forgejo's documented mirror feature synchronizes Git branches, tags, and commits on a schedule. Pull-mirror setup is part of creating a repository; the docs state that an existing repo cannot simply be converted into a pull mirror. That periodic Git synchronization is not, by itself, a general metadata synchronization mechanism.

Forgejo API docs demonstrate issue creation through `POST /repos/{owner}/{repo}/issues` with an issue-scoped token. This establishes that the API has a metadata write route, but does not establish that every Forgejo version/configuration accepts writes to every pull-mirror repository or how metadata behaves after mirror updates. No live Forgejo instance was available for a non-destructive test. Git Vault must not mutate an existing pull mirror during this research stage. Before supporting this workflow, test metadata create/update on a disposable, version-pinned Forgejo pull mirror and verify a subsequent pull sync does not duplicate, overwrite, or remove records.

### Migration versus synchronization

- **Migration/import** is a point-in-time transfer to a destination, often creating a repository and optionally importing selected metadata.
- **Mirror** is a continuing server-managed transfer of Git refs on a schedule; Forgejo's built-in pull mirror is this kind of Git synchronization.
- **Git Vault synchronization** would be client-managed, recurring reconciliation of snapshots and selected metadata. It needs persisted identity mappings, idempotency, deletion policy, conflict reports, and version/capability checks. It is not equivalent to migration or a pull mirror.

## Comparable projects

| Project | Focus | Useful distinction / limitation |
| --- | --- | --- |
| [github-backup (TBXark)](https://github.com/TBXark/github-backup) | Backup GitHub repositories to Gitea or other provider | Direct GitHub-to-forge backup/mirror; not a local-first versioned snapshot format. |
| [Gitea Mirror](https://github.com/RayLabsHQ/gitea-mirror) | Self-hosted scheduled GitHub to Gitea/Forgejo mirror, with API metadata transfer | Broad existing feature overlap. Its docs state that pull requests are represented as enriched issues because the destination API cannot reproduce external PRs as actual PRs. Existing-project safety and pull-mirror write semantics need careful study. Git Vault must not modify this project. |
| [ghorg](https://github.com/gabrie30/ghorg) | Clone organizations/users from GitHub and other Git providers | Useful bulk-clone workflow; primarily Git repository acquisition, not an archival metadata/snapshot system. |
| [github-backup / Andre-Atkinson](https://github.com/Andre-Atkinson/Github_backup) | Repository backup scripts and export workflow | Reference implementation in another ecosystem; inspect current maintenance and limitations before relying on it. |
| [git-vault by tinto1970](https://github.com/tinto1970/git-vault) | Local verifiable GitHub backup with incremental mirrors, dated bundles, hashes, and metadata exports | Exact name collision and substantial functional overlap. Its README describes Bash scripts, GitHub CLI auth, local mirrors, bundles, and metadata. No renaming is made here; owner must decide naming before publishing. |
| [github-backup-tool by aistiak](https://github.com/aistiak/github-backup-tool) | Local GitHub repository mirrors with scheduled syncing | Closely adjacent repository-level backup use case. |

This is a focused initial comparison, not an exhaustive product survey. A later review should compare maintenance, supported GitHub scopes, restore coverage, retention, integrity verification, and destination behavior using current releases.

## Name availability check

- GitHub: an exact `git-vault` repository exists at `tinto1970/git-vault`, and another exact-name project exists at `git-odd/git-vault` (private asset manager). The first is a direct functional collision.
- crates.io: exact-name search was attempted, but the registry API could not be retrieved by the research browser; this check is unresolved, not a confirmed availability result.
- Homebrew: exact formula search did not surface a `git-vault` formula; this is not a reservation or guarantee. Search again in Homebrew Core and taps before naming a formula.
- No name reservation or publication check was performed. Do not publish under this name until the owner decides how to resolve the conflict.

## Sources

- [GitHub REST API overview](https://docs.github.com/en/rest)
- [GitHub REST pagination](https://docs.github.com/en/rest/using-the-rest-api/using-pagination-in-the-rest-api)
- [GitHub fine-grained PAT endpoint permissions](https://docs.github.com/en/rest/authentication/permissions-required-for-fine-grained-personal-access-tokens)
- [GitHub REST rate limits](https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api)
- [GitHub GraphQL pagination](https://docs.github.com/en/graphql/guides/using-pagination-in-the-graphql-api)
- [GitHub GraphQL rate and query limits](https://docs.github.com/en/graphql/overview/rate-limits-and-query-limits-for-the-graphql-api)
- [GitHub migration REST API](https://docs.github.com/en/rest/migrations)
- [Forgejo API usage, auth, pagination, OpenAPI](https://forgejo.org/docs/latest/user/api/usage/)
- [Forgejo access token scopes](https://forgejo.org/docs/latest/user/authentication/token-scope/)
- [Forgejo repository mirrors](https://forgejo.org/docs/latest/user/repo-mirror/)
- [Forgejo configuration and migration restrictions](https://forgejo.org/docs/latest/admin/config-cheat-sheet/)
- [GitHub REST endpoint guide](https://docs.github.com/en/rest/guides)
- [GitHub Actions and token security](https://docs.github.com/en/actions/security-for-github-actions/security-guides/automatic-token-authentication)


## BUILD 003 verification, 2026-12-15

The [versioning documentation](https://docs.github.com/en/rest/about-the-rest-api/api-versions)
lists 2026-03-10 as supported. The [authentication guide](https://docs.github.com/en/rest/authentication/authenticating-to-the-rest-api),
[fine-grained permission reference](https://docs.github.com/en/rest/authentication/permissions-required-for-fine-grained-personal-access-tokens),
[pagination guide](https://docs.github.com/en/rest/using-the-rest-api/using-pagination-in-the-rest-api),
[rate limits](https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api),
[best practices](https://docs.github.com/en/rest/using-the-rest-api/best-practices-for-using-the-rest-api),
[conditional requests](https://docs.github.com/en/rest/using-the-rest-api/using-conditional-requests-in-the-rest-api),
and [Developer Program](https://docs.github.com/en/integrations/concepts/github-developer-program)
were reviewed. The program and GitHub App authentication are optional and
outside this implementation. See [provider details](GITHUB_PROVIDER.md).
