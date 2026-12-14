# ADR 0002: Use system Git for initial repository transport

- Status: Proposed
- Date: 2026-12-14

## Context

The tool needs to fetch and verify ordinary Git repositories across macOS ARM64, Linux, and Windows. Embedding a Git implementation adds dependencies and introduces another protocol/configuration surface.

## Decision

For the first implementation, invoke the system `git` executable for clone/fetch/bundle/fsck operations. Do not invoke through a shell. Treat Git as a runtime prerequisite, validate its presence when needed, isolate configuration and credentials, redact output, and test behavior on all target operating systems.

## Consequences

- Smaller Rust dependency graph and behavior users can inspect with familiar Git tooling.
- Installation requires system Git; this must be explicit in docs and command errors.
- Process invocation, Git configuration, credential helpers, path quoting, and Windows behavior require security and portability tests.
- Revisit if the system requirement causes unacceptable friction; libgit2 remains an alternative, not a current dependency.
