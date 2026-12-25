# How the installers are built

This document is for someone who wants to reproduce the Code Hangar installers or audit how they are made. To build and run the app for development, use [CONTRIBUTING.md](../CONTRIBUTING.md) instead: it needs none of this.

There are two installers, one per edition:

| Edition | Script | Installer |
|---|---|---|
| Code Hangar | `scripts/package-local.ps1` | `Code Hangar_<version>_x64-setup.exe` |
| Code Hangar AI Connector | `scripts/package-connector.ps1` | `Code Hangar AI Connector_<version>_x64-setup.exe` |

Both scripts run the same code, in `scripts/packaging-common.ps1`. A plain `tauri build` can't produce an installer: the installer hook refuses to compile without the inputs these scripts generate.

## The order

1. **Check the inputs** (`-PreflightOnly`). Builds nothing.
2. **Prepare** (`-PrepareSigning`). Compiles the programs and puts them in a new folder, with a receipt that lists every one of them. Makes no installer.
3. **Sign**, outside these scripts, and write the release identity manifest (`scripts/new-release-identity-manifest.ps1`).
4. **Bundle** (`-BundleSigned`). Compiles nothing. Makes the installer from the prepared and signed files.
5. **Try the installers** in Windows Sandbox (`scripts/sandbox-lifecycle.ps1`).
6. **Write the release files** and their checksums (`scripts/checksums.ps1`).

The packaging scripts have no default action. Each run names exactly one mode. `-SelfTest` runs the scripts' own tests and needs no inputs.

## What you need

- Windows x64 and PowerShell 7.
- The tools in [CONTRIBUTING.md](../CONTRIBUTING.md): Node, Rust and the Tauri prerequisites. Also Strawberry Perl and the NASM assembler it brings (for the encrypted database), the Visual C++ Build Tools and a complete Windows SDK.
- npm and Cargo caches that already hold every locked package. Both are used offline.
- Tauri's own copy of NSIS 3.11, in `tauri\NSIS` under `%LOCALAPPDATA%`.
- The exact Microsoft WebView2 offline installer described in `scripts/release-inputs/webview2-x64.json`.
- An RSA key pair for the release identity, 3072 to 8192 bits. The private key stays out of the repository and the build folders. The public half is compiled into the programs.
- A code-signing certificate for the programs.
- For the AI Connector only, the receipt and log of one live Jev check of this commit, from `scripts/run-jev-live-smoke.ps1`. That check needs a Jev key, uses invented data, and starts from the receipt of a full test run (`scripts/run-qa-validation.ps1`).

Someone else's build differs from the published one: it has another root key and another certificate, so its hashes are different. The Connector's bundling step accepts only the certificate whose thumbprint is written in `scripts/packaging-common.ps1`; a build with your own certificate has to change that line. Nothing here claims byte-for-byte reproducible builds.

## Where to build

Both phases run from a clean clone of the public repository, at the commit that will be tagged, so the manifest names a commit anyone can look up. `checksums.ps1` refuses to stage release files from a repository whose `origin` is not the one in `Cargo.toml`.

Both phases also build inside the temporary folder of the console they run in, and the compiler writes that folder's path into the programs. Point it at a neutral folder first; a temporary folder inside a Windows account is refused, because the account's name would ship. Only the account that builds, Administrators and SYSTEM may write there:

```powershell
$neutralTemp = Join-Path $env:SystemDrive 'ch-release'
New-Item -ItemType Directory -Path $neutralTemp | Out-Null
icacls $neutralTemp /inheritance:r /grant:r "$($env:USERNAME):(OI)(CI)F" '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F'
$env:TEMP = $neutralTemp
$env:TMP = $neutralTemp
```

Before preparation hands over the files to sign, it reads every prepared program and the checked frontend and stops if the building account's name is in a path inside them. It does the same for the PC's name and for any other Windows account folder.

Keep that folder's path short: the bundled OpenSSL source has long file names.

Block outbound network access for the whole build at the operating system. The scripts set npm and Cargo offline, but they can't prove that every third-party tool stays offline.

## 1. Check the inputs

```powershell
$webView2 = 'X:\release-inputs\MicrosoftEdgeWebView2RuntimeInstallerX64.exe'
pwsh -NoProfile -File scripts/package-local.ps1 -PreflightOnly -WebView2InstallerPath $webView2
pwsh -NoProfile -File scripts/package-connector.ps1 -PreflightOnly -WebView2InstallerPath $webView2
```

This mode, and both build phases, refuse:

