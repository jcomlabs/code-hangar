[CmdletBinding()]
param(
  [Parameter(Mandatory = $true)][string]$Executable,
  [Parameter(Mandatory = $true)]
  [ValidatePattern('^[0-9a-fA-F]{64}$')]
  [string]$ExpectedExecutableSha256,
  [Parameter(Mandatory = $true)]
  [ValidatePattern('^[0-9a-fA-F]{64}$')]
  [string]$ExpectedFrontendDistCustodySha256,
  [Parameter(Mandatory = $true)][string]$EvidenceDir,
  [ValidateRange(1, 10)][int]$Runs = 3,
  [ValidateRange(1, 120)][int]$WindowTimeoutSeconds = 30,
  [ValidateRange(250, 10000)][int]$StableDelayMilliseconds = 1500,
  [ValidateRange(1000, 120000)][int]$MaxResponsiveMilliseconds = 15000,
  [ValidateRange(64, 4096)][int]$MaxTreePrivateMiB = 768
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'packaging-common.ps1')
$gitExecutable = Resolve-CodeHangarGitExecutable -RepoRoot $repoRoot
[void](Get-CodeHangarGitContext -RepoRoot $repoRoot -GitExecutable $gitExecutable)
$acceptanceRoot = [System.IO.Path]::GetFullPath((Join-Path $repoRoot ".local\acceptance"))
$EvidenceDir = [System.IO.Path]::GetFullPath($EvidenceDir)
$allowedEvidencePrefix = $acceptanceRoot.TrimEnd("\") + "\"
if (-not $EvidenceDir.StartsWith($allowedEvidencePrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
  throw "EvidenceDir must stay under $acceptanceRoot"
}
Assert-FixedLocalPathChain -Path $EvidenceDir -Label 'The runtime evidence directory'
if (-not (Test-Path -LiteralPath $EvidenceDir)) {
  New-Item -ItemType Directory -Path $EvidenceDir -ErrorAction Stop | Out-Null
}
Assert-FixedLocalPathChain -Path $EvidenceDir -Label 'The runtime evidence directory' -RequireExisting
$evidenceItem = Get-Item -LiteralPath $EvidenceDir -Force -ErrorAction Stop
if (-not $evidenceItem.PSIsContainer -or
    (($evidenceItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0)) {
  throw 'The runtime evidence path must be one plain directory.'
}

$runtimeTargetDir = [IO.Path]::GetFullPath((Join-Path $EvidenceDir 'runtime-target'))
$expectedExecutable = [System.IO.Path]::GetFullPath((Join-Path $runtimeTargetDir "release\code-hangar-desktop.exe"))
$Executable = if ([System.IO.Path]::IsPathRooted($Executable)) {
  [System.IO.Path]::GetFullPath($Executable)
} else {
  [System.IO.Path]::GetFullPath((Join-Path $repoRoot $Executable))
}
if (-not $Executable.Equals($expectedExecutable, [System.StringComparison]::OrdinalIgnoreCase)) {
  throw "Runtime acceptance only permits its fresh evidence-bound release executable: $expectedExecutable"
}
Assert-FixedLocalPathChain -Path $runtimeTargetDir -Label 'The fresh RuntimePerf Cargo target' -RequireExisting
Assert-FixedLocalPathChain -Path $Executable -Label 'The fresh RuntimePerf release executable' -RequireExisting
$frontendDist = [IO.Path]::GetFullPath((Join-Path $repoRoot 'apps\desktop\dist'))
Assert-FixedLocalPathChain -Path $frontendDist -Label 'The RuntimePerf Local frontend input' -RequireExisting

function Open-RuntimeExecutableCustody {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)]
    [ValidatePattern('^[0-9a-fA-F]{64}$')]
    [string]$ExpectedSha256,
    [ValidateRange(1, 1073741824)][long]$MaximumBytes = 1073741824
  )

  $fullPath = [IO.Path]::GetFullPath($Path)
  $item = Get-Item -LiteralPath $fullPath -Force -ErrorAction Stop
  if ($item.PSIsContainer -or (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw 'The runtime executable must be one regular, non-reparse file.'
  }
  $stream = [IO.FileStream]::new(
    $fullPath,
    [IO.FileMode]::Open,
    [IO.FileAccess]::Read,
    [IO.FileShare]::Read
  )
  try {
    $length = [long]$stream.Length
    if ($length -le 0 -or $length -gt $MaximumBytes) {
      throw 'The runtime executable has an invalid byte length.'
    }
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
      $actualSha256 = [Convert]::ToHexString($sha.ComputeHash($stream)).ToLowerInvariant()
    } finally {
      $sha.Dispose()
    }
    $expected = $ExpectedSha256.ToLowerInvariant()
    if ($actualSha256 -cne $expected) {
      throw 'The runtime executable SHA-256 does not match the caller-bound build artifact.'
    }
    $stream.Position = 0
    return [pscustomobject]@{
      Path = $fullPath
      Length = $length
      Sha256 = $actualSha256
      Stream = $stream
    }
  } catch {
    $stream.Dispose()
    throw
  }
}

