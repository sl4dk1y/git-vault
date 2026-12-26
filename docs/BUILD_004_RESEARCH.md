# BUILD 004 research

Official documentation accessed 2026-12-21.

- [git clone](https://git-scm.com/docs/git-clone) describes mirror clones and
  their ref mappings. Only advertised refs are available.
- [git bundle](https://git-scm.com/docs/git-bundle) describes prerequisites,
  verification and offline transfer.
- [Git credentials](https://git-scm.com/docs/gitcredentials) describes helpers
  and credential contexts. Isolate helpers and configuration for network Git.
- [Release assets](https://docs.github.com/en/rest/releases/assets) documents
  octet-stream downloads, HTTP 200/302 and Contents read permission.
- [Personal access tokens](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/managing-your-personal-access-tokens)
  documents fine-grained token scope. Use read permissions only.
- [REST best practices](https://docs.github.com/en/rest/using-the-rest-api/best-practices-for-using-the-rest-api)
  recommends redirect and rate-limit handling. Restrict destinations and
  strip credentials on redirects.
- [Git LFS](https://git-lfs.com/) stores pointer files in Git and payloads
  separately. [Git submodules](https://git-scm.com/docs/gitsubmodules) use
  gitlinks to separate repositories.

Repository IDs anchor API identity; name reuse is checked against the
metadata response. Git transport cannot prove the numeric ID independently.
Temporary mirrors and downloaded assets are private and removed on normal
exit. A crash may leave temporary data. Vault staging is retained on failure.
Limits and failure policy are described in [unified backup](REMOTE_BACKUP.md).
