Set-StrictMode -Version Latest

# QA-only helpers. Dot-sourcing this file performs no I/O.
function Get-QaLocalPath {
  param([string]$Path)
  if ([string]::IsNullOrWhiteSpace($Path) -or $Path -notmatch '^[A-Za-z]:[\\/]') {
    throw 'A fully qualified local drive path is required.'
  }
  if ($Path.Substring(2).Contains(':') -or $Path -match '(^|[\\/])\.\.?([\\/]|$)' -or $Path -match '[*?]') {
    throw 'Relative traversal, alternate streams and wildcard paths are refused.'
  }
  $full = [IO.Path]::GetFullPath($Path).TrimEnd('\')
  if ($full -match '^[A-Za-z]:$') { throw 'A drive root is not a QA input or output directory.' }
  return $full
}

function Assert-QaChildPath {
  param([string]$Path, [string]$Parent)
  $full = Get-QaLocalPath $Path
  $prefix = (Get-QaLocalPath $Parent) + '\'
  if (-not $full.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw "Path must be strictly inside its designated directory: $Path"
  }
  return $full
}

function Assert-QaPathChain {
  param([string]$Path, [switch]$Existing)
  $full = Get-QaLocalPath $Path
  $driveRoot = [IO.Path]::GetPathRoot($full)
  $drive = [IO.DriveInfo]::new($driveRoot)
  if (-not $drive.IsReady -or $drive.DriveType -ne [IO.DriveType]::Fixed) {
    throw "A ready fixed local drive is required: $full"
  }
  $part = $driveRoot
  foreach ($segment in $full.Substring($driveRoot.Length).Split('\')) {
    if (-not $segment) { continue }
    $part = Join-Path $part $segment
    if (-not (Test-Path -LiteralPath $part)) {
      if ($Existing) { throw "Missing path: $part" }
      continue
    }
    if (((Get-Item -LiteralPath $part -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw "Reparse points are refused: $part"
    }
  }
}

function Get-QaSha256Text {
  param([string]$Text)
  $sha = [Security.Cryptography.SHA256]::Create()
  try { return ([BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($Text)))).Replace('-', '').ToLowerInvariant() }
  finally { $sha.Dispose() }
}

function Write-QaNewText {
  param([string]$Path, [string]$Text)
  Assert-QaPathChain $Path
  $stream = [IO.File]::Open($Path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
  try {
    $bytes = [Text.UTF8Encoding]::new($false).GetBytes($Text)
    $stream.Write($bytes, 0, $bytes.Length)
  } finally { $stream.Dispose() }
}

function New-QaDirectory {
  param([string]$Path)
  Assert-QaPathChain $Path
  if (Test-Path -LiteralPath $Path) { throw "Refusing to reuse a directory: $Path" }
  New-Item -ItemType Directory -Path $Path -ErrorAction Stop | Out-Null
  Assert-QaPathChain $Path -Existing
}

function Get-QaTreeFiles {
  param([string]$Root)
  Assert-QaPathChain $Root -Existing
  $pending = [Collections.Generic.Stack[string]]::new()
  $pending.Push($Root)
  $count = 0
  while ($pending.Count -gt 0) {
    $directory = $pending.Pop()
    Assert-QaPathChain $directory -Existing
    foreach ($entry in Get-ChildItem -LiteralPath $directory -Force) {
      if (($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw "Reparse entry refused: $($entry.FullName)" }
      if ($entry.PSIsContainer) { $pending.Push($entry.FullName) }
      else {
        $count++
        if ($count -gt 20000) { throw 'QA input tree exceeds the bounded file count.' }
        $entry
      }
    }
  }
}

function Assert-QaRelativeInput {
  param([string]$Path)
  if ($Path -notmatch '^(app|runtime|fixtures)/[^\\:]+$' -and $Path -notin @('bootstrap.ps1', 'common.ps1', 'uia.ps1')) {
    throw "Unexpected manifest input: $Path"
  }
  if ($Path -match '(^|/)\.\.?(/|$)|//|[\x00-\x1f*?]' -or $Path.EndsWith('/') -or $Path -match '(^|/)[^/]*[ .](/|$)') {
    throw "Unsafe manifest-relative path: $Path"
  }
  foreach ($segment in $Path.Split('/')) {
    if ($segment -match '^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(\..*)?$') { throw 'Reserved Windows filename refused.' }
  }
}

function Assert-QaManifest {
  param([object]$Manifest)
  if ($Manifest.schemaVersion -ne 1 -or $Manifest.purpose -ne 'synthetic-native-ui-only' -or
      $Manifest.applicationIdentifier -ne 'local.codehangar.ux-acceptance' -or
      $Manifest.runId -notmatch '^\d{8}-\d{6}-[a-f0-9]{32}$' -or
      $Manifest.sourceCommit -notmatch '^[a-f0-9]{40}$' -or
      $Manifest.executableSha256 -notmatch '^[a-f0-9]{64}$') { throw 'Invalid QA manifest identity.' }
  $paths = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
  $total = [long]0
  if (@($Manifest.files).Count -lt 5 -or @($Manifest.files).Count -gt 20000) { throw 'Invalid manifest file count.' }
  foreach ($file in $Manifest.files) {
    Assert-QaRelativeInput ([string]$file.path)
    if (-not $paths.Add([string]$file.path) -or $file.sha256 -notmatch '^[a-f0-9]{64}$' -or $file.bytes -lt 0) {
      throw 'Duplicate input, invalid SHA-256, or invalid size.'
    }
    $total += [long]$file.bytes
  }
  if ($total -gt 4GB) { throw 'QA payload exceeds 4 GiB.' }
  foreach ($required in @('app/code-hangar-desktop.exe', 'runtime/msedgewebview2.exe', 'fixtures/README.md', 'bootstrap.ps1', 'common.ps1', 'uia.ps1')) {
    if (-not $paths.Contains($required)) { throw "Missing required QA input: $required" }
  }
  $exe = @($Manifest.files | Where-Object path -eq 'app/code-hangar-desktop.exe')[0]
  if ($exe.sha256 -cne $Manifest.executableSha256) { throw 'Executable hash differs from the manifest identity.' }
}

function Test-QaSandboxEvidence {
  param([string]$Identity, [string]$Manufacturer, [string]$Model, [bool]$HypervisorPresent)
  return ($Identity -match '^[^\\]+\\WDAGUtilityAccount$' -and
    $Manufacturer -eq 'Microsoft Corporation' -and $Model -eq 'Virtual Machine' -and $HypervisorPresent)
}

function Test-QaCatalogFileEvidence {
  param([string[]]$RelativeFileNames)
  # The shell-open inbox uses the production identifier even in the QA build.
  # Its directory is not evidence of an opened production catalog.
  return ($RelativeFileNames -contains 'codehangar.sqlite3' -or
    $RelativeFileNames -contains 'codehangar.sqlite3.key.dpapi')
}

function Assert-QaInitialLogLayout {
  param([object[]]$RootEntries, [object[]]$LogonEntries)
  if (@($RootEntries).Count -ne 1 -or $RootEntries[0].name -cne 'logon' -or
      -not $RootEntries[0].directory -or $RootEntries[0].reparse) {
    throw 'Initial output must contain only the ordinary logon directory created by the wrapper.'
  }
  if (@($LogonEntries).Count -ne 2) { throw 'Initial logon output must contain exactly stdout.log and stderr.log.' }
  $expected = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  [void]$expected.Add('stdout.log')
  [void]$expected.Add('stderr.log')
  foreach ($entry in $LogonEntries) {
    if ($entry.directory -or $entry.reparse -or -not $expected.Remove([string]$entry.name)) {
      throw 'Unexpected, duplicated or non-regular initial logon output.'
    }
  }
}

function New-QaSandboxXml {
  param([string]$InputPath, [string]$OutputPath, [string]$ManifestSha256, [bool]$EnableVGpu = $false)
  $inputFull = Get-QaLocalPath $InputPath
  $outputFull = Get-QaLocalPath $OutputPath
  if ($inputFull -eq $outputFull -or (Split-Path $inputFull -Leaf) -ne 'input' -or
      (Split-Path $outputFull -Leaf) -ne 'logs' -or (Split-Path $inputFull -Parent) -ne (Split-Path $outputFull -Parent) -or
      $ManifestSha256 -notmatch '^[a-f0-9]{64}$') { throw 'Only sibling input/logs mappings and a pinned manifest hash are allowed.' }
  $inputXml = [Security.SecurityElement]::Escape($inputFull)
  $outputXml = [Security.SecurityElement]::Escape($outputFull)
  # CMD creates the streams before PowerShell parses or authorizes the script.
  # mkdir fails for an existing logon directory; && prevents truncating old logs.
  # Fixed guest paths and the validated hexadecimal hash are the only inputs.
  # Process-only policy for locally authored, hash-verified QA scripts in the
  # disposable guest. No persistent policy write, Bypass or Unrestricted.
  $logonCommand = 'C:\Windows\System32\cmd.exe /d /v:off /s /c "mkdir C:\CodeHangarOutput\logon && C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe -NoProfile -WindowStyle Hidden -ExecutionPolicy RemoteSigned -File C:\CodeHangarInput\bootstrap.ps1 -ManifestSha256 ' + $ManifestSha256 + ' 1>C:\CodeHangarOutput\logon\stdout.log 2>C:\CodeHangarOutput\logon\stderr.log"'
  $logonXml = [Security.SecurityElement]::Escape($logonCommand)
  $vGpuMode = if ($EnableVGpu) { 'Enable' } else { 'Disable' }
  return @"
<Configuration>
  <VGpu>$vGpuMode</VGpu><Networking>Disable</Networking><MemoryInMB>4096</MemoryInMB>
  <AudioInput>Disable</AudioInput><VideoInput>Disable</VideoInput>
  <PrinterRedirection>Disable</PrinterRedirection><ClipboardRedirection>Disable</ClipboardRedirection>
  <MappedFolders>
    <MappedFolder><HostFolder>$inputXml</HostFolder><SandboxFolder>C:\CodeHangarInput</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>
    <MappedFolder><HostFolder>$outputXml</HostFolder><SandboxFolder>C:\CodeHangarOutput</SandboxFolder><ReadOnly>false</ReadOnly></MappedFolder>
  </MappedFolders>
  <LogonCommand><Command>$logonXml</Command></LogonCommand>
</Configuration>
"@
}
