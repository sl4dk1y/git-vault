# Contributing

Thanks for your interest. The project implements local snapshots and restore, plus offline Git bundle backup and bare mirror restore. Provider integration remains in design/build planning. Please discuss substantial format or security changes before implementing them.

## Development setup

Install stable Rust with the `rustfmt` and `clippy` components and Cargo. Local file snapshots do not require system Git; Git bundle backup, restore, and verification do. Do not install or change system components as part of project automation.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
cargo build --workspace --locked
```

The storage and CLI tests use temporary directories only. Do not run backup or recovery experiments against real user repositories or an existing Forgejo instance.

Keep documentation in English. Keep dependencies minimal and add one only when an implementation needs it. Never add telemetry or mandatory hosted services. Do not include real credentials, private repository data, or copied closed-source code.

## Safety boundaries

GitHub is a read-only source. Provider writes must be explicit, scoped, and idempotent. Do not experiment against an existing Forgejo, Gitea Mirror, Zerobyte, or other project instance without authorization from its owner. Do not publish packages or artifacts, create a remote repository, or perform Git publication actions without explicit approval.

The project name and license remain provisional; do not publish under the current name or claim a license until the owner resolves these questions.
