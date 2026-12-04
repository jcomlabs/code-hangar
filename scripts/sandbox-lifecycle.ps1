[CmdletBinding()]
param(
  [string]$EvidenceDir,
  [string]$BaselineLocalInstaller,
  [string]$CandidateLocalInstaller,
  [string]$CandidateConnectorInstaller,
  [string]$BaselineCatalogHelper,
  [string]$CandidateCatalogHelper,
  [ValidatePattern('^[0-9a-fA-F]{64}$')][string]$ExpectedBaselineLocalSha256,
  [ValidatePattern('^[0-9a-fA-F]{64}$')][string]$ExpectedCandidateLocalSha256,
  [ValidatePattern('^[0-9a-fA-F]{64}$')][string]$ExpectedCandidateConnectorSha256,
  [ValidatePattern('^[0-9a-fA-F]{64}$')][string]$ExpectedBaselineCatalogHelperSha256,
  [ValidatePattern('^[0-9a-fA-F]{64}$')][string]$ExpectedCandidateCatalogHelperSha256,
  [ValidatePattern('^\d+\.\d+\.\d+([-.][0-9A-Za-z.-]+)?$')][string]$BaselineVersion = "0.1.1",
  [ValidatePattern('^\d+\.\d+\.\d+([-.][0-9A-Za-z.-]+)?$')][string]$CandidateVersion = "0.1.3",
  [switch]$ValidateOnly,
  [switch]$Resume,
  [switch]$SelfTest,
  [ValidateRange(60, 3600)][int]$TimeoutSeconds = 1200
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'release-git.ps1')

$repoRoot = Split-Path -Parent $PSScriptRoot
$acceptanceRoot = [System.IO.Path]::GetFullPath((Join-Path $repoRoot ".local\acceptance\v$CandidateVersion\sandbox-lifecycle"))
$baselineTag = $BaselineVersion -replace '[^0-9A-Za-z]', ''
$candidateTag = $CandidateVersion -replace '[^0-9A-Za-z]', ''
$baselineLocalName = "Code Hangar_${BaselineVersion}_x64-setup.exe"
$candidateLocalName = "Code Hangar_${CandidateVersion}_x64-setup.exe"
$candidateConnectorName = "Code Hangar AI Connector_${CandidateVersion}_x64-setup.exe"
$baselineHelperName = "acceptance_catalog_${baselineTag}.exe"
$candidateHelperName = "acceptance_catalog_${candidateTag}.exe"

function Get-NonNullItems {
  param([object]$Value)
  return @($Value | Where-Object { $null -ne $_ })
}