$existing = @(Get-Process -Name "code-hangar-desktop" -ErrorAction SilentlyContinue)
if ($existing.Count -gt 0) {
  $ids = ($existing | ForEach-Object { $_.Id }) -join ", "
  throw "Close the existing Code Hangar process before measuring. Existing PID(s): $ids. The benchmark will not stop them."
}

function Get-Median {
  param([double[]]$Values)
  $sorted = @($Values | Sort-Object)
  if ($sorted.Count -eq 0) { return $null }
  $middle = [int][Math]::Floor($sorted.Count / 2)
  if ($sorted.Count % 2 -eq 1) { return [double]$sorted[$middle] }
  return ([double]$sorted[$middle - 1] + [double]$sorted[$middle]) / 2
}

function Get-ProcessTreeSnapshot {
  param([int]$RootId)

  $inventory = @(Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name)
  $ids = [System.Collections.Generic.HashSet[int]]::new()
  [void]$ids.Add($RootId)
  $added = $true
  while ($added) {
    $added = $false
    foreach ($item in $inventory) {
      if ($ids.Contains([int]$item.ParentProcessId) -and $ids.Add([int]$item.ProcessId)) {
        $added = $true
      }
    }
  }

  $snapshots = [System.Collections.Generic.List[object]]::new()
  foreach ($id in $ids) {
    $process = Get-Process -Id $id -ErrorAction SilentlyContinue
    if ($null -ne $process) {
      $process.Refresh()
      $snapshots.Add([pscustomobject]@{
        pid             = $process.Id
        name            = $process.ProcessName
        workingSetBytes = [long]$process.WorkingSet64
        privateBytes    = [long]$process.PrivateMemorySize64
      })
    }
  }
  return @($snapshots | Sort-Object pid)
}

function Open-RuntimeProcessTreeHandles {
  param([Parameter(Mandatory = $true)]$Process)

  $handles = [Collections.Generic.List[object]]::new()
  $handles.Add($Process)
  if ($Process.HasExited) { return @($handles) }
  $rootStarted = $Process.StartTime
  foreach ($entry in @(Get-ProcessTreeSnapshot -RootId $Process.Id)) {
    if ($entry.pid -eq $Process.Id) { continue }
    $child = Get-Process -Id $entry.pid -ErrorAction SilentlyContinue
    if ($null -eq $child) { continue }
    try {
      # Hold the process identity during verification; no later operation looks up this PID again.
      if ($child.StartTime -lt $rootStarted) { $child.Dispose(); continue }
      [void]$child.Handle
      $handles.Add($child)
    } catch { $child.Dispose() }
  }
  return @($handles)
}

