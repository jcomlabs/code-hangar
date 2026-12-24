[CmdletBinding(DefaultParameterSetName = 'Build')]
param(
  [Parameter(Mandatory = $true, ParameterSetName = 'SelfTest')]
  [switch]$SelfTest,
  [Parameter(Mandatory = $true, ParameterSetName = 'Preflight')]
  [switch]$Preflight,
  [Parameter(Mandatory = $true, ParameterSetName = 'Build')]
  [string]$ValidationReceiptPath,
  [Parameter(Mandatory = $true, ParameterSetName = 'Build')]
  [string]$ExpectedValidationReceiptSha256,
  [Parameter(ParameterSetName = 'Build')]
  [string]$Label = ("d4-qa-{0}" -f (Get-Date -Format 'yyyyMMdd-HHmmss')),
  [Parameter(ParameterSetName = 'Build')]
  [string]$QaIdentifier,
  [Parameter(Mandatory = $true, ParameterSetName = 'Build')]
  [Parameter(Mandatory = $true, ParameterSetName = 'Preflight')]
  [string]$PublicBlobPath,
  [Parameter(Mandatory = $true, ParameterSetName = 'Build')]
  [Parameter(Mandatory = $true, ParameterSetName = 'Preflight')]
  [string]$PrivateKeyPath,
  [Parameter(Mandatory = $true, ParameterSetName = 'Build')]
  [Parameter(Mandatory = $true, ParameterSetName = 'Preflight')]
  [string]$CertificateThumbprint
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$script:D4Utf8NoBom = [System.Text.UTF8Encoding]::new($false)
$script:D4InheritedSensitiveMaterial = @()
$script:D4RepoRoot = [System.IO.Path]::GetFullPath((Split-Path -Parent $PSScriptRoot))

function Assert-D4Label {
  param([Parameter(Mandatory = $true)][string]$Value)
  if ($Value -cnotmatch '^[a-z0-9](?:[a-z0-9.-]{0,62}[a-z0-9])?$' -or
      $Value.Contains('..') -or
      $Value -match '^(?i:con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)') {
    throw "-Label must be 1-64 lowercase letters, digits, dots or hyphens and must not contain '..': '$Value'"
  }
}

function Assert-D4Identifier {
  param([Parameter(Mandatory = $true)][string]$Value)
  if ($Value.Length -gt 128 -or
      $Value -cnotmatch '^local\.codehangar\.qa-d4-[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?$' -or
      $Value.Contains('..')) {
    throw '-QaIdentifier must use the isolated local.codehangar.qa-d4-* namespace.'
  }
}

function Invoke-D4BuildStructuralSelfTest {
  $source = [System.IO.File]::ReadAllText($PSCommandPath)
  $tokens = $null
  $parseErrors = $null
  $ast = [System.Management.Automation.Language.Parser]::ParseInput(
    $source,
    [ref]$tokens,
    [ref]$parseErrors
  )
  if ($parseErrors.Count -ne 0) {
    throw "build-d4-qa-set.ps1 has $($parseErrors.Count) PowerShell parse error(s)."
  }
  $selfNames = @(
    'Invoke-D4BuildStructuralSelfTest',
    'Invoke-D4ProcessBehaviorSelfTest',
    'Invoke-D4ArtifactCustodyRegressionSelfTest',
    'Invoke-D4ValidationEvidenceRegressionSelfTest'
  )
  $selfDefinitions = @($ast.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -cin $selfNames
      }, $false))
  if ($selfDefinitions.Count -ne $selfNames.Count) { throw 'The D4 structural self-test boundaries are ambiguous.' }
  $implementation = $source
  foreach ($definition in @($selfDefinitions | Sort-Object { $_.Extent.StartOffset } -Descending)) {
    $extent = $definition.Extent
    $implementation = $implementation.Remove($extent.StartOffset, $extent.EndOffset - $extent.StartOffset)
  }
  $implementationTokens = $null
  $implementationErrors = $null
  $implementationAst = [System.Management.Automation.Language.Parser]::ParseInput(
    $implementation,
    [ref]$implementationTokens,
    [ref]$implementationErrors
  )
  if ($implementationErrors.Count -ne 0) { throw 'The D4 implementation-only structural view no longer parses.' }
  if ($source -notmatch '\[Parameter\(Mandatory = \$true, ParameterSetName = ''Build''\)\]\r?\n\s*\[string\]\$ExpectedValidationReceiptSha256') {
    throw 'The D4 build parameter set no longer rejects an omitted expected validation-receipt SHA-256.'
  }
  $verificationResultCalls = @($implementationAst.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.CommandAst] -and
        $node.GetCommandName() -ceq 'Assert-D4IndependentVerificationResult'
      }, $true))
  if ($verificationResultCalls.Count -ne 2) {
    throw 'The D4 builder must strictly validate exactly the pre-completion and final verifier results.'
  }

  foreach ($required in @(
      'codehangar/qa-validation-receipt/3',
      'companion_bindings',
      'toolTrustBoundary',
      'cargoAuditReportedDbCommit',
      'Get-D4CurrentValidationBindings',
      'Get-D4AdvisoryDbState',
      'codehangar/d4-qa-signing-basis/1',
      'qaInputs',
      'codehangar/d4-qa-post-signing/2',
      'codehangar/d4-qa-completion/1',
      'codehangar/d4-qa-completion-attestation/1',
      'Get-CodeHangarCleanSourceCommit',
      'Get-D4TrackedSnapshot',
      'Open-D4TrackedSnapshotReadLocks',
      'Enter-WorktreePackagingLock',
      'CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX',
      "'build', '--locked', '--offline', '-p', 'hangar-mutation'",
      "'ci', '--offline', '--ignore-scripts', '--no-audit', '--no-fund'",
      "`$tauriCli, 'build', '--no-bundle', '--no-sign', '--ci'",
      "'--features', 'mutation'",
      "'/fd', 'SHA256'",
      "'/sha1', `$CertificateThumbprint",
      'Assert-PostSigningArtifactMatchesReceipt',
      'new-release-identity-manifest.ps1',
      'Invoke-CodeHangarReleaseVerifier',
      'verify-d4-qa-set.ps1',
      "'-PreCompletion'",
      "'-PreFinalization'",
      'completionVerified',
      'FINALIZED.json',
      'final-verification.json',
      'codehangar/d4-qa-finalized/1',
      'validation-evidence',
      'Assert-D4ValidationEvidenceContent',
      'contentContract',
      'Get-D4SensitiveEnvironmentMaterial',
      'Assert-D4TextExcludesSensitiveMaterial',
      '$StartInfo.Environment.Clear()',
      'source-snapshot.json',
      'Launch-Code-Hangar-D4-QA.cmd',
      'D4-QUICK-TEST.md',
      'synthetic-d4-project',
      'empty-npmrc',
      'Zone.Identifier',
      'installer = $false',
      'timestamped = $false',
      'ConvertFrom-Json -DateKind String',
      '[System.IO.FileMode]::CreateNew',
      'CreateDirectoryW',
      'Copy-D4NewFile',
      'ExpectedValidationReceiptSha256',
      'Open-D4ValidationInputBundle',
      'Assert-D4ValidationInputCustodyState',
      'New-CodeHangarReleaseSourceSnapshot',
      'Complete-CodeHangarReleaseSourceDependencies',
      'Initialize-CodeHangarReleaseBuildInputCustody',
      'Set-ExactReleaseArtifactFromCustody',
      'ProducedFilesSchema',
      'Assert-D4PrivateKeyInput',
      'New-D4CompletionAttestation',
      'Assert-D4FinalState',
      'CodeHangarPackagingBoundedMemoryStream',
      'CreateKillOnClose',
      '$TimeoutSeconds = 3600',
      '$MaximumStdoutBytes = 32MB',
      '$MaximumStderrBytes = 32MB',
      'Invoke-D4FinalizingProcess'
    )) {
    if ($implementation.IndexOf($required, [System.StringComparison]::Ordinal) -lt 0) {
      throw "Structural self-test could not find required fragment: $required"
    }
  }
  foreach ($forbidden in @(
      ('Invoke-CodeHangar' + 'PrepareSigning'),
      ('Invoke-CodeHangar' + 'BundleSigned'),
      ('Remove' + '-Item'),
      ('Start' + '-Process')
    )) {
    if ($implementation.IndexOf($forbidden, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) {
      throw "The D4 QA builder contains a forbidden operation: $forbidden"
    }
  }
  foreach ($racyPrimitive in @(
      '[System.IO.File]::WriteAllText',
      '[System.IO.File]::WriteAllBytes',
      '[System.IO.Directory]::CreateDirectory',
      'Set-ExactReleaseArtifact -'
    )) {
    if ($implementation.IndexOf($racyPrimitive, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) {
      throw "The D4 QA builder reintroduced a non-exclusive output primitive: $racyPrimitive"
    }
  }
  if ($implementation -match '(?i)(?:^|[\s,])/(?:t|tr)(?:[\s,]|$)') {
    throw 'The D4 QA signing command must remain offline and must not request a timestamp.'
  }
  $boundedProcessCalls = @($implementationAst.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.CommandAst] -and
        $node.GetCommandName() -ceq 'Invoke-D4Process'
      }, $true))
  if ($boundedProcessCalls.Count -lt 8) {
    throw 'The D4 builder process-boundary coverage is incomplete.'
  }
  foreach ($call in $boundedProcessCalls) {
    $parameterNames = @($call.CommandElements | Where-Object {
        $_ -is [System.Management.Automation.Language.CommandParameterAst]
      } | ForEach-Object { $_.ParameterName })
    foreach ($requiredBound in @('TimeoutSeconds', 'MaximumStdoutBytes', 'MaximumStderrBytes')) {
      if ($parameterNames -cnotcontains $requiredBound) {
        throw "Every D4 external process must declare -$requiredBound explicitly (line $($call.Extent.StartLineNumber))."
      }
    }
  }
  $dynamicCommands = @($implementationAst.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.CommandAst] -and
        [string]::IsNullOrEmpty($node.GetCommandName())
      }, $true))
  $dynamicCommandText = @($dynamicCommands | ForEach-Object { $_.Extent.Text.Trim() })
  if ($dynamicCommands.Count -ne 7 -or
      @($dynamicCommandText | Where-Object { $_ -ceq ". (Join-Path `$PSScriptRoot 'packaging-common.ps1')" }).Count -ne 1 -or
      @($dynamicCommandText | Where-Object { $_.StartsWith('& $fileRecord', [System.StringComparison]::Ordinal) }).Count -ne 5 -or
      @($dynamicCommandText | Where-Object { $_.StartsWith('& $manifestScript', [System.StringComparison]::Ordinal) }).Count -ne 1) {
    throw 'The D4 builder contains an unreviewed direct invocation boundary.'
  }
  foreach ($overrideName in @(
      'Invoke-CodeHangarReleaseToolText',
      'Invoke-CodeHangarGit',
      'Get-CodeHangarHostTargetTriple',
      'Invoke-D4FrontendEditionCheck'
    )) {
    $overrideDefinitions = @($implementationAst.FindAll({
          param($node)
          $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
          $node.Name -ceq $overrideName
        }, $true))
    if ($overrideDefinitions.Count -ne 1) {
      throw "The D4 builder must define exactly one bounded $overrideName process boundary."
    }
  }
  $releaseVerifierDefinition = [string](Get-Command Invoke-CodeHangarReleaseVerifier -CommandType Function).Definition
  foreach ($requiredVerifierBound in @(
      'Invoke-CodeHangarBoundedChildProcess',
      '-TimeoutMilliseconds 30000',
      '-MaximumStdoutBytes 65536',
      '-MaximumStderrBytes 65536'
    )) {
    if ($releaseVerifierDefinition.IndexOf($requiredVerifierBound, [System.StringComparison]::Ordinal) -lt 0) {
      throw "The receipt-bound release verifier lost its finite process bound: $requiredVerifierBound"
    }
  }
  $cleanIndex = $implementation.IndexOf("Get-CodeHangarCleanSourceCommit -RepoRoot `$repoRoot -Label 'D4 QA source'", [System.StringComparison]::Ordinal)
  $outputIndex = $implementation.IndexOf('New-D4OutputDirectory -Path $outputRoot', [System.StringComparison]::Ordinal)
  $basisIndex = $implementation.IndexOf("Write-D4NewJson -Path `$basisPath", [System.StringComparison]::Ordinal)
  $signIndex = $implementation.IndexOf("Invoke-D4AuthenticodeSign -Path `$parentPath", [System.StringComparison]::Ordinal)
  $manifestIndex = $implementation.IndexOf("& `$manifestScript", [System.StringComparison]::Ordinal)
  $rustVerifyIndex = $implementation.IndexOf('Invoke-CodeHangarReleaseVerifier', [System.StringComparison]::Ordinal)
  $postIndex = $implementation.IndexOf("Write-D4NewJson -Path `$postReceiptPath", [System.StringComparison]::Ordinal)
  $independentIndex = $implementation.IndexOf('$independentRun = Invoke-D4Process', [System.StringComparison]::Ordinal)
  $preCompletionStateIndex = $implementation.IndexOf('$finalState = Assert-D4FinalState', [System.StringComparison]::Ordinal)
  $completionIndex = $implementation.IndexOf("Write-D4NewJson -Path `$completionPath", [System.StringComparison]::Ordinal)
  $finalVerificationIndex = $implementation.IndexOf("'-PreFinalization'", [System.StringComparison]::Ordinal)
  $savedFinalVerificationIndex = $implementation.IndexOf("Write-D4NewText -Path `$finalVerificationPath", [System.StringComparison]::Ordinal)
  $publishStateIndex = $implementation.IndexOf('$publishState = Assert-D4FinalState', [System.StringComparison]::Ordinal)
  $finalizedIndex = $implementation.IndexOf("Write-D4NewJson -Path `$finalizedPath", [System.StringComparison]::Ordinal)
  $sourceLockIndex = $implementation.IndexOf('$sourceReadLocks = @(Open-D4TrackedSnapshotReadLocks', [System.StringComparison]::Ordinal)
  $advisoryLockIndex = $implementation.IndexOf('$advisoryReadLocks = @(Open-D4TrackedSnapshotReadLocks', [System.StringComparison]::Ordinal)
  $advisoryUnlockIndex = $implementation.LastIndexOf('foreach ($advisoryLock in @($advisoryReadLocks))', [System.StringComparison]::Ordinal)
  $sourceUnlockIndex = $implementation.LastIndexOf('foreach ($sourceLock in @($sourceReadLocks))', [System.StringComparison]::Ordinal)
  if (@($cleanIndex, $outputIndex, $basisIndex, $signIndex, $manifestIndex, $rustVerifyIndex,
        $postIndex, $independentIndex, $preCompletionStateIndex, $completionIndex,
        $finalVerificationIndex, $savedFinalVerificationIndex, $publishStateIndex, $finalizedIndex, $sourceLockIndex,
        $advisoryLockIndex, $advisoryUnlockIndex, $sourceUnlockIndex) | Where-Object { $_ -lt 0 }) {
    throw 'The D4 QA custody-chain boundaries are incomplete.'
  }
  if (-not ($cleanIndex -lt $outputIndex -and $outputIndex -lt $basisIndex -and
      $basisIndex -lt $signIndex -and $signIndex -lt $manifestIndex -and
      $manifestIndex -lt $rustVerifyIndex -and $rustVerifyIndex -lt $postIndex -and
      $postIndex -lt $independentIndex -and $independentIndex -lt $preCompletionStateIndex -and
      $preCompletionStateIndex -lt $completionIndex -and $completionIndex -lt $finalVerificationIndex -and
      $finalVerificationIndex -lt $savedFinalVerificationIndex -and $savedFinalVerificationIndex -lt $publishStateIndex -and
      $publishStateIndex -lt $finalizedIndex -and $cleanIndex -lt $sourceLockIndex -and
      $sourceLockIndex -lt $advisoryLockIndex -and $advisoryLockIndex -lt $basisIndex -and
      $finalizedIndex -lt $advisoryUnlockIndex -and $advisoryUnlockIndex -lt $sourceUnlockIndex)) {
    throw 'The D4 QA custody-chain operations are out of order.'
  }

  Assert-D4Label -Value 'd4-qa-20261011-a'
  Assert-D4Identifier -Value 'local.codehangar.qa-d4-20261011-a'
  foreach ($badLabel in @('../escape', 'D4-UPPER', 'con', 'a..b')) {
    $rejected = $false
    try { Assert-D4Label -Value $badLabel } catch { $rejected = $true }
    if (-not $rejected) { throw "Unsafe D4 QA label was accepted: $badLabel" }
  }
  Write-Output 'PASS: D4 QA builder structural and naming self-tests; no Git, build, signing or private-key command ran.'
}

. (Join-Path $PSScriptRoot 'packaging-common.ps1')

function Initialize-D4NativeDirectoryApi {
  if ($null -ne ('CodeHangarD4NativeDirectory' -as [type])) { return }
  Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class CodeHangarD4NativeDirectory
{
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool CreateDirectoryW(string path, IntPtr securityAttributes);
}
'@
}

function New-D4ExclusiveDirectory {
  param([Parameter(Mandatory = $true)][string]$Path, [Parameter(Mandatory = $true)][string]$Label)
  $full = [System.IO.Path]::GetFullPath($Path)
  $parent = [System.IO.Path]::GetDirectoryName($full)
  Assert-FixedLocalPathChain -Path $parent -Label "$Label parent" -RequireExisting
  Initialize-D4NativeDirectoryApi
  if (-not [CodeHangarD4NativeDirectory]::CreateDirectoryW($full, [IntPtr]::Zero)) {
    $errorCode = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
    throw [System.ComponentModel.Win32Exception]::new(
      $errorCode,
      "$Label could not be created exclusively; no existing path will be reused: $full"
    )
  }
  Assert-FixedLocalPathChain -Path $full -Label $Label -RequireExisting
  $item = Get-Item -LiteralPath $full -Force
  if (-not $item.PSIsContainer -or (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "$Label is not a real, non-reparse directory: $full"
  }
  return $full
}

function Get-D4RelativePath {
  param([Parameter(Mandatory = $true)][string]$Base, [Parameter(Mandatory = $true)][string]$Path)
  return [System.IO.Path]::GetRelativePath(
    [System.IO.Path]::GetFullPath($Base),
    [System.IO.Path]::GetFullPath($Path)
  ).Replace('\', '/')
}

function Write-D4NewBytes {
  param([Parameter(Mandatory = $true)][string]$Path, [Parameter(Mandatory = $true)][byte[]]$Bytes)
  $full = [System.IO.Path]::GetFullPath($Path)
  Assert-FixedLocalPathChain -Path ([System.IO.Path]::GetDirectoryName($full)) -Label 'The D4 QA output parent' -RequireExisting
  $stream = [System.IO.FileStream]::new(
    $full,
    [System.IO.FileMode]::CreateNew,
    [System.IO.FileAccess]::Write,
    [System.IO.FileShare]::None
  )
  try {
    $stream.Write($Bytes, 0, $Bytes.Length)
    $stream.Flush($true)
  } finally {
    $stream.Dispose()
  }
}

function Write-D4NewText {
  param([Parameter(Mandatory = $true)][string]$Path, [Parameter(Mandatory = $true)][string]$Text)
  [byte[]]$bytes = $script:D4Utf8NoBom.GetBytes($Text)
  try { Write-D4NewBytes -Path $Path -Bytes $bytes } finally { [System.Array]::Clear($bytes, 0, $bytes.Length) }
}

function Write-D4NewJson {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)]$Value,
    [int]$Depth = 16,
    [switch]$Compress
  )
  $json = if ($Compress) { $Value | ConvertTo-Json -Depth $Depth -Compress } else { $Value | ConvertTo-Json -Depth $Depth }
  Write-D4NewText -Path $Path -Text ($json + "`n")
}

function New-D4OutputDirectory {
  param([Parameter(Mandatory = $true)][string]$Path)
  [void](New-D4ExclusiveDirectory -Path $Path -Label 'The D4 QA output directory')
}

function Copy-D4NewFile {
  [CmdletBinding(DefaultParameterSetName = 'Path')]
  param(
    [Parameter(Mandatory = $true, ParameterSetName = 'Path')][string]$SourcePath,
    [Parameter(Mandatory = $true, ParameterSetName = 'Custody')]$SourceCustody,
    [Parameter(Mandatory = $true, ParameterSetName = 'Custody')][string]$CustodyName,
    [Parameter(Mandatory = $true)][string]$DestinationPath,
    [Parameter(Mandatory = $true)][string]$Label,
    [Parameter(ParameterSetName = 'Path')][string]$ExpectedSha256,
    [switch]$RequirePe
  )
  if ($PSCmdlet.ParameterSetName -ceq 'Custody') {
    return Set-ExactReleaseArtifactFromCustody `
      -Custody $SourceCustody `
      -Name $CustodyName `
      -DestinationPath $DestinationPath `
      -Label $Label `
      -RequirePe:$RequirePe
  }
  $sourceFull = Assert-RegularReleaseFile -Path ([System.IO.Path]::GetFullPath($SourcePath)) -Label "$Label source" -RequirePe:$RequirePe
  $destinationFull = [System.IO.Path]::GetFullPath($DestinationPath)
  Assert-FixedLocalPathChain -Path ([System.IO.Path]::GetDirectoryName($destinationFull)) -Label "$Label destination parent" -RequireExisting
  $source = $null
  $destination = $null
  try {
    $source = [System.IO.FileStream]::new($sourceFull, 'Open', 'Read', 'Read')
    $sourceSha256 = (Get-LockedStreamSha256 -Stream $source).ToLowerInvariant()
    if (-not [string]::IsNullOrWhiteSpace($ExpectedSha256) -and
        $sourceSha256 -cne $ExpectedSha256.ToLowerInvariant()) {
      throw "$Label source does not match the expected SHA-256."
    }
    $destination = [System.IO.FileStream]::new(
      $destinationFull,
      [System.IO.FileMode]::CreateNew,
      [System.IO.FileAccess]::Write,
      [System.IO.FileShare]::None
    )
    $source.Position = 0
    $source.CopyTo($destination, 1048576)
    $destination.Flush($true)
  } finally {
    if ($null -ne $destination) { $destination.Dispose() }
    if ($null -ne $source) { $source.Dispose() }
  }
  $result = Get-D4StableFile -Path $destinationFull -Label $Label -RequirePe:$RequirePe
  if ($result.Sha256 -cne $sourceSha256) { throw "$Label changed bytes during its exclusive copy." }
  return $result
}

function Write-D4NewNamedStream {
  param(
    [Parameter(Mandatory = $true)][string]$BasePath,
    [Parameter(Mandatory = $true)][string]$StreamName,
    [Parameter(Mandatory = $true)][byte[]]$Bytes
  )
  if ($StreamName -cnotmatch '^[A-Za-z0-9._-]{1,64}$') { throw 'The synthetic named-stream name is unsafe.' }
  $base = Assert-RegularReleaseFile -Path ([System.IO.Path]::GetFullPath($BasePath)) -Label 'The synthetic download-mark file'
  $streamPath = $base + ':' + $StreamName
  $stream = [System.IO.FileStream]::new(
    $streamPath,
    [System.IO.FileMode]::CreateNew,
    [System.IO.FileAccess]::Write,
    [System.IO.FileShare]::None
  )
  try {
    $stream.Write($Bytes, 0, $Bytes.Length)
    $stream.Flush($true)
  } finally {
    $stream.Dispose()
  }
}

function Get-D4NamedStreamEvidence {
  param(
    [Parameter(Mandatory = $true)][string]$BasePath,
    [Parameter(Mandatory = $true)][string]$StreamName
  )
  $base = Assert-RegularReleaseFile -Path ([System.IO.Path]::GetFullPath($BasePath)) -Label 'The synthetic named-stream base file' -AllowedStreams @($StreamName)
  $stream = [System.IO.FileStream]::new($base + ':' + $StreamName, 'Open', 'Read', 'Read')
  try {
    $length = [long]$stream.Length
    $sha256 = (Get-LockedStreamSha256 -Stream $stream).ToLowerInvariant()
    return [pscustomobject]@{ StreamName = $StreamName; Length = $length; Sha256 = $sha256 }
  } finally {
    $stream.Dispose()
  }
}

function New-D4SyntheticProject {
  param([Parameter(Mandatory = $true)][string]$OutputRoot)
  $projectRoot = Join-Path $OutputRoot 'synthetic-d4-project'
  $targetParent = Join-Path $projectRoot 'd4-target'
  $fixtureRoot = Join-Path $targetParent 'd4-fixture'
  foreach ($directory in @($projectRoot, $targetParent, $fixtureRoot)) {
    [void](New-D4ExclusiveDirectory -Path $directory -Label 'A synthetic D4 project directory')
  }
  $packagePath = Join-Path $projectRoot 'package.json'
  $normalPath = Join-Path $fixtureRoot 'normal.txt'
  $readOnlyPath = Join-Path $fixtureRoot 'read-only.txt'
  $downloadPath = Join-Path $fixtureRoot 'download-mark.txt'
  Write-D4NewText -Path $packagePath -Text "{`n  `"name`": `"codehangar-d4-synthetic`",`n  `"private`": true,`n  `"version`": `"0.0.0`"`n}`n"
  Write-D4NewText -Path $normalPath -Text "Code Hangar D4 synthetic normal file.`r`n"
  Write-D4NewText -Path $readOnlyPath -Text "Code Hangar D4 synthetic read-only file.`r`n"
  Write-D4NewText -Path $downloadPath -Text "Code Hangar D4 synthetic download-mark file.`r`n"
  $readOnlyAttributes = [System.IO.File]::GetAttributes($readOnlyPath) -bor [System.IO.FileAttributes]::ReadOnly
  [System.IO.File]::SetAttributes($readOnlyPath, $readOnlyAttributes)
  [byte[]]$zoneBytes = $script:D4Utf8NoBom.GetBytes("[ZoneTransfer]`r`nZoneId=3`r`nHostUrl=https://synthetic.invalid/codehangar-d4`r`n")
  try { Write-D4NewNamedStream -BasePath $downloadPath -StreamName 'Zone.Identifier' -Bytes $zoneBytes } finally {
    [System.Array]::Clear($zoneBytes, 0, $zoneBytes.Length)
  }
  $package = Get-D4StableFile -Path $packagePath -Label 'The synthetic D4 project marker'
  $normal = Get-D4StableFile -Path $normalPath -Label 'The synthetic D4 normal file'
  $readOnly = Get-D4StableFile -Path $readOnlyPath -Label 'The synthetic D4 read-only file'
  # This fixture carries its Zone.Identifier on purpose; the stream is recorded just below.
  $download = Get-D4StableFile -Path $downloadPath -Label 'The synthetic D4 download-mark file' -AllowedStreams @('Zone.Identifier')
  $zone = Get-D4NamedStreamEvidence -BasePath $downloadPath -StreamName 'Zone.Identifier'
  return [ordered]@{
    root = 'synthetic-d4-project'
    cleanupCandidate = 'synthetic-d4-project/d4-target/d4-fixture'
    files = [ordered]@{
      projectMarker = [ordered]@{
        path = 'synthetic-d4-project/package.json'; bytes = $package.Length; sha256 = $package.Sha256
        attributes = [string][System.IO.File]::GetAttributes($packagePath)
      }
      normal = [ordered]@{
        path = 'synthetic-d4-project/d4-target/d4-fixture/normal.txt'; bytes = $normal.Length; sha256 = $normal.Sha256
        attributes = [string][System.IO.File]::GetAttributes($normalPath)
      }
      readOnly = [ordered]@{
        path = 'synthetic-d4-project/d4-target/d4-fixture/read-only.txt'; bytes = $readOnly.Length; sha256 = $readOnly.Sha256
        attributes = [string][System.IO.File]::GetAttributes($readOnlyPath); readOnly = $true
      }
      downloadMarked = [ordered]@{
        path = 'synthetic-d4-project/d4-target/d4-fixture/download-mark.txt'; bytes = $download.Length; sha256 = $download.Sha256
        attributes = [string][System.IO.File]::GetAttributes($downloadPath)
        zoneIdentifier = [ordered]@{ streamName = $zone.StreamName; bytes = $zone.Length; sha256 = $zone.Sha256; zoneId = 3 }
      }
    }
  }
}

function Get-D4StableFile {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$IncludeBytes,
    [switch]$RequirePe,
    [long]$MaximumBytes = [int]::MaxValue,
    [string[]]$AllowedStreams = @()
  )
  $full = Assert-RegularReleaseFile -Path ([System.IO.Path]::GetFullPath($Path)) -Label $Label -RequirePe:$RequirePe -AllowedStreams $AllowedStreams
  $stream = $null
  try {
    $stream = [System.IO.FileStream]::new($full, 'Open', 'Read', 'Read')
    $length = [long]$stream.Length
    if ($length -gt $MaximumBytes) { throw "$Label exceeds the $MaximumBytes-byte limit." }
    if ($IncludeBytes -and $length -gt [int]::MaxValue) { throw "$Label is too large to buffer safely." }
    [byte[]]$bytes = $null
    if ($IncludeBytes) {
      $bytes = [byte[]]::new([int]$length)
      $offset = 0
      while ($offset -lt $bytes.Length) {
        $read = $stream.Read($bytes, $offset, $bytes.Length - $offset)
        if ($read -eq 0) { throw "$Label ended while it was read." }
        $offset += $read
      }
      $sha256 = [System.Convert]::ToHexString(
        [System.Security.Cryptography.SHA256]::HashData($bytes)
      ).ToLowerInvariant()
    } else {
      $sha256 = (Get-LockedStreamSha256 -Stream $stream).ToLowerInvariant()
    }
    if ($stream.Length -ne $length) { throw "$Label changed while it was read." }
    return [pscustomobject]@{ Path = $full; Length = $length; Sha256 = $sha256; Bytes = $bytes }
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
  }
}

