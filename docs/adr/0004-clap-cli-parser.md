# ADR 0004: Use clap for CLI parsing

- Status: accepted
- Date: 2026-12-14

## Context

The initial handwritten parser silently overwrote duplicate options, accepted option values beginning with `--`, and did not provide help for individual commands. The CLI now has an explicit `init`, `snapshot create`, `snapshot list`, `verify`, and `status` command tree.

## Decision

Use clap derive for command and argument parsing. Keep provider and storage behavior out of the parser; map runtime errors to documented exit codes and send diagnostics to stderr.

## Consequences

Duplicate, unknown, missing, and inapplicable arguments are rejected before filesystem operations. clap is the only CLI parser dependency.