function Test-RuntimeWindowExists {
  param([Parameter(Mandatory = $true)][IntPtr]$Handle)

  if ($Handle -eq [IntPtr]::Zero) { return $false }
  if (-not ('CodeHangarRuntimeWindow' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class CodeHangarRuntimeWindow {
  [DllImport("user32.dll")]
  [return: MarshalAs(UnmanagedType.Bool)]
  public static extern bool IsWindow(IntPtr handle);
}
'@
  }
  return [CodeHangarRuntimeWindow]::IsWindow($Handle)
}

function Stop-RuntimeMeasurementProcess {
  param(
    [Parameter(Mandatory = $true)]$Process,
    [ValidateRange(1, 10000)][int]$CloseTimeoutMilliseconds = 10000,
    [ValidateRange(1, 5000)][int]$CleanupTimeoutMilliseconds = 5000
  )

  $handles = @(Open-RuntimeProcessTreeHandles -Process $Process)
  $closeRequested = $false
  $windowClosed = $false
  $closedGracefully = $false
  $residentCleanup = $false
  $forcedCleanup = $false
  $cleanupError = $null
  $remaining = @()
  try {
    $Process.Refresh()
    if ($Process.HasExited) {
      $closedGracefully = $true
      $windowClosed = $true
    } else {
      $originalMainWindow = $Process.MainWindowHandle
      if ($originalMainWindow -eq [IntPtr]::Zero) { throw 'The benchmark has no original main window to close.' }
      $closeRequested = $Process.CloseMainWindow()
      if ($closeRequested) {
        $closeClock = [Diagnostics.Stopwatch]::StartNew()
        do {
          $Process.Refresh()
          if ($Process.HasExited) { $closedGracefully = $true; $windowClosed = $true; break }
          # .NET can select a resident auxiliary window after the main window
          # is destroyed. Confirm only the original HWND received by close.
          if (-not (Test-RuntimeWindowExists -Handle $originalMainWindow)) { $windowClosed = $true; break }
          Start-Sleep -Milliseconds 25
        } while ($closeClock.ElapsedMilliseconds -lt $CloseTimeoutMilliseconds)
      }
      if (-not $Process.HasExited) {
        if ($closeRequested -and $windowClosed) {
          # Destroying the desktop window intentionally keeps the application resident in the tray.
          # The benchmark owns this isolated instance and ends its process tree after taking the sample.
          $residentCleanup = $true
        } else {
          $forcedCleanup = $true
          $cleanupError = 'The benchmark main window did not close after the close request.'
        }
        $Process.Kill($true)
      }
    }
    $cleanupClock = [Diagnostics.Stopwatch]::StartNew()
    do {
      $remaining = @($handles | Where-Object { -not $_.HasExited } | ForEach-Object Id)
      if ($remaining.Count -eq 0) { break }
      Start-Sleep -Milliseconds 25
    } while ($cleanupClock.ElapsedMilliseconds -lt $CleanupTimeoutMilliseconds)
    if ($remaining.Count -ne 0) {
      $forcedCleanup = $true
      $cleanupError = 'The benchmark process tree did not reach zero live observed processes after cleanup.'
    }
  } catch {
    $forcedCleanup = $true
    $cleanupError = 'The benchmark process-tree shutdown failed.'
    try { if (-not $Process.HasExited) { $Process.Kill($true); [void]$Process.WaitForExit($CleanupTimeoutMilliseconds) } } catch { }
    $remaining = @($handles | Where-Object { -not $_.HasExited } | ForEach-Object Id)
  } finally {
    foreach ($handle in $handles) { if (-not [object]::ReferenceEquals($handle, $Process)) { $handle.Dispose() } }
  }
  return [pscustomobject]@{
    closeRequested = $closeRequested; windowClosed = $windowClosed; closedGracefully = $closedGracefully
    residentCleanup = $residentCleanup; forcedCleanup = $forcedCleanup; remainingProcesses = $remaining
    error = $cleanupError
  }
}

$runtimeCustody = $null
$frontendCustody = $null
try {
$frontendCustody = Open-CodeHangarImmutableBuildTreeCustody `
  -Roots @([pscustomobject]@{ Prefix = 'frontend'; Root = $frontendDist }) `
  -Schema 'codehangar/runtimeperf-frontend/1' `
  -Label 'The measurement child RuntimePerf Local frontend input'
if ([string]$frontendCustody.ContractSha256 -cne $ExpectedFrontendDistCustodySha256.ToLowerInvariant()) {
  throw 'The RuntimePerf frontend custody contract does not match the caller-bound build input.'
}
$runtimeCustody = Open-RuntimeExecutableCustody `
  -Path $Executable `
  -ExpectedSha256 $ExpectedExecutableSha256
$results = [System.Collections.Generic.List[object]]::new()
for ($run = 1; $run -le $Runs; $run++) {
  $profileRoot = Join-Path $EvidenceDir ("runtime-profile-{0}" -f $run)
  $roaming = Join-Path $profileRoot "AppData\Roaming"
  $local = Join-Path $profileRoot "AppData\Local"
  $codexHome = Join-Path $profileRoot ".codex"
  New-Item -ItemType Directory -Path $roaming, $local, $codexHome -Force | Out-Null

  $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
  $startInfo.FileName = $Executable
  $startInfo.WorkingDirectory = $repoRoot
  $startInfo.UseShellExecute = $false
  $startInfo.Environment["APPDATA"] = $roaming
  $startInfo.Environment["LOCALAPPDATA"] = $local
  $startInfo.Environment["USERPROFILE"] = $profileRoot
  $startInfo.Environment["HOME"] = $profileRoot
  $startInfo.Environment["CODEX_HOME"] = $codexHome
  [void]$startInfo.Environment.Remove("CODEHANGAR_ENABLE_FINAL_REMOVE")

  $process = $null
  $timer = [System.Diagnostics.Stopwatch]::StartNew()
  $responsiveMs = $null
  $tree = @()
  $status = "PASS"
  $errorMessage = $null
  $closeRequested = $false
  $closedGracefully = $false
  $forcedCleanup = $false
  $windowClosed = $false
  $residentCleanup = $false
  $remainingProcesses = @()
  try {
    $process = [System.Diagnostics.Process]::Start($startInfo)
    if ($null -eq $process) { throw "Process start returned no process handle." }

    while ($timer.Elapsed.TotalSeconds -lt $WindowTimeoutSeconds) {
      $process.Refresh()
      if ($process.HasExited) {
        throw "Process exited with code $($process.ExitCode) before showing a responsive window."
      }
      if ($process.MainWindowHandle -ne [IntPtr]::Zero -and
          $process.MainWindowTitle -ceq 'Code Hangar' -and $process.Responding) {
        $responsiveMs = [int]$timer.ElapsedMilliseconds
        break
      }
      Start-Sleep -Milliseconds 25
    }
    if ($null -eq $responsiveMs) {
      throw "No responsive main window appeared within $WindowTimeoutSeconds seconds."
    }

    Start-Sleep -Milliseconds $StableDelayMilliseconds
    $process.Refresh()
    if ($process.HasExited) { throw "Process exited before the stable memory sample." }
    $tree = @(Get-ProcessTreeSnapshot -RootId $process.Id)
    if ($tree.Count -eq 0) { throw "The process tree was empty at the stable sample." }
  } catch {
    $status = "FAIL"
    $errorMessage = $_.Exception.Message
  } finally {
    $timer.Stop()
    if ($null -ne $process) {
      $shutdown = Stop-RuntimeMeasurementProcess -Process $process
      $closeRequested = $shutdown.closeRequested
      $closedGracefully = $shutdown.closedGracefully
      $windowClosed = $shutdown.windowClosed
      $residentCleanup = $shutdown.residentCleanup
      $forcedCleanup = $shutdown.forcedCleanup
      $remainingProcesses = @($shutdown.remainingProcesses)
      if ($forcedCleanup -and $status -eq 'PASS') {
        $status = 'FAIL'
        $errorMessage = $shutdown.error
      }
    }
  }

  if ($forcedCleanup -and $status -eq "PASS") {
    $status = "FAIL"
    $errorMessage = 'The isolated benchmark instance required unplanned process-tree cleanup.'
  }
  $treeWorkingSet = [long](($tree | Measure-Object -Property workingSetBytes -Sum).Sum)
  $treePrivate = [long](($tree | Measure-Object -Property privateBytes -Sum).Sum)
  $results.Add([pscustomobject]@{
    run                 = $run
    status              = $status
    error               = $errorMessage
    pid                 = if ($null -ne $process) { $process.Id } else { $null }
    responsiveWindowMs  = $responsiveMs
    sampleDelayMs       = $StableDelayMilliseconds
    treeWorkingSetBytes = $treeWorkingSet
    treePrivateBytes    = $treePrivate
    processCount        = $tree.Count
    processes           = $tree
    closeRequested      = $closeRequested
    closedGracefully    = $closedGracefully
    windowClosed        = $windowClosed
    residentCleanup     = $residentCleanup
    forcedCleanup       = $forcedCleanup
    remainingProcesses  = $remainingProcesses
    profile             = [System.IO.Path]::GetRelativePath($repoRoot, $profileRoot)
  })
}

$passing = @($results | Where-Object status -eq "PASS")
$responsiveValues = @($passing | ForEach-Object { [double]$_.responsiveWindowMs })
$privateValues = @($passing | ForEach-Object { [double]$_.treePrivateBytes })
$workingSetValues = @($passing | ForEach-Object { [double]$_.treeWorkingSetBytes })
$thresholdFailures = [System.Collections.Generic.List[string]]::new()
if ($passing.Count -ne $Runs) {
  $thresholdFailures.Add("Only $($passing.Count) of $Runs runtime measurements completed cleanly.")
}
if ($responsiveValues.Count -gt 0 -and ($responsiveValues | Measure-Object -Maximum).Maximum -gt $MaxResponsiveMilliseconds) {
  $thresholdFailures.Add("Responsive-window maximum exceeded ${MaxResponsiveMilliseconds}ms.")
}
$maxPrivateBytes = [long]$MaxTreePrivateMiB * 1024 * 1024
if ($privateValues.Count -gt 0 -and ($privateValues | Measure-Object -Maximum).Maximum -gt $maxPrivateBytes) {
  $thresholdFailures.Add("Process-tree private memory exceeded ${MaxTreePrivateMiB}MiB.")
}

$gitHead = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $gitExecutable -Arguments @('rev-parse', '--verify', 'HEAD')
if ($gitHead.ExitCode -ne 0 -or $gitHead.Stdout.Trim() -notmatch '^[0-9a-fA-F]{40,64}$') {
  throw 'Runtime evidence could not bind itself to the intended Git worktree.'
}
$report = [pscustomobject]@{
  schemaVersion = 3
  measuredAt = (Get-Date).ToString("o")
  measurement = "fresh-profile time to responsive main window; process-tree memory after a fixed settle delay"
  shutdown = 'original-window-destruction confirmation; planned cleanup of the isolated resident process tree; zero live observed processes required'
  executable = [System.IO.Path]::GetRelativePath($repoRoot, $Executable)
  executableSha256 = $runtimeCustody.Sha256
  executableCustody = 'caller-bound-sha256-and-continuous-read-handle-with-write-delete-sharing-denied'
  frontendDistCustodySha256 = $frontendCustody.ContractSha256
  frontendDistCustody = 'caller-bound-canonical-tree-contract-with-overlapping-parent-child-handles-and-change-watchers'
  gitCommit = $gitHead.Stdout.Trim().ToLowerInvariant()
  limits = [pscustomobject]@{
    maxResponsiveWindowMs = $MaxResponsiveMilliseconds
    maxTreePrivateBytes = $maxPrivateBytes
  }
  summary = [pscustomobject]@{
    runs = $Runs
    passingRuns = $passing.Count
    responsiveWindowMedianMs = Get-Median $responsiveValues
    responsiveWindowMaxMs = if ($responsiveValues.Count -gt 0) { [long](($responsiveValues | Measure-Object -Maximum).Maximum) } else { $null }
    treeWorkingSetMedianBytes = Get-Median $workingSetValues
    treeWorkingSetMaxBytes = if ($workingSetValues.Count -gt 0) { [long](($workingSetValues | Measure-Object -Maximum).Maximum) } else { $null }
    treePrivateMedianBytes = Get-Median $privateValues
    treePrivateMaxBytes = if ($privateValues.Count -gt 0) { [long](($privateValues | Measure-Object -Maximum).Maximum) } else { $null }
  }
  status = if ($thresholdFailures.Count -eq 0) { "PASS" } else { "FAIL" }
  thresholdFailures = @($thresholdFailures)
  results = @($results)
}
$outputPath = Join-Path $EvidenceDir "runtime-performance.json"
$report | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $outputPath -Encoding utf8

if ($thresholdFailures.Count -gt 0) {
  throw "Runtime performance acceptance failed: $($thresholdFailures -join ' ') Evidence: $outputPath"
}

Write-Host "Runtime performance acceptance passed. Evidence: $outputPath" -ForegroundColor Green
Write-Host ("Responsive median/max: {0}/{1} ms; process-tree private median/max: {2:N1}/{3:N1} MiB" -f `
  $report.summary.responsiveWindowMedianMs,
  $report.summary.responsiveWindowMaxMs,
  ($report.summary.treePrivateMedianBytes / 1MB),
  ($report.summary.treePrivateMaxBytes / 1MB))
} finally {
  if ($null -ne $runtimeCustody) { $runtimeCustody.Stream.Dispose() }
  Close-CodeHangarImmutableBuildTreeCustody -Custody $frontendCustody
}