function Assert-D4UniqueJsonProperties {
  param([Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element, [Parameter(Mandatory = $true)][string]$Label)
  if ($Element.ValueKind -eq [System.Text.Json.JsonValueKind]::Object) {
    $seen = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    foreach ($property in $Element.EnumerateObject()) {
      if (-not $seen.Add($property.Name)) { throw "$Label contains duplicate JSON property '$($property.Name)'." }
      Assert-D4UniqueJsonProperties -Element $property.Value -Label "$Label.$($property.Name)"
    }
  } elseif ($Element.ValueKind -eq [System.Text.Json.JsonValueKind]::Array) {
    $index = 0
    foreach ($child in $Element.EnumerateArray()) {
      Assert-D4UniqueJsonProperties -Element $child -Label "$Label[$index]"
      $index += 1
    }
  }
}

function Assert-D4JsonPropertySet {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
    [Parameter(Mandatory = $true)][string[]]$Expected,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ($Element.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) { throw "$Label must be a JSON object." }
  [string[]]$actual = @($Element.EnumerateObject() | ForEach-Object Name)
  [System.Array]::Sort($actual, [System.StringComparer]::Ordinal)
  [string[]]$wanted = @($Expected)
  [System.Array]::Sort($wanted, [System.StringComparer]::Ordinal)
  if (($actual -join "`n") -cne ($wanted -join "`n")) {
    throw "$Label must contain exactly: $($wanted -join ', '). Actual: $($actual -join ', ')."
  }
}

function ConvertFrom-D4StrictJsonText {
  param(
    [Parameter(Mandatory = $true)][string]$Text,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ([string]::IsNullOrWhiteSpace($Text) -or $Text.Length -gt 262144) {
    throw "$Label must be non-empty JSON no larger than 256 KiB."
  }
  $document = $null
  try {
    $document = [System.Text.Json.JsonDocument]::Parse($Text)
    Assert-D4UniqueJsonProperties -Element $document.RootElement -Label $Label
    return ($Text | ConvertFrom-Json -DateKind String)
  } catch [System.Text.Json.JsonException] {
    throw "$Label is not strict JSON: $($_.Exception.Message)"
  } finally {
    if ($null -ne $document) { $document.Dispose() }
  }
}

function Assert-D4IndependentVerificationResult {
  param(
    [Parameter(Mandatory = $true)]$Result,
    [Parameter(Mandatory = $true)][string]$ExpectedMode,
    [Parameter(Mandatory = $true)][bool]$ExpectedCompletionVerified,
    [Parameter(Mandatory = $true)][string]$ReceiptSha256,
    [Parameter(Mandatory = $true)][string]$ReleaseId,
    [Parameter(Mandatory = $true)][string]$ManifestSha256,
    [Parameter(Mandatory = $true)][string]$ParentSha256,
    [Parameter(Mandatory = $true)][string]$HelperSha256,
    [Parameter(Mandatory = $true)][string]$VerifierSha256,
    [Parameter(Mandatory = $true)][string]$CertificateThumbprint,
    [Parameter(Mandatory = $true)][string]$Label
  )
  Assert-ExactObjectPropertyNames -Object $Result -Expected @(
    'schema', 'verifiedAtUtc', 'receiptSha256', 'releaseId', 'manifestSha256',
    'parentSha256', 'helperSha256', 'verifierSha256', 'certificateThumbprint',
    'authenticode', 'timestamped', 'mode', 'completionVerified'
  ) -Label $Label
  foreach ($name in @(
      'schema', 'verifiedAtUtc', 'receiptSha256', 'releaseId', 'manifestSha256',
      'parentSha256', 'helperSha256', 'verifierSha256', 'certificateThumbprint',
      'authenticode', 'mode'
    )) {
    if ($Result.$name -isnot [string]) { throw "$Label.$name must be a JSON string." }
  }
  $verifiedAt = [DateTimeOffset]::MinValue
  if (-not [DateTimeOffset]::TryParse(
      [string]$Result.verifiedAtUtc,
      [System.Globalization.CultureInfo]::InvariantCulture,
      [System.Globalization.DateTimeStyles]::RoundtripKind,
      [ref]$verifiedAt
    ) -or $verifiedAt.Offset -ne [TimeSpan]::Zero) {
    throw "$Label.verifiedAtUtc must be an ISO-8601 UTC timestamp."
  }
  if ($Result.timestamped -isnot [bool] -or [bool]$Result.timestamped -or
      $Result.completionVerified -isnot [bool] -or
      [bool]$Result.completionVerified -ne $ExpectedCompletionVerified -or
      [string]$Result.schema -cne 'codehangar/d4-qa-independent-verification/1' -or
      [string]$Result.receiptSha256 -cne $ReceiptSha256 -or
      [string]$Result.releaseId -cne $ReleaseId -or
      [string]$Result.manifestSha256 -cne $ManifestSha256 -or
      [string]$Result.parentSha256 -cne $ParentSha256 -or
      [string]$Result.helperSha256 -cne $HelperSha256 -or
      [string]$Result.verifierSha256 -cne $VerifierSha256 -or
      [string]$Result.certificateThumbprint -cne $CertificateThumbprint -or
      [string]$Result.authenticode -cne 'Valid' -or
      [string]$Result.mode -cne $ExpectedMode) {
    throw "$Label does not match the exact signed D4 QA set and completion mode."
  }
}

function Get-D4CompletionAttestationPayload {
  param(
    [Parameter(Mandatory = $true)]$Completion,
    [Parameter(Mandatory = $true)][string]$ValidationReceiptSha256
  )
  $text = @(
    'schema=codehangar/d4-qa-completion-attestation/1',
    "completion_schema=$([string]$Completion.schema)",
    "completed_at_utc=$([string]$Completion.completedAtUtc)",
    "label=$([string]$Completion.label)",
    "post_signing_receipt_sha256=$([string]$Completion.postSigningReceipt.sha256)",
    "independent_verification_sha256=$([string]$Completion.independentVerification.sha256)",
    "independent_verifier_log_sha256=$([string]$Completion.independentVerification.log.sha256)",
    "independent_mode=$([string]$Completion.independentVerification.mode)",
    "source_head=$([string]$Completion.source.head)",
    "source_tree=$([string]$Completion.source.tree)",
    "tracked_files_sha256=$([string]$Completion.source.trackedFilesSha256)",
    "release_id=$([string]$Completion.releaseId)",
    "certificate_thumbprint=$([string]$Completion.certificateThumbprint)",
    "toolchain_contract_sha256=$([string]$Completion.toolchainContractSha256)",
    "validation_receipt_sha256=$ValidationReceiptSha256",
    "qa_only=$(([bool]$Completion.qaOnly).ToString().ToLowerInvariant())",
    "installer=$(([bool]$Completion.installer).ToString().ToLowerInvariant())",
    "independent_passed=$(([bool]$Completion.independentVerification.passed).ToString().ToLowerInvariant())",
    "source_clean_after_independent_verification=$(([bool]$Completion.source.cleanAfterIndependentVerification).ToString().ToLowerInvariant())",
    "manual_test_performed=$(([bool]$Completion.manualTest.performed).ToString().ToLowerInvariant())",
    "synthetic_project_recorded=$(([bool]$Completion.manualTest.syntheticProjectRecorded).ToString().ToLowerInvariant())",
    "validation_receipt_revalidated=$(([bool]$Completion.validationReceiptRevalidated).ToString().ToLowerInvariant())",
    "release_inputs_revalidated=$(([bool]$Completion.releaseInputsRevalidated).ToString().ToLowerInvariant())",
    "artifacts_revalidated=$(([bool]$Completion.artifactsRevalidated).ToString().ToLowerInvariant())"
  ) -join "`n"
  return [System.Text.UTF8Encoding]::new($false).GetBytes($text + "`n")
}

function New-D4CompletionAttestation {
  param(
    [Parameter(Mandatory = $true)]$Completion,
    [Parameter(Mandatory = $true)][string]$ValidationReceiptSha256,
    [System.Security.Cryptography.X509Certificates.X509Certificate2]$Certificate,
    [System.Security.Cryptography.RSA]$PrivateKey,
    [Parameter(Mandatory = $true)][string]$CertificateThumbprint
  )
  $rsa = $PrivateKey
  $ownsRsa = $false
  if ($null -eq $rsa) {
    if ($null -eq $Certificate) { throw 'Completion attestation requires the retained RSA key or its certificate.' }
    $rsa = [System.Security.Cryptography.X509Certificates.RSACertificateExtensions]::GetRSAPrivateKey($Certificate)
    $ownsRsa = $true
  }
  if ($null -eq $rsa) { throw 'The authorized QA certificate does not expose an RSA private key for completion attestation.' }
  [byte[]]$payload = Get-D4CompletionAttestationPayload -Completion $Completion -ValidationReceiptSha256 $ValidationReceiptSha256
  [byte[]]$signature = $null
  try {
    $signature = $rsa.SignData(
      $payload,
      [System.Security.Cryptography.HashAlgorithmName]::SHA256,
      [System.Security.Cryptography.RSASignaturePadding]::Pss
    )
    return [ordered]@{
      schema = 'codehangar/d4-qa-completion-attestation/1'
      algorithm = 'RSA-PSS-SHA256'
      signerThumbprint = $CertificateThumbprint
      signatureHex = [System.Convert]::ToHexString($signature).ToLowerInvariant()
    }
  } finally {
    if ($null -ne $signature) { [System.Array]::Clear($signature, 0, $signature.Length) }
    [System.Array]::Clear($payload, 0, $payload.Length)
    if ($ownsRsa) { $rsa.Dispose() }
  }
}

function ConvertFrom-D4StrictUtf8Bytes {
  param(
    [Parameter(Mandatory = $true)][byte[]]$Bytes,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $text = [System.Text.UTF8Encoding]::new($false, $true).GetString($Bytes)
  if ($text.Length -gt 0 -and $text[0] -eq [char]0xFEFF) { $text = $text.Substring(1) }
  if ($text.IndexOf([char]0) -ge 0) { throw "$Label contains a NUL byte." }
  return $text
}

function Get-D4SensitiveEnvironmentMaterial {
  param([Parameter(Mandatory = $true)]$Environment)
  $materials = [System.Collections.Generic.List[object]]::new()
  foreach ($name in @($Environment.Keys)) {
    $nameText = [string]$name
    $isSensitive = $nameText -match '(?i)(^|[_:])(TOKEN|SECRET|PASSWORD|PASSWD|API_?KEY|PRIVATE_?KEY|ACCESS_?KEY|CREDENTIALS?|AUTH(?:ORIZATION|TOKEN)?|PAT)([_:]|$)' -or
      $nameText -match '(?i)^(?:GIT_|SSH_|NPM_CONFIG_)' -or
      $nameText -match '(?i)^(?:HTTP_PROXY|HTTPS_PROXY|ALL_PROXY|NO_PROXY|AZURE_CONFIG_DIR|DOCKER_CONFIG|KUBECONFIG|AWS_CONFIG_FILE|AWS_SHARED_CREDENTIALS_FILE|GOOGLE_APPLICATION_CREDENTIALS)$'
    if (-not $isSensitive) {
      continue
    }
    $value = [string]$Environment[$name]
    if ([string]::IsNullOrWhiteSpace($value)) { continue }
    $materials.Add([pscustomobject]@{ Name = $nameText; Value = $value })
  }
  return @($materials)
}

function Set-D4AllowedChildEnvironment {
  param(
    [Parameter(Mandatory = $true)][System.Diagnostics.ProcessStartInfo]$StartInfo,
    [Parameter(Mandatory = $true)][System.Collections.IDictionary]$AllowedEnvironment,
    [Parameter(Mandatory = $true)][string]$Label
  )

  if ($AllowedEnvironment.Count -eq 0) { throw "$Label requires a nonempty exact child-environment allowlist." }
  $StartInfo.Environment.Clear()
  $canonical = [System.Collections.Generic.List[string]]::new()
  foreach ($entry in @($AllowedEnvironment.GetEnumerator() | Sort-Object { ([string]$_.Key).ToUpperInvariant() })) {
    $name = [string]$entry.Key
    $value = [string]$entry.Value
    if ([string]::IsNullOrWhiteSpace($name) -or $name -match '[\x00-\x1f\x7f=]' -or $value -match '[\x00]') {
      throw "$Label contains an invalid child-environment allowlist entry."
    }
    $StartInfo.Environment[$name] = $value
    $canonical.Add("$($name.ToUpperInvariant())=$value")
  }
  foreach ($policy in ([ordered]@{
      CARGO_NET_OFFLINE = 'true'
      npm_config_offline = 'true'
      npm_config_audit = 'false'
      npm_config_fund = 'false'
    }).GetEnumerator()) {
    if (-not $StartInfo.Environment.ContainsKey([string]$policy.Key) -or
        -not [string]::Equals(
          [string]$StartInfo.Environment[[string]$policy.Key],
          [string]$policy.Value,
          [System.StringComparison]::Ordinal
        )) {
      throw "$Label is missing the exact offline child-environment policy for $([string]$policy.Key)."
    }
  }
  [byte[]]$payload = $script:D4Utf8NoBom.GetBytes(($canonical -join "`n") + "`n")
  try {
    return [System.Convert]::ToHexString(
      [System.Security.Cryptography.SHA256]::HashData($payload)
    ).ToLowerInvariant()
  } finally {
    [System.Array]::Clear($payload, 0, $payload.Length)
  }
}

function New-D4PolicyChildEnvironment {
  param(
    [Parameter(Mandatory = $true)][string]$ExecutablePath,
    [Parameter(Mandatory = $true)][string]$WorkingDirectory
  )

  $environment = [System.Collections.Generic.Dictionary[string,string]]::new([System.StringComparer]::OrdinalIgnoreCase)
  if ($null -ne $script:CodeHangarReleaseBuildInputCustody -and
      $null -ne $script:CodeHangarReleaseBuildInputCustody.BoundEnvironment) {
    foreach ($entry in $script:CodeHangarReleaseBuildInputCustody.BoundEnvironment.GetEnumerator()) {
      $environment[[string]$entry.Key] = [string]$entry.Value
    }
  } else {
    $systemRoot = [System.Environment]::GetEnvironmentVariable('SystemRoot', 'Process')
    if ([string]::IsNullOrWhiteSpace($systemRoot)) { throw 'The explicit D4 child-environment policy could not resolve SystemRoot.' }
    $systemRoot = [System.IO.Path]::GetFullPath($systemRoot).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
    $temporaryDirectory = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath()).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
    foreach ($directory in @($systemRoot, $temporaryDirectory, [System.IO.Path]::GetFullPath($WorkingDirectory))) {
      if (-not (Test-Path -LiteralPath $directory -PathType Container)) {
        throw "The explicit D4 child-environment directory does not exist: $directory"
      }
    }
    $pathEntries = [System.Collections.Generic.List[string]]::new()
    $seen = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    foreach ($candidate in @(
        [System.IO.Path]::GetDirectoryName([System.IO.Path]::GetFullPath($ExecutablePath)),
        (Join-Path $systemRoot 'System32'),
        $systemRoot
      )) {
      $full = [System.IO.Path]::GetFullPath([string]$candidate).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
      if (-not (Test-Path -LiteralPath $full -PathType Container)) {
        throw "The explicit D4 child PATH directory does not exist: $full"
      }
      if ($seen.Add($full)) { $pathEntries.Add($full) }
    }
    foreach ($entry in ([ordered]@{
        SystemRoot = $systemRoot
        WINDIR = $systemRoot
        TEMP = $temporaryDirectory
        TMP = $temporaryDirectory
        COMSPEC = [System.IO.Path]::GetFullPath((Join-Path $systemRoot 'System32\cmd.exe'))
        PATHEXT = '.COM;.EXE;.BAT;.CMD'
        PATH = $pathEntries -join [System.IO.Path]::PathSeparator
        CARGO_NET_OFFLINE = 'true'
        npm_config_offline = 'true'
        npm_config_audit = 'false'
        npm_config_fund = 'false'
        NO_COLOR = '1'
        DOTNET_CLI_TELEMETRY_OPTOUT = '1'
        POWERSHELL_TELEMETRY_OPTOUT = '1'
      }).GetEnumerator()) {
      $environment[[string]$entry.Key] = [string]$entry.Value
    }
  }
  $releaseRoot = [System.Environment]::GetEnvironmentVariable(
    'CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX',
    'Process'
  )
  if (-not [string]::IsNullOrWhiteSpace($releaseRoot)) {
    $environment['CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX'] = $releaseRoot
  }
  return $environment
}

function Suspend-D4SensitiveEnvironment {
  $materials = @(Get-D4SensitiveEnvironmentMaterial -Environment ([System.Environment]::GetEnvironmentVariables()))
  foreach ($material in $materials) {
    [System.Environment]::SetEnvironmentVariable([string]$material.Name, $null, 'Process')
  }
  return $materials
}

function Restore-D4SensitiveEnvironment {
  param([AllowEmptyCollection()][object[]]$Materials = @())
  foreach ($material in @($Materials)) {
    [System.Environment]::SetEnvironmentVariable([string]$material.Name, [string]$material.Value, 'Process')
  }
}

function Assert-D4TextExcludesSensitiveMaterial {
  param(
    [AllowEmptyString()][string]$Text,
    [Parameter(Mandatory = $true)][string]$Label,
    [AllowEmptyCollection()][object[]]$SensitiveMaterial = @()
  )
  if ($Text -match '(?i)-----BEGIN (?:RSA |EC |OPENSSH |ENCRYPTED )?PRIVATE KEY-----') {
    throw "$Label contains private-key PEM material and cannot be retained."
  }
  foreach ($material in @($SensitiveMaterial)) {
    if ($material.Value.Length -ge 6 -and
        $Text.IndexOf([string]$material.Value, [System.StringComparison]::Ordinal) -ge 0) {
      throw "$Label contains inherited sensitive environment material and cannot be retained."
    }
  }
}

function Protect-D4ProcessText {
  param(
    [AllowEmptyString()][string]$Text,
    [AllowEmptyCollection()][object[]]$SensitiveMaterial = @()
  )
  $protected = [string]$Text
  foreach ($material in @($SensitiveMaterial | Sort-Object { $_.Value.Length } -Descending)) {
    if ($material.Value.Length -ge 6 -and
        $protected.IndexOf([string]$material.Value, [System.StringComparison]::Ordinal) -ge 0) {
      $protected = $protected.Replace([string]$material.Value, '[REDACTED]')
    }
  }
  return $protected
}

function Assert-D4ValidationBindingHeader {
  param(
    [Parameter(Mandatory = $true)][string]$Text,
    [Parameter(Mandatory = $true)]$Binding,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $lines = @(
    "QA validation source HEAD: $($Binding.sourceHead)",
    "QA validation source tree: $($Binding.sourceTree)",
    "QA validation source branch: $($Binding.sourceBranch)",
    "QA validation tracked source SHA-256: $($Binding.trackedFilesSha256)",
    "QA validation source commit blob inventory SHA-256: $($Binding.sourceCommitBlobInventorySha256)",
    "QA validation source Git object format: $($Binding.sourceGitObjectFormat)",
    "QA validation package-lock.json SHA-256: $($Binding.packageLockSha256)",
    "QA validation Cargo.lock SHA-256: $($Binding.cargoLockSha256)",
    "QA validation release toolchain SHA-256: $($Binding.toolchainContractSha256)",
    "QA validation pwsh SHA-256: $($Binding.pwshSha256)",
    "QA validation npm CLI SHA-256: $($Binding.npmCliSha256)",
    "QA validation cargo-audit SHA-256: $($Binding.cargoAuditExecutableSha256)",
    "QA validation runtime closure SHA-256: $($Binding.runtimeClosureSha256)",
    "QA validation runtime closure files: $($Binding.runtimeClosureFileCount)",
    "QA validation npm runtime closure SHA-256: $($Binding.npmRuntimeClosureSha256)",
    "QA validation npm runtime files: $($Binding.npmRuntimeFileCount)",
    "QA validation build-input contract SHA-256: $($Binding.buildInputContractSha256)",
    "QA validation dependency tree SHA-256: $($Binding.dependencyTreeSha256)",
    "QA validation dependency files: $($Binding.dependencyFileCount)",
    "QA validation cargo advisory DB HEAD: $($Binding.cargoAdvisoryDbHead)",
    "QA validation cargo advisory DB tree: $($Binding.cargoAdvisoryDbTree)",
    "QA validation cargo advisory DB tracked SHA-256: $($Binding.cargoAdvisoryDbTrackedFilesSha256)",
    "QA validation cargo advisory DB commit blob inventory SHA-256: $($Binding.cargoAdvisoryDbCommitBlobInventorySha256)",
    "QA validation cargo advisory DB Git object format: $($Binding.cargoAdvisoryDbGitObjectFormat)",
    "QA validation cargo advisory DB read locks: $($Binding.cargoAdvisoryDbReadLockCount)/$($Binding.cargoAdvisoryDbTrackedFileCount)",
    "QA validation WebView2 installer SHA-256: $($Binding.webView2InstallerSha256)",
    "QA validation tracked source read locks: $($Binding.readLockCount)/$($Binding.trackedFileCount)"
  )
  $campaignMarker = 'Code Hangar canonical QA validation campaign'
  $observed = [regex]::Matches($Text, '(?m)^QA validation [^\n]*$')
  $exactHeader = $campaignMarker + "`n" + ($lines -join "`n") + "`n"
  if ($observed.Count -ne $lines.Count -or
      [regex]::Matches($Text, "(?m)^$([regex]::Escape($campaignMarker))`$").Count -ne 1 -or
      -not $Text.StartsWith($exactHeader, [System.StringComparison]::Ordinal)) {
    throw "$Label does not contain exactly the complete QA validation binding header."
  }
  foreach ($line in $lines) {
    if ([regex]::Matches($Text, "(?m)^$([regex]::Escape($line))`$").Count -ne 1) {
      throw "$Label does not contain exactly one source/tool/input binding line: $line"
    }
  }
}

function Assert-D4ValidationEvidenceContent {
  param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('localCi', 'connectorBuild', 'npmAuditVulnerabilities', 'cargoAuditVulnerabilities')]
    [string]$Name,
    [Parameter(Mandatory = $true)][byte[]]$Bytes,
    [Parameter(Mandatory = $true)]$Binding
  )

  $label = "The QA validation evidence for $Name"
  if ($Bytes.Length -eq 0) { throw "$label is empty." }
  $text = ConvertFrom-D4StrictUtf8Bytes -Bytes $Bytes -Label $label
  $sensitiveMaterial = @($script:D4InheritedSensitiveMaterial) +
    @(Get-D4SensitiveEnvironmentMaterial -Environment ([System.Environment]::GetEnvironmentVariables()))
  Assert-D4TextExcludesSensitiveMaterial -Text $text -Label $label -SensitiveMaterial $sensitiveMaterial
  if ($Name -in @('localCi', 'connectorBuild')) {
    $plain = [regex]::Replace($text, "`e\[[0-?]*[ -/]*[@-~]", '')
    $normalized = $plain.Replace("`r`n", "`n").Replace("`r", "`n")
    Assert-D4ValidationBindingHeader -Text $normalized -Binding $Binding -Label $label
    $terminal = $normalized.TrimEnd()
    if ($Name -eq 'localCi') {
      $localPreflight = [regex]::Matches($normalized, '(?m)^Local packaging preflight passed\. No build or packaging command was run\.$')
      $connectorPreflight = [regex]::Matches($normalized, '(?m)^Connector packaging preflight passed\. No build or packaging command was run\.$')
      $measure = [regex]::Matches($normalized, '(?m)^Perf baseline written to \.local/perf-baseline\.json with SHA-256 (?<sha>[0-9a-f]{64}) for source (?<head>(?:[0-9a-f]{40}|[0-9a-f]{64})) / tree (?<tree>(?:[0-9a-f]{40}|[0-9a-f]{64})) \((?<steps>[1-9][0-9]*) steps, (?<total>[1-9][0-9]*) ms total\)\.$')
      $gate = [regex]::Matches($normalized, '(?m)^Perf gate passed against baseline SHA-256 (?<sha>[0-9a-f]{64}), source (?<head>(?:[0-9a-f]{40}|[0-9a-f]{64})) / tree (?<tree>(?:[0-9a-f]{40}|[0-9a-f]{64})): no step exceeded both 2x and \+5000 ms; total [1-9][0-9]* ms vs baseline [1-9][0-9]* ms \(limit [1-9][0-9]* ms\)\.$')
      $passes = [regex]::Matches($normalized, '(?m)^Local CI passed\.$')
      if ($localPreflight.Count -ne 1 -or $connectorPreflight.Count -ne 2 -or
          $measure.Count -ne 1 -or $gate.Count -ne 1 -or $passes.Count -ne 2 -or
          -not $terminal.EndsWith('Local CI passed.', [System.StringComparison]::Ordinal)) {
        throw 'The local-CI evidence must contain one Local preflight, one Measure pass and one current-source PerfGate pass.'
      }
      if (-not ($localPreflight[0].Index -lt $connectorPreflight[0].Index -and
                $connectorPreflight[0].Index -lt $measure[0].Index -and
                $measure[0].Index -lt $passes[0].Index -and
                $passes[0].Index -lt $connectorPreflight[1].Index -and
                $connectorPreflight[1].Index -lt $gate[0].Index -and
                $gate[0].Index -lt $passes[1].Index) -or
          $measure[0].Groups['sha'].Value -cne $gate[0].Groups['sha'].Value -or
          $measure[0].Groups['head'].Value -cne [string]$Binding.sourceHead -or
          $measure[0].Groups['tree'].Value -cne [string]$Binding.sourceTree -or
          $gate[0].Groups['head'].Value -cne [string]$Binding.sourceHead -or
          $gate[0].Groups['tree'].Value -cne [string]$Binding.sourceTree -or
          $normalized.Contains('Perf gate FAILED - gross regression vs baseline:', [System.StringComparison]::Ordinal)) {
        throw 'The local-CI Measure and PerfGate evidence is stale, reordered, or bound to another source/baseline.'
      }
      return [pscustomobject]@{ Contract = 'local-ci-measure-perfgate-source-bound/3'; AdvisoryDatabaseCommit = $null }
    }
    if ($terminal -cnotmatch 'Connector frontend capability check passed \([1-9][0-9]* text assets\)\.$') {
      throw 'The Connector-build evidence does not end with its exact capability-check marker.'
    }
    return [pscustomobject]@{ Contract = 'connector-capability-source-bound/2'; AdvisoryDatabaseCommit = $null }
  }

  $document = $null
  try {
    $document = [System.Text.Json.JsonDocument]::Parse($text)
    $root = $document.RootElement
    Assert-D4UniqueJsonProperties -Element $root -Label $label
    if ($root.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) { throw "$label must be a JSON object." }
    if ($Name -eq 'npmAuditVulnerabilities') {
      $auditVersion = $root.GetProperty('auditReportVersion')
      $rootVulnerabilities = $root.GetProperty('vulnerabilities')
      $counts = $root.GetProperty('metadata').GetProperty('vulnerabilities')
      [long]$auditVersionValue = 0
      if ($auditVersion.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
          -not $auditVersion.TryGetInt64([ref]$auditVersionValue) -or $auditVersionValue -lt 1 -or
          $rootVulnerabilities.ValueKind -ne [System.Text.Json.JsonValueKind]::Object -or
          @($rootVulnerabilities.EnumerateObject()).Count -ne 0) {
        throw 'The npm-audit evidence is not a raw zero-vulnerability JSON report.'
      }
      Assert-D4JsonPropertySet -Element $counts -Expected @('info', 'low', 'moderate', 'high', 'critical', 'total') -Label 'npm audit vulnerability counts'
      foreach ($severity in @('info', 'low', 'moderate', 'high', 'critical', 'total')) {
        [long]$count = -1
        $value = $counts.GetProperty($severity)
        if ($value.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
            -not $value.TryGetInt64([ref]$count) -or $count -ne 0) {
          throw "The npm-audit evidence reports a nonzero or invalid '$severity' count."
        }
      }
      return [pscustomobject]@{ Contract = 'npm-audit-zero-raw-json-lock-bound/2'; AdvisoryDatabaseCommit = $null }
    }

    $database = $root.GetProperty('database')
    $vulnerabilities = $root.GetProperty('vulnerabilities')
    Assert-D4JsonPropertySet -Element $vulnerabilities -Expected @('found', 'count', 'list') -Label 'cargo audit vulnerabilities'
    [long]$cargoCount = -1
    $found = $vulnerabilities.GetProperty('found')
    $countElement = $vulnerabilities.GetProperty('count')
    $list = $vulnerabilities.GetProperty('list')
    $databaseCommit = $database.GetProperty('last-commit')
    if ($found.ValueKind -ne [System.Text.Json.JsonValueKind]::False -or
        $countElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $countElement.TryGetInt64([ref]$cargoCount) -or $cargoCount -ne 0 -or
        $list.ValueKind -ne [System.Text.Json.JsonValueKind]::Array -or $list.GetArrayLength() -ne 0 -or
        ($databaseCommit.ValueKind -ne [System.Text.Json.JsonValueKind]::Null -and
         ($databaseCommit.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
          $databaseCommit.GetString() -cnotmatch '^[0-9a-f]{40}$' -or
          $databaseCommit.GetString() -cne [string]$Binding.cargoAdvisoryDbHead))) {
      throw 'The cargo-audit evidence is not a raw zero-vulnerability report for the bound advisory database.'
    }
    return [pscustomobject]@{
      Contract = 'cargo-audit-zero-raw-json-lock-db-bound/2'
      AdvisoryDatabaseCommit = if ($databaseCommit.ValueKind -eq [System.Text.Json.JsonValueKind]::Null) { $null } else { $databaseCommit.GetString() }
    }
  } catch [System.Text.Json.JsonException] {
    throw "$label is not strict JSON: $($_.Exception.Message)"
  } finally {
    if ($null -ne $document) { $document.Dispose() }
  }
}

function Read-D4ValidationReceipt {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)]$ExpectedBindings
  )
  $expectedBindingProperties = @(
    'sourceHead', 'sourceTree', 'sourceBranch', 'trackedFilesSha256',
    'sourceCommitBlobInventorySha256', 'sourceGitObjectFormat', 'trackedFileCount',
    'readLockCount', 'packageLockSha256', 'cargoLockSha256', 'toolchainContractSha256',
    'pwshSha256', 'npmCliSha256', 'cargoAuditExecutableSha256', 'cargoAdvisoryDbHead',
    'cargoAdvisoryDbTree', 'cargoAdvisoryDbTrackedFilesSha256',
    'cargoAdvisoryDbCommitBlobInventorySha256', 'cargoAdvisoryDbGitObjectFormat',
    'cargoAdvisoryDbTrackedFileCount',
    'cargoAdvisoryDbReadLockCount', 'webView2InstallerSha256'
  )
  Assert-ExactObjectPropertyNames -Object $ExpectedBindings -Expected $expectedBindingProperties `
    -Label 'The expected QA validation companion bindings'
  $receipt = Get-D4StableFile -Path $Path -Label 'The QA validation receipt' -IncludeBytes
  if ($receipt.Length -lt 2 -or $receipt.Length -gt 64KB) {
    throw 'The QA validation receipt must contain 2 bytes through 64 KiB.'
  }
  $document = $null
  $succeeded = $false
  try {
    if ($receipt.Bytes.Length -ge 3 -and $receipt.Bytes[0] -eq 0xEF -and
        $receipt.Bytes[1] -eq 0xBB -and $receipt.Bytes[2] -eq 0xBF) {
      throw 'The QA validation receipt must be strict UTF-8 without a byte-order mark.'
    }
    $json = [System.Text.UTF8Encoding]::new($false, $true).GetString($receipt.Bytes)
    $document = [System.Text.Json.JsonDocument]::Parse($json)
    $root = $document.RootElement
    Assert-D4UniqueJsonProperties -Element $root -Label 'The QA validation receipt'
    Assert-D4JsonPropertySet -Element $root -Expected @('schema', 'sourceHead', 'sourceTree', 'companion_bindings', 'results', 'evidence') -Label 'The QA validation receipt'
    $results = $root.GetProperty('results')
    $evidenceObject = $root.GetProperty('evidence')
    $bindings = $root.GetProperty('companion_bindings')
    $names = @('localCi', 'connectorBuild', 'npmAuditVulnerabilities', 'cargoAuditVulnerabilities')
    Assert-D4JsonPropertySet -Element $results -Expected $names -Label 'The QA validation receipt results'
    Assert-D4JsonPropertySet -Element $evidenceObject -Expected $names -Label 'The QA validation receipt evidence'
    Assert-D4JsonPropertySet -Element $bindings -Expected @(
      'sourceHead', 'sourceTree', 'sourceBranch', 'trackedFilesSha256',
      'sourceCommitBlobInventorySha256', 'sourceGitObjectFormat', 'trackedFileCount',
      'readLockCount', 'readLocksHeldThroughout', 'sourceSnapshotMode',
      'sourceWorktreeRemovedBeforeReceiptPublication', 'packageLockSha256', 'cargoLockSha256',
      'toolchainContractSha256', 'pwshSha256', 'npmCliSha256', 'cargoAuditExecutableSha256',
      'toolTrustBoundary', 'runtimeClosureSha256', 'runtimeClosureFileCount',
      'npmRuntimeClosureSha256', 'npmRuntimeFileCount',
      'toolCustodyHeldThroughReceiptPublication', 'buildInputContractSha256',
      'dependencyTreeSha256', 'dependencyFileCount', 'buildInputs',
      'cargoAdvisoryDbHead', 'cargoAdvisoryDbTree',
      'cargoAdvisoryDbTrackedFilesSha256', 'cargoAdvisoryDbCommitBlobInventorySha256',
      'cargoAdvisoryDbGitObjectFormat', 'cargoAdvisoryDbTrackedFileCount',
      'cargoAdvisoryDbReadLockCount', 'cargoAdvisoryDbReadLocksHeldThroughout',
      'cargoAdvisoryDbSnapshotMode', 'cargoAdvisoryDbWorktreeRemovedBeforeReceiptPublication',
      'cargoAuditReportedDbCommit', 'webView2InstallerSha256', 'npmAuditNetworkMode',
      'cargoAuditNetworkMode', 'networkEnforcement', 'evidence'
    ) -Label 'The QA validation receipt companion_bindings'
    $schema = $root.GetProperty('schema')
    $sourceHead = $root.GetProperty('sourceHead')
    $sourceTree = $root.GetProperty('sourceTree')
    $localCi = $results.GetProperty('localCi')
    $connectorBuild = $results.GetProperty('connectorBuild')
    $npmAuditElement = $results.GetProperty('npmAuditVulnerabilities')
    $cargoAuditElement = $results.GetProperty('cargoAuditVulnerabilities')
    if ($schema.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $schema.GetString() -cne 'codehangar/qa-validation-receipt/3' -or
        $sourceHead.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $sourceHead.GetString() -cne [string]$ExpectedBindings.sourceHead -or
        $sourceTree.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $sourceTree.GetString() -cne [string]$ExpectedBindings.sourceTree -or
        $localCi.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $localCi.GetString() -cne 'passed' -or
        $connectorBuild.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $connectorBuild.GetString() -cne 'passed') {
      throw 'The QA validation receipt is not a passing receipt for the current HEAD and tree.'
    }
    [long]$npmAudit = -1
    [long]$cargoAudit = -1
    if ($npmAuditElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $npmAuditElement.TryGetInt64([ref]$npmAudit) -or $npmAudit -ne 0 -or
        $cargoAuditElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $cargoAuditElement.TryGetInt64([ref]$cargoAudit) -or $cargoAudit -ne 0) {
      throw 'The QA validation receipt must contain numeric zero vulnerability counts.'
    }

    $bindingStringNames = @(
      'sourceHead', 'sourceTree', 'sourceBranch', 'trackedFilesSha256', 'packageLockSha256',
      'cargoLockSha256', 'toolchainContractSha256', 'pwshSha256', 'npmCliSha256',
      'cargoAuditExecutableSha256', 'cargoAdvisoryDbHead', 'cargoAdvisoryDbTree',
      'cargoAdvisoryDbTrackedFilesSha256', 'webView2InstallerSha256'
    )
    foreach ($name in $bindingStringNames) {
      $element = $bindings.GetProperty($name)
      if ($element.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
          $element.GetString() -cne [string]$ExpectedBindings.$name) {
        throw "The QA validation companion binding '$name' is stale or has the wrong JSON type."
      }
    }
    foreach ($name in @(
        'trackedFilesSha256', 'packageLockSha256', 'cargoLockSha256', 'toolchainContractSha256',
        'pwshSha256', 'npmCliSha256', 'cargoAuditExecutableSha256',
        'cargoAdvisoryDbTrackedFilesSha256', 'webView2InstallerSha256'
      )) {
      if ($bindings.GetProperty($name).GetString() -cnotmatch '^[0-9a-f]{64}$') {
        throw "The QA validation companion binding '$name' is not an exact lowercase SHA-256."
      }
    }
    $additionalHashNames = @(
      'sourceCommitBlobInventorySha256', 'runtimeClosureSha256', 'npmRuntimeClosureSha256',
      'buildInputContractSha256', 'dependencyTreeSha256',
      'cargoAdvisoryDbCommitBlobInventorySha256'
    )
    $additionalHashes = [ordered]@{}
    foreach ($name in $additionalHashNames) {
      $element = $bindings.GetProperty($name)
      if ($element.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
          $element.GetString() -cnotmatch '^[0-9a-f]{64}$') {
        throw "The QA validation companion binding '$name' is not an exact lowercase SHA-256."
      }
      $additionalHashes[$name] = $element.GetString()
    }
    foreach ($name in @('sourceCommitBlobInventorySha256', 'cargoAdvisoryDbCommitBlobInventorySha256')) {
      if ([string]$additionalHashes[$name] -cne [string]$ExpectedBindings.$name) {
        throw "The QA validation companion binding '$name' does not match the current Git commit blob inventory."
      }
    }
    foreach ($name in @('sourceHead', 'sourceTree')) {
      if ($bindings.GetProperty($name).GetString() -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$') {
        throw "The QA validation companion binding '$name' is not an exact lowercase Git object ID."
      }
    }
    $sourceBranch = $bindings.GetProperty('sourceBranch').GetString()
    if ([string]::IsNullOrWhiteSpace($sourceBranch) -or $sourceBranch.Length -gt 256 -or
        $sourceBranch -match '[\x00-\x1f\x7f]') {
      throw 'The QA validation companion binding sourceBranch is invalid.'
    }
    foreach ($name in @('cargoAdvisoryDbHead', 'cargoAdvisoryDbTree')) {
      if ($bindings.GetProperty($name).GetString() -cnotmatch '^[0-9a-f]{40}$') {
        throw "The QA validation companion binding '$name' is not an exact lowercase advisory Git object ID."
      }
    }
    if ($bindings.GetProperty('sourceHead').GetString() -cne $sourceHead.GetString() -or
        $bindings.GetProperty('sourceTree').GetString() -cne $sourceTree.GetString()) {
      throw 'The QA validation receipt root source does not match companion_bindings.'
    }

    $bindingCountNames = @(
      'trackedFileCount', 'readLockCount', 'cargoAdvisoryDbTrackedFileCount', 'cargoAdvisoryDbReadLockCount'
    )
    $bindingCounts = [ordered]@{}
    foreach ($name in $bindingCountNames) {
      [long]$value = -1
      $element = $bindings.GetProperty($name)
      if ($element.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
          -not $element.TryGetInt64([ref]$value) -or $value -le 0 -or
          $value -ne [long]$ExpectedBindings.$name) {
        throw "The QA validation companion binding '$name' is stale, nonpositive, or has the wrong JSON type."
      }
      $bindingCounts[$name] = $value
    }
    $additionalCounts = [ordered]@{}
    foreach ($name in @('runtimeClosureFileCount', 'npmRuntimeFileCount', 'dependencyFileCount')) {
      [long]$value = -1
      $element = $bindings.GetProperty($name)
      if ($element.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
          -not $element.TryGetInt64([ref]$value) -or $value -le 0) {
        throw "The QA validation companion binding '$name' must be a positive JSON integer."
      }
      $additionalCounts[$name] = $value
    }
    $sourceGitObjectFormat = $bindings.GetProperty('sourceGitObjectFormat')
    $sourceSnapshotMode = $bindings.GetProperty('sourceSnapshotMode')
    $advisoryGitObjectFormat = $bindings.GetProperty('cargoAdvisoryDbGitObjectFormat')
    $advisorySnapshotMode = $bindings.GetProperty('cargoAdvisoryDbSnapshotMode')
    $networkEnforcement = $bindings.GetProperty('networkEnforcement')
    $expectedSourceFormat = if ($sourceHead.GetString() -cmatch '^[0-9a-f]{40}$') { 'sha1' } else { 'sha256' }
    if ($bindingCounts.readLockCount -ne $bindingCounts.trackedFileCount -or
        $bindingCounts.cargoAdvisoryDbReadLockCount -ne $bindingCounts.cargoAdvisoryDbTrackedFileCount -or
        $bindings.GetProperty('readLocksHeldThroughout').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        $bindings.GetProperty('sourceWorktreeRemovedBeforeReceiptPublication').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        $bindings.GetProperty('toolCustodyHeldThroughReceiptPublication').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        $bindings.GetProperty('cargoAdvisoryDbReadLocksHeldThroughout').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        $bindings.GetProperty('cargoAdvisoryDbWorktreeRemovedBeforeReceiptPublication').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        $sourceGitObjectFormat.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $sourceGitObjectFormat.GetString() -cne $expectedSourceFormat -or
        $sourceGitObjectFormat.GetString() -cne [string]$ExpectedBindings.sourceGitObjectFormat -or
        $sourceSnapshotMode.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $sourceSnapshotMode.GetString() -cne 'exact-commit-blob-verified-detached-worktree' -or
        $advisoryGitObjectFormat.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $advisoryGitObjectFormat.GetString() -cne 'sha1' -or
        $advisoryGitObjectFormat.GetString() -cne [string]$ExpectedBindings.cargoAdvisoryDbGitObjectFormat -or
        $advisorySnapshotMode.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $advisorySnapshotMode.GetString() -cne 'exact-commit-blob-verified-detached-worktree') {
      throw 'The QA validation receipt does not prove complete exact-snapshot, tool, source and advisory-database custody.'
    }
    $trustBoundary = $bindings.GetProperty('toolTrustBoundary')
    $npmNetworkMode = $bindings.GetProperty('npmAuditNetworkMode')
    $cargoNetworkMode = $bindings.GetProperty('cargoAuditNetworkMode')
    if ($trustBoundary.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $trustBoundary.GetString() -cne 'hash-bound local tools and runtime closures; authorship not authenticated' -or
        $npmNetworkMode.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $npmNetworkMode.GetString() -cne 'package-manager-offline-only' -or
        $cargoNetworkMode.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $cargoNetworkMode.GetString() -cne 'package-manager-offline-only' -or
        $networkEnforcement.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $networkEnforcement.GetString() -cne 'package-manager-offline-only; OS egress not proven') {
      throw 'The QA validation tool trust boundary or audit network mode is unsupported.'
    }
    $buildInputs = $bindings.GetProperty('buildInputs').GetRawText() | ConvertFrom-Json -DateKind String
    [void](Assert-CodeHangarBuildInputEvidence `
        -Evidence $buildInputs -Label 'The QA validation receipt buildInputs')
    if ([string]$buildInputs.contract_sha256 -cne [string]$additionalHashes.buildInputContractSha256 -or
        [string]$buildInputs.runtime_closure_sha256 -cne [string]$additionalHashes.runtimeClosureSha256 -or
        [long]$buildInputs.runtime_closure_file_count -ne [long]$additionalCounts.runtimeClosureFileCount -or
        [string]$buildInputs.npm_runtime_sha256 -cne [string]$additionalHashes.npmRuntimeClosureSha256 -or
        [long]$buildInputs.npm_runtime_file_count -ne [long]$additionalCounts.npmRuntimeFileCount -or
        [string]$buildInputs.dependency_sha256 -cne [string]$additionalHashes.dependencyTreeSha256 -or
        [long]$buildInputs.dependency_file_count -ne [long]$additionalCounts.dependencyFileCount) {
      throw 'The QA validation receipt buildInputs do not match the bound runtime and dependency identities.'
    }
    $reportedCommitElement = $bindings.GetProperty('cargoAuditReportedDbCommit')
    $reportedCommit = $null
    if ($reportedCommitElement.ValueKind -eq [System.Text.Json.JsonValueKind]::String) {
      $reportedCommit = $reportedCommitElement.GetString()
      if ($reportedCommit -cnotmatch '^[0-9a-f]{40}$' -or
          $reportedCommit -cne [string]$ExpectedBindings.cargoAdvisoryDbHead) {
        throw 'The reported cargo-audit database commit does not match the bound advisory database HEAD.'
      }
    } elseif ($reportedCommitElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Null) {
      throw 'cargoAuditReportedDbCommit must be JSON null or the exact advisory database HEAD string.'
    }

    $normalizedBinding = [ordered]@{
      sourceHead = [string]$ExpectedBindings.sourceHead
      sourceTree = [string]$ExpectedBindings.sourceTree
      sourceBranch = [string]$ExpectedBindings.sourceBranch
      trackedFilesSha256 = [string]$ExpectedBindings.trackedFilesSha256
      sourceCommitBlobInventorySha256 = [string]$additionalHashes.sourceCommitBlobInventorySha256
      sourceGitObjectFormat = $sourceGitObjectFormat.GetString()
      trackedFileCount = $bindingCounts.trackedFileCount
      readLockCount = $bindingCounts.readLockCount
      readLocksHeldThroughout = $true
      sourceSnapshotMode = $sourceSnapshotMode.GetString()
      sourceWorktreeRemovedBeforeReceiptPublication = $true
      packageLockSha256 = [string]$ExpectedBindings.packageLockSha256
      cargoLockSha256 = [string]$ExpectedBindings.cargoLockSha256
      toolchainContractSha256 = [string]$ExpectedBindings.toolchainContractSha256
      pwshSha256 = [string]$ExpectedBindings.pwshSha256
      npmCliSha256 = [string]$ExpectedBindings.npmCliSha256
      cargoAuditExecutableSha256 = [string]$ExpectedBindings.cargoAuditExecutableSha256
      toolTrustBoundary = $trustBoundary.GetString()
      runtimeClosureSha256 = [string]$additionalHashes.runtimeClosureSha256
      runtimeClosureFileCount = [long]$additionalCounts.runtimeClosureFileCount
      npmRuntimeClosureSha256 = [string]$additionalHashes.npmRuntimeClosureSha256
      npmRuntimeFileCount = [long]$additionalCounts.npmRuntimeFileCount
      toolCustodyHeldThroughReceiptPublication = $true
      buildInputContractSha256 = [string]$additionalHashes.buildInputContractSha256
      dependencyTreeSha256 = [string]$additionalHashes.dependencyTreeSha256
      dependencyFileCount = [long]$additionalCounts.dependencyFileCount
      buildInputs = $buildInputs
      cargoAdvisoryDbHead = [string]$ExpectedBindings.cargoAdvisoryDbHead
      cargoAdvisoryDbTree = [string]$ExpectedBindings.cargoAdvisoryDbTree
      cargoAdvisoryDbTrackedFilesSha256 = [string]$ExpectedBindings.cargoAdvisoryDbTrackedFilesSha256
      cargoAdvisoryDbCommitBlobInventorySha256 = [string]$additionalHashes.cargoAdvisoryDbCommitBlobInventorySha256
      cargoAdvisoryDbGitObjectFormat = $advisoryGitObjectFormat.GetString()
      cargoAdvisoryDbTrackedFileCount = $bindingCounts.cargoAdvisoryDbTrackedFileCount
      cargoAdvisoryDbReadLockCount = $bindingCounts.cargoAdvisoryDbReadLockCount
      cargoAdvisoryDbReadLocksHeldThroughout = $true
      cargoAdvisoryDbSnapshotMode = $advisorySnapshotMode.GetString()
      cargoAdvisoryDbWorktreeRemovedBeforeReceiptPublication = $true
      cargoAuditReportedDbCommit = $reportedCommit
      webView2InstallerSha256 = [string]$ExpectedBindings.webView2InstallerSha256
      npmAuditNetworkMode = $npmNetworkMode.GetString()
      cargoAuditNetworkMode = $cargoNetworkMode.GetString()
      networkEnforcement = $networkEnforcement.GetString()
      evidence = $null
    }

    $receiptDirectory = [System.IO.Path]::GetDirectoryName($receipt.Path)
    $seenNames = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    $validatedEvidence = [ordered]@{}
    $validatedBoundFiles = [ordered]@{}
    $evidenceFiles = [ordered]@{}
    $boundEvidenceObject = $bindings.GetProperty('evidence')
    Assert-D4JsonPropertySet -Element $boundEvidenceObject -Expected $names `
      -Label 'The QA validation receipt companion_bindings.evidence'
    $expectedLeafNames = [ordered]@{
      localCi = 'local-ci.log'; connectorBuild = 'connector-build.log'
      npmAuditVulnerabilities = 'npm-audit.json'; cargoAuditVulnerabilities = 'cargo-audit.json'
    }
    $rawCargoCommit = $null
    foreach ($name in $names) {
      $entry = $evidenceObject.GetProperty($name)
      $boundEntry = $boundEvidenceObject.GetProperty($name)
      Assert-D4JsonPropertySet -Element $entry -Expected @('path', 'sha256') -Label "The QA validation receipt evidence.$name"
      Assert-D4JsonPropertySet -Element $boundEntry -Expected @('bytes', 'sha256') `
        -Label "The QA validation receipt companion_bindings.evidence.$name"
      $pathElement = $entry.GetProperty('path')
      $shaElement = $entry.GetProperty('sha256')
      $boundShaElement = $boundEntry.GetProperty('sha256')
      $boundBytesElement = $boundEntry.GetProperty('bytes')
      if ($pathElement.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
          $shaElement.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
          $boundShaElement.ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
        throw "The QA validation receipt evidence.$name paths and SHA-256 values must be JSON strings."
      }
      $leaf = $pathElement.GetString()
      $expectedSha = $shaElement.GetString()
      $boundSha = $boundShaElement.GetString()
      [long]$boundBytes = -1
      $baseName = [System.IO.Path]::GetFileNameWithoutExtension($leaf)
      if ($leaf -cnotmatch '^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$' -or
          $leaf -cne [string]$expectedLeafNames[$name] -or
          $leaf -ieq 'validation-receipt.json' -or
          $baseName -match '^(?i:con|prn|aux|nul|com[1-9]|lpt[1-9])$' -or
          -not $seenNames.Add($leaf) -or $expectedSha -cnotmatch '^[0-9a-f]{64}$' -or
          $boundSha -cne $expectedSha -or
          $boundBytesElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
          -not $boundBytesElement.TryGetInt64([ref]$boundBytes) -or $boundBytes -le 0) {
        throw "The QA validation evidence for $name has an unsafe name or SHA-256."
      }
      $file = Get-D4StableFile -Path (Join-Path $receiptDirectory $leaf) -Label "QA validation evidence $name" `
        -IncludeBytes -MaximumBytes 64MB
      try {
        if ($file.Length -le 0) { throw "The QA validation evidence for $name is empty." }
        if ($file.Sha256 -cne $expectedSha -or $file.Length -ne $boundBytes) {
          throw "The QA validation evidence for $name does not match both receipt custody records."
        }
        $content = Assert-D4ValidationEvidenceContent -Name $name -Bytes $file.Bytes -Binding ([pscustomobject]$normalizedBinding)
        $contentContract = [string]$content.Contract
        if ($name -eq 'cargoAuditVulnerabilities') { $rawCargoCommit = $content.AdvisoryDatabaseCommit }
        $validatedEvidence[$name] = [ordered]@{
          path = $leaf; sha256 = $file.Sha256; contentContract = $contentContract
        }
        $validatedBoundFiles[$name] = [ordered]@{ bytes = $file.Length; sha256 = $file.Sha256 }
        $evidenceFiles[$name] = [pscustomobject]@{
          Path = $file.Path; FileName = $leaf; Length = $file.Length; Sha256 = $file.Sha256
          ContentContract = $contentContract
        }
      } finally {
        if ($null -ne $file.Bytes) { [System.Array]::Clear($file.Bytes, 0, $file.Bytes.Length) }
      }
    }
    if (($null -eq $reportedCommit) -ne ($null -eq $rawCargoCommit) -or
        ($null -ne $reportedCommit -and [string]$reportedCommit -cne [string]$rawCargoCommit)) {
      throw 'cargoAuditReportedDbCommit does not match the raw cargo-audit companion evidence.'
    }
    $normalizedBinding.evidence = $validatedBoundFiles
    $validated = [ordered]@{
      schema = $schema.GetString()
      sourceHead = [string]$ExpectedBindings.sourceHead
      sourceTree = [string]$ExpectedBindings.sourceTree
      companion_bindings = $normalizedBinding
      results = [ordered]@{
        localCi = 'passed'; connectorBuild = 'passed'
        npmAuditVulnerabilities = $npmAudit; cargoAuditVulnerabilities = $cargoAudit
      }
      evidence = $validatedEvidence
    }
    $succeeded = $true
  } catch [System.Text.Json.JsonException] {
    throw "The QA validation receipt is not strict JSON: $($_.Exception.Message)"
  } finally {
    if ($null -ne $document) { $document.Dispose() }
    if (-not $succeeded -and $null -ne $receipt.Bytes) {
      [System.Array]::Clear($receipt.Bytes, 0, $receipt.Bytes.Length)
    }
  }
  return [pscustomobject]@{
    Path = $receipt.Path; Length = $receipt.Length; Sha256 = $receipt.Sha256
    Bytes = $receipt.Bytes; Validated = [pscustomobject]$validated
    EvidenceFiles = [pscustomobject]$evidenceFiles
  }
}

function Clear-D4ValidationReceiptBuffers {
  param($Receipt)
  if ($null -eq $Receipt) { return }
  $receiptBytesProperty = $Receipt.PSObject.Properties['Bytes']
  if ($null -ne $receiptBytesProperty -and $null -ne $receiptBytesProperty.Value) {
    [byte[]]$receiptBytes = $receiptBytesProperty.Value
    [System.Array]::Clear($receiptBytes, 0, $receiptBytes.Length)
  }
  $evidenceFilesProperty = $Receipt.PSObject.Properties['EvidenceFiles']
  if ($null -ne $evidenceFilesProperty -and $null -ne $evidenceFilesProperty.Value) {
    foreach ($property in @($evidenceFilesProperty.Value.PSObject.Properties)) {
      $bytesProperty = $property.Value.PSObject.Properties['Bytes']
      if ($null -ne $bytesProperty -and $null -ne $bytesProperty.Value) {
        [byte[]]$bytes = $bytesProperty.Value
        [System.Array]::Clear($bytes, 0, $bytes.Length)
      }
    }
  }
}

function Assert-D4ValidationInputCustodyState {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)]$Receipt,
    [Parameter(Mandatory = $true)][string]$ExpectedReceiptSha256,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $expected = $ExpectedReceiptSha256.ToLowerInvariant()
  if ($expected -cnotmatch '^[0-9a-f]{64}$') {
    throw "$Label expected receipt SHA-256 is invalid."
  }
  [void](Assert-CodeHangarExactFileCustodyState -Custody $Custody -Label $Label)
  if ([string]$Custody.Schema -cne 'codehangar/d4-validation-input-custody/1') {
    throw "$Label has an unsupported schema."
  }
  $expectedMembers = [ordered]@{
    validation_receipt = [pscustomobject]@{
      Path = [string]$Receipt.Path; Length = [long]$Receipt.Length; Sha256 = [string]$Receipt.Sha256
    }
    local_ci = $Receipt.EvidenceFiles.localCi
    connector_build = $Receipt.EvidenceFiles.connectorBuild
    npm_audit_vulnerabilities = $Receipt.EvidenceFiles.npmAuditVulnerabilities
    cargo_audit_vulnerabilities = $Receipt.EvidenceFiles.cargoAuditVulnerabilities
  }
  if ([string]$Receipt.Sha256 -cne $expected -or @($Custody.Entries).Count -ne $expectedMembers.Count) {
    throw "$Label does not bind the out-of-band expected receipt SHA-256 and five exact inputs."
  }
  foreach ($pair in $expectedMembers.GetEnumerator()) {
    $matches = @($Custody.Entries | Where-Object { [string]$_.Name -ceq [string]$pair.Key })
    $record = $pair.Value
    if ($matches.Count -ne 1 -or
        -not ([System.IO.Path]::GetFullPath([string]$matches[0].Path)).Equals(
          [System.IO.Path]::GetFullPath([string]$record.Path),
          [System.StringComparison]::OrdinalIgnoreCase
        ) -or
        [long]$matches[0].Length -ne [long]$record.Length -or
        [string]$matches[0].Sha256 -cne [string]$record.Sha256) {
      throw "$Label member '$($pair.Key)' no longer matches the validated receipt bundle."
    }
  }
  return $true
}

function Open-D4ValidationInputBundle {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)]$ExpectedBindings,
    [Parameter(Mandatory = $true)][string]$ExpectedReceiptSha256
  )
  $expected = $ExpectedReceiptSha256.ToLowerInvariant()
  if ($expected -cnotmatch '^[0-9a-f]{64}$') {
    throw '-ExpectedValidationReceiptSha256 must be exactly 64 hexadecimal characters.'
  }
  $fullPath = if ([System.IO.Path]::IsPathFullyQualified($Path)) {
    [System.IO.Path]::GetFullPath($Path)
  } else {
    [System.IO.Path]::GetFullPath((Join-Path ([string](Get-Location)) $Path))
  }
  $receiptCustody = $null
  $bundleCustody = $null
  $candidate = $null
  $validated = $null
  $success = $false
  try {
    # Pin and compare the out-of-band receipt bytes before accepting any path
    # selected by the receipt itself.
    $receiptCustody = Open-CodeHangarExactFileCustody `
      -Schema 'codehangar/d4-validation-receipt-input/1' `
      -Label 'The expected D4 validation receipt input' `
      -Files @([pscustomobject]@{
          Name = 'validation_receipt'; Path = $fullPath; Label = 'The expected D4 validation receipt'
        })
    if ([string]$receiptCustody.Entries[0].Sha256 -cne $expected) {
      throw 'The D4 validation receipt does not match -ExpectedValidationReceiptSha256.'
    }
    $candidate = Read-D4ValidationReceipt -Path $fullPath -ExpectedBindings $ExpectedBindings
    if ([string]$candidate.Sha256 -cne $expected) {
      throw 'The parsed D4 validation receipt disagrees with the continuously locked expected bytes.'
    }
    $bundleCustody = Open-CodeHangarExactFileCustody `
      -Schema 'codehangar/d4-validation-input-custody/1' `
      -Label 'The exact D4 validation receipt and companion inputs' `
      -Files @(
        [pscustomobject]@{ Name = 'validation_receipt'; Path = $candidate.Path; Label = 'The D4 validation receipt' },
        [pscustomobject]@{ Name = 'local_ci'; Path = $candidate.EvidenceFiles.localCi.Path; Label = 'The local CI validation evidence' },
        [pscustomobject]@{ Name = 'connector_build'; Path = $candidate.EvidenceFiles.connectorBuild.Path; Label = 'The Connector validation evidence' },
        [pscustomobject]@{ Name = 'npm_audit_vulnerabilities'; Path = $candidate.EvidenceFiles.npmAuditVulnerabilities.Path; Label = 'The npm audit validation evidence' },
        [pscustomobject]@{ Name = 'cargo_audit_vulnerabilities'; Path = $candidate.EvidenceFiles.cargoAuditVulnerabilities.Path; Label = 'The Cargo audit validation evidence' }
      )
    $validated = Read-D4ValidationReceipt -Path $fullPath -ExpectedBindings $ExpectedBindings
    [void](Assert-D4ValidationInputCustodyState -Custody $bundleCustody -Receipt $validated `
        -ExpectedReceiptSha256 $expected -Label 'The exact D4 validation input bundle')
    $success = $true
    return [pscustomobject]@{ Receipt = $validated; Custody = $bundleCustody }
  } finally {
    Close-CodeHangarExactFileCustody -Custody $receiptCustody
    Clear-D4ValidationReceiptBuffers -Receipt $candidate
    if (-not $success) {
      Clear-D4ValidationReceiptBuffers -Receipt $validated
      Close-CodeHangarExactFileCustody -Custody $bundleCustody
    }
  }
}

