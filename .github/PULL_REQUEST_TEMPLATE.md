## Summary

<!-- What changed and why? -->

## Validation

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace --locked`
- [ ] `cargo build --workspace --locked`

## Safety and compatibility

- [ ] No credentials, private backup data, `.backupignore`, local archives, or generated artifacts are included.
- [ ] Storage-format, restore, and cross-platform behavior changes are documented.
- [ ] GitHub remains read-only; external writes are explicit.
