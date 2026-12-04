# Packaging & release

Code Hangar ships as **two editions** built from the same source tree. This document is the release playbook.

## Retired model resources

Product contract: no bundled local model, ONNX runtime or `.chmodel` pack.
Do not pass the historical `RuntimeDirectory` or `BasicModelPackPath` arguments;
they are rejected. PrepareSigning records a small retirement marker in its
receipt-bound evidence tree; that marker is not an installer resource. Historical
receipts and installers do not validate current source. Use PowerShell 7 for
packaging (the scripts require modern .NET path APIs).

## The two editions

| | Code Hangar | Code Hangar AI Connector |
|---|---|---|
| What it does | full local management **including safe delete** (backup → recovery folder → Delete permanently; Delete… in Review & clean) | Everything in Code Hangar + independent Jev Choice and general AI + AI-app integration |
| Cargo features | `mutation` | `agent_automation` (⊇ `mutation`) |
| Tauri config | `tauri.conf.json` | `tauri.conf.json` + `tauri.connector.conf.json` |
| Network / AI | No embedded model, telemetry or built-in outbound client, enforced by dependency checks. Approved project checks/tools execute third-party code under OS network policy. | Optional Jev decisions and separately configured general AI |
| Connector crates linked | none | `hangar-agent`, `hangar-mcp`, `hangar-appconfig` |
| Ships `code-hangar-mcp.exe` | no | yes (Tauri sidecar, next to the app exe) |
| Ships `code-hangar.exe` CLI | no | yes (signed Tauri sidecar, next to the app exe and registered in the current user's `PATH`) |
| AI App Integration panel | absent from the compiled frontend bundle | shown |
| Canonical wrapper | `scripts/package-local.ps1` | `scripts/package-connector.ps1` |

Code Hangar without the AI Connector links `hangar-mutation` and the independent
`hangar-intelligence` contract but excludes `hangar-ai` and all AI Connector network
clients. Dependency checks cover technical core, shipping Code Hangar and the native
worker. Frontend isolation rejects provider/MCP controls in Code Hangar without the
AI Connector while retaining offline analysis settings.
The fixed controlled-check and installed-tool launchers can execute project or
third-party code after native approval; that code is not network-sandboxed. Run
no-egress acceptance in the documented outbound-blocked VM/Sandbox profile.
The base Tauri config runs `build:local`; the Connector override runs
`build:connector`. Runtime `active_features` remains a second Connector gate.
See the `scripts/packaging-intelligence.ps1` resource preparation helper
for the additional inputs, receipt schema and model qualification boundary.

**Naming & data.** The connector override sets a distinct `productName` ("Code Hangar AI Connector") so the two installers and Start-menu entries are unambiguous, but keeps the **same `identifier`** (`local.codehangar.desktop`) — so both editions read and write the **same** encrypted local catalog under `%APPDATA%`. A user can install whichever edition they want (or both); switching editions never loses the inventory.

**Windows Explorer options.** Both NSIS installers use `src-tauri/windows/shell-integration.nsh` and offer two independent, default-off choices: register Code Hangar in `Open with` for Markdown extensions, and add context-menu commands for text files/folders. Silent/passive installs never enable a new choice and preserve an existing preference. Registrations are `HKCU`-only and never write `UserChoice`. The two editions record their executable paths; if the current registration owner is uninstalled, the hook rebinds to the other installed edition when it still exists.

**AI Connector command.** Only Code Hangar AI Connector installs `code-hangar.exe` and adds
its exact install directory to the current user's `PATH`. The hook uses the same
per-user integration mutex, refuses duplicate or ambiguous ownership, records
the exact directory it added under `HKCU`, and broadcasts `WM_SETTINGCHANGE`.
Code Hangar without the AI Connector never changes `PATH`. A full AI Connector
uninstall removes one matching
entry only when the exact installation still owns it; unknown entries, foreign
owners and ambiguous duplicates are preserved. Upgrade mode keeps the owned
entry in place.

**Resident startup.** The installed app exposes a separate **Start quietly with Windows** switch under Settings. It writes only the current user's Run value, quotes the exact executable and passes the fixed `--background` flag. Closing the window hides it in the notification area; the tray's Exit action ends the process. Uninstall removes the Run value only when it still points at the executable being removed, so it cannot erase a value another edition has taken over.

## Build

Packaging is an offline, fail-closed step. `-PreflightOnly` inspects the current
worktree and its already provisioned dependencies, but neither artifact-producing
mode builds from those mutable paths. `PrepareSigning` and `BundleSigned` create a
new randomly named exact-commit source snapshot. Before the ZIP is accepted, the
wrapper obtains a bounded `git ls-tree -r -z --full-tree -l` inventory for that
exact commit, accepts only regular `100644` and `100755` blobs, determines the
repository's SHA-1 or SHA-256 object format, and locally recomputes each extracted
file's Git blob ID from `blob <length>\0` plus its bytes. ZIP membership, paths,
lengths and blob IDs must match the commit inventory exactly. Consequently
`.gitattributes` `export-ignore` omissions, `export-subst` rewrites, extra files,
missing files, non-regular Git entries and post-extraction tampering all fail before
the snapshot is accepted and locked.

The artifact modes then create inert per-run npm user and global configuration
files and run `npm ci --offline --ignore-scripts` in that snapshot from the tracked
`package-lock.json`. npm receives one explicit pre-provisioned cache path and
cannot fetch. Lockfile integrity is checked by npm; after materialisation,
the workspace junction is accepted only when it resolves to the expected in-snapshot
desktop workspace and is removed. Every remaining file in the root and desktop
`node_modules` trees is then inventoried by exact path, length and SHA-256, held
with write/delete-denying read handles, and watched for transient creates, deletes,
renames or writes until the artifact phase ends. Tauri is invoked as the custody-bound
Node executable plus the locked `@tauri-apps/cli/tauri.js`, without a mutable
`.cmd` shim. The package scripts never run `npx` and never fetch a missing tool.

The dependency preflight still requires Tauri, Vite and TypeScript to equal their
exact lockfile versions. It binds the Windows x64 native packages used by Tauri,
Rolldown and Lightning CSS to their exact parent/lock versions and to non-empty PE
files whose real paths remain inside the inspected dependency tree. Their SHA-256
values are pinned to the three locally audited locked artefacts; changing any
native byte fails the preflight and requires an explicit dependency re-audit.
Non-empty `NODE_PATH`,
`NODE_OPTIONS`, NAPI loader overrides, Rust/Rustup compiler, wrapper and update
overrides, native compiler/linker flags, Cargo registry/source/HTTP/profile and
target linker-runner overrides, unsafe `CARGO_NET_*`, every unexpected `GIT_*`
selector and every `TAURI_*` environment override are refused. Cargo and rustc
must resolve from the validated configuration-free `CARGO_HOME\bin`; the
ancestor `.cargo` configuration chain must be absent. Git, Node, Cargo and
rustc are invoked by their resolved absolute paths, and packaging no longer
prepends profile directories to `PATH`. Workspace-local `.bin` directories
below `apps/` must be empty, so
Tauri's `beforeBuildCommand` cannot resolve shadow shims ahead of the verified
root tools.

Artifact builds also place all Cargo registry archives, sparse-index files and
lockfile-selected crate source in a new isolated `CARGO_HOME`. Ambient archive and
source bytes are checksum checked against `Cargo.lock`; sparse-index entries are
selected from the lockfile package names. All selected files are copied from
continuously locked handles, then the isolated cache, index and source trees are themselves
path/length/SHA-256 inventoried, locked and watched. The selected rustup sysroot,
MSVC compiler/include/library roots and Windows SDK bin/include/library roots are
covered by the same continuous tree custody. The audited 442-file NSIS tree is
copied from locked inputs into a per-run `LOCALAPPDATA`, revalidated there and held
under custody. Cargo configuration remains absent under live watchers across the
source ancestors and isolated Cargo home. npm user/global configuration files and
the generated Tauri/NSIS inputs are exact-file locked.

Before the first `npm ci`, artifact modes also inventory, read-lock and watch the
complete runtime closure used by the packaging host: the PowerShell installation
root, the whole npm package root containing `bin/npm-cli.js`, the Git command root,
the selected Git for Windows `mingw64`, `ucrt64` or `mingw32` binary and
`libexec/git-core` roots, and `usr/bin` when present. Empty regular files are valid
members and remain hash-bound. The custody stays open through final artifact
checks. `codehangar/release-build-inputs/3` adds
`runtime_closure_file_count`, `runtime_closure_sha256`,
`npm_runtime_file_count` and `npm_runtime_sha256`; its runtime and npm canonical
hashes use the same schemas as the QA runner so equal bytes produce equal values.
The separately embedded `codehangar/release-toolchain/2` contract is unchanged.

Every artifact-producing Cargo, Node, npm and NSIS child starts from a cleared
environment populated only with the receipt-bound Rust/native paths, an isolated
temporary directory and npm cache, explicit offline settings, disabled Rust
wrappers/flags, fixed Git no-fetch/no-replacement/no-lock/no-pager settings, and
the explicit release-root public material when required. `CARGO_TARGET_DIR` is a
new path inside the random source snapshot and must not exist when build-input
custody opens, so an old target is not silently reused. After each producer exits,
the wrapper opens the produced file with write/delete-denying custody and uses that
same handle for hashing and copying. There is necessarily a short producer-exit to
handle-acquisition interval: Cargo publishes its final executable by replacing the
path and therefore cannot build while the final path is already held without delete
sharing. A hostile process running as the release user could win that interval.
Official artifacts consequently require the reset, outbound-blocked release VM
below with no unrelated same-user processes; the scripts do not claim to turn an
already compromised build account into a trusted compiler boundary. The signing
receipt binds canonical manifests for dependencies, npm configuration,
Cargo cache/index/source, Rust sysroot, MSVC, Windows SDK, NSIS and this normalized
child environment. The Windows installation and system DLL set remain part of the
documented release-host trust boundary; the release gates require an
outbound-blocked reset VM for the complete build, signing and custody chain.

External Cargo, Node, npm and NSIS commands have one configurable process-and-drain
deadline (30 minutes by default for release builds). Standard output is either
bounded or drained to the null stream, standard error is bounded, and both pipes
are drained concurrently. Deadline or output-cap failure closes the Windows
kill-on-close Job before any further pipe wait, then rejects the command; a child
that exits while a descendant retains a redirected handle therefore cannot hang
the release indefinitely.

There is one documented Windows residual: .NET `Process.Start()` starts the child
before `AssignProcessToJobObject` can run. The wrapper does not claim suspended or
atomic Job creation. A child capable of spawning during that narrow interval could
escape the Job. Artifact modes reduce that exposure by opening the exact executable
handles and the complete PowerShell/npm/Git runtime closure before the first Git or
npm action, then keeping the relevant compiler, SDK, NSIS and dependency trees
locked and watched while commands run. After assignment, descendants inherit the
kill-on-close Job. Eliminating the interval requires a reviewed native
`CreateProcessW(CREATE_SUSPENDED)` plus assign-before-resume implementation, or
`STARTUPINFOEX` with `PROC_THREAD_ATTRIBUTE_JOB_LIST`.

The pinned CLI loader itself contains a vendor-generated stale native-version
check (`2.10.1`) even though the tracked lock metadata and installed CLI/native
package are `2.11.2`. `NAPI_RS_ENFORCE_VERSION_CHECK` is therefore also refused:
enabling it would reject the correct locked binding. Any Tauri CLI upgrade must
re-audit both the loader and the locally embedded bundler evidence before the
pin is changed.

From the repo root (Rust stable + Node 24 + Tauri Windows prerequisites already
installed), run the non-packaging checks first:

```powershell
pwsh -NoProfile -File scripts/package-local.ps1 -SelfTest
pwsh -NoProfile -File scripts/package-connector.ps1 -SelfTest

# Use the currently pinned, explicitly chosen local file. The wrappers never search/select a cache.
$webView2 = 'X:\release-inputs\MicrosoftEdgeWebView2RuntimeInstallerX64.exe'
pwsh -NoProfile -File scripts/package-connector.ps1 -PreflightOnly -WebView2InstallerPath $webView2
pwsh -NoProfile -File scripts/package-local.ps1 -PreflightOnly -WebView2InstallerPath $webView2
```

The self-tests cover the lock, same-edition cleanup, preservation of the other
edition, exact filename, PE/hash validation, stale-file timestamp spoofing,
native/tool version mismatch, environment overrides and workspace shim
shadowing, the full Git selector family, decoy repository state and Cargo/Rustup
environment injection. They also exercise signing-receipt schema, externally supplied
receipt hash, edition/version/target/root/`Cargo.lock`/bundle-contract
and release-toolchain/environment continuity, exact parent/helper/verifier/MCP evidence, verifier/MCP tamper
rejection, and byte-exact atomic staging. WebView tests cover missing/wrong inputs, length/hash/version and
signer-evidence mismatches, reparse ancestry, unsafe NSIS quoting, denial of
write/delete while an input is locked, and Connector/release-overlay/override
ordering. Custody regressions reproduce the old validate-close-substitute-reopen
ZIP behavior, prove that the production extractor consumes one already-open
stream, and prove that transient replacement of each tool input and both
generated configuration files is refused until its read handle closes. They also
exercise CreateNew-only artifact placement, transient dependency and immutable-tree
create/delete detection, sanitized Git defaults and distinct per-snapshot target
paths. Exact-commit regressions cover empty regular blobs, `export-ignore`,
`export-subst`, omitted, extra and tampered materialized files, plus rejection of a
synthetic Git symlink entry. Process-boundary regressions cover stdout and stderr
caps and a descendant that retains redirected pipes, including Job close and
descendant termination at the shared deadline. They use
only uniquely named temporary directories and perform no product build or
signing.

Artifact-producing modes start from one clean commit. Before the first Git read,
the wrapper opens write/delete-denying read handles for the exact `git.exe`,
`node.exe`, npm CLI, `cargo.exe`, `rustc.exe` and `pwsh.exe` selected from the fixed
local toolchain, plus the complete runtime closure described above. Those handles
and watchers stay open across the bounded commit inventory, `git archive`, offline dependency
materialisation, preflight, compilation or bundling, and final release-file
checks. Paths and hashes are asserted against the receipt toolchain contract at
the beginning and end. The Git archive is hashed, entry-validated and extracted
through the same already-open stream; extraction never resolves the ZIP path a
second time. Its output is accepted only after the independent commit inventory
and locally recomputed blob IDs match, both before and after source read locks open.
The resulting committed source and dependency files remain under
their existing continuous read locks and dependency watchers. The build-input
custody manifest and generated-input manifest are embedded in the signing receipt
and revalidated before and after every artifact-producing phase.

### Explicit pinned WebView2 input

Canonical packaging requires `-WebView2InstallerPath`; it never scans a cache,
chooses the first matching filename or follows a redirect. The tracked
`scripts/release-inputs/webview2-x64.json` is an independently reviewed pin for
one exact Microsoft offline installer. Before Tauri can start, the wrapper
requires all of the following to match that manifest:

- exact filename and byte length;
- SHA-256 and PE Machine (`014C` is expected for this Microsoft bootstrapper);
- file version;
- embedded Authenticode CMS signature, Microsoft leaf subject/thumbprint and
  issuer;
- RFC3161 timestamp signature/thumbprint;
- offline certificate chains plus cache-only `WinVerifyTrust` validation.

The explicit path and every ancestor must be fixed, local and non-reparse. The
wrapper opens the source with `FileShare.Read`, stages a same-hash safe-named
copy below this worktree's `.local/packaging-generated/`, opens that copy with
the same write/delete-denying share mode, and holds both streams until Tauri and
NSIS finish. Generated inputs are removed only after those locks close. The
worktree-wide packaging lock remains held for that whole interval.

The base tracked Tauri config deliberately remains `offlineInstaller`, so a
non-canonical invocation cannot silently omit the runtime. Canonical packaging
generates a final override that sets `createUpdaterArtifacts: false`,
`minimumWebview2Version: null`, `webviewInstallMode: { type: "skip" }` and the
generated `installerHooks` path. For Connector bundling, repeated configs are
passed in the audited Tauri 2.11.2 merge order: base (implicit), Connector,
Connector release overlay, then the generated WebView override. For Local, the
Local release overlay and generated override follow the implicit base.
Compile-only preparation omits the bundle-only release overlay because its
signed helper/manifest inputs do not yet exist. The generated override does not
set `externalBin`, so it cannot replace the exact release sidecar arrays.
Immediately after writing the generated hook and override, the wrapper hashes
and opens both with the same write/delete-denying share mode. It rechecks their
exact file contract before and after NSIS syntax validation, canonical preflight
and every Tauri consumer. The PrepareSigning receipt records both lengths and
hashes plus their contract hash; BundleSigned creates and holds a fresh per-run
pair from the receipt-bound source and manifest.

The generated hook is compiled with the validated local NSIS 3.11 preprocessor
before the product build. The tracked shell hook refuses to compile without the
canonical generated macro, and that macro is the first instruction of the
single `NSIS_HOOK_PREINSTALL`. It embeds the locked staged EXE, hashes the
extracted copy with fully qualified .NET APIs under absolute Windows PowerShell
(`-NoProfile -NonInteractive`), compares both the process result and returned
hash to the literal pin, and prints the verified extracted SHA-256 in installer
details. Only then does it execute `/silent /install`. A hash failure or any
non-zero WebView installer exit aborts before Code Hangar files, registry values
or shortcuts are installed; reboot-required codes are not converted to success.
There is no URL, updater, EdgeUpdate or download fallback in the override/hook.

The canonical wrapper also hashes the complete local Tauri NSIS 3.11 cache as a
path/length/SHA-256 tree: exactly 442 non-reparse files must match digest
`037d77f1f7359f9cc5e5f90842ea28dd8b8f17c8f5d35f0a7266f534e700e619`.
This covers includes, stubs, plugins and executables beyond the individually
checked compiler/plugin markers. `BundleSigned` revalidates that tree
immediately before and after Tauri bundling.

`fixedRuntime` remains a fallback design only if the pinned preinstall hook
cannot pass the real isolated-VM acceptance gate. It would require a separately
reviewed manifest covering every runtime file; it is not an implicit or
auto-selected alternative.

### Two explicit release phases

There is deliberately no default package action. Calling either wrapper without
exactly one of `-PreflightOnly`, `-PrepareSigning`, `-BundleSigned` or
`-SelfTest` fails before a build or bundle. A release-root RSA public blob is
public material but must be supplied explicitly; neither wrapper creates a key,
certificate or production trust root.

Run preparation **sequentially**, because both editions reuse
`apps/desktop/dist`. Each preparation captures the checked edition's frontend
as an immutable hash-bound snapshot. Use new signing directories; the scripts
refuse to reuse or overwrite one:

```powershell
$releaseRoot = (Get-Content -LiteralPath 'X:\release-inputs\release-root-public-blob.hex' -Raw).Trim()
$connectorPrep = 'X:\release-work\0.1.3-connector'
$localPrep = 'X:\release-work\0.1.3-local'
$gateDirectory = Join-Path (Get-Location) '.local\qa-gates\<current-source-gate-label>'
$jevLiveReceipt = Join-Path $gateDirectory 'jev-live-receipt.json'
$jevLiveReceiptSha256 = '<64-hex SHA-256 recorded by the independent QA handoff>'

pwsh -NoProfile -File scripts/package-connector.ps1 -PrepareSigning `
  -WebView2InstallerPath $webView2 -ReleaseRootPublicBlobHex $releaseRoot `
  -SigningDirectory $connectorPrep -JevLiveReceiptPath $jevLiveReceipt `
  -ExpectedJevLiveReceiptSha256 $jevLiveReceiptSha256
pwsh -NoProfile -File scripts/package-local.ps1 -PrepareSigning `
  -WebView2InstallerPath $webView2 -ReleaseRootPublicBlobHex $releaseRoot `
  -SigningDirectory $localPrep
```

The selected gate directory must also contain the receipt-bound sibling
`jev-live-smoke.log`; copying only the receipt is insufficient. Connector
`PrepareSigning` requires both JEV arguments. It opens the receipt with
a write/delete-denying read handle and compares those exact bytes with the
externally recorded SHA-256 before parsing, verification or copying. The handle
stays open through publication of the receipt-bound preparation copies.
`PreflightOnly`, `SelfTest`, Local `PrepareSigning` and `BundleSigned` reject both
JEV input parameters; `BundleSigned` consumes only the copies already bound by the
signing receipt.

`PrepareSigning` compiles the correct parent graph, elevated helper and release
verifier with `CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX` present at compile
time. Connector also compiles MCP and `code-hangar.exe`. Every explicit Cargo command is
`--locked --offline`; Tauri then runs `build --no-bundle --no-sign` for the
correct edition. No installer is produced. The new directory contains:

- `code-hangar-desktop.exe` and `code-hangar-elevated.exe`, which the owner must
  Authenticode-sign externally;
- `code-hangar-release-verify.exe`, which must remain byte-identical;
- Connector only: `code-hangar-mcp.exe`, which must remain byte-identical, plus
  `code-hangar.exe`, whose prepared PE image digest permits only the later
  Authenticode changes; and
- `frontend-dist/` plus `code-hangar-frontend-dist.json`, the checked frontend
  tree and its edition-labelled canonical tree digest; and
- `code-hangar-signing-receipt.json`, binding edition, version, target triple,
  public root, `Cargo.lock`, every prepared hash, the frontend snapshot, the
  exact Git/Node/Cargo/rustc binary and version hashes, the configuration-free
  Cargo state, dependency-tree and npm-config manifests, isolated Cargo
  cache/index/source, Rust sysroot, MSVC, Windows SDK and NSIS manifests, and a
  hash of the sanitized build-affecting child environment, and a
  canonical bundle-contract digest over the edition's Tauri configs/overlay,
  NSIS hook, WebView pin, frontend-edition checker, Authenticode evidence
  checker, package metadata/lock and release scripts. For parent and helper the
  receipt also records a stable PE image digest that excludes only the
  Authenticode certificate table, PE checksum and PE security-directory entry.

Record the receipt SHA-256 printed by each preparation outside that directory.
`BundleSigned` requires it as `-ExpectedSigningReceiptSha256`; this prevents a
replacement receipt from authorizing a replacement verifier/MCP. The receipt is
opened once with write/delete denied; `BundleSigned` hashes and parses those same
locked bytes, so there is no close-and-reopen replacement window between the
external-hash check and validation. Omitting the expected receipt hash, supplying
the other edition's hash, or changing any receipt-bound field fails before any
bundle command.

Record the two receipt hashes before creating the detached manifests. The
manifest `release_id` is deterministic: it is SHA-256 over a fixed domain tag,
the exact edition and that receipt hash. Consequently a valid owner manifest
from the other edition or another preparation receipt is not acceptable even if
the same offline root key signed it.

```powershell
$connectorReceiptSha = '<64-hex SHA-256 printed by Connector PrepareSigning>'
$localReceiptSha = '<64-hex SHA-256 printed by Local PrepareSigning>'
```

After external Authenticode signing of parent and helper, and of the Connector
`code-hangar.exe` CLI, create one detached manifest per edition with the offline owner-held RSA private key. The exact
manifest leaf is `code-hangar-release-manifest.json`, and its entries must remain
`code-hangar-desktop.exe` and `code-hangar-elevated.exe`:

```powershell
pwsh -NoProfile -File scripts/new-release-identity-manifest.ps1 `
  -ParentPath "$connectorPrep\code-hangar-desktop.exe" `
  -HelperPath "$connectorPrep\code-hangar-elevated.exe" `
  -PrivateKeyPath 'X:\offline-key\release-root-private.pem' `
  -ExpectedPublicBlobHex $releaseRoot `
  -Edition Connector -SigningReceiptSha256 $connectorReceiptSha `
  -OutputPath "$connectorPrep\code-hangar-release-manifest.json"
```

`X:\offline-key\release-root-private.pem` is a placeholder for owner-controlled
removable or otherwise offline key storage. The command is runnable only after
that volume/path has been mounted and independently verified; never copy the
private key into the repository or release work directories.

The manifest script opens the private key without sharing, proves it matches the
explicit public blob, hashes the post-Authenticode bytes while locked, derives
the receipt-bound release identity, and signs the canonical payload with
RSA-PSS/SHA-256. It never signs an executable and never contacts a network.
Repeat for Local with its own signed parent/helper and `$localReceiptSha`. The
signed parent/helper and manifest must be returned under their canonical names
in the receipt-bound signing directory; `BundleSigned` refuses alternate paths
so an operator cannot accidentally authorize files from another edition.

Bundle the receipt-bound inputs, again sequentially:

```powershell
pwsh -NoProfile -File scripts/package-connector.ps1 -BundleSigned `
  -WebView2InstallerPath $webView2 -ReleaseRootPublicBlobHex $releaseRoot `
  -SigningDirectory $connectorPrep -ExpectedSigningReceiptSha256 $connectorReceiptSha `
  -SignedParentPath "$connectorPrep\code-hangar-desktop.exe" `
  -SignedHelperPath "$connectorPrep\code-hangar-elevated.exe" `
  -SignedCliPath "$connectorPrep\code-hangar.exe" `
  -ReleaseManifestPath "$connectorPrep\code-hangar-release-manifest.json"

pwsh -NoProfile -File scripts/package-local.ps1 -BundleSigned `
  -WebView2InstallerPath $webView2 -ReleaseRootPublicBlobHex $releaseRoot `
  -SigningDirectory $localPrep -ExpectedSigningReceiptSha256 $localReceiptSha `
  -SignedParentPath "$localPrep\code-hangar-desktop.exe" `
  -SignedHelperPath "$localPrep\code-hangar-elevated.exe" `
  -ReleaseManifestPath "$localPrep\code-hangar-release-manifest.json"
```

After the Connector command succeeds, copy the exact 64-hex value from
`Connector signed CLI SHA256 accepted by BundleSigned` into the release record
outside `$connectorPrep`. This is the authoritative post-Authenticode full hash
for the installed-CLI smoke. The preparation receipt's CLI full hash describes
the unsigned bytes and cannot be used for that comparison.

`BundleSigned` does not compile. It first matches the receipt to the
owner-recorded SHA-256, then revalidates edition/version/triple, the explicit
release root, current `Cargo.lock`, the canonical bundle-contract digest, the
prepared verifier/MCP hashes, the exact frontend snapshot and the receipt-bound
toolchain/environment contract. It also requires
each signed parent/helper, plus the Connector CLI, to retain its prepared PE image digest while changing
its full bytes through the permitted Authenticode fields. The receipt-bound Rust
verifier then holds parent/helper open, verifies the RSA-PSS manifest, exact
post-sign hashes, the receipt-bound release identity, distinct filesystem
objects and cache-only Authenticode chains. Only after that proof does the
wrapper place the exact signed parent at `target/release/code-hangar-desktop.exe`,
stage the helper as `binaries/code-hangar-elevated-<target-triple>.exe`, stage
the manifest resource, and, for Connector only, stage the unchanged
receipt-bound MCP sidecar plus the exact valid-Authenticode CLI as
`binaries/code-hangar-<target-triple>.exe`. Local removes all Connector staging.

Receipt-bound proof copies of parent, helper and manifest stay held against
write/delete for the whole BundleSigned run. Staged Tauri/NSIS inputs
(`target/release/code-hangar-desktop.exe` and the sidecar binaries) are held
until immediately before `bundle --no-sign`, then released so NSIS can take an
exclusive stamp. After bundling, the wrapper rehashes those staged inputs and
refuses any change. Frontend-snapshot files stay held while Tauri runs.
Immediately before bundling,
the wrapper moves the worktree's current `apps/desktop/dist` into its generated
run directory, restores only the receipt-bound snapshot at that path, verifies
the edition marker and tree again, and always restores the original worktree
`dist` in `finally`. It repeats the snapshot/tree checks after bundling. The
wrapper then rehashes each input, reconstructs the
installed parent/helper/manifest layout, runs the same verifier again, requires
the same release identity, and accepts exactly one fresh exact-version NSIS
file. A stale installer, touched creation time, changed `Cargo.lock`, mutated
input, wrong edition, wrong manifest name, modified verifier or modified MCP
fails closed. The wrapper also requires the resulting outer setup to report
Authenticode `NotSigned`, rehashes it around that check, and labels it only as a
raw **UNSIGNED HOLD** candidate. It makes no signed-uninstaller claim.

Tauri strips each sidecar triple at installation. It installs
`code-hangar-elevated.exe` and, for Connector, `code-hangar-mcp.exe` next to the
desktop executable. Connector also installs `code-hangar.exe`; the manifest
resource is installed there too. The release overlay of Code Hangar without the
AI Connector contains neither AI Connector sidecar.

The desired shipped installers include the explicitly proven WebView2 runtime,
so a clean Code Hangar install does not contact the network or fail merely because
WebView2 is absent. The tracked `offlineInstaller` setting expresses that
product requirement for non-canonical invocations; the canonical last override
and pinned hook provide explicit provenance without trusting Tauri's dynamic
WebView cache. `check:security` rejects a return to Tauri's online
`downloadBootstrapper`, updater or EdgeUpdate paths.

Both package scripts set `CARGO_NET_OFFLINE=true` and
`npm_config_offline=true`. `PrepareSigning` primes every graph explicitly with
`--locked --offline`, keeps Cargo offline during Tauri's compile-only pass and
rejects a changed `Cargo.lock`. `BundleSigned` invokes no compiler and likewise
rejects a changed lock. Those settings are necessary but are not proof that all
third-party bundler paths are offline. Run both phases while outbound network is
blocked at the OS/sandbox boundary; the third-party bundler has no complete
zero-network guarantee.

`pwsh scripts/local-ci.ps1 -CoreOnly` never creates a Tauri/NSIS package named
Code Hangar. Without `-SkipTauriBuild`, it compiles a core-only release
binary directly with Cargo and explicitly produces no installer; `mutation` is
the only feature lane that may produce the shipped Code Hangar bundle.

Any raw installers remain under HOLD. The wrappers never create canonical
`release-assets/`, checksums, a private key or a release-identity manifest.
`-BundleSigned` means the inner parent/helper are signed and identity-bound; it
does **not** mean the outer NSIS chain is release-signed. The exact outer setup is
proven `NotSigned`; the embedded uninstaller remains unclaimed until an audited
owner-certificate `signCommand` flow and reset-VM verification exist. A real
outbound-blocked run and isolated Windows Sandbox/VM acceptance are not performed
by preflight.

Before lifecycle/canonical staging, test **both** raw editions in a fresh
Windows Sandbox/VM with outbound network blocked and WebView2 absent. Capture
the installer detail line `Pinned WebView2 extracted SHA256 verified: ...` and
prove it equals the tracked manifest; prove the runtime installs without a
network request, Code Hangar then installs and launches, and edition identity is
correct. Repeat from a reset image for the other edition. These are release
evidence requirements, not claims made by the packaging preflight.

## Versioning

Bump the version together in `Cargo.toml` (`[workspace.package]`), root
`package.json`, `apps/desktop/package.json`, `package-lock.json` (top-level,
root and desktop workspace entries), and
`apps/desktop/src-tauri/tauri.conf.json`. Preflight requires exact coherence and
derives these filenames only:

- `Code Hangar_<version>_x64-setup.exe`
- `Code Hangar AI Connector_<version>_x64-setup.exe`

## Icons

The icon set under `apps/desktop/src-tauri/icons/` is generated from `apps/desktop/src-tauri/app-icon.svg`:

```powershell
Set-Location apps/desktop
& ..\..\node_modules\.bin\tauri.cmd icon src-tauri/app-icon.svg
```

(Then delete the generated `ios/` and `android/` folders — this is a desktop-only app.)

## Code signing owner gates

The inner release identity and the NSIS signing chain are separate gates:

1. Before `BundleSigned`, the owner Authenticode-signs the desktop parent and
   elevated helper, and also the Connector CLI. The detached RSA-PSS manifest
   binds the parent/helper final signed hashes, while the signing receipt binds
   the CLI's prepared Authenticode image digest. `BundleSigned` requires the
   Connector CLI signature to validate and rechecks its exact hash before and
   after bundling.
2. `tauri bundle --no-sign` deliberately performs no certificate operation. The
   wrapper proves the output setup is `NotSigned` and keeps it as a raw UNSIGNED
   HOLD candidate. Because no audited uninstaller `signCommand` ran, the pipeline
   makes no signed-uninstaller or complete-chain claim.
3. Signing only the outer `*-setup.exe` after bundling is **not sufficient**: it
   does not retroactively sign the embedded uninstaller. A fully signed release
   needs an audited owner-certificate Tauri/NSIS signing command that supplies
   the uninstaller signing command during bundle creation and signs/verifies the
   final setup too.
4. A reset Windows VM must prove valid Authenticode on the installed parent,
   helper, Connector CLI and uninstaller, plus the setup before execution. It must also prove
   clean uninstall. Record signer/timestamp evidence and exact hashes.

The OV/EV certificate and private key are owner-held inputs and must never live
in the repository. This pipeline neither fabricates them nor claims that the raw
candidate is fully signed. An explicitly approved unsigned outer release would
still require signed parent/helper and signed Connector CLI, plus an honest
SmartScreen/unsigned-uninstaller disclosure; it is not the default release path.

## Publishing (manual — maintainer action)

1. Complete `PrepareSigning`, external parent/helper and Connector CLI Authenticode signing,
   release-manifest creation and `BundleSigned` for both editions under outbound
   blocking; keep every output under HOLD.
2. Complete the owner-certificate NSIS setup/uninstaller signing gate described
   above. Rebuilding, repacking or signing changes bytes and invalidates any
   earlier installer lifecycle evidence.
3. Run the canonical `scripts/sandbox-lifecycle.ps1` flow with explicit
   installer/helper paths and a new evidence directory. Revalidate the exact
   evidence with `-ValidateOnly`; `-Resume` is only for that same hash-bound set.
4. Only after lifecycle acceptance and the signing decision, run
   `scripts/checksums.ps1` with its required `-ExpectedVersion`,
   `-LifecycleEvidenceDir` and `-SigningDecision` arguments. This is the sole
   route that may create canonical `release-assets/`.
5. Finalize release notes and verify `SHA256SUMS` plus
   `RELEASE-MANIFEST.json`. After the owner lifts HOLD, publish only the exact
   lifecycle-bound assets.

> Packaging, lifecycle validation, canonical staging and publication are separate gates. Raw packaging output is not ready to upload, and no publication occurs while HOLD remains in force.

## Pre-release checklist

- [ ] `pwsh scripts/local-ci.ps1 -AgentAutomation -SkipTauriBuild` is green as a fast precheck, and `scripts/run-qa-validation.ps1` has published a valid current-source `/3` receipt with its four exact companions for the final clean HEAD/tree; any packaging lane receives the same exact explicit `-WebView2InstallerPath`.
- [ ] Version is coherent across Cargo, Tauri, both package manifests and all relevant package-lock entries.
- [ ] Packaging self-tests and the exact worktree toolchain/native-binding preflight pass.
- [ ] Both `-PreflightOnly` commands pass for the explicit installer against `scripts/release-inputs/webview2-x64.json`; arbitrary cache candidates are never selected or accepted.
- [ ] Every artifact-producing build and signing phase runs in a reset, outbound-blocked release VM under a dedicated build account with no unrelated same-user processes; developer-host QA output is never promoted as compiler-proven release output.
- [ ] Both `PrepareSigning` runs use new directories, the same explicit public root and pinned WebView input, produce no installer, and their printed receipt SHA-256 values are recorded outside those directories. Each receipt contains its edition-labelled frontend snapshot and parent/helper stable PE-image digests; Connector also contains the exact CLI hash and stable PE-image digest.
- [ ] Owner Authenticode-signs each prepared parent/helper and the Connector CLI, generates a separate RSA-PSS identity manifest with that edition and receipt SHA-256, and keeps each receipt-bound verifier/MCP unchanged.
- [ ] Connector then Local `BundleSigned` runs under outbound blocking; each pre/post verifier proof has one stable receipt-bound release identity, temporarily restores only its matching locked frontend snapshot and restores the prior worktree `dist`, Connector alone stages MCP and the signed CLI, and each exact raw HOLD candidate path/hash is captured.
- [ ] From reset Windows Sandbox/VM images with WebView2 absent and outbound blocked, each edition shows the exact extracted SHA-256 pin, installs the runtime, installs Code Hangar and launches with the correct edition identity.
- [ ] Both editions installed on a **clean** Windows user and launched: Code Hangar shows offline analysis but no provider/MCP controls; Code Hangar AI Connector connects a real AI app (register → MCP round-trip → remove config).
- [ ] On a clean Windows user, exercise all four installer choices (neither / Markdown / context menu / both), confirm Default Apps remains user-controlled, and open both a known and unknown Markdown file/folder from Explorer. A known file must preview before its refresh completes; an unknown file must open directly in the Viewer; an unknown folder must still show Viewer/Automatic/Manual. Verify the Viewer adds nothing (no project, Recent, search result or scan appears, and Exit Viewer returns to the previous view), a Viewer folder lists one level of Markdown/text files, and in Code Hangar without the AI Connector a Viewer edit is reviewed, saved in place (a hard-linked copy and the download mark survive), kept as a previous version and undone. Verify Automatic shows and registers the detected root, Manual rejects a root that does not contain the target, then uninstall the owning edition and verify rebind/removal.
- [ ] Enable Start quietly with Windows, confirm a `--background` sign-in launch shows only the tray icon, confirm Close hides and tray Exit ends the process, and confirm uninstall removes only a Run value owned by that executable.
- [ ] Owner-certificate NSIS flow signs and verifies both each setup and its embedded installed uninstaller; signing only the outer setup is not accepted as a fully signed chain.
- [ ] Reset VMs verify Authenticode on setup, installed parent/helper, Connector CLI and uninstaller, verify `code-hangar` resolves only for Connector, then complete clean uninstall and prove only the owned user-PATH entry was removed. Any expressly approved unsigned outer path is accurately disclosed.
- [ ] The canonical lifecycle passed and was revalidated; only then `checksums.ps1` created fresh `release-assets/` with two installers, `SHA256SUMS` and `RELEASE-MANIFEST.json`.
- [ ] HOLD was explicitly lifted before any upload/publication, and release notes were finalized from `RELEASE_NOTES.md`.
