# ADR 0010 — Isolated Git transport and bounded release downloads

## Decision

Resolve repository identity through the read-only API. Construct the HTTPS
clone URL from the validated canonical name. Run system Git with argument
arrays, isolated home and configuration, disabled credential helpers and
redirects, and HTTPS as the only permitted network protocol. Supply an
optional GitHub token through process-local Git configuration environment
variables scoped to github.com. Never log clone diagnostics or persist the
header. The mirror is temporary. Check identity and default branch again
against the metadata export before publication.

Fetch assets through the canonical API endpoint with
`Accept: application/octet-stream`. Accept direct responses or up to two
HTTPS redirects to explicitly allowed GitHub asset hosts. Never send
authorization to redirect targets. Stream to newly created private files,
check declared size, and hash again while staging. Fail the complete operation
on any missing, oversized or failed asset. Use no new HTTP or Git SDK.

## Consequences

The token is present in the Git child environment while cloning and is subject
to operating-system process inspection. The host allowlist may need review
if GitHub changes its delivery domains. Git transport and REST may observe
different revisions. Authenticated live validation requires a separately
authorized owner-run test.


## Lifecycle and digest verification

Each invocation uses a dedicated Unix process group or Windows Job Object.
Windows starts the process suspended and assigns it before resuming it.
Unix group cleanup is best effort across process and privilege boundaries.
Poll pipes without reader threads and bound cleanup. Compare any advertised
SHA-256 in the original release-assets pages with the staged file hash.
Missing or null digests are permitted. Invalid or unsupported values and
duplicates fail verification. This requires no snapshot schema extension.
Existing v5 snapshots with invalid advertised digests or duplicate asset IDs
will fail the stronger verification. Versions 2–4 are unaffected.
