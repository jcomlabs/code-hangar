# Contributing

Code Hangar is an Apache-2.0 local-first Windows project. Contributions are
welcome when they preserve its explicit privacy and safety boundaries.

## Before changing code

- Read [`AGENTS.md`](AGENTS.md), [`SECURITY_INVARIANTS.md`](SECURITY_INVARIANTS.md)
  and [`docs/architecture.md`](docs/architecture.md).
- Keep public source, comments, tests, fixtures, metadata, and documentation in
  English.
- Do not add telemetry, automatic updates, remote Git operations, package or
  documentation fetchers, or any outbound path to Code Hangar without the AI Connector.
- Do not commit credentials, personal paths, real conversations, private
  evidence, generated builds, caches, local databases, or acceptance output.
- Record incorporated third-party code or assets in [`SOURCES.md`](SOURCES.md)
  and [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).

## Local verification

From a clean Windows checkout with Node 24, Rust stable, the Tauri Windows
prerequisites and Strawberry Perl (for the encrypted project list):

```powershell
npm ci
npm run check
npm run audit:publication:content
cargo fmt --all --check

# The crates of connected AI apps have their own features, so they are tested apart.
$apart = '--exclude','hangar-mcp','--exclude','code-hangar-mcp','--exclude','hangar-appconfig','--exclude','code-hangar-cli'
foreach ($edition in 'core','mutation','agent_automation') {
  cargo test --locked --workspace $apart --no-default-features --features $edition
  cargo clippy --locked --workspace $apart --all-targets --no-default-features --features $edition -- -D warnings
}
cargo test --locked -p hangar-mcp -p code-hangar-mcp -p hangar-appconfig
cargo test --locked -p code-hangar-cli
```

Never run the tests of anything that links `hangar-api` (the desktop app,
`hangar-mcp`, the connector) with `--release`. Those test builds fail to compile on
purpose: a release build drops the check that stops a test from opening a real
Windows question. Release tests of `code-hangar-cli`, which doesn't link
`hangar-api`, are fine.

Use a GitHub-provided no-reply address for both the author and committer before
sharing commits. The content audit inspects raw commit headers and rejects real
email addresses because rewriting them after publication does not remove them
from copied history. The full `npm run audit:publication` command is for the
maintainer: it also requires the maintainer's identity on every commit.

Add deterministic tests or fixture coverage for every changed invariant. State
which edition and security boundary a change affects.

## Pull requests

Keep changes small and reviewable. Describe the user-visible result, risk,
rollback path, tests run, and any remaining limitation. By contributing, you
agree that your contribution is licensed under Apache-2.0.
