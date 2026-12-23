$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot
. (Join-Path $PSScriptRoot 'packaging-common.ps1')
$env:CARGO_NET_OFFLINE = 'true'
$env:npm_config_offline = 'true'
$buildToolchain = Get-CodeHangarReleaseToolchain -RepoRoot $repoRoot
$cargo = $buildToolchain.Cargo
[void](Get-CodeHangarGitContext -RepoRoot $repoRoot -GitExecutable $buildToolchain.Git)

& $cargo build --locked --offline -p code-hangar-mcp -p code-hangar-cli --release
if ($LASTEXITCODE -ne 0) {
  exit $LASTEXITCODE
}

$serverExe = Join-Path $repoRoot "target\release\code-hangar-mcp.exe"
$cliExe = Join-Path $repoRoot "target\release\code-hangar.exe"
if (-not (Test-Path $serverExe)) {
  throw "Connected-app server release artifact was not produced: $serverExe"
}
if (-not (Test-Path $cliExe)) {
  throw "Connector CLI release artifact was not produced: $cliExe"
}
Assert-FixedLocalPathChain -Path $serverExe -Label 'The connected-app server release artifact' -RequireExisting
Assert-FixedLocalPathChain -Path $cliExe -Label 'The Connector CLI release artifact' -RequireExisting
Write-Host "Connected-app server and broker-only CLI built with release toolchain contract $($buildToolchain.Evidence.contract_sha256)."
