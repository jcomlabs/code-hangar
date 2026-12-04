[CmdletBinding(DefaultParameterSetName = 'Run')]
param(
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')]
  [switch]$Run,
  [Parameter(Mandatory = $true, ParameterSetName = 'Verify')]
  [switch]$Verify,
  [Parameter(Mandatory = $true, ParameterSetName = 'SelfTest')]
  [switch]$SelfTest,
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')]
  [Parameter(Mandatory = $true, ParameterSetName = 'Verify')]
  [string]$OutputDirectory,
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')]
  [Parameter(Mandatory = $true, ParameterSetName = 'Verify')]
  [string]$QaPairDirectory,
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')]
  [Parameter(Mandatory = $true, ParameterSetName = 'Verify')]
  [ValidatePattern('^[0-9a-f]{64}$')]
  [string]$ExpectedQaPairReadySha256,
  [Parameter(ParameterSetName = 'Run')]
  [Parameter(ParameterSetName = 'Verify')]
  [string]$RepositoryRoot = (Split-Path -Parent $PSScriptRoot),
  [Parameter(Mandatory = $true, ParameterSetName = 'Verify')]
  [ValidateSet('Before', 'After')]
  [string]$ExpectedState
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$script:D5Utf8NoBom = [System.Text.UTF8Encoding]::new($false, $true)
$script:D5SelfTestActive = $false

if ($PSVersionTable.PSVersion.Major -lt 7) {
  throw 'PowerShell 7 or later is required.'
}
if (-not $IsWindows) {
  throw 'The D5 owner fixture requires Windows and an NTFS junction.'
}

. (Join-Path $PSScriptRoot 'packaging-common.ps1')

if (-not ('CodeHangarD5.NativeDirectory' -as [type])) {
  Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
namespace CodeHangarD5 {
  public static class NativeDirectory {
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool CreateDirectoryW(string path, IntPtr securityAttributes);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern SafeFileHandle CreateFileW(
      string fileName,
      uint desiredAccess,
      uint shareMode,
      IntPtr securityAttributes,
      uint creationDisposition,
      uint flagsAndAttributes,
      IntPtr templateFile
    );
  }
}
"@
}

function Get-D5FullPath {
  param([Parameter(Mandatory = $true)][string]$Path)
  return [System.IO.Path]::GetFullPath($Path).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
}

function ConvertTo-D5PowerShellLiteral {
  param([Parameter(Mandatory = $true)][string]$Value)
  if ($Value.IndexOf([char]0) -ge 0 -or $Value.Contains("`r") -or $Value.Contains("`n")) {
    throw 'A D5 verification command path contains an unsafe control character.'
  }
  return "'" + $Value.Replace("'", "''") + "'"
}

function Test-D5PathInside {
  param(
    [Parameter(Mandatory = $true)][string]$Parent,
    [Parameter(Mandatory = $true)][string]$Child
  )
  $parentFull = (Get-D5FullPath $Parent) + [System.IO.Path]::DirectorySeparatorChar
  $childFull = Get-D5FullPath $Child
  return $childFull.StartsWith($parentFull, [System.StringComparison]::OrdinalIgnoreCase)
}

function Assert-D5PlainPathChain {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$RequireLeaf
  )
  $full = Get-D5FullPath $Path
  $root = [System.IO.Path]::GetPathRoot($full)
  if ([string]::IsNullOrWhiteSpace($root)) { throw "$Label is not an absolute path: $Path" }
  $drive = [System.IO.DriveInfo]::new($root)
  if (-not $drive.IsReady -or $drive.DriveType -ne [System.IO.DriveType]::Fixed) {
    throw "$Label must be on a ready fixed local drive: $full"
  }
  $cursor = $root
  foreach ($segment in $full.Substring($root.Length).Split([System.IO.Path]::DirectorySeparatorChar)) {
    if ([string]::IsNullOrEmpty($segment)) { continue }
    $cursor = Join-Path $cursor $segment
    if (-not (Test-Path -LiteralPath $cursor)) {
      if ($RequireLeaf -or -not [string]::Equals($cursor, $full, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "$Label has a missing path component: $cursor"
      }
      continue
    }
    $item = Get-Item -LiteralPath $cursor -Force
    if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw "$Label crosses a reparse point: $cursor"
    }
  }
  if ($RequireLeaf -and -not (Test-Path -LiteralPath $full)) { throw "$Label is missing: $full" }
  return $full
}

function Assert-D5NoNamedStreams {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $streams = @(Get-CodeHangarReleasePathStreams -Path $Path -Label $Label)
  $named = @($streams | Where-Object { $_.Stream -cne ':$DATA' })
  if ($named.Count -ne 0) {
    throw "$Label has an unexpected alternate data stream: $($named.Stream -join ', ')"
  }
}

