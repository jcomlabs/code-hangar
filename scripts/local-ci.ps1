param(
  [string]$WebView2InstallerPath,
  [switch]$SkipTauriBuild,
  [switch]$CoreOnly,
  [switch]$AgentAutomation,
  # Perf gate, STAGE 1 (non-blocking): time each step and, on a green run, write a machine-local
  # baseline to .local/perf-baseline.json (gitignored - never committed). Default off, so normal
  # CI behavior is unchanged.
  [switch]$Measure,
  # Perf gate, STAGE 2 (blocking): time each step and compare against the machine-local baseline,
  # failing the run on a GROSS regression only (generous tolerance, so normal build-cache / machine-
  # load variance never trips it - it catches a catastrophic slowdown, not noise). It requires a
  # pre-existing compatible baseline and never writes one. Refresh deliberately with -Measure.
  [switch]$PerfGate,
  # Official acceptance can require that the pre-existing baseline was measured on this exact
  # commit/tree. This is deliberately separate from the normal cross-commit regression workflow.
  [switch]$PerfRequireCurrentSource
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest
$script:StepTimings = @()
$script:PerfMachineName = [Environment]::MachineName

. (Join-Path $PSScriptRoot "packaging-common.ps1")

$repoRoot = [System.IO.Path]::GetFullPath((Split-Path -Parent $PSScriptRoot))
Set-Location $repoRoot

if ($CoreOnly -and $AgentAutomation) {
  throw "-CoreOnly and -AgentAutomation are mutually exclusive."
}
if ($Measure -and $PerfGate) {
  throw "-Measure and -PerfGate are mutually exclusive. Record a baseline in a separate green run."
}
if ($PerfRequireCurrentSource -and -not $PerfGate) {
  throw "-PerfRequireCurrentSource is valid only with -PerfGate."
}
if (Test-Path Env:\CODE_HANGAR_CLI_QA_IDENTIFIER) {
  throw 'CODE_HANGAR_CLI_QA_IDENTIFIER is a compile-time QA input and must be absent from the local-CI parent environment.'
}
if (-not $SkipTauriBuild -and -not $CoreOnly -and [string]::IsNullOrWhiteSpace($WebView2InstallerPath)) {
  throw "-WebView2InstallerPath is required whenever local CI will package a Tauri installer."
}

Assert-PackagingEnvironmentOverrides

function Initialize-OfflineCiEnvironment {
  Assert-FixedLocalPathChain -Path $repoRoot -Label "The CI worktree" -RequireExisting
  $repoTarget = [System.IO.Path]::GetFullPath((Join-Path $repoRoot "target")).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  if (-not [string]::IsNullOrWhiteSpace($env:CARGO_BUILD_TARGET)) {
    throw "CARGO_BUILD_TARGET changes Cargo's output layout and is refused by local CI. Clear it and retry."
  }
  if (-not [string]::IsNullOrWhiteSpace($env:CARGO_TARGET_DIR)) {
    $requested = $env:CARGO_TARGET_DIR
    if (-not [System.IO.Path]::IsPathRooted($requested)) {
      $requested = Join-Path $repoRoot $requested
    }
    $requested = [System.IO.Path]::GetFullPath($requested).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
    if (-not $requested.Equals($repoTarget, [System.StringComparison]::OrdinalIgnoreCase)) {
      throw "CARGO_TARGET_DIR must be this worktree's target directory ($repoTarget), not $requested."
    }
  }
  Assert-FixedLocalPathChain -Path $repoTarget -Label "The worktree target path"
  $env:CARGO_TARGET_DIR = $repoTarget
  $env:CARGO_NET_OFFLINE = "true"
  $env:npm_config_offline = "true"
}

Initialize-OfflineCiEnvironment

$script:CodeHangarCiToolchain = Get-CodeHangarReleaseToolchain -RepoRoot $repoRoot
$cargo = $script:CodeHangarCiToolchain.Cargo
$node = $script:CodeHangarCiToolchain.Node
$gitExecutable = $script:CodeHangarCiToolchain.Git
$pwsh = Resolve-CodeHangarReleaseExecutable -Name 'pwsh' -RepoRoot $repoRoot -RequireAuthenticode
$npmCli = Join-Path ([System.IO.Path]::GetDirectoryName($node)) 'node_modules\npm\bin\npm-cli.js'
Assert-FixedLocalPathChain -Path $npmCli -Label 'The npm CLI entry point' -RequireExisting
if (Test-CodeHangarPathInside -Parent $repoRoot -Child $npmCli) {
  throw 'The npm CLI entry point resolves inside the CI worktree.'
}
$script:PerfPwshSha256 = (Get-FileHash -LiteralPath $pwsh -Algorithm SHA256).Hash.ToLowerInvariant()
$script:PerfNpmCliSha256 = (Get-FileHash -LiteralPath $npmCli -Algorithm SHA256).Hash.ToLowerInvariant()
$script:PerfWebView2Sha256 = 'not-applicable'
if (-not $SkipTauriBuild -and -not $CoreOnly) {
  if (-not [IO.Path]::IsPathFullyQualified($WebView2InstallerPath)) {
    throw '-WebView2InstallerPath must be an absolute path.'
  }
  $WebView2InstallerPath = [IO.Path]::GetFullPath($WebView2InstallerPath)
  Assert-FixedLocalPathChain -Path $WebView2InstallerPath -Label 'The pinned WebView2 installer' -RequireExisting
  $webViewItem = Get-Item -LiteralPath $WebView2InstallerPath -Force
  if ($webViewItem.PSIsContainer -or (($webViewItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw 'The pinned WebView2 installer must be one plain, non-reparse file.'
  }
  $script:PerfWebView2Sha256 = (Get-FileHash -LiteralPath $WebView2InstallerPath -Algorithm SHA256).Hash.ToLowerInvariant()
}
[void](Get-CodeHangarGitContext -RepoRoot $repoRoot -GitExecutable $gitExecutable)
$headResult = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $gitExecutable -Arguments @('rev-parse', 'HEAD')
$treeResult = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $gitExecutable -Arguments @('show', '-s', '--format=%T', 'HEAD')
$script:CurrentSourceHead = $headResult.Stdout.Trim().ToLowerInvariant()
$script:CurrentSourceTree = $treeResult.Stdout.Trim().ToLowerInvariant()
if ($headResult.ExitCode -ne 0 -or $script:CurrentSourceHead -notmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
    $treeResult.ExitCode -ne 0 -or $script:CurrentSourceTree -notmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$') {
  throw 'Local CI could not bind performance evidence to the current Git commit and tree.'
}

function Run-Step {
  param(
    [Parameter(Mandatory = $true)]
    [string]$Label,
    [Parameter(Mandatory = $true)]
    [scriptblock]$Command
  )

  Write-Host ""
  Write-Host "==> $Label" -ForegroundColor Cyan
  $stepClock = [Diagnostics.Stopwatch]::StartNew()
  & $Command
  $exit = $LASTEXITCODE
  $stepClock.Stop()
  if ($Measure -or $PerfGate) {
    $elapsedMs = [long]$stepClock.ElapsedMilliseconds
    $script:StepTimings += [pscustomobject]@{ name = $Label; elapsedMs = $elapsedMs }
    Write-Host ("    {0} ms" -f $elapsedMs) -ForegroundColor DarkGray
  }
  if ($exit -ne 0) {
    throw "$Label failed with exit code $exit"
  }
}

function Invoke-QaIdentifierCargo {
  param([Parameter(Mandatory = $true)][string[]]$Arguments)

  if (Test-Path Env:\CODE_HANGAR_CLI_QA_IDENTIFIER) {
    throw 'The QA-identifier Cargo lane refuses a pre-existing compile-time identifier.'
  }
  try {
    $env:CODE_HANGAR_CLI_QA_IDENTIFIER = 'local.codehangar.qa-local-ci-binding'
    & $cargo @Arguments
    if ($LASTEXITCODE -ne 0) {
      throw "The QA-identifier Cargo lane failed with exit code $LASTEXITCODE."
    }
  } finally {
    Remove-Item Env:\CODE_HANGAR_CLI_QA_IDENTIFIER -ErrorAction SilentlyContinue
  }
}

# Pure regression check (no I/O), so the gate logic stays testable. A step is a regression only when
# it is BOTH more than $Tolerance x its baseline AND grew by more than $FloorMs ms - the floor keeps
# noise on fast steps (50 ms -> 150 ms) from ever tripping the gate; only slow steps that blow up do.
function Get-PerfRegressions {
  param(
    [Parameter(Mandatory = $true)] $BaselineSteps,
    [Parameter(Mandatory = $true)] $CurrentSteps,
    [double]$Tolerance = 2.0,
    [int]$FloorMs = 5000
  )
  $regressions = @()
  foreach ($step in $CurrentSteps) {
    $base = $BaselineSteps | Where-Object { $_.name -eq $step.name } | Select-Object -First 1
    if ($null -eq $base) { continue }
    if ($step.elapsedMs -gt ($base.elapsedMs * $Tolerance) -and ($step.elapsedMs - $base.elapsedMs) -gt $FloorMs) {
      $regressions += [pscustomobject]@{ name = $step.name; baselineMs = [int]$base.elapsedMs; nowMs = [int]$step.elapsedMs }
    }
  }
  return $regressions
}

function New-PerfConfiguration {
  param(
    [bool]$CoreOnlyValue,
    [bool]$AgentAutomationValue,
    [bool]$SkipTauriBuildValue,
    [Parameter(Mandatory = $true)][string]$ToolchainContractSha256,
    [Parameter(Mandatory = $true)][string]$PwshSha256,
    [Parameter(Mandatory = $true)][string]$NpmCliSha256,
    [Parameter(Mandatory = $true)][string]$WebView2InstallerSha256
  )
  if ($ToolchainContractSha256 -cnotmatch '^[0-9a-f]{64}$' -or
      $PwshSha256 -cnotmatch '^[0-9a-f]{64}$' -or
      $NpmCliSha256 -cnotmatch '^[0-9a-f]{64}$' -or
      $WebView2InstallerSha256 -cnotmatch '^(?:[0-9a-f]{64}|not-applicable)$') {
    throw 'The performance configuration requires exact lowercase tool and packaging-input hashes.'
  }
  $edition = if ($SkipTauriBuildValue -or $CoreOnlyValue) {
    'none'
  } elseif ($AgentAutomationValue) {
    'Connector'
  } else {
    'Local'
  }
  return [pscustomobject]@{
    coreOnly = $CoreOnlyValue
    agentAutomation = $AgentAutomationValue
    skipTauriBuild = $SkipTauriBuildValue
    packagingEdition = $edition
    toolchainContractSha256 = $ToolchainContractSha256
    pwshSha256 = $PwshSha256
    npmCliSha256 = $NpmCliSha256
    webView2InstallerSha256 = $WebView2InstallerSha256
  }
}

function Test-PerfIntegerValue {
  param($Value)
  return (
    $Value -is [byte] -or $Value -is [sbyte] -or
    $Value -is [int16] -or $Value -is [uint16] -or
    $Value -is [int32] -or $Value -is [uint32] -or
    $Value -is [int64] -or $Value -is [uint64]
  )
}

function Assert-PerfSourceState {
  param(
    [Parameter(Mandatory = $true)][int]$StatusExitCode,
    [AllowEmptyString()][string]$PorcelainStatus
  )
  if ($StatusExitCode -ne 0) {
    throw 'Performance evidence could not verify the Git worktree state.'
  }
  if (-not [string]::IsNullOrWhiteSpace($PorcelainStatus)) {
    throw 'Performance evidence requires a clean tracked and untracked source worktree.'
  }
}

function Assert-PerfBaselineObject {
  param(
    [Parameter(Mandatory = $true)]$Baseline,
    [Parameter(Mandatory = $true)][string]$ExpectedMachine,
    [Parameter(Mandatory = $true)]$ExpectedConfiguration,
    [Parameter(Mandatory = $true)][string]$CurrentSourceHead,
    [Parameter(Mandatory = $true)][string]$CurrentSourceTree,
    [switch]$RequireCurrentSource
  )

  $rootFields = @($Baseline.PSObject.Properties.Name)
  $expectedRootFields = @('schema', 'recordedAt', 'machine', 'sourceHead', 'sourceTree', 'totalMs', 'configuration', 'steps')
  if (@(Compare-Object -ReferenceObject $expectedRootFields -DifferenceObject $rootFields -CaseSensitive).Count -ne 0 -or
      [string]$Baseline.schema -cne 'codehangar/perf-baseline/2') {
    throw 'Perf gate baseline has an unsupported or unexpected root schema.'
  }
  if ([string]::IsNullOrWhiteSpace([string]$Baseline.recordedAt)) {
    throw 'Perf gate baseline has no recordedAt timestamp.'
  }
  try { [void][DateTimeOffset]::Parse([string]$Baseline.recordedAt, [Globalization.CultureInfo]::InvariantCulture) } catch {
    throw 'Perf gate baseline recordedAt is not a valid timestamp.'
  }
  if ([string]$Baseline.machine -cne $ExpectedMachine) {
    throw "Perf gate baseline is for a different machine. Record one explicitly on this machine with -Measure."
  }
  if ([string]$Baseline.sourceHead -notmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
      [string]$Baseline.sourceTree -notmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$') {
    throw 'Perf gate baseline has invalid source provenance.'
  }
  if ($RequireCurrentSource -and
      ([string]$Baseline.sourceHead -cne $CurrentSourceHead -or
       [string]$Baseline.sourceTree -cne $CurrentSourceTree)) {
    throw 'Perf gate baseline is not bound to the current commit and tree. Run a separate green -Measure pass first.'
  }

  $configurationFields = @($Baseline.configuration.PSObject.Properties.Name)
  $expectedConfigurationFields = @(
    'coreOnly', 'agentAutomation', 'skipTauriBuild', 'packagingEdition',
    'toolchainContractSha256', 'pwshSha256', 'npmCliSha256', 'webView2InstallerSha256'
  )
  if (@(Compare-Object -ReferenceObject $expectedConfigurationFields -DifferenceObject $configurationFields -CaseSensitive).Count -ne 0) {
    throw 'Perf gate baseline configuration has an unexpected shape.'
  }
  foreach ($field in @('coreOnly', 'agentAutomation', 'skipTauriBuild')) {
    if ($Baseline.configuration.$field -isnot [bool] -or
        $Baseline.configuration.$field -ne $ExpectedConfiguration.$field) {
      throw "Perf gate baseline configuration does not match '$field'. Run -Measure with the same CI switches."
    }
  }
  if ([string]$Baseline.configuration.packagingEdition -cne [string]$ExpectedConfiguration.packagingEdition) {
    throw 'Perf gate baseline packaging edition does not match this run.'
  }
  if ([string]$Baseline.configuration.toolchainContractSha256 -cnotmatch '^[0-9a-f]{64}$' -or
      [string]$Baseline.configuration.toolchainContractSha256 -cne [string]$ExpectedConfiguration.toolchainContractSha256) {
    throw 'Perf gate baseline release-toolchain contract does not match this run.'
  }
  foreach ($field in @('pwshSha256', 'npmCliSha256')) {
    if ([string]$Baseline.configuration.$field -cnotmatch '^[0-9a-f]{64}$' -or
        [string]$Baseline.configuration.$field -cne [string]$ExpectedConfiguration.$field) {
      throw "Perf gate baseline $field does not match this run."
    }
  }
  if ([string]$Baseline.configuration.webView2InstallerSha256 -cnotmatch '^(?:[0-9a-f]{64}|not-applicable)$' -or
      [string]$Baseline.configuration.webView2InstallerSha256 -cne [string]$ExpectedConfiguration.webView2InstallerSha256) {
    throw 'Perf gate baseline WebView2 installer hash does not match this run.'
  }

  if (-not (Test-PerfIntegerValue $Baseline.totalMs) -or
      [long]$Baseline.totalMs -le 0 -or [long]$Baseline.totalMs -gt 86400000) {
    throw 'Perf gate baseline totalMs must be a positive integer no greater than 24 hours.'
  }
  $steps = @($Baseline.steps)
  if ($steps.Count -eq 0) {
    throw 'Perf gate baseline contains no timed steps.'
  }
  $seenNames = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  [long]$stepTotal = 0
  foreach ($step in $steps) {
    $stepFields = @($step.PSObject.Properties.Name)
    if (@(Compare-Object -ReferenceObject @('name', 'elapsedMs') -DifferenceObject $stepFields -CaseSensitive).Count -ne 0 -or
        [string]::IsNullOrWhiteSpace([string]$step.name) -or
        -not $seenNames.Add([string]$step.name) -or
        -not (Test-PerfIntegerValue $step.elapsedMs) -or
        [long]$step.elapsedMs -lt 0 -or [long]$step.elapsedMs -gt 86400000) {
      throw 'Perf gate baseline has an invalid, duplicate or malformed step.'
    }
    $stepTotal += [long]$step.elapsedMs
  }
  if ($stepTotal -ne [long]$Baseline.totalMs) {
    throw 'Perf gate baseline totalMs does not equal the sum of its steps.'
  }
  return $Baseline
}

function Read-PerfBaseline {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$ExpectedMachine,
    [Parameter(Mandatory = $true)]$ExpectedConfiguration,
    [Parameter(Mandatory = $true)][string]$CurrentSourceHead,
    [Parameter(Mandatory = $true)][string]$CurrentSourceTree,
    [switch]$RequireCurrentSource
  )
  if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
    throw 'Perf gate requires a pre-existing baseline. Run a separate green pass with -Measure first.'
  }
  Assert-FixedLocalPathChain -Path $Path -Label 'The performance baseline' -RequireExisting
  $item = Get-Item -LiteralPath $Path -Force
  if ($item.PSIsContainer -or
      (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) -or
      $item.Length -le 0 -or $item.Length -gt 1MB) {
    throw 'Perf gate baseline must be one nonempty plain file no larger than 1 MiB.'
  }
  try {
    $stream = [IO.FileStream]::new(
      $item.FullName,
      [IO.FileMode]::Open,
      [IO.FileAccess]::Read,
      [IO.FileShare]::Read)
    try {
      if ($stream.Length -le 0 -or $stream.Length -gt 1MB) {
        throw 'Perf gate baseline changed to an invalid length while it was opened.'
      }
      $bytes = [byte[]]::new([int]$stream.Length)
      $offset = 0
      while ($offset -lt $bytes.Length) {
        $read = $stream.Read($bytes, $offset, $bytes.Length - $offset)
        if ($read -le 0) { throw 'Perf gate baseline ended before its declared length.' }
        $offset += $read
      }
    } finally {
      $stream.Dispose()
    }
    $text = [Text.UTF8Encoding]::new($false, $true).GetString($bytes)
    $baseline = $text | ConvertFrom-Json
  } catch {
    throw 'Perf gate baseline is not valid UTF-8 JSON.'
  }
  $validated = Assert-PerfBaselineObject `
    -Baseline $baseline `
    -ExpectedMachine $ExpectedMachine `
    -ExpectedConfiguration $ExpectedConfiguration `
    -CurrentSourceHead $CurrentSourceHead `
    -CurrentSourceTree $CurrentSourceTree `
    -RequireCurrentSource:$RequireCurrentSource
  $sha256 = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
  return [pscustomobject]@{
    baseline = $validated
    sha256 = $sha256
  }
}

function Assert-PerfStepCoverage {
  param(
    [Parameter(Mandatory = $true)]$BaselineSteps,
    [Parameter(Mandatory = $true)]$CurrentSteps
  )
  $baselineNames = @($BaselineSteps | ForEach-Object { [string]$_.name })
  $currentNames = @($CurrentSteps | ForEach-Object { [string]$_.name })
  if ($baselineNames.Count -ne $currentNames.Count) {
    throw 'Perf gate step set differs from the baseline. Run -Measure with the same CI switches.'
  }
  for ($index = 0; $index -lt $baselineNames.Count; $index++) {
    if ($baselineNames[$index] -cne $currentNames[$index]) {
      throw 'Perf gate step order or identity differs from the baseline. Run -Measure with the same CI switches.'
    }
  }
}

function Assert-PerfCurrentTimings {
  param([Parameter(Mandatory = $true)]$CurrentSteps)
  $steps = @($CurrentSteps)
  if ($steps.Count -eq 0) {
    throw 'Perf gate recorded no current timed steps.'
  }
  $seenNames = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  [long]$total = 0
  foreach ($step in $steps) {
    if ([string]::IsNullOrWhiteSpace([string]$step.name) -or
        -not $seenNames.Add([string]$step.name) -or
        -not (Test-PerfIntegerValue $step.elapsedMs) -or
        [long]$step.elapsedMs -lt 0 -or [long]$step.elapsedMs -gt 86400000) {
      throw 'Perf gate recorded an invalid, duplicate or non-monotonic current timing.'
    }
    $total += [long]$step.elapsedMs
  }
  if ($total -le 0 -or $total -gt 86400000) {
    throw 'Perf gate current total must be positive and no greater than 24 hours.'
  }
  return $total
}

function Assert-PerfToolchainContract {
  param(
    [Parameter(Mandatory = $true)][string]$ExpectedSha256,
    [Parameter(Mandatory = $true)][string]$ActualSha256
  )
  if ($ExpectedSha256 -cnotmatch '^[0-9a-f]{64}$' -or
      $ActualSha256 -cnotmatch '^[0-9a-f]{64}$' -or
      $ActualSha256 -cne $ExpectedSha256) {
    throw 'The release toolchain changed during the performance run.'
  }
}

function Assert-PerfFileHash {
  param(
    [Parameter(Mandatory = $true)][string]$ExpectedSha256,
    [Parameter(Mandatory = $true)][string]$ActualSha256,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ($ExpectedSha256 -cnotmatch '^[0-9a-f]{64}$' -or
      $ActualSha256 -cnotmatch '^[0-9a-f]{64}$' -or
      $ActualSha256 -cne $ExpectedSha256) {
    throw "$Label changed during the performance run."
  }
}

# Write the machine-local baseline from a deliberately measured green run. PerfGate never calls this.
function Write-PerfBaseline {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)]$Configuration
  )
  $baseline = [pscustomobject]@{
    schema      = 'codehangar/perf-baseline/2'
    recordedAt = (Get-Date).ToString("o")
    machine    = $script:PerfMachineName
    sourceHead = $script:CurrentSourceHead
    sourceTree = $script:CurrentSourceTree
    totalMs    = [long](($script:StepTimings | Measure-Object -Property elapsedMs -Sum).Sum)
    configuration = $Configuration
    steps      = $script:StepTimings
  }
  [void](Assert-PerfBaselineObject `
    -Baseline $baseline `
    -ExpectedMachine $script:PerfMachineName `
    -ExpectedConfiguration $Configuration `
    -CurrentSourceHead $script:CurrentSourceHead `
    -CurrentSourceTree $script:CurrentSourceTree `
    -RequireCurrentSource)
  $json = ($baseline | ConvertTo-Json -Depth 6) + "`n"
  $parent = Split-Path -Parent $Path
  Assert-FixedLocalPathChain -Path $parent -Label 'The performance baseline directory' -RequireExisting
  $replaceExisting = Test-Path -LiteralPath $Path
  if ($replaceExisting) {
    Assert-FixedLocalPathChain -Path $Path -Label 'The previous performance baseline' -RequireExisting
    $existing = Get-Item -LiteralPath $Path -Force
    if ($existing.PSIsContainer -or (($existing.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0)) {
      throw 'The previous performance baseline is not a plain file.'
    }
  }
  $temporaryPath = Join-Path $parent ('.perf-baseline-' + [guid]::NewGuid().ToString('N') + '.tmp')
  $bytes = [Text.UTF8Encoding]::new($false).GetBytes($json)
  $stream = [IO.FileStream]::new(
    $temporaryPath,
    [IO.FileMode]::CreateNew,
    [IO.FileAccess]::Write,
    [IO.FileShare]::None)
  try {
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Flush($true)
  } finally {
    $stream.Dispose()
  }
  try {
    [IO.File]::Move($temporaryPath, $Path, $true)
  } finally {
    if (Test-Path -LiteralPath $temporaryPath) {
      [IO.File]::Delete($temporaryPath)
    }
  }
  return $baseline
}