function Invoke-D4GitText {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$GitExecutable,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $result = Invoke-CodeHangarGit -RepoRoot $RepoRoot -GitExecutable $GitExecutable -Arguments $Arguments
  if ($result.ExitCode -ne 0) { throw "$Label failed with exit code $($result.ExitCode): $($result.Stderr.Trim())" }
  return $result.Stdout.Trim()
}

function Get-D4TrackedSnapshot {
  param([Parameter(Mandatory = $true)][string]$RepoRoot, [Parameter(Mandatory = $true)][string]$GitExecutable)
  $listing = Invoke-CodeHangarGit -RepoRoot $RepoRoot -GitExecutable $GitExecutable -Arguments @('ls-files', '--cached', '-z')
  if ($listing.ExitCode -ne 0) { throw "git ls-files failed: $($listing.Stderr.Trim())" }
  $paths = @($listing.Stdout.Split([char]0, [System.StringSplitOptions]::RemoveEmptyEntries))
  if ($paths.Count -eq 0) { throw 'The D4 QA clean-source snapshot contains no tracked files.' }
  [System.Array]::Sort($paths, [System.StringComparer]::Ordinal)
  $files = [System.Collections.Generic.List[object]]::new()
  foreach ($relative in $paths) {
    if ([System.IO.Path]::IsPathRooted($relative) -or $relative.Contains('\') -or
        $relative.Contains(':') -or $relative -eq '..' -or
        $relative.StartsWith('../', [System.StringComparison]::Ordinal)) {
      throw "Tracked source has an unsafe path: '$relative'"
    }
    $full = [System.IO.Path]::GetFullPath((Join-Path $RepoRoot $relative.Replace('/', '\')))
    if (-not (Test-CodeHangarPathInside -Parent $RepoRoot -Child $full)) {
      throw "Tracked source resolved outside the worktree: '$relative'"
    }
    $file = Get-D4StableFile -Path $full -Label "Tracked source $relative"
    $files.Add([ordered]@{ path = $relative; bytes = $file.Length; sha256 = $file.Sha256 })
  }
  $canonical = @($files) | ConvertTo-Json -Depth 4 -Compress
  return [pscustomobject]@{
    Files = @($files)
    Count = $files.Count
    TrackedFilesSha256 = (Get-StringSha256 -Value $canonical).ToLowerInvariant()
  }
}

function Open-D4TrackedSnapshotReadLocks {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)]$Snapshot
  )
  $locks = [System.Collections.Generic.List[System.IDisposable]]::new()
  try {
    foreach ($record in @($Snapshot.Files)) {
      $relativePath = [string]$record.path
      $fullPath = [System.IO.Path]::GetFullPath((Join-Path $RepoRoot $relativePath.Replace('/', '\')))
      if (-not (Test-CodeHangarPathInside -Parent $RepoRoot -Child $fullPath)) {
        throw "Tracked source lock escaped the worktree: '$relativePath'"
      }
      Assert-FixedLocalPathChain -Path $fullPath -Label "Tracked source lock $relativePath" -RequireExisting
      $item = Get-Item -LiteralPath $fullPath -Force
      if ($item.PSIsContainer -or (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
        throw "Tracked source lock requires a regular, non-reparse file: '$relativePath'"
      }
      $stream = $null
      try {
        $stream = [System.IO.FileStream]::new(
          $fullPath,
          [System.IO.FileMode]::Open,
          [System.IO.FileAccess]::Read,
          [System.IO.FileShare]::Read
        )
        $length = [long]$stream.Length
        $sha256 = (Get-LockedStreamSha256 -Stream $stream).ToLowerInvariant()
        if ($length -ne [long]$record.bytes -or $sha256 -cne [string]$record.sha256) {
          throw "Tracked source changed before its build-duration lock was acquired: '$relativePath'"
        }
        $locks.Add($stream)
        $stream = $null
      } finally {
        if ($null -ne $stream) { $stream.Dispose() }
      }
    }
    return @($locks)
  } catch {
    foreach ($lock in $locks) { $lock.Dispose() }
    throw
  }
}

function Get-D4AdvisoryDbState {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$GitExecutable,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $full = [System.IO.Path]::GetFullPath($Path)
  Assert-FixedLocalPathChain -Path $full -Label $Label -RequireExisting
  $item = Get-Item -LiteralPath $full -Force
  if (-not $item.PSIsContainer -or
      (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "$Label must be one plain fixed-local directory."
  }
  [void](Get-CodeHangarGitContext -RepoRoot $full -GitExecutable $GitExecutable)
  $head = (Invoke-D4GitText -RepoRoot $full -GitExecutable $GitExecutable `
      -Arguments @('rev-parse', '--verify', 'HEAD') -Label "$Label HEAD").ToLowerInvariant()
  $tree = (Invoke-D4GitText -RepoRoot $full -GitExecutable $GitExecutable `
      -Arguments @('show', '-s', '--format=%T', 'HEAD') -Label "$Label tree").ToLowerInvariant()
  $status = Invoke-CodeHangarGit -RepoRoot $full -GitExecutable $GitExecutable `
    -Arguments @('status', '--porcelain=v1', '--untracked-files=all')
  if ($head -cnotmatch '^[0-9a-f]{40}$' -or $tree -cnotmatch '^[0-9a-f]{40}$' -or
      $status.ExitCode -ne 0 -or -not [string]::IsNullOrWhiteSpace($status.Stdout)) {
    throw "$Label must be one clean local Git advisory database with exact HEAD and tree."
  }
  return [pscustomobject]@{ Path = $full; Head = $head; Tree = $tree }
}

function Get-D4PinnedWebView2Sha256 {
  param([Parameter(Mandatory = $true)][string]$RepoRoot)
  $path = Join-Path $RepoRoot 'scripts\release-inputs\webview2-x64.json'
  $evidence = Get-D4StableFile -Path $path -Label 'The pinned WebView2 release-input manifest' `
    -IncludeBytes -MaximumBytes 64KB
  $document = $null
  try {
    if ($evidence.Bytes.Length -ge 3 -and $evidence.Bytes[0] -eq 0xEF -and
        $evidence.Bytes[1] -eq 0xBB -and $evidence.Bytes[2] -eq 0xBF) {
      throw 'The pinned WebView2 release-input manifest must be UTF-8 without a byte-order mark.'
    }
    $text = [System.Text.UTF8Encoding]::new($false, $true).GetString($evidence.Bytes)
    $document = [System.Text.Json.JsonDocument]::Parse($text)
    $root = $document.RootElement
    Assert-D4UniqueJsonProperties -Element $root -Label 'The pinned WebView2 release-input manifest'
    Assert-D4JsonPropertySet -Element $root -Expected @(
      'schemaVersion', 'filename', 'length', 'sha256', 'fileVersion', 'peMachine',
      'signerSubject', 'signerThumbprint', 'signerIssuer', 'timestampThumbprint'
    ) -Label 'The pinned WebView2 release-input manifest'
    [long]$schemaVersion = -1
    [long]$length = -1
    $schemaElement = $root.GetProperty('schemaVersion')
    $lengthElement = $root.GetProperty('length')
    $stringNames = @(
      'filename', 'sha256', 'fileVersion', 'peMachine', 'signerSubject',
      'signerThumbprint', 'signerIssuer', 'timestampThumbprint'
    )
    foreach ($name in $stringNames) {
      if ($root.GetProperty($name).ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
        throw "The pinned WebView2 release-input manifest.$name must be a JSON string."
      }
    }
    if ($schemaElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $schemaElement.TryGetInt64([ref]$schemaVersion) -or $schemaVersion -ne 1 -or
        $lengthElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $lengthElement.TryGetInt64([ref]$length) -or $length -le 0 -or
        $root.GetProperty('filename').GetString() -cne 'MicrosoftEdgeWebView2RuntimeInstallerX64.exe' -or
        $root.GetProperty('sha256').GetString() -cnotmatch '^[0-9A-F]{64}$' -or
        $root.GetProperty('fileVersion').GetString() -cnotmatch '^[0-9]+(?:\.[0-9]+){3}$' -or
        $root.GetProperty('peMachine').GetString() -cne '014C' -or
        $root.GetProperty('signerThumbprint').GetString() -cnotmatch '^[0-9A-F]{40}$' -or
        $root.GetProperty('timestampThumbprint').GetString() -cnotmatch '^[0-9A-F]{40}$' -or
        [string]::IsNullOrWhiteSpace($root.GetProperty('signerSubject').GetString()) -or
        [string]::IsNullOrWhiteSpace($root.GetProperty('signerIssuer').GetString())) {
      throw 'The pinned WebView2 release-input manifest is malformed or unsupported.'
    }
    return $root.GetProperty('sha256').GetString().ToLowerInvariant()
  } catch [System.Text.Json.JsonException] {
    throw "The pinned WebView2 release-input manifest is not strict JSON: $($_.Exception.Message)"
  } finally {
    if ($null -ne $document) { $document.Dispose() }
    if ($null -ne $evidence.Bytes) { [System.Array]::Clear($evidence.Bytes, 0, $evidence.Bytes.Length) }
  }
}

function Get-D4CurrentValidationBindings {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$ExpectedHead,
    [Parameter(Mandatory = $true)][string]$ExpectedTree,
    [Parameter(Mandatory = $true)][string]$ExpectedBranch,
    [Parameter(Mandatory = $true)]$ExpectedSourceSnapshot,
    [Parameter(Mandatory = $true)][int]$SourceReadLockCount,
    [Parameter(Mandatory = $true)][string]$ExpectedToolchainContractSha256,
    [Parameter(Mandatory = $true)][string]$ExpectedAdvisoryRoot,
    [Parameter(Mandatory = $true)]$ExpectedAdvisoryState,
    [Parameter(Mandatory = $true)]$ExpectedAdvisorySnapshot,
    [Parameter(Mandatory = $true)][int]$AdvisoryReadLockCount,
    $ValidationToolchain
  )

  $toolchain = if ($null -ne $ValidationToolchain) {
    $ValidationToolchain
  } else {
    Get-CodeHangarReleaseToolchain -RepoRoot $RepoRoot
  }
  Assert-CodeHangarToolchainEvidence -Evidence $toolchain.Evidence -Label 'The current D4 QA validation toolchain'
  if ([string]$toolchain.Evidence.contract_sha256 -cne $ExpectedToolchainContractSha256) {
    throw 'The release toolchain contract no longer matches the QA validation campaign.'
  }
  $head = Get-CodeHangarCleanSourceCommit -RepoRoot $RepoRoot -Label 'Current D4 QA validation source'
  $branch = Invoke-D4GitText -RepoRoot $RepoRoot -GitExecutable $toolchain.Git `
    -Arguments @('branch', '--show-current') -Label 'Current QA validation branch query'
  if ([string]::IsNullOrWhiteSpace($branch)) { $branch = '(detached)' }
  $tree = (Invoke-D4GitText -RepoRoot $RepoRoot -GitExecutable $toolchain.Git `
      -Arguments @('rev-parse', 'HEAD^{tree}') -Label 'Current QA validation tree query').ToLowerInvariant()
  $sourceSnapshot = Get-D4TrackedSnapshot -RepoRoot $RepoRoot -GitExecutable $toolchain.Git
  if ($head -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
      $tree -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
      [string]::IsNullOrWhiteSpace($branch) -or $branch.Length -gt 256 -or
      $branch -match '[\x00-\x1f\x7f]' -or $branch -ceq '(detached)' -or
      $head -cne $ExpectedHead -or $tree -cne $ExpectedTree -or $branch -cne $ExpectedBranch -or
      $sourceSnapshot.Count -ne $ExpectedSourceSnapshot.Count -or
      $sourceSnapshot.TrackedFilesSha256 -cne $ExpectedSourceSnapshot.TrackedFilesSha256 -or
      $SourceReadLockCount -ne $sourceSnapshot.Count) {
    throw 'The current source branch, HEAD, tree, tracked snapshot or read-lock count no longer matches the D4 custody chain.'
  }

  $advisoryRoot = [System.IO.Path]::GetFullPath((Join-Path $toolchain.CargoHome 'advisory-db'))
  if (-not $advisoryRoot.Equals(
      [System.IO.Path]::GetFullPath($ExpectedAdvisoryRoot),
      [System.StringComparison]::OrdinalIgnoreCase
    )) {
    throw 'The cargo-audit advisory database path changed after validation.'
  }
  $advisoryState = Get-D4AdvisoryDbState -Path $advisoryRoot -GitExecutable $toolchain.Git `
    -Label 'The current cargo-audit advisory database'
  $advisorySnapshot = Get-D4TrackedSnapshot -RepoRoot $advisoryRoot -GitExecutable $toolchain.Git
  if ($advisoryState.Head -cne [string]$ExpectedAdvisoryState.Head -or
      $advisoryState.Tree -cne [string]$ExpectedAdvisoryState.Tree -or
      $advisorySnapshot.Count -ne $ExpectedAdvisorySnapshot.Count -or
      $advisorySnapshot.TrackedFilesSha256 -cne $ExpectedAdvisorySnapshot.TrackedFilesSha256 -or
      $AdvisoryReadLockCount -ne $advisorySnapshot.Count) {
    throw 'The cargo-audit advisory database changed after the QA validation campaign.'
  }

  $pwsh = Resolve-CodeHangarReleaseExecutable -Name 'pwsh' -RepoRoot $RepoRoot -RequireAuthenticode
  $npmCli = Join-Path ([System.IO.Path]::GetDirectoryName($toolchain.Node)) 'node_modules\npm\bin\npm-cli.js'
  $cargoAudit = Join-Path $RepoRoot '.local\tools\cargo-audit\bin\cargo-audit.exe'
  foreach ($spec in @(
      [pscustomobject]@{ Path = $pwsh; Label = 'The current pwsh executable'; RequirePe = $true; Outside = $true },
      [pscustomobject]@{ Path = $npmCli; Label = 'The current npm CLI entry point'; RequirePe = $false; Outside = $true },
      [pscustomobject]@{ Path = $cargoAudit; Label = 'The pinned cargo-audit executable'; RequirePe = $true; Outside = $false }
    )) {
    [void](Assert-RegularReleaseFile -Path $spec.Path -Label $spec.Label -RequirePe:$spec.RequirePe)
    if ($spec.Outside -and (Test-CodeHangarPathInside -Parent $RepoRoot -Child $spec.Path)) {
      throw "$($spec.Label) must resolve outside the source worktree."
    }
  }
  $sourceCommitInventory = Get-CodeHangarReleaseCommitBlobInventory `
    -SourceRepoRoot $RepoRoot `
    -SourceCommit $head `
    -GitExecutable $toolchain.Git `
    -Label 'The current D4 QA validation source commit'
  $advisoryCommitInventory = Get-CodeHangarReleaseCommitBlobInventory `
    -SourceRepoRoot $advisoryRoot `
    -SourceCommit $advisoryState.Head `
    -GitExecutable $toolchain.Git `
    -Label 'The current D4 QA validation advisory database commit'
  return [pscustomobject]([ordered]@{
      sourceHead = $head
      sourceTree = $tree
      sourceBranch = $branch
      trackedFilesSha256 = $sourceSnapshot.TrackedFilesSha256
      sourceCommitBlobInventorySha256 = [string]$sourceCommitInventory.Sha256
      sourceGitObjectFormat = [string]$sourceCommitInventory.ObjectFormat
      trackedFileCount = $sourceSnapshot.Count
      readLockCount = $SourceReadLockCount
      packageLockSha256 = (Get-FileHash -LiteralPath (Join-Path $RepoRoot 'package-lock.json') -Algorithm SHA256).Hash.ToLowerInvariant()
      cargoLockSha256 = (Get-FileHash -LiteralPath (Join-Path $RepoRoot 'Cargo.lock') -Algorithm SHA256).Hash.ToLowerInvariant()
      toolchainContractSha256 = [string]$toolchain.Evidence.contract_sha256
      pwshSha256 = (Get-FileHash -LiteralPath $pwsh -Algorithm SHA256).Hash.ToLowerInvariant()
      npmCliSha256 = (Get-FileHash -LiteralPath $npmCli -Algorithm SHA256).Hash.ToLowerInvariant()
      cargoAuditExecutableSha256 = (Get-FileHash -LiteralPath $cargoAudit -Algorithm SHA256).Hash.ToLowerInvariant()
      cargoAdvisoryDbHead = $advisoryState.Head
      cargoAdvisoryDbTree = $advisoryState.Tree
      cargoAdvisoryDbTrackedFilesSha256 = $advisorySnapshot.TrackedFilesSha256
      cargoAdvisoryDbCommitBlobInventorySha256 = [string]$advisoryCommitInventory.Sha256
      cargoAdvisoryDbGitObjectFormat = [string]$advisoryCommitInventory.ObjectFormat
      cargoAdvisoryDbTrackedFileCount = $advisorySnapshot.Count
      cargoAdvisoryDbReadLockCount = $AdvisoryReadLockCount
      webView2InstallerSha256 = Get-D4PinnedWebView2Sha256 -RepoRoot $RepoRoot
    })
}

function Invoke-D4Process {
  param(
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][string]$FilePath,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$WorkingDirectory,
    [string]$LogPath,
    [string]$OutputRoot,
    [ValidateRange(1, 86400)][int]$TimeoutSeconds = 3600,
    [ValidateRange(1024, 67108864)][int]$MaximumStdoutBytes = 32MB,
    [ValidateRange(1024, 67108864)][int]$MaximumStderrBytes = 32MB,
    [System.Collections.IDictionary]$AllowedEnvironment,
    [System.Collections.IDictionary]$EnvironmentOverrides,
    [string[]]$RemoveEnvironmentPrefixes = @(),
    [switch]$ReturnStdout,
    [switch]$ReturnStderr,
    [switch]$AllowNonZeroExit,
    [object[]]$ProducedFiles = @(),
    [string]$ProducedFilesSchema
  )
  Assert-FixedLocalPathChain -Path $FilePath -Label "$Name executable" -RequireExisting
  Assert-FixedLocalPathChain -Path $WorkingDirectory -Label "$Name working directory" -RequireExisting
  if (-not [string]::IsNullOrWhiteSpace($LogPath) -and (Test-Path -LiteralPath $LogPath)) {
    throw "Refusing to replace an existing D4 QA log: $LogPath"
  }
  if (-not [string]::IsNullOrWhiteSpace($LogPath)) {
    if ([string]::IsNullOrWhiteSpace($OutputRoot)) { throw "$Name must bind its log to the D4 QA output root." }
    $logFull = [System.IO.Path]::GetFullPath($LogPath)
    $outputFull = [System.IO.Path]::GetFullPath($OutputRoot)
    if (-not (Test-CodeHangarPathInside -Parent $outputFull -Child $logFull)) {
      throw "$Name log resolves outside the D4 QA output."
    }
  }
  $start = [System.Diagnostics.ProcessStartInfo]::new()
  $start.FileName = [System.IO.Path]::GetFullPath($FilePath)
  $start.WorkingDirectory = [System.IO.Path]::GetFullPath($WorkingDirectory)
  $start.UseShellExecute = $false
  $start.CreateNoWindow = $true
  $start.RedirectStandardOutput = $true
  $start.RedirectStandardError = $true
  foreach ($argument in $Arguments) { [void]$start.ArgumentList.Add($argument) }
  $effectiveEnvironment = [System.Collections.Generic.Dictionary[string,string]]::new([System.StringComparer]::OrdinalIgnoreCase)
  $baseEnvironment = if ($null -ne $AllowedEnvironment) {
    $AllowedEnvironment
  } else {
    New-D4PolicyChildEnvironment -ExecutablePath $FilePath -WorkingDirectory $WorkingDirectory
  }
  foreach ($entry in $baseEnvironment.GetEnumerator()) {
    $effectiveEnvironment[[string]$entry.Key] = [string]$entry.Value
  }
  foreach ($prefix in $RemoveEnvironmentPrefixes) {
    if ([string]::IsNullOrWhiteSpace($prefix) -or $prefix -match '[\x00-\x1f\x7f=]') {
      throw "$Name received an invalid child-environment prefix."
    }
    foreach ($environmentName in @($effectiveEnvironment.Keys)) {
      if ($environmentName.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase)) {
        [void]$effectiveEnvironment.Remove($environmentName)
      }
    }
  }
  $sensitiveMaterial = @($script:D4InheritedSensitiveMaterial) + `
    @(Get-D4SensitiveEnvironmentMaterial -Environment ([System.Environment]::GetEnvironmentVariables('Process')))
  foreach ($argument in $Arguments) {
    foreach ($material in $sensitiveMaterial) {
      if ($material.Value.Length -ge 6 -and
          $argument.IndexOf([string]$material.Value, [System.StringComparison]::Ordinal) -ge 0) {
        throw "$Name refuses to pass inherited sensitive environment material as a command argument."
      }
    }
  }
  if ($null -ne $EnvironmentOverrides) {
    foreach ($entry in $EnvironmentOverrides.GetEnumerator()) {
      $environmentName = [string]$entry.Key
      $environmentValue = [string]$entry.Value
      if ([string]::IsNullOrWhiteSpace($environmentName) -or
          $environmentName -match '[\x00-\x1f\x7f=]' -or
          $environmentValue -match '[\x00]') {
        throw "$Name received an invalid child-environment override."
      }
      $effectiveEnvironment[$environmentName] = $environmentValue
    }
  }
  $childEnvironmentSha256 = Set-D4AllowedChildEnvironment `
    -StartInfo $start -AllowedEnvironment $effectiveEnvironment -Label $Name
  Initialize-CodeHangarBoundedMemoryStreamType
  $stdoutMemory = [CodeHangarPackagingBoundedMemoryStream]::new($MaximumStdoutBytes)
  $stderrMemory = [CodeHangarPackagingBoundedMemoryStream]::new($MaximumStderrBytes)
  $clock = [System.Diagnostics.Stopwatch]::StartNew()
  $process = [System.Diagnostics.Process]::new()
  $process.StartInfo = $start
  $stdoutTask = $null
  $stderrTask = $null
  [byte[]]$stdoutBytes = $null
  [byte[]]$stderrBytes = $null
  $stdoutEncoding = $null
  $stderrEncoding = $null
  $started = $false
  $job = [IntPtr]::Zero
  try {
    if ($IsWindows) {
      Initialize-CodeHangarPackagingJobType
      $job = [CodeHangarPackagingJob]::CreateKillOnClose()
    }
    if (-not $process.Start()) { throw "$Name could not be started." }
    $started = $true
    if ($IsWindows) {
      try {
        [CodeHangarPackagingJob]::Assign($job, $process.Handle)
      } catch {
        try { $process.Kill($true) } catch { }
        throw
      }
    }
    $stdoutEncoding = $process.StandardOutput.CurrentEncoding
    $stderrEncoding = $process.StandardError.CurrentEncoding
    $stdoutTask = $process.StandardOutput.BaseStream.CopyToAsync($stdoutMemory)
    $stderrTask = $process.StandardError.BaseStream.CopyToAsync($stderrMemory)
    $failureMessage = $null
    $timeoutMilliseconds = [long]$TimeoutSeconds * 1000L
    while ($true) {
      if ($stdoutTask.IsFaulted -or $stdoutTask.IsCanceled) {
        $failureMessage = "$Name exceeded its bounded standard-output allowance of $MaximumStdoutBytes bytes."
        break
      }
      if ($stderrTask.IsFaulted -or $stderrTask.IsCanceled) {
        $failureMessage = "$Name exceeded its bounded standard-error allowance of $MaximumStderrBytes bytes."
        break
      }
      $processExited = $process.WaitForExit(50)
      if ($processExited -and $stdoutTask.IsCompleted -and $stderrTask.IsCompleted) { break }
      if ($clock.ElapsedMilliseconds -ge $timeoutMilliseconds) {
        $failureMessage = "$Name exceeded the non-interactive timeout of $TimeoutSeconds seconds."
        break
      }
    }
    if ($null -ne $failureMessage) {
      try { $process.Kill($true) } catch { }
      if ($job -ne [IntPtr]::Zero) {
        [CodeHangarPackagingJob]::Close($job)
        $job = [IntPtr]::Zero
      }
      try { $process.StandardOutput.Dispose() } catch { }
      try { $process.StandardError.Dispose() } catch { }
      try { [void]$process.WaitForExit(2000) } catch { }
      throw $failureMessage
    }
    [void]$stdoutTask.GetAwaiter().GetResult()
    [void]$stderrTask.GetAwaiter().GetResult()
    $stdoutBytes = $stdoutMemory.ToArray()
    $stderrBytes = $stderrMemory.ToArray()
    if ($stdoutBytes.Length -gt $MaximumStdoutBytes -or $stderrBytes.Length -gt $MaximumStderrBytes) {
      throw "$Name exceeded its bounded diagnostic-output allowance."
    }
    $stdout = $stdoutEncoding.GetString($stdoutBytes)
    $stderr = $stderrEncoding.GetString($stderrBytes)
    $exitCode = [int]$process.ExitCode
  } finally {
    $clock.Stop()
    if ($job -ne [IntPtr]::Zero) {
      [CodeHangarPackagingJob]::Close($job)
      $job = [IntPtr]::Zero
    }
    if ($started) {
      try {
        if (-not $process.HasExited) { $process.Kill($true) }
      } catch { }
      try { [void]$process.WaitForExit(2000) } catch { }
      try { $process.StandardOutput.Dispose() } catch { }
      try { $process.StandardError.Dispose() } catch { }
    }
    $process.Dispose()
    $stdoutMemory.Dispose()
    $stderrMemory.Dispose()
    if ($null -ne $stdoutBytes) { [System.Array]::Clear($stdoutBytes, 0, $stdoutBytes.Length) }
    if ($null -ne $stderrBytes) { [System.Array]::Clear($stderrBytes, 0, $stderrBytes.Length) }
  }
  Assert-D4TextExcludesSensitiveMaterial -Text $stdout -Label "$Name stdout" -SensitiveMaterial $sensitiveMaterial
  Assert-D4TextExcludesSensitiveMaterial -Text $stderr -Label "$Name stderr" -SensitiveMaterial $sensitiveMaterial
  $stdout = Protect-D4ProcessText -Text $stdout -SensitiveMaterial $sensitiveMaterial
  $stderr = Protect-D4ProcessText -Text $stderr -SensitiveMaterial $sensitiveMaterial
  $producedCustody = $null
  $custodyTransferred = $false
  if ($ProducedFiles.Count -ne 0) {
    if ($exitCode -ne 0) { throw "$Name cannot accept produced files from a failed child." }
    if ($ProducedFilesSchema -cnotmatch '^codehangar/[a-z0-9-]+/[0-9]+$') {
      throw "$Name produced-file custody schema is invalid."
    }
    # Pin the exact build outputs before log publication or a subsequent Cargo
    # command can reuse their target paths.
    $producedCustody = Open-CodeHangarExactFileCustody `
      -Files $ProducedFiles `
      -Schema $ProducedFilesSchema `
      -Label "$Name exact produced files"
  } elseif (-not [string]::IsNullOrWhiteSpace($ProducedFilesSchema)) {
    throw "$Name supplied a produced-file schema without any produced files."
  }
  $logReceipt = $null
  try {
  if (-not [string]::IsNullOrWhiteSpace($LogPath)) {
    $log = "stdout:`r`n$stdout`r`nstderr:`r`n$stderr"
    Write-D4NewText -Path $LogPath -Text $log
    $logEvidence = Get-D4StableFile -Path $LogPath -Label "$Name log"
    $logReceipt = [ordered]@{
      path = Get-D4RelativePath -Base $OutputRoot -Path $logEvidence.Path
      bytes = $logEvidence.Length
      sha256 = $logEvidence.Sha256
    }
  }
  if ($exitCode -ne 0 -and -not $AllowNonZeroExit) {
    $bounded = if ($stderr.Length -gt 4096) { $stderr.Substring(0, 4096) + '...' } else { $stderr }
    throw "$Name failed with exit code $exitCode`: $bounded"
  }
  $result = [ordered]@{
    name = $Name
    executable = [System.IO.Path]::GetFullPath($FilePath).Replace('\', '/')
    arguments = @($Arguments)
    workingDirectory = [System.IO.Path]::GetFullPath($WorkingDirectory).Replace('\', '/')
    exitCode = $exitCode
    durationMilliseconds = [long]$clock.ElapsedMilliseconds
    childEnvironmentPolicy = 'clear-then-exact-allowlist/1'
    childEnvironmentSha256 = $childEnvironmentSha256
    log = $logReceipt
    stdout = if ($ReturnStdout) { $stdout } else { $null }
  }
    if ($ReturnStderr) { $result['stderr'] = $stderr }
    $record = [pscustomobject]$result
    if ($null -ne $producedCustody) {
      $custodyTransferred = $true
      return [pscustomobject]@{ Record = $record; Custody = $producedCustody }
    }
    return $record
  } finally {
    if (-not $custodyTransferred -and $null -ne $producedCustody) {
      Close-CodeHangarExactFileCustody -Custody $producedCustody
    }
  }
}

function Invoke-CodeHangarReleaseToolText {
  param(
    [Parameter(Mandatory = $true)][string]$FilePath,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $run = Invoke-D4Process -Name $Label -FilePath $FilePath -Arguments $Arguments `
    -WorkingDirectory $script:D4RepoRoot -TimeoutSeconds 60 `
    -MaximumStdoutBytes 16KB -MaximumStderrBytes 16KB -ReturnStdout
  $text = ([string]$run.stdout).Trim()
  if ([string]::IsNullOrWhiteSpace($text) -or $text.Length -gt 16KB -or $text.IndexOf([char]0) -ge 0) {
    throw "$Label returned invalid version evidence."
  }
  return $text
}

function Invoke-CodeHangarGit {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [string]$GitExecutable,
    [switch]$IncludeUserConfig,
    # The same bounds as release-git.ps1's version, which packaging-common callers pass.
    [ValidateRange(1, 600000)][int]$TimeoutMilliseconds = 120000,
    [ValidateRange(1, 67108864)][int]$MaximumStdoutBytes = 32MB,
    [ValidateRange(1, 16777216)][int]$MaximumStderrBytes = 1MB
  )
  Assert-CodeHangarSafeGitEnvironment
  $root = [System.IO.Path]::GetFullPath($RepoRoot)
  $gitMarker = Join-Path $root '.git'
  if (-not (Test-Path -LiteralPath $gitMarker)) { throw 'The release worktree has no .git directory or gitfile.' }
  $gitMarker = Assert-CodeHangarPlainExistingPath -Path $gitMarker -Label 'The release worktree Git metadata marker'
  if ([string]::IsNullOrWhiteSpace($GitExecutable)) {
    $GitExecutable = Resolve-CodeHangarGitExecutable -RepoRoot $root
  }
  $gitPath = Assert-CodeHangarPlainExistingPath -Path $GitExecutable -Label 'The Git executable' -Leaf
  if (Test-CodeHangarPathInside -Parent $root -Child $gitPath) {
    throw 'The Git executable resolves inside the repository.'
  }
  $gitArguments = @(
    '--no-pager',
    '--no-replace-objects',
    "--git-dir=$gitMarker",
    "--work-tree=$root",
    '-c', 'core.fsmonitor=false',
    '-c', 'core.untrackedCache=false',
    '-c', 'submodule.recurse=false'
  ) + $Arguments
  $gitEnvironment = [ordered]@{
    GIT_NO_LAZY_FETCH = '1'
    GIT_NO_REPLACE_OBJECTS = '1'
    GIT_OPTIONAL_LOCKS = '0'
    GIT_PAGER = 'cat'
    GIT_TERMINAL_PROMPT = '0'
  }
  if (-not $IncludeUserConfig) {
    $gitEnvironment.GIT_CONFIG_NOSYSTEM = '1'
    $gitEnvironment.GIT_CONFIG_GLOBAL = if ($IsWindows) { 'NUL' } else { '/dev/null' }
  }
  $run = Invoke-D4Process -Name 'D4 Git command' -FilePath $gitPath -Arguments $gitArguments `
    -WorkingDirectory $root -TimeoutSeconds ([int][Math]::Ceiling($TimeoutMilliseconds / 1000.0)) `
    -MaximumStdoutBytes ([Math]::Max(1024, $MaximumStdoutBytes)) -MaximumStderrBytes ([Math]::Max(1024, $MaximumStderrBytes)) `
    -EnvironmentOverrides $gitEnvironment -RemoveEnvironmentPrefixes @('GIT_') `
    -ReturnStdout -ReturnStderr -AllowNonZeroExit
  return [pscustomobject]@{
    ExitCode = [int]$run.exitCode
    Stdout = [string]$run.stdout
    Stderr = [string]$run.stderr
    Executable = $gitPath
  }
}

function Get-CodeHangarHostTargetTriple {
  param([Parameter(Mandatory = $true)][string]$RustcPath)
  $run = Invoke-D4Process -Name 'rustc host target query' -FilePath $RustcPath -Arguments @('-Vv') `
    -WorkingDirectory $script:D4RepoRoot -TimeoutSeconds 60 `
    -MaximumStdoutBytes 64KB -MaximumStderrBytes 64KB -ReturnStdout
  $hostLine = @(([string]$run.stdout) -split '\r?\n' | Where-Object { $_ -like 'host:*' } | Select-Object -First 1)
  if ($hostLine.Count -ne 1 -or [string]::IsNullOrWhiteSpace($hostLine[0])) {
    throw 'Could not determine the host target triple from rustc.'
  }
  $triple = ([string]$hostLine[0] -replace 'host:\s*', '').Trim()
  if ($triple -cnotmatch '^[A-Za-z0-9_.-]+$') {
    throw "Could not determine a safe host target triple from rustc: '$triple'"
  }
  if ($triple -cne 'x86_64-pc-windows-msvc') {
    throw "Release packaging requires the audited x86_64-pc-windows-msvc host, not '$triple'."
  }
  return $triple
}

function Invoke-D4FrontendEditionCheck {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][ValidateSet('Local', 'Connector')][string]$Edition,
    [Parameter(Mandatory = $true)][string]$NodePath
  )
  $desktopRoot = Join-Path $RepoRoot 'apps\desktop'
  [void](Invoke-D4Process -Name 'D4 QA Local frontend isolation check' -FilePath $NodePath `
      -Arguments @('../../scripts/check-frontend-edition.mjs', $Edition.ToLowerInvariant()) `
      -WorkingDirectory $desktopRoot -TimeoutSeconds 180 `
      -MaximumStdoutBytes 1MB -MaximumStderrBytes 1MB)
}

function Invoke-D4FinalizingProcess {
  param(
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][string]$FilePath,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$WorkingDirectory,
    [Parameter(Mandatory = $true)][string]$OutputRoot,
    [Parameter(Mandatory = $true)][string]$CompletionMarkerPath,
    [Parameter(Mandatory = $true)][System.IDisposable]$CompletionMarkerLock,
    [Parameter(Mandatory = $true)][ValidateRange(1, 86400)][int]$TimeoutSeconds,
    [Parameter(Mandatory = $true)][ValidateRange(1024, 67108864)][int]$MaximumStdoutBytes,
    [Parameter(Mandatory = $true)][ValidateRange(1024, 67108864)][int]$MaximumStderrBytes,
    [switch]$ReturnStdout
  )
  $outputFull = [System.IO.Path]::GetFullPath($OutputRoot)
  $completionFull = [System.IO.Path]::GetFullPath($CompletionMarkerPath)
  $expectedCompletion = [System.IO.Path]::GetFullPath((Join-Path $outputFull 'completion.json'))
  if (-not $completionFull.Equals($expectedCompletion, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "$Name received an unexpected completion-marker path."
  }
  foreach ($finalName in @('final-verification.json', 'FINALIZED.json')) {
    if (Test-Path -LiteralPath (Join-Path $outputFull $finalName)) {
      throw "$Name refuses a pre-existing $finalName marker."
    }
  }
  try {
    return Invoke-D4Process -Name $Name -FilePath $FilePath -Arguments $Arguments `
      -WorkingDirectory $WorkingDirectory -TimeoutSeconds $TimeoutSeconds `
      -MaximumStdoutBytes $MaximumStdoutBytes -MaximumStderrBytes $MaximumStderrBytes `
      -ReturnStdout:$ReturnStdout
  } catch {
    $processFailure = $_
    $cleanupFailure = $null
    try { $CompletionMarkerLock.Dispose() } catch { $cleanupFailure = $_.Exception.Message }
    try {
      if (Test-Path -LiteralPath $completionFull) { [System.IO.File]::Delete($completionFull) }
      if (Test-Path -LiteralPath $completionFull) { throw 'completion.json still exists after deletion.' }
      foreach ($finalName in @('final-verification.json', 'FINALIZED.json')) {
        if (Test-Path -LiteralPath (Join-Path $outputFull $finalName)) {
          throw "$finalName exists after a failed final verifier process."
        }
      }
    } catch {
      $cleanupFailure = $_.Exception.Message
    }
    if ($null -ne $cleanupFailure) {
      throw "$($processFailure.Exception.Message) Fail-closed completion-marker cleanup also failed: $cleanupFailure"
    }
    throw $processFailure
  }
}

function Convert-D4RsaParametersToPublicBlobHex {
  param([Parameter(Mandatory = $true)][System.Security.Cryptography.RSAParameters]$Parameters)
  [byte[]]$exponent = $Parameters.Exponent
  [byte[]]$modulus = $Parameters.Modulus
  if ($null -eq $exponent -or $null -eq $modulus -or $exponent.Length -lt 3 -or
      $exponent.Length -gt 8 -or $modulus.Length -lt 384 -or $modulus.Length -gt 1024) {
    throw 'The offline release-root key is outside the audited RSA bounds.'
  }
  $header = [byte[]]::new(24)
  [System.BitConverter]::GetBytes([uint32]0x31415352).CopyTo($header, 0)
  [System.BitConverter]::GetBytes([uint32]($modulus.Length * 8)).CopyTo($header, 4)
  [System.BitConverter]::GetBytes([uint32]$exponent.Length).CopyTo($header, 8)
  [System.BitConverter]::GetBytes([uint32]$modulus.Length).CopyTo($header, 12)
  $blob = [byte[]]::new($header.Length + $exponent.Length + $modulus.Length)
  $header.CopyTo($blob, 0)
  $exponent.CopyTo($blob, $header.Length)
  $modulus.CopyTo($blob, $header.Length + $exponent.Length)
  return [System.Convert]::ToHexString($blob)
}

function Read-D4PublicBlobInput {
  param([Parameter(Mandatory = $true)][string]$Path)
  $file = Get-D4StableFile -Path ([System.IO.Path]::GetFullPath($Path)) -Label 'The release-root public blob' -IncludeBytes
  if ($file.Length -lt 822 -or $file.Length -gt 8192) { throw 'The release-root public blob file has invalid bounds.' }
  try {
    $text = [System.Text.UTF8Encoding]::new($false, $true).GetString($file.Bytes).Trim()
    $blob = Assert-ReleaseRootPublicBlobHex -Value $text
  } finally {
    if ($null -ne $file.Bytes) { [System.Array]::Clear($file.Bytes, 0, $file.Bytes.Length) }
  }
  return [pscustomobject]@{ Path = $file.Path; Length = $file.Length; Sha256 = $file.Sha256; BlobHex = $blob }
}

function Assert-D4PrivateKeyInput {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$ExpectedPublicBlobHex
  )
  $full = Assert-RegularReleaseFile -Path ([System.IO.Path]::GetFullPath($Path)) -Label 'The offline release-root private key'
  $item = Get-Item -LiteralPath $full -Force
  if ($item.Length -lt 256 -or $item.Length -gt 64KB) { throw 'The offline private key has invalid bounds.' }
  $identity = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name
  $acl = Get-Acl -LiteralPath $full
  $rules = @($acl.Access)
  if (-not $acl.AreAccessRulesProtected -or
      -not $acl.Owner.Equals($identity, [System.StringComparison]::OrdinalIgnoreCase) -or
      $rules.Count -ne 1 -or $rules[0].IsInherited -or
      $rules[0].AccessControlType -ne [System.Security.AccessControl.AccessControlType]::Allow -or
      -not $rules[0].IdentityReference.Value.Equals($identity, [System.StringComparison]::OrdinalIgnoreCase) -or
      (($rules[0].FileSystemRights -band [System.Security.AccessControl.FileSystemRights]::FullControl) -ne
       [System.Security.AccessControl.FileSystemRights]::FullControl)) {
    throw 'The offline private key must have a protected ACL granting only the current owner full control.'
  }
  $stream = $null
  $rsa = $null
  [byte[]]$bytes = $null
  $pem = $null
  try {
    $stream = [System.IO.FileStream]::new($full, 'Open', 'Read', 'None')
    $bytes = [byte[]]::new([int]$stream.Length)
    $offset = 0
    while ($offset -lt $bytes.Length) {
      $read = $stream.Read($bytes, $offset, $bytes.Length - $offset)
      if ($read -eq 0) { throw 'The offline private key ended while it was read.' }
      $offset += $read
    }
    $fingerprint = [System.Convert]::ToHexString(
      [System.Security.Cryptography.SHA256]::HashData($bytes)
    ).ToLowerInvariant()
    $pem = [System.Text.UTF8Encoding]::new($false, $true).GetString($bytes)
    $rsa = [System.Security.Cryptography.RSA]::Create()
    $rsa.ImportFromPem($pem)
    if ($rsa.KeySize -lt 3072 -or $rsa.KeySize -gt 8192) { throw 'The offline release-root RSA key has invalid size.' }
    $actualBlob = Convert-D4RsaParametersToPublicBlobHex -Parameters ($rsa.ExportParameters($false))
    if ($actualBlob -cne $ExpectedPublicBlobHex) {
      throw 'The offline private key does not match the public blob that will be embedded in the QA build.'
    }
    return [pscustomobject]@{
      Path = $full; Length = [long]$stream.Length; PublicBlobHex = $actualBlob
      PrivateFingerprint = $fingerprint; Owner = $acl.Owner; ExclusiveAcl = $true
    }
  } finally {
    $pem = $null
    if ($null -ne $bytes) { [System.Array]::Clear($bytes, 0, $bytes.Length) }
    if ($null -ne $rsa) { $rsa.Dispose() }
    if ($null -ne $stream) { $stream.Dispose() }
  }
}

function Get-D4QaCertificate {
  param([Parameter(Mandatory = $true)][string]$Thumbprint)
  $normalized = $Thumbprint.Replace(' ', '').ToUpperInvariant()
  if ($normalized -cnotmatch '^[0-9A-F]{40}$') { throw 'The QA certificate thumbprint must be exactly 40 hexadecimal characters.' }
  $path = 'Cert:\CurrentUser\My\' + $normalized
  if (-not (Test-Path -LiteralPath $path)) { throw "The authorized QA certificate is absent from CurrentUser\My: $normalized" }
  $certificate = Get-Item -LiteralPath $path
  $now = [DateTimeOffset]::Now
  if (-not $certificate.HasPrivateKey -or $now -lt $certificate.NotBefore -or $now -gt $certificate.NotAfter) {
    throw 'The authorized QA certificate has no accessible private key or is outside its validity interval.'
  }
  $ekuOids = @($certificate.EnhancedKeyUsageList | ForEach-Object { [string]$_.ObjectId })
  if ($ekuOids.Count -gt 0 -and $ekuOids -notcontains '1.3.6.1.5.5.7.3.3') {
    throw 'The authorized QA certificate is not valid for code signing.'
  }
  $publicRsa = [System.Security.Cryptography.X509Certificates.RSACertificateExtensions]::GetRSAPublicKey($certificate)
  if ($null -eq $publicRsa) { throw 'The authorized QA certificate does not expose an RSA public key.' }
  try {
    $publicBlobHex = Convert-D4RsaParametersToPublicBlobHex -Parameters ($publicRsa.ExportParameters($false))
  } finally {
    $publicRsa.Dispose()
  }
  return [pscustomobject]@{
    Certificate = $certificate
    Thumbprint = $normalized
    Subject = $certificate.Subject
    NotBefore = $certificate.NotBefore.ToUniversalTime().ToString('o')
    NotAfter = $certificate.NotAfter.ToUniversalTime().ToString('o')
    EkuOids = $ekuOids
    CertificateSha256 = [System.Convert]::ToHexString(
      [System.Security.Cryptography.SHA256]::HashData($certificate.RawData)
    ).ToLowerInvariant()
    PublicBlobHex = $publicBlobHex
  }
}

function Get-D4ExactCustodyEntry {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $matches = @($Custody.Entries | Where-Object { [string]$_.Name -ceq $Name })
  if ($matches.Count -ne 1) { throw "$Label does not contain exactly one '$Name' member." }
  return $matches[0]
}

function Get-D4ExactFileCustodyEvidence {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)][string]$Label
  )
  [void](Assert-CodeHangarExactFileCustodyState -Custody $Custody -Label $Label)
  $members = [ordered]@{}
  foreach ($entry in @($Custody.Entries | Sort-Object -Property Name -CaseSensitive)) {
    $members[[string]$entry.Name] = [pscustomobject][ordered]@{
      bytes = [long]$entry.Length
      sha256 = [string]$entry.Sha256
    }
  }
  return [pscustomobject][ordered]@{
    schema = [string]$Custody.Schema
    contractSha256 = [string]$Custody.ContractSha256
    members = [pscustomobject]$members
  }
}

