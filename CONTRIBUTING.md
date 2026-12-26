# Contributing

> **Pre-alpha:** Git Vault is not production-ready. It has no encryption at rest, and live GitHub compatibility remains unverified.

Thanks for your interest. The project implements local snapshots and restore, plus offline Git bundle backup and bare mirror restore. GitHub metadata export is implemented; Forgejo integration remains planned. Please discuss substantial format or security changes before implementing them.

## Development setup

Install stable Rust with the `rustfmt` and `clippy` components and Cargo. Local file snapshots do not require system Git; Git bundle backup, restore, and verification do. Do not install or change system components as part of project automation.

Run the same checks as CI from the repository root with Python 3 and Git
available. On macOS and Linux run

```sh
python3 scripts/check.py
```

On Windows run `python scripts/check.py`. The script runs formatting, locked
Clippy, tests and build, Git whitespace checks, and the Python harness unit
tests. It stops at the first failure and does not run live validation.

The storage, Git, and CLI tests use isolated temporary directories and synthetic repositories only. Do not run backup or recovery experiments against real user repositories or an existing Forgejo instance.

Keep documentation in English. Keep dependencies minimal and add one only when an implementation needs it. Never add telemetry or mandatory hosted services. Do not include real credentials, private repository data, or copied closed-source code.

## Safety boundaries

GitHub is a read-only source. Provider writes must be explicit, scoped, and idempotent. Do not experiment against an existing Forgejo, Gitea Mirror, Zerobyte, or other project instance without authorization from its owner. Do not publish packages or artifacts, create a remote repository, or perform Git publication actions without explicit approval.

## Branches and commits

- Use `main` as the base branch. Use `feature/*`, `fix/*`, `docs/*`, `chore/*`, or `audit/*` for work branches.
- Write commit messages in English with Conventional Commit prefixes: `feat:`, `fix:`, `docs:`, `test:`, `refactor:`, `perf:`, `build:`, `ci:`, or `chore:`.
- Review the staged file list and complete staged diff before committing. Never stage everything with `git add .`.
- Keep Git identity local to this repository. Do not change global Git settings or expose a private email address; use a verified GitHub noreply address.

## Pull requests and publication

Write PRs and issues in English. Keep a PR focused, include validation results, and do not merge it automatically. Never force-push, rewrite published history, delete remote branches, create tags or releases, publish packages/images, or alter existing infrastructure.

The project name remains provisional. Git Vault is licensed under Apache License 2.0; see [`LICENSE`](LICENSE). Do not change the license without explicit owner approval.