# The connected-AI-app runtime crates link hangar-api with agent_automation (the
# server cannot function without authenticated dispatch). The broker-only CLI is
# also a Connector artifact. None may be pulled into the core/mutation feature
# lanes, or those lanes would stop proving core/Local isolation. They are excluded
# here and covered by their own lane below; Local/core isolation is separately guaranteed by
# check-no-outbound-deps.mjs (a targeted cargo-tree over code-hangar-desktop).
$connectedAppCrates = @(
  "--exclude", "hangar-mcp",
  "--exclude", "code-hangar-mcp",
  "--exclude", "hangar-appconfig",
  "--exclude", "code-hangar-cli"
)

$perfConfiguration = New-PerfConfiguration `
  -CoreOnlyValue ([bool]$CoreOnly) `
  -AgentAutomationValue ([bool]$AgentAutomation) `
  -SkipTauriBuildValue ([bool]$SkipTauriBuild) `
  -ToolchainContractSha256 ([string]$script:CodeHangarCiToolchain.Evidence.contract_sha256) `
  -PwshSha256 $script:PerfPwshSha256 `
  -NpmCliSha256 $script:PerfNpmCliSha256 `
  -WebView2InstallerSha256 $script:PerfWebView2Sha256
$localDir = Join-Path $repoRoot '.local'
$perfBaselinePath = Join-Path $localDir 'perf-baseline.json'
$perfBaseline = $null
$perfBaselineSha256 = $null
if ($Measure -or $PerfRequireCurrentSource) {
  $statusResult = Invoke-CodeHangarGit `
    -RepoRoot $repoRoot `
    -GitExecutable $gitExecutable `
    -Arguments @('status', '--porcelain=v1', '--untracked-files=all')
  Assert-PerfSourceState -StatusExitCode $statusResult.ExitCode -PorcelainStatus $statusResult.Stdout
}
if ($PerfGate) {
  $perfBaselineEvidence = Read-PerfBaseline `
    -Path $perfBaselinePath `
    -ExpectedMachine $script:PerfMachineName `
    -ExpectedConfiguration $perfConfiguration `
    -CurrentSourceHead $script:CurrentSourceHead `
    -CurrentSourceTree $script:CurrentSourceTree `
    -RequireCurrentSource:$PerfRequireCurrentSource
  $perfBaseline = $perfBaselineEvidence.baseline
  $perfBaselineSha256 = $perfBaselineEvidence.sha256
}

