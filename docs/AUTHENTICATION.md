# GitHub authentication

Git Vault accepts a fine-grained personal access token only through the
`GIT_VAULT_GITHUB_TOKEN` environment variable. An unset or empty variable selects
anonymous access. `github auth status` reports anonymous mode without making a
request; with a token it requests `GET /user` and reports the authenticated login.
Repository listing requires a token. Public repository lookup and metadata export
can run anonymously subject to GitHub's visibility and rate limits.

For a selected private repository, grant Metadata read, Issues read, Pull
requests read, and Contents read. Select only repositories needed for the
operation. Organization approval and policy can further restrict visibility.
See the [endpoint permission table](GITHUB_PROVIDER.md#resources-and-permissions).
A 404 does not establish whether a private repository exists. No token is
created, obtained from GitHub CLI, stored in the vault, or accepted as a command
argument. GitHub App authentication and system keyrings are not implemented.

Environment variables can be exposed to child processes, diagnostics, shell
history, crash dumps, or other processes with sufficient privileges. Supply the
variable through a protected session, avoid shell history and shared machines,
and remove it from the environment after use. Never paste a token into issue
reports. Git Vault marks authorization headers sensitive and omits credentials
from its own errors and debug output.

Original API response bodies are retained verbatim. Repository text and comments
can themselves contain accidentally disclosed secrets or personal information.
Git Vault cannot guarantee their removal. Vaults are not encrypted; protect
the vault and its parent with operating-system access controls and use separate
storage encryption when needed.

References checked 2026-12-15: [authentication](https://docs.github.com/en/rest/authentication/authenticating-to-the-rest-api),
[fine-grained permissions](https://docs.github.com/en/rest/authentication/permissions-required-for-fine-grained-personal-access-tokens),
[personal access tokens](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/managing-your-personal-access-tokens),
[GitHub App authentication](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/about-authentication-with-a-github-app),
[GitHub Developer Program](https://docs.github.com/en/integrations/concepts/github-developer-program).
The developer program is optional and is not required for this client.

## Git transport

The optional `GIT_VAULT_GITHUB_TOKEN` is used for GitHub API requests and the isolated Git clone. Git receives a process-local, host-scoped authorization header. Use a short-lived fine-grained token with Contents, Issues and Pull requests read permissions and repository metadata access. Git redirects are disabled. Do not supply credentials in URLs or arguments. Authenticated live validation requires separate owner authorization.


Git clone diagnostics are suppressed on failure. Process lifetime controls
limit ordinary Git helpers, but privileged inspection can still expose the
process-local authorization header. Unix process groups cannot contain a
helper that deliberately leaves the group. Windows job assignment is
performed before resuming the initial thread.
