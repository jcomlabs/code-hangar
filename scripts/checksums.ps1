# Stage the two final installers and generate SHA256SUMS. Run only after the
# signed-versus-unsigned decision and after the exact artifacts pass the offline
# lifecycle gate. This script never signs or uploads anything.
[CmdletBinding()]
param(
  [string]$ExpectedVersion,
  [string]$LifecycleEvidenceDir,
  [ValidateSet("Signed", "Unsigned")][string]$SigningDecision,
  [switch]$SelfTest
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'release-git.ps1')

function Get-Sha256 {
  param([Parameter(Mandatory = $true)][string]$Path)
  return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

# The public manifest names the commit the installers were built from. That is only
# true, and only safe to publish, for the public repository itself.
function Assert-PublicReleaseOrigin {
  param(
    [Parameter(Mandatory = $true)][AllowEmptyString()][string]$OriginUrl,
    [Parameter(Mandatory = $true)][AllowEmptyString()][string]$PublicRepository
  )

  if ([string]::IsNullOrWhiteSpace($PublicRepository) -or
      ($OriginUrl -replace '\.git$', '') -cne $PublicRepository) {
    throw 'Release files are only staged from a clone of the public repository (Cargo.toml, repository).'
  }
}

function Initialize-ChecksumFileCustodyType {
  if ($null -ne ('CodeHangarChecksumFileCustody' -as [type])) { return }

  Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

public static class CodeHangarChecksumFileCustody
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

    public static FileStream OpenSingleLinkReadNoFollow(string path)
    {
        SafeFileHandle handle = CreateFileW(
            path,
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
            throw new Win32Exception(error, "Could not open checksum evidence custody.");
        }
        try
        {
            BY_HANDLE_FILE_INFORMATION information;
            if (!GetFileInformationByHandle(handle, out information))
                throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not inspect checksum evidence custody.");
            if ((information.FileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0 ||
                (information.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0 ||
                information.NumberOfLinks != 1)
                throw new IOException("Checksum evidence custody requires a regular, single-link, non-reparse file.");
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

function Get-ChecksumStreamSha256 {
  param([Parameter(Mandatory = $true)][System.IO.Stream]$Stream)

  if (-not $Stream.CanRead -or -not $Stream.CanSeek) {
    throw 'Checksum custody stream is not readable and seekable.'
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

function Read-ChecksumLockedJson {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][ValidateRange(1, 16777216)][int]$MaximumBytes,
    [Parameter(Mandatory = $true)][string]$Label
  )

  Initialize-ChecksumFileCustodyType
  try {
    $stream = [CodeHangarChecksumFileCustody]::OpenSingleLinkReadNoFollow(
      [System.IO.Path]::GetFullPath($Path)
    )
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
    $sha256 = Get-ChecksumStreamSha256 -Stream $stream
    $text = [System.Text.UTF8Encoding]::new($false, $true).GetString($bytes)
    $value = $text | ConvertFrom-Json -DateKind String -ErrorAction Stop
    $stream.Position = 0
    return [pscustomobject]@{
      Value = $value
      Length = [long]$bytes.Length
      Sha256 = $sha256
      Stream = $stream
    }
  } catch {
    $stream.Dispose()
    if ([string]$_.Exception.Message -like "$Label *") { throw }
    throw "$Label is not bounded strict UTF-8 JSON."
  } finally {
    if ($null -ne $bytes) { [Array]::Clear($bytes, 0, $bytes.Length) }
  }
}

function Assert-Sha256Value {
  param([object]$Value, [string]$Label)
  if ([string]$Value -cnotmatch '^[0-9a-f]{64}$') {
    throw "$Label is not a canonical lowercase SHA-256 value."
  }
}

function Assert-GitObjectId {
  param([object]$Value, [string]$Label)
  if ([string]$Value -cnotmatch '^[0-9a-f]{40,64}$') {
    throw "$Label is not a canonical lowercase Git object ID."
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

function Assert-ExactStringSequence {
  param([string[]]$Actual, [string[]]$Expected, [string]$Label)
  if ($Actual.Count -ne $Expected.Count -or
      ($Actual -join "`n") -cne ($Expected -join "`n")) {
    throw "$Label sequence differs. Expected [$($Expected -join ', ')], found [$($Actual -join ', ')]."
  }
}

function Assert-ExactObjectProperties {
  param([object]$Value, [string[]]$Expected, [string]$Label)
  if ($null -eq $Value) { throw "$Label is missing." }
  Assert-ExactStringSet `
    -Actual @($Value.PSObject.Properties.Name) `
    -Expected $Expected `
    -Label "$Label properties"
}

function Assert-RoundTripTimestamp {
  param([object]$Value, [string]$Label)
  $parsed = [datetimeoffset]::MinValue
  if ([string]$Value -cnotmatch '^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{7}(Z|[+-]\d{2}:\d{2})$' -or
      -not [datetimeoffset]::TryParse(
        [string]$Value,
        [System.Globalization.CultureInfo]::InvariantCulture,
        [System.Globalization.DateTimeStyles]::None,
        [ref]$parsed
      )) {
    throw "$Label is not a round-trip timestamp."
  }
  return $parsed
}

function Assert-SigningStatus {
  param([string]$Status, [string]$Decision, [string]$Name)
  if ($Decision -eq "Signed" -and $Status -ne "Valid") {
    throw "$Name must have a Valid Authenticode signature for the Signed decision; observed $Status."
  }
  if ($Decision -eq "Unsigned" -and $Status -ne "NotSigned") {
    throw "$Name must be genuinely unsigned for the Unsigned decision; observed $Status."
  }
}

function Assert-CleanGitStatus {
  param([AllowEmptyCollection()][object[]]$StatusLines)
  if (@($StatusLines).Count -ne 0) {
    throw "Checksums for publication require the exact clean release source tree."
  }
}

function Assert-NewStagingPath {
  param([Parameter(Mandatory = $true)][string]$Path)
  if (Test-Path -LiteralPath $Path) {
    throw "Refusing to reuse release staging at $Path. Move or remove it deliberately, then rerun against an empty path."
  }
}

function Get-ReleaseAssetNameMap {
  param([Parameter(Mandatory = $true)][string]$Version)
  return [ordered]@{
    "Code Hangar AI Connector_$($Version)_x64-setup.exe" = "Code-Hangar-AI-Connector_$($Version)_x64-setup.exe"
    "Code Hangar_$($Version)_x64-setup.exe" = "Code-Hangar_$($Version)_x64-setup.exe"
  }
}

function Get-ConnectorEffectiveVersion {
  param(
    [Parameter(Mandatory = $true)][string]$BaseVersion,
    [Parameter(Mandatory = $true)][object]$ConnectorConfig
  )
  if ($ConnectorConfig.PSObject.Properties.Name -contains "version") {
    return [string]$ConnectorConfig.version
  }
  return $BaseVersion
}

function Get-ExpectedLifecycleResultIds {
  param(
    [Parameter(Mandatory = $true)][string]$BaselineVersion,
    [Parameter(Mandatory = $true)][string]$CandidateVersion
  )
  $baselineTag = $BaselineVersion -replace '[^0-9A-Za-z]', ''
  $candidateTag = $CandidateVersion -replace '[^0-9A-Za-z]', ''
  return @(
    "01-clean-install-local-$candidateTag",
    "02-uninstall-provisioning-local",
    "03-install-baseline-local-$baselineTag",
    "04-launch-baseline-local-$baselineTag",
    "05-close-baseline-local-$baselineTag",
    "06-register-baseline-catalog",
    "08-check-baseline-catalog",
    "09-upgrade-local-$candidateTag",
    "10-check-upgraded-catalog-$candidateTag",
    "11-install-connector-$candidateTag",
    "12-launch-connector-$candidateTag",
    "13-close-connector-$candidateTag",
    "14-check-connector-catalog",
    "15-repair-connector-$candidateTag",
    "16-uninstall-local",
    "17-launch-connector-after-local-uninstall",
    "18-close-connector-after-local-uninstall",
    "19-check-connector-only-catalog",
    "20-uninstall-connector",
    "21-reinstall-local-$candidateTag",
    "22-launch-reinstalled-local",
    "23-close-reinstalled-local",
    "24-check-reinstalled-local-catalog",
    "25-final-uninstall-local",
    "26-final-inspect"
  )
}

function Get-ExpectedLifecycleResultFileNames {
  param(
    [Parameter(Mandatory = $true)][string]$BaselineVersion,
    [Parameter(Mandatory = $true)][string]$CandidateVersion
  )
  $candidateTag = $CandidateVersion -replace '[^0-9A-Za-z]', ''
  $resultIds = @(Get-ExpectedLifecycleResultIds `
    -BaselineVersion $BaselineVersion `
    -CandidateVersion $CandidateVersion)
  $catalogIds = @(
    '06-register-baseline-catalog',
    '08-check-baseline-catalog',
    "10-check-upgraded-catalog-$candidateTag",
    '14-check-connector-catalog',
    '19-check-connector-only-catalog',
    '24-check-reinstalled-local-catalog'
  )
  $names = @('agent-ready.json', 'agent-stopped.json') +
    @($resultIds | ForEach-Object { "$_.json" }) +
    @($catalogIds | ForEach-Object { "$_-catalog.json" })
  return @($names | Sort-Object)
}

function Get-ExpectedLifecycleSharedInputNames {
  param(
    [Parameter(Mandatory = $true)][string]$BaselineVersion,
    [Parameter(Mandatory = $true)][string]$CandidateVersion
  )
  $baselineTag = $BaselineVersion -replace '[^0-9A-Za-z]', ''
  $candidateTag = $CandidateVersion -replace '[^0-9A-Za-z]', ''
  $resultIds = @(Get-ExpectedLifecycleResultIds `
    -BaselineVersion $BaselineVersion `
    -CandidateVersion $CandidateVersion)
  return @(
    "Code Hangar_${BaselineVersion}_x64-setup.exe",
    "Code Hangar_${CandidateVersion}_x64-setup.exe",
    "Code Hangar AI Connector_${CandidateVersion}_x64-setup.exe",
    "acceptance_catalog_${baselineTag}.exe",
    "acceptance_catalog_${candidateTag}.exe",
    'sandbox-lifecycle-agent.ps1',
    'VCRUNTIME140.dll',
    'test-project\README.md',
    'test-project\AGENTS.md',
    'test-project\src\main.rs'
  ) + @($resultIds | ForEach-Object { "commands\$_.json" })
}

function Assert-LifecycleManifestV3Contract {
  param(
    [Parameter(Mandatory = $true)][object]$Manifest,
    [Parameter(Mandatory = $true)][string]$BaselineVersion,
    [Parameter(Mandatory = $true)][string]$CandidateVersion,
    [Parameter(Mandatory = $true)][string]$ExpectedEvidenceId
  )

  Assert-ExactObjectProperties -Value $Manifest -Expected @(
    'schemaVersion', 'generatedAt', 'evidenceId', 'gitCommit', 'gitBranch',
    'baselineVersion', 'candidateVersion', 'status', 'checks', 'results',
    'resultFiles', 'historicalFailuresAccepted', 'sourceProvenance'
  ) -Label 'Lifecycle manifest'
  if ([int]$Manifest.schemaVersion -ne 3 -or [string]$Manifest.status -cne 'PASS') {
    throw 'Lifecycle evidence is not a passing schema-3 custody manifest.'
  }
  [void](Assert-RoundTripTimestamp -Value $Manifest.generatedAt -Label 'Lifecycle generatedAt')
  if ([string]$Manifest.evidenceId -cne $ExpectedEvidenceId -or
      [System.IO.Path]::IsPathRooted([string]$Manifest.evidenceId) -or
      [System.IO.Path]::GetFileName([string]$Manifest.evidenceId) -cne [string]$Manifest.evidenceId) {
    throw 'Lifecycle evidenceId is not the expected path-free evidence identifier.'
  }
  if ([string]$Manifest.baselineVersion -cne $BaselineVersion -or
      [string]$Manifest.candidateVersion -cne $CandidateVersion) {
    throw 'Lifecycle manifest versions do not match the requested release evidence.'
  }
  Assert-GitObjectId -Value $Manifest.gitCommit -Label 'Lifecycle Git commit'
  if ($Manifest.historicalFailuresAccepted -isnot [bool] -or [bool]$Manifest.historicalFailuresAccepted) {
    throw 'Lifecycle evidence accepted or failed to type historical failed attempts.'
  }

  $expectedCheckNames = @(
    'source-provenance',
    'guest-agent-lifecycle',
    'clean-offline-local-install',
    'baseline-catalog',
    "upgrade-$BaselineVersion-to-$CandidateVersion",
    'edition-coexistence-and-repair',
    'uninstall-switching-and-final-state'
  )
  $checks = @($Manifest.checks)
  Assert-ExactStringSequence `
    -Actual @($checks | ForEach-Object { [string]$_.name }) `
    -Expected $expectedCheckNames `
    -Label 'Lifecycle check inventory'
  if (@($checks | Where-Object { [string]$_.status -cne 'PASS' }).Count -ne 0) {
    throw 'Lifecycle manifest contains a non-passing check.'
  }
  $checkProperties = [ordered]@{
    'source-provenance' = @('name', 'status', 'gitCommit', 'candidateVersion')
    'guest-agent-lifecycle' = @('name', 'status')
    'clean-offline-local-install' = @('name', 'status', 'installerSha256')
    'baseline-catalog' = @('name', 'status', 'keySha256', 'signature')
    "upgrade-$BaselineVersion-to-$CandidateVersion" = @('name', 'status')
    'edition-coexistence-and-repair' = @('name', 'status')
    'uninstall-switching-and-final-state' = @('name', 'status')
  }
  foreach ($check in $checks) {
    $checkName = [string]$check.name
    Assert-ExactObjectProperties `
      -Value $check `
      -Expected $checkProperties[$checkName] `
      -Label "Lifecycle check $checkName"
  }
  Assert-GitObjectId -Value $checks[0].gitCommit -Label 'Lifecycle source check Git commit'
  Assert-Sha256Value -Value $checks[2].installerSha256 -Label 'Lifecycle clean-install hash'
  Assert-Sha256Value -Value $checks[3].keySha256 -Label 'Lifecycle catalog key hash'
  Assert-ExactObjectProperties -Value $checks[3].signature -Expected @(
    'projectId', 'projectName', 'projectPath', 'scanState', 'rootPath', 'contextFiles'
  ) -Label 'Lifecycle baseline catalog signature'

  $expectedResultIds = @(Get-ExpectedLifecycleResultIds `
    -BaselineVersion $BaselineVersion `
    -CandidateVersion $CandidateVersion)
  $results = @($Manifest.results)
  Assert-ExactStringSequence `
    -Actual @($results | ForEach-Object { [string]$_.id }) `
    -Expected $expectedResultIds `
    -Label 'Lifecycle result inventory'
  foreach ($result in $results) {
    Assert-ExactObjectProperties `
      -Value $result `
      -Expected @('id', 'status', 'startedAt', 'completedAt') `
      -Label "Lifecycle result $($result.id)"
    if ([string]$result.status -cne 'PASS') {
      throw "Lifecycle result is not passing: $($result.id)"
    }
    $startedAt = Assert-RoundTripTimestamp -Value $result.startedAt -Label "Lifecycle result $($result.id) startedAt"
    $completedAt = Assert-RoundTripTimestamp -Value $result.completedAt -Label "Lifecycle result $($result.id) completedAt"
    if ($completedAt -lt $startedAt) {
      throw "Lifecycle result has an inverted time interval: $($result.id)"
    }
  }

  $expectedResultFiles = @(Get-ExpectedLifecycleResultFileNames `
    -BaselineVersion $BaselineVersion `
    -CandidateVersion $CandidateVersion)
  $resultFiles = @($Manifest.resultFiles)
  Assert-ExactStringSequence `
    -Actual @($resultFiles | ForEach-Object { [string]$_.name }) `
    -Expected $expectedResultFiles `
    -Label 'Lifecycle result-file inventory'
  foreach ($resultFile in $resultFiles) {
    Assert-ExactObjectProperties `
      -Value $resultFile `
      -Expected @('name', 'bytes', 'sha256') `
      -Label "Lifecycle result-file $($resultFile.name)"
    $maximumBytes = if ([string]$resultFile.name -clike '*-catalog.json') { 1048576L } else { 4194304L }
    if ([long]$resultFile.bytes -le 0 -or [long]$resultFile.bytes -gt $maximumBytes) {
      throw "Lifecycle result-file size is outside its custody bound: $($resultFile.name)"
    }
    Assert-Sha256Value -Value $resultFile.sha256 -Label "Lifecycle result-file $($resultFile.name) hash"
  }

  $provenance = $Manifest.sourceProvenance
  Assert-ExactObjectProperties -Value $provenance -Expected @(
    'schemaVersion', 'recordedAt', 'gitCommit', 'gitTree', 'gitBranch',
    'sourceTreeDirty', 'artifactHashBinding', 'baselineVersion',
    'candidateVersion', 'baselineLocalSha256', 'candidateLocalSha256',
    'candidateConnectorSha256', 'baselineCatalogHelperSha256',
    'candidateCatalogHelperSha256', 'sharedInputs'
  ) -Label 'Lifecycle source provenance'
  if ([int]$provenance.schemaVersion -ne 2 -or
      $provenance.sourceTreeDirty -isnot [bool] -or [bool]$provenance.sourceTreeDirty -or
      [string]$provenance.artifactHashBinding -cne 'caller-supplied' -or
      [string]$provenance.baselineVersion -cne $BaselineVersion -or
      [string]$provenance.candidateVersion -cne $CandidateVersion) {
    throw 'Lifecycle source provenance is not the exact clean caller-supplied hash contract.'
  }
  [void](Assert-RoundTripTimestamp -Value $provenance.recordedAt -Label 'Lifecycle provenance recordedAt')
  foreach ($property in @(
      'baselineLocalSha256', 'candidateLocalSha256',
      'candidateConnectorSha256', 'baselineCatalogHelperSha256',
      'candidateCatalogHelperSha256'
    )) {
    Assert-Sha256Value -Value $provenance.$property -Label "Lifecycle provenance $property"
  }
  Assert-GitObjectId -Value $provenance.gitCommit -Label 'Lifecycle provenance gitCommit'
  Assert-GitObjectId -Value $provenance.gitTree -Label 'Lifecycle provenance gitTree'
  if ([string]$Manifest.gitCommit -cne [string]$provenance.gitCommit -or
      [string]$Manifest.gitBranch -cne [string]$provenance.gitBranch -or
      [string]$checks[0].gitCommit -cne [string]$provenance.gitCommit -or
      [string]$checks[0].candidateVersion -cne $CandidateVersion -or
      [string]$checks[2].installerSha256 -cne [string]$provenance.candidateLocalSha256) {
    throw 'Lifecycle manifest/check provenance cross-binding failed.'
  }

  $expectedSharedInputs = @(Get-ExpectedLifecycleSharedInputNames `
    -BaselineVersion $BaselineVersion `
    -CandidateVersion $CandidateVersion)
  $sharedInputs = @($provenance.sharedInputs)
  Assert-ExactStringSequence `
    -Actual @($sharedInputs | ForEach-Object { [string]$_.path }) `
    -Expected $expectedSharedInputs `
    -Label 'Lifecycle shared-input inventory'
  $hashByPath = @{}
  foreach ($input in $sharedInputs) {
    Assert-ExactObjectProperties `
      -Value $input `
      -Expected @('path', 'sha256') `
      -Label "Lifecycle shared input $($input.path)"
    Assert-Sha256Value -Value $input.sha256 -Label "Lifecycle shared input $($input.path) hash"
    $hashByPath[[string]$input.path] = [string]$input.sha256
  }
  $baselineTag = $BaselineVersion -replace '[^0-9A-Za-z]', ''
  $candidateTag = $CandidateVersion -replace '[^0-9A-Za-z]', ''
  foreach ($binding in @(
      [pscustomobject]@{ path = "Code Hangar_${BaselineVersion}_x64-setup.exe"; property = 'baselineLocalSha256' },
      [pscustomobject]@{ path = "Code Hangar_${CandidateVersion}_x64-setup.exe"; property = 'candidateLocalSha256' },
      [pscustomobject]@{ path = "Code Hangar AI Connector_${CandidateVersion}_x64-setup.exe"; property = 'candidateConnectorSha256' },
      [pscustomobject]@{ path = "acceptance_catalog_${baselineTag}.exe"; property = 'baselineCatalogHelperSha256' },
      [pscustomobject]@{ path = "acceptance_catalog_${candidateTag}.exe"; property = 'candidateCatalogHelperSha256' }
    )) {
    $propertyName = [string]$binding.property
    $provenanceHash = [string]$provenance.PSObject.Properties[$propertyName].Value
    if ([string]$hashByPath[$binding.path] -cne $provenanceHash) {
      throw "Lifecycle source provenance direct binding failed for $($binding.path)."
    }
  }
}

if ($SelfTest) {
  $badHashRejected = $false
  try { Assert-Sha256Value -Value ("A" * 64) -Label "self-test" } catch { $badHashRejected = $true }
  if (-not $badHashRejected) { throw "Checksum self-test accepted a non-canonical hash." }

  $staleSetRejected = $false
  try { Assert-ExactStringSet -Actual @("a", "b", "stale") -Expected @("a", "b") -Label "self-test" } catch { $staleSetRejected = $true }
  if (-not $staleSetRejected) { throw "Checksum self-test accepted a stale asset." }
  $existingStagingRejected = $false
  try { Assert-NewStagingPath -Path $PSScriptRoot } catch { $existingStagingRejected = $true }
  if (-not $existingStagingRejected) { throw "Checksum self-test accepted an existing staging directory." }

  $dirtyTreeRejected = $false
  try { Assert-CleanGitStatus -StatusLines @(" M tracked-file") } catch { $dirtyTreeRejected = $true }
  if (-not $dirtyTreeRejected) { throw "Checksum self-test accepted a dirty source tree." }
  Assert-CleanGitStatus -StatusLines @()

  $publicRepository = 'https://github.com/example/public-app'
  Assert-PublicReleaseOrigin -OriginUrl "$publicRepository.git" -PublicRepository $publicRepository
  Assert-PublicReleaseOrigin -OriginUrl $publicRepository -PublicRepository $publicRepository
  foreach ($origin in @('', 'https://github.com/example/private-app.git', "$publicRepository-private.git", '..\public-app')) {
    $privateOriginRejected = $false
    try { Assert-PublicReleaseOrigin -OriginUrl $origin -PublicRepository $publicRepository } catch { $privateOriginRejected = $true }
    if (-not $privateOriginRejected) { throw "Checksum self-test staged release files from a private source: $origin" }
  }
  $missingRepositoryRejected = $false
  try { Assert-PublicReleaseOrigin -OriginUrl '' -PublicRepository '' } catch { $missingRepositoryRejected = $true }
  if (-not $missingRepositoryRejected) { throw 'Checksum self-test accepted an unnamed public repository.' }

  foreach ($gitOverride in @(
      "GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR", "GIT_OBJECT_DIRECTORY",
      "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_INDEX_FILE", "GIT_CONFIG_GLOBAL",
      "GIT_CONFIG_SYSTEM", "GIT_CONFIG_COUNT", "GIT_CONFIG_KEY_0",
      "GIT_CONFIG_VALUE_0", "GIT_CONFIG_PARAMETERS", "GIT_EXEC_PATH",
      "GIT_CEILING_DIRECTORIES", "GIT_NAMESPACE", "GIT_SHALLOW_FILE",
      "GIT_REPLACE_REF_BASE", "GIT_ATTR_NOSYSTEM", "GIT_SSH_COMMAND"
    )) {
    $rejected = $false
    try { Assert-CodeHangarSafeGitEnvironment -Environment @{ $gitOverride = "untrusted" } -Label 'Release checksums' } catch { $rejected = $true }
    if (-not $rejected) { throw "Checksum self-test accepted $gitOverride." }
  }
  Assert-CodeHangarSafeGitEnvironment -Environment @{ GIT_PAGER = 'cat' } -Label 'Release checksums'

  Assert-SigningStatus -Status "Valid" -Decision "Signed" -Name "signed.exe"
  Assert-SigningStatus -Status "NotSigned" -Decision "Unsigned" -Name "unsigned.exe"
  $mixedSigningRejected = $false
  try { Assert-SigningStatus -Status "NotSigned" -Decision "Signed" -Name "mixed.exe" } catch { $mixedSigningRejected = $true }
  if (-not $mixedSigningRejected) { throw "Checksum self-test accepted a signing-decision mismatch." }

  $names = Get-ReleaseAssetNameMap -Version "9.8.7"
  if ($names["Code Hangar_9.8.7_x64-setup.exe"] -cne "Code-Hangar_9.8.7_x64-setup.exe" -or
      $names["Code Hangar AI Connector_9.8.7_x64-setup.exe"] -cne "Code-Hangar-AI-Connector_9.8.7_x64-setup.exe") {
    throw "Checksum self-test detected stale or incorrect version interpolation."
  }
  if ((Get-ConnectorEffectiveVersion -BaseVersion "9.8.7" -ConnectorConfig ([pscustomobject]@{ productName = "Connector" })) -cne "9.8.7" -or
      (Get-ConnectorEffectiveVersion -BaseVersion "9.8.7" -ConnectorConfig ([pscustomobject]@{ version = "1.2.3" })) -cne "1.2.3") {
    throw "Checksum self-test detected incorrect Connector version inheritance."
  }
  $resultIds = @(Get-ExpectedLifecycleResultIds -BaselineVersion "1.2.3" -CandidateVersion "9.8.7")
  if ($resultIds.Count -ne 25 -or $resultIds -contains "07-register-baseline-catalog" -or
      $resultIds -notcontains "09-upgrade-local-987") {
    throw "Checksum self-test detected stale lifecycle IDs or version interpolation."
  }

  $selfTestBaselineVersion = '1.2.3'
  $selfTestCandidateVersion = '9.8.7'
  $selfTestEvidenceId = 'selftest-evidence'
  $selfTestGitCommit = 'a' * 40
  $selfTestGitTree = 'b' * 40
  $selfTestHash = 'c' * 64
  $selfTestResultIds = @(Get-ExpectedLifecycleResultIds `
    -BaselineVersion $selfTestBaselineVersion `
    -CandidateVersion $selfTestCandidateVersion)
  $selfTestResultFileNames = @(Get-ExpectedLifecycleResultFileNames `
    -BaselineVersion $selfTestBaselineVersion `
    -CandidateVersion $selfTestCandidateVersion)
  if ($selfTestResultFileNames.Count -ne 33 -or
      $selfTestResultFileNames -notcontains '06-register-baseline-catalog-catalog.json') {
    throw 'Checksum self-test detected a stale schema-3 result-file inventory.'
  }
  $selfTestSharedInputNames = @(Get-ExpectedLifecycleSharedInputNames `
    -BaselineVersion $selfTestBaselineVersion `
    -CandidateVersion $selfTestCandidateVersion)
  $selfTestManifest = [pscustomobject]@{
    schemaVersion = 3
    generatedAt = '2026-10-11T00:00:00.0000000+00:00'
    evidenceId = $selfTestEvidenceId
    gitCommit = $selfTestGitCommit
    gitBranch = 'codex/self-test'
    baselineVersion = $selfTestBaselineVersion
    candidateVersion = $selfTestCandidateVersion
    status = 'PASS'
    checks = @(
      [pscustomobject]@{
        name = 'source-provenance'
        status = 'PASS'
        gitCommit = $selfTestGitCommit
        candidateVersion = $selfTestCandidateVersion
      },
      [pscustomobject]@{ name = 'guest-agent-lifecycle'; status = 'PASS' },
      [pscustomobject]@{
        name = 'clean-offline-local-install'
        status = 'PASS'
        installerSha256 = $selfTestHash
      },
      [pscustomobject]@{
        name = 'baseline-catalog'
        status = 'PASS'
        keySha256 = $selfTestHash
        signature = [pscustomobject]@{
          projectId = 1L
          projectName = 'test-project'
          projectPath = 'C:\CodeHangarAcceptance\test-project'
          scanState = 'scanned'
          rootPath = 'C:\CodeHangarAcceptance\test-project'
          contextFiles = @('AGENTS.md', 'README.md')
        }
      },
      [pscustomobject]@{ name = 'upgrade-1.2.3-to-9.8.7'; status = 'PASS' },
      [pscustomobject]@{ name = 'edition-coexistence-and-repair'; status = 'PASS' },
      [pscustomobject]@{ name = 'uninstall-switching-and-final-state'; status = 'PASS' }
    )
    results = @($selfTestResultIds | ForEach-Object {
      [pscustomobject]@{
        id = $_
        status = 'PASS'
        startedAt = '2026-10-11T00:00:00.0000000+00:00'
        completedAt = '2026-10-11T00:00:01.0000000+00:00'
      }
    })
    resultFiles = @($selfTestResultFileNames | ForEach-Object {
      [pscustomobject]@{ name = $_; bytes = 64L; sha256 = $selfTestHash }
    })
    historicalFailuresAccepted = $false
    sourceProvenance = [pscustomobject]@{
      schemaVersion = 2
      recordedAt = '2026-10-11T00:00:00.0000000+00:00'
      gitCommit = $selfTestGitCommit
      gitTree = $selfTestGitTree
      gitBranch = 'codex/self-test'
      sourceTreeDirty = $false
      artifactHashBinding = 'caller-supplied'
      baselineVersion = $selfTestBaselineVersion
      candidateVersion = $selfTestCandidateVersion
      baselineLocalSha256 = $selfTestHash
      candidateLocalSha256 = $selfTestHash
      candidateConnectorSha256 = $selfTestHash
      baselineCatalogHelperSha256 = $selfTestHash
      candidateCatalogHelperSha256 = $selfTestHash
      sharedInputs = @($selfTestSharedInputNames | ForEach-Object {
        [pscustomobject]@{ path = $_; sha256 = $selfTestHash }
      })
    }
  }
  Assert-LifecycleManifestV3Contract `
    -Manifest $selfTestManifest `
    -BaselineVersion $selfTestBaselineVersion `
    -CandidateVersion $selfTestCandidateVersion `
    -ExpectedEvidenceId $selfTestEvidenceId

  $schema2Manifest = $selfTestManifest | ConvertTo-Json -Depth 20 | ConvertFrom-Json
  $schema2Manifest.schemaVersion = 2
  $schema2Rejected = $false
  try {
    Assert-LifecycleManifestV3Contract `
      -Manifest $schema2Manifest `
      -BaselineVersion $selfTestBaselineVersion `
      -CandidateVersion $selfTestCandidateVersion `
      -ExpectedEvidenceId $selfTestEvidenceId
  } catch { $schema2Rejected = $true }
  if (-not $schema2Rejected) { throw 'Checksum self-test accepted a schema-2 lifecycle manifest.' }

  $extraFileManifest = $selfTestManifest | ConvertTo-Json -Depth 20 | ConvertFrom-Json
  $extraFileManifest.resultFiles = @($extraFileManifest.resultFiles) + @(
    [pscustomobject]@{ name = 'unbound-no-id.json'; bytes = 2L; sha256 = $selfTestHash }
  )
  $extraFileRejected = $false
  try {
    Assert-LifecycleManifestV3Contract `
      -Manifest $extraFileManifest `
      -BaselineVersion $selfTestBaselineVersion `
      -CandidateVersion $selfTestCandidateVersion `
      -ExpectedEvidenceId $selfTestEvidenceId
  } catch { $extraFileRejected = $true }
  if (-not $extraFileRejected) { throw 'Checksum self-test accepted an extra unbound result file.' }

  $badBindingManifest = $selfTestManifest | ConvertTo-Json -Depth 20 | ConvertFrom-Json
  $badBindingManifest.sourceProvenance.artifactHashBinding = 'self-observed'
  $badBindingRejected = $false
  try {
    Assert-LifecycleManifestV3Contract `
      -Manifest $badBindingManifest `
      -BaselineVersion $selfTestBaselineVersion `
      -CandidateVersion $selfTestCandidateVersion `
      -ExpectedEvidenceId $selfTestEvidenceId
  } catch { $badBindingRejected = $true }
  if (-not $badBindingRejected) { throw 'Checksum self-test accepted self-observed artifact hashes.' }

  $legacyPrivacyManifest = $selfTestManifest | ConvertTo-Json -Depth 20 | ConvertFrom-Json
  $legacyPrivacyManifest | Add-Member -NotePropertyName evidenceRoot -NotePropertyValue 'C:\example\private'
  $legacyPrivacyRejected = $false
  try {
    Assert-LifecycleManifestV3Contract `
      -Manifest $legacyPrivacyManifest `
      -BaselineVersion $selfTestBaselineVersion `
      -CandidateVersion $selfTestCandidateVersion `
      -ExpectedEvidenceId $selfTestEvidenceId
  } catch { $legacyPrivacyRejected = $true }
  if (-not $legacyPrivacyRejected) { throw 'Checksum self-test accepted a host-path-bearing legacy manifest.' }

  $badResultHashManifest = $selfTestManifest | ConvertTo-Json -Depth 20 | ConvertFrom-Json
  $badResultHashManifest.resultFiles[0].sha256 = 'A' * 64
  $badResultHashRejected = $false
  try {
    Assert-LifecycleManifestV3Contract `
      -Manifest $badResultHashManifest `
      -BaselineVersion $selfTestBaselineVersion `
      -CandidateVersion $selfTestCandidateVersion `
      -ExpectedEvidenceId $selfTestEvidenceId
  } catch { $badResultHashRejected = $true }
  if (-not $badResultHashRejected) { throw 'Checksum self-test accepted a non-canonical result-file hash.' }

  Write-Host "Checksum staging self-test passed." -ForegroundColor Green
  exit 0
}

if ([string]::IsNullOrWhiteSpace($ExpectedVersion) -or
    $ExpectedVersion -notmatch '^\d+\.\d+\.\d+([-.][0-9A-Za-z.-]+)?$') {
  throw "ExpectedVersion is required and must be an explicit release version."
}
if ([string]::IsNullOrWhiteSpace($LifecycleEvidenceDir)) {
  throw "LifecycleEvidenceDir is required; checksum staging must bind to one passed offline lifecycle run."
}
if ([string]::IsNullOrWhiteSpace($SigningDecision)) {
  throw "SigningDecision is required (Signed or Unsigned)."
}

Assert-CodeHangarSafeGitEnvironment -Label 'Release checksums'
$repoRoot = Split-Path -Parent $PSScriptRoot
$gitContext = Get-CodeHangarGitContext -RepoRoot $repoRoot
$nsisDir = Join-Path $repoRoot "target\release\bundle\nsis"
$tauriConfigPath = Join-Path $repoRoot "apps\desktop\src-tauri\tauri.conf.json"
$connectorTauriConfigPath = Join-Path $repoRoot "apps\desktop\src-tauri\tauri.connector.conf.json"
$rootPackagePath = Join-Path $repoRoot "package.json"
$desktopPackagePath = Join-Path $repoRoot "apps\desktop\package.json"
$cargoWorkspacePath = Join-Path $repoRoot "Cargo.toml"
foreach ($required in @($tauriConfigPath, $connectorTauriConfigPath, $rootPackagePath, $desktopPackagePath, $cargoWorkspacePath)) {
  if (-not (Test-Path -LiteralPath $required -PathType Leaf)) {
    throw "Required version source is missing: $required"
  }
}
if (-not (Test-Path -LiteralPath $nsisDir -PathType Container)) {
  throw "No NSIS bundle directory at $nsisDir. Build the installers first."
}
$assetsDir = Join-Path $nsisDir "release-assets"
# Reject stale staging before revalidating the immutable lifecycle manifest.
# Recheck immediately before creation to close the release-tree race.
Assert-NewStagingPath -Path $assetsDir

$tauriConfig = Get-Content -LiteralPath $tauriConfigPath -Raw | ConvertFrom-Json
$connectorTauriConfig = Get-Content -LiteralPath $connectorTauriConfigPath -Raw | ConvertFrom-Json
if ([string]$tauriConfig.productName -cne "Code Hangar" -or
    [string]$connectorTauriConfig.productName -cne "Code Hangar AI Connector") {
  throw "Tauri edition product names do not match the release artifact contract."
}
$baseTauriVersion = [string]$tauriConfig.version
$versionSources = [ordered]@{
  baseTauri = $baseTauriVersion
  connectorTauriEffective = Get-ConnectorEffectiveVersion -BaseVersion $baseTauriVersion -ConnectorConfig $connectorTauriConfig
  rootNpm = [string]((Get-Content -LiteralPath $rootPackagePath -Raw | ConvertFrom-Json).version)
  desktopNpm = [string]((Get-Content -LiteralPath $desktopPackagePath -Raw | ConvertFrom-Json).version)
}
$cargoText = Get-Content -LiteralPath $cargoWorkspacePath -Raw
$cargoSection = [regex]::Match($cargoText, '(?ms)^\[workspace\.package\][ \t]*\r?\n(?<body>.*?)(?=^\[|\z)')
if (-not $cargoSection.Success) { throw "Cargo workspace package section could not be read." }
$cargoMatch = [regex]::Match($cargoSection.Groups['body'].Value, '(?m)^version[ \t]*=[ \t]*"([^"]+)"[ \t]*$')
if (-not $cargoMatch.Success) { throw "Cargo workspace package version could not be read exactly." }
$versionSources.cargo = $cargoMatch.Groups[1].Value
foreach ($entry in $versionSources.GetEnumerator()) {
  if ([string]$entry.Value -cne $ExpectedVersion) {
    throw "Release versions are not synchronized: $($entry.Key) is $($entry.Value), expected $ExpectedVersion."
  }
}

$gitCommitResult = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $gitContext.GitExecutable -Arguments @('rev-parse', 'HEAD')
if ($gitCommitResult.ExitCode -ne 0) { throw "Unable to read the release source commit." }
$gitTreeResult = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $gitContext.GitExecutable -Arguments @('rev-parse', 'HEAD^{tree}')
if ($gitTreeResult.ExitCode -ne 0) { throw "Unable to read the release source tree." }
$gitOriginResult = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $gitContext.GitExecutable -Arguments @('config', '--get', 'remote.origin.url')
$repositoryMatch = [regex]::Match($cargoSection.Groups['body'].Value, '(?m)^repository[ \t]*=[ \t]*"([^"]+)"[ \t]*$')
Assert-PublicReleaseOrigin -OriginUrl $gitOriginResult.Stdout.Trim() -PublicRepository $repositoryMatch.Groups[1].Value
$gitStatusResult = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $gitContext.GitExecutable -Arguments @('status', '--porcelain=v1', '--untracked-files=all')
if ($gitStatusResult.ExitCode -ne 0) { throw "Unable to prove that the release source tree is clean." }
$gitCommit = $gitCommitResult.Stdout.Trim().ToLowerInvariant()
$gitTree = $gitTreeResult.Stdout.Trim().ToLowerInvariant()
$gitStatus = @($gitStatusResult.Stdout -split '\r?\n' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
if ($gitCommit -notmatch '^[0-9a-f]{40,64}$' -or $gitTree -notmatch '^[0-9a-f]{40,64}$') {
  throw "Release Git commit/tree identity is malformed."
}
Assert-CleanGitStatus -StatusLines $gitStatus

$assetNames = Get-ReleaseAssetNameMap -Version $ExpectedVersion
$sourceAssets = foreach ($entry in $assetNames.GetEnumerator()) {
  $sourcePath = Join-Path $nsisDir $entry.Key
  if (-not (Test-Path -LiteralPath $sourcePath -PathType Leaf)) {
    throw "Missing exact-version installer: $sourcePath"
  }
  $signatureStatus = [string](Get-AuthenticodeSignature -LiteralPath $sourcePath).Status
  Assert-SigningStatus -Status $signatureStatus -Decision $SigningDecision -Name $entry.Key
  [pscustomobject]@{
    sourceName = $entry.Key
    stagedName = $entry.Value
    sourcePath = $sourcePath
    bytes = (Get-Item -LiteralPath $sourcePath).Length
    sha256 = Get-Sha256 -Path $sourcePath
    authenticodeStatus = $signatureStatus
  }
}
$sourceAssets = @($sourceAssets | Sort-Object stagedName)

$evidenceRoot = [System.IO.Path]::GetFullPath($LifecycleEvidenceDir)
$allowedEvidenceRoot = [System.IO.Path]::GetFullPath((Join-Path $repoRoot ".local\acceptance\v$ExpectedVersion\sandbox-lifecycle"))
$allowedEvidencePrefix = $allowedEvidenceRoot.TrimEnd("\") + "\"
if (-not $evidenceRoot.StartsWith($allowedEvidencePrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
  throw "LifecycleEvidenceDir must stay under $allowedEvidenceRoot"
}
$lifecycleManifestPath = Join-Path $evidenceRoot "lifecycle-manifest.json"
if (-not (Test-Path -LiteralPath $lifecycleManifestPath -PathType Leaf)) {
  throw "Lifecycle manifest is missing: $lifecycleManifestPath"
}
$lifecycleManifestDocument = Read-ChecksumLockedJson `
  -Path $lifecycleManifestPath `
  -MaximumBytes 16777216 `
  -Label 'Lifecycle manifest'
$lifecycle = $lifecycleManifestDocument.Value
$recordedBaselineVersion = [string]$lifecycle.baselineVersion
if ($recordedBaselineVersion -notmatch '^\d+\.\d+\.\d+([-.][0-9A-Za-z.-]+)?$') {
  throw "Lifecycle manifest has no valid baseline version."
}
Assert-LifecycleManifestV3Contract `
  -Manifest $lifecycle `
  -BaselineVersion $recordedBaselineVersion `
  -CandidateVersion $ExpectedVersion `
  -ExpectedEvidenceId (Split-Path -Leaf $evidenceRoot)
$pwshPath = Join-Path $PSHOME "pwsh.exe"
if (-not (Test-Path -LiteralPath $pwshPath -PathType Leaf)) {
  throw "Checksum staging must run under PowerShell 7 so lifecycle evidence can be revalidated."
}
& $pwshPath -NoProfile -File (Join-Path $PSScriptRoot "sandbox-lifecycle.ps1") `
  -ValidateOnly `
  -EvidenceDir $evidenceRoot `
  -BaselineVersion $recordedBaselineVersion `
  -CandidateVersion $ExpectedVersion | Out-Null
if ($LASTEXITCODE -ne 0) {
  throw "Lifecycle evidence failed immediate validation; release staging was not created."
}
if ([string]$lifecycle.candidateVersion -cne $ExpectedVersion -or
    [string]$lifecycle.gitCommit -cne $gitCommit) {
  throw "Lifecycle evidence version/commit does not match the release source."
}
$provenance = $lifecycle.sourceProvenance
if ($null -eq $provenance -or [bool]$provenance.sourceTreeDirty -or
    [string]$provenance.gitCommit -cne $gitCommit -or
    [string]$provenance.gitTree -cne $gitTree -or
    [string]$provenance.candidateVersion -cne $ExpectedVersion) {
  throw "Lifecycle source provenance does not match the exact clean release source."
}
$localAsset = @($sourceAssets | Where-Object sourceName -eq "Code Hangar_$($ExpectedVersion)_x64-setup.exe")
$connectorAsset = @($sourceAssets | Where-Object sourceName -eq "Code Hangar AI Connector_$($ExpectedVersion)_x64-setup.exe")
if ($localAsset.Count -ne 1 -or $connectorAsset.Count -ne 1 -or
    $localAsset[0].sha256 -cne [string]$provenance.candidateLocalSha256 -or
    $connectorAsset[0].sha256 -cne [string]$provenance.candidateConnectorSha256) {
  throw "Final installer hashes do not match the artifacts exercised by the lifecycle run."
}
$lifecycleManifestSha256 = [string]$lifecycleManifestDocument.Sha256

# Close the validation-to-staging race before creating release-assets. Any
# source/artifact/evidence change leaves staging absent and requires a fresh run.
$finalCommitResult = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $gitContext.GitExecutable -Arguments @('rev-parse', 'HEAD')
$finalTreeResult = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $gitContext.GitExecutable -Arguments @('rev-parse', 'HEAD^{tree}')
$finalStatusResult = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $gitContext.GitExecutable -Arguments @('status', '--porcelain=v1', '--untracked-files=all')
$finalGitCommit = $finalCommitResult.Stdout.Trim().ToLowerInvariant()
$finalGitTree = $finalTreeResult.Stdout.Trim().ToLowerInvariant()
$finalGitStatus = @($finalStatusResult.Stdout -split '\r?\n' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
if ($finalCommitResult.ExitCode -ne 0 -or $finalTreeResult.ExitCode -ne 0 -or
    $finalStatusResult.ExitCode -ne 0 -or $finalGitStatus.Count -ne 0 -or
    $finalGitCommit -cne $gitCommit -or $finalGitTree -cne $gitTree) {
  throw "The release source changed while provenance was being validated."
}
foreach ($asset in $sourceAssets) {
  if ((Get-Sha256 -Path $asset.sourcePath) -cne $asset.sha256) {
    throw "Installer changed while provenance was being validated: $($asset.sourceName)"
  }
}
if ((Get-ChecksumStreamSha256 -Stream $lifecycleManifestDocument.Stream) -cne $lifecycleManifestSha256) {
  throw "Lifecycle manifest changed while release staging was being prepared."
}

Assert-NewStagingPath -Path $assetsDir
New-Item -ItemType Directory -Path $assetsDir | Out-Null

$releaseAssets = foreach ($asset in $sourceAssets) {
  $destinationPath = Join-Path $assetsDir $asset.stagedName
  Copy-Item -LiteralPath $asset.sourcePath -Destination $destinationPath
  $destinationHash = Get-Sha256 -Path $destinationPath
  if ($destinationHash -cne $asset.sha256) {
    throw "Release-asset copy hash mismatch: $($asset.stagedName)"
  }
  [pscustomobject]@{
    File = Get-Item -LiteralPath $destinationPath
    Hash = $destinationHash
    SourceName = $asset.sourceName
    SignatureStatus = $asset.authenticodeStatus
  }
}
$releaseAssets = @($releaseAssets | Sort-Object { $_.File.Name })
$lines = @($releaseAssets | ForEach-Object { "$($_.Hash)  $($_.File.Name)" })
$checksumsPath = Join-Path $assetsDir "SHA256SUMS"
# Plain line feeds, so `sha256sum -c` reads the file on every system.
[System.IO.File]::WriteAllText($checksumsPath, (($lines -join "`n") + "`n"), [System.Text.Encoding]::ASCII)

$manifest = [pscustomobject]@{
  schemaVersion = 4
  generatedAt = [System.DateTime]::UtcNow.ToString("yyyy-MM-dd'T'HH:mm:ss'Z'", [System.Globalization.CultureInfo]::InvariantCulture)
  version = $ExpectedVersion
  gitCommit = $gitCommit
  gitTree = $gitTree
  signingDecision = $SigningDecision
  assets = @($releaseAssets | ForEach-Object {
    [pscustomobject]@{
      name = $_.File.Name
      bytes = $_.File.Length
      sha256 = $_.Hash
      authenticodeStatus = $_.SignatureStatus
    }
  })
}
$manifestPath = Join-Path $assetsDir "RELEASE-MANIFEST.json"
[System.IO.File]::WriteAllText(
  $manifestPath,
  (($manifest | ConvertTo-Json -Depth 7).Replace("`r`n", "`n") + "`n"),
  [System.Text.UTF8Encoding]::new($false))

$expectedStagedNames = @($assetNames.Values) + @("SHA256SUMS", "RELEASE-MANIFEST.json")
$actualStagedEntries = @(Get-ChildItem -LiteralPath $assetsDir -Force)
if (@($actualStagedEntries | Where-Object { -not $_.PSIsContainer }).Count -ne $actualStagedEntries.Count) {
  throw "Release staging contains an unexpected directory."
}
Assert-ExactStringSet -Actual @($actualStagedEntries.Name) -Expected $expectedStagedNames -Label "Final release staging inventory"
$lifecycleManifestDocument.Stream.Dispose()

Write-Host "Wrote $checksumsPath"
$lines | ForEach-Object { Write-Host $_ }
Write-Host "Before publishing: commit $gitCommit must be in the public repository, because the manifest names it." -ForegroundColor Yellow
