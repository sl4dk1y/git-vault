# API capabilities and constraints

This inventory includes implemented GitHub reads and planned Forgejo behavior. Live GitHub compatibility remains unverified. Exact endpoint availability and token scopes must be checked against current provider documentation and, for Forgejo, the target instance's `/swagger.v1.json`.

| Data or operation | GitHub source | Forgejo destination | Expected fidelity |
| --- | --- | --- | --- |
| Repository inventory and settings | REST repository endpoints; fine-grained token with repository metadata read | REST repository endpoints | Most basic fields map; provider-specific settings differ. |
| Git branches, tags, commits, refs | Git smart protocol via system Git, read-only remote | Git smart protocol or repository API | Preserve reachable Git objects/refs; deleted/unadvertised objects may not be discoverable. |
| Issues, comments, labels, milestones | REST Issues-family endpoints; endpoint-specific read scopes | Issue, comment, label, and milestone API routes | Text and selected state can be recreated. Original actor identity, timestamps, numbering, reactions, and event history may not be writable or preserved. |
| Pull requests and reviews | REST Pull Requests and review endpoints; read scopes | Pull requests are tied to destination branches and commits; not an external PR import format | Do not promise exact PR identity, number, authorship, review state, or dates. A future option may store raw records or represent PRs as issues. |
| Releases and assets | REST releases/assets endpoints; read access | Release API plus asset upload behavior | Release text/tags may be recreated; asset size, links, signatures, and source identity require separate validation. |
| Raw response preservation | Capture response JSON bytes and relevant response metadata locally | Not applicable | Preserve source evidence independently from normalized records. Secret-bearing headers must never be saved. |
| Rate limits and paging | REST `Link` pagination, REST headers and secondary limits; GraphQL cursor pagination and distinct limits | `page`/`limit`, `Link`, `x-total-count`, instance-specific defaults | Stop/back off on server instructions; checkpoint cursors/links for resume. |
| Pull mirror | GitHub remote can be fetched read-only | Server-managed Git synchronization | Git refs only as documented mirror behavior; metadata sync is separate. Live writes on an existing pull mirror remain unverified. |

## GitHub access policy

Use a fine-grained PAT with the least read permissions for selected content. For repository Git reads, require repository contents read. Add Issues and Pull requests read only when exporting those resources, and repository metadata read for inventory. Public data can be fetched anonymously subject to lower limits. Do not request write permissions, install webhooks, create check runs, mutate refs, or write issues/releases.

## Pagination and retry behavior

- REST: follow `Link: ...; rel="next"`; don't synthesize a `page` URL if GitHub supplies the next link.
- GraphQL, if adopted: persist cursor and query shape, follow `pageInfo.hasNextPage`/`endCursor`, and keep `first` at or below 100.
- Forgejo: use instance settings and `Link`/`x-total-count` where available.
- On `403`/`429`, inspect response headers and error payload. Honor `Retry-After`; if primary remaining quota is zero, wait until reset. Apply bounded concurrency and jittered backoff for secondary limits.
- Store checkpoint state only after the corresponding page/payload is durably written.

## Restore honesty

Neither Git's object model nor the provider APIs promise exact restoration of account-level identities, issue/PR numbers, original timestamps, webhook deliveries, review activity, permissions, secrets, or all attachments. Preserve raw payloads and report un-restorable fields; never synthesize an author or date as though it were original.

See [GitHub provider](GITHUB_PROVIDER.md) for implemented endpoints, permissions, bounds and omissions. GitHub App authentication and Forgejo operations remain planned.

## BUILD 004

GitHub release asset bytes can be captured via read-only API requests and safe HTTPS redirects. Local restore extracts files and a bare mirror. No GitHub writes, Forgejo restoration, LFS payload downloads or recursive submodule capture are performed.