- **The WebView2 installer**, unless its name, length, SHA-256, file version, machine type, Microsoft signature and timestamp all match the tracked record. The path must be a plain local file, with no links on the way.
- **A version that differs** between Cargo, Tauri, the two `package.json` files and `package-lock.json`.
- **A Tauri, Vite or TypeScript** other than the locked version, and native Node modules whose SHA-256 isn't the recorded one.
- **NSIS**, unless its folder holds exactly the 442 expected files with the tree digest written in `scripts/packaging-common.ps1`.
- **An edition with the wrong programs**, a wrong product name, an updater or download setting, or an installer hook other than the generated one.

## 2. Prepare

Run the two editions one after the other. Each needs its own signing folder, which must not exist yet.

```powershell
$releaseRoot = (Get-Content -LiteralPath 'X:\release-inputs\release-root-public-blob.hex' -Raw).Trim()
$connectorPrep = 'X:\release-work\0.1.3-connector'
$localPrep = 'X:\release-work\0.1.3-local'
$jevLiveReceipt = '<path of jev-live-receipt.json, with jev-live-smoke.log beside it>'
$jevLiveReceiptSha256 = '<64-hex SHA-256 recorded when the live check ran>'

pwsh -NoProfile -File scripts/package-connector.ps1 -PrepareSigning `
  -WebView2InstallerPath $webView2 -ReleaseRootPublicBlobHex $releaseRoot `
  -SigningDirectory $connectorPrep -JevLiveReceiptPath $jevLiveReceipt `
  -ExpectedJevLiveReceiptSha256 $jevLiveReceiptSha256
pwsh -NoProfile -File scripts/package-local.ps1 -PrepareSigning `
  -WebView2InstallerPath $webView2 -ReleaseRootPublicBlobHex $releaseRoot `
  -SigningDirectory $localPrep
```

Both build phases start the same way:

1. Take a lock, so only one packaging run uses this checkout.
2. Refuse environment variables that could change the result, such as `RUSTFLAGS`, `NODE_OPTIONS`, `CC`, `LINK` or any `TAURI_*`, and any Cargo configuration file in effect.
3. Hash the tools (Git, Node, Cargo, rustc, Perl, NASM, PowerShell) and hold them open. Node must have a valid signature.
4. Require a clean commit, copy exactly that commit into the temporary folder, and check every file against its Git object.
5. Install the npm packages offline, without their install scripts.
6. Hash and hold the npm packages, the Cargo sources, the Rust toolchain, the C++ tools, the Windows SDK and NSIS. Child programs get a cleared environment.

At the end, all of it is checked again and the copy is removed.

Preparation then compiles with `--locked --offline`:

- the desktop program, with the feature `mutation` or `agent_automation`;
- `code-hangar-elevated.exe` and `code-hangar-release-verify.exe`;
- for the Connector, `code-hangar-mcp.exe` and `code-hangar.exe`.

It refuses a changed `Cargo.lock`, a page built for the other edition, and a program that carries the builder's name. The signing folder then holds those programs, the built page (`frontend-dist`) and `code-hangar-signing-receipt.json`. The receipt records the edition, the version, the commit, the public root key, the tools and the hash of every prepared file. For the files to be signed it also records a hash that leaves out only the signature, so signing is the only change bundling accepts.

The script prints the receipt's SHA-256. **Write it down outside the signing folder.** The next steps need it, and it is what stops someone from swapping the receipt and the files together.

## 3. Sign

Sign these files in place, in the signing folder:

- `code-hangar-desktop.exe` and `code-hangar-elevated.exe`;
- for the Connector, also `code-hangar.exe`.

Leave `code-hangar-release-verify.exe` and `code-hangar-mcp.exe` exactly as they are. Then write the release identity manifest, once per edition:

```powershell
$connectorReceiptSha = '<64-hex SHA-256 printed by Connector PrepareSigning>'
$localReceiptSha = '<64-hex SHA-256 printed by Local PrepareSigning>'

pwsh -NoProfile -File scripts/new-release-identity-manifest.ps1 `
  -ParentPath "$connectorPrep\code-hangar-desktop.exe" `
  -HelperPath "$connectorPrep\code-hangar-elevated.exe" `
  -PrivateKeyPath 'X:\offline-key\release-root-private.pem' `
  -ExpectedPublicBlobHex $releaseRoot `
  -Edition Connector -SigningReceiptSha256 $connectorReceiptSha `
  -OutputPath "$connectorPrep\code-hangar-release-manifest.json"