function Get-D5Sha256 {
  param([Parameter(Mandatory = $true)][string]$Path)
  return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Assert-D5ExactProperties {
  param(
    [Parameter(Mandatory = $true)]$Value,
    [Parameter(Mandatory = $true)][string[]]$Expected,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ($Value -isnot [pscustomobject]) { throw "$Label must be a JSON object." }
  $actual = @($Value.PSObject.Properties.Name)
  $missing = @($Expected | Where-Object { $_ -cnotin $actual })
  $extra = @($actual | Where-Object { $_ -cnotin $Expected })
  if ($missing.Count -ne 0 -or $extra.Count -ne 0) {
    throw "$Label has an unexpected property set (missing: $($missing -join ', '); extra: $($extra -join ', '))."
  }
}

function Assert-D5UniqueJsonProperties {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ($Element.ValueKind -eq [System.Text.Json.JsonValueKind]::Object) {
    $names = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    foreach ($property in $Element.EnumerateObject()) {
      if (-not $names.Add($property.Name)) { throw "$Label contains duplicate JSON property '$($property.Name)'." }
      Assert-D5UniqueJsonProperties -Element $property.Value -Label $Label
    }
  } elseif ($Element.ValueKind -eq [System.Text.Json.JsonValueKind]::Array) {
    foreach ($entry in $Element.EnumerateArray()) { Assert-D5UniqueJsonProperties -Element $entry -Label $Label }
  }
}

function Read-D5StrictJson {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label,
    [long]$MaximumBytes = 4MB
  )
  $full = Get-D5FullPath $Path
  $stream = $null
  try {
    $stream = [System.IO.FileStream]::new(
      $full,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    $item = Get-Item -LiteralPath $full -Force -ErrorAction Stop
    if ($item.PSIsContainer -or ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw "$Label must be a regular file."
    }
    Assert-D5NoNamedStreams -Path $item.FullName -Label $Label
    $length = $stream.Length
    if ($length -le 0 -or $length -gt $MaximumBytes -or $length -gt [int]::MaxValue) {
      throw "$Label has an invalid byte length: $length"
    }
    [byte[]]$bytes = [byte[]]::new([int]$length)
    $offset = 0
    while ($offset -lt $bytes.Length) {
      $read = $stream.Read($bytes, $offset, $bytes.Length - $offset)
      if ($read -eq 0) { throw "$Label ended while it was read." }
      $offset += $read
    }
    if ($stream.ReadByte() -ne -1 -or $stream.Length -ne $length) { throw "$Label changed while it was read." }
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
  }
  if ($bytes.Length -ge 3 -and $bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB -and $bytes[2] -eq 0xBF) {
    throw "$Label must be BOM-less UTF-8."
  }
  try { $text = $script:D5Utf8NoBom.GetString($bytes) } catch { throw "$Label is not strict UTF-8: $($_.Exception.Message)" }
  $document = $null
  try {
    $document = [System.Text.Json.JsonDocument]::Parse($text)
    Assert-D5UniqueJsonProperties -Element $document.RootElement -Label $Label
  } catch {
    if ($null -ne $document) { $document.Dispose() }
    throw
  }
  $document.Dispose()
  try { $value = $text | ConvertFrom-Json } catch { throw "$Label is not valid JSON: $($_.Exception.Message)" }
  return [pscustomobject]@{
    Value = $value
    Bytes = $bytes
    Length = [long]$bytes.Length
    Sha256 = [System.Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
    Path = $full
  }
}

function Get-D5QaPayloadInventory {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $fullRoot = Assert-D5PlainPathChain -Path $Root -Label $Label -RequireLeaf
  $rootItem = Get-Item -LiteralPath $fullRoot -Force -ErrorAction Stop
  if (-not $rootItem.PSIsContainer -or ($rootItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
    throw "$Label must be a plain directory."
  }
  Assert-D5NoNamedStreams -Path $fullRoot -Label $Label

  $pending = [System.Collections.Generic.Stack[string]]::new()
  $pending.Push($fullRoot)
  $directories = [System.Collections.Generic.List[string]]::new()
  $files = [System.Collections.Generic.List[object]]::new()
  while ($pending.Count -ne 0) {
    $directory = $pending.Pop()
    $directoryItem = Get-Item -LiteralPath $directory -Force -ErrorAction Stop
    if (-not $directoryItem.PSIsContainer -or ($directoryItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw "$Label directory became a reparse point or non-directory: $directory"
    }
    Assert-D5NoNamedStreams -Path $directory -Label "$Label directory"
    foreach ($child in @(Get-ChildItem -LiteralPath $directory -Force -ErrorAction Stop)) {
      $relative = [System.IO.Path]::GetRelativePath($fullRoot, $child.FullName).Replace('\', '/')
      if (($child.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw "$Label contains a reparse point: $relative"
      }
      Assert-D5NoNamedStreams -Path $child.FullName -Label "$Label item '$relative'"
      if ($child.PSIsContainer) {
        $directories.Add($relative)
        $pending.Push($child.FullName)
      } elseif ($relative -cne 'READY.json') {
        $evidence = Get-D5StableFileEvidence -Path $child.FullName -Label "$Label file '$relative'"
        $files.Add([pscustomobject][ordered]@{
            path = $relative
            bytes = $evidence.Length
            sha256 = $evidence.Sha256
          })
      }
    }
  }
  $orderedDirectories = @($directories | Sort-Object -CaseSensitive)
  $orderedFiles = @($files | Sort-Object -Property path -CaseSensitive)
  $digestInput = [ordered]@{
    directories = $orderedDirectories
    files = $orderedFiles
  } | ConvertTo-Json -Depth 5 -Compress
  return [pscustomobject]@{
    FileCount = $orderedFiles.Count
    InventorySha256 = [System.Convert]::ToHexString(
      [System.Security.Cryptography.SHA256]::HashData($script:D5Utf8NoBom.GetBytes($digestInput))
    ).ToLowerInvariant()
    Directories = $orderedDirectories
    Files = $orderedFiles
  }
}

function Get-D5StableFileEvidence {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $full = Get-D5FullPath $Path
  $stream = $null
  try {
    $stream = [System.IO.FileStream]::new(
      $full,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    $item = Get-Item -LiteralPath $full -Force -ErrorAction Stop
    if ($item.PSIsContainer -or ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw "$Label must be a regular file."
    }
    Assert-D5NoNamedStreams -Path $full -Label $Label
    $length = $stream.Length
    $algorithm = [System.Security.Cryptography.SHA256]::Create()
    try { $hash = $algorithm.ComputeHash($stream) } finally { $algorithm.Dispose() }
    if ($stream.Length -ne $length) { throw "$Label changed while it was read." }
    return [pscustomobject]@{
      Length = [long]$length
      Sha256 = [System.Convert]::ToHexString($hash).ToLowerInvariant()
    }
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
  }
}

function Open-D5FileReadLock {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $full = Get-D5FullPath $Path
  [void](Assert-D5PlainPathChain -Path $full -Label $Label -RequireLeaf)
  $item = Get-Item -LiteralPath $full -Force -ErrorAction Stop
  if ($item.PSIsContainer -or ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
    throw "$Label must be a regular file."
  }
  Assert-D5NoNamedStreams -Path $full -Label $Label
  return [System.IO.FileStream]::new(
    $full,
    [System.IO.FileMode]::Open,
    [System.IO.FileAccess]::Read,
    [System.IO.FileShare]::Read
  )
}

function Open-D5DirectoryCustodyLock {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$AllowReparseLeaf
  )
  $full = Get-D5FullPath $Path
  if ($AllowReparseLeaf) {
    [void](Assert-D5PlainPathChain -Path ([System.IO.Path]::GetDirectoryName($full)) -Label "$Label parent" -RequireLeaf)
  } else {
    [void](Assert-D5PlainPathChain -Path $full -Label $Label -RequireLeaf)
  }
  $item = Get-Item -LiteralPath $full -Force -ErrorAction Stop
  if (-not $item.PSIsContainer -or
      ((-not $AllowReparseLeaf) -and ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) -or
      ($AllowReparseLeaf -and ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -eq 0)) {
    throw "$Label must be a plain directory."
  }
  Assert-D5NoNamedStreams -Path $full -Label $Label
  $handle = [CodeHangarD5.NativeDirectory]::CreateFileW(
    $full,
    [uint32]2147483648,
    [uint32]0x00000003,
    [IntPtr]::Zero,
    [uint32]3,
    [uint32]0x02200000,
    [IntPtr]::Zero
  )
  if ($handle.IsInvalid) {
    $errorCode = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
    $handle.Dispose()
    throw "$Label could not be locked for finalization (Win32 $errorCode)."
  }
  return $handle
}

function Get-D5LockedStreamEvidence {
  param(
    [Parameter(Mandatory = $true)][System.IO.FileStream]$Stream,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $length = [long]$Stream.Length
  $Stream.Position = 0
  $algorithm = [System.Security.Cryptography.SHA256]::Create()
  try { $hash = $algorithm.ComputeHash($Stream) } finally { $algorithm.Dispose() }
  if ($Stream.Length -ne $length) { throw "$Label changed while its custody lock was held." }
  $Stream.Position = 0
  return [pscustomobject]@{
    Length = $length
    Sha256 = [System.Convert]::ToHexString($hash).ToLowerInvariant()
  }
}

function Assert-D5JsonString {
  param($Value, [Parameter(Mandatory = $true)][string]$Label)
  if ($Value -isnot [string] -or [string]::IsNullOrWhiteSpace($Value) -or ([string]$Value).IndexOf([char]0) -ge 0) {
    throw "$Label must be a non-empty JSON string without NUL."
  }
}

function Assert-D5JsonBoolean {
  param($Value, [Parameter(Mandatory = $true)][bool]$Expected, [Parameter(Mandatory = $true)][string]$Label)
  if ($Value -isnot [bool] -or [bool]$Value -ne $Expected) { throw "$Label must be the JSON boolean $Expected." }
}

function Assert-D5JsonInteger {
  param($Value, [Parameter(Mandatory = $true)][string]$Label)
  if ($Value -isnot [byte] -and $Value -isnot [int16] -and $Value -isnot [int32] -and
      $Value -isnot [int64] -and $Value -isnot [uint16] -and $Value -isnot [uint32] -and
      $Value -isnot [uint64]) { throw "$Label must be a JSON integer." }
  if ([decimal]$Value -lt 0) { throw "$Label must not be negative." }
}

function Assert-D5Sha256String {
  param($Value, [Parameter(Mandatory = $true)][string]$Label)
  if ($Value -isnot [string] -or [string]$Value -cnotmatch '^[0-9a-f]{64}$') {
    throw "$Label must be a lowercase SHA-256 string."
  }
}

function Assert-D5VerificationResult {
  param(
    [Parameter(Mandatory = $true)]$Value,
    [Parameter(Mandatory = $true)][ValidateSet('complete-candidate', 'complete')][string]$Mode,
    [Parameter(Mandatory = $true)][ValidateSet('Before', 'After')][string]$State,
    [Parameter(Mandatory = $true)]$Source,
    [Parameter(Mandatory = $true)]$QaPair,
    [Parameter(Mandatory = $true)]$ReadyEvidence,
    [Parameter(Mandatory = $true)]$InventoryEvidence,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $properties = @(
    'schema','mode','state','passed','ordinaryFiles','deletedOrdinaryFiles','keptJunctions',
    'junctionTargetMatches','readySha256','inventorySha256','qaPairReadySha256',
    'qaPairArtifactsSha256','qaPairPayloadFileCount','qaPairPayloadInventorySha256',
    'sourceHead','sourceTree','currentSourceRequired'
  )
  Assert-D5ExactProperties -Value $Value -Expected $properties -Label $Label
  foreach ($entry in @(
      @($Value.schema, "$Label.schema"), @($Value.mode, "$Label.mode"), @($Value.state, "$Label.state"),
      @($Value.sourceHead, "$Label.sourceHead"), @($Value.sourceTree, "$Label.sourceTree")
    )) { Assert-D5JsonString -Value $entry[0] -Label $entry[1] }
  foreach ($entry in @(
      @($Value.passed, $true, "$Label.passed"), @($Value.junctionTargetMatches, $true, "$Label.junctionTargetMatches"),
      @($Value.currentSourceRequired, $true, "$Label.currentSourceRequired")
    )) { Assert-D5JsonBoolean -Value $entry[0] -Expected $entry[1] -Label $entry[2] }
  foreach ($entry in @(
      @($Value.ordinaryFiles, "$Label.ordinaryFiles"), @($Value.deletedOrdinaryFiles, "$Label.deletedOrdinaryFiles"),
      @($Value.keptJunctions, "$Label.keptJunctions"), @($Value.qaPairPayloadFileCount, "$Label.qaPairPayloadFileCount")
    )) { Assert-D5JsonInteger -Value $entry[0] -Label $entry[1] }
  foreach ($entry in @(
      @($Value.readySha256, "$Label.readySha256"), @($Value.inventorySha256, "$Label.inventorySha256"),
      @($Value.qaPairReadySha256, "$Label.qaPairReadySha256"), @($Value.qaPairArtifactsSha256, "$Label.qaPairArtifactsSha256"),
      @($Value.qaPairPayloadInventorySha256, "$Label.qaPairPayloadInventorySha256")
    )) { Assert-D5Sha256String -Value $entry[0] -Label $entry[1] }
  $expectedOrdinary = if ($State -ceq 'Before') { 3 } else { 0 }
  $expectedDeleted = if ($State -ceq 'After') { 3 } else { 0 }
  if ([string]$Value.schema -cne 'codehangar/d5-owner-fixture-verification/4' -or
      [string]$Value.mode -cne $Mode -or [string]$Value.state -cne $State -or
      [long]$Value.ordinaryFiles -ne $expectedOrdinary -or [long]$Value.deletedOrdinaryFiles -ne $expectedDeleted -or
      [long]$Value.keptJunctions -ne 1 -or [string]$Value.readySha256 -cne [string]$ReadyEvidence.Sha256 -or
      [string]$Value.inventorySha256 -cne [string]$InventoryEvidence.Sha256 -or
      [string]$Value.qaPairReadySha256 -cne [string]$QaPair.Ready.Sha256 -or
      [string]$Value.qaPairArtifactsSha256 -cne [string]$QaPair.Artifacts.Sha256 -or
      [long]$Value.qaPairPayloadFileCount -ne [long]$QaPair.Payload.FileCount -or
      [string]$Value.qaPairPayloadInventorySha256 -cne [string]$QaPair.Payload.InventorySha256 -or
      [string]$Value.sourceHead -cne [string]$Source.Head -or [string]$Value.sourceTree -cne [string]$Source.Tree) {
    throw "$Label does not bind the exact D5 fixture, source and QA pair."
  }
}

function Open-D5GitCustody {
  param([Parameter(Mandatory = $true)][string]$Repository)

  $repo = Assert-D5PlainPathChain -Path $Repository -Label 'Repository root' -RequireLeaf
  $gitPath = Resolve-CodeHangarGitExecutable -RepoRoot $repo
  if ([string]::Equals($gitPath, $repo, [System.StringComparison]::OrdinalIgnoreCase) -or
      (Test-D5PathInside -Parent $repo -Child $gitPath)) {
    throw 'The Git executable must resolve outside the source repository.'
  }
  Assert-D5NoNamedStreams -Path $gitPath -Label 'Git executable'
  $stream = Open-D5FileReadLock -Path $gitPath -Label 'Git executable'
  try {
    $evidence = Get-D5LockedStreamEvidence -Stream $stream -Label 'Git executable'
    $result = [pscustomobject]@{ Path = $gitPath; Sha256 = $evidence.Sha256; Stream = $stream }
    $stream = $null
    return $result
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
  }
}

function Invoke-D5GitText {
  param(
    [Parameter(Mandatory = $true)][string]$Repository,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$Label,
    [string]$GitExecutable
  )
  $temporaryCustody = $null
  try {
    if ([string]::IsNullOrWhiteSpace($GitExecutable)) {
      $temporaryCustody = Open-D5GitCustody -Repository $Repository
      $GitExecutable = $temporaryCustody.Path
    }
    $gitPath = Assert-D5PlainPathChain -Path $GitExecutable -Label 'Git executable' -RequireLeaf
    $result = Invoke-CodeHangarBoundedChildProcess `
      -Executable $gitPath `
      -Arguments (@(
          '-C', $Repository,
          '--no-pager',
          '--no-replace-objects',
          '-c', 'core.fsmonitor=false',
          '-c', 'core.untrackedCache=false',
          '-c', 'submodule.recurse=false'
        ) + $Arguments) `
      -WorkingDirectory $Repository `
      -TimeoutMilliseconds 30000 `
      -MaximumStdoutBytes 65536 `
      -MaximumStderrBytes 65536 `
      -TrustedPathDirectories @([System.IO.Path]::GetDirectoryName($gitPath)) `
      -Label $Label
    $stdout = $script:D5Utf8NoBom.GetString($result.StdoutBytes)
    if ($stdout.IndexOf([char]0) -ge 0) { throw "$Label returned a NUL byte." }
    return $stdout.Trim()
  } finally {
    if ($null -ne $temporaryCustody) { $temporaryCustody.Stream.Dispose() }
  }
}

function Get-D5CleanSource {
  param(
    [Parameter(Mandatory = $true)][string]$Repository,
    [string]$GitExecutable
  )
  $repo = Assert-D5PlainPathChain -Path $Repository -Label 'Repository root' -RequireLeaf
  $top = Get-D5FullPath (Invoke-D5GitText -Repository $repo -Arguments @('rev-parse', '--show-toplevel') -Label 'Git root query' -GitExecutable $GitExecutable)
  if (-not [string]::Equals($repo, $top, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "-RepositoryRoot must be the exact Git worktree root: $top"
  }
  $status = Invoke-D5GitText -Repository $repo -Arguments @('status', '--porcelain=v1', '--untracked-files=all') -Label 'Git clean-source query' -GitExecutable $GitExecutable
  if (-not [string]::IsNullOrWhiteSpace($status)) { throw 'The source worktree is not clean; no D5 fixture was created.' }
  $head = (Invoke-D5GitText -Repository $repo -Arguments @('rev-parse', 'HEAD') -Label 'Git HEAD query' -GitExecutable $GitExecutable).ToLowerInvariant()
  $tree = (Invoke-D5GitText -Repository $repo -Arguments @('rev-parse', 'HEAD^{tree}') -Label 'Git tree query' -GitExecutable $GitExecutable).ToLowerInvariant()
  $branch = Invoke-D5GitText -Repository $repo -Arguments @('branch', '--show-current') -Label 'Git branch query' -GitExecutable $GitExecutable
  if ([string]::IsNullOrWhiteSpace($branch)) { $branch = '(detached)' }
  if ($head -cnotmatch '^[0-9a-f]{40,64}$' -or $tree -cnotmatch '^[0-9a-f]{40,64}$') {
    throw 'Git returned an invalid HEAD or tree identifier.'
  }
  return [pscustomobject]@{ Root = $repo; Head = $head; Tree = $tree; Branch = $branch }
}

function Open-D5CurrentSourceCustody {
  param(
    [Parameter(Mandatory = $true)]$Source,
    [Parameter(Mandatory = $true)][string]$GitExecutable
  )

  $locks = [System.Collections.Generic.List[object]]::new()
  try {
    $listed = Invoke-D5GitText -Repository $Source.Root -GitExecutable $GitExecutable `
      -Arguments @('ls-files', '--cached', '--full-name') -Label 'Git tracked-source inventory query'
    $paths = @($listed -split '\r?\n' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
    if ($paths.Count -eq 0) { throw 'The current source has no tracked files.' }
    $orderedPaths = @($paths | Sort-Object -CaseSensitive -Unique)
    if ($orderedPaths.Count -ne $paths.Count) { throw 'The current source tracked-file inventory is ambiguous.' }

    $records = [System.Collections.Generic.List[object]]::new()
    foreach ($relative in $orderedPaths) {
      if ([System.IO.Path]::IsPathRooted($relative) -or $relative.Contains('\') -or
          $relative.Contains(':') -or $relative -eq '..' -or
          $relative.StartsWith('../', [System.StringComparison]::Ordinal)) {
        throw "The current source contains an unsafe tracked path: '$relative'"
      }
      $full = [System.IO.Path]::GetFullPath((Join-Path $Source.Root $relative.Replace('/', '\')))
      if (-not (Test-D5PathInside -Parent $Source.Root -Child $full)) {
        throw "The current source tracked path escaped the repository: '$relative'"
      }
      $stream = Open-D5FileReadLock -Path $full -Label "Current source tracked file '$relative'"
      $evidence = Get-D5LockedStreamEvidence -Stream $stream -Label "Current source tracked file '$relative'"
      $locks.Add([pscustomobject]@{
          Stream = $stream
          Path = $full
          RelativePath = $relative
          Length = $evidence.Length
          Sha256 = $evidence.Sha256
        })
      $records.Add([pscustomobject][ordered]@{
          path = $relative
          bytes = [long]$evidence.Length
          sha256 = [string]$evidence.Sha256
        })
    }
    $canonicalFiles = @($records) | ConvertTo-Json -Depth 4 -Compress
    $filesSha256 = [System.Convert]::ToHexString(
      [System.Security.Cryptography.SHA256]::HashData($script:D5Utf8NoBom.GetBytes($canonicalFiles))
    ).ToLowerInvariant()
    $snapshot = [pscustomobject][ordered]@{
      schema = 'codehangar/d5-current-source-snapshot/1'
      branch = [string]$Source.Branch
      head = [string]$Source.Head
      tree = [string]$Source.Tree
      trackedFileCount = [long]$records.Count
      trackedFilesSha256 = $filesSha256
      files = @($records)
    }
    $rechecked = Get-D5CleanSource -Repository $Source.Root -GitExecutable $GitExecutable
    if ($rechecked.Head -cne $Source.Head -or $rechecked.Tree -cne $Source.Tree -or
        $rechecked.Branch -cne $Source.Branch) {
      throw 'The clean source changed while tracked-file custody was being acquired.'
    }
    return [pscustomobject]@{ Snapshot = $snapshot; Locks = $locks }
  } catch {
    for ($index = $locks.Count - 1; $index -ge 0; $index--) { $locks[$index].Stream.Dispose() }
    throw
  }
}

function Assert-D5CurrentSourceCustodyState {
  param([Parameter(Mandatory = $true)]$Custody)
  foreach ($entry in $Custody.Locks) {
    $evidence = Get-D5LockedStreamEvidence -Stream $entry.Stream -Label "Current source tracked file '$($entry.RelativePath)'"
    if ($evidence.Length -ne [long]$entry.Length -or $evidence.Sha256 -cne [string]$entry.Sha256 -or
        -not [string]::Equals((Get-D5FullPath $entry.Path), (Get-D5FullPath $entry.Stream.Name), [System.StringComparison]::OrdinalIgnoreCase)) {
      throw "Current source tracked-file custody changed: $($entry.RelativePath)"
    }
  }
  return $true
}

function Close-D5CurrentSourceCustody {
  param($Custody)
  if ($null -eq $Custody) { return }
  for ($index = $Custody.Locks.Count - 1; $index -ge 0; $index--) {
    $Custody.Locks[$index].Stream.Dispose()
  }
}

function Read-D5QaPair {
  param(
    [Parameter(Mandatory = $true)][string]$Directory,
    [Parameter(Mandatory = $true)]$Source
  )
  $root = Assert-D5PlainPathChain -Path $Directory -Label 'QA pair directory' -RequireLeaf
  if (-not (Test-Path -LiteralPath $root -PathType Container)) { throw 'The QA pair path is not a directory.' }
  $ready = Read-D5StrictJson -Path (Join-Path $root 'READY.json') -Label 'QA pair READY.json' -MaximumBytes 64KB
  $artifacts = Read-D5StrictJson -Path (Join-Path $root 'artifacts.json') -Label 'QA pair artifacts.json' -MaximumBytes 4MB
  Assert-D5ExactProperties -Value $ready.Value -Expected @(
    'schema', 'label', 'sourceHead', 'sourceTree', 'artifactsSha256', 'payloadFileCount', 'payloadInventorySha256'
  ) -Label 'QA pair READY.json'
  if ($artifacts.Value -isnot [pscustomobject] -or $artifacts.Value.source -isnot [pscustomobject] -or
      $artifacts.Value.finalization -isnot [pscustomobject] -or
      $ready.Value.schema -isnot [string] -or $ready.Value.schema -cne 'codehangar/qa-pair-ready/1' -or
      $ready.Value.label -isnot [string] -or $ready.Value.sourceHead -isnot [string] -or
      $ready.Value.sourceTree -isnot [string] -or $ready.Value.artifactsSha256 -isnot [string] -or
      $ready.Value.payloadFileCount -isnot [long] -or $ready.Value.payloadFileCount -le 0 -or
      $ready.Value.payloadInventorySha256 -isnot [string] -or
      $artifacts.Value.schema -isnot [string] -or $artifacts.Value.schema -cne 'codehangar/qa-pair/2' -or
      $artifacts.Value.schemaVersion -isnot [long] -or $artifacts.Value.schemaVersion -ne 2 -or
      $artifacts.Value.label -isnot [string] -or $artifacts.Value.source.branch -isnot [string] -or
      $artifacts.Value.source.head -isnot [string] -or $artifacts.Value.source.tree -isnot [string] -or
      $artifacts.Value.qaOnly -isnot [bool] -or -not $artifacts.Value.qaOnly -or
      $artifacts.Value.installer -isnot [bool] -or $artifacts.Value.installer -or
      $artifacts.Value.signed -isnot [bool] -or $artifacts.Value.signed) {
    throw 'The QA pair is not a finalized unsigned QA pair using the expected schemas.'
  }
  if ([string]$ready.Value.artifactsSha256 -cne $artifacts.Sha256) { throw 'QA pair READY.json does not bind the exact artifacts.json bytes.' }
  if ([string]::IsNullOrWhiteSpace([string]$ready.Value.label) -or
      [string]$ready.Value.label -cne [string]$artifacts.Value.label) {
    throw 'QA pair READY.json and artifacts.json do not have the same non-empty label.'
  }
  foreach ($entry in @(
      @('READY source HEAD', [string]$ready.Value.sourceHead, [string]$Source.Head),
      @('READY source tree', [string]$ready.Value.sourceTree, [string]$Source.Tree),
      @('artifacts source HEAD', [string]$artifacts.Value.source.head, [string]$Source.Head),
      @('artifacts source tree', [string]$artifacts.Value.source.tree, [string]$Source.Tree)
    )) {
    if ([string]$entry[1] -cne [string]$entry[2]) { throw "The QA pair $($entry[0]) does not match the current source." }
  }
  foreach ($name in @('cleanBeforeBuild', 'cleanAfterBuild', 'snapshotVerifiedAfterBuild', 'sourceReadLockedDuringBuild')) {
    if ($artifacts.Value.source.$name -isnot [bool] -or -not $artifacts.Value.source.$name) {
      throw "QA pair artifacts.json does not affirm source.$name."
    }
  }
  if ([string]$artifacts.Value.source.branch -cne [string]$Source.Branch) {
    throw 'QA pair artifacts.json source branch does not match the current source branch.'
  }
  if ([string]$artifacts.Value.finalization.readyMarker -cne 'READY.json' -or
      $artifacts.Value.finalization.exactFileSetRequired -isnot [bool] -or
      -not $artifacts.Value.finalization.exactFileSetRequired -or
      $artifacts.Value.finalization.payloadReadLockedDuringFinalVerification -isnot [bool] -or
      -not $artifacts.Value.finalization.payloadReadLockedDuringFinalVerification) {
    throw 'QA pair artifacts.json is not finalized with an exact-file-set READY marker.'
  }
  $payload = Get-D5QaPayloadInventory -Root $root -Label 'QA pair payload'
  if ([long]$ready.Value.payloadFileCount -ne [long]$payload.FileCount -or
      [string]$ready.Value.payloadInventorySha256 -cnotmatch '^[0-9a-f]{64}$' -or
      [string]$ready.Value.payloadInventorySha256 -cne [string]$payload.InventorySha256) {
    throw 'QA pair READY.json does not match the exact current payload inventory.'
  }
  return [pscustomobject]@{ Root = $root; Ready = $ready; Artifacts = $artifacts; Payload = $payload }
}

function Assert-D5QaPairCustodyState {
  param([Parameter(Mandatory = $true)]$Custody)

  foreach ($entry in $Custody.FileLocks) {
    $evidence = Get-D5LockedStreamEvidence -Stream $entry.Stream -Label "QA pair file '$($entry.RelativePath)'"
    if ($evidence.Length -ne [long]$entry.Length -or $evidence.Sha256 -cne [string]$entry.Sha256 -or
        -not [string]::Equals((Get-D5FullPath $entry.Path), (Get-D5FullPath $entry.Stream.Name), [System.StringComparison]::OrdinalIgnoreCase)) {
      throw "QA pair file custody changed: $($entry.RelativePath)"
    }
  }

  $current = Read-D5QaPair -Directory $Custody.Expected.Root -Source $Custody.Source
  if ($current.Ready.Length -ne $Custody.Expected.Ready.Length -or
      $current.Ready.Sha256 -cne $Custody.Expected.Ready.Sha256 -or
      $current.Artifacts.Length -ne $Custody.Expected.Artifacts.Length -or
      $current.Artifacts.Sha256 -cne $Custody.Expected.Artifacts.Sha256 -or
      [long]$current.Payload.FileCount -ne [long]$Custody.Expected.Payload.FileCount -or
      [string]$current.Payload.InventorySha256 -cne [string]$Custody.Expected.Payload.InventorySha256) {
    throw 'The exact source-bound QA pair changed while continuous custody was held.'
  }
  return $true
}

function Open-D5QaPairCustody {
  param(
    [Parameter(Mandatory = $true)]$QaPair,
    [Parameter(Mandatory = $true)]$Source
  )

  $directoryLocks = [System.Collections.Generic.List[System.IDisposable]]::new()
  $fileLocks = [System.Collections.Generic.List[object]]::new()
  try {
    foreach ($relativeDirectory in @('') + @($QaPair.Payload.Directories)) {
      $directoryPath = if ([string]::IsNullOrEmpty([string]$relativeDirectory)) {
        $QaPair.Root
      } else {
        Join-Path $QaPair.Root ([string]$relativeDirectory).Replace('/', '\')
      }
      $directoryLocks.Add((Open-D5DirectoryCustodyLock -Path $directoryPath -Label "QA pair directory '$relativeDirectory'"))
    }

    $expectedFiles = [System.Collections.Generic.List[object]]::new()
    $expectedFiles.Add([pscustomobject]@{
        RelativePath = 'READY.json'
        Path = $QaPair.Ready.Path
        Length = [long]$QaPair.Ready.Length
        Sha256 = [string]$QaPair.Ready.Sha256
      })
    foreach ($record in @($QaPair.Payload.Files)) {
      $expectedFiles.Add([pscustomobject]@{
          RelativePath = [string]$record.path
          Path = Join-Path $QaPair.Root ([string]$record.path).Replace('/', '\')
          Length = [long]$record.bytes
          Sha256 = [string]$record.sha256
        })
    }

    foreach ($expected in $expectedFiles) {
      $stream = Open-D5FileReadLock -Path $expected.Path -Label "QA pair file '$($expected.RelativePath)'"
      $evidence = Get-D5LockedStreamEvidence -Stream $stream -Label "QA pair file '$($expected.RelativePath)'"
      if ($evidence.Length -ne $expected.Length -or $evidence.Sha256 -cne $expected.Sha256) {
        $stream.Dispose()
        throw "QA pair file changed before continuous custody was acquired: $($expected.RelativePath)"
      }
      $fileLocks.Add([pscustomobject]@{
          Stream = $stream
          RelativePath = $expected.RelativePath
          Path = $expected.Path
          Length = $expected.Length
          Sha256 = $expected.Sha256
        })
    }

    $custody = [pscustomobject]@{
      Expected = $QaPair
      Source = $Source
      DirectoryLocks = $directoryLocks
      FileLocks = $fileLocks
    }
    [void](Assert-D5QaPairCustodyState -Custody $custody)
    return $custody
  } catch {
    for ($index = $fileLocks.Count - 1; $index -ge 0; $index--) { $fileLocks[$index].Stream.Dispose() }
    for ($index = $directoryLocks.Count - 1; $index -ge 0; $index--) { $directoryLocks[$index].Dispose() }
    throw
  }
}

function Close-D5QaPairCustody {
  param($Custody)
  if ($null -eq $Custody) { return }
  for ($index = $Custody.FileLocks.Count - 1; $index -ge 0; $index--) { $Custody.FileLocks[$index].Stream.Dispose() }
  for ($index = $Custody.DirectoryLocks.Count - 1; $index -ge 0; $index--) { $Custody.DirectoryLocks[$index].Dispose() }
}

function Write-D5NewBytes {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][byte[]]$Bytes
  )
  $stream = [System.IO.FileStream]::new(
    $Path,
    [System.IO.FileMode]::CreateNew,
    [System.IO.FileAccess]::Write,
    [System.IO.FileShare]::None,
    4096,
    [System.IO.FileOptions]::WriteThrough
  )
  try {
    $stream.Write($Bytes, 0, $Bytes.Length)
    $stream.Flush($true)
  } finally { $stream.Dispose() }
}

function New-D5ExclusiveDirectory {
  param([Parameter(Mandatory = $true)][string]$Path)
  if (-not [CodeHangarD5.NativeDirectory]::CreateDirectoryW($Path, [IntPtr]::Zero)) {
    $errorCode = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
    if ($errorCode -in @(80, 183)) { throw "The directory already exists; nothing was overwritten: $Path" }
    throw "Could not create the new directory '$Path' (Win32 $errorCode)."
  }
  return Get-Item -LiteralPath $Path -Force
}

function Write-D5NewText {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Text
  )
  Write-D5NewBytes -Path $Path -Bytes $script:D5Utf8NoBom.GetBytes($Text)
}

function Write-D5AtomicJson {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)]$Value,
    [int]$Depth = 12
  )
  $temporary = "$Path.$([Guid]::NewGuid().ToString('N')).tmp"
  try {
    Write-D5NewText -Path $temporary -Text (($Value | ConvertTo-Json -Depth $Depth) + "`n")
    [System.IO.File]::Move($temporary, $Path)
  } finally {
    if (Test-Path -LiteralPath $temporary) { [System.IO.File]::Delete($temporary) }
  }
}

function Get-D5FileRecord {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][ValidateSet('project', 'evidence', 'qa-pair')][string]$Role
  )
  $item = Get-Item -LiteralPath $Path -Force
  if ($item.PSIsContainer -or ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
    throw "A fixture file is not an ordinary file: $Path"
  }
  Assert-D5NoNamedStreams -Path $item.FullName -Label 'Fixture file'
  return [ordered]@{
    relativePath = [System.IO.Path]::GetRelativePath($Root, $item.FullName).Replace('\', '/')
    role = $Role
    bytes = [long]$item.Length
    sha256 = Get-D5Sha256 $item.FullName
  }
}

function New-D5VerifierText {
  param(
    [Parameter(Mandatory = $true)]$Source,
    [Parameter(Mandatory = $true)]$QaPair,
    [Parameter(Mandatory = $true)][string]$ProjectRoot,
    [Parameter(Mandatory = $true)]$GitCustody,
    [Parameter(Mandatory = $true)]$SourceCustody,
    [Parameter(Mandatory = $true)][string]$PrecheckCommand,
    [Parameter(Mandatory = $true)][string]$PostcheckCommand
  )
  $template = @'
[CmdletBinding()]
param(
  [Parameter(Mandatory = $true)]
  [ValidateSet('Before', 'After')]
  [string]$ExpectedState,
  [switch]$RequireCurrentSource,
  [Parameter(DontShow = $true)]
  [switch]$PreFinalization
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$utf8 = [System.Text.UTF8Encoding]::new($false, $true)
if ($PSVersionTable.PSVersion.Major -lt 7 -or -not $IsWindows) { throw 'PowerShell 7 on Windows is required.' }
$fixtureRoot = [System.IO.Path]::GetFullPath((Split-Path -Parent $PSCommandPath)).TrimEnd('\')
$expectedRepositoryRoot = $utf8.GetString([System.Convert]::FromBase64String('__REPOSITORY_ROOT_B64__'))
$expectedQaPairRoot = $utf8.GetString([System.Convert]::FromBase64String('__QA_PAIR_ROOT_B64__'))
$expectedHead = '__SOURCE_HEAD__'
$expectedTree = '__SOURCE_TREE__'
$expectedGitPath = $utf8.GetString([System.Convert]::FromBase64String('__GIT_PATH_B64__'))
$expectedGitSha256 = '__GIT_SHA256__'
$expectedSourceSnapshotJson = $utf8.GetString([System.Convert]::FromBase64String('__SOURCE_SNAPSHOT_B64__'))
$expectedSourceSnapshot = $expectedSourceSnapshotJson | ConvertFrom-Json
$expectedProjectRoot = $utf8.GetString([System.Convert]::FromBase64String('__PROJECT_ROOT_B64__'))
$expectedQaReadySha256 = '__QA_READY_SHA256__'
$expectedQaArtifactsSha256 = '__QA_ARTIFACTS_SHA256__'
$expectedPrecheckCommand = $utf8.GetString([System.Convert]::FromBase64String('__PRECHECK_COMMAND_B64__'))
$expectedPostcheckCommand = $utf8.GetString([System.Convert]::FromBase64String('__POSTCHECK_COMMAND_B64__'))
$canonicalReadyPath = [System.IO.Path]::GetFullPath((Join-Path $fixtureRoot 'READY.json'))
$finalVerificationPath = [System.IO.Path]::GetFullPath((Join-Path $fixtureRoot 'final-verification.json'))
$finalizedPath = [System.IO.Path]::GetFullPath((Join-Path $fixtureRoot 'FINALIZED.json'))
if ($null -eq ('CodeHangarD5VerifierBoundedStream' -as [type])) {
  Add-Type -TypeDefinition @"
using System;
using System.IO;
using System.Threading;
using System.Threading.Tasks;
public sealed class CodeHangarD5VerifierBoundedStream : MemoryStream
{
    private readonly long maximumLength;
    public CodeHangarD5VerifierBoundedStream(long maximumLength)
    {
        if (maximumLength <= 0) throw new ArgumentOutOfRangeException(nameof(maximumLength));
        this.maximumLength = maximumLength;
    }
    private void Guard(int count)
    {
        if (count < 0 || Length > maximumLength - count)
            throw new IOException("The D5 verifier child exceeded its bounded output limit.");
    }
    public override void Write(byte[] buffer, int offset, int count) { Guard(count); base.Write(buffer, offset, count); }
    public override void WriteByte(byte value) { Guard(1); base.WriteByte(value); }
    public override Task WriteAsync(byte[] buffer, int offset, int count, CancellationToken cancellationToken)
    { Guard(count); return base.WriteAsync(buffer, offset, count, cancellationToken); }
    public override ValueTask WriteAsync(ReadOnlyMemory<byte> buffer, CancellationToken cancellationToken = default)
    { Guard(buffer.Length); return base.WriteAsync(buffer, cancellationToken); }
}
"@
}
if ($null -eq ('CodeHangarD5VerifierJob' -as [type])) {
  Add-Type -TypeDefinition @"
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
public static class CodeHangarD5VerifierJob
{
    private const uint JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x00002000;
    private const int JobObjectExtendedLimitInformation = 9;
    [StructLayout(LayoutKind.Sequential)] private struct JOBOBJECT_BASIC_LIMIT_INFORMATION
    {
        public long PerProcessUserTimeLimit; public long PerJobUserTimeLimit; public uint LimitFlags;
        public UIntPtr MinimumWorkingSetSize; public UIntPtr MaximumWorkingSetSize;
        public uint ActiveProcessLimit; public UIntPtr Affinity; public uint PriorityClass; public uint SchedulingClass;
    }
    [StructLayout(LayoutKind.Sequential)] private struct IO_COUNTERS
    {
        public ulong ReadOperationCount; public ulong WriteOperationCount; public ulong OtherOperationCount;
        public ulong ReadTransferCount; public ulong WriteTransferCount; public ulong OtherTransferCount;
    }
    [StructLayout(LayoutKind.Sequential)] private struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION
    {
        public JOBOBJECT_BASIC_LIMIT_INFORMATION BasicLimitInformation; public IO_COUNTERS IoInfo;
        public UIntPtr ProcessMemoryLimit; public UIntPtr JobMemoryLimit;
        public UIntPtr PeakProcessMemoryUsed; public UIntPtr PeakJobMemoryUsed;
    }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr CreateJobObject(IntPtr securityAttributes, string name);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool SetInformationJobObject(IntPtr job, int infoClass, IntPtr info, uint length);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool CloseHandle(IntPtr handle);
    public static IntPtr CreateKillOnClose()
    {
        IntPtr job = CreateJobObject(IntPtr.Zero, null);
        if (job == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not create the D5 verifier job.");
        var limits = new JOBOBJECT_EXTENDED_LIMIT_INFORMATION();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        int size = Marshal.SizeOf<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>();
        IntPtr buffer = Marshal.AllocHGlobal(size);
        try {
            Marshal.StructureToPtr(limits, buffer, false);
            if (!SetInformationJobObject(job, JobObjectExtendedLimitInformation, buffer, (uint)size)) {
                int error = Marshal.GetLastWin32Error(); CloseHandle(job);
                throw new Win32Exception(error, "Could not configure the D5 verifier job.");
            }
            return job;
        } finally { Marshal.FreeHGlobal(buffer); }
    }
    public static void Assign(IntPtr job, IntPtr process)
    {
        if (!AssignProcessToJobObject(job, process))
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not assign Git to the D5 verifier job.");
    }
    public static void Close(IntPtr job) { if (job != IntPtr.Zero) CloseHandle(job); }
}
"@
}
if ($null -eq ('CodeHangarD5VerifierDirectory' -as [type])) {
  Add-Type -TypeDefinition @"
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
public static class CodeHangarD5VerifierDirectory
{
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle CreateFileW(
        string fileName, uint desiredAccess, uint shareMode, IntPtr securityAttributes,
        uint creationDisposition, uint flagsAndAttributes, IntPtr templateFile);
    public static SafeFileHandle Open(string path)
    {
        SafeFileHandle handle = CreateFileW(path, 0x80000000u, 0x00000003u, IntPtr.Zero, 3u, 0x02000000u, IntPtr.Zero);
        if (handle.IsInvalid) {
            int error = Marshal.GetLastWin32Error(); handle.Dispose();
            throw new Win32Exception(error, "Could not lock a D5 verifier directory.");
        }
        return handle;
    }
}
"@
}
if ($PreFinalization) {
  if ($ExpectedState -cne 'Before' -or -not $RequireCurrentSource) {
    throw 'Pre-finalization verification is internal, Before-only, and requires the current source.'
  }
  if ((Test-Path -LiteralPath $finalVerificationPath) -or (Test-Path -LiteralPath $finalizedPath)) {
    throw 'Pre-finalization verification refuses an already finalized fixture.'
  }
} elseif (-not (Test-Path -LiteralPath $finalVerificationPath -PathType Leaf) -or
          -not (Test-Path -LiteralPath $finalizedPath -PathType Leaf)) {
  throw 'Normal D5 verification requires final-verification.json and FINALIZED.json.'
}

function Assert-NoStreams([string]$Path, [string]$Label) {
  $full = [System.IO.Path]::GetFullPath($Path)
  if ($full.StartsWith('\\', [System.StringComparison]::Ordinal)) {
    throw "$Label stream inventory requires a canonical local DOS path."
  }
  try {
    $named = @(
      Get-Item -LiteralPath ('\\?\' + $full) -Stream * -Force -ErrorAction Stop |
        Where-Object { $_.Stream -cne ':$DATA' }
    )
  } catch {
    throw [System.InvalidOperationException]::new(
      "$Label alternate-data-stream inventory failed: $full",
      $_.Exception
    )
  }
  if ($named.Count -ne 0) { throw "$Label has an unexpected alternate data stream: $($named.Stream -join ', ')" }
}
function Assert-PlainPathChain([string]$Path, [string]$Label) {
  $full = [System.IO.Path]::GetFullPath($Path).TrimEnd('\')
  $root = [System.IO.Path]::GetPathRoot($full)
  $drive = [System.IO.DriveInfo]::new($root)
  if (-not $drive.IsReady -or $drive.DriveType -ne [System.IO.DriveType]::Fixed) { throw "$Label must be on a fixed local drive." }
  $cursor = $root
  foreach ($segment in $full.Substring($root.Length).Split('\')) {
    if ([string]::IsNullOrEmpty($segment)) { continue }
    $cursor = Join-Path $cursor $segment
    $item = Get-Item -LiteralPath $cursor -Force -ErrorAction Stop
    if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) { throw "$Label crosses a reparse point: $cursor" }
  }
  return $full
}
function Open-DirectoryCustody([string]$Path, [string]$Label) {
  $full = Assert-PlainPathChain $Path $Label
  $item = Get-Item -LiteralPath $full -Force -ErrorAction Stop
  if (-not $item.PSIsContainer -or ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
    throw "$Label must be a plain directory."
  }
  Assert-NoStreams $full $Label
  return [CodeHangarD5VerifierDirectory]::Open($full)
}
function Test-PathInside([string]$Parent, [string]$Child) {
  $relative = [System.IO.Path]::GetRelativePath(
    [System.IO.Path]::GetFullPath($Parent),
    [System.IO.Path]::GetFullPath($Child)
  )
  return $relative -eq '.' -or (
    -not $relative.StartsWith("..$([System.IO.Path]::DirectorySeparatorChar)") -and
    -not [System.IO.Path]::IsPathRooted($relative)
  )
}
function Open-GitCustody {
  $gitPath = Assert-PlainPathChain $expectedGitPath 'Bound Git executable'
  $item = Get-Item -LiteralPath $gitPath -Force -ErrorAction Stop
  if ($item.PSIsContainer -or (Test-PathInside $fixtureRoot $gitPath) -or
      (Test-PathInside $expectedRepositoryRoot $gitPath)) {
    throw 'The bound Git executable must be a regular file outside the fixture and source repository.'
  }
  Assert-NoStreams $gitPath 'Bound Git executable'
  $signature = Get-AuthenticodeSignature -LiteralPath $gitPath
  if ($signature.Status -ne [System.Management.Automation.SignatureStatus]::Valid) {
    throw 'The bound Git executable no longer has a valid Authenticode signature.'
  }
  $stream = $null
  try {
    $stream = [System.IO.FileStream]::new(
      $gitPath,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    $length = [long]$stream.Length
    $algorithm = [System.Security.Cryptography.SHA256]::Create()
    try { $hash = $algorithm.ComputeHash($stream) } finally { $algorithm.Dispose() }
    if ($stream.Length -ne $length -or
        [System.Convert]::ToHexString($hash).ToLowerInvariant() -cne $expectedGitSha256) {
      throw 'The bound Git executable no longer matches the fixture SHA-256.'
    }
    $result = $stream
    $stream = $null
    return $result
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
  }
}
function Open-ExactFileCustody([string]$Path, [long]$ExpectedLength, [string]$ExpectedSha256, [string]$Label) {
  $full = Assert-PlainPathChain $Path $Label
  $item = Get-Item -LiteralPath $full -Force -ErrorAction Stop
  if ($item.PSIsContainer -or ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
    throw "$Label must be a regular file."
  }
  Assert-NoStreams $full $Label
  $stream = $null
  try {
    $stream = [System.IO.FileStream]::new($full, 'Open', 'Read', 'Read')
    $length = [long]$stream.Length
    $algorithm = [System.Security.Cryptography.SHA256]::Create()
    try { $hash = $algorithm.ComputeHash($stream) } finally { $algorithm.Dispose() }
    $sha256 = [System.Convert]::ToHexString($hash).ToLowerInvariant()
    $stream.Position = 0
    if ($length -ne $ExpectedLength -or $sha256 -cne $ExpectedSha256) {
      throw "$Label does not match its source-custody record."
    }
    $result = $stream; $stream = $null; return $result
  } finally { if ($null -ne $stream) { $stream.Dispose() } }
}
function Assert-CurrentSourceGitState {
  $top = [System.IO.Path]::GetFullPath((Invoke-GitText @('rev-parse','--show-toplevel') 'Git root query')).TrimEnd('\')
  if (-not [string]::Equals($top, $expectedRepositoryRoot, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw 'The current Git worktree root differs from the bound source.'
  }
  $headBefore = (Invoke-GitText @('rev-parse','HEAD') 'Git HEAD query').ToLowerInvariant()
  $treeBefore = (Invoke-GitText @('rev-parse','HEAD^{tree}') 'Git tree query').ToLowerInvariant()
  $branch = Invoke-GitText @('branch','--show-current') 'Git branch query'
  if ([string]::IsNullOrWhiteSpace($branch)) { $branch = '(detached)' }
  $status = Invoke-GitText @('status','--porcelain=v1','--untracked-files=all') 'Git clean-source query'
  if (-not [string]::IsNullOrWhiteSpace($status)) { throw 'The current source worktree is not clean.' }
  if ($headBefore -cne $expectedHead -or $treeBefore -cne $expectedTree -or
      $branch -cne [string]$expectedSourceSnapshot.branch) {
    throw 'The current clean source does not match the fixture branch/HEAD/tree.'
  }
  $headAfter = (Invoke-GitText @('rev-parse','HEAD') 'Final Git HEAD query').ToLowerInvariant()
  $treeAfter = (Invoke-GitText @('rev-parse','HEAD^{tree}') 'Final Git tree query').ToLowerInvariant()
  if ($headAfter -cne $headBefore -or $treeAfter -cne $treeBefore) {
    throw 'The current source changed while its Git identity was being verified.'
  }
}
function Open-CurrentSourceCustody {
  Assert-ExactProperties $expectedSourceSnapshot @('schema','branch','head','tree','trackedFileCount','trackedFilesSha256','files') 'Embedded current-source snapshot'
  if ([string]$expectedSourceSnapshot.schema -cne 'codehangar/d5-current-source-snapshot/1' -or
      [string]$expectedSourceSnapshot.head -cne $expectedHead -or
      [string]$expectedSourceSnapshot.tree -cne $expectedTree) {
    throw 'The embedded current-source snapshot identity is invalid.'
  }
  Assert-Integer $expectedSourceSnapshot.trackedFileCount 'Embedded current-source trackedFileCount'
  Assert-Sha256 $expectedSourceSnapshot.trackedFilesSha256 'Embedded current-source trackedFilesSha256'
  $records = [System.Collections.Generic.List[object]]::new()
  foreach ($file in @($expectedSourceSnapshot.files)) {
    Assert-ExactProperties $file @('path','bytes','sha256') 'Embedded current-source file'
    Assert-String $file.path 'Embedded current-source path'; Assert-Integer $file.bytes 'Embedded current-source bytes'; Assert-Sha256 $file.sha256 'Embedded current-source sha256'
    $relative = [string]$file.path
    if ([System.IO.Path]::IsPathRooted($relative) -or $relative.Contains('\') -or $relative.Contains(':') -or
        $relative -eq '..' -or $relative.StartsWith('../', [System.StringComparison]::Ordinal)) {
      throw "The embedded current-source snapshot contains an unsafe path: '$relative'"
    }
    $full = [System.IO.Path]::GetFullPath((Join-Path $expectedRepositoryRoot $relative.Replace('/', '\')))
    if (-not (Test-PathInside $expectedRepositoryRoot $full) -or
        [string]::Equals($expectedRepositoryRoot, $full, [System.StringComparison]::OrdinalIgnoreCase)) {
      throw "The embedded current-source path escaped the repository: '$relative'"
    }
    $verificationLocks.Add((Open-ExactFileCustody $full ([long]$file.bytes) ([string]$file.sha256) "Current source '$relative'"))
    $records.Add([pscustomobject][ordered]@{ path = $relative; bytes = [long]$file.bytes; sha256 = [string]$file.sha256 })
  }
  if ($records.Count -ne [long]$expectedSourceSnapshot.trackedFileCount) {
    throw 'The embedded current-source snapshot file count is invalid.'
  }
  $canonical = @($records) | ConvertTo-Json -Depth 4 -Compress
  $digest = [System.Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData($utf8.GetBytes($canonical))).ToLowerInvariant()
  if ($digest -cne [string]$expectedSourceSnapshot.trackedFilesSha256) {
    throw 'The embedded current-source snapshot digest is invalid.'
  }
  Assert-CurrentSourceGitState
}
function Get-FileEvidence([string]$Path, [string]$Label) {
  $full = [System.IO.Path]::GetFullPath($Path)
  $stream = $null
  try {
    $stream = [System.IO.FileStream]::new($full, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read)
    $item = Get-Item -LiteralPath $full -Force -ErrorAction Stop
    if ($item.PSIsContainer -or ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) { throw "$Label must be a regular file." }
    Assert-NoStreams $full $Label
    $length = $stream.Length
    $algorithm = [System.Security.Cryptography.SHA256]::Create()
    try { $hash = $algorithm.ComputeHash($stream) } finally { $algorithm.Dispose() }
    if ($stream.Length -ne $length) { throw "$Label changed while it was read." }
    return [pscustomobject]@{ Length = [long]$length; Sha256 = [System.Convert]::ToHexString($hash).ToLowerInvariant() }
  } finally { if ($null -ne $stream) { $stream.Dispose() } }
}
function Get-Sha256([string]$Path) { return (Get-FileEvidence $Path 'File').Sha256 }
function Assert-UniqueJson([System.Text.Json.JsonElement]$Element, [string]$Label) {
  if ($Element.ValueKind -eq [System.Text.Json.JsonValueKind]::Object) {
    $names = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    foreach ($property in $Element.EnumerateObject()) {
      if (-not $names.Add($property.Name)) { throw "$Label contains duplicate JSON property '$($property.Name)'." }
      Assert-UniqueJson $property.Value $Label
    }
  } elseif ($Element.ValueKind -eq [System.Text.Json.JsonValueKind]::Array) {
    foreach ($entry in $Element.EnumerateArray()) { Assert-UniqueJson $entry $Label }
  }
}
function Read-StrictJson([string]$Path, [string]$Label, [long]$MaximumBytes) {
  $full = [System.IO.Path]::GetFullPath($Path)
  $stream = $null
  try {
    $stream = [System.IO.FileStream]::new($full, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read)
    $item = Get-Item -LiteralPath $full -Force -ErrorAction Stop
    if ($item.PSIsContainer -or ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) { throw "$Label must be a regular file." }
    Assert-NoStreams $full $Label
    $length = $stream.Length
    if ($length -le 0 -or $length -gt $MaximumBytes -or $length -gt [int]::MaxValue) { throw "$Label has an invalid byte length." }
    [byte[]]$bytes = [byte[]]::new([int]$length)
    $offset = 0
    while ($offset -lt $bytes.Length) {
      $read = $stream.Read($bytes, $offset, $bytes.Length - $offset)
      if ($read -eq 0) { throw "$Label ended while it was read." }
      $offset += $read
    }
    if ($stream.ReadByte() -ne -1 -or $stream.Length -ne $length) { throw "$Label changed while it was read." }
  } finally { if ($null -ne $stream) { $stream.Dispose() } }
  if ($bytes.Length -ge 3 -and $bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB -and $bytes[2] -eq 0xBF) { throw "$Label must be BOM-less UTF-8." }
  $text = $utf8.GetString($bytes)
  $document = $null
  try {
    $document = [System.Text.Json.JsonDocument]::Parse($text)
    Assert-UniqueJson $document.RootElement $Label
  } finally { if ($null -ne $document) { $document.Dispose() } }
  return [pscustomobject]@{
    Value = ($text | ConvertFrom-Json)
    Bytes = $bytes
    Length = [long]$bytes.Length
    Sha256 = [System.Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
  }
}
function Get-QaPayloadInventory([string]$Root, [string]$Label) {
  $fullRoot = Assert-PlainPathChain $Root $Label
  $rootItem = Get-Item -LiteralPath $fullRoot -Force -ErrorAction Stop
  if (-not $rootItem.PSIsContainer) { throw "$Label must be a directory." }
  Assert-NoStreams $fullRoot $Label
  $pending = [System.Collections.Generic.Stack[string]]::new(); $pending.Push($fullRoot)
  $directories = [System.Collections.Generic.List[string]]::new()
  $files = [System.Collections.Generic.List[object]]::new()
  while ($pending.Count -ne 0) {
    $directory = $pending.Pop()
    $directoryItem = Get-Item -LiteralPath $directory -Force -ErrorAction Stop
    if (-not $directoryItem.PSIsContainer -or ($directoryItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw "$Label directory became a reparse point or non-directory: $directory"
    }
    Assert-NoStreams $directory "$Label directory"
    foreach ($child in @(Get-ChildItem -LiteralPath $directory -Force -ErrorAction Stop)) {
      $relative = [System.IO.Path]::GetRelativePath($fullRoot, $child.FullName).Replace('\', '/')
      if (($child.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) { throw "$Label contains a reparse point: $relative" }
      Assert-NoStreams $child.FullName "$Label item '$relative'"
      if ($child.PSIsContainer) {
        $directories.Add($relative); $pending.Push($child.FullName)
      } elseif ($relative -cne 'READY.json') {
        $evidence = Get-FileEvidence $child.FullName "$Label file '$relative'"
        $files.Add([pscustomobject][ordered]@{ path = $relative; bytes = $evidence.Length; sha256 = $evidence.Sha256 })
      }
    }
  }
  $orderedDirectories = @($directories | Sort-Object -CaseSensitive)
  $orderedFiles = @($files | Sort-Object -Property path -CaseSensitive)
  $digestInput = [ordered]@{ directories = $orderedDirectories; files = $orderedFiles } | ConvertTo-Json -Depth 5 -Compress
  return [pscustomobject]@{
    FileCount = $orderedFiles.Count
    InventorySha256 = [System.Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData($utf8.GetBytes($digestInput))).ToLowerInvariant()
    Directories = $orderedDirectories
    Files = $orderedFiles
  }
}
function Assert-ExactProperties($Value, [string[]]$Expected, [string]$Label) {
  if ($Value -isnot [pscustomobject]) { throw "$Label must be a JSON object." }
  $actual = @($Value.PSObject.Properties.Name)
  $missing = @($Expected | Where-Object { $_ -cnotin $actual })
  $extra = @($actual | Where-Object { $_ -cnotin $Expected })
  if ($missing.Count -ne 0 -or $extra.Count -ne 0) { throw "$Label has an unexpected property set." }
}
function Assert-String($Value, [string]$Label) {
  if ($Value -isnot [string] -or [string]::IsNullOrWhiteSpace($Value) -or ([string]$Value).IndexOf([char]0) -ge 0) {
    throw "$Label must be a non-empty JSON string without NUL."
  }
}
function Assert-Bool($Value, [bool]$Expected, [string]$Label) {
  if ($Value -isnot [bool] -or [bool]$Value -ne $Expected) { throw "$Label must be the JSON boolean $Expected." }
}
function Assert-Integer($Value, [string]$Label) {
  if ($Value -isnot [byte] -and $Value -isnot [int16] -and $Value -isnot [int32] -and
      $Value -isnot [int64] -and $Value -isnot [uint16] -and $Value -isnot [uint32] -and
      $Value -isnot [uint64]) { throw "$Label must be a JSON integer." }
  if ([decimal]$Value -lt 0) { throw "$Label must not be negative." }
}
function Assert-Sha256($Value, [string]$Label) {
  if ($Value -isnot [string] -or [string]$Value -cnotmatch '^[0-9a-f]{64}$') {
    throw "$Label must be a lowercase SHA-256 string."
  }
}
function Invoke-GitText([string[]]$Arguments, [string]$Label) {
  $start = [System.Diagnostics.ProcessStartInfo]::new()
  $start.FileName = $expectedGitPath; $start.UseShellExecute = $false; $start.CreateNoWindow = $true
  $start.RedirectStandardOutput = $true; $start.RedirectStandardError = $true
  foreach ($argument in @(
      '--no-pager','--no-replace-objects','-C',$expectedRepositoryRoot,
      '-c','core.fsmonitor=false','-c','core.untrackedCache=false','-c','submodule.recurse=false'
    )) { [void]$start.ArgumentList.Add($argument) }
  foreach ($argument in $Arguments) { [void]$start.ArgumentList.Add($argument) }
  foreach ($name in @($start.Environment.Keys)) {
    if ($name.StartsWith('GIT_', [System.StringComparison]::OrdinalIgnoreCase)) { [void]$start.Environment.Remove($name) }
  }
  $start.Environment['GIT_CONFIG_NOSYSTEM'] = '1'; $start.Environment['GIT_CONFIG_GLOBAL'] = 'NUL'
  $start.Environment['GIT_NO_LAZY_FETCH'] = '1'; $start.Environment['GIT_NO_REPLACE_OBJECTS'] = '1'
  $start.Environment['GIT_OPTIONAL_LOCKS'] = '0'; $start.Environment['GIT_TERMINAL_PROMPT'] = '0'
  $start.Environment['GIT_PAGER'] = 'cat'
  $process = [System.Diagnostics.Process]::new(); $process.StartInfo = $start
  $stdoutMemory = [CodeHangarD5VerifierBoundedStream]::new(65536)
  $stderrMemory = [CodeHangarD5VerifierBoundedStream]::new(65536)
  $clock = [System.Diagnostics.Stopwatch]::StartNew()
  $stdoutTask = $null; $stderrTask = $null; $started = $false; $job = [IntPtr]::Zero
  try {
    $job = [CodeHangarD5VerifierJob]::CreateKillOnClose()
    if (-not $process.Start()) { throw "$Label could not start Git." }
    $started = $true
    try { [CodeHangarD5VerifierJob]::Assign($job, $process.Handle) } catch {
      try { $process.Kill($true) } catch { }
      throw
    }
    $stdoutTask = $process.StandardOutput.BaseStream.CopyToAsync($stdoutMemory)
    $stderrTask = $process.StandardError.BaseStream.CopyToAsync($stderrMemory)
    while ($true) {
      if ($stdoutTask.IsFaulted -or $stdoutTask.IsCanceled -or $stderrTask.IsFaulted -or $stderrTask.IsCanceled) {
        try { $process.Kill($true) } catch { }
        try { $process.StandardOutput.Dispose() } catch { }; try { $process.StandardError.Dispose() } catch { }
        [void]$process.WaitForExit(1000)
        throw "$Label exceeded its 64 KiB per-stream output limit."
      }
      $exited = $process.WaitForExit(50)
      if ($exited -and $stdoutTask.IsCompleted -and $stderrTask.IsCompleted) { break }
      if ($clock.ElapsedMilliseconds -ge 30000) {
        try { $process.Kill($true) } catch { }
        try { $process.StandardOutput.Dispose() } catch { }; try { $process.StandardError.Dispose() } catch { }
        [void]$process.WaitForExit(1000)
        throw "$Label exceeded its 30-second process-and-pipe deadline."
      }
    }
    [void]$stdoutTask.GetAwaiter().GetResult(); [void]$stderrTask.GetAwaiter().GetResult()
    [byte[]]$stdoutBytes = $stdoutMemory.ToArray(); [byte[]]$stderrBytes = $stderrMemory.ToArray()
    $stdout = $utf8.GetString($stdoutBytes); $stderr = $utf8.GetString($stderrBytes)
    if ($stdout.IndexOf([char]0) -ge 0 -or $stderr.IndexOf([char]0) -ge 0) { throw "$Label returned a NUL byte." }
    if ($process.ExitCode -ne 0) { throw "$Label failed: $($stderr.Trim())" }
    if (-not [string]::IsNullOrWhiteSpace($stderr)) { throw "$Label wrote unexpected standard error." }
    return $stdout.Trim()
  } finally {
    if ($job -ne [IntPtr]::Zero) { [CodeHangarD5VerifierJob]::Close($job) }
    if ($started) {
      try { if (-not $process.HasExited) { $process.Kill($true) } } catch { }
      try { $process.StandardOutput.Dispose() } catch { }; try { $process.StandardError.Dispose() } catch { }
      try { [void]$process.WaitForExit(1000) } catch { }
    }
    $stdoutMemory.Dispose(); $stderrMemory.Dispose(); $process.Dispose()
  }
}
function Assert-SafeRelativePath([string]$RelativePath, [string]$Label) {
  if ([string]::IsNullOrWhiteSpace($RelativePath) -or [System.IO.Path]::IsPathRooted($RelativePath) -or
      $RelativePath -eq '..' -or $RelativePath.StartsWith('../', [System.StringComparison]::Ordinal) -or
      $RelativePath.Contains('\')) { throw "$Label has an unsafe relative path: '$RelativePath'" }
  $full = [System.IO.Path]::GetFullPath((Join-Path $fixtureRoot $RelativePath.Replace('/', '\')))
  $prefix = $fixtureRoot + '\'
  if (-not $full.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase)) { throw "$Label escaped the fixture root." }
  return $full
}
function Get-SafeInventory {
  $rootItem = Get-Item -LiteralPath $fixtureRoot -Force -ErrorAction Stop
  if (-not $rootItem.PSIsContainer -or ($rootItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
    throw 'The fixture root must remain a plain directory.'
  }
  $files = [System.Collections.Generic.List[object]]::new()
  $directories = [System.Collections.Generic.List[string]]::new()
  $reparse = [System.Collections.Generic.List[object]]::new()
  $pending = [System.Collections.Generic.Stack[string]]::new()
  $pending.Push($fixtureRoot)
  while ($pending.Count -ne 0) {
    $directory = $pending.Pop()
    $directoryItem = Get-Item -LiteralPath $directory -Force -ErrorAction Stop
    if (-not $directoryItem.PSIsContainer -or ($directoryItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw "Fixture inventory encountered a reparse directory before enumeration: $directory"
    }
    Assert-NoStreams $directory 'Fixture directory'
    foreach ($item in @(Get-ChildItem -LiteralPath $directory -Force -ErrorAction Stop)) {
      $relative = [System.IO.Path]::GetRelativePath($fixtureRoot, $item.FullName).Replace('\', '/')
      Assert-NoStreams $item.FullName "Fixture item '$relative'"
      if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
        $reparse.Add([pscustomobject]@{ relativePath = $relative; item = $item })
        continue
      }
      if ($item.PSIsContainer) { $directories.Add($relative); $pending.Push($item.FullName) }
      else { $files.Add([pscustomobject]@{ relativePath = $relative; item = $item }) }
    }
  }
  return [pscustomobject]@{ Files = $files; Directories = $directories; Reparse = $reparse }
}

$verificationLocks = [System.Collections.Generic.List[System.IDisposable]]::new()
try {
  [void](Assert-PlainPathChain $fixtureRoot 'Fixture root')
  [void](Assert-PlainPathChain $expectedRepositoryRoot 'Bound source repository')
  [void](Assert-PlainPathChain $expectedQaPairRoot 'Original QA pair')
  if ($RequireCurrentSource) {
    $verificationLocks.Add((Open-GitCustody))
    Open-CurrentSourceCustody
  }
  $inventoryRead = Read-StrictJson (Join-Path $fixtureRoot 'inventory.json') 'inventory.json' 1MB
  $readyRead = Read-StrictJson $canonicalReadyPath 'READY.json' 64KB
  $inventory = $inventoryRead.Value; $ready = $readyRead.Value

  Assert-ExactProperties $inventory @('schema','createdAtUtc','fixtureRoot','projectRoot','source','qaPair','scenario','junction','directories','files','finalization') 'inventory.json'
  Assert-ExactProperties $inventory.source @('repositoryRoot','branch','head','tree','cleanAtCreation') 'inventory.source'
  Assert-ExactProperties $inventory.qaPair @('sourceDirectory','label','sourceHead','sourceTree','payloadFileCount','payloadInventorySha256','ready','artifacts') 'inventory.qaPair'
  Assert-ExactProperties $inventory.qaPair.ready @('path','bytes','sha256') 'inventory.qaPair.ready'
  Assert-ExactProperties $inventory.qaPair.artifacts @('path','bytes','sha256') 'inventory.qaPair.artifacts'
  Assert-ExactProperties $inventory.scenario @('syntheticOnly','ordinaryDisposableFiles','expectedBefore','expectedAfter') 'inventory.scenario'
  Assert-ExactProperties $inventory.junction @('relativePath','linkType','target','traversalAllowed') 'inventory.junction'
  Assert-ExactProperties $inventory.finalization @('inventoryPublishedAtomically','readyCandidateVerifiedBeforeRename','canonicalReadyReverifiedAfterRename','finalizedMarkerRequired') 'inventory.finalization'
  Assert-ExactProperties $ready @('schema','ready','sourceHead','sourceTree','inventory','inventoryBytes','inventorySha256','qaPair','precheck','postcheck') 'READY.json'
  Assert-ExactProperties $ready.qaPair @('readySha256','artifactsSha256','payloadFileCount','payloadInventorySha256') 'READY.qaPair'
  foreach ($pair in @(
      @($inventory.schema,'inventory.schema'),
      @($inventory.fixtureRoot,'inventory.fixtureRoot'), @($inventory.projectRoot,'inventory.projectRoot'),
      @($inventory.source.repositoryRoot,'inventory.source.repositoryRoot'), @($inventory.source.branch,'inventory.source.branch'),
      @($inventory.source.head,'inventory.source.head'), @($inventory.source.tree,'inventory.source.tree'),
      @($inventory.qaPair.sourceDirectory,'inventory.qaPair.sourceDirectory'), @($inventory.qaPair.label,'inventory.qaPair.label'),
      @($inventory.qaPair.sourceHead,'inventory.qaPair.sourceHead'), @($inventory.qaPair.sourceTree,'inventory.qaPair.sourceTree'),
      @($inventory.qaPair.ready.path,'inventory.qaPair.ready.path'), @($inventory.qaPair.artifacts.path,'inventory.qaPair.artifacts.path'),
      @($inventory.scenario.expectedBefore,'inventory.scenario.expectedBefore'), @($inventory.scenario.expectedAfter,'inventory.scenario.expectedAfter'),
      @($inventory.junction.relativePath,'inventory.junction.relativePath'), @($inventory.junction.linkType,'inventory.junction.linkType'),
      @($inventory.junction.target,'inventory.junction.target'), @($ready.schema,'READY.schema'),
      @($ready.sourceHead,'READY.sourceHead'), @($ready.sourceTree,'READY.sourceTree'),
      @($ready.inventory,'READY.inventory'), @($ready.precheck,'READY.precheck'), @($ready.postcheck,'READY.postcheck')
    )) { Assert-String $pair[0] $pair[1] }
  if ($inventory.createdAtUtc -isnot [string] -and $inventory.createdAtUtc -isnot [datetime] -and $inventory.createdAtUtc -isnot [datetimeoffset]) {
    throw 'inventory.createdAtUtc must be a JSON string.'
  }
  foreach ($value in @(
      @($inventory.source.cleanAtCreation,$true,'inventory.source.cleanAtCreation'),
      @($inventory.scenario.syntheticOnly,$true,'inventory.scenario.syntheticOnly'),
      @($inventory.junction.traversalAllowed,$false,'inventory.junction.traversalAllowed'),
      @($inventory.finalization.inventoryPublishedAtomically,$true,'inventory.finalization.inventoryPublishedAtomically'),
      @($inventory.finalization.readyCandidateVerifiedBeforeRename,$true,'inventory.finalization.readyCandidateVerifiedBeforeRename'),
      @($inventory.finalization.canonicalReadyReverifiedAfterRename,$true,'inventory.finalization.canonicalReadyReverifiedAfterRename'),
      @($inventory.finalization.finalizedMarkerRequired,$true,'inventory.finalization.finalizedMarkerRequired'),
      @($ready.ready,$true,'READY.ready')
    )) { Assert-Bool $value[0] $value[1] $value[2] }
  foreach ($value in @(
      @($inventory.qaPair.payloadFileCount,'inventory.qaPair.payloadFileCount'),
      @($inventory.qaPair.ready.bytes,'inventory.qaPair.ready.bytes'),
      @($inventory.qaPair.artifacts.bytes,'inventory.qaPair.artifacts.bytes'),
      @($inventory.scenario.ordinaryDisposableFiles,'inventory.scenario.ordinaryDisposableFiles'),
      @($ready.inventoryBytes,'READY.inventoryBytes'), @($ready.qaPair.payloadFileCount,'READY.qaPair.payloadFileCount')
    )) { Assert-Integer $value[0] $value[1] }
  foreach ($value in @(
      @($inventory.qaPair.payloadInventorySha256,'inventory.qaPair.payloadInventorySha256'),
      @($inventory.qaPair.ready.sha256,'inventory.qaPair.ready.sha256'),
      @($inventory.qaPair.artifacts.sha256,'inventory.qaPair.artifacts.sha256'),
      @($ready.inventorySha256,'READY.inventorySha256'), @($ready.qaPair.readySha256,'READY.qaPair.readySha256'),
      @($ready.qaPair.artifactsSha256,'READY.qaPair.artifactsSha256'),
      @($ready.qaPair.payloadInventorySha256,'READY.qaPair.payloadInventorySha256')
    )) { Assert-Sha256 $value[0] $value[1] }
  if ($inventory.directories -isnot [System.Array] -or $inventory.files -isnot [System.Array]) {
    throw 'inventory directories and files must be JSON arrays.'
  }
  if ([string]$inventory.schema -cne 'codehangar/d5-owner-fixture/4' -or
      [string]$ready.schema -cne 'codehangar/d5-owner-fixture-ready/4') { throw 'Unexpected D5 fixture schema.' }
  if ([long]$inventory.scenario.ordinaryDisposableFiles -ne 3 -or
      [string]$inventory.scenario.expectedBefore -cne 'three files plus retained junction' -or
      [string]$inventory.scenario.expectedAfter -cne 'zero files plus retained unchanged junction' -or
      [string]$inventory.qaPair.ready.path -cne 'qa-pair/READY.json' -or
      [string]$inventory.qaPair.artifacts.path -cne 'qa-pair/artifacts.json' -or
      [string]$ready.inventory -cne 'inventory.json' -or
      [long]$ready.inventoryBytes -ne $inventoryRead.Length -or
      [string]$ready.inventorySha256 -cne $inventoryRead.Sha256) { throw 'READY.json does not bind the exact inventory.json bytes.' }
  if ([string]$ready.precheck -cne $expectedPrecheckCommand -or
      [string]$ready.postcheck -cne $expectedPostcheckCommand) {
    throw 'READY.json contains unexpected owner verification commands.'
  }
  if ([string]$inventory.source.repositoryRoot -cne $expectedRepositoryRoot -or [string]$inventory.source.head -cne $expectedHead -or
      [string]$inventory.source.tree -cne $expectedTree -or [string]$ready.sourceHead -cne $expectedHead -or
      [string]$ready.sourceTree -cne $expectedTree -or [string]$inventory.qaPair.sourceHead -cne $expectedHead -or
      [string]$inventory.qaPair.sourceTree -cne $expectedTree) { throw 'The fixture source binding changed.' }
  if ([string]$inventory.fixtureRoot -cne $fixtureRoot -or [string]$inventory.projectRoot -cne $expectedProjectRoot -or
      -not [string]::Equals($expectedProjectRoot, [System.IO.Path]::GetFullPath((Join-Path $fixtureRoot 'project')).TrimEnd('\'), [System.StringComparison]::OrdinalIgnoreCase)) {
    throw 'The fixture or project root binding changed.'
  }

  $qaReadyPath = Join-Path $fixtureRoot 'qa-pair\READY.json'; $qaArtifactsPath = Join-Path $fixtureRoot 'qa-pair\artifacts.json'
  $qaReady = Read-StrictJson $qaReadyPath 'Bound QA READY.json' 64KB
  $qaArtifacts = Read-StrictJson $qaArtifactsPath 'Bound QA artifacts.json' 4MB
  $originalQaReady = Read-StrictJson (Join-Path $expectedQaPairRoot 'READY.json') 'Original QA READY.json' 64KB
  $originalQaArtifacts = Read-StrictJson (Join-Path $expectedQaPairRoot 'artifacts.json') 'Original QA artifacts.json' 4MB
  $originalQaPayload = Get-QaPayloadInventory $expectedQaPairRoot 'Original QA pair payload'

  $verificationLocks.Add((Open-DirectoryCustody $expectedQaPairRoot 'Original QA pair root'))
  foreach ($relativeDirectory in @($originalQaPayload.Directories)) {
    if ([string]::IsNullOrWhiteSpace([string]$relativeDirectory) -or
        [System.IO.Path]::IsPathRooted([string]$relativeDirectory) -or
        ([string]$relativeDirectory).Contains('\') -or ([string]$relativeDirectory).Contains(':') -or
        [string]$relativeDirectory -eq '..' -or ([string]$relativeDirectory).StartsWith('../', [System.StringComparison]::Ordinal)) {
      throw "The original QA pair contains an unsafe directory path: '$relativeDirectory'"
    }
    $directoryPath = [System.IO.Path]::GetFullPath((Join-Path $expectedQaPairRoot ([string]$relativeDirectory).Replace('/', '\')))
    if (-not (Test-PathInside $expectedQaPairRoot $directoryPath) -or
        [string]::Equals($directoryPath, $expectedQaPairRoot, [System.StringComparison]::OrdinalIgnoreCase)) {
      throw "The original QA pair directory escaped its root: '$relativeDirectory'"
    }
    $verificationLocks.Add((Open-DirectoryCustody $directoryPath "Original QA pair directory '$relativeDirectory'"))
  }
  $verificationLocks.Add((Open-ExactFileCustody (Join-Path $expectedQaPairRoot 'READY.json') $originalQaReady.Length $originalQaReady.Sha256 'Original QA READY.json'))
  foreach ($file in @($originalQaPayload.Files)) {
    Assert-ExactProperties $file @('path','bytes','sha256') 'Original QA payload file'
    Assert-String $file.path 'Original QA payload path'; Assert-Integer $file.bytes 'Original QA payload bytes'; Assert-Sha256 $file.sha256 'Original QA payload sha256'
    $relativeFile = [string]$file.path
    if ([System.IO.Path]::IsPathRooted($relativeFile) -or $relativeFile.Contains('\') -or $relativeFile.Contains(':') -or
        $relativeFile -eq '..' -or $relativeFile.StartsWith('../', [System.StringComparison]::Ordinal) -or $relativeFile -ceq 'READY.json') {
      throw "The original QA pair contains an unsafe payload path: '$relativeFile'"
    }
    $payloadPath = [System.IO.Path]::GetFullPath((Join-Path $expectedQaPairRoot $relativeFile.Replace('/', '\')))
    if (-not (Test-PathInside $expectedQaPairRoot $payloadPath) -or
        [string]::Equals($payloadPath, $expectedQaPairRoot, [System.StringComparison]::OrdinalIgnoreCase)) {
      throw "The original QA pair payload escaped its root: '$relativeFile'"
    }
    $verificationLocks.Add((Open-ExactFileCustody $payloadPath ([long]$file.bytes) ([string]$file.sha256) "Original QA payload '$relativeFile'"))
  }
  $lockedOriginalQaReady = Read-StrictJson (Join-Path $expectedQaPairRoot 'READY.json') 'Locked original QA READY.json' 64KB
  $lockedOriginalQaArtifacts = Read-StrictJson (Join-Path $expectedQaPairRoot 'artifacts.json') 'Locked original QA artifacts.json' 4MB
  $lockedOriginalQaPayload = Get-QaPayloadInventory $expectedQaPairRoot 'Locked original QA pair payload'
  if ($lockedOriginalQaReady.Length -ne $originalQaReady.Length -or $lockedOriginalQaReady.Sha256 -cne $originalQaReady.Sha256 -or
      $lockedOriginalQaArtifacts.Length -ne $originalQaArtifacts.Length -or $lockedOriginalQaArtifacts.Sha256 -cne $originalQaArtifacts.Sha256 -or
      [long]$lockedOriginalQaPayload.FileCount -ne [long]$originalQaPayload.FileCount -or
      [string]$lockedOriginalQaPayload.InventorySha256 -cne [string]$originalQaPayload.InventorySha256) {
    throw 'The original QA pair changed while continuous verification custody was being acquired.'
  }
  $originalQaReady = $lockedOriginalQaReady
  $originalQaArtifacts = $lockedOriginalQaArtifacts
  $originalQaPayload = $lockedOriginalQaPayload
  if ($qaReady.Sha256 -cne $expectedQaReadySha256 -or $qaArtifacts.Sha256 -cne $expectedQaArtifactsSha256 -or
      [string]$qaReady.Value.artifactsSha256 -cne $qaArtifacts.Sha256 -or
      [string]$qaReady.Value.sourceHead -cne $expectedHead -or [string]$qaReady.Value.sourceTree -cne $expectedTree -or
      [string]$qaArtifacts.Value.source.head -cne $expectedHead -or [string]$qaArtifacts.Value.source.tree -cne $expectedTree -or
      [string]$inventory.qaPair.sourceDirectory -cne $expectedQaPairRoot -or
      [string]$inventory.qaPair.label -cne [string]$qaReady.Value.label -or
      [string]$inventory.qaPair.ready.sha256 -cne $qaReady.Sha256 -or [long]$inventory.qaPair.ready.bytes -ne $qaReady.Length -or
      [string]$inventory.qaPair.artifacts.sha256 -cne $qaArtifacts.Sha256 -or [long]$inventory.qaPair.artifacts.bytes -ne $qaArtifacts.Length -or
      [string]$ready.qaPair.readySha256 -cne $qaReady.Sha256 -or [string]$ready.qaPair.artifactsSha256 -cne $qaArtifacts.Sha256 -or
      [long]$inventory.qaPair.payloadFileCount -ne [long]$originalQaPayload.FileCount -or
      [string]$inventory.qaPair.payloadInventorySha256 -cne [string]$originalQaPayload.InventorySha256 -or
      [long]$ready.qaPair.payloadFileCount -ne [long]$originalQaPayload.FileCount -or
      [string]$ready.qaPair.payloadInventorySha256 -cne [string]$originalQaPayload.InventorySha256 -or
      $originalQaReady.Sha256 -cne $qaReady.Sha256 -or $originalQaArtifacts.Sha256 -cne $qaArtifacts.Sha256 -or
      [long]$originalQaReady.Value.payloadFileCount -ne [long]$originalQaPayload.FileCount -or
      [string]$originalQaReady.Value.payloadInventorySha256 -cne [string]$originalQaPayload.InventorySha256) {
    throw 'The exact source-bound QA pair changed.'
  }

  $expectedFiles = [System.Collections.Generic.Dictionary[string, object]]::new([System.StringComparer]::Ordinal)
  foreach ($record in @($inventory.files)) {
    Assert-ExactProperties $record @('relativePath','role','bytes','sha256') 'Inventory file record'
    Assert-String $record.relativePath 'Inventory file relativePath'; Assert-String $record.role 'Inventory file role'
    Assert-Integer $record.bytes 'Inventory file bytes'; Assert-Sha256 $record.sha256 'Inventory file sha256'
    $relative = [string]$record.relativePath
    [void](Assert-SafeRelativePath $relative 'Inventory file')
    if ([string]$record.role -cnotin @('project','evidence','qa-pair')) { throw "Invalid inventory role: $($record.role)" }
    if (-not $expectedFiles.TryAdd($relative, $record)) { throw "Duplicate inventory file: $relative" }
  }
  $safe = Get-SafeInventory
  foreach ($file in @($safe.Files)) {
    $verificationLocks.Add([System.IO.FileStream]::new($file.item.FullName, 'Open', 'Read', 'Read'))
  }
  $lockedInventoryRead = Read-StrictJson (Join-Path $fixtureRoot 'inventory.json') 'Locked inventory.json' 1MB
  $lockedReadyRead = Read-StrictJson $canonicalReadyPath 'Locked READY.json' 64KB
  if ($lockedInventoryRead.Sha256 -cne $inventoryRead.Sha256 -or $lockedInventoryRead.Length -ne $inventoryRead.Length -or
      $lockedReadyRead.Sha256 -cne $readyRead.Sha256 -or $lockedReadyRead.Length -ne $readyRead.Length) {
    throw 'The D5 fixture metadata changed before its verification locks were acquired.'
  }
  if ($safe.Reparse.Count -ne 1 -or [string]$safe.Reparse[0].relativePath -cne [string]$inventory.junction.relativePath) {
    throw 'The fixture must contain exactly the recorded junction and no other reparse points.'
  }
  $junction = $safe.Reparse[0].item
  if (-not $junction.PSIsContainer -or [string]$junction.LinkType -cne 'Junction') { throw 'The expected reparse point is not an NTFS junction.' }
  $target = [System.IO.Path]::GetFullPath([string]@($junction.Target)[0]).TrimEnd('\')
  if ([string]$inventory.junction.relativePath -cne 'project/lib/self' -or [string]$inventory.junction.linkType -cne 'Junction' -or
      -not [string]::Equals($target, [string]$inventory.junction.target, [System.StringComparison]::OrdinalIgnoreCase) -or
      -not [string]::Equals($target, $expectedProjectRoot, [System.StringComparison]::OrdinalIgnoreCase)) { throw 'The junction target changed or became unsafe.' }

  $projectRecords = @($inventory.files | Where-Object { [string]$_.role -ceq 'project' })
  if ($projectRecords.Count -ne 3) { throw 'The inventory must bind exactly three ordinary project files.' }
  $alwaysRecords = @($inventory.files | Where-Object { [string]$_.role -cne 'project' })
  foreach ($record in $alwaysRecords) {
    $path = Assert-SafeRelativePath ([string]$record.relativePath) 'Evidence file'
    $item = Get-Item -LiteralPath $path -Force -ErrorAction Stop
    if ($item.PSIsContainer -or ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0 -or
        [long]$item.Length -ne [long]$record.bytes -or (Get-Sha256 $path) -cne [string]$record.sha256) { throw "Evidence file changed: $($record.relativePath)" }
  }
  $actualFilePaths = @($safe.Files | ForEach-Object relativePath)
  $expectedPresent = @($alwaysRecords | ForEach-Object { [string]$_.relativePath }) + @('inventory.json','READY.json')
  if (-not $PreFinalization) { $expectedPresent += @('final-verification.json','FINALIZED.json') }
  if ($ExpectedState -eq 'Before') { $expectedPresent += @($projectRecords | ForEach-Object { [string]$_.relativePath }) }
  $actualSorted = @($actualFilePaths | Sort-Object -CaseSensitive); $expectedSorted = @($expectedPresent | Sort-Object -CaseSensitive)
  if (($actualSorted -join "`n") -cne ($expectedSorted -join "`n")) { throw 'The fixture contains a missing or unexpected ordinary file.' }

  if ($ExpectedState -eq 'Before') {
    foreach ($record in $projectRecords) {
      $path = Assert-SafeRelativePath ([string]$record.relativePath) 'Project file'
      $item = Get-Item -LiteralPath $path -Force -ErrorAction Stop
      if ($item.PSIsContainer -or ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0 -or
          [long]$item.Length -ne [long]$record.bytes -or (Get-Sha256 $path) -cne [string]$record.sha256) { throw "Project file changed: $($record.relativePath)" }
    }
  } else {
    foreach ($record in $projectRecords) {
      if (Test-Path -LiteralPath (Assert-SafeRelativePath ([string]$record.relativePath) 'Deleted project file')) { throw "A project file expected to be deleted still exists: $($record.relativePath)" }
    }
  }

  $allowedDirectories = if ($ExpectedState -eq 'Before') {
    @('project','project/lib','project/src','qa-pair')
  } else {
    $afterDirectories = @('project','project/lib','qa-pair')
    if ($safe.Directories -ccontains 'project/src') { $afterDirectories += 'project/src' }
    $afterDirectories
  }
  $actualDirectories = @($safe.Directories | Sort-Object -CaseSensitive)
  $expectedDirectories = @($allowedDirectories | Sort-Object -CaseSensitive)
  if (($actualDirectories -join "`n") -cne ($expectedDirectories -join "`n")) { throw 'The fixture contains a missing or unexpected directory.' }
  foreach ($directory in @($inventory.directories)) { Assert-String $directory 'inventory directory entry' }
  $recordedDirectories = @($inventory.directories | ForEach-Object { [string]$_ } | Sort-Object -CaseSensitive)
  $canonicalDirectories = @(@('project','project/lib','project/src','qa-pair') | Sort-Object -CaseSensitive)
  if (($canonicalDirectories -join "`n") -cne ($recordedDirectories -join "`n")) {
    throw 'inventory.json has an unexpected directory contract.'
  }

  if (-not $PreFinalization) {
    $finalVerificationRead = Read-StrictJson $finalVerificationPath 'final-verification.json' 64KB
    $finalizedRead = Read-StrictJson $finalizedPath 'FINALIZED.json' 64KB
    $finalVerification = $finalVerificationRead.Value; $finalized = $finalizedRead.Value
    $verificationProperties = @('schema','mode','state','passed','ordinaryFiles','deletedOrdinaryFiles','keptJunctions','junctionTargetMatches','readySha256','inventorySha256','qaPairReadySha256','qaPairArtifactsSha256','qaPairPayloadFileCount','qaPairPayloadInventorySha256','sourceHead','sourceTree','currentSourceRequired')
    Assert-ExactProperties $finalVerification $verificationProperties 'final-verification.json'
    Assert-ExactProperties $finalized @('schema','finalizedAtUtc','fixtureRoot','projectRoot','ready','inventory','finalVerification','source','qaPair') 'FINALIZED.json'
    Assert-ExactProperties $finalized.ready @('path','bytes','sha256') 'FINALIZED.ready'
    Assert-ExactProperties $finalized.inventory @('path','bytes','sha256') 'FINALIZED.inventory'
    Assert-ExactProperties $finalized.finalVerification @('path','bytes','sha256','mode','passed') 'FINALIZED.finalVerification'
    Assert-ExactProperties $finalized.source @('repositoryRoot','branch','head','tree') 'FINALIZED.source'
    Assert-ExactProperties $finalized.qaPair @('sourceDirectory','label','readySha256','artifactsSha256','payloadFileCount','payloadInventorySha256') 'FINALIZED.qaPair'
    foreach ($value in @(
        @($finalVerification.schema,'final-verification.schema'), @($finalVerification.mode,'final-verification.mode'),
        @($finalVerification.state,'final-verification.state'), @($finalVerification.sourceHead,'final-verification.sourceHead'),
        @($finalVerification.sourceTree,'final-verification.sourceTree'), @($finalized.schema,'FINALIZED.schema'),
        @($finalized.fixtureRoot,'FINALIZED.fixtureRoot'),
        @($finalized.projectRoot,'FINALIZED.projectRoot'), @($finalized.ready.path,'FINALIZED.ready.path'),
        @($finalized.inventory.path,'FINALIZED.inventory.path'), @($finalized.finalVerification.path,'FINALIZED.finalVerification.path'),
        @($finalized.finalVerification.mode,'FINALIZED.finalVerification.mode'), @($finalized.source.repositoryRoot,'FINALIZED.source.repositoryRoot'),
        @($finalized.source.branch,'FINALIZED.source.branch'), @($finalized.source.head,'FINALIZED.source.head'),
        @($finalized.source.tree,'FINALIZED.source.tree'), @($finalized.qaPair.sourceDirectory,'FINALIZED.qaPair.sourceDirectory'),
        @($finalized.qaPair.label,'FINALIZED.qaPair.label')
      )) { Assert-String $value[0] $value[1] }
    if ($finalized.finalizedAtUtc -isnot [string] -and $finalized.finalizedAtUtc -isnot [datetime] -and $finalized.finalizedAtUtc -isnot [datetimeoffset]) {
      throw 'FINALIZED.finalizedAtUtc must be a JSON string.'
    }
    foreach ($value in @($finalized.ready.bytes,$finalized.inventory.bytes,$finalized.finalVerification.bytes,$finalized.qaPair.payloadFileCount)) { Assert-Integer $value 'FINALIZED integer binding' }
    foreach ($value in @($finalized.ready.sha256,$finalized.inventory.sha256,$finalized.finalVerification.sha256,$finalized.qaPair.readySha256,$finalized.qaPair.artifactsSha256,$finalized.qaPair.payloadInventorySha256)) { Assert-Sha256 $value 'FINALIZED SHA-256 binding' }
    Assert-Bool $finalized.finalVerification.passed $true 'FINALIZED.finalVerification.passed'
    Assert-Bool $finalVerification.passed $true 'final-verification.passed'
    Assert-Bool $finalVerification.junctionTargetMatches $true 'final-verification.junctionTargetMatches'
    Assert-Bool $finalVerification.currentSourceRequired $true 'final-verification.currentSourceRequired'
    foreach ($value in @($finalVerification.ordinaryFiles,$finalVerification.deletedOrdinaryFiles,$finalVerification.keptJunctions,$finalVerification.qaPairPayloadFileCount)) { Assert-Integer $value 'final-verification integer' }
    foreach ($value in @($finalVerification.readySha256,$finalVerification.inventorySha256,$finalVerification.qaPairReadySha256,$finalVerification.qaPairArtifactsSha256,$finalVerification.qaPairPayloadInventorySha256)) { Assert-Sha256 $value 'final-verification SHA-256' }
    if ([string]$finalized.schema -cne 'codehangar/d5-owner-fixture-finalized/4' -or
        [string]$finalized.fixtureRoot -cne $fixtureRoot -or [string]$finalized.projectRoot -cne $expectedProjectRoot -or
        [string]$finalized.ready.path -cne 'READY.json' -or [long]$finalized.ready.bytes -ne $readyRead.Length -or [string]$finalized.ready.sha256 -cne $readyRead.Sha256 -or
        [string]$finalized.inventory.path -cne 'inventory.json' -or [long]$finalized.inventory.bytes -ne $inventoryRead.Length -or [string]$finalized.inventory.sha256 -cne $inventoryRead.Sha256 -or
        [string]$finalized.finalVerification.path -cne 'final-verification.json' -or [long]$finalized.finalVerification.bytes -ne $finalVerificationRead.Length -or [string]$finalized.finalVerification.sha256 -cne $finalVerificationRead.Sha256 -or
        [string]$finalized.finalVerification.mode -cne 'complete-candidate' -or
        [string]$finalized.source.repositoryRoot -cne $expectedRepositoryRoot -or [string]$finalized.source.branch -cne [string]$inventory.source.branch -or
        [string]$finalized.source.head -cne $expectedHead -or [string]$finalized.source.tree -cne $expectedTree -or
        [string]$finalized.qaPair.sourceDirectory -cne $expectedQaPairRoot -or [string]$finalized.qaPair.label -cne [string]$inventory.qaPair.label -or
        [string]$finalized.qaPair.readySha256 -cne $qaReady.Sha256 -or [string]$finalized.qaPair.artifactsSha256 -cne $qaArtifacts.Sha256 -or
        [long]$finalized.qaPair.payloadFileCount -ne [long]$originalQaPayload.FileCount -or [string]$finalized.qaPair.payloadInventorySha256 -cne [string]$originalQaPayload.InventorySha256) {
      throw 'FINALIZED.json does not bind this exact D5 fixture, source, QA pair and saved verification.'
    }
    if ([string]$finalVerification.schema -cne 'codehangar/d5-owner-fixture-verification/4' -or
        [string]$finalVerification.mode -cne 'complete-candidate' -or [string]$finalVerification.state -cne 'Before' -or
        [long]$finalVerification.ordinaryFiles -ne 3 -or [long]$finalVerification.deletedOrdinaryFiles -ne 0 -or [long]$finalVerification.keptJunctions -ne 1 -or
        [string]$finalVerification.readySha256 -cne $readyRead.Sha256 -or [string]$finalVerification.inventorySha256 -cne $inventoryRead.Sha256 -or
        [string]$finalVerification.qaPairReadySha256 -cne $qaReady.Sha256 -or [string]$finalVerification.qaPairArtifactsSha256 -cne $qaArtifacts.Sha256 -or
        [long]$finalVerification.qaPairPayloadFileCount -ne [long]$originalQaPayload.FileCount -or
        [string]$finalVerification.qaPairPayloadInventorySha256 -cne [string]$originalQaPayload.InventorySha256 -or
        [string]$finalVerification.sourceHead -cne $expectedHead -or [string]$finalVerification.sourceTree -cne $expectedTree) {
      throw 'The saved pre-finalization result is not the exact complete-candidate proof.'
    }
  }

  $finalOriginalQaReady = Read-StrictJson (Join-Path $expectedQaPairRoot 'READY.json') 'Final original QA READY.json' 64KB
  $finalOriginalQaArtifacts = Read-StrictJson (Join-Path $expectedQaPairRoot 'artifacts.json') 'Final original QA artifacts.json' 4MB
  $finalOriginalQaPayload = Get-QaPayloadInventory $expectedQaPairRoot 'Final original QA pair payload'
  if ($finalOriginalQaReady.Length -ne $originalQaReady.Length -or $finalOriginalQaReady.Sha256 -cne $originalQaReady.Sha256 -or
      $finalOriginalQaArtifacts.Length -ne $originalQaArtifacts.Length -or $finalOriginalQaArtifacts.Sha256 -cne $originalQaArtifacts.Sha256 -or
      [long]$finalOriginalQaPayload.FileCount -ne [long]$originalQaPayload.FileCount -or
      [string]$finalOriginalQaPayload.InventorySha256 -cne [string]$originalQaPayload.InventorySha256) {
    throw 'The original QA pair changed while continuous verification custody was held.'
  }
  if ($RequireCurrentSource) { Assert-CurrentSourceGitState }
  [ordered]@{
    schema = 'codehangar/d5-owner-fixture-verification/4'
    mode = if ($PreFinalization) { 'complete-candidate' } else { 'complete' }
    state = $ExpectedState
    passed = $true
    ordinaryFiles = if ($ExpectedState -eq 'Before') { 3 } else { 0 }
    deletedOrdinaryFiles = if ($ExpectedState -eq 'After') { 3 } else { 0 }
    keptJunctions = 1
    junctionTargetMatches = $true
    readySha256 = $readyRead.Sha256
    inventorySha256 = $inventoryRead.Sha256
    qaPairReadySha256 = $qaReady.Sha256
    qaPairArtifactsSha256 = $qaArtifacts.Sha256
    qaPairPayloadFileCount = [long]$originalQaPayload.FileCount
    qaPairPayloadInventorySha256 = [string]$originalQaPayload.InventorySha256
    sourceHead = $expectedHead
    sourceTree = $expectedTree
    currentSourceRequired = [bool]$RequireCurrentSource
  } | ConvertTo-Json -Depth 4 -Compress
} finally {
  foreach ($verificationLock in $verificationLocks) { $verificationLock.Dispose() }
}
'@
  $replacements = [ordered]@{
    '__REPOSITORY_ROOT_B64__' = [System.Convert]::ToBase64String($script:D5Utf8NoBom.GetBytes([string]$Source.Root))
    '__QA_PAIR_ROOT_B64__' = [System.Convert]::ToBase64String($script:D5Utf8NoBom.GetBytes([string]$QaPair.Root))
    '__SOURCE_HEAD__' = $Source.Head
    '__SOURCE_TREE__' = $Source.Tree
    '__GIT_PATH_B64__' = [System.Convert]::ToBase64String($script:D5Utf8NoBom.GetBytes([string]$GitCustody.Path))
    '__GIT_SHA256__' = [string]$GitCustody.Sha256
    '__SOURCE_SNAPSHOT_B64__' = [System.Convert]::ToBase64String(
      $script:D5Utf8NoBom.GetBytes(($SourceCustody.Snapshot | ConvertTo-Json -Depth 6 -Compress))
    )
    '__PROJECT_ROOT_B64__' = [System.Convert]::ToBase64String($script:D5Utf8NoBom.GetBytes($ProjectRoot))
    '__QA_READY_SHA256__' = $QaPair.Ready.Sha256
    '__QA_ARTIFACTS_SHA256__' = $QaPair.Artifacts.Sha256
    '__PRECHECK_COMMAND_B64__' = [System.Convert]::ToBase64String($script:D5Utf8NoBom.GetBytes($PrecheckCommand))
    '__POSTCHECK_COMMAND_B64__' = [System.Convert]::ToBase64String($script:D5Utf8NoBom.GetBytes($PostcheckCommand))
  }
  foreach ($entry in $replacements.GetEnumerator()) { $template = $template.Replace($entry.Key, $entry.Value) }
  return $template
}

function Invoke-D5FixtureRun {
  param(
    [Parameter(Mandatory = $true)][string]$Destination,
    [Parameter(Mandatory = $true)][string]$PairDirectory,
    [Parameter(Mandatory = $true)][string]$SourceRepository,
    [string]$ExpectedPairReadySha256,
    [ValidateSet('AfterInventory', 'AfterPendingReady', 'AfterPendingVerification', 'AfterReady', 'AfterFinalVerification')]
    [string]$SelfTestStopAfter,
    [switch]$SelfTestSubstitutePendingAfterLock
  )
  $gitCustody = Open-D5GitCustody -Repository $SourceRepository
  $sourceCustody = $null
  $qaPairCustody = $null
  try {
  $source = Get-D5CleanSource -Repository $SourceRepository -GitExecutable $gitCustody.Path
  $sourceCustody = Open-D5CurrentSourceCustody -Source $source -GitExecutable $gitCustody.Path
  [void](Assert-D5CurrentSourceCustodyState -Custody $sourceCustody)
  $qaPair = Read-D5QaPair -Directory $PairDirectory -Source $source
  if ([string]::IsNullOrWhiteSpace($ExpectedPairReadySha256)) {
    if (-not $script:D5SelfTestActive) { throw 'The expected QA-pair READY.json SHA-256 is required.' }
    $ExpectedPairReadySha256 = $qaPair.Ready.Sha256
  }
  if ($ExpectedPairReadySha256 -cnotmatch '^[0-9a-f]{64}$' -or
      $qaPair.Ready.Sha256 -cne $ExpectedPairReadySha256) {
    throw 'The QA pair READY.json does not match the out-of-band expected SHA-256.'
  }
  $qaPairCustody = Open-D5QaPairCustody -QaPair $qaPair -Source $source
  $output = Get-D5FullPath $Destination
  $parent = [System.IO.Path]::GetDirectoryName($output)
  [void](Assert-D5PlainPathChain -Path $parent -Label 'D5 output parent' -RequireLeaf)
  if (Test-Path -LiteralPath $output) { throw 'The D5 output directory already exists; nothing was overwritten.' }
  if ([string]::Equals($output, $source.Root, [System.StringComparison]::OrdinalIgnoreCase) -or
      [string]::Equals($output, $qaPair.Root, [System.StringComparison]::OrdinalIgnoreCase)) { throw 'The D5 output cannot replace the repository or QA pair.' }
  if (Test-D5PathInside -Parent $source.Root -Child $output) { throw 'The D5 output must not be created inside the source repository.' }
  if (Test-D5PathInside -Parent $qaPair.Root -Child $output) { throw 'The D5 output must not be created inside the QA pair.' }

  [void](New-D5ExclusiveDirectory -Path $output)
  [void](Assert-D5PlainPathChain -Path $output -Label 'D5 output directory' -RequireLeaf)
  $project = Join-Path $output 'project'
  $lib = Join-Path $project 'lib'
  $src = Join-Path $project 'src'
  $qaCopy = Join-Path $output 'qa-pair'
  foreach ($directory in @($project, $lib, $src, $qaCopy)) { [void][System.IO.Directory]::CreateDirectory($directory) }

  $projectFiles = @(
    [pscustomobject]@{ Path = (Join-Path $project 'package.json'); Text = "{`n  `"name`": `"codehangar-d5-owner-fixture`",`n  `"private`": true,`n  `"description`": `"Synthetic disposable D5 fixture. No credentials or owner data.`"`n}`n" },
    [pscustomobject]@{ Path = (Join-Path $src 'index.js'); Text = "import { syntheticValue } from '../lib/util.js';`nconsole.log(``D5 synthetic `${syntheticValue}``);`n" },
    [pscustomobject]@{ Path = (Join-Path $lib 'util.js'); Text = "export const syntheticValue = 'DISPOSABLE_D5_OWNER_FIXTURE';`n" }
  )
  foreach ($file in $projectFiles) { Write-D5NewText -Path $file.Path -Text $file.Text }
  $junctionPath = Join-Path $lib 'self'
  [void](New-Item -ItemType Junction -Path $junctionPath -Target $project -ErrorAction Stop)
  $junction = Get-Item -LiteralPath $junctionPath -Force
  if ([string]$junction.LinkType -cne 'Junction' -or
      -not [string]::Equals((Get-D5FullPath ([string]@($junction.Target)[0])), (Get-D5FullPath $project), [System.StringComparison]::OrdinalIgnoreCase)) {
    throw 'The self-junction was not created with the exact project target.'
  }

  Write-D5NewBytes -Path (Join-Path $qaCopy 'READY.json') -Bytes $qaPair.Ready.Bytes
  Write-D5NewBytes -Path (Join-Path $qaCopy 'artifacts.json') -Bytes $qaPair.Artifacts.Bytes
  $trackedVerifierScript = Get-D5FullPath $PSCommandPath
  $expectedTrackedVerifierScript = Get-D5FullPath (Join-Path $source.Root 'scripts\new-d5-owner-fixture.ps1')
  if (-not $script:D5SelfTestActive -and
      -not [string]::Equals($trackedVerifierScript, $expectedTrackedVerifierScript, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw 'D5 fixture creation must run through the tracked source script.'
  }
  $trackedVerificationBase = @(
    'pwsh',
    '-NoProfile',
    '-File', (ConvertTo-D5PowerShellLiteral $trackedVerifierScript),
    '-Verify',
    '-OutputDirectory', (ConvertTo-D5PowerShellLiteral $output),
    '-QaPairDirectory', (ConvertTo-D5PowerShellLiteral $qaPair.Root),
    '-ExpectedQaPairReadySha256', $qaPair.Ready.Sha256,
    '-RepositoryRoot', (ConvertTo-D5PowerShellLiteral $source.Root)
  ) -join ' '
  $precheckCommand = "$trackedVerificationBase -ExpectedState Before"
  $postcheckCommand = "$trackedVerificationBase -ExpectedState After"
  $verifierPath = Join-Path $output 'verify-fixture.ps1'
  Write-D5NewText -Path $verifierPath -Text ((New-D5VerifierText -Source $source -QaPair $qaPair `
      -ProjectRoot (Get-D5FullPath $project) -GitCustody $gitCustody -SourceCustody $sourceCustody `
      -PrecheckCommand $precheckCommand -PostcheckCommand $postcheckCommand).TrimEnd() + "`n")
  $guidePath = Join-Path $output 'OWNER-GUIDE.md'
  $guide = @'
# D5 owner fixture

This directory contains only a synthetic disposable project. The project has exactly three ordinary files and `project\lib\self`, an NTFS junction that points to the project root.

This fixture is complete only when `FINALIZED.json` exists and the normal verifier below returns `"mode":"complete"`.

Before the owner journey, run this tracked-source verification. It reconstructs
and locks the exact generated verifier before executing it:

```powershell
__PRECHECK_COMMAND__
```

Use the AI Connector executable from the QA pair at `__QA_PAIR_ROOT__`, whose exact `READY.json`, `artifacts.json`, payload count, and payload inventory digest are copied or bound under this fixture's `qa-pair` directory. Add only `__PROJECT_ROOT__` to Code Hangar. In **Review & clean**, exercise the D5 live Second opinion flow for the whole synthetic project. The expected accepted result is that the three ordinary files are deleted while `lib\self` remains an unchanged junction. The owner must make every visible choice; this fixture does not launch the application or perform a mutation.

After the owner journey, run:

```powershell
__POSTCHECK_COMMAND__
```

`verify-fixture.ps1` is an internally generated evidence component. Use the
tracked command above for owner verification. Do not aim Code Hangar at the
outer fixture directory and do not recursively traverse `project\lib\self`.
'@
  $guide = [string]::Format(
    [System.Globalization.CultureInfo]::InvariantCulture,
    $guide.Replace('__PRECHECK_COMMAND__', '{0}').Replace('__POSTCHECK_COMMAND__', '{1}').Replace('__QA_PAIR_ROOT__', '{2}').Replace('__PROJECT_ROOT__', '{3}'),
    $precheckCommand,
    $postcheckCommand,
    $qaPair.Root,
    $project
  )
  Write-D5NewText -Path $guidePath -Text ($guide.Trim() + "`n")

  $records = [System.Collections.Generic.List[object]]::new()
  foreach ($file in $projectFiles) { $records.Add((Get-D5FileRecord -Root $output -Path $file.Path -Role project)) }
  $records.Add((Get-D5FileRecord -Root $output -Path $verifierPath -Role evidence))
  $records.Add((Get-D5FileRecord -Root $output -Path $guidePath -Role evidence))
  $records.Add((Get-D5FileRecord -Root $output -Path (Join-Path $qaCopy 'READY.json') -Role qa-pair))
  $records.Add((Get-D5FileRecord -Root $output -Path (Join-Path $qaCopy 'artifacts.json') -Role qa-pair))
  $orderedRecords = @($records | Sort-Object { [string]$_.relativePath } -CaseSensitive)
  $inventoryPath = Join-Path $output 'inventory.json'
  $readyPath = Join-Path $output 'READY.json'
  $readyCandidatePath = Join-Path $output ('.READY.pending-{0}.json' -f [guid]::NewGuid().ToString('N'))
  $createdAt = [DateTimeOffset]::UtcNow.ToString('o')
  [void](Assert-D5CurrentSourceCustodyState -Custody $sourceCustody)
  [void](Assert-D5QaPairCustodyState -Custody $qaPairCustody)
  $finalSource = Get-D5CleanSource -Repository $source.Root -GitExecutable $gitCustody.Path
  if ($finalSource.Head -cne $source.Head -or $finalSource.Tree -cne $source.Tree -or $finalSource.Branch -cne $source.Branch) {
    throw 'The clean source HEAD, tree or branch changed while the D5 fixture was being prepared.'
  }
  $finalPair = Read-D5QaPair -Directory $qaPair.Root -Source $finalSource
  if ($finalPair.Ready.Sha256 -cne $qaPair.Ready.Sha256 -or
      $finalPair.Artifacts.Sha256 -cne $qaPair.Artifacts.Sha256 -or
      [long]$finalPair.Payload.FileCount -ne [long]$qaPair.Payload.FileCount -or
      [string]$finalPair.Payload.InventorySha256 -cne [string]$qaPair.Payload.InventorySha256 -or
      (Get-D5Sha256 (Join-Path $qaCopy 'READY.json')) -cne $qaPair.Ready.Sha256 -or
      (Get-D5Sha256 (Join-Path $qaCopy 'artifacts.json')) -cne $qaPair.Artifacts.Sha256) {
    throw 'The exact source-bound QA pair changed while the D5 fixture was being prepared.'
  }
  Write-D5AtomicJson -Path $inventoryPath -Depth 12 -Value ([ordered]@{
      schema = 'codehangar/d5-owner-fixture/4'
      createdAtUtc = $createdAt
      fixtureRoot = $output
      projectRoot = Get-D5FullPath $project
      source = [ordered]@{ repositoryRoot = $source.Root; branch = $source.Branch; head = $source.Head; tree = $source.Tree; cleanAtCreation = $true }
      qaPair = [ordered]@{
        sourceDirectory = $qaPair.Root
        label = [string]$qaPair.Ready.Value.label
        sourceHead = $source.Head
        sourceTree = $source.Tree
        payloadFileCount = [long]$qaPair.Payload.FileCount
        payloadInventorySha256 = [string]$qaPair.Payload.InventorySha256
        ready = [ordered]@{ path = 'qa-pair/READY.json'; bytes = $qaPair.Ready.Length; sha256 = $qaPair.Ready.Sha256 }
        artifacts = [ordered]@{ path = 'qa-pair/artifacts.json'; bytes = $qaPair.Artifacts.Length; sha256 = $qaPair.Artifacts.Sha256 }
      }
      scenario = [ordered]@{ syntheticOnly = $true; ordinaryDisposableFiles = 3; expectedBefore = 'three files plus retained junction'; expectedAfter = 'zero files plus retained unchanged junction' }
      junction = [ordered]@{ relativePath = 'project/lib/self'; linkType = 'Junction'; target = (Get-D5FullPath $project); traversalAllowed = $false }
      directories = @('project', 'project/lib', 'project/src', 'qa-pair')
      files = $orderedRecords
      finalization = [ordered]@{
        inventoryPublishedAtomically = $true
        readyCandidateVerifiedBeforeRename = $true
        canonicalReadyReverifiedAfterRename = $true
        finalizedMarkerRequired = $true
      }
    })
  if ($SelfTestStopAfter -ceq 'AfterInventory') { throw 'D5 self-test interruption after inventory publication.' }
  $inventoryRead = Read-D5StrictJson -Path $inventoryPath -Label 'D5 inventory' -MaximumBytes 1MB
  Write-D5AtomicJson -Path $readyCandidatePath -Depth 6 -Value ([ordered]@{
      schema = 'codehangar/d5-owner-fixture-ready/4'
      ready = $true
      sourceHead = $source.Head
      sourceTree = $source.Tree
      inventory = 'inventory.json'
      inventoryBytes = [long]$inventoryRead.Length
      inventorySha256 = $inventoryRead.Sha256
      qaPair = [ordered]@{
        readySha256 = $qaPair.Ready.Sha256
        artifactsSha256 = $qaPair.Artifacts.Sha256
        payloadFileCount = [long]$qaPair.Payload.FileCount
        payloadInventorySha256 = [string]$qaPair.Payload.InventorySha256
      }
      precheck = $precheckCommand
      postcheck = $postcheckCommand
    })
  if ($SelfTestStopAfter -ceq 'AfterPendingReady') { throw 'D5 self-test interruption after pending READY publication.' }

  $candidateRead = Read-D5StrictJson -Path $readyCandidatePath -Label 'Pending D5 READY candidate' -MaximumBytes 64KB
  Assert-D5ExactProperties -Value $candidateRead.Value -Expected @('schema','ready','sourceHead','sourceTree','inventory','inventoryBytes','inventorySha256','qaPair','precheck','postcheck') -Label 'Pending D5 READY candidate'
  Assert-D5ExactProperties -Value $candidateRead.Value.qaPair -Expected @('readySha256','artifactsSha256','payloadFileCount','payloadInventorySha256') -Label 'Pending D5 READY candidate qaPair'
  Assert-D5JsonString -Value $candidateRead.Value.schema -Label 'Pending READY schema'
  Assert-D5JsonBoolean -Value $candidateRead.Value.ready -Expected $true -Label 'Pending READY ready'
  Assert-D5JsonInteger -Value $candidateRead.Value.inventoryBytes -Label 'Pending READY inventoryBytes'
  Assert-D5JsonInteger -Value $candidateRead.Value.qaPair.payloadFileCount -Label 'Pending READY qaPair payloadFileCount'
  foreach ($value in @($candidateRead.Value.inventorySha256, $candidateRead.Value.qaPair.readySha256, $candidateRead.Value.qaPair.artifactsSha256, $candidateRead.Value.qaPair.payloadInventorySha256)) {
    Assert-D5Sha256String -Value $value -Label 'Pending READY SHA-256 binding'
  }
  if ([string]$candidateRead.Value.schema -cne 'codehangar/d5-owner-fixture-ready/4' -or
      [string]$candidateRead.Value.sourceHead -cne $source.Head -or [string]$candidateRead.Value.sourceTree -cne $source.Tree -or
      [string]$candidateRead.Value.inventory -cne 'inventory.json' -or [long]$candidateRead.Value.inventoryBytes -ne $inventoryRead.Length -or
      [string]$candidateRead.Value.inventorySha256 -cne $inventoryRead.Sha256 -or
      [string]$candidateRead.Value.qaPair.readySha256 -cne $qaPair.Ready.Sha256 -or
      [string]$candidateRead.Value.qaPair.artifactsSha256 -cne $qaPair.Artifacts.Sha256 -or
      [long]$candidateRead.Value.qaPair.payloadFileCount -ne [long]$qaPair.Payload.FileCount -or
      [string]$candidateRead.Value.qaPair.payloadInventorySha256 -cne [string]$qaPair.Payload.InventorySha256) {
    throw 'The pending D5 READY candidate does not bind the exact inventory, source, and QA pair.'
  }
  $candidateLock = $null
  $fileCustody = [System.Collections.Generic.List[object]]::new()
  $directoryCustody = [System.Collections.Generic.List[System.IDisposable]]::new()
  $normalVerificationText = $null
  try {
    $candidateLock = [System.IO.FileStream]::new(
      $readyCandidatePath,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read -bor [System.IO.FileShare]::Delete
    )
    $lockedCandidateEvidence = Get-D5LockedStreamEvidence -Stream $candidateLock -Label 'Pending D5 READY candidate'
    if ($lockedCandidateEvidence.Length -ne $candidateRead.Length -or $lockedCandidateEvidence.Sha256 -cne $candidateRead.Sha256) {
      throw 'The pending D5 READY candidate changed during final verification.'
    }
    if ($SelfTestStopAfter -ceq 'AfterPendingVerification') { throw 'D5 self-test interruption after pending READY verification.' }
    if ($SelfTestSubstitutePendingAfterLock) {
      $displacedCandidate = "$readyCandidatePath.displaced"
      [System.IO.File]::Move($readyCandidatePath, $displacedCandidate)
      Write-D5NewText -Path $readyCandidatePath -Text "{`"schema`":`"codehangar/d5-owner-fixture-ready/4`",`"selfTestSubstitution`":true}`n"
    }
    [System.IO.File]::Move($readyCandidatePath, $readyPath)
    if ($SelfTestStopAfter -ceq 'AfterReady') { throw 'D5 self-test interruption after canonical READY publication.' }

    foreach ($directory in @($output, $project, $lib, $src, $qaCopy)) {
      $directoryCustody.Add((Open-D5DirectoryCustodyLock -Path $directory -Label "D5 finalization directory '$directory'"))
    }
    $directoryCustody.Add((Open-D5DirectoryCustodyLock -Path $junctionPath -Label 'D5 retained junction' -AllowReparseLeaf))

    $custodyExpectations = [System.Collections.Generic.List[object]]::new()
    foreach ($record in $orderedRecords) {
      $custodyExpectations.Add([pscustomobject]@{
          Path = Join-Path $output ([string]$record.relativePath).Replace('/', '\')
          Length = [long]$record.bytes
          Sha256 = [string]$record.sha256
          Label = "Fixture file '$($record.relativePath)'"
        })
    }
    $custodyExpectations.Add([pscustomobject]@{ Path = $inventoryPath; Length = $inventoryRead.Length; Sha256 = $inventoryRead.Sha256; Label = 'inventory.json' })
    $custodyExpectations.Add([pscustomobject]@{ Path = $readyPath; Length = $candidateRead.Length; Sha256 = $candidateRead.Sha256; Label = 'canonical READY.json' })
    foreach ($expectation in $custodyExpectations) {
      $stream = Open-D5FileReadLock -Path $expectation.Path -Label $expectation.Label
      $fileCustody.Add([pscustomobject]@{ Stream = $stream; Expected = $expectation })
      $evidence = Get-D5LockedStreamEvidence -Stream $stream -Label $expectation.Label
      if ($evidence.Length -ne [long]$expectation.Length -or $evidence.Sha256 -cne [string]$expectation.Sha256) {
        throw "$($expectation.Label) changed before finalization custody was acquired."
      }
    }
    $canonicalReadyRead = Read-D5StrictJson -Path $readyPath -Label 'Canonical D5 READY' -MaximumBytes 64KB
    if ($canonicalReadyRead.Length -ne $candidateRead.Length -or $canonicalReadyRead.Sha256 -cne $candidateRead.Sha256 -or
        -not [System.Linq.Enumerable]::SequenceEqual[byte]($canonicalReadyRead.Bytes, $candidateRead.Bytes)) {
      throw 'The canonical READY.json bytes do not match the locked pending candidate after rename.'
    }
    if (Test-Path -LiteralPath $readyCandidatePath) { throw 'The pending READY path still exists after publication.' }

    $preFinalizationOutput = @(& $verifierPath -ExpectedState Before -RequireCurrentSource -PreFinalization)
    $preFinalizationText = (($preFinalizationOutput | ForEach-Object { [string]$_ }) -join "`n").Trim()
    if ([string]::IsNullOrWhiteSpace($preFinalizationText)) { throw 'The generated D5 pre-finalization verifier returned no result.' }
    $finalVerificationPath = Join-Path $output 'final-verification.json'
    Write-D5NewText -Path $finalVerificationPath -Text ($preFinalizationText + "`n")
    $finalVerificationLock = Open-D5FileReadLock -Path $finalVerificationPath -Label 'final-verification.json'
    $finalVerificationEvidence = Get-D5LockedStreamEvidence -Stream $finalVerificationLock -Label 'final-verification.json'
    $fileCustody.Add([pscustomobject]@{
        Stream = $finalVerificationLock
        Expected = [pscustomobject]@{ Path = $finalVerificationPath; Length = $finalVerificationEvidence.Length; Sha256 = $finalVerificationEvidence.Sha256; Label = 'final-verification.json' }
      })
    $finalVerificationRead = Read-D5StrictJson -Path $finalVerificationPath -Label 'final-verification.json' -MaximumBytes 64KB
    if ($finalVerificationRead.Length -ne $finalVerificationEvidence.Length -or $finalVerificationRead.Sha256 -cne $finalVerificationEvidence.Sha256) {
      throw 'final-verification.json changed before validation under its custody lock.'
    }
    Assert-D5VerificationResult -Value $finalVerificationRead.Value -Mode complete-candidate -State Before -Source $source -QaPair $qaPair -ReadyEvidence $candidateRead -InventoryEvidence $inventoryRead -Label 'Saved pre-finalization result'
    if ($SelfTestStopAfter -ceq 'AfterFinalVerification') { throw 'D5 self-test interruption after final-verification publication.' }

    [void](Assert-D5CurrentSourceCustodyState -Custody $sourceCustody)
    [void](Assert-D5QaPairCustodyState -Custody $qaPairCustody)
    $reassertedSource = Get-D5CleanSource -Repository $source.Root -GitExecutable $gitCustody.Path
    if ($reassertedSource.Head -cne $source.Head -or $reassertedSource.Tree -cne $source.Tree -or $reassertedSource.Branch -cne $source.Branch) {
      throw 'The clean source changed during D5 finalization.'
    }
    $reassertedPair = Read-D5QaPair -Directory $qaPair.Root -Source $reassertedSource
    if ($reassertedPair.Ready.Sha256 -cne $qaPair.Ready.Sha256 -or
        $reassertedPair.Artifacts.Sha256 -cne $qaPair.Artifacts.Sha256 -or
        [long]$reassertedPair.Payload.FileCount -ne [long]$qaPair.Payload.FileCount -or
        [string]$reassertedPair.Payload.InventorySha256 -cne [string]$qaPair.Payload.InventorySha256) {
      throw 'The exact source-bound QA pair changed during D5 finalization.'
    }
    foreach ($custody in $fileCustody) {
      $evidence = Get-D5LockedStreamEvidence -Stream $custody.Stream -Label $custody.Expected.Label
      if ($evidence.Length -ne [long]$custody.Expected.Length -or $evidence.Sha256 -cne [string]$custody.Expected.Sha256) {
        throw "$($custody.Expected.Label) changed while finalization custody was held."
      }
    }

    $actualEntries = [System.Collections.Generic.List[string]]::new()
    foreach ($directory in @($output, $project, $lib, $src, $qaCopy)) {
      foreach ($child in @(Get-ChildItem -LiteralPath $directory -Force -ErrorAction Stop)) {
        $relative = [System.IO.Path]::GetRelativePath($output, $child.FullName).Replace('\', '/')
        if (($child.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) { $actualEntries.Add("R:$relative") }
        elseif ($child.PSIsContainer) { $actualEntries.Add("D:$relative") }
        else { $actualEntries.Add("F:$relative") }
      }
    }
    $expectedEntries = @(
      'D:project','D:project/lib','D:project/src','D:qa-pair','R:project/lib/self',
      'F:project/package.json','F:project/src/index.js','F:project/lib/util.js',
      'F:qa-pair/READY.json','F:qa-pair/artifacts.json','F:verify-fixture.ps1','F:OWNER-GUIDE.md',
      'F:inventory.json','F:READY.json','F:final-verification.json'
    )
    $actualEntrySet = @($actualEntries | Sort-Object -CaseSensitive)
    $expectedEntrySet = @($expectedEntries | Sort-Object -CaseSensitive)
    if (($actualEntrySet -join "`n") -cne ($expectedEntrySet -join "`n")) {
      throw 'The fixture namespace changed before FINALIZED.json publication.'
    }

    $finalizedPath = Join-Path $output 'FINALIZED.json'
    Write-D5AtomicJson -Path $finalizedPath -Depth 8 -Value ([ordered]@{
        schema = 'codehangar/d5-owner-fixture-finalized/4'
        finalizedAtUtc = [DateTimeOffset]::UtcNow.ToString('o')
        fixtureRoot = $output
        projectRoot = Get-D5FullPath $project
        ready = [ordered]@{ path = 'READY.json'; bytes = $candidateRead.Length; sha256 = $candidateRead.Sha256 }
        inventory = [ordered]@{ path = 'inventory.json'; bytes = $inventoryRead.Length; sha256 = $inventoryRead.Sha256 }
        finalVerification = [ordered]@{
          path = 'final-verification.json'
          bytes = $finalVerificationRead.Length
          sha256 = $finalVerificationRead.Sha256
          mode = 'complete-candidate'
          passed = $true
        }
        source = [ordered]@{ repositoryRoot = $source.Root; branch = $source.Branch; head = $source.Head; tree = $source.Tree }
        qaPair = [ordered]@{
          sourceDirectory = $qaPair.Root
          label = [string]$qaPair.Ready.Value.label
          readySha256 = $qaPair.Ready.Sha256
          artifactsSha256 = $qaPair.Artifacts.Sha256
          payloadFileCount = [long]$qaPair.Payload.FileCount
          payloadInventorySha256 = [string]$qaPair.Payload.InventorySha256
        }
      })

    $normalOutput = @(& $verifierPath -ExpectedState Before -RequireCurrentSource)
    $normalVerificationText = (($normalOutput | ForEach-Object { [string]$_ }) -join "`n").Trim()
    if ([string]::IsNullOrWhiteSpace($normalVerificationText)) { throw 'The generated D5 normal verifier returned no result.' }
    try { $normalVerification = $normalVerificationText | ConvertFrom-Json } catch { throw "The generated D5 normal verifier returned invalid JSON: $($_.Exception.Message)" }
    Assert-D5VerificationResult -Value $normalVerification -Mode complete -State Before -Source $source -QaPair $qaPair -ReadyEvidence $candidateRead -InventoryEvidence $inventoryRead -Label 'Fresh normal verification result'
  } finally {
    for ($index = $fileCustody.Count - 1; $index -ge 0; $index--) { $fileCustody[$index].Stream.Dispose() }
    for ($index = $directoryCustody.Count - 1; $index -ge 0; $index--) { $directoryCustody[$index].Dispose() }
    if ($null -ne $candidateLock) { $candidateLock.Dispose() }
  }
  return [pscustomobject]@{ OutputDirectory = $output; Verification = $normalVerificationText }
  } finally {
    Close-D5QaPairCustody -Custody $qaPairCustody
    Close-D5CurrentSourceCustody -Custody $sourceCustody
    $gitCustody.Stream.Dispose()
  }
}

function Invoke-D5TrackedVerification {
  param(
    [Parameter(Mandatory = $true)][string]$FixtureDirectory,
    [Parameter(Mandatory = $true)][string]$PairDirectory,
    [Parameter(Mandatory = $true)][string]$SourceRepository,
    [string]$ExpectedPairReadySha256,
    [Parameter(Mandatory = $true)][ValidateSet('Before', 'After')][string]$State
  )

  $gitCustody = Open-D5GitCustody -Repository $SourceRepository
  $sourceCustody = $null
  $qaPairCustody = $null
  $verifierLock = $null
  try {
    $source = Get-D5CleanSource -Repository $SourceRepository -GitExecutable $gitCustody.Path
    $sourceCustody = Open-D5CurrentSourceCustody -Source $source -GitExecutable $gitCustody.Path
    $qaPair = Read-D5QaPair -Directory $PairDirectory -Source $source
    if ([string]::IsNullOrWhiteSpace($ExpectedPairReadySha256)) {
      if (-not $script:D5SelfTestActive) { throw 'The expected QA-pair READY.json SHA-256 is required.' }
      $ExpectedPairReadySha256 = $qaPair.Ready.Sha256
    }
    if ($ExpectedPairReadySha256 -cnotmatch '^[0-9a-f]{64}$' -or
        $qaPair.Ready.Sha256 -cne $ExpectedPairReadySha256) {
      throw 'The QA pair READY.json does not match the out-of-band expected SHA-256.'
    }
    $qaPairCustody = Open-D5QaPairCustody -QaPair $qaPair -Source $source

    $fixture = Assert-D5PlainPathChain -Path $FixtureDirectory -Label 'D5 fixture root' -RequireLeaf
    $fixtureItem = Get-Item -LiteralPath $fixture -Force -ErrorAction Stop
    if (-not $fixtureItem.PSIsContainer) { throw 'The D5 fixture root must be a directory.' }
    if ([string]::Equals($fixture, $source.Root, [System.StringComparison]::OrdinalIgnoreCase) -or
        [string]::Equals($fixture, $qaPair.Root, [System.StringComparison]::OrdinalIgnoreCase) -or
        (Test-D5PathInside -Parent $source.Root -Child $fixture) -or
        (Test-D5PathInside -Parent $qaPair.Root -Child $fixture)) {
      throw 'The D5 fixture root must remain outside the source repository and QA pair.'
    }

    $trackedVerifierScript = Get-D5FullPath $PSCommandPath
    $expectedTrackedVerifierScript = Get-D5FullPath (Join-Path $source.Root 'scripts\new-d5-owner-fixture.ps1')
    if (-not $script:D5SelfTestActive -and
        -not [string]::Equals($trackedVerifierScript, $expectedTrackedVerifierScript, [System.StringComparison]::OrdinalIgnoreCase)) {
      throw 'D5 owner verification must run through the tracked source script.'
    }
    $trackedVerificationBase = @(
      'pwsh',
      '-NoProfile',
      '-File', (ConvertTo-D5PowerShellLiteral $trackedVerifierScript),
      '-Verify',
      '-OutputDirectory', (ConvertTo-D5PowerShellLiteral $fixture),
      '-QaPairDirectory', (ConvertTo-D5PowerShellLiteral $qaPair.Root),
      '-ExpectedQaPairReadySha256', $qaPair.Ready.Sha256,
      '-RepositoryRoot', (ConvertTo-D5PowerShellLiteral $source.Root)
    ) -join ' '
    $precheckCommand = "$trackedVerificationBase -ExpectedState Before"
    $postcheckCommand = "$trackedVerificationBase -ExpectedState After"
    $projectRoot = Get-D5FullPath (Join-Path $fixture 'project')
    $verifierPath = Get-D5FullPath (Join-Path $fixture 'verify-fixture.ps1')
    $expectedVerifierText = (New-D5VerifierText -Source $source -QaPair $qaPair `
        -ProjectRoot $projectRoot -GitCustody $gitCustody -SourceCustody $sourceCustody `
        -PrecheckCommand $precheckCommand -PostcheckCommand $postcheckCommand).TrimEnd() + "`n"
    $expectedVerifierBytes = $script:D5Utf8NoBom.GetBytes($expectedVerifierText)
    $expectedVerifierSha256 = [System.Convert]::ToHexString(
      [System.Security.Cryptography.SHA256]::HashData($expectedVerifierBytes)
    ).ToLowerInvariant()

    $verifierLock = Open-D5FileReadLock -Path $verifierPath -Label 'Generated D5 verifier'
    $verifierEvidence = Get-D5LockedStreamEvidence -Stream $verifierLock -Label 'Generated D5 verifier'
    if ($verifierEvidence.Length -ne $expectedVerifierBytes.Length -or
        $verifierEvidence.Sha256 -cne $expectedVerifierSha256) {
      throw 'The generated D5 verifier does not match the exact tracked-source template and bindings.'
    }

    $verificationOutput = @(& $verifierPath -ExpectedState $State -RequireCurrentSource)
    if ($verificationOutput.Count -ne 1 -or $verificationOutput[0] -isnot [string] -or
        [string]::IsNullOrWhiteSpace([string]$verificationOutput[0])) {
      throw 'The generated D5 verifier did not return exactly one JSON result.'
    }
    $verificationText = ([string]$verificationOutput[0]).Trim()
    $verificationDocument = $null
    try {
      $verificationDocument = [System.Text.Json.JsonDocument]::Parse($verificationText)
      Assert-D5UniqueJsonProperties -Element $verificationDocument.RootElement -Label 'Tracked D5 verification result'
    } finally {
      if ($null -ne $verificationDocument) { $verificationDocument.Dispose() }
    }
    $verification = $verificationText | ConvertFrom-Json -DateKind String
    $inventory = Read-D5StrictJson -Path (Join-Path $fixture 'inventory.json') -Label 'D5 inventory' -MaximumBytes 1MB
    $ready = Read-D5StrictJson -Path (Join-Path $fixture 'READY.json') -Label 'D5 READY' -MaximumBytes 64KB
    Assert-D5VerificationResult -Value $verification -Mode complete -State $State -Source $source -QaPair $qaPair `
      -ReadyEvidence $ready -InventoryEvidence $inventory -Label 'Tracked D5 verification result'

    $finalVerifierEvidence = Get-D5LockedStreamEvidence -Stream $verifierLock -Label 'Generated D5 verifier'
    if ($finalVerifierEvidence.Length -ne $verifierEvidence.Length -or
        $finalVerifierEvidence.Sha256 -cne $verifierEvidence.Sha256) {
      throw 'The generated D5 verifier changed while its tracked wrapper held custody.'
    }
    [void](Assert-D5CurrentSourceCustodyState -Custody $sourceCustody)
    [void](Assert-D5QaPairCustodyState -Custody $qaPairCustody)
    $finalSource = Get-D5CleanSource -Repository $source.Root -GitExecutable $gitCustody.Path
    if ($finalSource.Head -cne $source.Head -or $finalSource.Tree -cne $source.Tree -or
        $finalSource.Branch -cne $source.Branch) {
      throw 'The current clean source changed during tracked D5 verification.'
    }
    return $verificationText
  } finally {
    if ($null -ne $verifierLock) { $verifierLock.Dispose() }
    Close-D5QaPairCustody -Custody $qaPairCustody
    Close-D5CurrentSourceCustody -Custody $sourceCustody
    $gitCustody.Stream.Dispose()
  }
}

function Invoke-D5ExpectedFailure {
  param(
    [Parameter(Mandatory = $true)][scriptblock]$Action,
    [Parameter(Mandatory = $true)][string]$Label,
    [string]$MessagePattern
  )
  $failed = $false
  try { & $Action | Out-Null } catch {
    $failed = $true
    if (-not [string]::IsNullOrWhiteSpace($MessagePattern) -and $_.Exception.Message -notmatch $MessagePattern) {
      throw "Self-test rejection for $Label had an unexpected message: $($_.Exception.Message)"
    }
  }
  if (-not $failed) { throw "Self-test expected rejection: $Label" }
}

function Remove-D5SelfTestTree {
  param([Parameter(Mandatory = $true)][string]$Path)
  $full = Get-D5FullPath $Path
  $temp = Get-D5FullPath ([System.IO.Path]::GetTempPath())
  if (-not (Test-D5PathInside -Parent $temp -Child $full) -or [System.IO.Path]::GetFileName($full) -cnotmatch '^codehangar-d5-selftest-[0-9a-f]{32}$') {
    throw "Refusing unsafe self-test cleanup target: $full"
  }
  $pending = [System.Collections.Generic.Stack[string]]::new()
  $directories = [System.Collections.Generic.List[string]]::new()
  $pending.Push($full)
  while ($pending.Count -ne 0) {
    $directory = $pending.Pop()
    $directoryItem = Get-Item -LiteralPath $directory -Force -ErrorAction Stop
    if (-not $directoryItem.PSIsContainer -or ($directoryItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw "Self-test cleanup encountered a reparse directory before enumeration: $directory"
    }
    $directories.Add($directory)
    foreach ($item in @(Get-ChildItem -LiteralPath $directory -Force -ErrorAction Stop)) {
      if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
        if ([string]$item.LinkType -eq 'Junction') { [System.IO.Directory]::Delete($item.FullName) }
        else { throw "Unexpected reparse point in self-test cleanup: $($item.FullName)" }
      } elseif ($item.PSIsContainer) { $pending.Push($item.FullName) }
      else {
        if (($item.Attributes -band [System.IO.FileAttributes]::ReadOnly) -ne 0) {
          [System.IO.File]::SetAttributes($item.FullName, ($item.Attributes -band (-bnot [System.IO.FileAttributes]::ReadOnly)))
        }
        [System.IO.File]::Delete($item.FullName)
      }
    }
  }
  for ($index = $directories.Count - 1; $index -ge 0; $index--) {
    $directory = $directories[$index]
    $unexpected = @(Get-ChildItem -LiteralPath $directory -Force -ErrorAction Stop)
    if ($unexpected.Count -ne 0) { throw "Self-test cleanup found a late or unexpected entry: $($unexpected[0].FullName)" }
    $attributes = [System.IO.File]::GetAttributes($directory)
    if (($attributes -band [System.IO.FileAttributes]::ReadOnly) -ne 0) {
      [System.IO.File]::SetAttributes($directory, ($attributes -band (-bnot [System.IO.FileAttributes]::ReadOnly)))
    }
    [System.IO.Directory]::Delete($directory)
  }
}

function Invoke-D5SelfTest {
  $root = Join-Path ([System.IO.Path]::GetTempPath()) ("codehangar-d5-selftest-{0}" -f [Guid]::NewGuid().ToString('N'))
  [void][System.IO.Directory]::CreateDirectory($root)
  $previousSelfTestActive = $script:D5SelfTestActive
  $script:D5SelfTestActive = $true
  try {
    $repo = Join-Path $root 'repo'; [void][System.IO.Directory]::CreateDirectory($repo)
    [void](Invoke-D5GitText -Repository $repo -Arguments @('init', '--initial-branch=main') -Label 'Self-test Git init')
    [void](Invoke-D5GitText -Repository $repo -Arguments @('config', 'user.name', 'Code Hangar D5 Self-test') -Label 'Self-test Git name')
    [void](Invoke-D5GitText -Repository $repo -Arguments @('config', 'user.email', 'd5-selftest@example.invalid') -Label 'Self-test Git email')
    Write-D5NewText -Path (Join-Path $repo 'tracked.txt') -Text "synthetic source`n"
    [void](Invoke-D5GitText -Repository $repo -Arguments @('add', '--', 'tracked.txt') -Label 'Self-test Git add')
    [void](Invoke-D5GitText -Repository $repo -Arguments @('commit', '-m', 'Synthetic source') -Label 'Self-test Git commit')
    $source = Get-D5CleanSource -Repository $repo
    $sourceGitCustody = Open-D5GitCustody -Repository $repo
    $sourceLockTest = $null
    try {
      $sourceLockTest = Open-D5CurrentSourceCustody -Source $source -GitExecutable $sourceGitCustody.Path
      $writeRejected = $false
      try {
        $unexpectedWritableStream = [System.IO.FileStream]::new(
          (Join-Path $repo 'tracked.txt'),
          [System.IO.FileMode]::Open,
          [System.IO.FileAccess]::Write,
          [System.IO.FileShare]::ReadWrite
        )
        $unexpectedWritableStream.Dispose()
      } catch [System.IO.IOException] {
        $writeRejected = $true
      }
      if (-not $writeRejected) { throw 'Tracked-source custody did not reject a concurrent writer.' }
      [void](Assert-D5CurrentSourceCustodyState -Custody $sourceLockTest)
    } finally {
      Close-D5CurrentSourceCustody -Custody $sourceLockTest
      $sourceGitCustody.Stream.Dispose()
    }
    $pair = Join-Path $root 'pair'; [void][System.IO.Directory]::CreateDirectory($pair)
    $payloadPath = Join-Path $pair 'connector-payload.bin'
    Write-D5NewBytes -Path $payloadPath -Bytes ([byte[]](0x43, 0x48, 0x44, 0x35))
    $artifactsPath = Join-Path $pair 'artifacts.json'
    Write-D5AtomicJson -Path $artifactsPath -Depth 8 -Value ([ordered]@{
        schema = 'codehangar/qa-pair/2'; schemaVersion = 2; label = 'd5-selftest'; builtAtUtc = [DateTimeOffset]::UtcNow.ToString('o')
        qaOnly = $true; installer = $false; signed = $false
        source = [ordered]@{ branch = 'main'; head = $source.Head; tree = $source.Tree; cleanBeforeBuild = $true; cleanAfterBuild = $true; trackedFileCount = 1; trackedFilesSha256 = ('11' * 32); sourceSnapshot = 'source-snapshot.json'; sourceSnapshotSha256 = ('22' * 32); snapshotVerifiedAfterBuild = $true; sourceReadLockedDuringBuild = $true; sourceReadLockCount = 1 }
        finalization = [ordered]@{ readyMarker = 'READY.json'; exactFileSetRequired = $true; payloadReadLockedDuringFinalVerification = $true }
      })
    $pairInventory = Get-D5QaPayloadInventory -Root $pair -Label 'Self-test QA pair payload'
    $expectedPairFiles = @(
      [pscustomobject][ordered]@{ path = 'artifacts.json'; bytes = [long](Get-Item -LiteralPath $artifactsPath).Length; sha256 = Get-D5Sha256 $artifactsPath },
      [pscustomobject][ordered]@{ path = 'connector-payload.bin'; bytes = [long](Get-Item -LiteralPath $payloadPath).Length; sha256 = Get-D5Sha256 $payloadPath }
    )
    $expectedPairDigest = [ordered]@{ directories = @(); files = $expectedPairFiles } | ConvertTo-Json -Depth 5 -Compress
    $expectedPairInventorySha256 = [System.Convert]::ToHexString(
      [System.Security.Cryptography.SHA256]::HashData($script:D5Utf8NoBom.GetBytes($expectedPairDigest))
    ).ToLowerInvariant()
    if ($pairInventory.FileCount -ne 2 -or $pairInventory.InventorySha256 -cne $expectedPairInventorySha256) {
      throw 'Self-test QA inventory did not match the independently assembled builder-schema inventory.'
    }
    Write-D5AtomicJson -Path (Join-Path $pair 'READY.json') -Depth 6 -Value ([ordered]@{
        schema = 'codehangar/qa-pair-ready/1'; label = 'd5-selftest'; sourceHead = $source.Head; sourceTree = $source.Tree
        artifactsSha256 = Get-D5Sha256 $artifactsPath
        payloadFileCount = $pairInventory.FileCount
        payloadInventorySha256 = $pairInventory.InventorySha256
      })
    $qaPairLockTest = Read-D5QaPair -Directory $pair -Source $source
    $qaPairCustodyTest = Open-D5QaPairCustody -QaPair $qaPairLockTest -Source $source
    try {
      $qaWriteRejected = $false
      try {
        $unexpectedQaWritableStream = [System.IO.FileStream]::new(
          $payloadPath,
          [System.IO.FileMode]::Open,
          [System.IO.FileAccess]::Write,
          [System.IO.FileShare]::ReadWrite
        )
        $unexpectedQaWritableStream.Dispose()
      } catch [System.IO.IOException] {
        $qaWriteRejected = $true
      }
      if (-not $qaWriteRejected) { throw 'QA-pair custody did not reject a concurrent payload writer.' }
      [void](Assert-D5QaPairCustodyState -Custody $qaPairCustodyTest)
    } finally {
      Close-D5QaPairCustody -Custody $qaPairCustodyTest
    }
    $pairAReadySha256 = (Read-D5StrictJson -Path (Join-Path $pair 'READY.json') -Label 'Self-test QA pair A READY' -MaximumBytes 64KB).Sha256
    $pairB = Join-Path $root 'pair-b'
    Copy-Item -LiteralPath $pair -Destination $pairB -Recurse -Force
    [System.IO.File]::WriteAllBytes((Join-Path $pairB 'connector-payload.bin'), [byte[]](0x43, 0x48, 0x44, 0x35, 0x42))
    $pairBInventory = Get-D5QaPayloadInventory -Root $pairB -Label 'Self-test coherent QA pair B payload'
    $pairBArtifactsSha256 = Get-D5Sha256 (Join-Path $pairB 'artifacts.json')
    $pairBReadyValue = [ordered]@{
      schema = 'codehangar/qa-pair-ready/1'; label = 'd5-selftest'; sourceHead = $source.Head; sourceTree = $source.Tree
      artifactsSha256 = $pairBArtifactsSha256
      payloadFileCount = $pairBInventory.FileCount
      payloadInventorySha256 = $pairBInventory.InventorySha256
    }
    [System.IO.File]::WriteAllText(
      (Join-Path $pairB 'READY.json'),
      (($pairBReadyValue | ConvertTo-Json -Depth 6) + "`n"),
      $script:D5Utf8NoBom
    )
    [void](Read-D5QaPair -Directory $pairB -Source $source)
    $pairSubstitutionOutput = Join-Path $root 'pair-substitution-fixture'
    Invoke-D5ExpectedFailure -Label 'whole coherent QA-pair B substitution under hash A' `
      -MessagePattern 'out-of-band expected SHA-256' -Action {
      Invoke-D5FixtureRun -Destination $pairSubstitutionOutput -PairDirectory $pairB -SourceRepository $repo `
        -ExpectedPairReadySha256 $pairAReadySha256
    }
    if (Test-Path -LiteralPath $pairSubstitutionOutput) {
      throw 'The coherent QA-pair substitution rejection created a fixture directory.'
    }
    $insideRepositoryOutput = Join-Path $repo 'fixture-must-stay-outside'
    Invoke-D5ExpectedFailure -Label 'output inside source repository' -MessagePattern 'must not be created inside the source repository' -Action {
      Invoke-D5FixtureRun -Destination $insideRepositoryOutput -PairDirectory $pair -SourceRepository $repo
    }
    if (Test-Path -LiteralPath $insideRepositoryOutput) { throw 'The inside-repository output rejection created a fixture directory.' }
    $unboundPairFile = Join-Path $pair 'unexpected.bin'
    Write-D5NewBytes -Path $unboundPairFile -Bytes ([byte[]](0x58))
    $rejectedOutput = Join-Path $root 'rejected-fixture'
    Invoke-D5ExpectedFailure -Label 'unbound QA payload file' -MessagePattern 'exact current payload inventory' -Action {
      Invoke-D5FixtureRun -Destination $rejectedOutput -PairDirectory $pair -SourceRepository $repo
    }
    if (Test-Path -LiteralPath $rejectedOutput) { throw 'Invalid QA-pair validation created an output directory.' }
    [System.IO.File]::Delete($unboundPairFile)
    $selfTestReadyPath = Join-Path $pair 'READY.json'
    [byte[]]$selfTestReadyBytes = [System.IO.File]::ReadAllBytes($selfTestReadyPath)
    $wrongTypeReady = ([System.IO.File]::ReadAllText($selfTestReadyPath, $script:D5Utf8NoBom)).Replace(
      ('"payloadFileCount": {0}' -f $pairInventory.FileCount),
      ('"payloadFileCount": "{0}"' -f $pairInventory.FileCount)
    )
    [System.IO.File]::WriteAllText($selfTestReadyPath, $wrongTypeReady, $script:D5Utf8NoBom)
    Invoke-D5ExpectedFailure -Label 'wrong JSON field type' -MessagePattern 'expected schemas' -Action {
      Invoke-D5FixtureRun -Destination $rejectedOutput -PairDirectory $pair -SourceRepository $repo
    }
    if (Test-Path -LiteralPath $rejectedOutput) { throw 'Wrong-type QA JSON created an output directory.' }
    [System.IO.File]::WriteAllBytes($selfTestReadyPath, $selfTestReadyBytes)
    foreach ($boundary in @('AfterInventory', 'AfterPendingReady', 'AfterPendingVerification', 'AfterReady', 'AfterFinalVerification')) {
      $boundaryOutput = Join-Path $root ('interrupted-' + $boundary.ToLowerInvariant())
      Invoke-D5ExpectedFailure -Label "interruption boundary $boundary" -MessagePattern 'self-test interruption' -Action {
        Invoke-D5FixtureRun -Destination $boundaryOutput -PairDirectory $pair -SourceRepository $repo -SelfTestStopAfter $boundary
      }
      if (Test-Path -LiteralPath (Join-Path $boundaryOutput 'FINALIZED.json')) {
        throw "D5 interruption boundary $boundary left an authoritative FINALIZED.json marker."
      }
      $boundaryReadyExists = Test-Path -LiteralPath (Join-Path $boundaryOutput 'READY.json') -PathType Leaf
      if ($boundary -in @('AfterReady', 'AfterFinalVerification')) {
        if (-not $boundaryReadyExists) { throw "D5 interruption boundary $boundary did not reach canonical READY publication." }
        $boundaryVerifier = Join-Path $boundaryOutput 'verify-fixture.ps1'
        Invoke-D5ExpectedFailure -Label "incomplete normal verification after $boundary" -MessagePattern 'requires final-verification.json and FINALIZED.json' -Action {
          & $boundaryVerifier -ExpectedState Before -RequireCurrentSource
        }
      } elseif ($boundaryReadyExists) {
        throw "D5 interruption boundary $boundary published READY.json too early."
      }
    }
    $raceOutput = Join-Path $root 'substituted-pending-fixture'
    Invoke-D5ExpectedFailure -Label 'pending READY A/B substitution race' -MessagePattern 'canonical READY.json' -Action {
      Invoke-D5FixtureRun -Destination $raceOutput -PairDirectory $pair -SourceRepository $repo -SelfTestSubstitutePendingAfterLock
    }
    if (Test-Path -LiteralPath (Join-Path $raceOutput 'FINALIZED.json')) {
      throw 'The pending READY A/B substitution race left FINALIZED.json.'
    }
    $output = Join-Path $root 'fixture'
    [void](Invoke-D5FixtureRun -Destination $output -PairDirectory $pair -SourceRepository $repo)
    $verifier = Join-Path $output 'verify-fixture.ps1'
    Invoke-D5ExpectedFailure -Label 'tracked verification with wrong QA-pair root hash' `
      -MessagePattern 'out-of-band expected SHA-256' -Action {
      Invoke-D5TrackedVerification -FixtureDirectory $output -PairDirectory $pair -SourceRepository $repo `
        -ExpectedPairReadySha256 ('00' * 32) -State Before
    }
    $trackedBeforeText = Invoke-D5TrackedVerification -FixtureDirectory $output -PairDirectory $pair -SourceRepository $repo -State Before
    $trackedBefore = $trackedBeforeText | ConvertFrom-Json
    if ([string]$trackedBefore.mode -cne 'complete' -or -not [bool]$trackedBefore.currentSourceRequired) {
      throw 'Tracked Before verification did not return the exact current-source complete result.'
    }
    [byte[]]$verifierBytes = [System.IO.File]::ReadAllBytes($verifier)
    $executionSentinel = Join-Path $root 'replaced-verifier-executed.txt'
    [System.IO.File]::WriteAllText(
      $verifier,
      "[System.IO.File]::WriteAllText('$($executionSentinel.Replace("'", "''"))', 'unsafe')`n",
      $script:D5Utf8NoBom
    )
    Invoke-D5ExpectedFailure -Label 'tracked wrapper rejects replaced generated verifier before execution' `
      -MessagePattern 'does not match the exact tracked-source template' -Action {
      Invoke-D5TrackedVerification -FixtureDirectory $output -PairDirectory $pair -SourceRepository $repo -State Before
    }
    if (Test-Path -LiteralPath $executionSentinel) {
      throw 'The tracked D5 wrapper executed a replaced generated verifier.'
    }
    [System.IO.File]::WriteAllBytes($verifier, $verifierBytes)
    $beforeResult = (& $verifier -ExpectedState Before -RequireCurrentSource) | ConvertFrom-Json
    if ([string]$beforeResult.mode -cne 'complete') { throw 'Normal Before verification did not return mode=complete.' }
    Invoke-D5ExpectedFailure -Label 'external pre-finalization mode after finalization' -MessagePattern 'already finalized' -Action {
      & $verifier -ExpectedState Before -RequireCurrentSource -PreFinalization
    }
    $guideText = [System.IO.File]::ReadAllText((Join-Path $output 'OWNER-GUIDE.md'), $script:D5Utf8NoBom)
    if (-not $guideText.Contains((Get-D5FullPath $PSCommandPath)) -or -not $guideText.Contains('-Verify') -or
        -not $guideText.Contains((Get-D5FullPath $pair)) -or -not $guideText.Contains((Join-Path $output 'project')) -or
        $guideText.Contains('$(') -or $guideText.Contains('$project') -or $guideText.Contains('$verifierPath')) {
      throw 'The generated owner guide did not contain the exact tracked verifier, QA-pair, and project paths.'
    }

    $unexpectedPending = Join-Path $output '.READY.pending-selftest.json'
    Write-D5NewText -Path $unexpectedPending -Text "{}`n"
    Invoke-D5ExpectedFailure -Label 'unexpected pending READY after finalization' -MessagePattern 'missing or unexpected ordinary file' -Action {
      & $verifier -ExpectedState Before -RequireCurrentSource
    }
    [System.IO.File]::Delete($unexpectedPending)

    $savedVerificationPath = Join-Path $output 'final-verification.json'
    [byte[]]$savedVerificationBytes = [System.IO.File]::ReadAllBytes($savedVerificationPath)
    $tamperedVerification = ([System.IO.File]::ReadAllText($savedVerificationPath, $script:D5Utf8NoBom)).Replace('"passed":true', '"passed":false')
    [System.IO.File]::WriteAllText($savedVerificationPath, $tamperedVerification, $script:D5Utf8NoBom)
    Invoke-D5ExpectedFailure -Label 'saved pre-finalization result tampering' -Action { & $verifier -ExpectedState Before -RequireCurrentSource }
    [System.IO.File]::WriteAllBytes($savedVerificationPath, $savedVerificationBytes)

    $finalizedPath = Join-Path $output 'FINALIZED.json'
    [byte[]]$finalizedBytes = [System.IO.File]::ReadAllBytes($finalizedPath)
    $tamperedFinalized = ([System.IO.File]::ReadAllText($finalizedPath, $script:D5Utf8NoBom)).Replace(
      'codehangar/d5-owner-fixture-finalized/4',
      'codehangar/d5-owner-fixture-finalized/999'
    )
    [System.IO.File]::WriteAllText($finalizedPath, $tamperedFinalized, $script:D5Utf8NoBom)
    Invoke-D5ExpectedFailure -Label 'FINALIZED binding tampering' -Action { & $verifier -ExpectedState Before -RequireCurrentSource }
    [System.IO.File]::WriteAllBytes($finalizedPath, $finalizedBytes)
    [void](& $verifier -ExpectedState Before -RequireCurrentSource)

    [byte[]]$payloadBytes = [System.IO.File]::ReadAllBytes($payloadPath)
    [System.IO.File]::WriteAllBytes($payloadPath, [byte[]](0x54, 0x41, 0x4d, 0x50, 0x45, 0x52))
    Invoke-D5ExpectedFailure -Label 'original QA payload tampering' -MessagePattern 'exact source-bound QA pair changed' -Action {
      & $verifier -ExpectedState Before
    }
    [System.IO.File]::WriteAllBytes($payloadPath, $payloadBytes)
    [void](& $verifier -ExpectedState Before)

    $pairReadyPath = Join-Path $pair 'READY.json'
    [byte[]]$pairReadyBytes = [System.IO.File]::ReadAllBytes($pairReadyPath)
    $duplicateReady = ([System.IO.File]::ReadAllText($pairReadyPath, $script:D5Utf8NoBom)).Replace(
      '"schema": "codehangar/qa-pair-ready/1",',
      '"schema": "codehangar/qa-pair-ready/1", "schema": "duplicate",'
    )
    [System.IO.File]::WriteAllText($pairReadyPath, $duplicateReady, $script:D5Utf8NoBom)
    Invoke-D5ExpectedFailure -Label 'duplicate JSON property' -MessagePattern 'duplicate JSON property' -Action {
      & $verifier -ExpectedState Before
    }
    [System.IO.File]::WriteAllBytes($pairReadyPath, $pairReadyBytes)
    [void](& $verifier -ExpectedState Before)

    $projectFile = Join-Path $output 'project\src\index.js'
    [byte[]]$original = [System.IO.File]::ReadAllBytes($projectFile)
    [System.IO.File]::WriteAllText($projectFile, 'tampered', $script:D5Utf8NoBom)
    Invoke-D5ExpectedFailure -Label 'project-file tampering' -Action { & $verifier -ExpectedState Before }
    [System.IO.File]::WriteAllBytes($projectFile, $original)

    $guide = Join-Path $output 'OWNER-GUIDE.md'
    Set-Content -LiteralPath $guide -Stream 'D5SelfTest' -Value 'unexpected stream'
    Invoke-D5ExpectedFailure -Label 'alternate data stream' -Action { & $verifier -ExpectedState Before }
    Remove-Item -LiteralPath $guide -Stream 'D5SelfTest'

    $junctionPath = Join-Path $output 'project\lib\self'
    [System.IO.Directory]::Delete($junctionPath)
    [void](New-Item -ItemType Junction -Path $junctionPath -Target $root)
    Invoke-D5ExpectedFailure -Label 'unsafe junction target' -Action { & $verifier -ExpectedState Before }
    [System.IO.Directory]::Delete($junctionPath)
    [void](New-Item -ItemType Junction -Path $junctionPath -Target (Join-Path $output 'project'))

    Invoke-D5ExpectedFailure -Label 'existing output overwrite' -Action {
      Invoke-D5FixtureRun -Destination $output -PairDirectory $pair -SourceRepository $repo
    }

    foreach ($relative in @('project\package.json', 'project\src\index.js', 'project\lib\util.js')) {
      [System.IO.File]::Delete((Join-Path $output $relative))
    }
    [void](& $verifier -ExpectedState After)
    $trackedAfterText = Invoke-D5TrackedVerification -FixtureDirectory $output -PairDirectory $pair -SourceRepository $repo -State After
    $trackedAfter = $trackedAfterText | ConvertFrom-Json
    if ([string]$trackedAfter.mode -cne 'complete' -or -not [bool]$trackedAfter.currentSourceRequired -or
        [long]$trackedAfter.deletedOrdinaryFiles -ne 3) {
      throw 'Tracked After verification did not return the exact current-source complete result.'
    }

    Write-D5NewText -Path (Join-Path $repo 'second.txt') -Text "source changed`n"
    [void](Invoke-D5GitText -Repository $repo -Arguments @('add', '--', 'second.txt') -Label 'Self-test second Git add')
    [void](Invoke-D5GitText -Repository $repo -Arguments @('commit', '-m', 'Changed source') -Label 'Self-test second Git commit')
    Invoke-D5ExpectedFailure -Label 'generated current-source mismatch' -Action { & $verifier -ExpectedState After -RequireCurrentSource }
    Invoke-D5ExpectedFailure -Label 'tracked-wrapper current-source mismatch' -Action {
      Invoke-D5TrackedVerification -FixtureDirectory $output -PairDirectory $pair -SourceRepository $repo -State After
    }
    [void](& $verifier -ExpectedState After)

    $readyPath = Join-Path $output 'READY.json'
    [byte[]]$readyBytes = [System.IO.File]::ReadAllBytes($readyPath)
    [byte[]]$bomBytes = [byte[]]::new($readyBytes.Length + 3)
    $bomBytes[0] = 0xEF; $bomBytes[1] = 0xBB; $bomBytes[2] = 0xBF
    [Array]::Copy($readyBytes, 0, $bomBytes, 3, $readyBytes.Length)
    [System.IO.File]::WriteAllBytes($readyPath, $bomBytes)
    Invoke-D5ExpectedFailure -Label 'BOM-prefixed JSON' -Action { & $verifier -ExpectedState After }

    Write-Output 'PASS: D5 owner-fixture self-test covered schema /4 complete Before/After, mandatory out-of-band QA READY root hash with coherent A/B substitution rejection, tracked-wrapper template reconstruction with replaced-script non-execution, continuous tracked-source and QA-pair custody with concurrent-writer rejection, five crash boundaries with no FINALIZED marker, pending READY A/B substitution rejection, unexpected-pending and final-binding tamper rejection, exact QA payload custody, strict final bindings, expanded guide paths, source-tree output refusal, malformed JSON, project tampering, ADS, unsafe junction target, output overwrite, current-source mismatch, and BOM-less JSON enforcement; no network or owner/UI mutation ran.'
  } finally {
    $script:D5SelfTestActive = $previousSelfTestActive
    if (Test-Path -LiteralPath $root) { Remove-D5SelfTestTree -Path $root }
  }
}

if ($SelfTest) {
  Invoke-D5SelfTest
  return
}

if ($Verify) {
  $verification = Invoke-D5TrackedVerification -FixtureDirectory $OutputDirectory -PairDirectory $QaPairDirectory `
    -SourceRepository $RepositoryRoot -ExpectedPairReadySha256 $ExpectedQaPairReadySha256 -State $ExpectedState
  Write-Output $verification
  return
}

$created = Invoke-D5FixtureRun -Destination $OutputDirectory -PairDirectory $QaPairDirectory `
  -SourceRepository $RepositoryRoot -ExpectedPairReadySha256 $ExpectedQaPairReadySha256
Write-Output "D5 owner fixture created and verified: $($created.OutputDirectory)"
Write-Output $created.Verification