Run-Step "Local CI performance gate self-tests" { & $pwsh -NoProfile -File scripts/local-ci-perf.test.ps1 }
Run-Step "Fixed local path-chain self-tests" { & $pwsh -NoProfile -File scripts/fixed-local-path-chain.test.ps1 }
Run-Step "Custody verification self-tests" { & $pwsh -NoProfile -File scripts/custody-verification.test.ps1 }
Run-Step "Acceptance executed-test evidence self-tests" { & $pwsh -NoProfile -File scripts/acceptance-test-evidence.test.ps1 }
Run-Step "Release Git process-boundary self-test" { & $pwsh -NoProfile -File scripts/test-release-git-boundary.ps1 -SelfTest }
Run-Step "QA exact-source custody self-test" { & $pwsh -NoProfile -File scripts/test-qa-source-custody.ps1 -SelfTest }
Run-Step "Local packaging deterministic self-tests" { & $pwsh -NoProfile -File scripts/package-local.ps1 -SelfTest }
Run-Step "Connector packaging deterministic self-tests" { & $pwsh -NoProfile -File scripts/package-connector.ps1 -SelfTest }
Run-Step "QA pair builder structural self-test" { & $pwsh -NoProfile -File scripts/build-qa-pair.ps1 -SelfTest }
Run-Step "Owner CLI acceptance helper self-test" { & $pwsh -NoProfile -File scripts/owner-cli-acceptance.selftest.ps1 }
Run-Step "QA failure diagnostic self-test" { & $pwsh -NoProfile -File scripts/qa-failure-diagnostic.test.ps1 }
Run-Step "worktree JavaScript toolchain preflight" {
  Invoke-CheckedExternalCommand -FilePath $node -Arguments @((Join-Path $PSScriptRoot 'packaging-preflight.mjs'), '--toolchain') `
    -ReadOnlyNodePreflight -FailureLabel 'The read-only worktree JavaScript toolchain preflight'
}
Run-Step "npm run check" { & $node $npmCli run check }
Run-Step "frontend Local edition isolation" { & $node $npmCli --workspace apps/desktop run build:local }
Run-Step "cargo fmt" { & $cargo fmt --all --check }
Run-Step "sandbox lifecycle validator self-test" { & $pwsh -NoProfile -File scripts/sandbox-lifecycle.ps1 -SelfTest }
Run-Step "sandbox lifecycle agent process-boundary self-test" { & $pwsh -NoProfile -File scripts/sandbox-lifecycle-agent.selftest.ps1 }
Run-Step "native UI launcher self-test" { & $pwsh -NoProfile -File scripts/qa-native-ui.ps1 -SelfTest }
Run-Step "cargo test core" { & $cargo test --locked --offline --workspace $connectedAppCrates --no-default-features --features core }
Run-Step "cargo clippy core" { & $cargo clippy --locked --offline --workspace $connectedAppCrates --all-targets --no-default-features --features core -- -D warnings }

if (-not $CoreOnly) {
  Run-Step "cargo test mutation" { & $cargo test --locked --offline --workspace $connectedAppCrates --no-default-features --features mutation }
  Run-Step "cargo clippy mutation" { & $cargo clippy --locked --offline --workspace $connectedAppCrates --all-targets --no-default-features --features mutation -- -D warnings }
}

if ($AgentAutomation) {
  Run-Step "cargo test agent automation" { & $cargo test --locked --offline --workspace $connectedAppCrates --no-default-features --features agent_automation }
  Run-Step "cargo clippy agent automation" { & $cargo clippy --locked --offline --workspace $connectedAppCrates --all-targets --no-default-features --features agent_automation -- -D warnings }
  Run-Step "cargo build connected-app server release" { & $cargo build --locked --offline -p code-hangar-mcp --release }
  Run-Step "cargo build Connector CLI release" { & $cargo build --locked --offline -p code-hangar-cli --release }
}

# Dedicated lane for the feature-gated connected-AI-app surface. These crates carry
# their own feature wiring (they pull hangar-api/agent_automation themselves), so
# they build without the workspace feature flags.
Run-Step "cargo test connected-app surface" { & $cargo test --locked --offline -p hangar-mcp -p code-hangar-mcp -p hangar-appconfig }
Run-Step "cargo clippy connected-app surface" { & $cargo clippy --locked --offline -p hangar-mcp -p code-hangar-mcp -p hangar-appconfig --all-targets -- -D warnings }
Run-Step "cargo test Connector CLI" { & $cargo test --locked --offline -p code-hangar-cli }
Run-Step "cargo clippy Connector CLI" { & $cargo clippy --locked --offline -p code-hangar-cli --all-targets -- -D warnings }

if ($AgentAutomation) {
  Run-Step "cargo test Connector CLI QA identifier" {
    Invoke-QaIdentifierCargo -Arguments @('test', '--locked', '--offline', '-p', 'code-hangar-cli', '--features', 'qa-identifier')
  }
  Run-Step "cargo clippy Connector CLI QA identifier" {
    Invoke-QaIdentifierCargo -Arguments @('clippy', '--locked', '--offline', '-p', 'code-hangar-cli', '--features', 'qa-identifier', '--all-targets', '--', '-D', 'warnings')
  }
  Run-Step "cargo check Connector CLI all-features release" {
    & $cargo check --locked --offline -p code-hangar-cli --all-features --release
  }
  Run-Step "cargo test Connector CLI all-features release" {
    & $cargo test --locked --offline -p code-hangar-cli --all-features --release
  }
  Run-Step "cargo check synthetic CLI release hook isolation" {
    & $cargo check --locked --offline -p hangar-api --release --features synthetic_cli_e2e --bin code-hangar-synthetic-e2e-child
  }
  Run-Step "cargo test synthetic CLI subprocess journey" {
    & $cargo test --locked --offline -p hangar-api --features synthetic_cli_e2e --test cli_synthetic_e2e
  }
}

if (-not $SkipTauriBuild) {
  if ($AgentAutomation) {
    Run-Step "canonical Connector package (pinned offline WebView2)" {
      & $pwsh -NoProfile -File scripts/package-connector.ps1 -PreflightOnly -WebView2InstallerPath $WebView2InstallerPath
    }
  } elseif ($CoreOnly) {
    # A core-only binary is an isolation/CI artifact, not the shipped Local edition.
    # Never wrap it in the Local Tauri config/product name.
    Run-Step "cargo build core release (no Tauri bundle)" {
      & $cargo build --locked --offline -p code-hangar-desktop --release --no-default-features --features core
    }
    Write-Host "CoreOnly produced no installer; any existing NSIS files are stale and were not refreshed or accepted." -ForegroundColor Yellow
  } else {
    Run-Step "canonical Local package (pinned offline WebView2)" {
      & $pwsh -NoProfile -File scripts/package-local.ps1 -PreflightOnly -WebView2InstallerPath $WebView2InstallerPath
    }
  }
}

if ($PerfGate) {
  # STAGE 2 (blocking): only a compatible pre-existing baseline can reach this comparison.
  Assert-PerfStepCoverage -BaselineSteps $perfBaseline.steps -CurrentSteps $script:StepTimings
  $totalNow = Assert-PerfCurrentTimings -CurrentSteps $script:StepTimings
  $tolerance = 2.0
  $floorMs = 5000
  $totalTolerance = 1.5
  $regressions = @(Get-PerfRegressions `
    -BaselineSteps $perfBaseline.steps `
    -CurrentSteps $script:StepTimings `
    -Tolerance $tolerance `
    -FloorMs $floorMs)
  $totalLimit = [int]($perfBaseline.totalMs * $totalTolerance)
  $totalRegressed = $totalNow -gt $totalLimit
  if ($regressions.Count -gt 0 -or $totalRegressed) {
    Write-Host ""
    Write-Host "Perf gate FAILED - gross regression vs baseline:" -ForegroundColor Red
    foreach ($r in $regressions) {
      $factor = [math]::Round($r.nowMs / [math]::Max(1, $r.baselineMs), 2)
      Write-Host ("  {0}: {1} ms -> {2} ms ({3}x baseline)" -f $r.name, $r.baselineMs, $r.nowMs, $factor) -ForegroundColor Red
    }
    if ($totalRegressed) {
      Write-Host ("  TOTAL: {0} ms -> {1} ms (limit {2} ms)" -f $perfBaseline.totalMs, $totalNow, $totalLimit) -ForegroundColor Red
    }
    Write-Host "If this slowdown is expected, refresh the baseline in a separate green run with -Measure." -ForegroundColor Yellow
    throw "Perf gate failed: gross performance regression vs baseline."
  }
  if ($PerfRequireCurrentSource) {
    $gateEndHead = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $gitExecutable -Arguments @('rev-parse', 'HEAD')
    $gateEndTree = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $gitExecutable -Arguments @('show', '-s', '--format=%T', 'HEAD')
    $gateEndStatus = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $gitExecutable -Arguments @('status', '--porcelain=v1', '--untracked-files=all')
    Assert-PerfSourceState -StatusExitCode $gateEndStatus.ExitCode -PorcelainStatus $gateEndStatus.Stdout
    if ($gateEndHead.ExitCode -ne 0 -or $gateEndHead.Stdout.Trim().ToLowerInvariant() -cne $script:CurrentSourceHead -or
        $gateEndTree.ExitCode -ne 0 -or $gateEndTree.Stdout.Trim().ToLowerInvariant() -cne $script:CurrentSourceTree) {
      throw 'The Git commit or tree changed during the official performance gate.'
    }
  }
  $gateEndToolchain = Get-CodeHangarReleaseToolchain -RepoRoot $repoRoot
  Assert-PerfToolchainContract `
    -ExpectedSha256 ([string]$script:CodeHangarCiToolchain.Evidence.contract_sha256) `
    -ActualSha256 ([string]$gateEndToolchain.Evidence.contract_sha256)
  Assert-PerfFileHash -ExpectedSha256 $perfConfiguration.pwshSha256 `
    -ActualSha256 ((Get-FileHash -LiteralPath $pwsh -Algorithm SHA256).Hash.ToLowerInvariant()) -Label 'pwsh'
  Assert-PerfFileHash -ExpectedSha256 $perfConfiguration.npmCliSha256 `
    -ActualSha256 ((Get-FileHash -LiteralPath $npmCli -Algorithm SHA256).Hash.ToLowerInvariant()) -Label 'npm-cli.js'
  if ($perfConfiguration.webView2InstallerSha256 -cne 'not-applicable') {
    Assert-PerfFileHash -ExpectedSha256 $perfConfiguration.webView2InstallerSha256 `
      -ActualSha256 ((Get-FileHash -LiteralPath $WebView2InstallerPath -Algorithm SHA256).Hash.ToLowerInvariant()) -Label 'The pinned WebView2 installer'
  }
  Write-Host ""
  Write-Host ("Perf gate passed against baseline SHA-256 {0}, source {1} / tree {2}: no step exceeded both {3}x and +{4} ms; total {5} ms vs baseline {6} ms (limit {7} ms)." -f $perfBaselineSha256, $perfBaseline.sourceHead, $perfBaseline.sourceTree, $tolerance, $floorMs, $totalNow, $perfBaseline.totalMs, $totalLimit) -ForegroundColor Green
}

