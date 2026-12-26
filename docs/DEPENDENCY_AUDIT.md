# Dependency advisory review

The lockfile is the input to the advisory review. On a maintainer machine with
an independently installed, approved cargo-audit version, record its version
and run

```sh
cargo audit --version
cargo audit --file Cargo.lock
```

Record the tool version, advisory database revision, findings and review date.
Review advisories and dependency licenses before accepting a change. Treat
nonzero results as requiring review. Run this as a scheduled maintainer check
and after lockfile updates. The tool is not installed by the project or CI.
The BUILD 004 environment did not have cargo-audit, so no advisory conclusion
was established. Track the outstanding review in issue #6.
