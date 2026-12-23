[CmdletBinding()]
param(
  [string]$WebView2InstallerPath,
  [string]$RuntimeDirectory,
  [string]$BasicModelPackPath,
  [switch]$PreflightOnly,
  [switch]$PrepareSigning,
  [switch]$BundleSigned,
  [string]$ReleaseRootPublicBlobHex,
  [string]$SigningDirectory,
  [string]$JevLiveReceiptPath,
  [string]$ExpectedJevLiveReceiptSha256,
  [string]$ExpectedSigningReceiptSha256,
  [string]$SignedParentPath,
  [string]$SignedHelperPath,
  [string]$SignedCliPath,
  [string]$ReleaseManifestPath,
  [switch]$SelfTest
)

# Canonical CONNECTOR release wrapper. MCP is receipt-bound at PrepareSigning;
# only parent/helper/CLI bytes may change through the external Authenticode gate.
$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

. (Join-Path $PSScriptRoot "packaging-common.ps1")

$repoRoot = [System.IO.Path]::GetFullPath((Split-Path -Parent $PSScriptRoot))
Set-Location $repoRoot

Invoke-CodeHangarReleasePackaging `
  -Edition Connector `
  -RepoRoot $repoRoot `
  -WebView2InstallerPath $WebView2InstallerPath `
  -RuntimeDirectory $RuntimeDirectory `
  -BasicModelPackPath $BasicModelPackPath `
  -PreflightOnly:$PreflightOnly `
  -PrepareSigning:$PrepareSigning `
  -BundleSigned:$BundleSigned `
  -ReleaseRootPublicBlobHex $ReleaseRootPublicBlobHex `
  -SigningDirectory $SigningDirectory `
  -JevLiveReceiptPath $JevLiveReceiptPath `
  -ExpectedJevLiveReceiptSha256 $ExpectedJevLiveReceiptSha256 `
  -ExpectedSigningReceiptSha256 $ExpectedSigningReceiptSha256 `
  -SignedParentPath $SignedParentPath `
  -SignedHelperPath $SignedHelperPath `
  -SignedCliPath $SignedCliPath `
  -ReleaseManifestPath $ReleaseManifestPath `
  -SelfTest:$SelfTest
