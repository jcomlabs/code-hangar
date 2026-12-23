[CmdletBinding()]
param([Parameter(Mandatory = $true)][ValidatePattern('^[a-f0-9]{64}$')][string]$ManifestSha256)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

# No caller-supplied environment sentinel or alternate host path is accepted.
$identity = [Security.Principal.WindowsIdentity]::GetCurrent().Name
$machine = Get-CimInstance Win32_ComputerSystem
if ($identity -notmatch '^[^\\]+\\WDAGUtilityAccount$' -or $machine.Manufacturer -ne 'Microsoft Corporation' -or
    $machine.Model -ne 'Virtual Machine' -or -not $machine.HypervisorPresent) {
  throw 'Refusing to run outside a fresh Windows Sandbox identity with Microsoft VM evidence.'
}
$inputRoot = 'C:\CodeHangarInput'
$outputRoot = 'C:\CodeHangarOutput'
$guestRoot = 'C:\CodeHangarUx'
if ($PSScriptRoot -cne $inputRoot) { throw 'The bootstrap must run from the exact read-only input mapping.' }
# Check the pinned manifest and the script dependency with built-in commands
# before dot-sourcing anything from the mapping. Repeated below with the shared
# structural/path checks before copying any executable or fixture.
$manifestPath = "$inputRoot\manifest.json"
if ((Get-Item -LiteralPath $manifestPath -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Manifest reparse point refused.' }
if ((Get-FileHash -LiteralPath $manifestPath -Algorithm SHA256).Hash -ine $ManifestSha256) { throw 'Pinned manifest SHA-256 mismatch.' }
$initialManifest = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
foreach ($scriptName in @('bootstrap.ps1', 'common.ps1', 'uia.ps1')) {
  $scriptRecord = @($initialManifest.files | Where-Object path -CEQ $scriptName)
  $scriptPath = Join-Path $inputRoot $scriptName
  if ($scriptRecord.Count -ne 1 -or $scriptRecord[0].sha256 -notmatch '^[a-f0-9]{64}$' -or
      ((Get-Item -LiteralPath $scriptPath -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or
      (Get-FileHash -LiteralPath $scriptPath -Algorithm SHA256).Hash -ine $scriptRecord[0].sha256) {
    throw 'The pinned bootstrap dependency hash is invalid.'
  }
}
. "$inputRoot\common.ps1"
if (-not (Test-QaSandboxEvidence $identity $machine.Manufacturer $machine.Model ([bool]$machine.HypervisorPresent))) {
  throw 'Shared Sandbox evidence validation failed.'
}
Assert-QaPathChain $inputRoot -Existing
Assert-QaPathChain $outputRoot -Existing
$logonRoot = Join-Path $outputRoot 'logon'
Assert-QaPathChain $logonRoot -Existing
function Get-QaLogLayoutEntries([string]$Directory) {
  @(Get-ChildItem -LiteralPath $Directory -Force | ForEach-Object {
    [pscustomobject]@{
      name = $_.Name
      directory = $_.PSIsContainer
      reparse = ($_.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0
    }
  })
}
Assert-QaInitialLogLayout @(Get-QaLogLayoutEntries $outputRoot) @(Get-QaLogLayoutEntries $logonRoot)

try {
  $manifestPath = "$inputRoot\manifest.json"
  Assert-QaPathChain $manifestPath -Existing
  if ((Get-FileHash -LiteralPath $manifestPath -Algorithm SHA256).Hash -ine $ManifestSha256) { throw 'Pinned manifest SHA-256 mismatch.' }
  $manifest = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
  Assert-QaManifest $manifest
  $knownInputs = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
  [void]$knownInputs.Add('manifest.json')
  foreach ($file in $manifest.files) { [void]$knownInputs.Add([string]$file.path) }
  foreach ($file in Get-QaTreeFiles $inputRoot) {
    $relative = $file.FullName.Substring($inputRoot.Length + 1).Replace('\', '/')
    if (-not $knownInputs.Contains($relative)) { throw "Unmanifested input refused: $relative" }
  }
  $roaming = [Environment]::GetFolderPath('ApplicationData')
  function Test-QaGuestCatalog([string]$Identifier) {
    $directory = Join-Path $roaming $Identifier
    $presentFiles = @('codehangar.sqlite3', 'codehangar.sqlite3.key.dpapi') | Where-Object {
      Test-Path -LiteralPath (Join-Path $directory $_) -PathType Leaf
    }
    return (Test-QaCatalogFileEvidence @($presentFiles))
  }
  foreach ($identifier in @('local.codehangar.desktop', 'local.codehangar.ux-acceptance')) {
    if (Test-QaGuestCatalog $identifier) { throw 'A prior Code Hangar database/key exists; use a fresh Sandbox.' }
  }
  if (Get-Process -Name code-hangar-desktop -ErrorAction SilentlyContinue) { throw 'A Code Hangar process already exists in this guest.' }
  New-QaDirectory $guestRoot
  foreach ($file in $manifest.files) {
    $source = Assert-QaChildPath (Join-Path $inputRoot $file.path.Replace('/', '\')) $inputRoot
    Assert-QaPathChain $source -Existing
    if ((Get-Item -LiteralPath $source).Length -ne $file.bytes -or
        (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash -ine $file.sha256) { throw "Input verification failed: $($file.path)" }
    if ($file.path -in @('bootstrap.ps1', 'common.ps1', 'uia.ps1')) { continue }
    $destination = Assert-QaChildPath (Join-Path $guestRoot $file.path.Replace('/', '\')) $guestRoot
    $parent = Split-Path $destination -Parent
    if (-not (Test-Path -LiteralPath $parent)) { New-QaDirectory $parent }
    Assert-QaPathChain $destination
    [IO.File]::Copy($source, $destination, $false)
    Assert-QaPathChain $destination -Existing
    if ((Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash -ine $file.sha256) { throw 'Guest copy SHA-256 mismatch.' }
  }
  $localLogs = "$guestRoot\logs"
  New-QaDirectory $localLogs
  $start = [Diagnostics.ProcessStartInfo]::new()
  $start.FileName = "$guestRoot\app\code-hangar-desktop.exe"
  $start.WorkingDirectory = "$guestRoot\app"
  $start.UseShellExecute = $false
  $start.EnvironmentVariables['WEBVIEW2_BROWSER_EXECUTABLE_FOLDER'] = "$guestRoot\runtime"
  $start.EnvironmentVariables['WEBVIEW2_USER_DATA_FOLDER'] = "$guestRoot\webview-data"
  # Do not enable mutation overrides, startup, associations, automation credentials or AI config registration.
  $process = [Diagnostics.Process]::Start($start)
  if ($null -eq $process) { throw 'No native process handle returned.' }
  $deadline = [DateTime]::UtcNow.AddSeconds(30)
  do {
    Start-Sleep -Milliseconds 500
    $process.Refresh()
  } while (-not $process.HasExited -and $process.MainWindowHandle -eq [IntPtr]::Zero -and [DateTime]::UtcNow -lt $deadline)
  $status = if ($process.HasExited) { 'EXITED_BEFORE_ACCEPTANCE' } elseif ($process.MainWindowHandle -eq [IntPtr]::Zero) { 'NO_WINDOW_WITHIN_30_SECONDS' } else { 'WINDOW_OPEN_NOT_YET_ACCEPTED' }
  $wrongCatalog = Test-QaGuestCatalog 'local.codehangar.desktop'
  if ($wrongCatalog) { $status = 'WRONG_APPLICATION_IDENTIFIER' }
  $result = [ordered]@{
    status = $status; runId = $manifest.runId; manifestSha256 = $ManifestSha256
    identity = $identity; machine = "$($machine.Manufacturer) / $($machine.Model)"; pid = $process.Id
    exitCode = if ($process.HasExited) { $process.ExitCode } else { $null }
    executableSha256 = $manifest.executableSha256; runtimeVersion = $manifest.runtimeVersion
    fixtureRoot = "$guestRoot\fixtures"; expectedCatalog = (Join-Path $roaming 'local.codehangar.ux-acceptance')
    expectedCatalogExists = Test-QaGuestCatalog 'local.codehangar.ux-acceptance'
    note = 'Synthetic guest only. No installer or host application was run. A window is not functional acceptance. Close the Sandbox to discard guest data.'
  }
  Write-QaNewText "$outputRoot\startup-result.json" ($result | ConvertTo-Json -Depth 5)
  Write-QaNewText "$localLogs\startup-result.json" ($result | ConvertTo-Json -Depth 5)
} catch {
  # Only this run's designated logs mapping is writable on the host.
  Write-QaNewText "$outputRoot\bootstrap-failed.json" (([ordered]@{ status = 'BLOCKED_PRE_ACCEPTANCE'; message = $_.Exception.Message; identity = $identity }) | ConvertTo-Json)
  throw
}