if ($Measure) {
  # STAGE 1: deliberately (re)record the machine/configuration baseline after a green run.
  $endHeadResult = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $gitExecutable -Arguments @('rev-parse', 'HEAD')
  $endTreeResult = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $gitExecutable -Arguments @('show', '-s', '--format=%T', 'HEAD')
  $endStatusResult = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $gitExecutable -Arguments @('status', '--porcelain=v1', '--untracked-files=all')
  Assert-PerfSourceState -StatusExitCode $endStatusResult.ExitCode -PorcelainStatus $endStatusResult.Stdout
  if ($endHeadResult.ExitCode -ne 0 -or $endHeadResult.Stdout.Trim().ToLowerInvariant() -cne $script:CurrentSourceHead -or
      $endTreeResult.ExitCode -ne 0 -or $endTreeResult.Stdout.Trim().ToLowerInvariant() -cne $script:CurrentSourceTree) {
    throw 'The Git commit or tree changed during the measured run; no performance baseline was written.'
  }
  $measureEndToolchain = Get-CodeHangarReleaseToolchain -RepoRoot $repoRoot
  Assert-PerfToolchainContract `
    -ExpectedSha256 ([string]$script:CodeHangarCiToolchain.Evidence.contract_sha256) `
    -ActualSha256 ([string]$measureEndToolchain.Evidence.contract_sha256)
  Assert-PerfFileHash -ExpectedSha256 $perfConfiguration.pwshSha256 `
    -ActualSha256 ((Get-FileHash -LiteralPath $pwsh -Algorithm SHA256).Hash.ToLowerInvariant()) -Label 'pwsh'
  Assert-PerfFileHash -ExpectedSha256 $perfConfiguration.npmCliSha256 `
    -ActualSha256 ((Get-FileHash -LiteralPath $npmCli -Algorithm SHA256).Hash.ToLowerInvariant()) -Label 'npm-cli.js'
  if ($perfConfiguration.webView2InstallerSha256 -cne 'not-applicable') {
    Assert-PerfFileHash -ExpectedSha256 $perfConfiguration.webView2InstallerSha256 `
      -ActualSha256 ((Get-FileHash -LiteralPath $WebView2InstallerPath -Algorithm SHA256).Hash.ToLowerInvariant()) -Label 'The pinned WebView2 installer'
  }
  if (-not (Test-Path -LiteralPath $localDir)) {
    New-Item -ItemType Directory -Path $localDir | Out-Null
  }
  Assert-FixedLocalPathChain -Path $localDir -Label 'The performance baseline directory' -RequireExisting
  $baseline = Write-PerfBaseline -Path $perfBaselinePath -Configuration $perfConfiguration
  $baselineSha256 = (Get-FileHash -LiteralPath $perfBaselinePath -Algorithm SHA256).Hash.ToLowerInvariant()
  Write-Host ""
  Write-Host ("Perf baseline written to .local/perf-baseline.json with SHA-256 {0} for source {1} / tree {2} ({3} steps, {4} ms total)." -f $baselineSha256, $baseline.sourceHead, $baseline.sourceTree, $script:StepTimings.Count, $baseline.totalMs) -ForegroundColor Green
}

Write-Host ""
Write-Host "Local CI passed." -ForegroundColor Green