function Assert-D4QaCertificateCustodyState {
  param(
    [Parameter(Mandatory = $true)]$Expected,
    [Parameter(Mandatory = $true)][System.Security.Cryptography.RSA]$PrivateKey,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $current = Get-D4QaCertificate -Thumbprint ([string]$Expected.Thumbprint)
  foreach ($name in @('Thumbprint', 'Subject', 'NotBefore', 'NotAfter', 'CertificateSha256', 'PublicBlobHex')) {
    if ([string]$current.$name -cne [string]$Expected.$name) {
      throw "$Label certificate identity changed on $name."
    }
  }
  if ((@($current.EkuOids | Sort-Object) -join "`n") -cne (@($Expected.EkuOids | Sort-Object) -join "`n")) {
    throw "$Label certificate EKU policy changed."
  }
  $heldPublicBlob = Convert-D4RsaParametersToPublicBlobHex -Parameters ($PrivateKey.ExportParameters($false))
  if ($heldPublicBlob -cne [string]$Expected.PublicBlobHex) {
    throw "$Label retained private-key handle no longer matches the exact certificate."
  }
  return $true
}

function Assert-D4PrivateKeyAclState {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$ExpectedOwner,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $acl = Get-Acl -LiteralPath $Path
  $rules = @($acl.Access)
  if (-not $acl.AreAccessRulesProtected -or
      -not $acl.Owner.Equals($ExpectedOwner, [System.StringComparison]::OrdinalIgnoreCase) -or
      $rules.Count -ne 1 -or $rules[0].IsInherited -or
      $rules[0].AccessControlType -ne [System.Security.AccessControl.AccessControlType]::Allow -or
      -not $rules[0].IdentityReference.Value.Equals($ExpectedOwner, [System.StringComparison]::OrdinalIgnoreCase) -or
      (($rules[0].FileSystemRights -band [System.Security.AccessControl.FileSystemRights]::FullControl) -ne
       [System.Security.AccessControl.FileSystemRights]::FullControl)) {
    throw "$Label private-key ACL changed while the signing inputs were under custody."
  }
  return $true
}

function Get-D4SigningInputCustodyEvidence {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)]$Certificate,
    [Parameter(Mandatory = $true)]$SignTool
  )
  $entries = @{}
  foreach ($entry in @($Custody.Entries)) { $entries[[string]$entry.Name] = $entry }
  $fileRecord = {
    param([string]$Name, [bool]$LeafOnly)
    $entry = $entries[$Name]
    if ($null -eq $entry) { throw "The signing-input evidence is missing $Name." }
    $record = [ordered]@{
      fileName = [System.IO.Path]::GetFileName([string]$entry.Path)
      bytes = [long]$entry.Length
      sha256 = [string]$entry.Sha256
    }
    if (-not $LeafOnly) { $record['pathSha256'] = Get-CodeHangarCanonicalPathSha256 -Path ([string]$entry.Path) }
    return [pscustomobject]$record
  }
  return [pscustomobject][ordered]@{
    schema = 'codehangar/d4-signing-input-custody/1'
    contractSha256 = [string]$Custody.ContractSha256
    certificate = [pscustomobject][ordered]@{
      store = 'CurrentUser/My'
      thumbprint = [string]$Certificate.Thumbprint
      derSha256 = [string]$Certificate.CertificateSha256
      publicBlobSha256 = (Get-StringSha256 -Value ([string]$Certificate.PublicBlobHex)).ToLowerInvariant()
      ekuOids = @($Certificate.EkuOids | Sort-Object)
      privateKeyHandleHeld = $true
    }
    publicBlob = & $fileRecord 'public_blob' $false
    privateKey = & $fileRecord 'private_key' $true
    signTool = [pscustomobject][ordered]@{
      fileName = [System.IO.Path]::GetFileName([string]$entries.sign_tool.Path)
      bytes = [long]$entries.sign_tool.Length
      sha256 = [string]$entries.sign_tool.Sha256
      pathSha256 = Get-CodeHangarCanonicalPathSha256 -Path ([string]$entries.sign_tool.Path)
      sdkVersion = [string]$SignTool.SdkVersion
      fileVersion = [string]$SignTool.FileVersion
      signerThumbprint = [string]$SignTool.SignerThumbprint
    }
    manifestScript = & $fileRecord 'manifest_script' $false
    verifierScript = & $fileRecord 'verifier_script' $false
    verifierHost = & $fileRecord 'pwsh' $false
    timestampPolicy = [pscustomobject][ordered]@{
      mode = 'none-offline'
      url = $null
    }
  }
}

