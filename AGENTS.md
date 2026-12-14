# Repository instructions

- Keep documentation in English. Keep user-facing project reports in Russian.
- Prefer Codebase Memory graph tools for code discovery; index the repository first when needed.
- Keep implementation stable Rust, Edition 2024, and cross-platform for macOS ARM64, Linux, and Windows.
- Keep storage formats explicit and versioned. Validate manifests before opening payload paths.
- Never treat a successful `Result` as proof of verification unless a complete check ran and the report is clean.
- Preserve staging and user data on errors; do not auto-delete or rewrite existing snapshots.
- Restore only into an absent destination. Verify the complete snapshot before restore, re-check hashes while copying, and publish with no-replace semantics.
- Invoke system Git with argument arrays through `git-vault-git`; do not use a shell, network transport, hooks, global config, or real user repositories in tests.
- Git bundle snapshots use format 3; retain read and verification support for existing local format 2 snapshots.
- `.backupignore` is a bounded Git Vault glob subset, not gitignore. Do not apply it to restore.
- Add dependencies only for implemented behavior and record the reason in `docs/ARCHITECTURE.md`.
- Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --locked`, and `cargo build --workspace --locked` before reporting completion.
- Audit platform-specific behavior; do not claim a platform was tested unless it was run there.
- GitHub is a read-only source. Never alter Forgejo/Gitea Mirror/Zerobyte or other existing projects.
- Do not publish, create a remote repository, commit, push, or release without explicit approval.
- Do not install system components without explicit approval.
- The project name and license are provisional decisions; do not rename or publish under them without owner review.