```

The script checks that the private key matches the public one, hashes the two signed programs and signs the result (RSA-PSS with SHA-256). The manifest is tied to the edition and to that receipt, so one made for another edition or another preparation is refused. The script signs no program and uses no network.

The manifest is what the installed app relies on. Before the desktop program starts the elevated helper, each checks the other against it: the signature must come from the public key compiled in, and the names and SHA-256 must match. The Windows signature on these two is only observed. A missing, self-signed or untrusted one is accepted; one that doesn't match the file, or whose certificate is distrusted or revoked, is refused.

## 4. Bundle

```powershell
pwsh -NoProfile -File scripts/package-connector.ps1 -BundleSigned `
  -WebView2InstallerPath $webView2 -ReleaseRootPublicBlobHex $releaseRoot `
  -SigningDirectory $connectorPrep -ExpectedSigningReceiptSha256 $connectorReceiptSha `
  -SignedParentPath "$connectorPrep\code-hangar-desktop.exe" `
  -SignedHelperPath "$connectorPrep\code-hangar-elevated.exe" `
  -SignedCliPath "$connectorPrep\code-hangar.exe" `
  -ReleaseManifestPath "$connectorPrep\code-hangar-release-manifest.json"
```

For Code Hangar, use `scripts/package-local.ps1` with its own folder, receipt hash and files, and leave out `-SignedCliPath`.

Bundling refuses:

- a receipt whose SHA-256 isn't the one you wrote down;
- another edition, version, commit, root key, `Cargo.lock` or set of tools than the receipt names;
- a program that changed in anything but its signature, or that wasn't signed;
- a verifier, MCP server or page that changed at all;
- a Connector `code-hangar.exe` without a valid signature from the pinned certificate;
- a manifest that `code-hangar-release-verify.exe` doesn't accept. It runs before and after bundling.

Then `tauri bundle` runs without signing, the inputs are hashed again, and exactly one new installer with the expected name must exist. The script copies it to `target\release\bundle\nsis` and prints its SHA-256.

The installer itself and its uninstaller aren't signed, and the script checks that the installer isn't. Signing the installer later doesn't sign the uninstaller inside it.

## 5. Try the installers

`scripts/sandbox-lifecycle.ps1` installs and removes the exact installers in Windows Sandbox, with networking off. It takes the earlier Code Hangar installer to upgrade from, the two new installers, and a small catalog checker built for each version (`crates/hangar-api/examples/acceptance_catalog.rs`), each with its expected SHA-256.

It installs and uninstalls Code Hangar on a clean system, upgrades from the earlier version, adds the Connector beside it, repairs it, removes each edition while the other stays, and reinstalls. It fails if the encrypted project list or its key is lost or changed, if a program is missing or has the wrong version, if a process stays behind, or if any input changed. The evidence goes into a new folder under `.local\acceptance`, with a `lifecycle-manifest.json` that names the commit and every hash. `-ValidateOnly` checks that evidence again without running anything.

## 6. Write the release files

```powershell
pwsh -NoProfile -File scripts/checksums.ps1 -ExpectedVersion <version> `
  -LifecycleEvidenceDir <evidence folder> -SigningDecision Unsigned
```

`-SigningDecision` says whether the installers themselves are signed, and must match what Windows reports for them.

This is the only script that creates `target\release\bundle\nsis\release-assets`. It refuses an existing folder, uncommitted changes, versions that differ, a repository whose `origin` isn't the public one, and Sandbox evidence that failed or belongs to another commit or other installers. It writes:

- the two installers, with hyphens instead of spaces in their names;
- `SHA256SUMS`, which `sha256sum -c` reads;
- `RELEASE-MANIFEST.json`, with the commit, the version, and each installer's size, SHA-256 and signature state.

It signs and uploads nothing.

## Check a published installer

Compare its SHA-256 with the line in `SHA256SUMS`:

```powershell
Get-FileHash .\Code-Hangar_<version>_x64-setup.exe -Algorithm SHA256
```

`RELEASE-MANIFEST.json` names the commit it was built from. This shows that the file is the one that was published. It doesn't prove, on its own, that the file came from that commit.

## What the installer does

- It installs for the current Windows account only.
- If this PC has no WebView2 application folder, it takes the runtime from inside the installer, checks its SHA-256 and installs it. If that fails, it stops before Code Hangar is installed. It downloads nothing.
- It asks whether to add Code Hangar to **Open with** for Markdown files and to File Explorer's menu. Both answers start at No on a new install. It never changes the default app.
- The Connector's installer adds its own folder to the account's `PATH`.
- Uninstalling removes only what belongs to that edition. Project files stay. The choice to delete application data is ignored while the other edition is installed, and never covers the Viewer's old copies and drafts.

## What this doesn't protect against

Another program running under the building account could interfere between checks. Build in a clean Windows, with an account used only for that. The checks also trust Windows, the hardware, and whoever holds the two private keys.