function Assert-D4SigningInputCustodyState {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)]$Evidence,
    [Parameter(Mandatory = $true)]$Certificate,
    [Parameter(Mandatory = $true)][System.Security.Cryptography.RSA]$CertificatePrivateKey,
    [Parameter(Mandatory = $true)]$PrivateInput,
    [Parameter(Mandatory = $true)]$SignTool,
    [Parameter(Mandatory = $true)][string]$Label
  )
  [void](Assert-CodeHangarExactFileCustodyState -Custody $Custody -Label $Label)
  $privateEntry = Get-D4ExactCustodyEntry -Custody $Custody -Name 'private_key' -Label $Label
  $publicEntry = Get-D4ExactCustodyEntry -Custody $Custody -Name 'public_blob' -Label $Label
  $signToolEntry = Get-D4ExactCustodyEntry -Custody $Custody -Name 'sign_tool' -Label $Label
  if ([string]$Custody.ContractSha256 -cne [string]$Evidence.contractSha256 -or
      [string]$privateEntry.Sha256 -cne [string]$PrivateInput.PrivateFingerprint -or
      [string]$publicEntry.Sha256 -cne [string]$Evidence.publicBlob.sha256 -or
      [string]$signToolEntry.Sha256 -cne [string]$SignTool.Sha256) {
    throw "$Label no longer matches its exact identity manifest."
  }
  [void](Assert-D4PrivateKeyAclState -Path ([string]$privateEntry.Path) `
      -ExpectedOwner ([string]$PrivateInput.Owner) -Label $Label)
  [void](Assert-D4QaCertificateCustodyState -Expected $Certificate `
      -PrivateKey $CertificatePrivateKey -Label $Label)
  $signToolSignature = Get-AuthenticodeSignature -LiteralPath ([string]$signToolEntry.Path)
  if ($signToolSignature.Status -ne [System.Management.Automation.SignatureStatus]::Valid -or
      $null -eq $signToolSignature.SignerCertificate -or
      $signToolSignature.SignerCertificate.Thumbprint.ToUpperInvariant() -cne [string]$SignTool.SignerThumbprint) {
    throw "$Label signing-tool Authenticode identity changed."
  }
  $pwshEntry = Get-D4ExactCustodyEntry -Custody $Custody -Name 'pwsh' -Label $Label
  if ((Get-AuthenticodeSignature -LiteralPath ([string]$pwshEntry.Path)).Status -ne
      [System.Management.Automation.SignatureStatus]::Valid) {
    throw "$Label verifier host is no longer validly Authenticode-signed."
  }
  return $true
}

function Resolve-D4SignTool {
  $kitsRoot = 'C:\Program Files (x86)\Windows Kits\10\bin'
  Assert-FixedLocalPathChain -Path $kitsRoot -Label 'The Windows SDK bin directory' -RequireExisting
  $candidates = @(Get-ChildItem -LiteralPath $kitsRoot -Filter signtool.exe -File -Recurse -ErrorAction Stop |
      ForEach-Object {
        if ($_.FullName -match '\\([0-9]+(?:\.[0-9]+){3})\\x64\\signtool\.exe$') {
          [pscustomobject]@{ Path = $_.FullName; SdkVersion = [version]$Matches[1] }
        }
      } | Sort-Object SdkVersion -Descending)
  if ($candidates.Count -eq 0) { throw 'No x64 Windows SDK signtool.exe was found.' }
  $path = Assert-RegularReleaseFile -Path $candidates[0].Path -Label 'The x64 Windows SDK signing tool' -RequirePe
  $signature = Get-AuthenticodeSignature -LiteralPath $path
  if ($signature.Status -ne [System.Management.Automation.SignatureStatus]::Valid -or
      $null -eq $signature.SignerCertificate -or
      $signature.SignerCertificate.Subject -notlike '*O=Microsoft Corporation*') {
    throw 'The selected Windows SDK signing tool is not validly signed by Microsoft.'
  }
  $file = Get-D4StableFile -Path $path -Label 'The x64 Windows SDK signing tool' -RequirePe
  return [pscustomobject]@{
    Path = $path
    Sha256 = $file.Sha256
    SdkVersion = $candidates[0].SdkVersion.ToString()
    FileVersion = (Get-Item -LiteralPath $path).VersionInfo.FileVersion
    SignerThumbprint = $signature.SignerCertificate.Thumbprint.ToUpperInvariant()
  }
}

function Get-D4UnsignedArtifact {
  param([Parameter(Mandatory = $true)][string]$Path, [Parameter(Mandatory = $true)][string]$Label)
  $evidence = Get-CodeHangarAuthenticodeImageEvidence -Path $Path -Label $Label
  $signature = Get-AuthenticodeSignature -LiteralPath $evidence.Path
  if ($signature.Status -ne [System.Management.Automation.SignatureStatus]::NotSigned -or
      $null -ne $signature.SignerCertificate -or $null -ne $signature.TimeStamperCertificate) {
    throw "$Label must be unsigned before the QA Authenticode step."
  }
  return $evidence
}

function Invoke-D4AuthenticodeSign {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)]$PreparedEvidence,
    [Parameter(Mandatory = $true)]$SignTool,
    [Parameter(Mandatory = $true)][string]$CertificateThumbprint,
    [Parameter(Mandatory = $true)]$Certificate,
    [Parameter(Mandatory = $true)][System.Security.Cryptography.RSA]$CertificatePrivateKey,
    [Parameter(Mandatory = $true)]$PrivateInput,
    [Parameter(Mandatory = $true)]$SigningInputCustody,
    [Parameter(Mandatory = $true)]$SigningInputEvidence,
    [Parameter(Mandatory = $true)][string]$LogPath,
    [Parameter(Mandatory = $true)][string]$OutputRoot,
    [Parameter(Mandatory = $true)][string]$Label
  )
  [void](Assert-D4SigningInputCustodyState `
      -Custody $SigningInputCustody `
      -Evidence $SigningInputEvidence `
      -Certificate $Certificate `
      -CertificatePrivateKey $CertificatePrivateKey `
      -PrivateInput $PrivateInput `
      -SignTool $SignTool `
      -Label "$Label signing inputs before spawn")
  $currentPrepared = Get-CodeHangarAuthenticodeImageEvidence -Path $Path -Label "$Label prepared input"
  if ([long]$currentPrepared.Length -ne [long]$PreparedEvidence.Length -or
      [string]$currentPrepared.Sha256 -cne [string]$PreparedEvidence.Sha256 -or
      [string]$currentPrepared.ImageSha256 -cne [string]$PreparedEvidence.ImageSha256) {
    throw "$Label prepared bytes changed before the signing child was spawned."
  }
  $signRun = Invoke-D4Process `
      -Name "$Label Authenticode signing" `
      -FilePath ([string]$SignTool.Path) `
      -Arguments @('sign', '/fd', 'SHA256', '/sha1', $CertificateThumbprint, '/s', 'My', '/d', 'Code Hangar D4 QA', $Path) `
      -WorkingDirectory ([System.IO.Path]::GetDirectoryName($Path)) `
      -LogPath $LogPath `
      -OutputRoot $OutputRoot `
      -TimeoutSeconds 60 `
      -MaximumStdoutBytes 1MB `
      -MaximumStderrBytes 1MB
  $signed = Get-CodeHangarAuthenticodeImageEvidence -Path $Path -Label $Label
  [void](Assert-PostSigningArtifactMatchesReceipt `
      -SignedEvidence $signed `
      -PreparedReceiptArtifact ([pscustomobject]@{
        file_name = $PreparedEvidence.FileName
        length = $PreparedEvidence.Length
        sha256 = $PreparedEvidence.Sha256
        authenticode_image_sha256 = $PreparedEvidence.ImageSha256
      }) `
      -Label $Label)
  $signature = Get-AuthenticodeSignature -LiteralPath $Path
  if ($signature.Status -ne [System.Management.Automation.SignatureStatus]::Valid -or
      $null -eq $signature.SignerCertificate -or
      $signature.SignerCertificate.Thumbprint.ToUpperInvariant() -cne $CertificateThumbprint -or
      [System.Convert]::ToHexString(
        [System.Security.Cryptography.SHA256]::HashData($signature.SignerCertificate.RawData)
      ).ToLowerInvariant() -cne [string]$Certificate.CertificateSha256 -or
      $null -ne $signature.TimeStamperCertificate) {
    throw "$Label does not have the exact valid, non-timestamped QA Authenticode signature."
  }
  [void](Assert-D4SigningInputCustodyState `
      -Custody $SigningInputCustody `
      -Evidence $SigningInputEvidence `
      -Certificate $Certificate `
      -CertificatePrivateKey $CertificatePrivateKey `
      -PrivateInput $PrivateInput `
      -SignTool $SignTool `
      -Label "$Label signing inputs after verification")
  return [pscustomobject]@{
    Evidence = $signed
    Status = [string]$signature.Status
    SignerThumbprint = $signature.SignerCertificate.Thumbprint.ToUpperInvariant()
    Timestamped = $false
    Log = $signRun.log
  }
}

function Convert-D4SignedArtifactReceipt {
  param([Parameter(Mandatory = $true)]$Signed, [Parameter(Mandatory = $true)][string]$OutputRoot)
  return [ordered]@{
    path = Get-D4RelativePath -Base $OutputRoot -Path $Signed.Evidence.Path
    bytes = [long]$Signed.Evidence.Length
    sha256 = $Signed.Evidence.Sha256
    authenticodeImageSha256 = $Signed.Evidence.ImageSha256
    authenticodeStatus = $Signed.Status
    signerThumbprint = $Signed.SignerThumbprint
    timestamped = [bool]$Signed.Timestamped
  }
}

function Assert-D4FinalState {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)]$Toolchain,
    [Parameter(Mandatory = $true)][string]$Head,
    [Parameter(Mandatory = $true)][string]$Branch,
    [Parameter(Mandatory = $true)][string]$Tree,
    [Parameter(Mandatory = $true)]$Snapshot,
    [Parameter(Mandatory = $true)][int]$SourceReadLockCount,
    [Parameter(Mandatory = $true)][string]$AdvisoryRoot,
    [Parameter(Mandatory = $true)]$AdvisoryState,
    [Parameter(Mandatory = $true)]$AdvisorySnapshot,
    [Parameter(Mandatory = $true)][int]$AdvisoryReadLockCount,
    [Parameter(Mandatory = $true)][string]$CargoLockSha256,
    [Parameter(Mandatory = $true)][string]$NpmLockSha256,
    [Parameter(Mandatory = $true)][string]$ValidationReceiptPath,
    [Parameter(Mandatory = $true)][string]$ValidationReceiptSha256,
    [Parameter(Mandatory = $true)]$ValidationInputCustody,
    [Parameter(Mandatory = $true)]$ValidationInputReceipt,
    [Parameter(Mandatory = $true)][string]$PublicBlobPath,
    [Parameter(Mandatory = $true)][string]$PublicBlobSha256,
    [Parameter(Mandatory = $true)][string]$PrivateKeyPath,
    [Parameter(Mandatory = $true)][string]$ExpectedPublicBlobHex,
    [Parameter(Mandatory = $true)][string]$PrivateKeyFingerprint,
    [Parameter(Mandatory = $true)][string]$ToolchainContractSha256,
    [Parameter(Mandatory = $true)]$ToolchainCustody,
    [Parameter(Mandatory = $true)]$ReleaseSourceSnapshot,
    [Parameter(Mandatory = $true)]$BuildInputCustody,
    [Parameter(Mandatory = $true)]$BuildConfigCustody,
    [Parameter(Mandatory = $true)]$SigningInputCustody,
    [Parameter(Mandatory = $true)]$SigningInputEvidence,
    [Parameter(Mandatory = $true)]$Certificate,
    [Parameter(Mandatory = $true)][System.Security.Cryptography.RSA]$CertificatePrivateKey,
    [Parameter(Mandatory = $true)]$PrivateInput,
    [Parameter(Mandatory = $true)]$SignTool
  )
  $finalHead = Get-CodeHangarCleanSourceCommit -RepoRoot $RepoRoot -Label 'D4 QA source after signing and verification'
  $finalBranch = Invoke-D4GitText -RepoRoot $RepoRoot -GitExecutable $Toolchain.Git -Arguments @('branch', '--show-current') -Label 'Final Git branch query'
  if ([string]::IsNullOrWhiteSpace($finalBranch)) { $finalBranch = '(detached)' }
  $finalTree = (Invoke-D4GitText -RepoRoot $RepoRoot -GitExecutable $Toolchain.Git -Arguments @('rev-parse', 'HEAD^{tree}') -Label 'Final Git tree query').ToLowerInvariant()
  $finalSnapshot = Get-D4TrackedSnapshot -RepoRoot $RepoRoot -GitExecutable $Toolchain.Git
  if ($finalHead -cne $Head -or $finalBranch -cne $Branch -or $finalTree -cne $Tree -or
      $finalSnapshot.Count -ne $Snapshot.Count -or
      $finalSnapshot.TrackedFilesSha256 -cne $Snapshot.TrackedFilesSha256) {
    throw 'Tracked source changed during the D4 QA build/sign/verify chain.'
  }
  if ((Get-FileHash -LiteralPath (Join-Path $RepoRoot 'Cargo.lock') -Algorithm SHA256).Hash.ToLowerInvariant() -cne $CargoLockSha256 -or
      (Get-FileHash -LiteralPath (Join-Path $RepoRoot 'package-lock.json') -Algorithm SHA256).Hash.ToLowerInvariant() -cne $NpmLockSha256) {
    throw 'A dependency lock file changed during the D4 QA custody chain.'
  }
  $validationBindings = Get-D4CurrentValidationBindings -RepoRoot $RepoRoot `
    -ExpectedHead $Head -ExpectedTree $Tree -ExpectedBranch $Branch `
    -ExpectedSourceSnapshot $Snapshot -SourceReadLockCount $SourceReadLockCount `
    -ExpectedToolchainContractSha256 $ToolchainContractSha256 `
    -ExpectedAdvisoryRoot $AdvisoryRoot -ExpectedAdvisoryState $AdvisoryState `
    -ExpectedAdvisorySnapshot $AdvisorySnapshot -AdvisoryReadLockCount $AdvisoryReadLockCount `
    -ValidationToolchain $Toolchain
  $receipt = Read-D4ValidationReceipt -Path $ValidationReceiptPath -ExpectedBindings $validationBindings
  if ($receipt.Sha256 -cne $ValidationReceiptSha256) { throw 'The copied QA validation receipt changed during the D4 QA custody chain.' }
  [void](Assert-D4ValidationInputCustodyState -Custody $ValidationInputCustody `
      -Receipt $ValidationInputReceipt -ExpectedReceiptSha256 $ValidationReceiptSha256 `
      -Label 'The original D4 QA validation input bundle at final state')
  [void](Assert-CodeHangarReleaseToolchainCustodyState -Custody $ToolchainCustody `
      -Toolchain $Toolchain -Label 'The D4 QA validation toolchain at final state')
  [void](Assert-CodeHangarReleaseSourceSnapshotState -Snapshot $ReleaseSourceSnapshot `
      -Label 'The D4 QA isolated source at final state')
  [void](Assert-CodeHangarReleaseBuildInputCustodyState -Custody $BuildInputCustody `
      -Label 'The D4 QA build inputs at final state')
  [void](Assert-CodeHangarExactFileCustodyState -Custody $BuildConfigCustody `
      -Label 'The generated D4 QA build inputs at final state')
  [void](Assert-D4SigningInputCustodyState -Custody $SigningInputCustody `
      -Evidence $SigningInputEvidence -Certificate $Certificate `
      -CertificatePrivateKey $CertificatePrivateKey -PrivateInput $PrivateInput `
      -SignTool $SignTool -Label 'The D4 QA signing inputs at final state')
  $publicEntry = Get-D4ExactCustodyEntry -Custody $SigningInputCustody -Name 'public_blob' -Label 'The D4 QA signing inputs'
  $privateEntry = Get-D4ExactCustodyEntry -Custody $SigningInputCustody -Name 'private_key' -Label 'The D4 QA signing inputs'
  if ([string]$publicEntry.Path -cne [System.IO.Path]::GetFullPath($PublicBlobPath) -or
      [string]$publicEntry.Sha256 -cne $PublicBlobSha256 -or
      [string]$privateEntry.Path -cne [System.IO.Path]::GetFullPath($PrivateKeyPath) -or
      [string]$privateEntry.Sha256 -cne $PrivateKeyFingerprint -or
      [string]$Toolchain.Evidence.contract_sha256 -cne $ToolchainContractSha256) {
    throw 'An exact D4 QA source, toolchain or signing input identity changed during the custody chain.'
  }
  return [pscustomobject]@{
    Head = $finalHead; Branch = $finalBranch; Tree = $finalTree
    TrackedFileCount = $finalSnapshot.Count
    TrackedFilesSha256 = $finalSnapshot.TrackedFilesSha256
    ToolchainContractSha256 = $Toolchain.Evidence.contract_sha256
  }
}

function Invoke-D4ProcessBehaviorSelfTest {
  $pwshPath = Join-Path $PSHOME 'pwsh.exe'
  [void](Assert-RegularReleaseFile -Path $pwshPath -Label 'The D4 process self-test PowerShell host' -RequirePe)
  $tempParent = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath()).TrimEnd(
    [System.IO.Path]::DirectorySeparatorChar
  )
  $selfTestRoot = Join-Path $tempParent "codehangar-d4-process-selftest-$([guid]::NewGuid().ToString('N'))"
  [void][System.IO.Directory]::CreateDirectory($selfTestRoot)
  $cleanupPidPaths = [System.Collections.Generic.List[string]]::new()
  try {
    Assert-FixedLocalPathChain -Path $selfTestRoot -Label 'The D4 process self-test root' -RequireExisting
    $descendantScript = Join-Path $selfTestRoot 'descendant.ps1'
    $parentScript = Join-Path $selfTestRoot 'parent.ps1'
    $outputScript = Join-Path $selfTestRoot 'output.ps1'
    $environmentScript = Join-Path $selfTestRoot 'environment.ps1'
    [System.IO.File]::WriteAllText($descendantScript, @'
param([Parameter(Mandatory = $true)][string]$PidPath)
[System.IO.File]::WriteAllText($PidPath, [string]$PID, [System.Text.UTF8Encoding]::new($false))
while ($true) { [System.Threading.Thread]::Sleep(250) }
'@, $script:D4Utf8NoBom)
    [System.IO.File]::WriteAllText($parentScript, @'
param(
  [Parameter(Mandatory = $true)][string]$PowerShellPath,
  [Parameter(Mandatory = $true)][string]$DescendantScript,
  [Parameter(Mandatory = $true)][string]$DescendantPidPath
)
$start = [System.Diagnostics.ProcessStartInfo]::new()
$start.FileName = $PowerShellPath
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
foreach ($argument in @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $DescendantScript, '-PidPath', $DescendantPidPath)) {
  [void]$start.ArgumentList.Add($argument)
}
$descendant = [System.Diagnostics.Process]::Start($start)
if ($null -eq $descendant) { throw 'Could not start the D4 timeout descendant.' }
while ($true) { [System.Threading.Thread]::Sleep(250) }
'@, $script:D4Utf8NoBom)
    [System.IO.File]::WriteAllText($outputScript, @'
param(
  [Parameter(Mandatory = $true)][ValidateSet('stdout', 'stderr')][string]$Stream,
  [Parameter(Mandatory = $true)][string]$PidPath
)
[System.IO.File]::WriteAllText($PidPath, [string]$PID, [System.Text.UTF8Encoding]::new($false))
$payload = 'x' * 16384
if ($Stream -eq 'stdout') { [Console]::Out.Write($payload) } else { [Console]::Error.Write($payload) }
while ($true) { [System.Threading.Thread]::Sleep(250) }
'@, $script:D4Utf8NoBom)
    [System.IO.File]::WriteAllText($environmentScript, @'
$names = @([Environment]::GetEnvironmentVariables('Process').Keys | ForEach-Object { [string]$_ } | Sort-Object)
[Console]::Out.Write(($names -join "`n") + "`n")
'@, $script:D4Utf8NoBom)

    $systemRoot = [System.Environment]::GetEnvironmentVariable('SystemRoot', 'Process')
    $allowedEnvironment = [ordered]@{
      SystemRoot = $systemRoot
      WINDIR = $systemRoot
      COMSPEC = [System.IO.Path]::GetFullPath((Join-Path $systemRoot 'System32\cmd.exe'))
      PATHEXT = '.COM;.EXE;.BAT;.CMD'
      TEMP = $selfTestRoot
      TMP = $selfTestRoot
      PATH = @($PSHOME, (Join-Path $systemRoot 'System32'), $systemRoot) -join [System.IO.Path]::PathSeparator
      CARGO_NET_OFFLINE = 'true'
      npm_config_offline = 'true'
      npm_config_audit = 'false'
      npm_config_fund = 'false'
      CODEHANGAR_ALLOWED_SENTINEL = 'present'
    }
    $injectedNames = @(
      'CODEHANGAR_D4_SELFTEST_ARBITRARY', 'RUSTC_BOOTSTRAP',
      'CFLAGS_X86_64_PC_WINDOWS_MSVC', 'SOURCE_DATE_EPOCH', 'VCPKG_ROOT'
    )
    $priorInjectedEnvironment = [ordered]@{}
    foreach ($name in $injectedNames) {
      $priorInjectedEnvironment[$name] = [pscustomobject]@{
        Exists = Test-Path -LiteralPath "Env:$name"
        Value = [System.Environment]::GetEnvironmentVariable($name, 'Process')
      }
      [System.Environment]::SetEnvironmentVariable($name, "blocked-$name", 'Process')
    }
    try {
      $environmentRun = Invoke-D4Process -Name 'D4 child-environment allowlist self-test' `
        -FilePath $pwshPath `
        -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $environmentScript) `
        -WorkingDirectory $selfTestRoot -TimeoutSeconds 15 `
        -MaximumStdoutBytes 16KB -MaximumStderrBytes 4KB `
        -AllowedEnvironment $allowedEnvironment -ReturnStdout
      $environmentNames = @(
        ([string]$environmentRun.stdout -split '\r?\n') |
          Where-Object { -not [string]::IsNullOrWhiteSpace($_) }
      )
      foreach ($name in $injectedNames) {
        if ($environmentNames -contains $name) {
          throw "The D4 child-environment allowlist inherited forbidden variable $name."
        }
      }
      foreach ($name in @(
          'CODEHANGAR_ALLOWED_SENTINEL', 'CARGO_NET_OFFLINE', 'npm_config_offline',
          'npm_config_audit', 'npm_config_fund'
        )) {
        if ($environmentNames -notcontains $name) {
          throw "The D4 child-environment allowlist omitted permitted policy variable $name."
        }
      }
    } finally {
      foreach ($name in $injectedNames) {
        $prior = $priorInjectedEnvironment[$name]
        [System.Environment]::SetEnvironmentVariable(
          $name,
          $(if ($prior.Exists) { [string]$prior.Value } else { $null }),
          'Process'
        )
      }
    }

    $completionPath = Join-Path $selfTestRoot 'completion.json'
    [System.IO.File]::WriteAllText($completionPath, '{"synthetic":true}', $script:D4Utf8NoBom)
    $completionLock = [System.IO.FileStream]::new(
      $completionPath,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    $descendantPidPath = Join-Path $selfTestRoot 'timeout-descendant.pid'
    $cleanupPidPaths.Add($descendantPidPath)
    $timeoutError = $null
    try {
      [void](Invoke-D4FinalizingProcess -Name 'D4 process timeout self-test' -FilePath $pwshPath `
          -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $parentScript,
            '-PowerShellPath', $pwshPath, '-DescendantScript', $descendantScript,
            '-DescendantPidPath', $descendantPidPath) `
          -WorkingDirectory $selfTestRoot -OutputRoot $selfTestRoot `
          -CompletionMarkerPath $completionPath -CompletionMarkerLock $completionLock `
          -TimeoutSeconds 3 -MaximumStdoutBytes 64KB -MaximumStderrBytes 64KB)
    } catch {
      $timeoutError = $_.Exception.Message
    } finally {
      $completionLock.Dispose()
    }
    $expectedTimeout = 'D4 process timeout self-test exceeded the non-interactive timeout of 3 seconds.'
    if ($timeoutError -cne $expectedTimeout) {
      throw "The D4 process timeout self-test returned an unexpected error: $timeoutError"
    }
    foreach ($markerName in @('completion.json', 'final-verification.json', 'FINALIZED.json')) {
      if (Test-Path -LiteralPath (Join-Path $selfTestRoot $markerName)) {
        throw "The D4 process timeout self-test left $markerName behind."
      }
    }
    if (-not (Test-Path -LiteralPath $descendantPidPath -PathType Leaf)) {
      throw 'The D4 process timeout self-test did not start its descendant.'
    }
    [int]$descendantPid = 0
    if (-not [int]::TryParse([System.IO.File]::ReadAllText($descendantPidPath).Trim(), [ref]$descendantPid) -or
        $descendantPid -le 0) {
      throw 'The D4 process timeout self-test recorded an invalid descendant PID.'
    }
    $exitDeadline = [DateTimeOffset]::UtcNow.AddSeconds(5)
    do {
      $descendantAlive = $null -ne (Get-Process -Id $descendantPid -ErrorAction SilentlyContinue)
      if ($descendantAlive) { Start-Sleep -Milliseconds 50 }
    } while ($descendantAlive -and [DateTimeOffset]::UtcNow -lt $exitDeadline)
    if ($descendantAlive) { throw 'The D4 process timeout self-test left its descendant alive.' }

    foreach ($case in @(
        [pscustomobject]@{ Stream = 'stdout'; ErrorLabel = 'standard-output' },
        [pscustomobject]@{ Stream = 'stderr'; ErrorLabel = 'standard-error' }
      )) {
      $caseName = "D4 process $($case.Stream)-cap self-test"
      $pidPath = Join-Path $selfTestRoot "$($case.Stream)-cap.pid"
      $logPath = Join-Path $selfTestRoot "$($case.Stream)-cap.log"
      $cleanupPidPaths.Add($pidPath)
      $capError = $null
      try {
        [void](Invoke-D4Process -Name $caseName -FilePath $pwshPath `
            -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $outputScript,
              '-Stream', $case.Stream, '-PidPath', $pidPath) `
            -WorkingDirectory $selfTestRoot -LogPath $logPath -OutputRoot $selfTestRoot `
            -TimeoutSeconds 15 -MaximumStdoutBytes 4096 -MaximumStderrBytes 4096)
      } catch {
        $capError = $_.Exception.Message
      }
      $expectedCapError = "$caseName exceeded its bounded $($case.ErrorLabel) allowance of 4096 bytes."
      if ($capError -cne $expectedCapError) {
        throw "The D4 process $($case.Stream) cap self-test returned an unexpected error: $capError"
      }
      if (Test-Path -LiteralPath $logPath) {
        throw "The D4 process $($case.Stream) cap self-test published a partial log."
      }
      if (-not (Test-Path -LiteralPath $pidPath -PathType Leaf)) {
        throw "The D4 process $($case.Stream) cap self-test did not start its child."
      }
      [int]$casePid = 0
      if (-not [int]::TryParse([System.IO.File]::ReadAllText($pidPath).Trim(), [ref]$casePid) -or $casePid -le 0) {
        throw "The D4 process $($case.Stream) cap self-test recorded an invalid PID."
      }
      $exitDeadline = [DateTimeOffset]::UtcNow.AddSeconds(5)
      do {
        $caseAlive = $null -ne (Get-Process -Id $casePid -ErrorAction SilentlyContinue)
        if ($caseAlive) { Start-Sleep -Milliseconds 50 }
      } while ($caseAlive -and [DateTimeOffset]::UtcNow -lt $exitDeadline)
      if ($caseAlive) { throw "The D4 process $($case.Stream) cap self-test left its child alive." }
    }
    Write-Output 'PASS: D4 process timeout killed its descendant tree, rolled back completion markers, and enforced separate stdout/stderr caps.'
  } finally {
    foreach ($pidPath in $cleanupPidPaths) {
      if (-not (Test-Path -LiteralPath $pidPath -PathType Leaf)) { continue }
      [int]$cleanupPid = 0
      if ([int]::TryParse([System.IO.File]::ReadAllText($pidPath).Trim(), [ref]$cleanupPid) -and $cleanupPid -gt 0) {
        $cleanupProcess = Get-Process -Id $cleanupPid -ErrorAction SilentlyContinue
        if ($null -ne $cleanupProcess) {
          try { $cleanupProcess.Kill($true) } catch { }
          try { [void]$cleanupProcess.WaitForExit(2000) } catch { }
          $cleanupProcess.Dispose()
        }
      }
    }
    $resolvedRoot = [System.IO.Path]::GetFullPath($selfTestRoot)
    if (-not ([System.IO.Path]::GetDirectoryName($resolvedRoot)).Equals(
        $tempParent,
        [System.StringComparison]::OrdinalIgnoreCase
      ) -or
      -not ([System.IO.Path]::GetFileName($resolvedRoot)).StartsWith(
        'codehangar-d4-process-selftest-',
        [System.StringComparison]::Ordinal
      )) {
      throw "Refusing unsafe D4 process self-test cleanup: $resolvedRoot"
    }
    if (Test-Path -LiteralPath $resolvedRoot -PathType Container) {
      Remove-Item -LiteralPath $resolvedRoot -Recurse -Force -ErrorAction Stop
    }
  }
}

function Invoke-D4ArtifactCustodyRegressionSelfTest {
  $tempParent = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath())
  $tempRoot = [System.IO.Path]::GetFullPath((Join-Path $tempParent (
        'codehangar-d4-artifact-custody-selftest-{0}' -f [guid]::NewGuid().ToString('N')
      )))
  if (-not (Test-CodeHangarPathInside -Parent $tempParent -Child $tempRoot)) {
    throw 'The artifact-custody self-test escaped the temporary directory.'
  }
  [void][System.IO.Directory]::CreateDirectory($tempRoot)
  $sourcePath = Join-Path $tempRoot 'target.exe'
  $destinationPath = Join-Path $tempRoot 'accepted.exe'
  $sourceA = Join-Path $PSHOME 'pwsh.exe'
  $sourceB = Join-Path $env:SystemRoot 'System32\where.exe'
  $custody = $null
  try {
    [System.IO.File]::Copy($sourceA, $sourcePath, $false)
    $hashA = (Get-FileHash -LiteralPath $sourcePath -Algorithm SHA256).Hash.ToLowerInvariant()
    $hashB = (Get-FileHash -LiteralPath $sourceB -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($hashA -ceq $hashB) { throw 'The artifact-custody A/B fixtures unexpectedly have identical bytes.' }
    $custody = Open-CodeHangarExactFileCustody `
      -Schema 'codehangar/d4-artifact-custody-selftest/1' `
      -Label 'The synthetic D4 target artifact' `
      -Files @([pscustomobject]@{
          Name = 'artifact'; Path = $sourcePath; Label = 'The synthetic D4 target artifact A'
        })
    $swapRejected = $false
    try {
      [System.IO.File]::Copy($sourceB, $sourcePath, $true)
    } catch [System.IO.IOException] {
      $swapRejected = $true
    }
    if (-not $swapRejected) {
      throw 'The exact target-artifact custody allowed A to be swapped for B.'
    }
    $copied = Copy-D4NewFile -SourceCustody $custody -CustodyName 'artifact' `
      -DestinationPath $destinationPath -Label 'The synthetic accepted D4 artifact' -RequirePe
    if ([string]$copied.Sha256 -cne $hashA) {
      throw 'The custody-bound artifact copy did not preserve exact artifact A.'
    }
    $createNewRejected = $false
    try {
      [void](Copy-D4NewFile -SourceCustody $custody -CustodyName 'artifact' `
          -DestinationPath $destinationPath -Label 'The duplicate synthetic accepted D4 artifact' -RequirePe)
    } catch {
      $createNewRejected = $true
    }
    if (-not $createNewRejected -or
        (Get-FileHash -LiteralPath $destinationPath -Algorithm SHA256).Hash.ToLowerInvariant() -cne $hashA) {
      throw 'The custody-bound CreateNew regression overwrote or accepted an existing destination.'
    }
    Close-CodeHangarExactFileCustody -Custody $custody
    $custody = $null
    [System.IO.File]::Copy($sourceB, $sourcePath, $true)
    if ((Get-FileHash -LiteralPath $sourcePath -Algorithm SHA256).Hash.ToLowerInvariant() -cne $hashB -or
        (Get-FileHash -LiteralPath $destinationPath -Algorithm SHA256).Hash.ToLowerInvariant() -cne $hashA) {
      throw 'Replacing the released target path changed the already accepted artifact A.'
    }
    if (Test-Path -LiteralPath (Join-Path $tempRoot 'FINALIZED.json')) {
      throw 'The failed synthetic custody path published a finalization marker.'
    }
    Write-Output 'PASS: exact target artifact A remained locked/copy-bound; swap B and CreateNew overwrite were rejected.'
  } finally {
    Close-CodeHangarExactFileCustody -Custody $custody
    if ([System.IO.Directory]::Exists($tempRoot)) {
      $resolved = [System.IO.Path]::GetFullPath($tempRoot)
      if (-not (Test-CodeHangarPathInside -Parent $tempParent -Child $resolved) -or
          [System.IO.Path]::GetFileName($resolved) -cnotmatch '^codehangar-d4-artifact-custody-selftest-[0-9a-f]{32}$') {
        throw 'The artifact-custody self-test refused to clean an unexpected path.'
      }
      [System.IO.Directory]::Delete($resolved, $true)
    }
  }
}