function Get-Sha256 {
  param([Parameter(Mandatory = $true)][string]$Path)
  return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Initialize-LifecycleFileCustodyType {
  if ($null -ne ('CodeHangarLifecycleFileCustody' -as [type])) { return }

  Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

public static class CodeHangarLifecycleFileCustody
{
    private const uint GENERIC_READ = 0x80000000;
    private const uint FILE_SHARE_READ = 0x00000001;
    private const uint OPEN_EXISTING = 3;
    private const uint FILE_FLAG_OPEN_REPARSE_POINT = 0x00200000;
    private const uint FILE_ATTRIBUTE_DIRECTORY = 0x00000010;
    private const uint FILE_ATTRIBUTE_REPARSE_POINT = 0x00000400;

    [StructLayout(LayoutKind.Sequential)]
    private struct BY_HANDLE_FILE_INFORMATION
    {
        public uint FileAttributes;
        public System.Runtime.InteropServices.ComTypes.FILETIME CreationTime;
        public System.Runtime.InteropServices.ComTypes.FILETIME LastAccessTime;
        public System.Runtime.InteropServices.ComTypes.FILETIME LastWriteTime;
        public uint VolumeSerialNumber;
        public uint FileSizeHigh;
        public uint FileSizeLow;
        public uint NumberOfLinks;
        public uint FileIndexHigh;
        public uint FileIndexLow;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle CreateFileW(
        string fileName,
        uint desiredAccess,
        uint shareMode,
        IntPtr securityAttributes,
        uint creationDisposition,
        uint flagsAndAttributes,
        IntPtr templateFile);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetFileInformationByHandle(
        SafeFileHandle handle,
        out BY_HANDLE_FILE_INFORMATION information);

    // CreateFileW without the extended-length prefix stops at MAX_PATH; inside the canonical
    // campaign the source tree is already ~140 characters deep. The caller passes a full path.
    private static string ExtendedLength(string path)
    {
        if (path.StartsWith(@"\\?\", StringComparison.Ordinal)) return path;
        if (path.StartsWith(@"\\", StringComparison.Ordinal)) return @"\\?\UNC\" + path.Substring(2);
        return @"\\?\" + path;
    }

    public static FileStream OpenSingleLinkReadNoFollow(string path)
    {
        SafeFileHandle handle = CreateFileW(
            ExtendedLength(path),
            GENERIC_READ,
            FILE_SHARE_READ,
            IntPtr.Zero,
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,
            IntPtr.Zero);
        if (handle == null || handle.IsInvalid)
        {
            int error = Marshal.GetLastWin32Error();
            if (handle != null) handle.Dispose();
            throw new Win32Exception(error, "Could not open lifecycle file custody.");
        }
        try
        {
            BY_HANDLE_FILE_INFORMATION information;
            if (!GetFileInformationByHandle(handle, out information))
                throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not inspect lifecycle file custody.");
            if ((information.FileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0 ||
                (information.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0 ||
                information.NumberOfLinks != 1)
                throw new IOException("Lifecycle custody requires a regular, single-link, non-reparse file.");
            return new FileStream(handle, FileAccess.Read, 4096, false);
        }
        catch
        {
            handle.Dispose();
            throw;
        }
    }
}
'@
}

function Get-LifecycleStreamSha256 {
  param([Parameter(Mandatory = $true)][System.IO.Stream]$Stream)

  if (-not $Stream.CanRead -or -not $Stream.CanSeek) {
    throw 'Lifecycle custody stream is not readable and seekable.'
  }
  $position = $Stream.Position
  $algorithm = [System.Security.Cryptography.SHA256]::Create()
  try {
    $Stream.Position = 0
    $hash = $algorithm.ComputeHash($Stream)
    return (($hash | ForEach-Object { $_.ToString('x2') }) -join '')
  } finally {
    $Stream.Position = $position
    $algorithm.Dispose()
  }
}

function Open-LifecycleFileCustody {
  param([Parameter(Mandatory = $true)][string]$Path)

  Initialize-LifecycleFileCustodyType
  return [CodeHangarLifecycleFileCustody]::OpenSingleLinkReadNoFollow(
    [System.IO.Path]::GetFullPath($Path)
  )
}

function Read-LifecycleLockedJson {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][ValidateRange(1, 16777216)][int]$MaximumBytes,
    [Parameter(Mandatory = $true)][string]$Label,
    [Parameter(Mandatory = $true)]
    [AllowEmptyCollection()]
    [System.Collections.Generic.List[System.IO.FileStream]]$CustodyLocks
  )

  try {
    $stream = Open-LifecycleFileCustody -Path $Path
  } catch {
    throw "$Label is not a regular single-link, non-reparse file."
  }
  $bytes = $null
  try {
    if ($stream.Length -le 0 -or $stream.Length -gt $MaximumBytes) {
      throw "$Label exceeded its bounded size."
    }
    $bytes = [byte[]]::new([int]$stream.Length)
    $offset = 0
    while ($offset -lt $bytes.Length) {
      $read = $stream.Read($bytes, $offset, $bytes.Length - $offset)
      if ($read -le 0) { throw "$Label ended before its declared length." }
      $offset += $read
    }
    $sha256 = Get-LifecycleStreamSha256 -Stream $stream
    $text = [System.Text.UTF8Encoding]::new($false, $true).GetString($bytes)
    $value = $text | ConvertFrom-Json -DateKind String -ErrorAction Stop
    $canonical = $value | ConvertTo-Json -Depth 100 -Compress
    $stream.Position = 0
    $CustodyLocks.Add($stream)
    $stream = $null
    return [pscustomobject]@{
      Value = $value
      Length = [long]$bytes.Length
      Sha256 = $sha256
      CanonicalJson = $canonical
    }
  } catch {
    if ([string]$_.Exception.Message -like "$Label *") { throw }
    throw "$Label is not bounded strict UTF-8 JSON."
  } finally {
    if ($null -ne $bytes) { [Array]::Clear($bytes, 0, $bytes.Length) }
    if ($null -ne $stream) { $stream.Dispose() }
  }
}

function Assert-Sha256Value {
  param([object]$Value, [string]$Label)
  if ([string]$Value -cnotmatch '^[0-9a-f]{64}$') {
    throw "$Label is not a lowercase SHA-256 value."
  }
}

function Get-CleanSourceState {
  $context = Get-CodeHangarGitContext -RepoRoot $repoRoot
  $commitResult = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $context.GitExecutable -Arguments @('rev-parse', 'HEAD')
  if ($commitResult.ExitCode -ne 0) { throw "Unable to read the lifecycle source commit." }
  $treeResult = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $context.GitExecutable -Arguments @('rev-parse', 'HEAD^{tree}')
  if ($treeResult.ExitCode -ne 0) { throw "Unable to read the lifecycle source tree." }
  $branchResult = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $context.GitExecutable -Arguments @('branch', '--show-current')
  if ($branchResult.ExitCode -ne 0) { throw "Unable to read the lifecycle source branch." }
  $statusResult = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $context.GitExecutable -Arguments @('status', '--porcelain=v1', '--untracked-files=all')
  if ($statusResult.ExitCode -ne 0) { throw "Unable to prove that the lifecycle source tree is clean." }
  $commit = $commitResult.Stdout
  $tree = $treeResult.Stdout
  $branch = $branchResult.Stdout
  $status = @($statusResult.Stdout -split '\r?\n' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
  if ($status.Count -ne 0) {
    throw "The official lifecycle run requires a clean source tree. Commit or remove local changes first."
  }
  $commit = ([string]$commit).Trim()
  $tree = ([string]$tree).Trim()
  if ($commit -notmatch '^[0-9a-fA-F]{40,64}$' -or $tree -notmatch '^[0-9a-fA-F]{40,64}$') {
    throw "The lifecycle source commit/tree identity is malformed."
  }
  return [pscustomobject]@{
    commit = $commit.ToLowerInvariant()
    tree = $tree.ToLowerInvariant()
    branch = ([string]$branch).Trim()
  }
}

function New-LifecycleCommands {
  return @(
    @{ id = "01-clean-install-local-$candidateTag"; action = "install"; installer = $candidateLocalName; displayName = "Code Hangar"; expectedVersion = $CandidateVersion; expectedSidecar = $false },
    @{ id = "02-uninstall-provisioning-local"; action = "uninstall"; displayName = "Code Hangar"; expectCatalogPreserved = $false },
    @{ id = "03-install-baseline-local-$baselineTag"; action = "install"; installer = $baselineLocalName; displayName = "Code Hangar"; expectedVersion = $BaselineVersion; expectedSidecar = $false },
    @{ id = "04-launch-baseline-local-$baselineTag"; action = "launch"; displayName = "Code Hangar"; expectedVersion = $BaselineVersion; expectedSidecar = $false },
    @{ id = "05-close-baseline-local-$baselineTag"; action = "close" },
    @{ id = "06-register-baseline-catalog"; action = "catalog"; mode = "register"; helper = $baselineHelperName; project = "test-project" },
    @{ id = "08-check-baseline-catalog"; action = "catalog"; mode = "check"; helper = $baselineHelperName; project = "test-project" },
    @{ id = "09-upgrade-local-$candidateTag"; action = "install"; installer = $candidateLocalName; displayName = "Code Hangar"; expectedVersion = $CandidateVersion; expectedSidecar = $false },
    @{ id = "10-check-upgraded-catalog-$candidateTag"; action = "catalog"; mode = "check"; helper = $candidateHelperName; project = "test-project" },
    @{ id = "11-install-connector-$candidateTag"; action = "install"; installer = $candidateConnectorName; displayName = "Code Hangar AI Connector"; expectedVersion = $CandidateVersion; expectedSidecar = $true },
    @{ id = "12-launch-connector-$candidateTag"; action = "launch"; displayName = "Code Hangar AI Connector"; expectedVersion = $CandidateVersion; expectedSidecar = $true },
    @{ id = "13-close-connector-$candidateTag"; action = "close" },
    @{ id = "14-check-connector-catalog"; action = "catalog"; mode = "check"; helper = $candidateHelperName; project = "test-project" },
    @{ id = "15-repair-connector-$candidateTag"; action = "install"; installer = $candidateConnectorName; displayName = "Code Hangar AI Connector"; expectedVersion = $CandidateVersion; expectedSidecar = $true },
    @{ id = "16-uninstall-local"; action = "uninstall"; displayName = "Code Hangar"; expectCatalogPreserved = $true },
    @{ id = "17-launch-connector-after-local-uninstall"; action = "launch"; displayName = "Code Hangar AI Connector"; expectedVersion = $CandidateVersion; expectedSidecar = $true },
    @{ id = "18-close-connector-after-local-uninstall"; action = "close" },
    @{ id = "19-check-connector-only-catalog"; action = "catalog"; mode = "check"; helper = $candidateHelperName; project = "test-project" },
    @{ id = "20-uninstall-connector"; action = "uninstall"; displayName = "Code Hangar AI Connector"; expectCatalogPreserved = $true },
    @{ id = "21-reinstall-local-$candidateTag"; action = "install"; installer = $candidateLocalName; displayName = "Code Hangar"; expectedVersion = $CandidateVersion; expectedSidecar = $false },
    @{ id = "22-launch-reinstalled-local"; action = "launch"; displayName = "Code Hangar"; expectedVersion = $CandidateVersion; expectedSidecar = $false },
    @{ id = "23-close-reinstalled-local"; action = "close" },
    @{ id = "24-check-reinstalled-local-catalog"; action = "catalog"; mode = "check"; helper = $candidateHelperName; project = "test-project" },
    @{ id = "25-final-uninstall-local"; action = "uninstall"; displayName = "Code Hangar"; expectCatalogPreserved = $true },
    @{ id = "26-final-inspect"; action = "inspect" }
  )
}

function Assert-LifecycleDirectoryChainNoReparse {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)][string]$Path
  )

  $rootFull = [System.IO.Path]::GetFullPath($Root).TrimEnd('\')
  $pathFull = [System.IO.Path]::GetFullPath($Path).TrimEnd('\')
  if ($pathFull -cne $rootFull -and
      -not $pathFull.StartsWith($rootFull + '\', [System.StringComparison]::OrdinalIgnoreCase)) {
    throw 'Lifecycle directory-chain validation escaped its allowed root.'
  }
  $relative = $pathFull.Substring($rootFull.Length).TrimStart('\')
  $current = $rootFull
  foreach ($component in @('') + @($relative -split '\\' | Where-Object { $_ -ne '' })) {
    if ($component -ne '') { $current = Join-Path $current $component }
    if (-not (Test-Path -LiteralPath $current)) { break }
    $item = Get-Item -LiteralPath $current -Force
    if (-not $item.PSIsContainer -or
        ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint)) {
      throw "Lifecycle directory chain contains a file or reparse point: $current"
    }
  }
}

function Resolve-EvidenceDirectory {
  param([string]$RequestedPath, [bool]$ExistingOnly)

  if ([string]::IsNullOrWhiteSpace($RequestedPath)) {
    if ($ExistingOnly) {
      throw "EvidenceDir is required with -ValidateOnly or -Resume."
    }
    $RequestedPath = Join-Path $acceptanceRoot (Get-Date -Format "yyyyMMdd-HHmmss")
  }

  $resolved = [System.IO.Path]::GetFullPath($RequestedPath)
  $allowedPrefix = $acceptanceRoot.TrimEnd("\") + "\"
  if (-not $resolved.StartsWith($allowedPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "EvidenceDir must stay under $acceptanceRoot"
  }
  Assert-LifecycleDirectoryChainNoReparse -Root $repoRoot -Path $resolved
  if ($ExistingOnly -and -not (Test-Path -LiteralPath $resolved -PathType Container)) {
    throw "Lifecycle evidence directory does not exist: $resolved"
  }
  if (-not $ExistingOnly -and (Test-Path -LiteralPath $resolved)) {
    throw "A new lifecycle run requires a new EvidenceDir; refusing to reuse stale evidence at $resolved"
  }
  return $resolved
}

function Test-SandboxSessionMissingBeyondGrace {
  param(
    [Parameter(Mandatory = $true)][datetime]$WaitStartedAt,
    [Parameter(Mandatory = $true)][datetime]$Now,
    [Parameter(Mandatory = $true)][bool]$SessionRunning,
    [ValidateRange(1, 60)][int]$StartupGraceSeconds = 15
  )

  if ($SessionRunning) { return $false }
  return ($Now - $WaitStartedAt).TotalSeconds -ge $StartupGraceSeconds
}

function Wait-ForPath {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][datetime]$Deadline,
    [Parameter(Mandatory = $true)][string]$Description
  )

  $waitStartedAt = Get-Date
  while (-not (Test-Path -LiteralPath $Path)) {
    $now = Get-Date
    if ($now -ge $Deadline) {
      throw "Timed out waiting for $Description at $Path"
    }
    $sessionRunning = $null -ne (Get-Process -Name WindowsSandboxRemoteSession -ErrorAction SilentlyContinue)
    if (Test-SandboxSessionMissingBeyondGrace -WaitStartedAt $waitStartedAt -Now $now -SessionRunning $sessionRunning) {
      throw "Windows Sandbox exited while waiting for $Description."
    }
    Start-Sleep -Milliseconds 500
  }
}

function Write-JsonFile {
  param([string]$Path, [object]$Value)
  $bytes = [System.Text.UTF8Encoding]::new($false).GetBytes(
    (($Value | ConvertTo-Json -Depth 20) + "`n")
  )
  $stream = [System.IO.FileStream]::new(
    [System.IO.Path]::GetFullPath($Path),
    [System.IO.FileMode]::CreateNew,
    [System.IO.FileAccess]::Write,
    [System.IO.FileShare]::None
  )
  try {
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Flush($true)
  } finally {
    $stream.Dispose()
    [Array]::Clear($bytes, 0, $bytes.Length)
  }
}

function Write-HostResultsCapturedAck {
  param([Parameter(Mandatory = $true)][string]$SharedDirectory)

  $path = Join-Path $SharedDirectory 'host-results-captured.flag'
  if (Test-Path -LiteralPath $path -PathType Leaf) {
    throw 'The host result-custody acknowledgement already exists; refusing a stale or guest-created acknowledgement.'
  }
  $bytes = [System.Text.Encoding]::ASCII.GetBytes('captured')
  $stream = [System.IO.FileStream]::new(
    $path,
    [System.IO.FileMode]::CreateNew,
    [System.IO.FileAccess]::Write,
    [System.IO.FileShare]::None
  )
  try {
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Flush($true)
  } finally {
    $stream.Dispose()
    [Array]::Clear($bytes, 0, $bytes.Length)
  }
}

function Get-LifecycleResult {
  param(
    [string]$ResultsDir,
    [string]$Id,
    [hashtable]$Documents
  )
  $name = "$Id.json"
  if ($null -ne $Documents) {
    if (-not $Documents.ContainsKey($name)) {
      throw "Required lifecycle result is missing: $Id"
    }
    $result = $Documents[$name].Value
  } else {
    $path = Join-Path $ResultsDir $name
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
      throw "Required lifecycle result is missing: $Id"
    }
    $result = Get-Content -LiteralPath $path -Raw | ConvertFrom-Json
  }
  if ([string]$result.id -cne $Id) {
    throw "Lifecycle result identity mismatch for $Id."
  }
  if ([string]$result.status -cne "PASS") {
    throw "Lifecycle result did not pass: $Id ($($result.error))"
  }
  return $result
}

function Get-AppByName {
  param([object]$State, [string]$DisplayName)
  $matches = @(Get-NonNullItems $State.applications | Where-Object { $_.displayName -eq $DisplayName })
  if ($matches.Count -ne 1) {
    throw "Expected exactly one installed '$DisplayName' entry, found $($matches.Count)."
  }
  return $matches[0]
}

function Assert-AppSet {
  param(
    [object]$State,
    [bool]$ExpectLocal,
    [bool]$ExpectConnector,
    [string]$ExpectedVersion
  )

  $apps = @(Get-NonNullItems $State.applications)
  $expectedCount = [int]$ExpectLocal + [int]$ExpectConnector
  if ($apps.Count -ne $expectedCount) {
    throw "Expected $expectedCount installed app(s), found $($apps.Count)."
  }

  if ($ExpectLocal) {
    $local = Get-AppByName -State $State -DisplayName "Code Hangar"
    if ([string]$local.displayVersion -cne $ExpectedVersion -or [bool]$local.sidecarExists) {
      throw "Local edition version/sidecar invariant failed."
    }
  }
  if ($ExpectConnector) {
    $connector = Get-AppByName -State $State -DisplayName "Code Hangar AI Connector"
    if ([string]$connector.displayVersion -cne $ExpectedVersion -or -not [bool]$connector.sidecarExists) {
      throw "Connector edition version/sidecar invariant failed."
    }
  }
}

function Get-CatalogSignature {
  param([object]$CatalogResult)
  $catalog = $CatalogResult.detail.catalog
  return [pscustomobject]@{
    projectId = [int64]$catalog.project.id
    projectName = [string]$catalog.project.name
    projectPath = [string]$catalog.project.path
    scanState = [string]$catalog.project.scanState
    rootPath = [string]$catalog.root.path
    contextFiles = @($catalog.contextFiles | Sort-Object)
  }
}

function Assert-CatalogIdentity {
  param([object]$Expected, [object]$Actual, [string]$Label)
  $expectedJson = $Expected | ConvertTo-Json -Depth 5 -Compress
  $actualJson = $Actual | ConvertTo-Json -Depth 5 -Compress
  if ($expectedJson -cne $actualJson) {
    throw "Catalog identity changed at $Label. Expected $expectedJson, found $actualJson"
  }
}

function Assert-ExactStringSet {
  param([string[]]$Actual, [string[]]$Expected, [string]$Label)
  $actualSorted = @($Actual | Sort-Object -Unique)
  $expectedSorted = @($Expected | Sort-Object -Unique)
  if ($Actual.Count -ne $Expected.Count -or
      ($actualSorted -join "`n") -cne ($expectedSorted -join "`n")) {
    throw "$Label differs. Expected [$($expectedSorted -join ', ')], found [$($actualSorted -join ', ')]."
  }
}

function Get-ExpectedSharedInputNames {
  $commandNames = @(New-LifecycleCommands | ForEach-Object { "commands\$($_.id).json" })
  return @(
    $baselineLocalName,
    $candidateLocalName,
    $candidateConnectorName,
    $baselineHelperName,
    $candidateHelperName,
    "sandbox-lifecycle-agent.ps1",
    "VCRUNTIME140.dll",
    "test-project\README.md",
    "test-project\AGENTS.md",
    "test-project\src\main.rs"
  ) + $commandNames
}

function Get-ExpectedLifecycleResultFileNames {
  $commands = @(New-LifecycleCommands)
  $commandResults = @($commands | ForEach-Object { "$($_.id).json" })
  $catalogReports = @(
    $commands |
      Where-Object { [string]$_.action -ceq 'catalog' } |
      ForEach-Object { "$($_.id)-catalog.json" }
  )
  return @((@('agent-ready.json', 'agent-stopped.json') + $commandResults + $catalogReports) | Sort-Object)
}

function Assert-CatalogReportBinding {
  param(
    [Parameter(Mandatory = $true)][object]$Wrapper,
    [Parameter(Mandatory = $true)][object]$ReportDocument,
    [Parameter(Mandatory = $true)][string]$CommandId
  )

  $reportName = "$CommandId-catalog.json"
  if ([string]$Wrapper.detail.report -cne $reportName -or
      [long]$Wrapper.detail.reportBytes -ne [long]$ReportDocument.Length -or
      [string]$Wrapper.detail.reportSha256 -cne [string]$ReportDocument.Sha256) {
    throw "Catalog report custody binding failed for $CommandId."
  }
  if ([string]$ReportDocument.Value.status -cne 'PASS' -or
      (($Wrapper.detail.catalog | ConvertTo-Json -Depth 100 -Compress) -cne $ReportDocument.CanonicalJson)) {
    throw "Catalog report content binding failed for $CommandId."
  }
}

function Read-And-ValidateSourceProvenance {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [AllowEmptyCollection()]
    [System.Collections.Generic.List[System.IO.FileStream]]$CustodyLocks
  )

  $ownsCustodyLocks = $null -eq $CustodyLocks
  if ($ownsCustodyLocks) {
    $CustodyLocks = [System.Collections.Generic.List[System.IO.FileStream]]::new()
  }
  try {
  $sharedDir = Join-Path $Root "shared"
  # Keep the trust anchor outside the writable folder mapped into Windows
  # Sandbox. The guest may write results under shared, but it must never be able
  # to rewrite the host's expected hashes to make changed inputs look valid.
  $provenancePath = Join-Path $Root "source-provenance.json"
  $provenanceDocument = Read-LifecycleLockedJson `
    -Path $provenancePath `
    -MaximumBytes 4194304 `
    -Label 'Lifecycle source provenance' `
    -CustodyLocks $CustodyLocks
  $provenance = $provenanceDocument.Value
  if ([int]$provenance.schemaVersion -ne 2) {
    throw "Lifecycle source provenance schema is not the v0.1.3 fail-closed schema."
  }
  if ([bool]$provenance.sourceTreeDirty) {
    throw "Lifecycle source provenance reports a dirty tree."
  }
  if ([string]$provenance.artifactHashBinding -cne 'caller-supplied') {
    throw 'Lifecycle source provenance is not bound to caller-supplied artifact hashes.'
  }
  if ([string]$provenance.baselineVersion -cne $BaselineVersion -or [string]$provenance.candidateVersion -cne $CandidateVersion) {
    throw "Lifecycle version parameters do not match the recorded source provenance."
  }
  if ([string]$provenance.gitCommit -cnotmatch '^[0-9a-f]{40,64}$' -or [string]$provenance.gitTree -cnotmatch '^[0-9a-f]{40,64}$') {
    throw "Lifecycle source provenance has a malformed Git commit/tree identity."
  }

  foreach ($property in @(
    "baselineLocalSha256",
    "candidateLocalSha256",
    "candidateConnectorSha256",
    "baselineCatalogHelperSha256",
    "candidateCatalogHelperSha256"
  )) {
    if (-not ($provenance.PSObject.Properties.Name -contains $property)) {
      throw "Lifecycle source provenance is missing $property."
    }
    Assert-Sha256Value -Value $provenance.$property -Label $property
  }

  $inputs = @(Get-NonNullItems $provenance.sharedInputs)
  $expectedNames = @(Get-ExpectedSharedInputNames)
  Assert-ExactStringSet -Actual @($inputs | ForEach-Object { [string]$_.path }) -Expected $expectedNames -Label "Lifecycle shared-input inventory"
  foreach ($input in $inputs) {
    $relative = [string]$input.path
    Assert-Sha256Value -Value $input.sha256 -Label "Shared input $relative"
    $fullPath = [System.IO.Path]::GetFullPath((Join-Path $sharedDir $relative))
    $sharedPrefix = $sharedDir.TrimEnd("\") + "\"
    if (-not $fullPath.StartsWith($sharedPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
      throw "Shared input path escapes lifecycle evidence: $relative"
    }
    try {
      $inputLock = Open-LifecycleFileCustody -Path $fullPath
    } catch {
      throw "Lifecycle shared input is not a regular single-link, non-reparse file: $relative"
    }
    $CustodyLocks.Add($inputLock)
    if ((Get-LifecycleStreamSha256 -Stream $inputLock) -cne [string]$input.sha256) {
      throw "Lifecycle shared input hash changed: $relative"
    }
  }

  $inputHashByPath = @{}
  foreach ($input in $inputs) { $inputHashByPath[[string]$input.path] = [string]$input.sha256 }
  $directBindings = @(
    [pscustomobject]@{ path = $baselineLocalName; sha256 = [string]$provenance.baselineLocalSha256 },
    [pscustomobject]@{ path = $candidateLocalName; sha256 = [string]$provenance.candidateLocalSha256 },
    [pscustomobject]@{ path = $candidateConnectorName; sha256 = [string]$provenance.candidateConnectorSha256 },
    [pscustomobject]@{ path = $baselineHelperName; sha256 = [string]$provenance.baselineCatalogHelperSha256 },
    [pscustomobject]@{ path = $candidateHelperName; sha256 = [string]$provenance.candidateCatalogHelperSha256 }
  )
  foreach ($binding in $directBindings) {
    if ([string]$inputHashByPath[$binding.path] -cne [string]$binding.sha256) {
      throw "Lifecycle direct hash binding disagrees with shared input $($binding.path)."
    }
  }

  $actualCommandEntries = @(Get-ChildItem -LiteralPath (Join-Path $sharedDir "commands") -Force)
  if (@($actualCommandEntries | Where-Object {
        $_.PSIsContainer -or ($_.Attributes -band [System.IO.FileAttributes]::ReparsePoint)
      }).Count -ne 0) {
    throw 'Lifecycle command inventory contains a directory or reparse entry.'
  }
  $actualCommandNames = @($actualCommandEntries | ForEach-Object { $_.Name })
  $expectedCommandNames = @(New-LifecycleCommands | ForEach-Object { "$($_.id).json" })
  Assert-ExactStringSet -Actual $actualCommandNames -Expected $expectedCommandNames -Label "Lifecycle command inventory"
  return $provenance
  } finally {
    if ($ownsCustodyLocks) {
      foreach ($custodyLock in $CustodyLocks) { $custodyLock.Dispose() }
      $CustodyLocks.Clear()
    }
  }
}

function New-LifecycleManifest {
  param(
    [string]$Root,
    [switch]$ValidateExisting
  )

  $custodyLocks = [System.Collections.Generic.List[System.IO.FileStream]]::new()
  try {
  $sharedDir = Join-Path $Root "shared"
  $resultsDir = Join-Path $sharedDir "results"
  $manifestPath = Join-Path $Root 'lifecycle-manifest.json'
  $existingManifest = $null
  if ($ValidateExisting) {
    if (-not (Test-Path -LiteralPath $manifestPath -PathType Leaf)) {
      throw 'The canonical lifecycle manifest is missing.'
    }
    $existingManifestDocument = Read-LifecycleLockedJson `
      -Path $manifestPath `
      -MaximumBytes 16777216 `
      -Label 'Canonical lifecycle manifest' `
      -CustodyLocks $custodyLocks
    $existingManifest = $existingManifestDocument.Value
    if ([int]$existingManifest.schemaVersion -ne 3) {
      throw 'The canonical lifecycle manifest predates the result-custody schema.'
    }
  } elseif (Test-Path -LiteralPath $manifestPath) {
    throw 'Refusing to replace an existing canonical lifecycle manifest.'
  }
  $checks = [System.Collections.Generic.List[object]]::new()
  $resultSummaries = [System.Collections.Generic.List[object]]::new()
  $resultFileEvidence = [System.Collections.Generic.List[object]]::new()
  $failure = $null
  $provenance = $null

  try {
    $provenance = Read-And-ValidateSourceProvenance -Root $Root -CustodyLocks $custodyLocks
    $checks.Add([pscustomobject]@{
      name = "source-provenance"
      status = "PASS"
      gitCommit = [string]$provenance.gitCommit
      candidateVersion = [string]$provenance.candidateVersion
    })

    $resultEntries = @(Get-ChildItem -LiteralPath $resultsDir -Force | Sort-Object Name)
    if (@($resultEntries | Where-Object {
          $_.PSIsContainer -or ($_.Attributes -band [System.IO.FileAttributes]::ReparsePoint)
        }).Count -ne 0) {
      throw 'Lifecycle result inventory contains a directory or reparse entry.'
    }
    $expectedResultFileNames = @(Get-ExpectedLifecycleResultFileNames)
    Assert-ExactStringSet `
      -Actual @($resultEntries | ForEach-Object { $_.Name }) `
      -Expected $expectedResultFileNames `
      -Label 'Lifecycle result-file inventory'

    $resultDocuments = @{}
    foreach ($name in $expectedResultFileNames) {
      $maximumBytes = if ($name.EndsWith('-catalog.json', [System.StringComparison]::Ordinal)) {
        1048576
      } else {
        4194304
      }
      $document = Read-LifecycleLockedJson `
        -Path (Join-Path $resultsDir $name) `
        -MaximumBytes $maximumBytes `
        -Label "Lifecycle result $name" `
        -CustodyLocks $custodyLocks
      $resultDocuments[$name] = $document
      $resultFileEvidence.Add([pscustomobject]@{
        name = $name
        bytes = [long]$document.Length
        sha256 = [string]$document.Sha256
      })
    }

    $agentReady = $resultDocuments['agent-ready.json'].Value
    $agentStopped = $resultDocuments['agent-stopped.json'].Value
    if ([string]$agentReady.status -cne "PASS" -or [string]$agentStopped.status -cne "PASS") {
      throw "The guest lifecycle agent did not start and stop cleanly."
    }
    $checks.Add([pscustomobject]@{ name = "guest-agent-lifecycle"; status = "PASS" })

    $observedResultIds = [System.Collections.Generic.List[string]]::new()
    foreach ($command in @(New-LifecycleCommands)) {
      $name = "$($command.id).json"
      $value = $resultDocuments[$name].Value
      if ([string]$value.id -cne [string]$command.id) {
        throw "Lifecycle result filename/identity mismatch: $name contains $($value.id)."
      }
      $observedResultIds.Add([string]$value.id)
      $resultSummaries.Add([pscustomobject]@{
        id = [string]$value.id
        status = [string]$value.status
        startedAt = [string]$value.startedAt
        completedAt = [string]$value.completedAt
      })
      if ([string]$value.status -cne "PASS") {
        throw "A non-passing lifecycle result is never publication evidence: $($value.id)"
      }
    }
    $expectedResultIds = @(New-LifecycleCommands | ForEach-Object { [string]$_.id })
    Assert-ExactStringSet -Actual @($observedResultIds) -Expected $expectedResultIds -Label "Lifecycle result inventory"

    foreach ($command in @(New-LifecycleCommands | Where-Object { [string]$_.action -ceq 'catalog' })) {
      $resultName = "$($command.id).json"
      $reportName = "$($command.id)-catalog.json"
      $wrapper = $resultDocuments[$resultName].Value
      $reportDocument = $resultDocuments[$reportName]
      Assert-CatalogReportBinding `
        -Wrapper $wrapper `
        -ReportDocument $reportDocument `
        -CommandId ([string]$command.id)
    }
    foreach ($closeId in @(
        "05-close-baseline-local-$baselineTag",
        "13-close-connector-$candidateTag",
        '18-close-connector-after-local-uninstall',
        '23-close-reinstalled-local'
      )) {
      $closeResult = Get-LifecycleResult $resultsDir $closeId $resultDocuments
      if ([int]$closeResult.detail.candidateJobActiveProcesses -ne 0) {
        throw "The candidate process Job was not empty at $closeId."
      }
    }

    $cleanInstall = Get-LifecycleResult $resultsDir "01-clean-install-local-$candidateTag" $resultDocuments
    $cleanBeforeApps = @(Get-NonNullItems $cleanInstall.detail.before.applications)
    if ($cleanBeforeApps.Count -ne 0 -or [bool]$cleanInstall.detail.before.catalog.keyExists) {
      throw "The clean-install proof did not start from an empty app/catalog-key state."
    }
    Assert-AppSet $cleanInstall.detail.after $true $false $CandidateVersion
    if ([string]$cleanInstall.detail.installerSha256 -cne [string]$provenance.candidateLocalSha256) {
      throw "The clean-install Local artifact hash does not match source provenance."
    }
    $checks.Add([pscustomobject]@{ name = "clean-offline-local-install"; status = "PASS"; installerSha256 = [string]$cleanInstall.detail.installerSha256 })

    $provisioningUninstall = Get-LifecycleResult $resultsDir "02-uninstall-provisioning-local" $resultDocuments
    Assert-AppSet $provisioningUninstall.detail.after $false $false $CandidateVersion

    $baselineInstall = Get-LifecycleResult $resultsDir "03-install-baseline-local-$baselineTag" $resultDocuments
    Assert-AppSet $baselineInstall.detail.after $true $false $BaselineVersion
    if ([string]$baselineInstall.detail.installerSha256 -cne [string]$provenance.baselineLocalSha256) {
      throw "The baseline Local artifact hash does not match source provenance."
    }
    Get-LifecycleResult $resultsDir "04-launch-baseline-local-$baselineTag" $resultDocuments | Out-Null
    Get-LifecycleResult $resultsDir "05-close-baseline-local-$baselineTag" $resultDocuments | Out-Null

    $baselineRegister = Get-LifecycleResult $resultsDir "06-register-baseline-catalog" $resultDocuments
    if ([string]$baselineRegister.detail.helperSha256 -cne [string]$provenance.baselineCatalogHelperSha256) {
      throw "The baseline registration helper hash does not match source provenance."
    }
    $baselineCatalog = Get-LifecycleResult $resultsDir "08-check-baseline-catalog" $resultDocuments
    if ([string]$baselineCatalog.detail.helperSha256 -cne [string]$provenance.baselineCatalogHelperSha256) {
      throw "The baseline catalog helper hash does not match source provenance."
    }
    $catalogKey = [string]$baselineCatalog.detail.state.catalog.keySha256
    if ([string]::IsNullOrWhiteSpace($catalogKey)) {
      throw "The baseline catalog has no DPAPI key hash."
    }
    $catalogSignature = Get-CatalogSignature $baselineCatalog
    if ($catalogSignature.projectName -ne "test-project" -or $catalogSignature.scanState -ne "scanned") {
      throw "The baseline project was not registered and scanned."
    }
    if (($catalogSignature.contextFiles -join "|") -ne "AGENTS.md|README.md") {
      throw "The baseline catalog does not contain the expected context files."
    }
    $checks.Add([pscustomobject]@{ name = "baseline-catalog"; status = "PASS"; keySha256 = $catalogKey; signature = $catalogSignature })

    $upgrade = Get-LifecycleResult $resultsDir "09-upgrade-local-$candidateTag" $resultDocuments
    Assert-AppSet $upgrade.detail.after $true $false $CandidateVersion
    if ($upgrade.detail.before.catalog.keySha256 -ne $catalogKey -or $upgrade.detail.after.catalog.keySha256 -ne $catalogKey) {
      throw "The encrypted catalog key changed during upgrade."
    }
    $upgradedCatalog = Get-LifecycleResult $resultsDir "10-check-upgraded-catalog-$candidateTag" $resultDocuments
    if ([string]$upgradedCatalog.detail.helperSha256 -cne [string]$provenance.candidateCatalogHelperSha256) {
      throw "The upgraded-catalog helper hash does not match source provenance."
    }
    Assert-CatalogIdentity $catalogSignature (Get-CatalogSignature $upgradedCatalog) "upgrade"
    if ($upgradedCatalog.detail.state.catalog.keySha256 -ne $catalogKey) {
      throw "The upgraded catalog key hash changed."
    }
    $checks.Add([pscustomobject]@{ name = "upgrade-$BaselineVersion-to-$CandidateVersion"; status = "PASS" })

    $connectorInstall = Get-LifecycleResult $resultsDir "11-install-connector-$candidateTag" $resultDocuments
    Assert-AppSet $connectorInstall.detail.after $true $true $CandidateVersion
    if ([string]$connectorInstall.detail.installerSha256 -cne [string]$provenance.candidateConnectorSha256) {
      throw "The Connector artifact hash does not match source provenance."
    }
    if ($connectorInstall.detail.after.catalog.keySha256 -ne $catalogKey) {
      throw "The catalog key changed when Connector was installed."
    }
    Get-LifecycleResult $resultsDir "12-launch-connector-$candidateTag" $resultDocuments | Out-Null
    Get-LifecycleResult $resultsDir "13-close-connector-$candidateTag" $resultDocuments | Out-Null
    $connectorCatalog = Get-LifecycleResult $resultsDir "14-check-connector-catalog" $resultDocuments
    if ([string]$connectorCatalog.detail.helperSha256 -cne [string]$provenance.candidateCatalogHelperSha256) {
      throw "The Connector catalog helper hash does not match source provenance."
    }
    Assert-CatalogIdentity $catalogSignature (Get-CatalogSignature $connectorCatalog) "Connector coexistence"

    $repair = Get-LifecycleResult $resultsDir "15-repair-connector-$candidateTag" $resultDocuments
    Assert-AppSet $repair.detail.before $true $true $CandidateVersion
    Assert-AppSet $repair.detail.after $true $true $CandidateVersion
    if ($repair.detail.before.catalog.keySha256 -ne $catalogKey -or $repair.detail.after.catalog.keySha256 -ne $catalogKey) {
      throw "Connector repair changed the catalog key."
    }
    $checks.Add([pscustomobject]@{ name = "edition-coexistence-and-repair"; status = "PASS" })

    $removeLocal = Get-LifecycleResult $resultsDir "16-uninstall-local" $resultDocuments
    Assert-AppSet $removeLocal.detail.after $false $true $CandidateVersion
    if ($removeLocal.detail.after.catalog.keySha256 -ne $catalogKey) {
      throw "Uninstalling Local changed the shared catalog key."
    }
    Get-LifecycleResult $resultsDir "17-launch-connector-after-local-uninstall" $resultDocuments | Out-Null
    Get-LifecycleResult $resultsDir "18-close-connector-after-local-uninstall" $resultDocuments | Out-Null
    $connectorOnlyCatalog = Get-LifecycleResult $resultsDir "19-check-connector-only-catalog" $resultDocuments
    if ([string]$connectorOnlyCatalog.detail.helperSha256 -cne [string]$provenance.candidateCatalogHelperSha256) {
      throw "The Connector-only catalog helper hash does not match source provenance."
    }
    Assert-CatalogIdentity $catalogSignature (Get-CatalogSignature $connectorOnlyCatalog) "Connector-only state"

    $removeConnector = Get-LifecycleResult $resultsDir "20-uninstall-connector" $resultDocuments
    Assert-AppSet $removeConnector.detail.after $false $false $CandidateVersion
    if ($removeConnector.detail.after.catalog.keySha256 -ne $catalogKey) {
      throw "Uninstalling Connector changed the shared catalog key."
    }

    $reinstallLocal = Get-LifecycleResult $resultsDir "21-reinstall-local-$candidateTag" $resultDocuments
    Assert-AppSet $reinstallLocal.detail.after $true $false $CandidateVersion
    if ($reinstallLocal.detail.after.catalog.keySha256 -ne $catalogKey) {
      throw "Reinstalling Local changed the shared catalog key."
    }
    Get-LifecycleResult $resultsDir "22-launch-reinstalled-local" $resultDocuments | Out-Null
    Get-LifecycleResult $resultsDir "23-close-reinstalled-local" $resultDocuments | Out-Null
    $reinstalledCatalog = Get-LifecycleResult $resultsDir "24-check-reinstalled-local-catalog" $resultDocuments
    if ([string]$reinstalledCatalog.detail.helperSha256 -cne [string]$provenance.candidateCatalogHelperSha256) {
      throw "The reinstalled-Local catalog helper hash does not match source provenance."
    }
    Assert-CatalogIdentity $catalogSignature (Get-CatalogSignature $reinstalledCatalog) "Local reinstall"

    $finalUninstall = Get-LifecycleResult $resultsDir "25-final-uninstall-local" $resultDocuments
    Assert-AppSet $finalUninstall.detail.after $false $false $CandidateVersion
    $finalInspect = Get-LifecycleResult $resultsDir "26-final-inspect" $resultDocuments
    Assert-AppSet $finalInspect.detail.state $false $false $CandidateVersion
    if ($finalInspect.detail.state.catalog.keySha256 -ne $catalogKey) {
      throw "The final empty-install state did not preserve the shared catalog key."
    }
    Assert-AppSet $agentStopped.state $false $false $CandidateVersion
    if ($agentStopped.state.catalog.keySha256 -ne $catalogKey) {
      throw "The stopped guest agent observed a different final catalog key."
    }
    $checks.Add([pscustomobject]@{ name = "uninstall-switching-and-final-state"; status = "PASS" })
  } catch {
    $failure = $_
    $checks.Add([pscustomobject]@{ name = "validation"; status = "FAIL"; error = $_.Exception.Message })
  }

  $manifestCommit = if ($null -eq $provenance) { $null } else { [string]$provenance.gitCommit }
  $manifestBranch = if ($null -eq $provenance) { $null } else { [string]$provenance.gitBranch }
  $manifest = [pscustomobject]@{
    schemaVersion = 3
    generatedAt = if ($null -ne $existingManifest) { [string]$existingManifest.generatedAt } else { (Get-Date).ToString("o") }
    evidenceId = Split-Path -Leaf ([System.IO.Path]::GetFullPath($Root))
    gitCommit = $manifestCommit
    gitBranch = $manifestBranch
    baselineVersion = $BaselineVersion
    candidateVersion = $CandidateVersion
    status = if ($null -eq $failure) { "PASS" } else { "FAIL" }
    checks = @($checks)
    results = @($resultSummaries)
    resultFiles = @($resultFileEvidence)
    historicalFailuresAccepted = $false
    sourceProvenance = $provenance
  }
  if ($ValidateExisting) {
    $expectedJson = $existingManifest | ConvertTo-Json -Depth 20 -Compress
    $actualJson = $manifest | ConvertTo-Json -Depth 20 -Compress
    if ($actualJson -cne $expectedJson) {
      throw 'The persisted lifecycle result set no longer matches its canonical host manifest.'
    }
  } else {
    Write-JsonFile -Path $manifestPath -Value $manifest
  }
  if ($null -ne $failure) { throw $failure }
  return $manifest
  } finally {
    foreach ($custodyLock in $custodyLocks) { $custodyLock.Dispose() }
    $custodyLocks.Clear()
  }
}

function Assert-InputFile {
  param([string]$Path, [string]$Label)
  if ([string]::IsNullOrWhiteSpace($Path)) { throw "$Label is required." }
  $fullPath = [System.IO.Path]::GetFullPath($Path)
  $pathRoot = [System.IO.Path]::GetPathRoot($fullPath)
  if ($fullPath.StartsWith('\\', [System.StringComparison]::Ordinal) -or
      [System.IO.DriveInfo]::new($pathRoot).DriveType -eq [System.IO.DriveType]::Network) {
    throw "$Label must be a local file; lifecycle staging never reads a network path."
  }
  if (-not (Test-Path -LiteralPath $fullPath -PathType Leaf)) {
    throw "$Label is required and must be an existing file."
  }
}

function Copy-Artifact {
  param(
    [Parameter(Mandatory = $true)][string]$Source,
    [Parameter(Mandatory = $true)][string]$Destination,
    [AllowEmptyString()][string]$ExpectedSha256 = '',
    [Parameter(Mandatory = $true)]
    [AllowEmptyCollection()]
    [System.Collections.Generic.List[System.IO.FileStream]]$CustodyLocks
  )

  $sourceLock = $null
  $destinationLock = $null
  $output = $null
  $destinationFull = [System.IO.Path]::GetFullPath($Destination)
  $temporary = Join-Path ([System.IO.Path]::GetDirectoryName($destinationFull)) `
    ('.codehangar-stage-{0}.tmp' -f [guid]::NewGuid().ToString('N'))
  try {
    try {
      $sourceLock = Open-LifecycleFileCustody -Path $Source
    } catch {
      throw 'A lifecycle source artifact is not a regular single-link, non-reparse file.'
    }
    $sourceSha256 = Get-LifecycleStreamSha256 -Stream $sourceLock
    if (-not [string]::IsNullOrEmpty($ExpectedSha256) -and
        $sourceSha256 -cne $ExpectedSha256.ToLowerInvariant()) {
      throw 'A lifecycle source artifact does not match its externally supplied SHA-256 pin.'
    }
    $output = [System.IO.FileStream]::new(
      $temporary,
      [System.IO.FileMode]::CreateNew,
      [System.IO.FileAccess]::Write,
      [System.IO.FileShare]::None
    )
    $sourceLock.Position = 0
    $sourceLock.CopyTo($output, 1048576)
    $output.Flush($true)
    $output.Dispose()
    $output = $null
    [System.IO.File]::Move($temporary, $destinationFull)
    $destinationLock = Open-LifecycleFileCustody -Path $destinationFull
    if ((Get-LifecycleStreamSha256 -Stream $destinationLock) -cne $sourceSha256) {
      throw 'A staged lifecycle artifact changed while it was copied.'
    }
    $CustodyLocks.Add($sourceLock)
    $sourceLock = $null
    $CustodyLocks.Add($destinationLock)
    $destinationLock = $null
    return $sourceSha256
  } finally {
    if ($null -ne $output) { $output.Dispose() }
    if ($null -ne $sourceLock) { $sourceLock.Dispose() }
    if ($null -ne $destinationLock) { $destinationLock.Dispose() }
    if (Test-Path -LiteralPath $temporary -PathType Leaf) {
      Remove-Item -LiteralPath $temporary -Force -ErrorAction SilentlyContinue
    }
  }
}

$exclusiveModes = @($ValidateOnly, $Resume, $SelfTest) | Where-Object { [bool]$_ }
if (@($exclusiveModes).Count -gt 1) {
  throw "Use only one of -ValidateOnly, -Resume or -SelfTest."
}
$runCustodyLocks = [System.Collections.Generic.List[System.IO.FileStream]]::new()

if ($SelfTest) {
  $commandIds = @(New-LifecycleCommands | ForEach-Object { [string]$_.id })
  if ($commandIds -contains "07-register-baseline-catalog" -or $commandIds.Count -ne 25) {
    throw "The authoritative lifecycle command inventory changed unexpectedly."
  }
  if ($baselineLocalName -ne "Code Hangar_${BaselineVersion}_x64-setup.exe" -or
      $candidateConnectorName -ne "Code Hangar AI Connector_${CandidateVersion}_x64-setup.exe") {
    throw "Lifecycle version interpolation changed unexpectedly."
  }
  $setMismatchRejected = $false
  try {
    Assert-ExactStringSet -Actual @("one") -Expected @("one", "two") -Label "self-test"
  } catch {
    $setMismatchRejected = $true
  }
  if (-not $setMismatchRejected) { throw "Exact inventory validation accepted a missing item." }
  $badHashRejected = $false
  try {
    Assert-Sha256Value -Value ("A" * 64) -Label "self-test"
  } catch {
    $badHashRejected = $true
  }
  if (-not $badHashRejected) { throw "SHA-256 validation accepted a non-canonical value." }

  $expectedResultFiles = @(Get-ExpectedLifecycleResultFileNames)
  if ($expectedResultFiles.Count -ne 33) {
    throw 'The lifecycle result-file inventory changed unexpectedly.'
  }
  $extraResultRejected = $false
  try {
    Assert-ExactStringSet `
      -Actual @($expectedResultFiles + 'unbound-no-id.json') `
      -Expected $expectedResultFiles `
      -Label 'result-file self-test'
  } catch {
    $extraResultRejected = $true
  }
  if (-not $extraResultRejected) {
    throw 'Exact result-file inventory accepted an unbound extra JSON file.'
  }

  $catalogReportValue = [pscustomobject]@{ status = 'PASS'; value = 1 }
  $catalogReportCanonical = $catalogReportValue | ConvertTo-Json -Depth 100 -Compress
  $catalogReportDocument = [pscustomobject]@{
    Value = $catalogReportValue
    Length = 17L
    Sha256 = '1' * 64
    CanonicalJson = $catalogReportCanonical
  }
  $catalogWrapper = [pscustomobject]@{ detail = [pscustomobject]@{
      report = '06-register-baseline-catalog-catalog.json'
      reportBytes = 17L
      reportSha256 = '2' * 64
      catalog = $catalogReportValue
    } }
  $catalogMismatchRejected = $false
  try {
    Assert-CatalogReportBinding `
      -Wrapper $catalogWrapper `
      -ReportDocument $catalogReportDocument `
      -CommandId '06-register-baseline-catalog'
  } catch {
    $catalogMismatchRejected = $true
  }
  if (-not $catalogMismatchRejected) {
    throw 'Catalog report binding accepted a wrapper/report hash mismatch.'
  }

  # Short id: inside the canonical campaign the source tree is ~140 characters deep and this
  # self-test creates a hard link to a 44-character installer name below this root.
  $selfTestRoot = [System.IO.Path]::GetFullPath((Join-Path $acceptanceRoot ("selftest-" + [guid]::NewGuid().ToString("N").Substring(0, 8))))
  try {
    $shared = Join-Path $selfTestRoot "shared"
    New-Item -ItemType Directory -Path (Join-Path $shared "commands"), (Join-Path $shared "test-project\src") -Force | Out-Null
    foreach ($command in @(New-LifecycleCommands)) {
      Write-JsonFile -Path (Join-Path $shared "commands\$($command.id).json") -Value $command
    }
    foreach ($relative in @(Get-ExpectedSharedInputNames | Where-Object { -not $_.StartsWith("commands\") })) {
      $path = Join-Path $shared $relative
      New-Item -ItemType Directory -Path (Split-Path -Parent $path) -Force | Out-Null
      "self-test:$relative" | Set-Content -LiteralPath $path -Encoding utf8
    }
    $sharedInputs = @(Get-ExpectedSharedInputNames | ForEach-Object {
      [pscustomobject]@{ path = $_; sha256 = Get-Sha256 -Path (Join-Path $shared $_) }
    })
    $hashByPath = @{}
    foreach ($input in $sharedInputs) { $hashByPath[$input.path] = $input.sha256 }
    $provenance = [pscustomobject]@{
      schemaVersion = 2
      recordedAt = "2026-01-01T00:00:00Z"
      gitCommit = "a" * 40
      gitTree = "b" * 40
      gitBranch = "codex/self-test"
      sourceTreeDirty = $false
      artifactHashBinding = 'caller-supplied'
      baselineVersion = $BaselineVersion
      candidateVersion = $CandidateVersion
      baselineLocalSha256 = $hashByPath[$baselineLocalName]
      candidateLocalSha256 = $hashByPath[$candidateLocalName]
      candidateConnectorSha256 = $hashByPath[$candidateConnectorName]
      baselineCatalogHelperSha256 = $hashByPath[$baselineHelperName]
      candidateCatalogHelperSha256 = $hashByPath[$candidateHelperName]
      sharedInputs = $sharedInputs
    }
    Write-JsonFile -Path (Join-Path $selfTestRoot "source-provenance.json") -Value $provenance
    if (Test-Path -LiteralPath (Join-Path $shared "source-provenance.json")) {
      throw "The source-provenance trust anchor must not be exposed in the writable Sandbox share."
    }
    Read-And-ValidateSourceProvenance -Root $selfTestRoot | Out-Null

    $extraCommandPath = Join-Path $shared 'commands\unbound-extra.json'
    '{}' | Set-Content -LiteralPath $extraCommandPath -Encoding utf8
    $extraCommandRejected = $false
    try {
      Read-And-ValidateSourceProvenance -Root $selfTestRoot | Out-Null
    } catch {
      $extraCommandRejected = $true
    } finally {
      Remove-Item -LiteralPath $extraCommandPath -Force -ErrorAction SilentlyContinue
    }
    if (-not $extraCommandRejected) {
      throw 'Source provenance accepted an unbound extra command file.'
    }

    $hardlinkAlias = Join-Path $shared 'candidate-installer-hardlink.exe'
    New-Item `
      -ItemType HardLink `
      -Path $hardlinkAlias `
      -Target (Join-Path $shared $candidateLocalName) `
      -ErrorAction Stop | Out-Null
    $hardlinkRejected = $false
    try {
      Read-And-ValidateSourceProvenance -Root $selfTestRoot | Out-Null
    } catch {
      $hardlinkRejected = $true
    } finally {
      Remove-Item -LiteralPath $hardlinkAlias -Force -ErrorAction SilentlyContinue
    }
    if (-not $hardlinkRejected) {
      throw 'Source provenance accepted a multiply linked staged artifact.'
    }

    Add-Content -LiteralPath (Join-Path $shared $candidateLocalName) -Value "tampered"
    $tamperRejected = $false
    try {
      Read-And-ValidateSourceProvenance -Root $selfTestRoot | Out-Null
    } catch {
      $tamperRejected = $true
    }
    if (-not $tamperRejected) { throw "Source provenance accepted a changed shared artifact." }
  } finally {
    $allowedSelfTestPrefix = $acceptanceRoot.TrimEnd("\") + "\selftest-"
    if (-not $selfTestRoot.StartsWith($allowedSelfTestPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
      throw "Refusing to clean an unexpected self-test path: $selfTestRoot"
    }
    if (Test-Path -LiteralPath $selfTestRoot) {
      Remove-Item -LiteralPath $selfTestRoot -Recurse -Force
    }
  }

  $waitStartedAt = [datetime]"2026-01-01T00:00:00Z"
  if (Test-SandboxSessionMissingBeyondGrace -WaitStartedAt $waitStartedAt -Now $waitStartedAt.AddSeconds(5) -SessionRunning $false) {
    throw "The Sandbox launcher handoff grace must tolerate a delayed RemoteSession process."
  }
  if (-not (Test-SandboxSessionMissingBeyondGrace -WaitStartedAt $waitStartedAt -Now $waitStartedAt.AddSeconds(15) -SessionRunning $false)) {
    throw "A missing Sandbox session must become fatal after the launcher handoff grace."
  }
  if (Test-SandboxSessionMissingBeyondGrace -WaitStartedAt $waitStartedAt -Now $waitStartedAt.AddSeconds(60) -SessionRunning $true) {
    throw "A running Sandbox session must remain valid after the launcher process exits."
  }

  Write-Host "Sandbox lifecycle validator self-test passed." -ForegroundColor Green
  exit 0
}

$EvidenceDir = Resolve-EvidenceDirectory -RequestedPath $EvidenceDir -ExistingOnly ([bool]($ValidateOnly -or $Resume))

if ($ValidateOnly) {
  $manifest = New-LifecycleManifest -Root $EvidenceDir -ValidateExisting
  Write-Host "Sandbox lifecycle evidence passed: $EvidenceDir" -ForegroundColor Green
  $manifest | ConvertTo-Json -Depth 4
  exit 0
}

if ($Resume) {
  # Authenticate the evidence/version/artifact set before waiting on it or writing
  # stop.flag. A stale or mismatched directory must remain completely untouched.
  Read-And-ValidateSourceProvenance -Root $EvidenceDir -CustodyLocks $runCustodyLocks | Out-Null
  $sharedDir = Join-Path $EvidenceDir "shared"
  $resultsDir = Join-Path $sharedDir "results"
  if (-not (Test-Path -LiteralPath $resultsDir -PathType Container)) {
    throw "Lifecycle results directory does not exist: $resultsDir"
  }
  $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
  Wait-ForPath -Path (Join-Path $resultsDir "agent-ready.json") -Deadline $deadline -Description "guest agent readiness"
  Wait-ForPath -Path (Join-Path $resultsDir "26-final-inspect.json") -Deadline $deadline -Description "final lifecycle result"
  "stop" | Set-Content -LiteralPath (Join-Path $sharedDir "stop.flag") -Encoding ascii
  Wait-ForPath -Path (Join-Path $resultsDir "agent-stopped.json") -Deadline $deadline -Description "guest agent shutdown"

  $manifest = New-LifecycleManifest -Root $EvidenceDir
  Write-HostResultsCapturedAck -SharedDirectory $sharedDir
  Write-Host "Sandbox lifecycle resumed and passed: $EvidenceDir" -ForegroundColor Green
  Write-Host "The stopped Sandbox window remains open for inspection; closing it discards guest state."
  $manifest | ConvertTo-Json -Depth 4
  exit 0
}

Assert-InputFile $BaselineLocalInstaller "BaselineLocalInstaller"
Assert-InputFile $CandidateLocalInstaller "CandidateLocalInstaller"
Assert-InputFile $CandidateConnectorInstaller "CandidateConnectorInstaller"
Assert-InputFile $BaselineCatalogHelper "BaselineCatalogHelper"
Assert-InputFile $CandidateCatalogHelper "CandidateCatalogHelper"
$ExpectedBaselineLocalSha256 = ([string]$ExpectedBaselineLocalSha256).ToLowerInvariant()
$ExpectedCandidateLocalSha256 = ([string]$ExpectedCandidateLocalSha256).ToLowerInvariant()
$ExpectedCandidateConnectorSha256 = ([string]$ExpectedCandidateConnectorSha256).ToLowerInvariant()
$ExpectedBaselineCatalogHelperSha256 = ([string]$ExpectedBaselineCatalogHelperSha256).ToLowerInvariant()
$ExpectedCandidateCatalogHelperSha256 = ([string]$ExpectedCandidateCatalogHelperSha256).ToLowerInvariant()
foreach ($pin in @(
    [pscustomobject]@{ value = $ExpectedBaselineLocalSha256; label = 'ExpectedBaselineLocalSha256' },
    [pscustomobject]@{ value = $ExpectedCandidateLocalSha256; label = 'ExpectedCandidateLocalSha256' },
    [pscustomobject]@{ value = $ExpectedCandidateConnectorSha256; label = 'ExpectedCandidateConnectorSha256' },
    [pscustomobject]@{ value = $ExpectedBaselineCatalogHelperSha256; label = 'ExpectedBaselineCatalogHelperSha256' },
    [pscustomobject]@{ value = $ExpectedCandidateCatalogHelperSha256; label = 'ExpectedCandidateCatalogHelperSha256' }
  )) {
  Assert-Sha256Value -Value $pin.value -Label $pin.label
}

$sourceStateBefore = Get-CleanSourceState

if (Get-Process -Name WindowsSandboxRemoteSession -ErrorAction SilentlyContinue) {
  throw "Close the existing Windows Sandbox before starting a new lifecycle run."
}

$windowsSandbox = Join-Path $env:windir "System32\WindowsSandbox.exe"
if (-not (Test-Path -LiteralPath $windowsSandbox -PathType Leaf)) {
  throw "Windows Sandbox is not installed at $windowsSandbox"
}

$sharedDir = Join-Path $EvidenceDir "shared"
$commandsDir = Join-Path $sharedDir "commands"
$resultsDir = Join-Path $sharedDir "results"
New-Item -ItemType Directory -Path $commandsDir, $resultsDir, (Join-Path $sharedDir "test-project\src") -Force | Out-Null

$baselineLocalInputHash = Copy-Artifact `
  -Source $BaselineLocalInstaller `
  -Destination (Join-Path $sharedDir $baselineLocalName) `
  -ExpectedSha256 $ExpectedBaselineLocalSha256 `
  -CustodyLocks $runCustodyLocks
$candidateLocalInputHash = Copy-Artifact `
  -Source $CandidateLocalInstaller `
  -Destination (Join-Path $sharedDir $candidateLocalName) `
  -ExpectedSha256 $ExpectedCandidateLocalSha256 `
  -CustodyLocks $runCustodyLocks
$candidateConnectorInputHash = Copy-Artifact `
  -Source $CandidateConnectorInstaller `
  -Destination (Join-Path $sharedDir $candidateConnectorName) `
  -ExpectedSha256 $ExpectedCandidateConnectorSha256 `
  -CustodyLocks $runCustodyLocks
$baselineHelperInputHash = Copy-Artifact `
  -Source $BaselineCatalogHelper `
  -Destination (Join-Path $sharedDir $baselineHelperName) `
  -ExpectedSha256 $ExpectedBaselineCatalogHelperSha256 `
  -CustodyLocks $runCustodyLocks
$candidateHelperInputHash = Copy-Artifact `
  -Source $CandidateCatalogHelper `
  -Destination (Join-Path $sharedDir $candidateHelperName) `
  -ExpectedSha256 $ExpectedCandidateCatalogHelperSha256 `
  -CustodyLocks $runCustodyLocks
[void](Copy-Artifact `
  -Source (Join-Path $PSScriptRoot 'sandbox-lifecycle-agent.ps1') `
  -Destination (Join-Path $sharedDir 'sandbox-lifecycle-agent.ps1') `
  -CustodyLocks $runCustodyLocks)
[void](Copy-Artifact `
  -Source (Join-Path $env:windir 'System32\VCRUNTIME140.dll') `
  -Destination (Join-Path $sharedDir 'VCRUNTIME140.dll') `
  -CustodyLocks $runCustodyLocks)

"# Sandbox lifecycle fixture" | Set-Content -LiteralPath (Join-Path $sharedDir "test-project\README.md") -Encoding utf8
"# Acceptance agent context" | Set-Content -LiteralPath (Join-Path $sharedDir "test-project\AGENTS.md") -Encoding utf8
"fn main() {}" | Set-Content -LiteralPath (Join-Path $sharedDir "test-project\src\main.rs") -Encoding utf8

$commands = @(New-LifecycleCommands)

foreach ($command in $commands) {
  Write-JsonFile -Path (Join-Path $commandsDir "$($command.id).json") -Value $command
}

$sharedInputs = @(Get-ExpectedSharedInputNames | ForEach-Object {
  $inputPath = Join-Path $sharedDir $_
  try {
    $inputLock = Open-LifecycleFileCustody -Path $inputPath
  } catch {
    throw "Lifecycle shared input was not staged as a regular single-link file: $_"
  }
  $runCustodyLocks.Add($inputLock)
  [pscustomobject]@{ path = $_; sha256 = Get-LifecycleStreamSha256 -Stream $inputLock }
})
$stagedHashByPath = @{}
foreach ($input in $sharedInputs) { $stagedHashByPath[$input.path] = $input.sha256 }
foreach ($binding in @(
  [pscustomobject]@{ path = $baselineLocalName; expected = $baselineLocalInputHash },
  [pscustomobject]@{ path = $candidateLocalName; expected = $candidateLocalInputHash },
  [pscustomobject]@{ path = $candidateConnectorName; expected = $candidateConnectorInputHash },
  [pscustomobject]@{ path = $baselineHelperName; expected = $baselineHelperInputHash },
  [pscustomobject]@{ path = $candidateHelperName; expected = $candidateHelperInputHash }
)) {
  if ([string]$stagedHashByPath[$binding.path] -cne [string]$binding.expected) {
    throw "Lifecycle input changed while it was staged: $($binding.path)"
  }
}

$sourceStateAfter = Get-CleanSourceState
if ($sourceStateAfter.commit -cne $sourceStateBefore.commit -or $sourceStateAfter.tree -cne $sourceStateBefore.tree) {
  throw "The source commit/tree changed while lifecycle inputs were being staged."
}
$sourceProvenance = [pscustomobject]@{
  schemaVersion = 2
  recordedAt = (Get-Date).ToString("o")
  gitCommit = $sourceStateAfter.commit
  gitTree = $sourceStateAfter.tree
  gitBranch = $sourceStateAfter.branch
  sourceTreeDirty = $false
  artifactHashBinding = 'caller-supplied'
  baselineVersion = $BaselineVersion
  candidateVersion = $CandidateVersion
  baselineLocalSha256 = $baselineLocalInputHash
  candidateLocalSha256 = $candidateLocalInputHash
  candidateConnectorSha256 = $candidateConnectorInputHash
  baselineCatalogHelperSha256 = $baselineHelperInputHash
  candidateCatalogHelperSha256 = $candidateHelperInputHash
  sharedInputs = $sharedInputs
}
Write-JsonFile -Path (Join-Path $EvidenceDir "source-provenance.json") -Value $sourceProvenance
Read-And-ValidateSourceProvenance -Root $EvidenceDir -CustodyLocks $runCustodyLocks | Out-Null

$hostFolder = [System.Security.SecurityElement]::Escape($sharedDir)
# The guest authenticates its real token identity and VM shape. No caller-set
# environment marker can authorize the destructive lifecycle agent.
$sandboxConfig = "<Configuration><VGpu>Disable</VGpu><Networking>Disable</Networking><MappedFolders><MappedFolder><HostFolder>$hostFolder</HostFolder><SandboxFolder>C:\CodeHangarAcceptance</SandboxFolder><ReadOnly>false</ReadOnly></MappedFolder></MappedFolders><LogonCommand><Command>powershell.exe -NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File C:\CodeHangarAcceptance\sandbox-lifecycle-agent.ps1 -SharedRoot C:\CodeHangarAcceptance</Command></LogonCommand></Configuration>"
$sandboxPath = Join-Path $EvidenceDir "lifecycle.wsb"
$sandboxConfig | Set-Content -LiteralPath $sandboxPath -Encoding utf8
$EvidenceDir | Set-Content -LiteralPath (Join-Path $acceptanceRoot "..\sandbox-current.txt") -Encoding utf8

Start-Process -FilePath $windowsSandbox -ArgumentList "`"$sandboxPath`"" | Out-Null
$deadline = (Get-Date).AddSeconds($TimeoutSeconds)
Wait-ForPath -Path (Join-Path $resultsDir "agent-ready.json") -Deadline $deadline -Description "guest agent readiness"
Wait-ForPath -Path (Join-Path $resultsDir "26-final-inspect.json") -Deadline $deadline -Description "final lifecycle result"
"stop" | Set-Content -LiteralPath (Join-Path $sharedDir "stop.flag") -Encoding ascii
Wait-ForPath -Path (Join-Path $resultsDir "agent-stopped.json") -Deadline $deadline -Description "guest agent shutdown"

$manifest = New-LifecycleManifest -Root $EvidenceDir
Write-HostResultsCapturedAck -SharedDirectory $sharedDir
Write-Host "Sandbox lifecycle passed: $EvidenceDir" -ForegroundColor Green
Write-Host "The stopped Sandbox window remains open for inspection; closing it discards guest state."
$manifest | ConvertTo-Json -Depth 4
