# Repository instructions

- Keep documentation in English. Keep user-facing project reports in Russian.
- Prefer Codebase Memory graph tools for code discovery; index the repository first when needed.
- Keep implementation stable Rust, Edition 2024, and cross-platform for macOS ARM64, Linux, and Windows.
- Keep storage formats explicit and versioned. Validate manifests before opening payload paths.
- Never treat a successful `Result` as proof of verification unless a complete check ran and the report is clean.
- Preserve staging and user data on errors; do not auto-delete or rewrite existing snapshots.
- Restore only into an absent destination. Verify the complete snapshot before restore, re-check hashes while copying, and publish with no-replace semantics.
- Invoke system Git with argument arrays through `git-vault-git`; do not use a shell, network transport, hooks, global config, or real user repositories in tests.
- GitHub HTTP access must use the fixed API origin and read-only requests. Never persist tokens or authorization headers. Metadata snapshots use format 4 and must be complete before publication.
- Git bundle snapshots use format 3; retain read and verification support for existing local format 2 snapshots.
- `.backupignore` is a bounded Git Vault glob subset, not gitignore. Do not apply it to restore.
- Add dependencies only for implemented behavior and record the reason in `docs/ARCHITECTURE.md`.
- Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --locked`, and `cargo build --workspace --locked` before reporting completion.
- Audit platform-specific behavior; do not claim a platform was tested unless it was run there.
- GitHub is a read-only source. Never alter Forgejo/Gitea Mirror/Zerobyte or other existing projects.
- Do not publish, create a remote repository, commit, push, or release without explicit approval.
- Do not install system components without explicit approval.
- The owner confirmed the Git Vault name and Apache-2.0 license.

## Git Vault repository workflow

- The owner has authorized repository-local branches and commits, fetch/push, GitHub Issues, labels, milestones, Pull Requests, Actions checks, and public source publication to `sl4dk1y/git-vault`. This permission applies only to this repository; never apply it to another project or repository.
- Use `main` as the base branch. Name work branches `feature/*`, `fix/*`, `docs/*`, `chore/*`, or `audit/*`. The owner approved `test/github-live-validation` for LIVE TEST 001.
- Use Conventional Commit prefixes (`feat:`, `fix:`, `docs:`, `test:`, `refactor:`, `perf:`, `build:`, `ci:`, `chore:`). Commit messages, PRs, and issues are English; owner reports are Russian.
- Review the explicit staged file list and staged diff before each commit. Never use `git add .`.
- Do not rewrite published history, force push, delete remote branches, merge PRs, create tags/releases, publish crates or images, alter repository visibility/security settings, or modify existing infrastructure.
- Apache License 2.0 is confirmed for this project. Preserve the root `LICENSE` text and workspace-inherited `Apache-2.0` identifiers unless the owner explicitly changes the license.
- Keep Git identity repository-local when needed. Do not modify global Git configuration or expose the owner's private email; prefer the verified GitHub noreply address.
- Before fetch or push, confirm the remote is this Git Vault repository and inspect remote refs/history. Never push over existing history.

## Local validation and CI

Before publishing changes, complete the implementation, run
`python3 scripts/check.py` (use `python scripts/check.py` on Windows), and
review the complete diff and platform implications. Correct confirmed defects
and repeat affected checks. Create logical commits and push only after local
validation. Review the staged file list and diff for each commit.

After publishing, inspect actual CI failures and identify their root causes
before changing code. Distinguish runner cancellations from test failures.
Consolidate related corrections where practical. Avoid speculative fixes,
empty commits to restart CI, and repeated retries without investigation.
Preserve useful commit history. Recommend squash merging completed feature PRs
when appropriate, subject to owner approval.
