# Release checklist (owner)

A single, ordered checklist for publishing a Code Hangar release. This complements
[`docs/PACKAGING.md`](docs/PACKAGING.md) — that document is the build playbook (edition
internals, scripts, naming); this is the **owner's publish checklist**.

**Final release signing and checksum generation are manual owner steps.** The
release wrappers never sign final binaries or upload a release, and a production
code-signing certificate must never live in the repo. The separate D4 QA-only
builder can sign an isolated test set with an explicitly authorized local QA
certificate; those QA signatures are never release signatures.

---

## 1. Edition matrix

Two editions are built from the same source tree. Confirm you know which is which before shipping both.

| | **Code Hangar** | **Code Hangar AI Connector** |
|---|---|---|
| What it does | Full local management **including safe backup/delete** (backup → recovery folder → explicit project/batch Delete permanently in Recovery; Delete… in Review & clean) | Everything in Code Hangar + Explain with AI + Second opinion + connected AI apps (MCP) and the CLI |
| Network / AI | **none** — zero outbound, zero AI (CI-enforced) | only the local AI model / provider the user explicitly configures; MCP over a local channel |
| Connector / AI code | **physically absent** from the Rust graph and executable frontend modules (gate-enforced) | included |
| Ships `code-hangar-mcp.exe` | no | yes (Tauri sidecar, next to the app exe) |
| Ships `code-hangar.exe` CLI | no | yes (signed sidecar, next to the app exe, with an owned per-user `PATH` entry) |
| AI app integration panel | absent from the compiled frontend bundle | shown |
| Installer name | `Code Hangar_x.y.z_x64-setup.exe` | `Code Hangar AI Connector_x.y.z_x64-setup.exe` |
| Canonical wrapper | `scripts/package-local.ps1` | `scripts/package-connector.ps1` |
| Product name | `Code Hangar` | `Code Hangar AI Connector` |
| App data / `identifier` | `local.codehangar.desktop` (**shared** — both editions read/write the same encrypted catalog) | same |

The editions are designed to share that identity and catalog. Do not infer
coexistence or preservation from the identifier alone: the canonical lifecycle
below must prove install, switch, cross-uninstall and catalog preservation for
the exact final artifacts.

---

## 2. Pre-publish verification

- [ ] **Version bumped and in sync** — `Cargo.toml` (`[workspace.package]`), root `package.json`, `apps/desktop/package.json` and the effective base/Connector Tauri configuration resolve to the exact same version (the Connector overlay may inherit the base version; the NSIS installer filename embeds it).
- [ ] **Tracked release notes are final before artifact provenance starts** — write the planned publication date into `docs/RELEASE_NOTES.md` (its one date placeholder), check the signing wording, then commit. Final checksums live in the attached `SHA256SUMS` and may be copied into the external GitHub Release text; do not edit the tracked source tree after the canonical lifecycle/checksum run.
- [ ] **Private acceptance ledger is complete** — every non-owner-gated row in the ledger retained in the frozen engineering source is `PASS`, no P0/P1 or HIGH/MEDIUM finding remains open, and every fixed finding names its regression evidence. The ledger and its machine-specific evidence stay outside public publication candidates.
- [ ] **Canonical source-bound gate is green** — `scripts/run-qa-validation.ps1` publishes a valid `/3` receipt plus exactly four bound companions for the final clean HEAD/tree and the explicit pinned WebView2 input. `pwsh scripts/local-ci.ps1 -AgentAutomation -SkipTauriBuild` is a useful fast precheck, not the release gate by itself. Any packaging run supplies the same exact `-WebView2InstallerPath` and runs with outbound traffic blocked.
- [ ] **Public-history gate is green** — the sanitized public checkout passes `npm run audit:publication` and `npm run scan:secrets` with complete history.
- [ ] **Candidate Git boundary is proved** — no inherited `GIT_*` selector,
  alternate object directory, graft, replacement ref, shallow/partial history,
  foreign index/config/exec path or decoy worktree can affect the candidate
  commit/tree/status evidence. The candidate's own effective pre-push hook is
  installed and passes `scripts/install-publication-guard.ps1 -SelfTest`.
