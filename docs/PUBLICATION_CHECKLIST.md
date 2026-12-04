# Publication checklist

This checklist records the gate from a private development history to a clean
public Code Hangar release. A checked item needs evidence.

## Public root

- [ ] Run `pwsh -NoProfile -File scripts/install-publication-guard.ps1` in every
  development clone before adding the public remote; verify that an attempted
  public push from private history is refused. The installer must refuse an
  empty or custom `core.hooksPath` and an unknown existing hook rather than
  claiming that protection is active.
  - **A hook is not a wall.** It runs on this PC, so `git push --no-verify` skips it, and a clone
    where it was never installed has no protection at all. It is a guard against a mistake, not
    against someone who means it. The enforceable half is the repository setting: block direct
    pushes to the branch and require the audited path. Record which of the two is in place before
    claiming the boundary is enforced.
  - The hook and the `.mjs` scripts find `node` and `git` through the inherited `PATH`. The
    PowerShell layer checks Authenticode; the hook layer does not, because controlling `PATH`
    already means controlling the account. Treat `PATH` as trusted input and say so, rather than
    implying the hook proves its own tools.
- [ ] Run `pwsh -NoProfile -File scripts/install-publication-guard.ps1 -SelfTest`
  in the sanitized candidate itself. Record that Git's effective hook resolves
  to the candidate's proved common directory and matches `.githooks/pre-push`.
  A hook installed only in the private source repository does not protect the
  candidate.
- [ ] Export the validated general-product tree into a new repository with a
  sanitized root commit authored by `JC-OM` using the GitHub no-reply address.
  Before every export/audit command, clear inherited `GIT_*` selectors; the
  release scripts refuse any nonempty selector except their exact internal
  read-only values. Prove the requested worktree, common directory, object
  store and index rather than relying on the caller's current directory.
- [ ] Run `node scripts/publication-audit.mjs --candidate-selection` in the
  frozen private source. It must bind the exact reviewed path-set digest, reject
  unexpected untracked inputs and ignored files under public source/fixture
  roots, and include the shared search-fold corpus plus its Rust/TypeScript
  tests and the release-resources document test.
- [ ] Exclude the developer-only model evaluation and summarization scripts
  that consume private QA evidence, including the manually invoked network
  benchmark.
- [ ] Confirm the old private repository remains private and unchanged.
- [ ] Confirm `main` contains no Build Week copy, judge evidence, demo material,
  private paths, credentials, caches, build output, or acceptance data.
- [ ] Run `npm run audit:publication` with complete public Git history.
- [ ] Require pull requests to pass `npm run audit:publication:content` and use
  GitHub no-reply author and committer addresses; reserve the full identity
  allowlist in `npm run audit:publication` for protected owner publication.
- [ ] Treat the offline author/committer check as a metadata allowlist. Git
  names and addresses are self-declared and do not prove who created a commit.
  If provenance is required, enable verified signatures and enforce them with a
  GitHub ruleset before publication.
- [ ] Run candidate mode against the exact one-commit `main` tree and bind the
  expected source-tree object; retain its private evidence beside the release
  evidence, never inside the candidate or public repository. Candidate mode
  must also reject any ignored file and any change to the reviewed file set.
- [ ] Prove the candidate has one root commit, no extra refs/tags/replacement
  refs, no shallow/partial history, alternates, grafts or unreachable extra
  objects, and only the canonical public origin. Record commit, tree and full
  reachable-object count from the hardened candidate Git boundary.

## Validation

- [ ] `npm ci`, `npm run check`, `npm audit --audit-level=high`, formatting,
  core tests, clippy, Connector frontend build, and Local Tauri build pass.
- [ ] Apache-2.0, `NOTICE`, `SOURCES.md`, and `THIRD_PARTY_NOTICES.md` describe
  the distributed source and runtime material.
- [ ] `SECURITY.md`, `CONTRIBUTING.md`, and `KNOWN_ISSUES.md` are current.
- [ ] CI is green on the only claimed platform (Windows); action revisions and
  default permissions are pinned/read-only.
- [ ] `npm audit --audit-level=high` and GitHub dependency alerts contain no
  unresolved high or critical item for the exact public lockfile.

## GitHub and release

The local pre-push hook is defence in depth. A user can bypass it with
`--no-verify`, and a process that can modify the checkout can modify the hook or
its scripts. The CI workflow also executes audit code from the proposed commit;
a malicious change can weaken that code and make its own CI run green. Required
CI alone is therefore not an independent privacy boundary. GitHub secret
scanning, push protection and owner-enforced rules are the server-side boundary
and must be enabled before treating the public repository as protected.

- [ ] The repository is public at `jcomlabs/code-hangar`, default branch `main`,
  with the approved description and topics.
- [ ] Dependabot, private vulnerability reporting, secret scanning, and push
  protection are enabled where the repository plan supports them.
- [ ] GitHub Actions is enabled with read-only default permissions and only the
  pinned actions used by `.github/workflows/ci.yml`; `main` requires the green
  CI status before update. Do not require a second-person review while the
  repository has only one maintainer, because that would make recovery
  impossible.
- [ ] A ruleset requires the repository owner or an owner-controlled team to
  approve changes matched by `.github/CODEOWNERS`, including workflows,
  package/lockfiles, publication/secret scanners, outbound checks, reviewed
  digest manifests, release Git/toolchain helpers, packaging/checksum/lifecycle
  scripts, release-input manifests, the hook and its installer. Dismiss stale
  approvals after a new commit and block direct pushes to those paths. Until
  this is active, inspect their exact diff outside the candidate-controlled CI
  before merging.
- [ ] Branch protection still blocks force-push and deletion and applies to the
  administrator; no deploy key, webhook, Actions secret, environment secret or
  unexpected collaborator is present.
- [ ] No private QA draft, third-party handoff, obsolete unsigned installer or
  private-engineering release asset is copied to the public repository.
- [ ] The submission layer is a separate branch/commit above clean `main`.
- [ ] Release installers are built from the tagged public commit, uploaded with
  `SHA256SUMS`, downloaded again, rehashed, installed/launched, and uninstalled.
- [ ] Public profile links are updated only after the destination renders.
