# Contributing

Code Hangar is an Apache-2.0 local-first Windows project. Contributions are
welcome when they preserve its explicit privacy and safety boundaries.

## Before changing code

- Read [`AGENTS.md`](AGENTS.md), [`SECURITY_INVARIANTS.md`](SECURITY_INVARIANTS.md),
  and the relevant architecture/phase documents.
- Keep public source, comments, tests, fixtures, metadata, and documentation in
  English.
- Do not add telemetry, automatic updates, remote Git operations, package or
  documentation fetchers, or any outbound path to Code Hangar without the AI Connector.
- Do not commit credentials, personal paths, real conversations, private
  evidence, generated builds, caches, local databases, or acceptance output.
- Record incorporated third-party code or assets in [`SOURCES.md`](SOURCES.md)
  and [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
- Keep event-specific material on its submission branch. General reliability,
  security, documentation, and packaging fixes belong on `main`.

## Local verification

From a clean Windows checkout with Node 24, Rust stable, and the Tauri Windows
prerequisites:

```powershell
npm ci
npm run check
npm run audit:publication:content
cargo fmt --all --check
cargo test --workspace --no-default-features --features core
cargo clippy --workspace --all-targets --no-default-features --features core -- -D warnings
npm --workspace apps/desktop run build:connector
npm --workspace apps/desktop run tauri:build
```

Never run the tests of anything that links `hangar-api` (the desktop app,
`hangar-mcp`, the connector) with `--release`. Those test builds fail to compile on
purpose: a release build drops the check that stops a test from opening a real
Windows question. Release tests of `code-hangar-cli`, which doesn't link
`hangar-api`, are fine.

Use a GitHub-provided no-reply address for both the author and committer before
sharing commits. The content audit inspects raw commit headers and rejects real
email addresses because rewriting them after publication does not remove them
from copied history. The full `npm run audit:publication` command is reserved
for protected owner publication, where it also enforces the approved release
identity.

For release-level changes, also run:

```powershell
pwsh -NoProfile -File scripts/local-ci.ps1 -AgentAutomation -SkipTauriBuild
```

Add deterministic tests or fixture coverage for every changed invariant. State
which edition and security boundary a change affects.

## Pull requests

Keep changes small and reviewable. Describe the user-visible result, risk,
rollback path, tests run, and any remaining limitation. By contributing, you
agree that your contribution is licensed under Apache-2.0.