- [ ] **Zero-network promise re-checked** — the guardrail (`scripts/check-no-outbound-deps.mjs`, run inside the gate) confirms no connector / AI / outbound-network crate appears in the `core` or shipped `mutation` dependency graph.
- [ ] **Pinned WebView2 preflight passes for both editions** — pass one explicitly chosen `MicrosoftEdgeWebView2RuntimeInstallerX64.exe` to both wrappers with `-PreflightOnly -WebView2InstallerPath <exact-path>`. It matches `scripts/release-inputs/webview2-x64.json` in name/length/hash/version/PE machine, embedded Microsoft signature, offline chains and timestamp. No cache glob or automatic candidate selection is allowed.
- [ ] **Prepare both editions, sequentially under outbound blocking** — run each wrapper with `-PrepareSigning`, the exact pinned WebView input, one explicit audited release-root public blob and a new edition-specific signing directory. The phase compiles parent/helper/verifier, plus Connector MCP and `code-hangar.exe`, snapshots and hashes that edition's checked frontend `dist`, binds the resolved Git/Node/Cargo/rustc bytes, versions, Cargo config absence and build-environment hash into the receipt, and produces no installer. Record each printed receipt SHA-256 outside its signing directory. Calling a wrapper without an explicit mode must fail.
- [ ] **Inner-binary owner signing is complete** — Authenticode-sign each prepared desktop parent and elevated helper externally, plus the Connector `code-hangar.exe`. Generate an edition-specific `code-hangar-release-manifest.json` with the owner-held offline RSA private key and `scripts/new-release-identity-manifest.ps1`, supplying that edition and its recorded signing-receipt SHA-256; it binds the post-Authenticode parent/helper hashes, canonical install names and receipt-bound release identity. Verifier and MCP bytes still match their preparation receipts, and the Connector CLI still matches its receipt.
- [ ] **Bundle receipt-bound inputs, sequentially under outbound blocking** — run Code Hangar AI Connector then Code Hangar with `-BundleSigned`, their exact signing directory, externally recorded `-ExpectedSigningReceiptSha256`, signed parent/helper and RSA-PSS manifest. Connector additionally receives its exact `-SignedCliPath`. Each run also proves the edition's canonical bundle-contract digest has not changed, verifies signed installation layout before and after `tauri bundle --no-sign`, temporarily restores only that receipt-bound locked frontend snapshot and restores the prior worktree `dist` in `finally`, preserves MCP and CLI only in Code Hangar AI Connector, proves the outer setup is `NotSigned`, and prints one fresh raw UNSIGNED HOLD candidate path/hash. The AI Connector run also prints `Connector signed CLI SHA256 accepted by BundleSigned`; record that exact full hash outside the signing directory for the installed-CLI comparison. No compiler runs in this phase, and no signed-uninstaller/complete-chain claim is made.
- [ ] **Offline clean-VM WebView acceptance passes twice** — from a reset Windows Sandbox/VM with WebView2 absent and outbound blocked, each installer prints `Pinned WebView2 extracted SHA256 verified: E7FA35755196AD9223596EF021A1CE6799509142EAA40BA35F634026BE50B831`, installs the runtime without a network path, completes Code Hangar installation and launches the correct edition. Preserve evidence separately for Code Hangar AI Connector and Code Hangar.
- [ ] **Code Hangar installer verified on a clean Windows user** — installs per-user (no admin), launches, and the **AI app integration panel is absent**. Discovery finds projects/sessions; the backup/restore pipeline works.
- [ ] **Code Hangar AI Connector installer verified on a clean Windows user** — installs, ships `code-hangar-mcp.exe` and the receipt-bound signed `code-hangar.exe` next to the app exe, and makes a new ordinary terminal resolve that exact CLI first in `PATH`. A **real AI app round-trips**: Connect (registers into the app's config) → the app sees the `code-hangar` MCP server → a read works → Disconnect cleanly removes only Code Hangar's entry. Code Hangar without the AI Connector exposes no CLI command, and the AI Connector uninstall removes only its owned `PATH` entry while preserving unrelated edits.
- [ ] **Permanent-removal contract proved** — the primary Recovery flow is visible without a persistent global switch, but execution consumes a short-lived confirmation bound to the exact immutable project/batch preview. Every deleted object has an exact `object_archive/2` round-trip proof; blocked objects remain held with stable reasons; the result reports residual trees and retained archive allocation per volume. Exercise backup → recovery folder → mixed eligible/blocked batch → Delete permanently → *archive survives* on synthetic NTFS fixtures before the supervised throwaway-folder click-through. Current automated tests prove both Windows disposition branches and prove that the authenticated guardian preserves all raced bytes when delete-pending cancellation fails and the parent terminates abruptly. Release evidence still requires the same scenarios on the exact signed candidate, with the watcher, journal, receipt and object evidence preserved; a durable ambiguous journal state alone is not physical preservation evidence.

---

## 3. Code signing (owner-performed — hard gates)

The wrappers never access an Authenticode certificate. Parent/helper signing is
an input to `BundleSigned`; the resulting NSIS file is proven `NotSigned` and is
still only a raw UNSIGNED HOLD candidate because Tauri is deliberately invoked
with `--no-sign`. Its embedded uninstaller is not claimed signed or release-ready.

- [ ] Owner has an **Authenticode OV/EV code-signing certificate** whose private key never enters the repository.
- [ ] Each desktop parent and elevated helper was signed before its RSA-PSS identity manifest was generated; the Connector CLI was also signed; `code-hangar-release-verify` accepts the exact post-sign parent/helper bytes offline and the Connector receipt accepts the exact post-sign CLI.
- [ ] An audited owner-certificate Tauri/NSIS signing path supplies the uninstaller signing command during bundling and signs the final setup. **Signing only the outer setup afterwards is insufficient** because it leaves the embedded uninstaller unsigned.
- [ ] `signtool verify /pa` (or equivalent offline evidence) succeeds for each final setup, the installed parent/helper, the installed Connector CLI and the installed uninstaller. The CLI full hash must equal the exact `Connector signed CLI SHA256 accepted by BundleSigned` value retained outside the signing directory; signer identity, timestamp and exact hashes are captured from a reset VM.
- [ ] Any rebuild, re-bundle, re-sign or manifest regeneration after this point invalidates all later lifecycle and checksum evidence.

If the owner expressly approves an unsigned **outer** release, parent/helper
still remain signed. Release notes must accurately disclose SmartScreen and the
unsigned uninstaller. This is not the default path and must never be inferred
from a missing certificate.

Owner decision (2026-10-30): the release may ship without a publicly trusted
certificate, with the inner parent/helper/CLI signed by the owner's self-signed
certificate. The helper no longer requires a trusted Authenticode chain; its
release identity is the RSA-PSS manifest from the offline root plus the exact
parent/helper hashes (see `docs/PERMANENT_REMOVAL.md`, *Release identity of the
helper*). On that path the OV/EV and `signtool verify /pa` items above are
waived for users' PCs; `code-hangar-release-verify` must still accept the exact
post-sign bytes, and release notes must disclose that Windows shows no verified
publisher and SmartScreen warns at install.

---

## 4. Canonical artifact lifecycle and checksums (owner-performed)

Generate checksums **after** the signing decision and after the exact final binaries pass the lifecycle runner. `release-assets/` must not already exist; the script refuses to reuse staging so stale files cannot survive:

- [ ] **Final artifact state is fixed** — section 3 proved setup plus embedded uninstaller signing for both editions, or the owner explicitly chose the documented unsigned-outer path. Inner parent/helper signatures and RSA-PSS identities are mandatory in both cases. Signing or rebuilding after this point invalidates every later lifecycle/hash record.
- [ ] **Run the canonical lifecycle with explicit inputs and a new evidence directory** — use `scripts/sandbox-lifecycle.ps1`: provide the baseline Code Hangar installer, candidate Code Hangar installer, candidate Code Hangar AI Connector installer, baseline catalog helper and candidate catalog helper, plus the five independently recorded `-Expected*Sha256` values and a previously unused `EvidenceDir`. `-Resume` is only for that same hash-bound evidence set; it validates the host-only provenance before writing `stop.flag`.
- [ ] Revalidate the evidence without starting Sandbox: `pwsh scripts/sandbox-lifecycle.ps1 -ValidateOnly -EvidenceDir <exact-evidence-dir> -BaselineVersion 0.1.1 -CandidateVersion 0.1.3`. It must contain exactly the authoritative result set, no accepted historical failure, and unchanged shared-input hashes.
- [ ] Run `pwsh scripts/checksums.ps1 -ExpectedVersion 0.1.3 -LifecycleEvidenceDir <exact-evidence-dir> -SigningDecision Signed` (or `Unsigned`) from the exact clean release commit. It revalidates the lifecycle evidence again and stages exactly two portable-name installers, `SHA256SUMS` and `RELEASE-MANIFEST.json` under `target/release/bundle/nsis/release-assets/`.
- [ ] Inspect `SHA256SUMS`: it must contain exactly the two final installer names/hashes. Attach it as the canonical checksum file and, if desired, copy that block into the external GitHub Release description. Do **not** edit tracked release notes after provenance is recorded.

---

## 5. Before you publish

- [ ] Both editions passed `PrepareSigning` → external parent/helper signing, plus Connector CLI signing → RSA-PSS manifest → `BundleSigned` (including Connector `-SignedCliPath`) under outbound blocking with the exact pinned WebView input and receipt continuity.
- [ ] Each final setup and its installed uninstaller passed the owner signing gate (or the explicitly approved unsigned-outer scope is documented), and both editions were smoke-tested from reset no-WebView/no-network Windows images.
- [ ] `SHA256SUMS` generated **after** the signing decision and from the exact lifecycle-tested bytes; its two entries are ready to attach/copy into the external release description.
- [ ] [`docs/RELEASE_NOTES.md`](docs/RELEASE_NOTES.md) was finalised and committed **before** the canonical artifact run — date and signed/unsigned wording correct, no `PENDING` claim, known limitations current.
- [ ] Create the GitHub Release for the tag and upload the **two staged installers** from `release-assets/` (clear edition names), `SHA256SUMS` and `RELEASE-MANIFEST.json`.
- [ ] Download all four uploaded assets into a fresh directory. Verify both installers against `SHA256SUMS`, and byte-hash the downloaded `SHA256SUMS`/`RELEASE-MANIFEST.json` against their local staged originals; a local build hash alone does not prove the uploaded bytes.
- [ ] Update the README Releases link if it changed.
- [ ] Confirm the public GitHub Actions run is green and the downloaded assets match the uploaded `SHA256SUMS` before announcing the release.

> Publishing pushes binaries to the public — it is a deliberate manual action. `BundleSigned` alone does not satisfy this checklist: setup/uninstaller signing, VM evidence, lifecycle, checksums and an explicit HOLD lift still precede upload.

---

_See also: [`docs/PACKAGING.md`](docs/PACKAGING.md) (build internals), [`docs/RELEASE_NOTES.md`](docs/RELEASE_NOTES.md) (the release notes), [`SECURITY_INVARIANTS.md`](SECURITY_INVARIANTS.md) (security model)._
