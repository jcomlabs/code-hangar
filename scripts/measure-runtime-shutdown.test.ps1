[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$runtimeScript = Join-Path $PSScriptRoot 'measure-runtime.ps1'
$tokens = $null
$parseErrors = $null
$runtimeAst = [Management.Automation.Language.Parser]::ParseFile($runtimeScript, [ref]$tokens, [ref]$parseErrors)
if ($parseErrors.Count -ne 0) { throw 'The runtime measurement script does not parse.' }
foreach ($name in @('Open-RuntimeProcessTreeHandles', 'Test-RuntimeWindowExists', 'Stop-RuntimeMeasurementProcess')) {
  $definitions = @($runtimeAst.EndBlock.Statements | Where-Object {
    $_ -is [Management.Automation.Language.FunctionDefinitionAst] -and $_.Name -ceq $name
  })
  if ($definitions.Count -ne 1) { throw "The production shutdown helper is missing or ambiguous: $name" }
  . ([scriptblock]::Create($definitions[0].Extent.Text))
}

class CodeHangarRuntimeShutdownFakeProcess {
  [int]$Id
  [bool]$HasExited = $false
  [IntPtr]$MainWindowHandle = [IntPtr]::new(1)
  [bool]$OriginalWindowExists = $true
  [string]$Mode
  [int]$KillCalls = 0
  [bool]$KilledEntireTree = $false
  [bool]$Disposed = $false
  [bool]$SurvivesCleanup = $false
  [object[]]$Children = @()

  CodeHangarRuntimeShutdownFakeProcess([int]$id, [string]$mode) { $this.Id = $id; $this.Mode = $mode }
  [void] Refresh() { }
  [bool] CloseMainWindow() {
    switch ($this.Mode) {
      'graceful' { $this.HasExited = $true; $this.MainWindowHandle = [IntPtr]::Zero; $this.OriginalWindowExists = $false; return $true }
      'resident' { $this.MainWindowHandle = [IntPtr]::Zero; $this.OriginalWindowExists = $false; return $true }
      'resident-auxiliary' { $this.MainWindowHandle = [IntPtr]::new(2); $this.OriginalWindowExists = $false; return $true }
      'original-still-alive' { $this.MainWindowHandle = [IntPtr]::new(2); return $true }
      'visible' { return $true }
      'throw' { throw 'Synthetic close failure.' }
      default { return $false }
    }
    return $false
  }
  [void] Kill([bool]$entireProcessTree) {
    $this.KillCalls++
    $this.KilledEntireTree = $entireProcessTree
    if (-not $this.SurvivesCleanup) { $this.HasExited = $true }
    if ($entireProcessTree) {
      foreach ($child in $this.Children) { if (-not $child.SurvivesCleanup) { $child.HasExited = $true } }
    }
  }
  [bool] WaitForExit([int]$timeout) { return $this.HasExited }
  [void] Dispose() { $this.Disposed = $true }
}

$exitedHandleProbe = [CodeHangarRuntimeShutdownFakeProcess]::new(100, 'refuse')
$exitedHandleProbe.HasExited = $true
$heldObjects = @(Open-RuntimeProcessTreeHandles -Process $exitedHandleProbe)
if ($heldObjects.Count -ne 1 -or -not [object]::ReferenceEquals($heldObjects[0], $exitedHandleProbe)) {
  throw 'The production handle collection did not preserve the exited process identity.'
}

# Supply held process objects to the real shutdown helper. No application or
# system process is launched, looked up by PID, or stopped by these cases.
function Open-RuntimeProcessTreeHandles {
  param([Parameter(Mandatory = $true)]$Process)
  return @($Process) + @($Process.Children)
}
function Test-RuntimeWindowExists {
  param([Parameter(Mandatory = $true)][IntPtr]$Handle)
  if ($Handle -ne [IntPtr]::new(1)) { throw 'Shutdown inspected a fallback HWND instead of the captured original window.' }
  return $script:ShutdownWindowProcess.OriginalWindowExists
}
function Assert-ShutdownCase {
  param([bool]$Condition, [string]$Message)
  if (-not $Condition) { throw $Message }
}
function Invoke-ShutdownCase {
  param([CodeHangarRuntimeShutdownFakeProcess]$Process)
  $script:ShutdownWindowProcess = $Process
  return Stop-RuntimeMeasurementProcess -Process $Process -CloseTimeoutMilliseconds 25 -CleanupTimeoutMilliseconds 25
}

$cases = 0
$process = [CodeHangarRuntimeShutdownFakeProcess]::new(101, 'graceful')
$result = Invoke-ShutdownCase $process
Assert-ShutdownCase ($result.closeRequested -and $result.windowClosed -and $result.closedGracefully -and
  -not $result.residentCleanup -and -not $result.forcedCleanup -and $result.remainingProcesses.Count -eq 0 -and
  $process.KillCalls -eq 0) 'A genuine graceful exit must pass without process termination.'
$cases++

$process = [CodeHangarRuntimeShutdownFakeProcess]::new(102, 'resident')
$child = [CodeHangarRuntimeShutdownFakeProcess]::new(202, 'refuse')
$process.Children = @($child)
$result = Invoke-ShutdownCase $process
Assert-ShutdownCase ($result.closeRequested -and $result.windowClosed -and -not $result.closedGracefully -and
  $result.residentCleanup -and -not $result.forcedCleanup -and $result.remainingProcesses.Count -eq 0 -and
  $process.KillCalls -eq 1 -and $process.KilledEntireTree -and $child.HasExited -and $child.Disposed -and
  -not $process.Disposed) 'Close to tray must pass only after planned cleanup of the held instance and its tree.'
$cases++

$process = [CodeHangarRuntimeShutdownFakeProcess]::new(103, 'refuse')
$result = Invoke-ShutdownCase $process
Assert-ShutdownCase (-not $result.closeRequested -and -not $result.windowClosed -and -not $result.residentCleanup -and
  $result.forcedCleanup -and $process.KillCalls -eq 1 -and $process.KilledEntireTree -and
  $result.remainingProcesses.Count -eq 0 -and -not [string]::IsNullOrEmpty($result.error)) 'A refused close request must fail even when emergency cleanup succeeds.'
$cases++

$process = [CodeHangarRuntimeShutdownFakeProcess]::new(104, 'visible')
$result = Invoke-ShutdownCase $process
Assert-ShutdownCase ($result.closeRequested -and -not $result.windowClosed -and -not $result.residentCleanup -and
  $result.forcedCleanup -and $process.KillCalls -eq 1) 'A window that stays visible must fail the close confirmation.'
$cases++

$process = [CodeHangarRuntimeShutdownFakeProcess]::new(105, 'resident')
$child = [CodeHangarRuntimeShutdownFakeProcess]::new(205, 'refuse')
$child.SurvivesCleanup = $true
$process.Children = @($child)
$result = Invoke-ShutdownCase $process
Assert-ShutdownCase ($result.residentCleanup -and $result.forcedCleanup -and $result.remainingProcesses.Count -eq 1 -and
  $result.remainingProcesses[0] -eq 205 -and $child.Disposed) 'A surviving child must reject resident cleanup.'
$cases++

$process = [CodeHangarRuntimeShutdownFakeProcess]::new(106, 'refuse')
$process.HasExited = $true
$result = Invoke-ShutdownCase $process
Assert-ShutdownCase ($result.closedGracefully -and $result.windowClosed -and -not $result.forcedCleanup -and
  -not $result.residentCleanup -and $result.remainingProcesses.Count -eq 0 -and $process.KillCalls -eq 0) 'An already exited held instance must require no termination.'
$cases++

$process = [CodeHangarRuntimeShutdownFakeProcess]::new(107, 'throw')
$result = Invoke-ShutdownCase $process
Assert-ShutdownCase ($result.forcedCleanup -and -not $result.residentCleanup -and $process.KillCalls -eq 1 -and
  $process.KilledEntireTree -and $result.remainingProcesses.Count -eq 0) 'A shutdown exception must fail and clean the held tree.'
$cases++

$process = [CodeHangarRuntimeShutdownFakeProcess]::new(108, 'resident-auxiliary')
$result = Invoke-ShutdownCase $process
Assert-ShutdownCase ($result.closeRequested -and $result.windowClosed -and $result.residentCleanup -and
  -not $result.forcedCleanup -and $result.remainingProcesses.Count -eq 0 -and
  $process.MainWindowHandle -eq [IntPtr]::new(2) -and $process.KilledEntireTree) 'Destruction of the original window must pass even when .NET selects a resident auxiliary HWND.'
$cases++

$process = [CodeHangarRuntimeShutdownFakeProcess]::new(109, 'original-still-alive')
$result = Invoke-ShutdownCase $process
Assert-ShutdownCase ($result.closeRequested -and -not $result.windowClosed -and -not $result.residentCleanup -and
  $result.forcedCleanup -and $process.MainWindowHandle -eq [IntPtr]::new(2) -and $process.KilledEntireTree) 'A different MainWindowHandle must never approve closing while the original HWND still exists.'
$cases++

# Keep this correction separate from the existing performance limits.
if (-not $runtimeAst.Extent.Text.Contains("`$process.MainWindowTitle -ceq 'Code Hangar' -and `$process.Responding")) {
  throw 'Runtime readiness must select the responsive Code Hangar main window, not an empty-title resident auxiliary window.'
}
foreach ($pair in @(@('MaxResponsiveMilliseconds', '15000'), @('MaxTreePrivateMiB', '768'))) {
  $parameter = @($runtimeAst.ParamBlock.Parameters | Where-Object { $_.Name.VariablePath.UserPath -ceq $pair[0] })
  Assert-ShutdownCase ($parameter.Count -eq 1 -and $parameter[0].DefaultValue.Extent.Text -ceq $pair[1]) "The existing performance default changed: $($pair[0])"
}
Write-Host "Runtime shutdown focused tests PASS ($cases cases; performance defaults unchanged)."