function Invoke-D4ValidationEvidenceRegressionSelfTest {
  $secretName = 'CODEHANGAR_D4_SELFTEST_SECRET'
  $secretPrior = [System.Environment]::GetEnvironmentVariable($secretName, 'Process')
  $hadSecretPrior = Test-Path -LiteralPath "Env:\$secretName"
  $suspended = @()
  try {
    [System.Environment]::SetEnvironmentVariable($secretName, 'synthetic-secret-material', 'Process')
    $suspended = @(Suspend-D4SensitiveEnvironment)
    if (-not [string]::IsNullOrEmpty([System.Environment]::GetEnvironmentVariable($secretName, 'Process')) -or
        @($suspended | Where-Object Name -CEQ $secretName).Count -ne 1) {
      throw 'The sensitive-environment regression did not remove the synthetic secret.'
    }
    Restore-D4SensitiveEnvironment -Materials $suspended
    $suspended = @()
    if ([System.Environment]::GetEnvironmentVariable($secretName, 'Process') -cne 'synthetic-secret-material') {
      throw 'The sensitive-environment regression did not restore the synthetic secret.'
    }
  } finally {
    if ($suspended.Count -ne 0) { Restore-D4SensitiveEnvironment -Materials $suspended }
    if ($hadSecretPrior) {
      [System.Environment]::SetEnvironmentVariable($secretName, $secretPrior, 'Process')
    } else {
      [System.Environment]::SetEnvironmentVariable($secretName, $null, 'Process')
    }
  }
  $duplicateRejected = $false
  try { [void](ConvertFrom-D4StrictJsonText -Text '{"value":1,"value":2}' -Label 'Synthetic duplicate JSON') } catch { $duplicateRejected = $true }
  if (-not $duplicateRejected) { throw 'The strict verifier-result JSON regression accepted a duplicate property.' }
  $validResultBody = [ordered]@{
    schema = 'codehangar/d4-qa-independent-verification/1'; verifiedAtUtc = '2026-10-11T00:00:00Z'
    receiptSha256 = ('11' * 32); releaseId = ('22' * 32); manifestSha256 = ('33' * 32)
    parentSha256 = ('44' * 32); helperSha256 = ('55' * 32); verifierSha256 = ('66' * 32)
    certificateThumbprint = ('AA' * 20); authenticode = 'Valid'; timestamped = $false
    mode = 'complete'; completionVerified = $true
  }
  $validResult = ConvertFrom-D4StrictJsonText -Text ($validResultBody | ConvertTo-Json -Compress) `
    -Label 'Synthetic real verifier-result JSON'
  if ($validResult.verifiedAtUtc -isnot [string]) {
    throw 'The strict verifier-result JSON regression did not preserve verifiedAtUtc as a JSON string.'
  }
  Assert-D4IndependentVerificationResult -Result $validResult -ExpectedMode complete -ExpectedCompletionVerified $true `
    -ReceiptSha256 ('11' * 32) -ReleaseId ('22' * 32) -ManifestSha256 ('33' * 32) `
    -ParentSha256 ('44' * 32) -HelperSha256 ('55' * 32) -VerifierSha256 ('66' * 32) `
    -CertificateThumbprint ('AA' * 20) -Label 'Synthetic valid verifier result'
  $falseGreen = $validResult | Select-Object *
  $falseGreen.completionVerified = 'true'
  $falseGreenRejected = $false
  try {
    Assert-D4IndependentVerificationResult -Result $falseGreen -ExpectedMode complete -ExpectedCompletionVerified $true `
      -ReceiptSha256 ('11' * 32) -ReleaseId ('22' * 32) -ManifestSha256 ('33' * 32) `
      -ParentSha256 ('44' * 32) -HelperSha256 ('55' * 32) -VerifierSha256 ('66' * 32) `
      -CertificateThumbprint ('AA' * 20) -Label 'Synthetic false-green verifier result'
  } catch { $falseGreenRejected = $true }
  if (-not $falseGreenRejected) { throw 'The verifier-result regression accepted a string completionVerified value.' }
  $wrongHash = $validResult | Select-Object *
  $wrongHash.manifestSha256 = ('77' * 32)
  $wrongHashRejected = $false
  try {
    Assert-D4IndependentVerificationResult -Result $wrongHash -ExpectedMode complete -ExpectedCompletionVerified $true `
      -ReceiptSha256 ('11' * 32) -ReleaseId ('22' * 32) -ManifestSha256 ('33' * 32) `
      -ParentSha256 ('44' * 32) -HelperSha256 ('55' * 32) -VerifierSha256 ('66' * 32) `
      -CertificateThumbprint ('AA' * 20) -Label 'Synthetic wrong-hash verifier result'
  } catch { $wrongHashRejected = $true }
  if (-not $wrongHashRejected) { throw 'The verifier-result regression accepted a mismatched manifest hash.' }

  $attestationCompletion = [pscustomobject][ordered]@{
    schema = 'codehangar/d4-qa-completion/1'; completedAtUtc = '2026-10-11T00:00:00.0000000+00:00'
    label = 'synthetic-d4'; qaOnly = $true; installer = $false
    postSigningReceipt = [pscustomobject]@{ sha256 = ('11' * 32) }
    independentVerification = [pscustomobject]@{
      sha256 = ('22' * 32); log = [pscustomobject]@{ sha256 = ('33' * 32) }; mode = 'pre-completion'; passed = $true
    }
    source = [pscustomobject]@{
      head = ('44' * 20); tree = ('55' * 20); trackedFilesSha256 = ('66' * 32)
      cleanAfterIndependentVerification = $true
    }
    manualTest = [pscustomobject]@{ performed = $false; syntheticProjectRecorded = $true }
    releaseId = ('77' * 32); certificateThumbprint = ('AA' * 20); toolchainContractSha256 = ('88' * 32)
    validationReceiptRevalidated = $true; releaseInputsRevalidated = $true; artifactsRevalidated = $true
  }
  $attestationRsa = [System.Security.Cryptography.RSA]::Create()
  $attestationRsa.KeySize = 2048
  $attestationCertificate = $null
  $attestationPublicRsa = $null
  [byte[]]$attestationPayload = $null
  [byte[]]$attestationSignature = $null
  [byte[]]$mutatedPayload = $null
  try {
    $request = [System.Security.Cryptography.X509Certificates.CertificateRequest]::new(
      'CN=CodeHangar D4 synthetic self-test',
      $attestationRsa,
      [System.Security.Cryptography.HashAlgorithmName]::SHA256,
      [System.Security.Cryptography.RSASignaturePadding]::Pkcs1
    )
    $attestationCertificate = $request.CreateSelfSigned(
      [DateTimeOffset]::UtcNow.AddMinutes(-1),
      [DateTimeOffset]::UtcNow.AddMinutes(5)
    )
    $attestation = New-D4CompletionAttestation -Completion $attestationCompletion `
      -ValidationReceiptSha256 ('99' * 32) -Certificate $attestationCertificate `
      -CertificateThumbprint ('AA' * 20)
    if ([string]$attestation.schema -cne 'codehangar/d4-qa-completion-attestation/1' -or
        [string]$attestation.algorithm -cne 'RSA-PSS-SHA256' -or
        [string]$attestation.signerThumbprint -cne ('AA' * 20) -or
        [string]$attestation.signatureHex -cnotmatch '^[0-9a-f]{512}$') {
      throw 'The completion-attestation regression did not create the strict signed record.'
    }
    $attestationPayload = Get-D4CompletionAttestationPayload -Completion $attestationCompletion `
      -ValidationReceiptSha256 ('99' * 32)
    $attestationSignature = [System.Convert]::FromHexString([string]$attestation.signatureHex)
    $attestationPublicRsa = [System.Security.Cryptography.X509Certificates.RSACertificateExtensions]::GetRSAPublicKey($attestationCertificate)
    if (-not $attestationPublicRsa.VerifyData(
        $attestationPayload,
        $attestationSignature,
        [System.Security.Cryptography.HashAlgorithmName]::SHA256,
        [System.Security.Cryptography.RSASignaturePadding]::Pss
      )) {
      throw 'The completion-attestation regression could not verify its authentic payload.'
    }
    $attestationCompletion.label = 'mutated-d4'
    $mutatedPayload = Get-D4CompletionAttestationPayload -Completion $attestationCompletion `
      -ValidationReceiptSha256 ('99' * 32)
    if ($attestationPublicRsa.VerifyData(
        $mutatedPayload,
        $attestationSignature,
        [System.Security.Cryptography.HashAlgorithmName]::SHA256,
        [System.Security.Cryptography.RSASignaturePadding]::Pss
      )) {
      throw 'The completion-attestation regression accepted a mutated completion payload.'
    }
  } finally {
    if ($null -ne $attestationPayload) { [System.Array]::Clear($attestationPayload, 0, $attestationPayload.Length) }
    if ($null -ne $attestationSignature) { [System.Array]::Clear($attestationSignature, 0, $attestationSignature.Length) }
    if ($null -ne $mutatedPayload) { [System.Array]::Clear($mutatedPayload, 0, $mutatedPayload.Length) }
    if ($null -ne $attestationPublicRsa) { $attestationPublicRsa.Dispose() }
    if ($null -ne $attestationCertificate) { $attestationCertificate.Dispose() }
    $attestationRsa.Dispose()
  }

  $fixtureHead = '11' * 20
  $fixtureTree = '22' * 20
  $fixtureBaselineSha = '33' * 32
  $fixtureBinding = [pscustomobject]([ordered]@{
      sourceHead = $fixtureHead
      sourceTree = $fixtureTree
      sourceBranch = 'fixture/main'
      trackedFilesSha256 = ('44' * 32)
      sourceCommitBlobInventorySha256 = ('45' * 32)
      sourceGitObjectFormat = 'sha1'
      trackedFileCount = 3
      readLockCount = 3
      packageLockSha256 = ('55' * 32)
      cargoLockSha256 = ('66' * 32)
      toolchainContractSha256 = ('77' * 32)
      pwshSha256 = ('88' * 32)
      npmCliSha256 = ('99' * 32)
      cargoAuditExecutableSha256 = ('aa' * 32)
      cargoAdvisoryDbHead = ('ab' * 20)
      cargoAdvisoryDbTree = ('bc' * 20)
      cargoAdvisoryDbTrackedFilesSha256 = ('cd' * 32)
      cargoAdvisoryDbCommitBlobInventorySha256 = ('ce' * 32)
      cargoAdvisoryDbGitObjectFormat = 'sha1'
      cargoAdvisoryDbTrackedFileCount = 4
      cargoAdvisoryDbReadLockCount = 4
      webView2InstallerSha256 = ('de' * 32)
    })
  $fixtureBuildInputs = [ordered]@{
    schema = 'codehangar/release-build-inputs/3'
    cargo_home_mode = 'isolated-lockfile-materialized'
    cargo_config_state = 'absent-continuously-watched'
    target_mode = 'fresh-random-source-snapshot'
    runtime_closure_file_count = [long]17
    runtime_closure_sha256 = ('a1' * 32)
    npm_runtime_file_count = [long]9
    npm_runtime_sha256 = ('a2' * 32)
    source_cargo_home_path_sha256 = ('b0' * 32)
    cargo_cache_file_count = [long]3
    cargo_cache_sha256 = ('b1' * 32)
    cargo_index_file_count = [long]4
    cargo_index_sha256 = ('b2' * 32)
    cargo_source_file_count = [long]5
    cargo_source_sha256 = ('b3' * 32)
    dependency_file_count = [long]11
    dependency_sha256 = ('a3' * 32)
    npm_config_sha256 = ('b4' * 32)
    rust_sysroot_path_sha256 = ('b5' * 32)
    rust_sysroot_file_count = [long]6
    rust_sysroot_sha256 = ('b6' * 32)
    msvc_root_path_sha256 = ('b7' * 32)
    msvc_file_count = [long]7
    msvc_sha256 = ('b8' * 32)
    windows_sdk_root_path_sha256 = ('b9' * 32)
    windows_sdk_version = '10.0.26100.0'
    windows_sdk_file_count = [long]8
    windows_sdk_sha256 = ('ba' * 32)
    nsis_file_count = [long]2
    nsis_sha256 = ('bb' * 32)
    compiler_sha256 = ('bc' * 32)
    linker_sha256 = ('bd' * 32)
    librarian_sha256 = ('be' * 32)
    resource_compiler_sha256 = ('bf' * 32)
    manifest_tool_sha256 = ('c0' * 32)
    environment_sha256 = ('c1' * 32)
  }
  $fixtureBuildInputs.contract_sha256 = Get-StringSha256 -Value ($fixtureBuildInputs | ConvertTo-Json -Compress)
  $fixtureReceiptBinding = [pscustomobject]([ordered]@{
      sourceHead = $fixtureBinding.sourceHead
      sourceTree = $fixtureBinding.sourceTree
      sourceBranch = $fixtureBinding.sourceBranch
      trackedFilesSha256 = $fixtureBinding.trackedFilesSha256
      sourceCommitBlobInventorySha256 = ('45' * 32)
      sourceGitObjectFormat = 'sha1'
      trackedFileCount = $fixtureBinding.trackedFileCount
      readLockCount = $fixtureBinding.readLockCount
      readLocksHeldThroughout = $true
      sourceSnapshotMode = 'exact-commit-blob-verified-detached-worktree'
      sourceWorktreeRemovedBeforeReceiptPublication = $true
      packageLockSha256 = $fixtureBinding.packageLockSha256
      cargoLockSha256 = $fixtureBinding.cargoLockSha256
      toolchainContractSha256 = $fixtureBinding.toolchainContractSha256
      pwshSha256 = $fixtureBinding.pwshSha256
      npmCliSha256 = $fixtureBinding.npmCliSha256
      cargoAuditExecutableSha256 = $fixtureBinding.cargoAuditExecutableSha256
      toolTrustBoundary = 'hash-bound local tools and runtime closures; authorship not authenticated'
      runtimeClosureSha256 = $fixtureBuildInputs.runtime_closure_sha256
      runtimeClosureFileCount = $fixtureBuildInputs.runtime_closure_file_count
      npmRuntimeClosureSha256 = $fixtureBuildInputs.npm_runtime_sha256
      npmRuntimeFileCount = $fixtureBuildInputs.npm_runtime_file_count
      toolCustodyHeldThroughReceiptPublication = $true
      buildInputContractSha256 = $fixtureBuildInputs.contract_sha256
      dependencyTreeSha256 = $fixtureBuildInputs.dependency_sha256
      dependencyFileCount = $fixtureBuildInputs.dependency_file_count
      buildInputs = [pscustomobject]$fixtureBuildInputs
      cargoAdvisoryDbHead = $fixtureBinding.cargoAdvisoryDbHead
      cargoAdvisoryDbTree = $fixtureBinding.cargoAdvisoryDbTree
      cargoAdvisoryDbTrackedFilesSha256 = $fixtureBinding.cargoAdvisoryDbTrackedFilesSha256
      cargoAdvisoryDbCommitBlobInventorySha256 = ('ce' * 32)
      cargoAdvisoryDbGitObjectFormat = 'sha1'
      cargoAdvisoryDbTrackedFileCount = $fixtureBinding.cargoAdvisoryDbTrackedFileCount
      cargoAdvisoryDbReadLockCount = $fixtureBinding.cargoAdvisoryDbReadLockCount
      cargoAdvisoryDbReadLocksHeldThroughout = $true
      cargoAdvisoryDbSnapshotMode = 'exact-commit-blob-verified-detached-worktree'
      cargoAdvisoryDbWorktreeRemovedBeforeReceiptPublication = $true
      cargoAuditReportedDbCommit = $null
      webView2InstallerSha256 = $fixtureBinding.webView2InstallerSha256
      npmAuditNetworkMode = 'package-manager-offline-only'
      cargoAuditNetworkMode = 'package-manager-offline-only'
      networkEnforcement = 'package-manager-offline-only; OS egress not proven'
      evidence = $null
    })
  $fixtureHeader = (@(
      'Code Hangar canonical QA validation campaign',
      "QA validation source HEAD: $($fixtureBinding.sourceHead)",
      "QA validation source tree: $($fixtureBinding.sourceTree)",
      "QA validation source branch: $($fixtureBinding.sourceBranch)",
      "QA validation tracked source SHA-256: $($fixtureBinding.trackedFilesSha256)",
      "QA validation source commit blob inventory SHA-256: $($fixtureReceiptBinding.sourceCommitBlobInventorySha256)",
      "QA validation source Git object format: $($fixtureReceiptBinding.sourceGitObjectFormat)",
      "QA validation package-lock.json SHA-256: $($fixtureBinding.packageLockSha256)",
      "QA validation Cargo.lock SHA-256: $($fixtureBinding.cargoLockSha256)",
      "QA validation release toolchain SHA-256: $($fixtureBinding.toolchainContractSha256)",
      "QA validation pwsh SHA-256: $($fixtureBinding.pwshSha256)",
      "QA validation npm CLI SHA-256: $($fixtureBinding.npmCliSha256)",
      "QA validation cargo-audit SHA-256: $($fixtureBinding.cargoAuditExecutableSha256)",
      "QA validation runtime closure SHA-256: $($fixtureReceiptBinding.runtimeClosureSha256)",
      "QA validation runtime closure files: $($fixtureReceiptBinding.runtimeClosureFileCount)",
      "QA validation npm runtime closure SHA-256: $($fixtureReceiptBinding.npmRuntimeClosureSha256)",
      "QA validation npm runtime files: $($fixtureReceiptBinding.npmRuntimeFileCount)",
      "QA validation build-input contract SHA-256: $($fixtureReceiptBinding.buildInputContractSha256)",
      "QA validation dependency tree SHA-256: $($fixtureReceiptBinding.dependencyTreeSha256)",
      "QA validation dependency files: $($fixtureReceiptBinding.dependencyFileCount)",
      "QA validation cargo advisory DB HEAD: $($fixtureBinding.cargoAdvisoryDbHead)",
      "QA validation cargo advisory DB tree: $($fixtureBinding.cargoAdvisoryDbTree)",
      "QA validation cargo advisory DB tracked SHA-256: $($fixtureBinding.cargoAdvisoryDbTrackedFilesSha256)",
      "QA validation cargo advisory DB commit blob inventory SHA-256: $($fixtureReceiptBinding.cargoAdvisoryDbCommitBlobInventorySha256)",
      "QA validation cargo advisory DB Git object format: $($fixtureReceiptBinding.cargoAdvisoryDbGitObjectFormat)",
      "QA validation cargo advisory DB read locks: $($fixtureBinding.cargoAdvisoryDbReadLockCount)/$($fixtureBinding.cargoAdvisoryDbTrackedFileCount)",
      "QA validation WebView2 installer SHA-256: $($fixtureBinding.webView2InstallerSha256)",
      "QA validation tracked source read locks: $($fixtureBinding.readLockCount)/$($fixtureBinding.trackedFileCount)"
    ) -join "`n") + "`n"
  $validLocalCi = $fixtureHeader + @"
Local packaging preflight passed. No build or packaging command was run.
Connector packaging preflight passed. No build or packaging command was run.
Perf baseline written to .local/perf-baseline.json with SHA-256 $fixtureBaselineSha for source $fixtureHead / tree $fixtureTree (2 steps, 300 ms total).
Local CI passed.
Connector packaging preflight passed. No build or packaging command was run.
Perf gate passed against baseline SHA-256 $fixtureBaselineSha, source $fixtureHead / tree ${fixtureTree}: no step exceeded both 2x and +5000 ms; total 250 ms vs baseline 300 ms (limit 450 ms).
Local CI passed.
"@
  $valid = @(
    [pscustomobject]@{ Name = 'localCi'; Text = $validLocalCi; Contract = 'local-ci-measure-perfgate-source-bound/3' },
    [pscustomobject]@{ Name = 'connectorBuild'; Text = $fixtureHeader + "Connector frontend capability check passed (3 text assets).`n"; Contract = 'connector-capability-source-bound/2' },
    [pscustomobject]@{ Name = 'npmAuditVulnerabilities'; Text = '{"auditReportVersion":2,"vulnerabilities":{},"metadata":{"vulnerabilities":{"info":0,"low":0,"moderate":0,"high":0,"critical":0,"total":0}}}'; Contract = 'npm-audit-zero-raw-json-lock-bound/2' },
    [pscustomobject]@{ Name = 'cargoAuditVulnerabilities'; Text = '{"database":{"last-commit":null},"vulnerabilities":{"found":false,"count":0,"list":[]}}'; Contract = 'cargo-audit-zero-raw-json-lock-db-bound/2' }
  )
  foreach ($fixture in $valid) {
    [byte[]]$bytes = $script:D4Utf8NoBom.GetBytes($fixture.Text)
    try {
      $content = Assert-D4ValidationEvidenceContent -Name $fixture.Name -Bytes $bytes -Binding $fixtureReceiptBinding
      if ([string]$content.Contract -cne $fixture.Contract) {
        throw "Validation evidence contract regression failed for $($fixture.Name)."
      }
    } finally {
      [System.Array]::Clear($bytes, 0, $bytes.Length)
    }
  }
  [byte[]]$cargoCommitBytes = $script:D4Utf8NoBom.GetBytes(
    ('{"database":{"last-commit":"' + $fixtureBinding.cargoAdvisoryDbHead + '"},"vulnerabilities":{"found":false,"count":0,"list":[]}}')
  )
  try {
    $cargoCommitContent = Assert-D4ValidationEvidenceContent `
      -Name 'cargoAuditVulnerabilities' -Bytes $cargoCommitBytes -Binding $fixtureReceiptBinding
    if ([string]$cargoCommitContent.Contract -cne 'cargo-audit-zero-raw-json-lock-db-bound/2' -or
        [string]$cargoCommitContent.AdvisoryDatabaseCommit -cne [string]$fixtureBinding.cargoAdvisoryDbHead) {
      throw 'The cargo-audit commit-bound regression did not accept the exact advisory database HEAD.'
    }
  } finally {
    [System.Array]::Clear($cargoCommitBytes, 0, $cargoCommitBytes.Length)
  }

  $invalid = @(
    [pscustomobject]@{ Name = 'localCi'; Text = "Local CI passed.`ntrailing failure" },
    [pscustomobject]@{ Name = 'connectorBuild'; Text = "Connector frontend capability check passed (3 text assets).`n" },
    [pscustomobject]@{ Name = 'localCi'; Text = $validLocalCi.Replace($fixtureBinding.trackedFilesSha256, ('ef' * 32)) },
    [pscustomobject]@{
      Name = 'localCi'
      Text = $validLocalCi.Replace(
        "Perf gate passed against baseline SHA-256 $fixtureBaselineSha",
        "Perf gate passed against baseline SHA-256 $('44' * 32)")
    },
    [pscustomobject]@{ Name = 'localCi'; Text = (('-----BEGIN ' + 'PRIVATE KEY-----') + "`nLocal CI passed.") },
    [pscustomobject]@{ Name = 'connectorBuild'; Text = $fixtureHeader + 'Connector frontend capability check passed (0 text assets).' },
    [pscustomobject]@{ Name = 'npmAuditVulnerabilities'; Text = '{"auditReportVersion":2,"vulnerabilities":{},"metadata":{"vulnerabilities":{"info":"0","low":0,"moderate":0,"high":0,"critical":0,"total":0}}}' },
    [pscustomobject]@{ Name = 'cargoAuditVulnerabilities'; Text = '{"database":{"last-commit":null},"vulnerabilities":{"found":true,"count":0,"list":[]}}' },
    [pscustomobject]@{ Name = 'cargoAuditVulnerabilities'; Text = '{"database":{"last-commit":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},"vulnerabilities":{"found":false,"count":0,"list":[]}}' }
  )
  foreach ($fixture in $invalid) {
    [byte[]]$bytes = $script:D4Utf8NoBom.GetBytes($fixture.Text)
    $rejected = $false
    try {
      [void](Assert-D4ValidationEvidenceContent -Name $fixture.Name -Bytes $bytes -Binding $fixtureReceiptBinding)
    } catch {
      $rejected = $true
    } finally {
      [System.Array]::Clear($bytes, 0, $bytes.Length)
    }
    if (-not $rejected) { throw "Invalid validation evidence was accepted for $($fixture.Name)." }
  }

  $tempParent = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath())
  $tempRoot = [System.IO.Path]::GetFullPath((Join-Path $tempParent ("codehangar-d4-source-lock-selftest-{0}" -f [guid]::NewGuid().ToString('N'))))
  if (-not (Test-CodeHangarPathInside -Parent $tempParent -Child $tempRoot)) { throw 'The source-lock self-test escaped the temporary directory.' }
  [void][System.IO.Directory]::CreateDirectory($tempRoot)
  $locks = @()
  $validationBundleA = $null
  $validationBundleB = $null
  $unexpectedBundle = $null
  try {
    $validationTexts = [ordered]@{
      localCi = $validLocalCi
      connectorBuild = $fixtureHeader + "Connector frontend capability check passed (2 text assets).`n"
      npmAuditVulnerabilities = '{"auditReportVersion":2,"vulnerabilities":{},"metadata":{"vulnerabilities":{"info":0,"low":0,"moderate":0,"high":0,"critical":0,"total":0}}}'
      cargoAuditVulnerabilities = '{"database":{"last-commit":null},"vulnerabilities":{"found":false,"count":0,"list":[]}}'
    }
    $leafNames = [ordered]@{
      localCi = 'local-ci.log'; connectorBuild = 'connector-build.log'
      npmAuditVulnerabilities = 'npm-audit.json'; cargoAuditVulnerabilities = 'cargo-audit.json'
    }
    $receiptEvidence = [ordered]@{}
    $boundEvidence = [ordered]@{}
    foreach ($name in $validationTexts.Keys) {
      $path = Join-Path $tempRoot $leafNames[$name]
      [System.IO.File]::WriteAllText($path, [string]$validationTexts[$name], $script:D4Utf8NoBom)
      $evidence = Get-D4StableFile -Path $path -Label "Synthetic builder validation evidence $name"
      $receiptEvidence[$name] = [ordered]@{ path = $leafNames[$name]; sha256 = $evidence.Sha256 }
      $boundEvidence[$name] = [ordered]@{ bytes = $evidence.Length; sha256 = $evidence.Sha256 }
    }
    $fixtureReceiptBinding.evidence = [pscustomobject]$boundEvidence
    $receiptObject = [ordered]@{
      schema = 'codehangar/qa-validation-receipt/3'
      sourceHead = $fixtureBinding.sourceHead
      sourceTree = $fixtureBinding.sourceTree
      companion_bindings = $fixtureReceiptBinding
      results = [ordered]@{
        localCi = 'passed'; connectorBuild = 'passed'
        npmAuditVulnerabilities = 0; cargoAuditVulnerabilities = 0
      }
      evidence = $receiptEvidence
    }
    $receiptPath = Join-Path $tempRoot 'validation-receipt.json'
    $validReceiptJson = $receiptObject | ConvertTo-Json -Depth 12 -Compress
    [System.IO.File]::WriteAllText($receiptPath, $validReceiptJson, $script:D4Utf8NoBom)
    $receiptASha256 = (Get-FileHash -LiteralPath $receiptPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $validationBundleA = Open-D4ValidationInputBundle -Path $receiptPath `
      -ExpectedBindings $fixtureBinding -ExpectedReceiptSha256 $receiptASha256
    $validatedReceipt = $validationBundleA.Receipt
    try {
      if ([string]$validatedReceipt.Validated.schema -cne 'codehangar/qa-validation-receipt/3' -or
          [string]$validatedReceipt.Validated.evidence.localCi.contentContract -cne 'local-ci-measure-perfgate-source-bound/3' -or
          [string]$validatedReceipt.Validated.evidence.connectorBuild.contentContract -cne 'connector-capability-source-bound/2' -or
          [string]$validatedReceipt.Validated.evidence.npmAuditVulnerabilities.contentContract -cne 'npm-audit-zero-raw-json-lock-bound/2' -or
          [string]$validatedReceipt.Validated.evidence.cargoAuditVulnerabilities.contentContract -cne 'cargo-audit-zero-raw-json-lock-db-bound/2' -or
          [string]$validatedReceipt.Validated.companion_bindings.trackedFilesSha256 -cne [string]$fixtureBinding.trackedFilesSha256 -or
          [long]$validatedReceipt.Validated.companion_bindings.evidence.localCi.bytes -ne [long]$boundEvidence.localCi.bytes -or
          $null -ne $validatedReceipt.Validated.companion_bindings.cargoAuditReportedDbCommit) {
        throw 'The builder validation-receipt regression did not preserve the complete /3 companion binding and content contracts.'
      }
      $receiptSwapRejected = $false
      try {
        [System.IO.File]::WriteAllText($receiptPath, ($validReceiptJson + ' '), $script:D4Utf8NoBom)
      } catch {
        $receiptSwapRejected = $true
      }
      $companionSwapRejected = $false
      try {
        [System.IO.File]::WriteAllText(
          (Join-Path $tempRoot $leafNames.connectorBuild),
          ($validationTexts.connectorBuild + ' '),
          $script:D4Utf8NoBom
        )
      } catch {
        $companionSwapRejected = $true
      }
      if (-not $receiptSwapRejected -or -not $companionSwapRejected) {
        throw 'The validation-bundle custody allowed receipt A or one companion to be swapped while locked.'
      }
      if (Test-Path -LiteralPath (Join-Path $tempRoot 'FINALIZED.json')) {
        throw 'The validation-bundle custody regression published a finalization marker.'
      }
    } finally {
      Close-CodeHangarExactFileCustody -Custody $validationBundleA.Custody
      Clear-D4ValidationReceiptBuffers -Receipt $validatedReceipt
    }

    [byte[]]$validReceiptBytes = $script:D4Utf8NoBom.GetBytes($validReceiptJson)
    [byte[]]$bomReceiptBytes = [byte[]]([byte[]](0xEF, 0xBB, 0xBF) + $validReceiptBytes)
    try {
      [System.IO.File]::WriteAllBytes($receiptPath, $bomReceiptBytes)
      $bomRejected = $false
      try { [void](Read-D4ValidationReceipt -Path $receiptPath -ExpectedBindings $fixtureBinding) } catch { $bomRejected = $true }
      if (-not $bomRejected) { throw 'The builder validation-receipt regression accepted a byte-order mark.' }
    } finally {
      [System.Array]::Clear($validReceiptBytes, 0, $validReceiptBytes.Length)
      [System.Array]::Clear($bomReceiptBytes, 0, $bomReceiptBytes.Length)
    }
    [System.IO.File]::WriteAllText($receiptPath, $validReceiptJson, $script:D4Utf8NoBom)

    $tamperedReceipts = @(
      $validReceiptJson.Replace(
        '{"schema":"codehangar/qa-validation-receipt/3"',
        '{"schema":"codehangar/qa-validation-receipt/3","schema":"codehangar/qa-validation-receipt/3"'),
      $validReceiptJson.Replace('codehangar/qa-validation-receipt/3', 'codehangar/qa-validation-receipt/2'),
      $validReceiptJson.Replace([string]$fixtureBinding.trackedFilesSha256, ('ef' * 32)),
      $validReceiptJson.Replace('"readLocksHeldThroughout":true', '"readLocksHeldThroughout":"true"'),
      $validReceiptJson.Replace('"npmAuditNetworkMode":"package-manager-offline-only"', '"npmAuditNetworkMode":"online"'),
      $validReceiptJson.Replace(
        'hash-bound local tools and runtime closures; authorship not authenticated',
        'local tools'),
      $validReceiptJson.Replace('"cargoAuditReportedDbCommit":null', ('"cargoAuditReportedDbCommit":"' + ('aa' * 20) + '"')),
      $validReceiptJson.Replace(
        ('"localCi":{"bytes":' + [string]$boundEvidence.localCi.bytes),
        ('"localCi":{"bytes":' + [string]([long]$boundEvidence.localCi.bytes + 1)))
    )
    foreach ($tamperedReceipt in $tamperedReceipts) {
      [System.IO.File]::WriteAllText($receiptPath, [string]$tamperedReceipt, $script:D4Utf8NoBom)
      $tamperRejected = $false
      try { [void](Read-D4ValidationReceipt -Path $receiptPath -ExpectedBindings $fixtureBinding) } catch { $tamperRejected = $true }
      if (-not $tamperRejected) { throw 'The builder validation-receipt regression accepted a stale or type-confused /3 companion binding.' }
    }

    # Construct a second, internally coherent five-file set. It is valid on its
    # own, but the out-of-band root hash for set A must reject it before a final
    # marker can be published.
    $connectorBText = $fixtureHeader + "Connector frontend capability check passed (3 text assets).`n"
    $connectorBPath = Join-Path $tempRoot $leafNames.connectorBuild
    [System.IO.File]::WriteAllText($connectorBPath, $connectorBText, $script:D4Utf8NoBom)
    $connectorBEvidence = Get-D4StableFile -Path $connectorBPath -Label 'Synthetic coherent validation evidence B'
    $receiptEvidence.connectorBuild.sha256 = $connectorBEvidence.Sha256
    $boundEvidence.connectorBuild.bytes = $connectorBEvidence.Length
    $boundEvidence.connectorBuild.sha256 = $connectorBEvidence.Sha256
    $receiptBJson = $receiptObject | ConvertTo-Json -Depth 12 -Compress
    [System.IO.File]::WriteAllText($receiptPath, $receiptBJson, $script:D4Utf8NoBom)
    $validatedB = Read-D4ValidationReceipt -Path $receiptPath -ExpectedBindings $fixtureBinding
    $receiptBSha256 = [string]$validatedB.Sha256
    Clear-D4ValidationReceiptBuffers -Receipt $validatedB
    if ($receiptBSha256 -ceq $receiptASha256) {
      throw 'The coherent validation set B unexpectedly retained receipt hash A.'
    }
    $hashARejectedSetB = $false
    $unexpectedBundle = $null
    try {
      $unexpectedBundle = Open-D4ValidationInputBundle -Path $receiptPath `
        -ExpectedBindings $fixtureBinding -ExpectedReceiptSha256 $receiptASha256
    } catch {
      $hashARejectedSetB = $true
    } finally {
      if ($null -ne $unexpectedBundle) {
        Close-CodeHangarExactFileCustody -Custody $unexpectedBundle.Custody
        Clear-D4ValidationReceiptBuffers -Receipt $unexpectedBundle.Receipt
      }
    }
    if (-not $hashARejectedSetB) {
      throw 'The coherent validation set B was accepted with out-of-band receipt hash A.'
    }
    $validationBundleB = Open-D4ValidationInputBundle -Path $receiptPath `
      -ExpectedBindings $fixtureBinding -ExpectedReceiptSha256 $receiptBSha256
    try {
      [void](Assert-D4ValidationInputCustodyState -Custody $validationBundleB.Custody `
          -Receipt $validationBundleB.Receipt -ExpectedReceiptSha256 $receiptBSha256 `
          -Label 'The coherent synthetic validation input bundle B')
      if (Test-Path -LiteralPath (Join-Path $tempRoot 'FINALIZED.json')) {
        throw 'The coherent validation A/B regression published a finalization marker.'
      }
    } finally {
      Close-CodeHangarExactFileCustody -Custody $validationBundleB.Custody
      Clear-D4ValidationReceiptBuffers -Receipt $validationBundleB.Receipt
    }

    $badLocalPath = Join-Path $tempRoot $leafNames.localCi
    [System.IO.File]::WriteAllText($badLocalPath, "Local CI passed.`nsynthetic trailing failure`n", $script:D4Utf8NoBom)
    $badLocalEvidence = Get-D4StableFile -Path $badLocalPath -Label 'Synthetic invalid local-CI evidence'
    $receiptEvidence.localCi.sha256 = $badLocalEvidence.Sha256
    $boundEvidence.localCi.bytes = $badLocalEvidence.Length
    $boundEvidence.localCi.sha256 = $badLocalEvidence.Sha256
    [System.IO.File]::WriteAllText($receiptPath, ($receiptObject | ConvertTo-Json -Depth 12 -Compress), $script:D4Utf8NoBom)
    $receiptRejected = $false
    try { [void](Read-D4ValidationReceipt -Path $receiptPath -ExpectedBindings $fixtureBinding) } catch { $receiptRejected = $true }
    if (-not $receiptRejected) { throw 'The builder validation-receipt regression accepted hash-consistent false local-CI evidence.' }

    $sourcePath = Join-Path $tempRoot 'source.txt'
    [System.IO.File]::WriteAllText($sourcePath, 'synthetic source', $script:D4Utf8NoBom)
    $evidence = Get-D4StableFile -Path $sourcePath -Label 'Synthetic source-lock fixture'
    $snapshot = [pscustomobject]@{
      Files = @([pscustomobject]@{ path = 'source.txt'; bytes = $evidence.Length; sha256 = $evidence.Sha256 })
    }
    $locks = @(Open-D4TrackedSnapshotReadLocks -RepoRoot $tempRoot -Snapshot $snapshot)
    $writeRejected = $false
    $writeStream = $null
    try {
      $writeStream = [System.IO.FileStream]::new($sourcePath, 'Open', 'Write', 'None')
    } catch [System.IO.IOException] {
      $writeRejected = $true
    } finally {
      if ($null -ne $writeStream) { $writeStream.Dispose() }
    }
    if (-not $writeRejected) { throw 'The tracked-source lock regression allowed a concurrent write.' }
  } finally {
    foreach ($bundle in @($validationBundleA, $validationBundleB, $unexpectedBundle)) {
      if ($null -eq $bundle) { continue }
      Close-CodeHangarExactFileCustody -Custody $bundle.Custody
      Clear-D4ValidationReceiptBuffers -Receipt $bundle.Receipt
    }
    foreach ($lock in @($locks)) { $lock.Dispose() }
    if ([System.IO.Directory]::Exists($tempRoot)) {
      $resolved = [System.IO.Path]::GetFullPath($tempRoot)
      if (-not (Test-CodeHangarPathInside -Parent $tempParent -Child $resolved) -or
          [System.IO.Path]::GetFileName($resolved) -cnotmatch '^codehangar-d4-source-lock-selftest-[0-9a-f]{32}$') {
        throw 'The source-lock self-test refused to clean an unexpected path.'
      }
      [System.IO.Directory]::Delete($resolved, $true)
    }
  }
}

if ($SelfTest) {
  Invoke-D4BuildStructuralSelfTest
  Invoke-D4ProcessBehaviorSelfTest
  Invoke-D4ArtifactCustodyRegressionSelfTest
  Invoke-D4ValidationEvidenceRegressionSelfTest
  Write-Output 'PASS: D4 QA process-boundary and validation-evidence regressions; no Git, build, signing or private-key command ran.'
  return
}

$repoRoot = [System.IO.Path]::GetFullPath((Split-Path -Parent $PSScriptRoot))
Assert-FixedLocalPathChain -Path $repoRoot -Label 'The D4 QA worktree' -RequireExisting
if (-not [System.IO.Path]::IsPathFullyQualified($PublicBlobPath) -or
    -not [System.IO.Path]::IsPathFullyQualified($PrivateKeyPath)) {
  throw 'The release-root public and private input paths must be fully qualified.'
}
$PublicBlobPath = [System.IO.Path]::GetFullPath($PublicBlobPath)
$PrivateKeyPath = [System.IO.Path]::GetFullPath($PrivateKeyPath)
if (Test-CodeHangarPathInside -Parent $repoRoot -Child $PrivateKeyPath) {
  throw 'The offline release-root private key must remain outside the Code Hangar worktree.'
}
$CertificateThumbprint = $CertificateThumbprint.Replace(' ', '').ToUpperInvariant()
if (-not $Preflight) {
  $ExpectedValidationReceiptSha256 = $ExpectedValidationReceiptSha256.ToLowerInvariant()
  if ($ExpectedValidationReceiptSha256 -cnotmatch '^[0-9a-f]{64}$') {
    throw '-ExpectedValidationReceiptSha256 must be exactly 64 hexadecimal characters.'
  }
}

$environmentNames = @(
  'CARGO_HOME', 'RUSTUP_HOME', 'RUSTUP_TOOLCHAIN', 'RUSTC', 'RUSTC_WRAPPER',
  'RUSTC_WORKSPACE_WRAPPER', 'RUSTFLAGS', 'RUSTDOCFLAGS', 'CARGO_ENCODED_RUSTFLAGS',
  'CARGO_TARGET_DIR', 'CARGO_NET_OFFLINE', 'CARGO_INCREMENTAL', 'CARGO_TERM_COLOR',
  'CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER', 'CC', 'CXX', 'AR',
  'CC_X86_64_PC_WINDOWS_MSVC', 'CXX_X86_64_PC_WINDOWS_MSVC', 'AR_X86_64_PC_WINDOWS_MSVC',
  'RC', 'INCLUDE', 'LIB', 'LIBPATH', 'VCINSTALLDIR', 'VCToolsInstallDir',
  'WindowsSdkDir', 'WindowsSDKVersion', 'UniversalCRTSdkDir', 'UCRTVersion', 'OPENSSL_RUST_USE_NASM', 'PATH',
  'npm_config_offline', 'npm_config_audit', 'npm_config_fund',
  'npm_config_userconfig', 'npm_config_globalconfig',
  'CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX'
)
$priorEnvironment = @{}
foreach ($name in $environmentNames) {
  $priorEnvironment[$name] = [pscustomobject]@{
    Exists = Test-Path -LiteralPath "Env:\$name"
    Value = [System.Environment]::GetEnvironmentVariable($name, 'Process')
  }
}
$packagingLock = $null
$toolchainCustody = $null
$releaseSourceSnapshot = $null
$buildInputCustody = $null
$buildConfigCustody = $null
$validationInputCustody = $null
$validation = $null
$signingInputCustody = $null
$signingInputEvidence = $null
$certificate = $null
$certificatePrivateKeyCustody = $null
$preparedParentCustody = $null
$preparedHelperCustody = $null
$preparedVerifierCustody = $null
$artifactReadLocks = [System.Collections.Generic.List[System.IDisposable]]::new()
$sourceReadLocks = @()
$advisoryReadLocks = @()
$originalLocation = [string](Get-Location)
$pipelineSensitiveEnvironment = @()

try {
  $pipelineSensitiveEnvironment = @(Suspend-D4SensitiveEnvironment)
  $script:D4InheritedSensitiveMaterial = @($pipelineSensitiveEnvironment)
  $packagingLock = Enter-WorktreePackagingLock -RepoRoot $repoRoot
  $toolchainCustody = Open-CodeHangarReleaseToolchainCustody -RepoRoot $repoRoot
  $toolchain = Get-CodeHangarReleaseToolchain -RepoRoot $repoRoot
  [void](Assert-CodeHangarReleaseToolchainCustodyState -Custody $toolchainCustody `
      -Toolchain $toolchain -Label 'The D4 QA validation toolchain before source capture')
  if ($Preflight) {
    $head = Get-CodeHangarCleanSourceCommit -RepoRoot $repoRoot -Label 'D4 QA preflight source'
  } else {
    Assert-D4Label -Value $Label
    if ([string]::IsNullOrWhiteSpace($QaIdentifier)) { $QaIdentifier = "local.codehangar.qa-d4-$Label" }
    Assert-D4Identifier -Value $QaIdentifier
    $head = Get-CodeHangarCleanSourceCommit -RepoRoot $repoRoot -Label 'D4 QA source'
  }
  $certificate = Get-D4QaCertificate -Thumbprint $CertificateThumbprint
  $certificatePrivateKeyCustody = [System.Security.Cryptography.X509Certificates.RSACertificateExtensions]::GetRSAPrivateKey(
    $certificate.Certificate
  )
  if ($null -eq $certificatePrivateKeyCustody) {
    throw 'The authorized QA certificate private key could not be retained for the complete custody chain.'
  }
  $signTool = Resolve-D4SignTool
  $publicInput = Read-D4PublicBlobInput -Path $PublicBlobPath
  $privateInput = Assert-D4PrivateKeyInput -Path $PrivateKeyPath -ExpectedPublicBlobHex $publicInput.BlobHex
  $manifestScript = Join-Path $PSScriptRoot 'new-release-identity-manifest.ps1'
  $verifyScript = Join-Path $PSScriptRoot 'verify-d4-qa-set.ps1'
  $pwshPath = Join-Path $PSHOME 'pwsh.exe'
  $signingInputCustody = Open-CodeHangarExactFileCustody `
    -Schema 'codehangar/d4-signing-input-files/1' `
    -Label 'The D4 QA signing and verification inputs' `
    -Files @(
      [pscustomobject]@{ Name = 'public_blob'; Path = $publicInput.Path; Label = 'The D4 release-root public blob' },
      [pscustomobject]@{ Name = 'private_key'; Path = $privateInput.Path; Label = 'The D4 offline release-root private key' },
      [pscustomobject]@{ Name = 'sign_tool'; Path = $signTool.Path; Label = 'The D4 Windows SDK signing tool' },
      [pscustomobject]@{ Name = 'manifest_script'; Path = $manifestScript; Label = 'The D4 RSA-PSS manifest builder' },
      [pscustomobject]@{ Name = 'verifier_script'; Path = $verifyScript; Label = 'The D4 independent PowerShell verifier' },
      [pscustomobject]@{ Name = 'pwsh'; Path = $pwshPath; Label = 'The D4 independent verifier host' }
    )
  $signingInputEvidence = Get-D4SigningInputCustodyEvidence `
    -Custody $signingInputCustody -Certificate $certificate -SignTool $signTool
  [void](Assert-D4SigningInputCustodyState -Custody $signingInputCustody `
      -Evidence $signingInputEvidence -Certificate $certificate `
      -CertificatePrivateKey $certificatePrivateKeyCustody -PrivateInput $privateInput `
      -SignTool $signTool -Label 'The initialized D4 QA signing inputs')

  if ($Preflight) {
    [ordered]@{
      schema = 'codehangar/d4-qa-preflight/1'
      sourceHead = $head
      sourceClean = $true
      certificateThumbprint = $certificate.Thumbprint
      certificateDerSha256 = $certificate.CertificateSha256
      certificatePrivateKey = $true
      signToolSha256 = $signTool.Sha256
      publicBlobSha256 = $publicInput.Sha256
      privateKeyLocalNonReparse = $true
      privateKeyExclusiveAcl = $privateInput.ExclusiveAcl
      privateKeyMatchesPublicBlob = $true
      signingInputContractSha256 = $signingInputEvidence.contractSha256
      installer = $false
    } | ConvertTo-Json -Compress
    return
  }

  $branch = Invoke-D4GitText -RepoRoot $repoRoot -GitExecutable $toolchain.Git -Arguments @('branch', '--show-current') -Label 'Git branch query'
  if ([string]::IsNullOrWhiteSpace($branch)) { $branch = '(detached)' }
  $tree = (Invoke-D4GitText -RepoRoot $repoRoot -GitExecutable $toolchain.Git -Arguments @('rev-parse', 'HEAD^{tree}') -Label 'Git tree query').ToLowerInvariant()
  if ($tree -cnotmatch '^[0-9a-f]{40,64}$') { throw 'Git returned an invalid source tree.' }
  $snapshot = Get-D4TrackedSnapshot -RepoRoot $repoRoot -GitExecutable $toolchain.Git
  $sourceReadLocks = @(Open-D4TrackedSnapshotReadLocks -RepoRoot $repoRoot -Snapshot $snapshot)
  $advisoryRoot = [System.IO.Path]::GetFullPath((Join-Path $toolchain.CargoHome 'advisory-db'))
  $advisoryState = Get-D4AdvisoryDbState -Path $advisoryRoot -GitExecutable $toolchain.Git `
    -Label 'The D4 QA cargo-audit advisory database'
  $advisorySnapshot = Get-D4TrackedSnapshot -RepoRoot $advisoryRoot -GitExecutable $toolchain.Git
  $advisoryReadLocks = @(Open-D4TrackedSnapshotReadLocks -RepoRoot $advisoryRoot -Snapshot $advisorySnapshot)
  $cargoLockSha256 = (Get-FileHash -LiteralPath (Join-Path $repoRoot 'Cargo.lock') -Algorithm SHA256).Hash.ToLowerInvariant()
  $npmLockSha256 = (Get-FileHash -LiteralPath (Join-Path $repoRoot 'package-lock.json') -Algorithm SHA256).Hash.ToLowerInvariant()
  $validationInputPath = if ([System.IO.Path]::IsPathFullyQualified($ValidationReceiptPath)) {
    [System.IO.Path]::GetFullPath($ValidationReceiptPath)
  } else {
    [System.IO.Path]::GetFullPath((Join-Path $repoRoot $ValidationReceiptPath))
  }
  $validationBindings = Get-D4CurrentValidationBindings -RepoRoot $repoRoot `
    -ExpectedHead $head -ExpectedTree $tree -ExpectedBranch $branch `
    -ExpectedSourceSnapshot $snapshot -SourceReadLockCount $sourceReadLocks.Count `
    -ExpectedToolchainContractSha256 $toolchain.Evidence.contract_sha256 `
    -ExpectedAdvisoryRoot $advisoryRoot -ExpectedAdvisoryState $advisoryState `
    -ExpectedAdvisorySnapshot $advisorySnapshot -AdvisoryReadLockCount $advisoryReadLocks.Count
  $validationBundle = Open-D4ValidationInputBundle -Path $validationInputPath `
    -ExpectedBindings $validationBindings `
    -ExpectedReceiptSha256 $ExpectedValidationReceiptSha256
  $validation = $validationBundle.Receipt
  $validationInputCustody = $validationBundle.Custody
  $releaseSourceSnapshot = New-CodeHangarReleaseSourceSnapshot `
    -SourceRepoRoot $repoRoot `
    -SourceCommit $head `
    -GitExecutable $toolchainCustody.Git
  $buildRepoRoot = [string]$releaseSourceSnapshot.RepoRoot
  $targetRoot = Initialize-CodeHangarOfflinePackagingEnvironment -RepoRoot $buildRepoRoot
  $env:npm_config_audit = 'false'
  $env:npm_config_fund = 'false'
  $npmMaterializationConfiguration = Initialize-CodeHangarReleaseNpmConfiguration `
    -Snapshot $releaseSourceSnapshot
  $dependencyToolchain = Get-CodeHangarReleaseToolchain -RepoRoot $buildRepoRoot
  [void](Assert-CodeHangarReleaseToolchainCustodyState -Custody $toolchainCustody `
      -Toolchain $dependencyToolchain -Label 'The D4 QA toolchain before dependency materialization')

  $acceptanceRoot = Join-Path $repoRoot '.local\acceptance'
  if (-not (Test-Path -LiteralPath $acceptanceRoot)) {
    [void](New-D4ExclusiveDirectory -Path $acceptanceRoot -Label 'The QA acceptance root')
  }
  Assert-FixedLocalPathChain -Path $acceptanceRoot -Label 'The QA acceptance root' -RequireExisting
  $outputRoot = Join-Path $acceptanceRoot $Label
  New-D4OutputDirectory -Path $outputRoot
  $binRoot = Join-Path $outputRoot 'bin'
  $logsRoot = Join-Path $outputRoot 'logs'
  $validationRoot = Join-Path $outputRoot 'validation-evidence'
  foreach ($directory in @($binRoot, $logsRoot, $validationRoot)) {
    [void](New-D4ExclusiveDirectory -Path $directory -Label 'A D4 QA output subdirectory')
  }

  $snapshotPath = Join-Path $outputRoot 'source-snapshot.json'
  Write-D4NewJson -Path $snapshotPath -Depth 8 -Value ([ordered]@{
      schema = 'codehangar/qa-source-snapshot/1'
      createdAtUtc = [DateTimeOffset]::UtcNow.ToString('o')
      branch = $branch; head = $head; tree = $tree
      trackedFileCount = $snapshot.Count
      trackedFilesSha256 = $snapshot.TrackedFilesSha256
      files = @($snapshot.Files)
    })
  $snapshotEvidence = Get-D4StableFile -Path $snapshotPath -Label 'The D4 QA source snapshot'
  $snapshotSha256 = $snapshotEvidence.Sha256

  $validationCopyPath = Join-Path $validationRoot 'validation-receipt.json'
  [void](Copy-D4NewFile -SourceCustody $validationInputCustody -CustodyName 'validation_receipt' `
      -DestinationPath $validationCopyPath -Label 'Copied QA validation receipt')
  $validationCopies = [ordered]@{}
  $validationCustodyNames = [ordered]@{
    localCi = 'local_ci'
    connectorBuild = 'connector_build'
    npmAuditVulnerabilities = 'npm_audit_vulnerabilities'
    cargoAuditVulnerabilities = 'cargo_audit_vulnerabilities'
  }
  foreach ($name in $validationCustodyNames.Keys) {
    $source = $validation.EvidenceFiles.PSObject.Properties[$name].Value
    $destination = Join-Path $validationRoot $source.FileName
    $copy = Copy-D4NewFile -SourceCustody $validationInputCustody `
      -CustodyName ([string]$validationCustodyNames[$name]) -DestinationPath $destination `
      -Label "Copied QA validation evidence $name"
    $validationCopies[$name] = [ordered]@{
      path = Get-D4RelativePath -Base $outputRoot -Path $copy.Path
      bytes = $copy.Length; sha256 = $copy.Sha256
    }
  }
  $copiedValidation = Read-D4ValidationReceipt -Path $validationCopyPath -ExpectedBindings $validationBindings
  if ($copiedValidation.Sha256 -cne $validation.Sha256) { throw 'The copied QA validation receipt changed bytes.' }

  $qaConfigPath = Join-Path $outputRoot 'qa-d4.conf.json'
  Write-D4NewJson -Path $qaConfigPath -Value ([ordered]@{
      productName = "Code Hangar D4 QA ($Label)"
      identifier = $QaIdentifier
      app = [ordered]@{ windows = @() }
      bundle = [ordered]@{ active = $false; externalBin = @() }
    })
  $qaConfigEvidence = Get-D4StableFile -Path $qaConfigPath -Label 'The D4 QA config'
  $qaConfigSha256 = $qaConfigEvidence.Sha256
  $npmConfigPath = Join-Path $outputRoot 'empty-npmrc'
  $npmConfigText = "# Intentionally empty: D4 QA builds are offline and do not inherit user or global npm credentials.`n"
  Write-D4NewText -Path $npmConfigPath -Text $npmConfigText
  $npmConfigEvidence = Get-D4StableFile -Path $npmConfigPath -Label 'The empty D4 QA npm config'
  $npmConfigSha256 = $npmConfigEvidence.Sha256
  $syntheticProject = New-D4SyntheticProject -OutputRoot $outputRoot
  $launcherPath = Join-Path $outputRoot 'Launch-Code-Hangar-D4-QA.cmd'
  $launcher = "@echo off`r`nsetlocal`r`ncd /d `"%~dp0`"`r`nstart `"`" `".\bin\code-hangar-desktop.exe`"`r`n"
  Write-D4NewText -Path $launcherPath -Text $launcher
  $launcherEvidence = Get-D4StableFile -Path $launcherPath -Label 'The D4 QA launcher'
  $launcherSha256 = $launcherEvidence.Sha256
  $quickTestPath = Join-Path $outputRoot 'D4-QUICK-TEST.md'
  $quickTest = @'
# D4 test: __LABEL__

This test has not been done yet. Use only the synthetic folder included in this
output. Do not choose real projects, backups or files.

1. Check that `completion.json`, `final-verification.json` and `FINALIZED.json`
   exist and that the normal independent verifier returns `mode=complete`. Open
   `Launch-Code-Hangar-D4-QA.cmd`; it starts only the signed parent of this
   output, with the isolated QA profile.
2. In **Add projects**, choose **Search a folder or drive** and select
   `synthetic-d4-project`. If it is listed as hidden because it has no AI
   conversation yet, use **Show hidden** and add it.
3. In **Files**, open `d4-target`, right-click `d4-fixture` and choose
   **Review & clean**. Check that the target is only
   `synthetic-d4-project/d4-target/d4-fixture` (3 files). Stop if any other path
   appears.
4. In **Backup options**, select **Allow a backup folder on the same drive** and
   back up to a new folder `d4-test-backup` in this output. Then move the same
   target to a new folder `d4-test-recovery` in this output.
5. In **Recovery**, choose **Delete permanently**, check the count and answer the
   confirmations on screen. If Windows shows UAC, the person testing confirms it
   and checks the publisher `JCOM Labs Code Hangar Local Release`; no agent may
   click on UAC.
6. Watch and record the guardian/helper result in the app and in **Past actions**.
   At the end, check that the three files are no longer in the recovery folder or
   in the project; that they did not go to the Recycle Bin; that the backup and the
   expected safety archives are still there; and that no operation is left pending.
   Any difference means the test did not pass.

The three targets are entirely synthetic: one normal file, one read-only file and
one file with a synthetic `Zone.Identifier`. The receipt records the hashes,
attributes and stream before the test. The launcher does not automate clicks, UAC
or deletion, and the script does not declare this test as done.
'@
  $quickTest = $quickTest.Replace('__LABEL__', $Label)
  Write-D4NewText -Path $quickTestPath -Text ($quickTest.Trim() + "`n")
  $quickTestEvidence = Get-D4StableFile -Path $quickTestPath -Label 'The D4 quick-test guide'
  $quickTestSha256 = $quickTestEvidence.Sha256
  foreach ($immutableOutput in @(
      [pscustomobject]@{ Path = $snapshotPath; Label = 'Locked D4 QA source snapshot' },
      [pscustomobject]@{ Path = $validationCopyPath; Label = 'Locked copied QA validation receipt' },
      [pscustomobject]@{ Path = $qaConfigPath; Label = 'Locked D4 QA config' },
      [pscustomobject]@{ Path = $npmConfigPath; Label = 'Locked empty D4 QA npm config' },
      [pscustomobject]@{ Path = $launcherPath; Label = 'Locked D4 QA launcher' },
      [pscustomobject]@{ Path = $quickTestPath; Label = 'Locked D4 test guide' },
      [pscustomobject]@{ Path = (Join-Path $outputRoot 'synthetic-d4-project\package.json'); Label = 'Locked synthetic project marker' },
      [pscustomobject]@{ Path = (Join-Path $outputRoot 'synthetic-d4-project\d4-target\d4-fixture\normal.txt'); Label = 'Locked synthetic normal file' },
      [pscustomobject]@{ Path = (Join-Path $outputRoot 'synthetic-d4-project\d4-target\d4-fixture\read-only.txt'); Label = 'Locked synthetic read-only file' },
      [pscustomobject]@{ Path = (Join-Path $outputRoot 'synthetic-d4-project\d4-target\d4-fixture\download-mark.txt'); Label = 'Locked synthetic download-mark file'; Streams = @('Zone.Identifier') }
    )) {
    $streams = if ($immutableOutput.PSObject.Properties['Streams']) { @($immutableOutput.Streams) } else { @() }
    $artifactReadLocks.Add((Open-ReleaseArtifactReadLock -Path $immutableOutput.Path -Label $immutableOutput.Label -AllowedStreams $streams))
  }
  foreach ($validationCopy in $validationCopies.Values) {
    $validationEvidencePath = Join-Path $outputRoot ([string]$validationCopy.path).Replace('/', '\')
    $artifactReadLocks.Add((Open-ReleaseArtifactReadLock -Path $validationEvidencePath -Label 'Locked copied QA validation evidence'))
  }
  $zoneStreamPath = (Join-Path $outputRoot 'synthetic-d4-project\d4-target\d4-fixture\download-mark.txt') + ':Zone.Identifier'
  $artifactReadLocks.Add([System.IO.FileStream]::new(
      $zoneStreamPath,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    ))
  $buildConfigCustody = Open-CodeHangarExactFileCustody `
    -Schema 'codehangar/d4-generated-build-inputs/1' `
    -Label 'The generated D4 QA build inputs' `
    -Files @(
      [pscustomobject]@{ Name = 'tauri_config'; Path = $qaConfigPath; Label = 'The exact D4 QA Tauri config' },
      [pscustomobject]@{ Name = 'npm_config_evidence'; Path = $npmConfigPath; Label = 'The recorded empty D4 QA npm config' },
      [pscustomobject]@{ Name = 'npm_user_config'; Path = $npmMaterializationConfiguration.UserConfig; Label = 'The exact isolated npm user config' },
      [pscustomobject]@{ Name = 'npm_global_config'; Path = $npmMaterializationConfiguration.GlobalConfig; Label = 'The exact isolated npm global config' }
    )
  $desktopRoot = Join-Path $buildRepoRoot 'apps\desktop'
  $qaConfigArgument = Get-D4RelativePath -Base $desktopRoot -Path $qaConfigPath
  $npmCli = [string]$toolchainCustody.NpmCli
  [void](Assert-RegularReleaseFile -Path $npmCli -Label 'The npm CLI entry point')
  if (Test-CodeHangarPathInside -Parent $repoRoot -Child $npmCli) { throw 'The npm CLI must resolve outside the worktree.' }
  $npmChildEnvironment = New-D4PolicyChildEnvironment `
    -ExecutablePath $dependencyToolchain.Node -WorkingDirectory $buildRepoRoot
  $npmChildEnvironment['TEMP'] = [string]$npmMaterializationConfiguration.Cache
  $npmChildEnvironment['TMP'] = [string]$npmMaterializationConfiguration.Cache
  $npmChildEnvironment['LOCALAPPDATA'] = [string]$npmMaterializationConfiguration.Root
  $npmChildEnvironment['npm_config_userconfig'] = [string]$npmMaterializationConfiguration.UserConfig
  $npmChildEnvironment['npm_config_globalconfig'] = [string]$npmMaterializationConfiguration.GlobalConfig
  $npmChildEnvironment['npm_config_cache'] = [string]$npmMaterializationConfiguration.Cache

  $npmBuild = Invoke-D4Process -Name 'Offline npm install' -FilePath $dependencyToolchain.Node `
    -Arguments (@($npmCli) + @(
        'ci', '--offline', '--ignore-scripts', '--no-audit', '--no-fund',
        '--cache', ([string]$npmMaterializationConfiguration.Cache),
        '--userconfig', ([string]$npmMaterializationConfiguration.UserConfig),
        '--globalconfig', ([string]$npmMaterializationConfiguration.GlobalConfig)
      )) `
    -WorkingDirectory $buildRepoRoot -LogPath (Join-Path $logsRoot 'npm-ci.log') -OutputRoot $outputRoot `
    -TimeoutSeconds 1200 -MaximumStdoutBytes 32MB -MaximumStderrBytes 32MB `
    -AllowedEnvironment $npmChildEnvironment
  [void](Complete-CodeHangarReleaseSourceDependencies -Snapshot $releaseSourceSnapshot)
  [void](Assert-CodeHangarReleaseSourceSnapshotState -Snapshot $releaseSourceSnapshot `
      -Label 'The dependency-locked D4 QA source')
  $buildInputCustody = Initialize-CodeHangarReleaseBuildInputCustody `
    -Snapshot $releaseSourceSnapshot `
    -Toolchain $dependencyToolchain `
    -ToolchainCustody $toolchainCustody
  $buildToolchain = Get-CodeHangarReleaseToolchain -RepoRoot $buildRepoRoot
  [void](Assert-CodeHangarReleaseToolchainCustodyState -Custody $toolchainCustody `
      -Toolchain $buildToolchain -Label 'The D4 QA toolchain after build-input isolation')
  [void](Assert-CodeHangarReleaseBuildInputCustodyState -Custody $buildInputCustody `
      -Label 'The D4 QA build inputs before artifact production')
  [void](Assert-CodeHangarExactFileCustodyState -Custody $buildConfigCustody `
      -Label 'The generated D4 QA build inputs before artifact production')
  $tauriCli = Join-Path $buildRepoRoot 'node_modules\@tauri-apps\cli\tauri.js'
  [void](Assert-RegularReleaseFile -Path $tauriCli -Label 'The dependency-locked Tauri CLI entry point')
  $packageLock = Get-Content -LiteralPath (Join-Path $buildRepoRoot 'package-lock.json') -Raw | ConvertFrom-Json -AsHashtable
  $lockedSourceMap = $packageLock['packages']['node_modules/source-map-js']
  $sourceMapPath = Join-Path $buildRepoRoot 'node_modules\source-map-js\package.json'
  [void](Assert-RegularReleaseFile -Path $sourceMapPath -Label 'The installed source-map-js package manifest')
  $installedSourceMap = Get-Content -LiteralPath $sourceMapPath -Raw | ConvertFrom-Json
  if ($null -eq $lockedSourceMap -or [string]$lockedSourceMap['version'] -cne [string]$installedSourceMap.version) {
    throw 'The installed source-map-js package does not match package-lock.json.'
  }

  $hadEmbeddedRoot = -not [string]::IsNullOrWhiteSpace($env:CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX)
  if ($hadEmbeddedRoot -and $env:CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX.ToUpperInvariant() -cne $publicInput.BlobHex) {
    throw 'The ambient release-root public blob conflicts with the explicit D4 QA input.'
  }
  $env:CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX = $publicInput.BlobHex
  $buildChildEnvironment = [System.Collections.Generic.Dictionary[string,string]]::new([System.StringComparer]::OrdinalIgnoreCase)
  foreach ($entry in $buildInputCustody.BoundEnvironment.GetEnumerator()) {
    $buildChildEnvironment[[string]$entry.Key] = [string]$entry.Value
  }
  $buildChildEnvironment['CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX'] = $publicInput.BlobHex
  $parentPath = Join-Path $binRoot 'code-hangar-desktop.exe'
  $helperPath = Join-Path $binRoot 'code-hangar-elevated.exe'
  $verifierPath = Join-Path $binRoot 'code-hangar-release-verify.exe'
  $helperBuildRun = Invoke-D4Process -Name 'D4 QA helper and verifier build' -FilePath $buildToolchain.Cargo `
    -Arguments @('build', '--locked', '--offline', '-p', 'hangar-mutation', '--release', '--features', 'mutation',
      '--bin', 'code-hangar-elevated', '--bin', 'code-hangar-release-verify') `
    -WorkingDirectory $buildRepoRoot -LogPath (Join-Path $logsRoot 'build-helper-verifier.log') -OutputRoot $outputRoot `
    -TimeoutSeconds 2400 -MaximumStdoutBytes 32MB -MaximumStderrBytes 32MB `
    -AllowedEnvironment $buildChildEnvironment `
    -ProducedFilesSchema 'codehangar/d4-helper-targets/1' `
    -ProducedFiles @(
      [pscustomobject]@{ Name = 'helper'; Path = (Join-Path $targetRoot 'release\code-hangar-elevated.exe'); Label = 'The exact built D4 helper' },
      [pscustomobject]@{ Name = 'verifier'; Path = (Join-Path $targetRoot 'release\code-hangar-release-verify.exe'); Label = 'The exact built D4 verifier' }
    )
  $helperBuild = $helperBuildRun.Record
  try {
    [void](Copy-D4NewFile -SourceCustody $helperBuildRun.Custody -CustodyName 'helper' `
        -DestinationPath $helperPath -Label 'D4 QA helper' -RequirePe)
    [void](Copy-D4NewFile -SourceCustody $helperBuildRun.Custody -CustodyName 'verifier' `
        -DestinationPath $verifierPath -Label 'D4 QA verifier' -RequirePe)
  } finally {
    Close-CodeHangarExactFileCustody -Custody $helperBuildRun.Custody
  }
  $preparedHelperCustody = Open-CodeHangarExactFileCustody `
    -Schema 'codehangar/d4-prepared-helper/1' -Label 'The prepared D4 QA helper' `
    -Files @([pscustomobject]@{ Name = 'helper'; Path = $helperPath; Label = 'The prepared D4 QA helper' })
  $preparedVerifierCustody = Open-CodeHangarExactFileCustody `
    -Schema 'codehangar/d4-prepared-verifier/1' -Label 'The prepared D4 QA verifier' `
    -Files @([pscustomobject]@{ Name = 'verifier'; Path = $verifierPath; Label = 'The prepared D4 QA verifier' })

  $parentBuildRun = Invoke-D4Process -Name 'D4 QA parent build' -FilePath $buildToolchain.Node `
    -Arguments @($tauriCli, 'build', '--no-bundle', '--no-sign', '--ci', '--features', 'mutation',
      '--config', $qaConfigArgument, '--', '--locked', '--offline') `
    -WorkingDirectory $desktopRoot -LogPath (Join-Path $logsRoot 'build-parent.log') -OutputRoot $outputRoot `
    -TimeoutSeconds 3600 -MaximumStdoutBytes 32MB -MaximumStderrBytes 32MB `
    -AllowedEnvironment $buildChildEnvironment `
    -ProducedFilesSchema 'codehangar/d4-parent-target/1' `
    -ProducedFiles @(
      [pscustomobject]@{ Name = 'parent'; Path = (Join-Path $targetRoot 'release\code-hangar-desktop.exe'); Label = 'The exact built D4 parent' }
    )
  $parentBuild = $parentBuildRun.Record
  try {
    [void](Copy-D4NewFile -SourceCustody $parentBuildRun.Custody -CustodyName 'parent' `
        -DestinationPath $parentPath -Label 'D4 QA parent' -RequirePe)
  } finally {
    Close-CodeHangarExactFileCustody -Custody $parentBuildRun.Custody
  }
  $preparedParentCustody = Open-CodeHangarExactFileCustody `
    -Schema 'codehangar/d4-prepared-parent/1' -Label 'The prepared D4 QA parent' `
    -Files @([pscustomobject]@{ Name = 'parent'; Path = $parentPath; Label = 'The prepared D4 QA parent' })
  Invoke-D4FrontendEditionCheck -RepoRoot $buildRepoRoot -Edition Local -NodePath $buildToolchain.Node
  [void](Assert-CodeHangarReleaseSourceSnapshotState -Snapshot $releaseSourceSnapshot `
      -Label 'The D4 QA source after all builds')
  [void](Assert-CodeHangarReleaseBuildInputCustodyState -Custody $buildInputCustody `
      -Label 'The D4 QA build inputs after all builds')
  [void](Assert-CodeHangarExactFileCustodyState -Custody $buildConfigCustody `
      -Label 'The generated D4 QA build inputs after all builds')
  $preparedParent = Get-D4UnsignedArtifact -Path $parentPath -Label 'Prepared D4 QA parent'
  $preparedHelper = Get-D4UnsignedArtifact -Path $helperPath -Label 'Prepared D4 QA helper'
  $preparedVerifier = Get-D4UnsignedArtifact -Path $verifierPath -Label 'Prepared D4 QA verifier'
  $preparedHashes = @($preparedParent.Sha256, $preparedHelper.Sha256, $preparedVerifier.Sha256) | Sort-Object -Unique
  if ($preparedHashes.Count -ne 3) {
    throw 'The prepared D4 QA parent, helper and verifier must have distinct bytes.'
  }
  foreach ($buildLog in @($npmBuild.log, $helperBuild.log, $parentBuild.log)) {
    $buildLogPath = Join-Path $outputRoot ([string]$buildLog.path).Replace('/', '\')
    $artifactReadLocks.Add((Open-ReleaseArtifactReadLock -Path $buildLogPath -Label 'Locked D4 QA build log'))
  }

  $exactToolchainEvidence = Get-D4ExactFileCustodyEvidence `
    -Custody $toolchainCustody.ExactFiles -Label 'The exact D4 QA toolchain evidence'
  $generatedInputEvidence = Get-D4ExactFileCustodyEvidence `
    -Custody $buildConfigCustody -Label 'The exact generated D4 QA build-input evidence'
  $buildCustodyBody = [ordered]@{
    schema = 'codehangar/d4-build-custody/3'
    source = [ordered]@{
      commit = $head
      schema = 'codehangar/release-source-snapshot/1'
      fileCount = [long]$releaseSourceSnapshot.SourceTree.Count
      treeSha256 = [string]$releaseSourceSnapshot.SourceTree.Sha256
    }
    dependencies = [ordered]@{
      schema = 'codehangar/release-node-modules-snapshot/1'
      fileCount = [long]$releaseSourceSnapshot.DependencyTree.Count
      treeSha256 = [string]$releaseSourceSnapshot.DependencyTree.Sha256
    }
    exactToolchainContractSha256 = [string]$toolchainCustody.ExactFiles.ContractSha256
    exactToolchain = $exactToolchainEvidence
    validationToolchainContractSha256 = [string]$toolchain.Evidence.contract_sha256
    buildToolchainContractSha256 = [string]$buildToolchain.Evidence.contract_sha256
    buildToolchain = $buildToolchain.Evidence
    generatedInputContractSha256 = [string]$buildConfigCustody.ContractSha256
    generatedInputs = $generatedInputEvidence
    validationInputContractSha256 = [string]$validationInputCustody.ContractSha256
    buildInputs = $buildInputCustody.Evidence
  }
  $buildCustodyEvidence = [ordered]@{}
  foreach ($entry in $buildCustodyBody.GetEnumerator()) { $buildCustodyEvidence[$entry.Key] = $entry.Value }
  $buildCustodyEvidence['contractSha256'] = Get-StringSha256 -Value (
    $buildCustodyBody | ConvertTo-Json -Depth 20 -Compress
  )

  $basisPath = Join-Path $outputRoot 'signing-basis.json'
  Write-D4NewJson -Path $basisPath -Value ([ordered]@{
      schema = 'codehangar/d4-qa-signing-basis/1'
      createdAtUtc = [DateTimeOffset]::UtcNow.ToString('o')
      label = $Label; qaOnly = $true; installer = $false; edition = 'Local'; identifier = $QaIdentifier
      source = [ordered]@{
        branch = $branch; head = $head; tree = $tree
        trackedFileCount = $snapshot.Count; trackedFilesSha256 = $snapshot.TrackedFilesSha256
      }
      validationReceiptSha256 = $validation.Sha256
      releaseRootPublicBlobHex = $publicInput.BlobHex
      releaseRootPublicBlobSourceSha256 = $publicInput.Sha256
      certificateThumbprint = $certificate.Thumbprint
      toolchainContractSha256 = $toolchain.Evidence.contract_sha256
      buildCustody = $buildCustodyEvidence
      signingCustody = $signingInputEvidence
      locks = [ordered]@{ cargo = $cargoLockSha256; npm = $npmLockSha256 }
      builds = [ordered]@{ npm = $npmBuild; helperVerifier = $helperBuild; parent = $parentBuild }
      qaInputs = [ordered]@{
        config = [ordered]@{ path = 'qa-d4.conf.json'; bytes = $qaConfigEvidence.Length; sha256 = $qaConfigSha256 }
        npmConfig = [ordered]@{ path = 'empty-npmrc'; bytes = $npmConfigEvidence.Length; sha256 = $npmConfigSha256 }
        launcher = [ordered]@{ path = 'Launch-Code-Hangar-D4-QA.cmd'; bytes = $launcherEvidence.Length; sha256 = $launcherSha256 }
        instructions = [ordered]@{ path = 'D4-QUICK-TEST.md'; bytes = $quickTestEvidence.Length; sha256 = $quickTestSha256 }
        syntheticProject = $syntheticProject
      }
      preparedArtifacts = [ordered]@{
        parent = [ordered]@{ file_name = $preparedParent.FileName; length = $preparedParent.Length; sha256 = $preparedParent.Sha256; authenticode_image_sha256 = $preparedParent.ImageSha256 }
        helper = [ordered]@{ file_name = $preparedHelper.FileName; length = $preparedHelper.Length; sha256 = $preparedHelper.Sha256; authenticode_image_sha256 = $preparedHelper.ImageSha256 }
        verifier = [ordered]@{ file_name = $preparedVerifier.FileName; length = $preparedVerifier.Length; sha256 = $preparedVerifier.Sha256; authenticode_image_sha256 = $preparedVerifier.ImageSha256 }
      }
    })
  $basisEvidence = Get-D4StableFile -Path $basisPath -Label 'The D4 QA signing basis'
  $basisSha256 = $basisEvidence.Sha256
  $artifactReadLocks.Add((Open-ReleaseArtifactReadLock -Path $basisPath -Label 'Locked D4 QA signing basis'))

  [void](Assert-CodeHangarExactFileCustodyState -Custody $preparedParentCustody -Label 'The prepared D4 QA parent before signing')
  Close-CodeHangarExactFileCustody -Custody $preparedParentCustody
  $preparedParentCustody = $null
  $signedParent = Invoke-D4AuthenticodeSign -Path $parentPath -PreparedEvidence $preparedParent `
    -SignTool $signTool -CertificateThumbprint $CertificateThumbprint `
    -Certificate $certificate -CertificatePrivateKey $certificatePrivateKeyCustody -PrivateInput $privateInput `
    -SigningInputCustody $signingInputCustody -SigningInputEvidence $signingInputEvidence `
    -LogPath (Join-Path $logsRoot 'sign-parent.log') -OutputRoot $outputRoot -Label 'Signed D4 QA parent'
  $artifactReadLocks.Add((Open-ReleaseArtifactReadLock -Path $parentPath -Label 'Locked signed D4 QA parent'))
  [void](Assert-CodeHangarExactFileCustodyState -Custody $preparedHelperCustody -Label 'The prepared D4 QA helper before signing')
  Close-CodeHangarExactFileCustody -Custody $preparedHelperCustody
  $preparedHelperCustody = $null
  $signedHelper = Invoke-D4AuthenticodeSign -Path $helperPath -PreparedEvidence $preparedHelper `
    -SignTool $signTool -CertificateThumbprint $CertificateThumbprint `
    -Certificate $certificate -CertificatePrivateKey $certificatePrivateKeyCustody -PrivateInput $privateInput `
    -SigningInputCustody $signingInputCustody -SigningInputEvidence $signingInputEvidence `
    -LogPath (Join-Path $logsRoot 'sign-helper.log') -OutputRoot $outputRoot -Label 'Signed D4 QA helper'
  $artifactReadLocks.Add((Open-ReleaseArtifactReadLock -Path $helperPath -Label 'Locked signed D4 QA helper'))
  [void](Assert-CodeHangarExactFileCustodyState -Custody $preparedVerifierCustody -Label 'The prepared D4 QA verifier before signing')
  Close-CodeHangarExactFileCustody -Custody $preparedVerifierCustody
  $preparedVerifierCustody = $null
  $signedVerifier = Invoke-D4AuthenticodeSign -Path $verifierPath -PreparedEvidence $preparedVerifier `
    -SignTool $signTool -CertificateThumbprint $CertificateThumbprint `
    -Certificate $certificate -CertificatePrivateKey $certificatePrivateKeyCustody -PrivateInput $privateInput `
    -SigningInputCustody $signingInputCustody -SigningInputEvidence $signingInputEvidence `
    -LogPath (Join-Path $logsRoot 'sign-verifier.log') -OutputRoot $outputRoot -Label 'Signed D4 QA verifier'
  $artifactReadLocks.Add((Open-ReleaseArtifactReadLock -Path $verifierPath -Label 'Locked signed D4 QA verifier'))
  foreach ($signLog in @($signedParent.Log, $signedHelper.Log, $signedVerifier.Log)) {
    $signLogPath = Join-Path $outputRoot ([string]$signLog.path).Replace('/', '\')
    $artifactReadLocks.Add((Open-ReleaseArtifactReadLock -Path $signLogPath -Label 'Locked D4 QA signing log'))
  }

  $manifestPath = Join-Path $binRoot 'code-hangar-release-manifest.json'
  [void](Assert-D4SigningInputCustodyState -Custody $signingInputCustody `
      -Evidence $signingInputEvidence -Certificate $certificate `
      -CertificatePrivateKey $certificatePrivateKeyCustody -PrivateInput $privateInput `
      -SignTool $signTool -Label 'The D4 QA signing inputs before RSA-PSS manifest creation')
  $manifestResult = & $manifestScript `
    -ParentPath $parentPath -ParentInstallFileName 'code-hangar-desktop.exe' `
    -HelperPath $helperPath -HelperInstallFileName 'code-hangar-elevated.exe' `
    -PrivateKeyPath $PrivateKeyPath -ExpectedPublicBlobHex $publicInput.BlobHex `
    -OutputPath $manifestPath -Edition Local -SigningReceiptSha256 $basisSha256
  $manifestEvidence = Get-D4StableFile -Path $manifestPath -Label 'The D4 QA RSA-PSS manifest'
  $artifactReadLocks.Add((Open-ReleaseArtifactReadLock -Path $manifestPath -Label 'Locked D4 QA RSA-PSS manifest'))
  if ($manifestResult.ReleaseId -cnotmatch '^[0-9a-f]{64}$' -or
      $manifestResult.ParentSha256 -cne $signedParent.Evidence.Sha256 -or
      $manifestResult.HelperSha256 -cne $signedHelper.Evidence.Sha256) {
    throw 'The generated RSA-PSS manifest is not bound to the signed D4 QA parent/helper.'
  }

  [void](Assert-D4SigningInputCustodyState -Custody $signingInputCustody `
      -Evidence $signingInputEvidence -Certificate $certificate `
      -CertificatePrivateKey $certificatePrivateKeyCustody -PrivateInput $privateInput `
      -SignTool $signTool -Label 'The D4 QA signing inputs before Rust release verification')
  $releaseProof = Invoke-CodeHangarReleaseVerifier -VerifierPath $verifierPath -InstallDirectory $binRoot `
    -ExpectedParentSha256 $signedParent.Evidence.Sha256 -ExpectedHelperSha256 $signedHelper.Evidence.Sha256
  if ([string]$releaseProof.release_id -cne [string]$manifestResult.ReleaseId -or
      [string]$releaseProof.manifest_sha256 -cne $manifestEvidence.Sha256) {
    throw 'The independent Rust verifier proof does not match the generated RSA-PSS manifest.'
  }
  $releaseProofPath = Join-Path $outputRoot 'release-verifier-proof.json'
  Write-D4NewJson -Path $releaseProofPath -Value ([ordered]@{
      release_id = [string]$releaseProof.release_id
      manifest_sha256 = [string]$releaseProof.manifest_sha256
      parent_sha256 = [string]$releaseProof.parent_sha256
      helper_sha256 = [string]$releaseProof.helper_sha256
    }) -Compress
  $releaseProofEvidence = Get-D4StableFile -Path $releaseProofPath -Label 'The saved D4 QA release-verifier proof'
  $releaseProofSha256 = $releaseProofEvidence.Sha256
  $artifactReadLocks.Add((Open-ReleaseArtifactReadLock -Path $releaseProofPath -Label 'Locked D4 QA release-verifier proof'))

  $preReceiptState = Assert-D4FinalState -RepoRoot $repoRoot -Toolchain $toolchain -Head $head -Branch $branch -Tree $tree `
    -Snapshot $snapshot -SourceReadLockCount $sourceReadLocks.Count `
    -AdvisoryRoot $advisoryRoot -AdvisoryState $advisoryState -AdvisorySnapshot $advisorySnapshot `
    -AdvisoryReadLockCount $advisoryReadLocks.Count `
    -CargoLockSha256 $cargoLockSha256 -NpmLockSha256 $npmLockSha256 `
    -ValidationReceiptPath $validationCopyPath -ValidationReceiptSha256 $validation.Sha256 `
    -ValidationInputCustody $validationInputCustody -ValidationInputReceipt $validation `
    -PublicBlobPath $PublicBlobPath -PublicBlobSha256 $publicInput.Sha256 `
    -PrivateKeyPath $PrivateKeyPath -ExpectedPublicBlobHex $publicInput.BlobHex `
    -PrivateKeyFingerprint $privateInput.PrivateFingerprint -ToolchainContractSha256 $toolchain.Evidence.contract_sha256 `
    -ToolchainCustody $toolchainCustody -ReleaseSourceSnapshot $releaseSourceSnapshot `
    -BuildInputCustody $buildInputCustody -BuildConfigCustody $buildConfigCustody `
    -SigningInputCustody $signingInputCustody `
    -SigningInputEvidence $signingInputEvidence -Certificate $certificate `
    -CertificatePrivateKey $certificatePrivateKeyCustody -PrivateInput $privateInput -SignTool $signTool

  $postReceiptPath = Join-Path $outputRoot 'post-signing-receipt.json'
  Write-D4NewJson -Path $postReceiptPath -Depth 20 -Value ([ordered]@{
      schema = 'codehangar/d4-qa-post-signing/2'
      label = $Label; qaOnly = $true; installer = $false; edition = 'Local'; identifier = $QaIdentifier
      createdAtUtc = [DateTimeOffset]::UtcNow.ToString('o')
      source = [ordered]@{
        branch = $branch; head = $head; tree = $tree
        cleanBeforeBuild = $true; cleanAfterBuild = $true
        trackedFileCount = $snapshot.Count; trackedFilesSha256 = $snapshot.TrackedFilesSha256
        sourceSnapshot = [ordered]@{ path = 'source-snapshot.json'; bytes = $snapshotEvidence.Length; sha256 = $snapshotSha256 }
      }
      validation = [ordered]@{
        receipt = [ordered]@{ path = 'validation-evidence/validation-receipt.json'; bytes = $validation.Length; sha256 = $validation.Sha256; validated = $validation.Validated }
        evidence = $validationCopies
      }
      buildCustody = $buildCustodyEvidence
      signingCustody = $signingInputEvidence
      inputs = [ordered]@{
        releaseRootPublicBlob = [ordered]@{
          fileName = [System.IO.Path]::GetFileName($publicInput.Path); sourceSha256 = $publicInput.Sha256
          embeddedBlobSha256 = (Get-StringSha256 -Value $publicInput.BlobHex).ToLowerInvariant()
        }
        offlinePrivateKey = [ordered]@{
          fileName = [System.IO.Path]::GetFileName($privateInput.Path); bytes = $privateInput.Length
          localNonReparse = $true; exclusiveOwnerAcl = $privateInput.ExclusiveAcl; matchesEmbeddedPublicBlob = $true
        }
        locks = [ordered]@{ cargo = $cargoLockSha256; npm = $npmLockSha256 }
        qaConfig = [ordered]@{ path = 'qa-d4.conf.json'; bytes = $qaConfigEvidence.Length; sha256 = $qaConfigSha256 }
        npmConfig = [ordered]@{ path = 'empty-npmrc'; bytes = $npmConfigEvidence.Length; sha256 = $npmConfigSha256 }
      }
      signing = [ordered]@{
        certificate = [ordered]@{
          thumbprint = $certificate.Thumbprint; subject = $certificate.Subject
          notBeforeUtc = $certificate.NotBefore; notAfterUtc = $certificate.NotAfter
          derSha256 = $certificate.CertificateSha256; store = 'CurrentUser/My'
          ekuOids = @($certificate.EkuOids | Sort-Object)
        }
        signTool = [ordered]@{
          fileName = [System.IO.Path]::GetFileName($signTool.Path); sha256 = $signTool.Sha256
          sdkVersion = $signTool.SdkVersion; fileVersion = $signTool.FileVersion
          signerThumbprint = $signTool.SignerThumbprint
          pathSha256 = $signingInputEvidence.signTool.pathSha256
          custodyContractSha256 = $signingInputEvidence.contractSha256
        }
        digest = 'SHA256'; timestamped = $false
        basis = [ordered]@{ path = 'signing-basis.json'; bytes = $basisEvidence.Length; sha256 = $basisSha256 }
      }
      artifacts = [ordered]@{
        parent = Convert-D4SignedArtifactReceipt -Signed $signedParent -OutputRoot $outputRoot
        helper = Convert-D4SignedArtifactReceipt -Signed $signedHelper -OutputRoot $outputRoot
        verifier = Convert-D4SignedArtifactReceipt -Signed $signedVerifier -OutputRoot $outputRoot
      }
      releaseIdentity = [ordered]@{
        releaseId = [string]$manifestResult.ReleaseId
        signingBasisSha256 = $basisSha256
        manifest = [ordered]@{ path = 'bin/code-hangar-release-manifest.json'; bytes = $manifestEvidence.Length; sha256 = $manifestEvidence.Sha256 }
      }
      releaseVerifier = [ordered]@{
        proof = [ordered]@{ path = 'release-verifier-proof.json'; bytes = $releaseProofEvidence.Length; sha256 = $releaseProofSha256 }
        result = [ordered]@{
          release_id = [string]$releaseProof.release_id; manifest_sha256 = [string]$releaseProof.manifest_sha256
          parent_sha256 = [string]$releaseProof.parent_sha256; helper_sha256 = [string]$releaseProof.helper_sha256
        }
      }
      manualTest = [ordered]@{
        performed = $false
        launcher = [ordered]@{ path = 'Launch-Code-Hangar-D4-QA.cmd'; bytes = $launcherEvidence.Length; sha256 = $launcherSha256 }
        instructions = [ordered]@{ path = 'D4-QUICK-TEST.md'; bytes = $quickTestEvidence.Length; sha256 = $quickTestSha256 }
        syntheticProject = $syntheticProject
      }
      logs = [ordered]@{
        build = [ordered]@{ npm = $npmBuild.log; helperVerifier = $helperBuild.log; parent = $parentBuild.log }
        signing = [ordered]@{ parent = $signedParent.Log; helper = $signedHelper.Log; verifier = $signedVerifier.Log }
      }
      toolchain = [ordered]@{
        contract = $toolchain.Evidence; contractVerifiedAfterBuild = $true
        rustTarget = Get-CodeHangarHostTargetTriple -RustcPath $toolchain.Rustc
        npm = [ordered]@{ version = Invoke-CodeHangarReleaseToolText -FilePath $toolchain.Node -Arguments @($npmCli, '--version') -Label 'npm version query' }
        tauri = [ordered]@{ version = Invoke-CodeHangarReleaseToolText -FilePath $toolchain.Node -Arguments @($tauriCli, '--version') -Label 'Tauri CLI version query' }
        sourceMapJs = [ordered]@{ lockedVersion = [string]$lockedSourceMap['version']; installedVersion = [string]$installedSourceMap.version }
        builds = [ordered]@{ npm = $npmBuild; helperVerifier = $helperBuild; parent = $parentBuild }
      }
    })
  $postReceiptEvidence = Get-D4StableFile -Path $postReceiptPath -Label 'The D4 QA post-signing receipt'
  $postReceiptSha256 = $postReceiptEvidence.Sha256
  $artifactReadLocks.Add((Open-ReleaseArtifactReadLock -Path $postReceiptPath -Label 'Locked D4 QA post-signing receipt'))

  [void](Assert-D4SigningInputCustodyState -Custody $signingInputCustody `
      -Evidence $signingInputEvidence -Certificate $certificate `
      -CertificatePrivateKey $certificatePrivateKeyCustody -PrivateInput $privateInput `
      -SignTool $signTool -Label 'The D4 QA signing inputs before independent verification')
  $independentRun = Invoke-D4Process -Name 'Independent D4 QA verification' -FilePath $pwshPath `
    -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $verifyScript,
      '-OutputDirectory', $outputRoot, '-ExpectedCertificateThumbprint', $CertificateThumbprint, '-PreCompletion') `
    -WorkingDirectory $repoRoot -LogPath (Join-Path $logsRoot 'independent-verifier.log') `
    -OutputRoot $outputRoot -TimeoutSeconds 300 `
    -MaximumStdoutBytes 1MB -MaximumStderrBytes 1MB -ReturnStdout
  $independent = ConvertFrom-D4StrictJsonText -Text $independentRun.stdout `
    -Label 'The independent D4 QA verifier result'
  Assert-D4IndependentVerificationResult -Result $independent -ExpectedMode 'pre-completion' `
    -ExpectedCompletionVerified $false -ReceiptSha256 $postReceiptSha256 `
    -ReleaseId ([string]$manifestResult.ReleaseId) -ManifestSha256 $manifestEvidence.Sha256 `
    -ParentSha256 $signedParent.Evidence.Sha256 -HelperSha256 $signedHelper.Evidence.Sha256 `
    -VerifierSha256 $signedVerifier.Evidence.Sha256 -CertificateThumbprint $CertificateThumbprint `
    -Label 'The independent D4 QA verifier result'
  $independentLogPath = Join-Path $outputRoot ([string]$independentRun.log.path).Replace('/', '\')
  $artifactReadLocks.Add((Open-ReleaseArtifactReadLock -Path $independentLogPath -Label 'Locked independent D4 QA verifier log'))
  $independentPath = Join-Path $outputRoot 'independent-verification.json'
  Write-D4NewText -Path $independentPath -Text ($independentRun.stdout.Trim() + "`n")
  $independentEvidence = Get-D4StableFile -Path $independentPath -Label 'The saved independent D4 QA verification'
  $independentSha256 = $independentEvidence.Sha256
  $artifactReadLocks.Add((Open-ReleaseArtifactReadLock -Path $independentPath -Label 'Locked independent D4 QA verification'))

  $finalState = Assert-D4FinalState -RepoRoot $repoRoot -Toolchain $toolchain -Head $head -Branch $branch -Tree $tree `
    -Snapshot $snapshot -SourceReadLockCount $sourceReadLocks.Count `
    -AdvisoryRoot $advisoryRoot -AdvisoryState $advisoryState -AdvisorySnapshot $advisorySnapshot `
    -AdvisoryReadLockCount $advisoryReadLocks.Count `
    -CargoLockSha256 $cargoLockSha256 -NpmLockSha256 $npmLockSha256 `
    -ValidationReceiptPath $validationCopyPath -ValidationReceiptSha256 $validation.Sha256 `
    -ValidationInputCustody $validationInputCustody -ValidationInputReceipt $validation `
    -PublicBlobPath $PublicBlobPath -PublicBlobSha256 $publicInput.Sha256 `
    -PrivateKeyPath $PrivateKeyPath -ExpectedPublicBlobHex $publicInput.BlobHex `
    -PrivateKeyFingerprint $privateInput.PrivateFingerprint -ToolchainContractSha256 $toolchain.Evidence.contract_sha256 `
    -ToolchainCustody $toolchainCustody -ReleaseSourceSnapshot $releaseSourceSnapshot `
    -BuildInputCustody $buildInputCustody -BuildConfigCustody $buildConfigCustody `
    -SigningInputCustody $signingInputCustody `
    -SigningInputEvidence $signingInputEvidence -Certificate $certificate `
    -CertificatePrivateKey $certificatePrivateKeyCustody -PrivateInput $privateInput -SignTool $signTool
  $completionPath = Join-Path $outputRoot 'completion.json'
  $completionBody = [ordered]@{
      schema = 'codehangar/d4-qa-completion/1'
      completedAtUtc = [DateTimeOffset]::UtcNow.ToString('o')
      label = $Label; qaOnly = $true; installer = $false
      source = [ordered]@{
        head = $finalState.Head; branch = $finalState.Branch; tree = $finalState.Tree
        trackedFileCount = $finalState.TrackedFileCount
        trackedFilesSha256 = $finalState.TrackedFilesSha256
        cleanAfterIndependentVerification = $true
      }
      postSigningReceipt = [ordered]@{ path = 'post-signing-receipt.json'; bytes = $postReceiptEvidence.Length; sha256 = $postReceiptSha256 }
      independentVerification = [ordered]@{
        path = 'independent-verification.json'; bytes = $independentEvidence.Length; sha256 = $independentSha256
        log = $independentRun.log; passed = $true; mode = 'pre-completion'
      }
      manualTest = [ordered]@{
        performed = $false
        launcher = [ordered]@{ path = 'Launch-Code-Hangar-D4-QA.cmd'; bytes = $launcherEvidence.Length; sha256 = $launcherSha256 }
        instructions = [ordered]@{ path = 'D4-QUICK-TEST.md'; bytes = $quickTestEvidence.Length; sha256 = $quickTestSha256 }
        syntheticProjectRecorded = $true
      }
      releaseId = [string]$manifestResult.ReleaseId
      certificateThumbprint = $CertificateThumbprint
      toolchainContractSha256 = $finalState.ToolchainContractSha256
      validationReceiptRevalidated = $true
      releaseInputsRevalidated = $true
      artifactsRevalidated = $true
    }
  $completionBody.attestation = New-D4CompletionAttestation -Completion ([pscustomobject]$completionBody) `
    -ValidationReceiptSha256 $validation.Sha256 -Certificate $certificate.Certificate `
    -PrivateKey $certificatePrivateKeyCustody -CertificateThumbprint $CertificateThumbprint
  Write-D4NewJson -Path $completionPath -Depth 16 -Value $completionBody
  $completionEvidence = Get-D4StableFile -Path $completionPath -Label 'The D4 QA completion receipt'
  $completionLock = Open-ReleaseArtifactReadLock -Path $completionPath -Label 'Locked D4 QA completion receipt'
  try {
    $finalVerificationRun = Invoke-D4FinalizingProcess `
      -Name 'Final D4 QA completion verification' -FilePath $pwshPath `
      -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $verifyScript,
        '-OutputDirectory', $outputRoot, '-ExpectedCertificateThumbprint', $CertificateThumbprint, '-PreFinalization') `
      -WorkingDirectory $repoRoot -OutputRoot $outputRoot `
      -CompletionMarkerPath $completionPath -CompletionMarkerLock $completionLock `
      -TimeoutSeconds 300 -MaximumStdoutBytes 1MB -MaximumStderrBytes 1MB -ReturnStdout
    $artifactReadLocks.Add($completionLock)
    $completionLock = $null
  } finally {
    if ($null -ne $completionLock) { $completionLock.Dispose() }
  }
  $finalVerification = ConvertFrom-D4StrictJsonText -Text $finalVerificationRun.stdout `
    -Label 'The final D4 QA verifier result'
  Assert-D4IndependentVerificationResult -Result $finalVerification -ExpectedMode 'complete-candidate' `
    -ExpectedCompletionVerified $true -ReceiptSha256 $postReceiptSha256 `
    -ReleaseId ([string]$manifestResult.ReleaseId) -ManifestSha256 $manifestEvidence.Sha256 `
    -ParentSha256 $signedParent.Evidence.Sha256 -HelperSha256 $signedHelper.Evidence.Sha256 `
    -VerifierSha256 $signedVerifier.Evidence.Sha256 -CertificateThumbprint $CertificateThumbprint `
    -Label 'The final D4 QA verifier result'
  $finalVerificationPath = Join-Path $outputRoot 'final-verification.json'
  Write-D4NewText -Path $finalVerificationPath -Text ($finalVerificationRun.stdout.Trim() + "`n")
  $finalVerificationEvidence = Get-D4StableFile -Path $finalVerificationPath -Label 'The saved complete-mode D4 QA verification'
  $artifactReadLocks.Add((Open-ReleaseArtifactReadLock -Path $finalVerificationPath -Label 'Locked saved complete-mode D4 QA verification'))

  $publishState = Assert-D4FinalState -RepoRoot $repoRoot -Toolchain $toolchain -Head $head -Branch $branch -Tree $tree `
    -Snapshot $snapshot -SourceReadLockCount $sourceReadLocks.Count `
    -AdvisoryRoot $advisoryRoot -AdvisoryState $advisoryState -AdvisorySnapshot $advisorySnapshot `
    -AdvisoryReadLockCount $advisoryReadLocks.Count `
    -CargoLockSha256 $cargoLockSha256 -NpmLockSha256 $npmLockSha256 `
    -ValidationReceiptPath $validationCopyPath -ValidationReceiptSha256 $validation.Sha256 `
    -ValidationInputCustody $validationInputCustody -ValidationInputReceipt $validation `
    -PublicBlobPath $PublicBlobPath -PublicBlobSha256 $publicInput.Sha256 `
    -PrivateKeyPath $PrivateKeyPath -ExpectedPublicBlobHex $publicInput.BlobHex `
    -PrivateKeyFingerprint $privateInput.PrivateFingerprint -ToolchainContractSha256 $toolchain.Evidence.contract_sha256 `
    -ToolchainCustody $toolchainCustody -ReleaseSourceSnapshot $releaseSourceSnapshot `
    -BuildInputCustody $buildInputCustody -BuildConfigCustody $buildConfigCustody `
    -SigningInputCustody $signingInputCustody `
    -SigningInputEvidence $signingInputEvidence -Certificate $certificate `
    -CertificatePrivateKey $certificatePrivateKeyCustody -PrivateInput $privateInput -SignTool $signTool
  $finalizedPath = Join-Path $outputRoot 'FINALIZED.json'
  Write-D4NewJson -Path $finalizedPath -Depth 8 -Value ([ordered]@{
      schema = 'codehangar/d4-qa-finalized/1'
      finalizedAtUtc = [DateTimeOffset]::UtcNow.ToString('o')
      completion = [ordered]@{ path = 'completion.json'; bytes = $completionEvidence.Length; sha256 = $completionEvidence.Sha256 }
      finalVerification = [ordered]@{
        path = 'final-verification.json'; bytes = $finalVerificationEvidence.Length; sha256 = $finalVerificationEvidence.Sha256
        mode = 'complete-candidate'; passed = $true
      }
      source = [ordered]@{ head = $publishState.Head; branch = $publishState.Branch; tree = $publishState.Tree }
      releaseId = [string]$manifestResult.ReleaseId
      manifestSha256 = $manifestEvidence.Sha256
      parentSha256 = $signedParent.Evidence.Sha256
      helperSha256 = $signedHelper.Evidence.Sha256
      verifierSha256 = $signedVerifier.Evidence.Sha256
      certificateThumbprint = $CertificateThumbprint
    })
  Write-Output "D4 QA signed set created and independently verified at: $outputRoot"
} finally {
  Set-Location $originalLocation
  try {
    foreach ($preparedCustody in @($preparedParentCustody, $preparedHelperCustody, $preparedVerifierCustody)) {
      Close-CodeHangarExactFileCustody -Custody $preparedCustody
    }
    foreach ($artifactLock in $artifactReadLocks) { $artifactLock.Dispose() }
    foreach ($advisoryLock in @($advisoryReadLocks)) { $advisoryLock.Dispose() }
    foreach ($sourceLock in @($sourceReadLocks)) { $sourceLock.Dispose() }
  } finally {
    try {
      Close-CodeHangarExactFileCustody -Custody $buildConfigCustody
      Close-CodeHangarReleaseBuildInputCustody -Custody $buildInputCustody
      if ($null -ne $releaseSourceSnapshot) {
        Remove-CodeHangarReleaseSourceSnapshot -Snapshot $releaseSourceSnapshot
      }
    } finally {
      try {
        Close-CodeHangarExactFileCustody -Custody $validationInputCustody
        Clear-D4ValidationReceiptBuffers -Receipt $validation
        Close-CodeHangarExactFileCustody -Custody $signingInputCustody
        if ($null -ne $certificatePrivateKeyCustody) { $certificatePrivateKeyCustody.Dispose() }
        if ($null -ne $certificate -and $null -ne $certificate.Certificate) { $certificate.Certificate.Dispose() }
        Close-CodeHangarReleaseToolchainCustody -Custody $toolchainCustody
        if ($null -ne $packagingLock) { $packagingLock.Dispose() }
      } finally {
        foreach ($name in $environmentNames) {
          $prior = $priorEnvironment[$name]
          if ($prior.Exists) {
            [System.Environment]::SetEnvironmentVariable($name, [string]$prior.Value, 'Process')
          } else {
            [System.Environment]::SetEnvironmentVariable($name, $null, 'Process')
          }
        }
        Restore-D4SensitiveEnvironment -Materials $pipelineSensitiveEnvironment
        $script:D4InheritedSensitiveMaterial = @()
      }
    }
  }
}
