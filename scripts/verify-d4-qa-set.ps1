[CmdletBinding(DefaultParameterSetName = 'Verify')]
param(
  [Parameter(Mandatory = $true, ParameterSetName = 'Verify')]
  [string]$OutputDirectory,
  [Parameter(Mandatory = $true, ParameterSetName = 'Verify')]
  [string]$ExpectedCertificateThumbprint,
  [Parameter(ParameterSetName = 'Verify')]
  [switch]$PreCompletion,
  [Parameter(ParameterSetName = 'Verify')]
  [switch]$PreFinalization,
  [Parameter(ParameterSetName = 'Verify')]
  [switch]$RequireCurrentSource,
  [Parameter(ParameterSetName = 'Verify')]
  [string]$RepoRoot = ([System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))),
  [Parameter(Mandatory = $true, ParameterSetName = 'SelfTest')]
  [switch]$SelfTest
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Assert-D4NoDuplicateJsonProperties {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ($Element.ValueKind -eq [System.Text.Json.JsonValueKind]::Object) {
    $seen = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    foreach ($property in $Element.EnumerateObject()) {
      if (-not $seen.Add($property.Name)) { throw "$Label contains duplicate JSON property '$($property.Name)'." }
      Assert-D4NoDuplicateJsonProperties -Element $property.Value -Label "$Label.$($property.Name)"
    }
  } elseif ($Element.ValueKind -eq [System.Text.Json.JsonValueKind]::Array) {
    $index = 0
    foreach ($child in $Element.EnumerateArray()) {
      Assert-D4NoDuplicateJsonProperties -Element $child -Label "$Label[$index]"
      $index += 1
    }
  }
}

function Get-D4ReceiptBoundReleaseId {
  param(
    [Parameter(Mandatory = $true)][string]$Edition,
    [Parameter(Mandatory = $true)][string]$SigningBasisSha256
  )
  if ($Edition -cne 'Local' -or $SigningBasisSha256 -cnotmatch '^[0-9a-f]{64}$') {
    throw 'The D4 receipt-bound release id requires Local and a lowercase signing-basis SHA-256.'
  }
  $payload = "schema=codehangar/receipt-bound-release-id/1`nedition=Local`nsigning_receipt_sha256=$SigningBasisSha256`n"
  return [System.Convert]::ToHexString(
    [System.Security.Cryptography.SHA256]::HashData([System.Text.Encoding]::UTF8.GetBytes($payload))
  ).ToLowerInvariant()
}

function Invoke-D4VerifierStructuralSelfTest {
  $source = [System.IO.File]::ReadAllText($PSCommandPath)
  $tokens = $null
  $parseErrors = $null
  [void][System.Management.Automation.Language.Parser]::ParseInput(
    $source,
    [ref]$tokens,
    [ref]$parseErrors
  )
  if ($parseErrors.Count -ne 0) {
    throw "verify-d4-qa-set.ps1 has $($parseErrors.Count) PowerShell parse error(s)."
  }
  foreach ($required in @(
      'codehangar/d4-qa-post-signing/2',
      'Get-CodeHangarAuthenticodeImageEvidence',
      'Get-AuthenticodeSignature',
      'Invoke-CodeHangarReleaseVerifier',
      'code-hangar-desktop.exe',
      'code-hangar-elevated.exe',
      'code-hangar-release-verify.exe',
      'code-hangar-release-manifest.json',
      'signing-basis.json',
      'qaInputs',
      'release-verifier-proof.json',
      'Launch-Code-Hangar-D4-QA.cmd',
      'OWNER-D4-QUICK-TEST.md',
      'completion.json',
      'Resolve-D4CompletionReceiptPath',
      'codehangar/d4-qa-completion-attestation/1',
      'Assert-D4CompletionAttestation',
      'completionVerified',
      'PreCompletion',
      'PreFinalization',
      'RequireCurrentSource',
      'Open-D4CurrentSourceCustody',
      'Assert-D4CurrentSourceGitState',
      'Current D4 QA source',
      'FINALIZED.json',
      'final-verification.json',
      'codehangar/d4-qa-finalized/1',
      'Get-D4ReceiptBoundReleaseId',
      'authenticode_image_sha256',
      'Zone.Identifier',
      'timestamped',
      'ConvertFrom-Json -DateKind String',
      'Assert-D4UtcTimestampString',
      'ExpectedCertificateThumbprint',
      'Assert-D4NoDuplicateJsonProperties',
      'Assert-D4ValidationEvidenceContent',
      'codehangar/qa-validation-receipt/3',
      'companion_bindings',
      'local-ci-measure-perfgate-source-bound/3',
      'connector-capability-source-bound/2',
      'npm-audit-zero-raw-json-lock-bound/2',
      'cargo-audit-zero-raw-json-lock-db-bound/2',
      'Assert-CodeHangarToolchainEvidence',
      'codehangar/release-toolchain/2',
      'npm_cli_sha256',
      'codehangar/d4-build-custody/3',
      'codehangar/d4-signing-input-custody/1',
      'codehangar/release-build-inputs/3',
      'Assert-D4BuildCustodyEvidence',
      'Assert-D4SigningCustodyEvidence',
      'contentContract',
      'Assert-D4OutputNamedStreams'
    )) {
    if ($source.IndexOf($required, [System.StringComparison]::Ordinal) -lt 0) {
      throw "Structural self-test could not find required fragment: $required"
    }
  }
  if ($source -match '(?im)^\s*(?:Remove-Item|Set-Content|Add-Content|Out-File|Copy-Item|Move-Item)\b') {
    throw 'The independent D4 verifier must be read-only.'
  }
  $validDocument = [System.Text.Json.JsonDocument]::Parse('{"outer":{"value":1},"items":[{"value":2}]}')
  try {
    Assert-D4NoDuplicateJsonProperties -Element $validDocument.RootElement -Label 'valid fixture'
  } finally {
    $validDocument.Dispose()
  }
  foreach ($duplicateJson in @(
      '{"value":1,"value":2}',
      '{"outer":{"value":1,"value":2}}',
      '{"items":[{"value":1,"value":2}]}'
    )) {
    $duplicateDocument = [System.Text.Json.JsonDocument]::Parse($duplicateJson)
    $rejected = $false
    try {
      Assert-D4NoDuplicateJsonProperties -Element $duplicateDocument.RootElement -Label 'duplicate fixture'
    } catch {
      if ($_.Exception.Message -like '*duplicate JSON property*') { $rejected = $true } else { throw }
    } finally {
      $duplicateDocument.Dispose()
    }
    if (-not $rejected) { throw "Duplicate-property JSON regression fixture was accepted: $duplicateJson" }
  }
  $basisA = Get-D4ReceiptBoundReleaseId -Edition Local -SigningBasisSha256 ('12' * 32)
  $basisB = Get-D4ReceiptBoundReleaseId -Edition Local -SigningBasisSha256 ('34' * 32)
  if ($basisA -cnotmatch '^[0-9a-f]{64}$' -or $basisA -ceq $basisB) {
    throw 'Receipt-bound release-id regression fixture did not bind the signing basis.'
  }
  Write-Output 'PASS: D4 QA independent verifier structural checks.'
}

. (Join-Path $PSScriptRoot 'packaging-common.ps1')

function Invoke-D4CurrentSourceGitText {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$GitExecutable,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $root = [System.IO.Path]::GetFullPath($RepoRoot).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  $gitMarker = Assert-CodeHangarPlainExistingPath -Path (Join-Path $root '.git') `
    -Label 'The current D4 QA source Git metadata marker'
  $result = Invoke-CodeHangarBoundedChildProcess `
    -Executable $GitExecutable `
    -Arguments (@(
        '--no-pager',
        '--no-replace-objects',
        "--git-dir=$gitMarker",
        "--work-tree=$root",
        '-c', 'core.fsmonitor=false',
        '-c', 'core.untrackedCache=false',
        '-c', 'submodule.recurse=false'
      ) + $Arguments) `
    -WorkingDirectory $root `
    -TimeoutMilliseconds 30000 `
    -MaximumStdoutBytes 65536 `
    -MaximumStderrBytes 65536 `
    -TrustedPathDirectories @([System.IO.Path]::GetDirectoryName($GitExecutable)) `
    -Label $Label
  $text = ConvertFrom-D4StrictUtf8Bytes -Bytes $result.StdoutBytes -Label "$Label output"
  return $text.TrimEnd([char[]]@("`r", "`n"))
}

function Assert-D4CurrentSourceIdentityEvidence {
  param(
    [Parameter(Mandatory = $true)]$Source,
    [Parameter(Mandatory = $true)][string]$Head,
    [Parameter(Mandatory = $true)][string]$Tree,
    [AllowEmptyString()][string]$Branch,
    [AllowEmptyString()][string]$Status
  )

  $actualHead = $Head.Trim().ToLowerInvariant()
  $actualTree = $Tree.Trim().ToLowerInvariant()
  $actualBranch = ([string]$Branch).Trim()
  if (-not [string]::IsNullOrWhiteSpace($Status)) {
    throw 'Current D4 QA source is not clean; the signed QA set is stale for this worktree.'
  }
  if ($actualHead -cne [string]$Source.head -or
      $actualTree -cne [string]$Source.tree -or
      $actualBranch -cne [string]$Source.branch) {
    throw 'Current D4 QA source HEAD, tree or branch does not match the signed QA set.'
  }
  return $true
}

function Assert-D4CurrentSourceGitState {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$GitExecutable,
    [Parameter(Mandatory = $true)]$Source
  )

  $root = [System.IO.Path]::GetFullPath($RepoRoot).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  $top = Invoke-D4CurrentSourceGitText -RepoRoot $root -GitExecutable $GitExecutable `
    -Arguments @('rev-parse', '--path-format=absolute', '--show-toplevel') -Label 'Current D4 QA source root query'
  $reportedRoot = [System.IO.Path]::GetFullPath($top).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  if (-not $reportedRoot.Equals($root, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw 'Current D4 QA source Git context resolves a different worktree.'
  }
  $inside = Invoke-D4CurrentSourceGitText -RepoRoot $root -GitExecutable $GitExecutable `
    -Arguments @('rev-parse', '--is-inside-work-tree') -Label 'Current D4 QA worktree query'
  if ($inside -cne 'true') { throw 'Current D4 QA source is not a Git worktree.' }

  $headBefore = Invoke-D4CurrentSourceGitText -RepoRoot $root -GitExecutable $GitExecutable `
    -Arguments @('rev-parse', '--verify', 'HEAD') -Label 'Current D4 QA HEAD query'
  $treeBefore = Invoke-D4CurrentSourceGitText -RepoRoot $root -GitExecutable $GitExecutable `
    -Arguments @('rev-parse', 'HEAD^{tree}') -Label 'Current D4 QA tree query'
  $branch = Invoke-D4CurrentSourceGitText -RepoRoot $root -GitExecutable $GitExecutable `
    -Arguments @('branch', '--show-current') -Label 'Current D4 QA branch query'
  $status = Invoke-D4CurrentSourceGitText -RepoRoot $root -GitExecutable $GitExecutable `
    -Arguments @('status', '--porcelain=v1', '--untracked-files=all') -Label 'Current D4 QA clean-source query'
  [void](Assert-D4CurrentSourceIdentityEvidence -Source $Source -Head $headBefore -Tree $treeBefore `
      -Branch $branch -Status $status)

  $headAfter = Invoke-D4CurrentSourceGitText -RepoRoot $root -GitExecutable $GitExecutable `
    -Arguments @('rev-parse', '--verify', 'HEAD') -Label 'Current D4 QA final HEAD query'
  $treeAfter = Invoke-D4CurrentSourceGitText -RepoRoot $root -GitExecutable $GitExecutable `
    -Arguments @('rev-parse', 'HEAD^{tree}') -Label 'Current D4 QA final tree query'
  if ($headAfter.Trim().ToLowerInvariant() -cne $headBefore.Trim().ToLowerInvariant() -or
      $treeAfter.Trim().ToLowerInvariant() -cne $treeBefore.Trim().ToLowerInvariant()) {
    throw 'Current D4 QA source changed while its identity was being verified.'
  }
  return $true
}

function Open-D4CurrentSourceCustody {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)]$Source,
    [Parameter(Mandatory = $true)]$Snapshot,
    [Parameter(Mandatory = $true)][System.Collections.Generic.List[System.IDisposable]]$ReadLocks
  )

  $root = [System.IO.Path]::GetFullPath($RepoRoot).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  Assert-FixedLocalPathChain -Path $root -Label 'Current D4 QA source' -RequireExisting
  $git = Resolve-CodeHangarGitExecutable -RepoRoot $root
  $gitLock = Open-ReleaseArtifactReadLock -Path $git -Label 'Current D4 QA Git executable'
  $ReadLocks.Add($gitLock)

  foreach ($file in @($Snapshot.files)) {
    $relative = [string]$file.path
    $full = [System.IO.Path]::GetFullPath((Join-Path $root $relative.Replace('/', '\')))
    if (-not (Test-CodeHangarPathInside -Parent $root -Child $full)) {
      throw "Current D4 QA source snapshot escaped the repository: $relative"
    }
    $stream = Open-ReleaseArtifactReadLock -Path $full -Label "Current D4 QA tracked source $relative"
    try {
      $length = [long]$stream.Length
      $sha256 = (Get-LockedStreamSha256 -Stream $stream).ToLowerInvariant()
      if ($length -ne [long]$file.bytes -or $sha256 -cne [string]$file.sha256) {
        throw "Current D4 QA tracked source no longer matches the signed snapshot: $relative"
      }
      $ReadLocks.Add($stream)
      $stream = $null
    } finally {
      if ($null -ne $stream) { $stream.Dispose() }
    }
  }

  [void](Assert-D4CurrentSourceGitState -RepoRoot $root -GitExecutable $git -Source $Source)
  return [pscustomobject]@{ RepoRoot = $root; GitExecutable = $git; Source = $Source }
}

function Get-D4SensitiveEnvironmentMaterial {
  $materials = [System.Collections.Generic.List[object]]::new()
  foreach ($name in @([System.Environment]::GetEnvironmentVariables().Keys)) {
    $nameText = [string]$name
    $isSensitive = $nameText -match '(?i)(^|[_:])(TOKEN|SECRET|PASSWORD|PASSWD|API_?KEY|PRIVATE_?KEY|ACCESS_?KEY|CREDENTIALS?|AUTH(?:ORIZATION|TOKEN)?|PAT)([_:]|$)' -or
      $nameText -match '(?i)^(?:GIT_|SSH_|NPM_CONFIG_)' -or
      $nameText -match '(?i)^(?:HTTP_PROXY|HTTPS_PROXY|ALL_PROXY|NO_PROXY|AZURE_CONFIG_DIR|DOCKER_CONFIG|KUBECONFIG|AWS_CONFIG_FILE|AWS_SHARED_CREDENTIALS_FILE|GOOGLE_APPLICATION_CREDENTIALS)$'
    if (-not $isSensitive) {
      continue
    }
    $value = [System.Environment]::GetEnvironmentVariable($nameText, 'Process')
    if ([string]::IsNullOrWhiteSpace($value)) { continue }
    $materials.Add([pscustomobject]@{ Name = $nameText; Value = $value })
  }
  return @($materials)
}

function Suspend-D4SensitiveEnvironment {
  $materials = @(Get-D4SensitiveEnvironmentMaterial)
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

function Assert-D4ExactProperties {
  param(
    [Parameter(Mandatory = $true)]$Value,
    [Parameter(Mandatory = $true)][string[]]$Expected,
    [Parameter(Mandatory = $true)][string]$Label
  )
  Assert-ExactObjectPropertyNames -Object $Value -Expected $Expected -Label $Label
}

function Assert-D4Boolean {
  param(
    [Parameter(Mandatory = $true)]$Value,
    [Parameter(Mandatory = $true)][bool]$Expected,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ($Value -isnot [bool] -or [bool]$Value -ne $Expected) {
    throw "$Label must be the JSON boolean $($Expected.ToString().ToLowerInvariant())."
  }
}

function Assert-D4NonNegativeInteger {
  param([Parameter(Mandatory = $true)]$Value, [Parameter(Mandatory = $true)][string]$Label)
  if ($Value -isnot [byte] -and $Value -isnot [int16] -and $Value -isnot [int32] -and
      $Value -isnot [int64] -and $Value -isnot [uint16] -and $Value -isnot [uint32] -and
      $Value -isnot [uint64]) {
    throw "$Label must be a JSON integer."
  }
  if ([decimal]$Value -lt 0) { throw "$Label must not be negative." }
}

function Assert-D4UtcTimestampString {
  param(
    [Parameter(Mandatory = $true)]$Value,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $parsed = [DateTimeOffset]::MinValue
  if ($Value -isnot [string] -or [string]::IsNullOrWhiteSpace($Value) -or
      ([string]$Value).IndexOf([char]0) -ge 0 -or
      -not [DateTimeOffset]::TryParse(
        [string]$Value,
        [System.Globalization.CultureInfo]::InvariantCulture,
        [System.Globalization.DateTimeStyles]::RoundtripKind,
        [ref]$parsed
      ) -or $parsed.Offset -ne [TimeSpan]::Zero) {
    throw "$Label must be an ISO-8601 UTC JSON string."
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
    "owner_test_performed=$(([bool]$Completion.ownerTest.performed).ToString().ToLowerInvariant())",
    "synthetic_project_recorded=$(([bool]$Completion.ownerTest.syntheticProjectRecorded).ToString().ToLowerInvariant())",
    "validation_receipt_revalidated=$(([bool]$Completion.validationReceiptRevalidated).ToString().ToLowerInvariant())",
    "release_inputs_revalidated=$(([bool]$Completion.releaseInputsRevalidated).ToString().ToLowerInvariant())",
    "artifacts_revalidated=$(([bool]$Completion.artifactsRevalidated).ToString().ToLowerInvariant())"
  ) -join "`n"
  return [System.Text.UTF8Encoding]::new($false).GetBytes($text + "`n")
}

function Assert-D4RsaPssSignature {
  param(
    [Parameter(Mandatory = $true)][System.Security.Cryptography.RSA]$Rsa,
    [Parameter(Mandatory = $true)][byte[]]$Payload,
    [Parameter(Mandatory = $true)][byte[]]$Signature,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if (-not $Rsa.VerifyData(
      $Payload,
      $Signature,
      [System.Security.Cryptography.HashAlgorithmName]::SHA256,
      [System.Security.Cryptography.RSASignaturePadding]::Pss
    )) {
    throw "$Label does not have a valid RSA-PSS-SHA256 signature."
  }
}

function Assert-D4CompletionAttestation {
  param(
    [Parameter(Mandatory = $true)]$Completion,
    [Parameter(Mandatory = $true)][string]$ValidationReceiptSha256,
    [Parameter(Mandatory = $true)][string]$ParentPath,
    [Parameter(Mandatory = $true)][string]$ExpectedThumbprint
  )
  Assert-D4ExactProperties -Value $Completion.attestation `
    -Expected @('schema', 'algorithm', 'signerThumbprint', 'signatureHex') `
    -Label 'The D4 completion attestation'
  foreach ($name in @('schema', 'algorithm', 'signerThumbprint', 'signatureHex')) {
    if ($Completion.attestation.$name -isnot [string]) {
      throw "The D4 completion attestation.$name must be a JSON string."
    }
  }
  $signatureHex = [string]$Completion.attestation.signatureHex
  if ([string]$Completion.attestation.schema -cne 'codehangar/d4-qa-completion-attestation/1' -or
      [string]$Completion.attestation.algorithm -cne 'RSA-PSS-SHA256' -or
      [string]$Completion.attestation.signerThumbprint -cne $ExpectedThumbprint -or
      $signatureHex -cnotmatch '^[0-9a-f]{512,2048}$' -or ($signatureHex.Length % 2) -ne 0) {
    throw 'The D4 completion attestation does not use the authorized strict signing contract.'
  }

  $authenticode = Get-AuthenticodeSignature -LiteralPath $ParentPath
  if ($authenticode.Status -ne [System.Management.Automation.SignatureStatus]::Valid -or
      $null -eq $authenticode.SignerCertificate -or
      $authenticode.SignerCertificate.Thumbprint.ToUpperInvariant() -cne $ExpectedThumbprint) {
    throw 'The D4 completion attestation cannot be checked against the authorized parent signer.'
  }
  $rsa = [System.Security.Cryptography.X509Certificates.RSACertificateExtensions]::GetRSAPublicKey($authenticode.SignerCertificate)
  if ($null -eq $rsa) { throw 'The authorized parent signer does not expose an RSA public key.' }
  [byte[]]$payload = Get-D4CompletionAttestationPayload -Completion $Completion `
    -ValidationReceiptSha256 $ValidationReceiptSha256
  [byte[]]$signatureBytes = $null
  try {
    $signatureBytes = [System.Convert]::FromHexString($signatureHex)
    Assert-D4RsaPssSignature -Rsa $rsa -Payload $payload -Signature $signatureBytes `
      -Label 'The D4 completion attestation'
  } finally {
    if ($null -ne $signatureBytes) { [System.Array]::Clear($signatureBytes, 0, $signatureBytes.Length) }
    [System.Array]::Clear($payload, 0, $payload.Length)
    $rsa.Dispose()
  }
}

function Assert-D4JsonElementPropertySet {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
    [Parameter(Mandatory = $true)][string[]]$Expected,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ($Element.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) { throw "$Label must be a JSON object." }
  $actual = @($Element.EnumerateObject() | ForEach-Object { $_.Name })
  [System.Array]::Sort($actual, [System.StringComparer]::Ordinal)
  $wanted = @($Expected)
  [System.Array]::Sort($wanted, [System.StringComparer]::Ordinal)
  if (($actual -join "`n") -cne ($wanted -join "`n")) {
    throw "$Label must contain exactly: $($wanted -join ', ')."
  }
}

function ConvertFrom-D4StrictUtf8Bytes {
  param(
    [Parameter(Mandatory = $true)][AllowEmptyCollection()][byte[]]$Bytes,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $text = [System.Text.UTF8Encoding]::new($false, $true).GetString($Bytes)
  if ($text.Length -gt 0 -and $text[0] -eq [char]0xFEFF) { $text = $text.Substring(1) }
  if ($text.IndexOf([char]0) -ge 0) { throw "$Label contains a NUL byte." }
  return $text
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
  $expectedHeader = $campaignMarker + "`n" + ($lines -join "`n") + "`n"
  $observed = [regex]::Matches($Text, '(?m)^QA validation [^\n]*$')
  if ($observed.Count -ne $lines.Count -or
      [regex]::Matches($Text, "(?m)^$([regex]::Escape($campaignMarker))`$").Count -ne 1 -or
      -not $Text.StartsWith($expectedHeader, [System.StringComparison]::Ordinal)) {
    throw "$Label does not begin with exactly the canonical QA validation binding header."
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
    [Parameter(Mandatory = $true)]$CompanionBindings
  )
  $label = "The QA validation evidence for $Name"
  if ($Bytes.Length -eq 0) { throw "$label is empty." }
  $text = ConvertFrom-D4StrictUtf8Bytes -Bytes $Bytes -Label $label
  if ($text -match '(?i)-----BEGIN (?:RSA |EC |OPENSSH |ENCRYPTED )?PRIVATE KEY-----') {
    throw "$label contains private-key PEM material."
  }
  if ($Name -in @('localCi', 'connectorBuild')) {
    $plain = [regex]::Replace($text, "`e\[[0-?]*[ -/]*[@-~]", '')
    $normalized = $plain.Replace("`r`n", "`n").Replace("`r", "`n")
    Assert-D4ValidationBindingHeader -Text $normalized -Binding $CompanionBindings -Label $label
    $terminal = $normalized.TrimEnd()
    if ($Name -eq 'localCi') {
      if ([string]$CompanionBindings.sourceHead -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
          [string]$CompanionBindings.sourceTree -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$') {
        throw 'The local-CI evidence validator requires the exact lowercase source HEAD and tree.'
      }
      $localPreflightPattern = '(?m)^Local packaging preflight passed\. No build or packaging command was run\.$'
      $connectorPreflightPattern = '(?m)^Connector packaging preflight passed\. No build or packaging command was run\.$'
      $measurePattern = '(?m)^Perf baseline written to \.local/perf-baseline\.json with SHA-256 (?<sha>[0-9a-f]{64}) for source (?<head>(?:[0-9a-f]{40}|[0-9a-f]{64})) / tree (?<tree>(?:[0-9a-f]{40}|[0-9a-f]{64})) \((?<steps>[1-9][0-9]*) steps, (?<total>[1-9][0-9]*) ms total\)\.$'
      $gatePattern = '(?m)^Perf gate passed against baseline SHA-256 (?<sha>[0-9a-f]{64}), source (?<head>(?:[0-9a-f]{40}|[0-9a-f]{64})) / tree (?<tree>(?:[0-9a-f]{40}|[0-9a-f]{64})): no step exceeded both 2x and \+5000 ms; total [1-9][0-9]* ms vs baseline [1-9][0-9]* ms \(limit [1-9][0-9]* ms\)\.$'
      $passPattern = '(?m)^Local CI passed\.$'
      $localPreflightMatches = [regex]::Matches($normalized, $localPreflightPattern)
      $connectorPreflightMatches = [regex]::Matches($normalized, $connectorPreflightPattern)
      $measureMatches = [regex]::Matches($normalized, $measurePattern)
      $gateMatches = [regex]::Matches($normalized, $gatePattern)
      $passMatches = [regex]::Matches($normalized, $passPattern)
      if ($localPreflightMatches.Count -ne 1 -or $connectorPreflightMatches.Count -ne 2 -or
          $measureMatches.Count -ne 1 -or $gateMatches.Count -ne 1 -or $passMatches.Count -ne 2 -or
          -not $terminal.EndsWith('Local CI passed.', [System.StringComparison]::Ordinal)) {
        throw 'The local-CI evidence must contain exactly one measured pass and one blocking PerfGate pass.'
      }
      $measure = $measureMatches[0]
      $gate = $gateMatches[0]
      if (-not ($localPreflightMatches[0].Index -lt $connectorPreflightMatches[0].Index -and
                $connectorPreflightMatches[0].Index -lt $measure.Index -and
                $measure.Index -lt $passMatches[0].Index -and
                $passMatches[0].Index -lt $connectorPreflightMatches[1].Index -and
                $connectorPreflightMatches[1].Index -lt $gate.Index -and
                $gate.Index -lt $passMatches[1].Index) -or
          $measure.Groups['sha'].Value -cne $gate.Groups['sha'].Value -or
          $measure.Groups['head'].Value -cne $gate.Groups['head'].Value -or
          $measure.Groups['tree'].Value -cne $gate.Groups['tree'].Value -or
          $measure.Groups['head'].Value -cne [string]$CompanionBindings.sourceHead -or
          $measure.Groups['tree'].Value -cne [string]$CompanionBindings.sourceTree -or
          $normalized.Contains('Perf gate FAILED - gross regression vs baseline:', [System.StringComparison]::Ordinal)) {
        throw 'The measured and blocking local-CI passes do not share the receipt source and exact baseline SHA-256.'
      }
      return [pscustomobject]@{ contract = 'local-ci-measure-perfgate-source-bound/3'; cargoAuditReportedDbCommit = $null }
    }
    if ($Name -eq 'connectorBuild' -and
        $terminal -cnotmatch 'Connector frontend capability check passed \([1-9][0-9]* text assets\)\.$') {
      throw 'The Connector-build evidence does not end with its exact capability-check marker.'
    }
    return [pscustomobject]@{ contract = 'connector-capability-source-bound/2'; cargoAuditReportedDbCommit = $null }
  }

  $document = $null
  try {
    $document = [System.Text.Json.JsonDocument]::Parse($text)
    $root = $document.RootElement
    Assert-D4NoDuplicateJsonProperties -Element $root -Label $label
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
        throw 'The npm-audit evidence is not a zero-vulnerability JSON report.'
      }
      Assert-D4JsonElementPropertySet -Element $counts -Expected @('info', 'low', 'moderate', 'high', 'critical', 'total') -Label 'npm audit vulnerability counts'
      foreach ($severity in @('info', 'low', 'moderate', 'high', 'critical', 'total')) {
        [long]$count = -1
        $value = $counts.GetProperty($severity)
        if ($value.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
            -not $value.TryGetInt64([ref]$count) -or $count -ne 0) {
          throw "The npm-audit evidence reports a nonzero or invalid '$severity' count."
        }
      }
      return [pscustomobject]@{ contract = 'npm-audit-zero-raw-json-lock-bound/2'; cargoAuditReportedDbCommit = $null }
    }
    $database = $root.GetProperty('database')
    $vulnerabilities = $root.GetProperty('vulnerabilities')
    Assert-D4JsonElementPropertySet -Element $vulnerabilities -Expected @('found', 'count', 'list') -Label 'cargo audit vulnerabilities'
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
          $databaseCommit.GetString() -cnotmatch '^[0-9a-f]{40}$'))) {
      throw 'The cargo-audit evidence is not a zero-vulnerability JSON report.'
    }
    return [pscustomobject]@{
      contract = 'cargo-audit-zero-raw-json-lock-db-bound/2'
      cargoAuditReportedDbCommit = if ($databaseCommit.ValueKind -eq [System.Text.Json.JsonValueKind]::Null) { $null } else { $databaseCommit.GetString() }
    }
  } catch [System.Text.Json.JsonException] {
    throw "$label is not strict JSON: $($_.Exception.Message)"
  } finally {
    if ($null -ne $document) { $document.Dispose() }
  }
}

function Read-D4BoundFileBytes {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][long]$ExpectedLength,
    [Parameter(Mandatory = $true)][string]$ExpectedSha256,
    [Parameter(Mandatory = $true)][string]$Label,
    [long]$MaximumBytes = 67108864
  )
  $full = Assert-RegularReleaseFile -Path ([System.IO.Path]::GetFullPath($Path)) -Label $Label
  $stream = $null
  [byte[]]$bytes = $null
  try {
    $stream = [System.IO.FileStream]::new($full, 'Open', 'Read', 'Read')
    $length = [long]$stream.Length
    if ($length -ne $ExpectedLength -or $length -le 0 -or $length -gt $MaximumBytes -or $length -gt [int]::MaxValue) {
      throw "$Label has an unexpected or unsafe byte count."
    }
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
    if ($sha256 -cne $ExpectedSha256 -or $stream.Length -ne $length) {
      throw "$Label changed or no longer matches its bound SHA-256."
    }
    return [pscustomobject]@{ Bytes = $bytes; Length = $length; Sha256 = $sha256 }
  } catch {
    if ($null -ne $bytes) { [System.Array]::Clear($bytes, 0, $bytes.Length) }
    throw
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
  }
}

function Assert-D4BoundTextExcludesPrivateKey {
  param(
    [Parameter(Mandatory = $true)]$Evidence,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $boundBytes = Read-D4BoundFileBytes -Path $Evidence.Path -ExpectedLength $Evidence.Length `
    -ExpectedSha256 $Evidence.Sha256 -Label $Label
  try {
    $text = ConvertFrom-D4StrictUtf8Bytes -Bytes $boundBytes.Bytes -Label $Label
    if ($text -match '(?i)-----BEGIN (?:RSA |EC |OPENSSH |ENCRYPTED )?PRIVATE KEY-----') {
      throw "$Label contains private-key PEM material."
    }
  } finally {
    [System.Array]::Clear($boundBytes.Bytes, 0, $boundBytes.Bytes.Length)
  }
}

function Read-D4SmallJson {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label,
    [int]$MaximumBytes = 262144,
    [switch]$RejectBom
  )
  $full = Assert-RegularReleaseFile -Path ([System.IO.Path]::GetFullPath($Path)) -Label $Label
  $stream = $null
  $document = $null
  [byte[]]$bytes = $null
  try {
    $stream = [System.IO.FileStream]::new($full, 'Open', 'Read', 'Read')
    $length = [long]$stream.Length
    if ($length -lt 2 -or $length -gt $MaximumBytes) {
      throw "$Label must contain 2 through $MaximumBytes bytes."
    }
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
    $text = [System.Text.UTF8Encoding]::new($false, $true).GetString($bytes)
    if ($text.Length -gt 0 -and $text[0] -eq [char]0xFEFF) {
      if ($RejectBom) { throw "$Label must be UTF-8 without a byte-order mark." }
      $text = $text.Substring(1)
    }
    $document = [System.Text.Json.JsonDocument]::Parse($text)
    Assert-D4NoDuplicateJsonProperties -Element $document.RootElement -Label $Label
    $value = $text | ConvertFrom-Json -DateKind String
  } catch {
    throw "$Label is not strict UTF-8 JSON: $($_.Exception.Message)"
  } finally {
    if ($null -ne $bytes) { [System.Array]::Clear($bytes, 0, $bytes.Length) }
    if ($null -ne $document) { $document.Dispose() }
    if ($null -ne $stream) { $stream.Dispose() }
  }
  return [pscustomobject]@{
    Evidence = [pscustomobject]@{ Path = $full; FileName = [System.IO.Path]::GetFileName($full); Length = $length; Sha256 = $sha256 }
    Value = $value
  }
}

function Resolve-D4ReceiptRelativeFile {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)][string]$RelativePath,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $normalized = $RelativePath.Replace('\', '/')
  $segments = @($normalized.Split('/'))
  if ([string]::IsNullOrWhiteSpace($RelativePath) -or
      [System.IO.Path]::IsPathRooted($RelativePath) -or
      $RelativePath.Contains(':') -or
      $normalized -cnotmatch '^[A-Za-z0-9._-]+(?:/[A-Za-z0-9._-]+)*$' -or
      @($segments | Where-Object { $_ -in @('.', '..') -or $_ -match '^(?i:con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)' }).Count -ne 0) {
    throw "$Label contains an unsafe relative path: '$RelativePath'"
  }
  $candidate = [System.IO.Path]::GetFullPath((Join-Path $Root $normalized.Replace('/', '\')))
  if (-not (Test-CodeHangarPathInside -Parent $Root -Child $candidate)) {
    throw "$Label resolves outside the D4 QA output."
  }
  return $candidate
}

function Assert-D4Sha256 {
  param([Parameter(Mandatory = $true)][string]$Value, [Parameter(Mandatory = $true)][string]$Label)
  if ($Value -cnotmatch '^[0-9a-f]{64}$') { throw "$Label must be 64 lowercase hexadecimal characters." }
}

function Get-D4ExactFileCustodyContractSha256 {
  param(
    [Parameter(Mandatory = $true)][string]$Schema,
    [Parameter(Mandatory = $true)]$Members
  )
  $lines = @($Members.PSObject.Properties | Sort-Object -Property Name -CaseSensitive | ForEach-Object {
      $member = $_.Value
      "$($_.Name)=$([long]$member.bytes):$([string]$member.sha256)"
    })
  return (Get-StringSha256 -Value ("schema=$Schema`n" + ($lines -join "`n") + "`n")).ToLowerInvariant()
}

function Assert-D4ExactFileCustodyEvidence {
  param(
    [Parameter(Mandatory = $true)]$Evidence,
    [Parameter(Mandatory = $true)][string]$ExpectedSchema,
    [Parameter(Mandatory = $true)][string[]]$ExpectedMembers,
    [Parameter(Mandatory = $true)][string]$Label
  )
  Assert-D4ExactProperties -Value $Evidence -Expected @('schema', 'contractSha256', 'members') -Label $Label
  if ([string]$Evidence.schema -cne $ExpectedSchema) { throw "$Label schema is unsupported." }
  Assert-D4Sha256 -Value ([string]$Evidence.contractSha256) -Label "$Label contract SHA-256"
  Assert-D4ExactProperties -Value $Evidence.members -Expected $ExpectedMembers -Label "$Label members"
  foreach ($property in @($Evidence.members.PSObject.Properties)) {
    Assert-D4ExactProperties -Value $property.Value -Expected @('bytes', 'sha256') `
      -Label "$Label member $($property.Name)"
    Assert-D4NonNegativeInteger -Value $property.Value.bytes -Label "$Label member $($property.Name) byte count"
    if ([long]$property.Value.bytes -le 0) { throw "$Label member $($property.Name) must not be empty." }
    Assert-D4Sha256 -Value ([string]$property.Value.sha256) -Label "$Label member $($property.Name) SHA-256"
  }
  $contract = Get-D4ExactFileCustodyContractSha256 -Schema $ExpectedSchema -Members $Evidence.members
  if ($contract -cne [string]$Evidence.contractSha256) { throw "$Label contract hash is invalid." }
  return $true
}

function Get-D4ValidationInputCustodyContractSha256 {
  param([Parameter(Mandatory = $true)]$Validation)
  $members = [pscustomobject][ordered]@{
    cargo_audit_vulnerabilities = [pscustomobject][ordered]@{
      bytes = [long]$Validation.evidence.cargoAuditVulnerabilities.bytes
      sha256 = [string]$Validation.evidence.cargoAuditVulnerabilities.sha256
    }
    connector_build = [pscustomobject][ordered]@{
      bytes = [long]$Validation.evidence.connectorBuild.bytes
      sha256 = [string]$Validation.evidence.connectorBuild.sha256
    }
    local_ci = [pscustomobject][ordered]@{
      bytes = [long]$Validation.evidence.localCi.bytes
      sha256 = [string]$Validation.evidence.localCi.sha256
    }
    npm_audit_vulnerabilities = [pscustomobject][ordered]@{
      bytes = [long]$Validation.evidence.npmAuditVulnerabilities.bytes
      sha256 = [string]$Validation.evidence.npmAuditVulnerabilities.sha256
    }
    validation_receipt = [pscustomobject][ordered]@{
      bytes = [long]$Validation.receipt.bytes
      sha256 = [string]$Validation.receipt.sha256
    }
  }
  return Get-D4ExactFileCustodyContractSha256 `
    -Schema 'codehangar/d4-validation-input-custody/1' -Members $members
}

function Assert-D4BuildCustodyEvidence {
  param(
    [Parameter(Mandatory = $true)]$Evidence,
    [Parameter(Mandatory = $true)]$Source,
    [Parameter(Mandatory = $true)]$ReceiptInputs,
    [Parameter(Mandatory = $true)]$ReceiptValidation,
    [Parameter(Mandatory = $true)]$ReceiptToolchain,
    [Parameter(Mandatory = $true)][string]$ExpectedValidationToolchainContractSha256,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $properties = @(
    'schema', 'source', 'dependencies', 'exactToolchainContractSha256', 'exactToolchain',
    'validationToolchainContractSha256', 'buildToolchainContractSha256', 'buildToolchain',
    'generatedInputContractSha256', 'generatedInputs', 'validationInputContractSha256',
    'buildInputs', 'contractSha256'
  )
  Assert-D4ExactProperties -Value $Evidence -Expected $properties -Label $Label
  if ([string]$Evidence.schema -cne 'codehangar/d4-build-custody/3') { throw "$Label schema is unsupported." }
  Assert-D4ExactProperties -Value $Evidence.source -Expected @('commit', 'schema', 'fileCount', 'treeSha256') `
    -Label "$Label source"
  Assert-D4ExactProperties -Value $Evidence.dependencies -Expected @('schema', 'fileCount', 'treeSha256') `
    -Label "$Label dependencies"
  if ([string]$Evidence.source.commit -cne [string]$Source.head -or
      [string]$Evidence.source.schema -cne 'codehangar/release-source-snapshot/1' -or
      [string]$Evidence.dependencies.schema -cne 'codehangar/release-node-modules-snapshot/1') {
    throw "$Label does not bind the expected isolated source and dependency schemas."
  }
  foreach ($record in @($Evidence.source, $Evidence.dependencies)) {
    Assert-D4NonNegativeInteger -Value $record.fileCount -Label "$Label file count"
    if ([long]$record.fileCount -le 0) { throw "$Label source and dependency trees must be non-empty." }
    Assert-D4Sha256 -Value ([string]$record.treeSha256) -Label "$Label tree SHA-256"
  }
  foreach ($name in @(
      'exactToolchainContractSha256', 'validationToolchainContractSha256',
      'buildToolchainContractSha256', 'generatedInputContractSha256',
      'validationInputContractSha256', 'contractSha256'
    )) {
    Assert-D4Sha256 -Value ([string]$Evidence.$name) -Label "$Label $name"
  }
  [void](Assert-D4ExactFileCustodyEvidence -Evidence $Evidence.exactToolchain `
      -ExpectedSchema 'codehangar/release-toolchain-custody/1' `
      -ExpectedMembers @('cargo', 'git', 'node', 'npm_cli', 'perl', 'pwsh', 'rustc') -Label "$Label exact toolchain")
  if ([string]$Evidence.exactToolchain.contractSha256 -cne [string]$Evidence.exactToolchainContractSha256) {
    throw "$Label exact toolchain contract references disagree."
  }
  [void](Assert-CodeHangarToolchainEvidence -Evidence $Evidence.buildToolchain -Label "$Label build toolchain")
  if ([string]$Evidence.buildToolchain.contract_sha256 -cne [string]$Evidence.buildToolchainContractSha256 -or
      [string]$Evidence.validationToolchainContractSha256 -cne $ExpectedValidationToolchainContractSha256) {
    throw "$Label toolchain contracts are not bound to their complete evidence."
  }
  $toolMappings = [ordered]@{
    cargo = 'cargo_sha256'; git = 'git_sha256'; node = 'node_sha256'
    npm_cli = 'npm_cli_sha256'; rustc = 'rustc_sha256'
  }
  foreach ($mapping in $toolMappings.GetEnumerator()) {
    $member = $Evidence.exactToolchain.members.PSObject.Properties[$mapping.Key].Value
    if ([string]$member.sha256 -cne [string]$ReceiptToolchain.($mapping.Value) -or
        [string]$member.sha256 -cne [string]$Evidence.buildToolchain.($mapping.Value)) {
      throw "$Label exact $($mapping.Key) bytes disagree with the validation or build toolchain."
    }
  }
  [void](Assert-D4ExactFileCustodyEvidence -Evidence $Evidence.generatedInputs `
      -ExpectedSchema 'codehangar/d4-generated-build-inputs/1' `
      -ExpectedMembers @('npm_config_evidence', 'npm_global_config', 'npm_user_config', 'tauri_config') `
      -Label "$Label generated inputs")
  if ([string]$Evidence.generatedInputs.contractSha256 -cne [string]$Evidence.generatedInputContractSha256 -or
      [long]$Evidence.generatedInputs.members.tauri_config.bytes -ne [long]$ReceiptInputs.qaConfig.bytes -or
      [string]$Evidence.generatedInputs.members.tauri_config.sha256 -cne [string]$ReceiptInputs.qaConfig.sha256 -or
      [long]$Evidence.generatedInputs.members.npm_config_evidence.bytes -ne [long]$ReceiptInputs.npmConfig.bytes -or
      [string]$Evidence.generatedInputs.members.npm_config_evidence.sha256 -cne [string]$ReceiptInputs.npmConfig.sha256) {
    throw "$Label generated input identities do not match the published QA inputs."
  }
  $validationContract = Get-D4ValidationInputCustodyContractSha256 -Validation $ReceiptValidation
  if ([string]$Evidence.validationInputContractSha256 -cne $validationContract) {
    throw "$Label does not bind the exact copied validation receipt and four companions."
  }
  [void](Assert-CodeHangarBuildInputEvidence -Evidence $Evidence.buildInputs -Label "$Label ambient build inputs")
  if ([long]$Evidence.buildInputs.dependency_file_count -ne [long]$Evidence.dependencies.fileCount -or
      [string]$Evidence.buildInputs.dependency_sha256 -cne [string]$Evidence.dependencies.treeSha256) {
    throw "$Label dependency tree disagrees with the ambient build-input evidence."
  }
  $body = [ordered]@{}
  foreach ($name in $properties) {
    if ($name -ceq 'contractSha256') { continue }
    $body[$name] = $Evidence.$name
  }
  if ((Get-StringSha256 -Value ($body | ConvertTo-Json -Depth 20 -Compress)).ToLowerInvariant() -cne
      [string]$Evidence.contractSha256) {
    throw "$Label outer contract hash is invalid."
  }
  return $true
}

function Get-D4SignerPublicBlobSha256 {
  param([Parameter(Mandatory = $true)][System.Security.Cryptography.X509Certificates.X509Certificate2]$Certificate)
  $rsa = [System.Security.Cryptography.X509Certificates.RSACertificateExtensions]::GetRSAPublicKey($Certificate)
  if ($null -eq $rsa) { throw 'The authorized D4 signer does not expose an RSA public key.' }
  try {
    $parameters = $rsa.ExportParameters($false)
    [byte[]]$exponent = $parameters.Exponent
    [byte[]]$modulus = $parameters.Modulus
    if ($null -eq $exponent -or $null -eq $modulus -or $exponent.Length -lt 3 -or
        $exponent.Length -gt 8 -or $modulus.Length -lt 384 -or $modulus.Length -gt 1024) {
      throw 'The authorized D4 signer RSA key is outside the audited bounds.'
    }
    $header = [byte[]]::new(24)
    [System.BitConverter]::GetBytes([uint32]0x31415352).CopyTo($header, 0)
    [System.BitConverter]::GetBytes([uint32]($modulus.Length * 8)).CopyTo($header, 4)
    [System.BitConverter]::GetBytes([uint32]$exponent.Length).CopyTo($header, 8)
    [System.BitConverter]::GetBytes([uint32]$modulus.Length).CopyTo($header, 12)
    $blob = [byte[]]::new($header.Length + $exponent.Length + $modulus.Length)
    $header.CopyTo($blob, 0); $exponent.CopyTo($blob, $header.Length)
    $modulus.CopyTo($blob, $header.Length + $exponent.Length)
    return (Get-StringSha256 -Value ([System.Convert]::ToHexString($blob))).ToLowerInvariant()
  } finally {
    $rsa.Dispose()
  }
}

function Assert-D4SigningCustodyEvidence {
  param(
    [Parameter(Mandatory = $true)]$Evidence,
    [Parameter(Mandatory = $true)]$SigningReceipt,
    [Parameter(Mandatory = $true)][string]$ExpectedThumbprint,
    [Parameter(Mandatory = $true)][System.Security.Cryptography.X509Certificates.X509Certificate2]$SignerCertificate,
    [Parameter(Mandatory = $true)][string]$Label
  )
  Assert-D4ExactProperties -Value $Evidence -Expected @(
    'schema', 'contractSha256', 'certificate', 'publicBlob', 'privateKey', 'signTool',
    'manifestScript', 'verifierScript', 'verifierHost', 'timestampPolicy'
  ) -Label $Label
  if ([string]$Evidence.schema -cne 'codehangar/d4-signing-input-custody/1') { throw "$Label schema is unsupported." }
  Assert-D4Sha256 -Value ([string]$Evidence.contractSha256) -Label "$Label contract SHA-256"
  Assert-D4ExactProperties -Value $Evidence.certificate -Expected @(
    'store', 'thumbprint', 'derSha256', 'publicBlobSha256', 'ekuOids', 'privateKeyHandleHeld'
  ) -Label "$Label certificate"
  Assert-D4Boolean -Value $Evidence.certificate.privateKeyHandleHeld -Expected $true `
    -Label "$Label certificate private-key custody"
  foreach ($name in @('derSha256', 'publicBlobSha256')) {
    Assert-D4Sha256 -Value ([string]$Evidence.certificate.$name) -Label "$Label certificate $name"
  }
  $actualDerSha256 = [System.Convert]::ToHexString(
    [System.Security.Cryptography.SHA256]::HashData($SignerCertificate.RawData)
  ).ToLowerInvariant()
  $actualEkuOids = @($SignerCertificate.EnhancedKeyUsageList | ForEach-Object { [string]$_.ObjectId } | Sort-Object)
  $recordedEkuOids = @($Evidence.certificate.ekuOids | ForEach-Object { [string]$_ } | Sort-Object)
  if ([string]$Evidence.certificate.store -cne 'CurrentUser/My' -or
      [string]$Evidence.certificate.thumbprint -cne $ExpectedThumbprint -or
      [string]$Evidence.certificate.derSha256 -cne $actualDerSha256 -or
      [string]$Evidence.certificate.publicBlobSha256 -cne (Get-D4SignerPublicBlobSha256 -Certificate $SignerCertificate) -or
      ($recordedEkuOids -join "`n") -cne ($actualEkuOids -join "`n")) {
    throw "$Label certificate identity or EKU policy disagrees with the exact Authenticode signer."
  }
  foreach ($spec in @(
      [pscustomobject]@{ Name = 'publicBlob'; Path = $true },
      [pscustomobject]@{ Name = 'privateKey'; Path = $false },
      [pscustomobject]@{ Name = 'manifestScript'; Path = $true },
      [pscustomobject]@{ Name = 'verifierScript'; Path = $true },
      [pscustomobject]@{ Name = 'verifierHost'; Path = $true }
    )) {
    $expectedProperties = if ($spec.Path) { @('fileName', 'bytes', 'sha256', 'pathSha256') } else { @('fileName', 'bytes', 'sha256') }
    $record = $Evidence.PSObject.Properties[$spec.Name].Value
    Assert-D4ExactProperties -Value $record -Expected $expectedProperties -Label "$Label $($spec.Name)"
    Assert-D4NonNegativeInteger -Value $record.bytes -Label "$Label $($spec.Name) byte count"
    if ([long]$record.bytes -le 0) { throw "$Label $($spec.Name) must not be empty." }
    Assert-D4Sha256 -Value ([string]$record.sha256) -Label "$Label $($spec.Name) SHA-256"
    if ($spec.Path) { Assert-D4Sha256 -Value ([string]$record.pathSha256) -Label "$Label $($spec.Name) path SHA-256" }
  }
  Assert-D4ExactProperties -Value $Evidence.signTool -Expected @(
    'fileName', 'bytes', 'sha256', 'pathSha256', 'sdkVersion', 'fileVersion', 'signerThumbprint'
  ) -Label "$Label signing tool"
  Assert-D4NonNegativeInteger -Value $Evidence.signTool.bytes -Label "$Label signing-tool byte count"
  if ([long]$Evidence.signTool.bytes -le 0) { throw "$Label signing tool must not be empty." }
  foreach ($name in @('sha256', 'pathSha256')) {
    Assert-D4Sha256 -Value ([string]$Evidence.signTool.$name) -Label "$Label signing tool $name"
  }
  if ([string]$Evidence.signTool.signerThumbprint -cnotmatch '^[0-9A-F]{40}$') {
    throw "$Label signing-tool signer thumbprint is invalid."
  }
  Assert-D4ExactProperties -Value $Evidence.timestampPolicy -Expected @('mode', 'url') -Label "$Label timestamp policy"
  if ([string]$Evidence.timestampPolicy.mode -cne 'none-offline' -or $null -ne $Evidence.timestampPolicy.url) {
    throw "$Label timestamp policy is not the required offline no-timestamp policy."
  }
  $contractMembers = [pscustomobject][ordered]@{
    manifest_script = [pscustomobject]@{ bytes = $Evidence.manifestScript.bytes; sha256 = $Evidence.manifestScript.sha256 }
    private_key = [pscustomobject]@{ bytes = $Evidence.privateKey.bytes; sha256 = $Evidence.privateKey.sha256 }
    public_blob = [pscustomobject]@{ bytes = $Evidence.publicBlob.bytes; sha256 = $Evidence.publicBlob.sha256 }
    pwsh = [pscustomobject]@{ bytes = $Evidence.verifierHost.bytes; sha256 = $Evidence.verifierHost.sha256 }
    sign_tool = [pscustomobject]@{ bytes = $Evidence.signTool.bytes; sha256 = $Evidence.signTool.sha256 }
    verifier_script = [pscustomobject]@{ bytes = $Evidence.verifierScript.bytes; sha256 = $Evidence.verifierScript.sha256 }
  }
  # The builder hashes the signing inputs as exact files under their files schema
  # (build-d4-qa-set.ps1, Open-CodeHangarExactFileCustody), not the evidence's own schema.
  if ((Get-D4ExactFileCustodyContractSha256 -Schema 'codehangar/d4-signing-input-files/1' -Members $contractMembers) -cne
      [string]$Evidence.contractSha256) {
    throw "$Label exact-file contract hash is invalid."
  }
  if ([string]$SigningReceipt.certificate.thumbprint -cne [string]$Evidence.certificate.thumbprint -or
      [string]$SigningReceipt.certificate.derSha256 -cne [string]$Evidence.certificate.derSha256 -or
      [string]$SigningReceipt.certificate.store -cne [string]$Evidence.certificate.store -or
      (@($SigningReceipt.certificate.ekuOids | Sort-Object) -join "`n") -cne ($recordedEkuOids -join "`n") -or
      [string]$SigningReceipt.signTool.sha256 -cne [string]$Evidence.signTool.sha256 -or
      [string]$SigningReceipt.signTool.pathSha256 -cne [string]$Evidence.signTool.pathSha256 -or
      [string]$SigningReceipt.signTool.custodyContractSha256 -cne [string]$Evidence.contractSha256 -or
      [string]$SigningReceipt.signTool.sdkVersion -cne [string]$Evidence.signTool.sdkVersion -or
      [string]$SigningReceipt.signTool.fileVersion -cne [string]$Evidence.signTool.fileVersion -or
      [string]$SigningReceipt.signTool.signerThumbprint -cne [string]$Evidence.signTool.signerThumbprint -or
      [string]$Evidence.signTool.fileName -cne [string]$SigningReceipt.signTool.fileName -or
      [System.IO.Path]::GetFileName([string]$SigningReceipt.signTool.fileName) -cne [string]$SigningReceipt.signTool.fileName) {
    throw "$Label does not match the published certificate and signing-tool identity."
  }
  if ([string]$Evidence.manifestScript.fileName -cne 'new-release-identity-manifest.ps1' -or
      [string]$Evidence.verifierScript.fileName -cne 'verify-d4-qa-set.ps1' -or
      [string]$Evidence.verifierHost.fileName -cne 'pwsh.exe') {
    throw "$Label does not bind the expected signing and verification entry points."
  }
  return $true
}

function Assert-D4RecordedFile {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)]$Record,
    [Parameter(Mandatory = $true)][string]$ExpectedRelativePath,
    [Parameter(Mandatory = $true)][string]$Label
  )
  Assert-D4ExactProperties -Value $Record -Expected @('path', 'bytes', 'sha256') -Label "$Label receipt"
  if ([string]$Record.path -cne $ExpectedRelativePath) { throw "$Label has an unexpected receipt path." }
  Assert-D4NonNegativeInteger -Value $Record.bytes -Label "$Label byte count"
  Assert-D4Sha256 -Value ([string]$Record.sha256) -Label "$Label SHA-256"
  $path = Resolve-D4ReceiptRelativeFile -Root $Root -RelativePath ([string]$Record.path) -Label $Label
  $evidence = Get-StableReleaseArtifactEvidence -Path $path -Label $Label
  if ($evidence.Length -ne [long]$Record.bytes -or $evidence.Sha256 -cne [string]$Record.sha256) {
    throw "$Label no longer matches the post-signing receipt."
  }
  return $evidence
}

function Assert-D4SignedArtifact {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)]$ReceiptArtifact,
    [Parameter(Mandatory = $true)][string]$ExpectedRelativePath,
    [Parameter(Mandatory = $true)][string]$ExpectedThumbprint,
    [Parameter(Mandatory = $true)][string]$Label
  )
  Assert-D4ExactProperties -Value $ReceiptArtifact -Expected @(
    'path', 'bytes', 'sha256', 'authenticodeImageSha256',
    'authenticodeStatus', 'signerThumbprint', 'timestamped'
  ) -Label "$Label receipt"
  if ([string]$ReceiptArtifact.path -cne $ExpectedRelativePath) {
    throw "$Label has an unexpected receipt path."
  }
  $path = Resolve-D4ReceiptRelativeFile -Root $Root -RelativePath ([string]$ReceiptArtifact.path) -Label $Label
  Assert-D4NonNegativeInteger -Value $ReceiptArtifact.bytes -Label "$Label byte count"
  Assert-D4Sha256 -Value ([string]$ReceiptArtifact.sha256) -Label "$Label SHA-256"
  Assert-D4Sha256 -Value ([string]$ReceiptArtifact.authenticodeImageSha256) -Label "$Label Authenticode image SHA-256"
  $evidence = Get-CodeHangarAuthenticodeImageEvidence -Path $path -Label $Label
  if ($evidence.Length -ne [long]$ReceiptArtifact.bytes -or
      $evidence.Sha256 -cne [string]$ReceiptArtifact.sha256 -or
      $evidence.ImageSha256 -cne [string]$ReceiptArtifact.authenticodeImageSha256) {
    throw "$Label bytes no longer match the post-signing receipt."
  }
  $signature = Get-AuthenticodeSignature -LiteralPath $path
  Assert-D4Boolean -Value $ReceiptArtifact.timestamped -Expected $false -Label "$Label timestamped"
  if ($signature.Status -ne [System.Management.Automation.SignatureStatus]::Valid -or
      $null -eq $signature.SignerCertificate -or
      $signature.SignerCertificate.Thumbprint.ToUpperInvariant() -cne $ExpectedThumbprint -or
      [string]$ReceiptArtifact.authenticodeStatus -cne 'Valid' -or
      [string]$ReceiptArtifact.signerThumbprint -cne $ExpectedThumbprint) {
    throw "$Label does not have the exact valid QA Authenticode signer."
  }
  if ($null -ne $signature.TimeStamperCertificate) {
    throw "$Label unexpectedly contains a timestamp; the offline QA signing contract forbids one."
  }
  return $evidence
}

function Assert-D4SourceSnapshot {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)]$Source,
    [Parameter(Mandatory = $true)]$BasisSource
  )
  Assert-D4ExactProperties -Value $Source -Expected @(
    'branch', 'head', 'tree', 'cleanBeforeBuild', 'cleanAfterBuild',
    'trackedFileCount', 'trackedFilesSha256', 'sourceSnapshot'
  ) -Label 'The D4 source receipt'
  Assert-D4Boolean -Value $Source.cleanBeforeBuild -Expected $true -Label 'source.cleanBeforeBuild'
  Assert-D4Boolean -Value $Source.cleanAfterBuild -Expected $true -Label 'source.cleanAfterBuild'
  Assert-D4NonNegativeInteger -Value $Source.trackedFileCount -Label 'source.trackedFileCount'
  Assert-D4Sha256 -Value ([string]$Source.trackedFilesSha256) -Label 'Tracked-files snapshot SHA-256'
  if ([string]$Source.head -cnotmatch '^[0-9a-f]{40}(?:[0-9a-f]{24})?$' -or
      [string]$Source.tree -cnotmatch '^[0-9a-f]{40}(?:[0-9a-f]{24})?$') {
    throw 'The D4 source receipt has an invalid HEAD or tree id.'
  }
  Assert-D4ExactProperties -Value $BasisSource -Expected @(
    'branch', 'head', 'tree', 'trackedFileCount', 'trackedFilesSha256'
  ) -Label 'The D4 signing-basis source'
  foreach ($field in @('branch', 'head', 'tree', 'trackedFileCount', 'trackedFilesSha256')) {
    if ([string]$BasisSource.$field -cne [string]$Source.$field) {
      throw "The signing basis and post-signing source disagree on $field."
    }
  }

  $snapshotEvidence = Assert-D4RecordedFile -Root $Root -Record $Source.sourceSnapshot `
    -ExpectedRelativePath 'source-snapshot.json' -Label 'The D4 QA source snapshot'
  $snapshot = (Read-D4SmallJson -Path $snapshotEvidence.Path -Label 'The D4 QA source snapshot' -MaximumBytes 4194304).Value
  Assert-D4ExactProperties -Value $snapshot -Expected @(
    'schema', 'createdAtUtc', 'branch', 'head', 'tree', 'trackedFileCount',
    'trackedFilesSha256', 'files'
  ) -Label 'The D4 QA source snapshot'
  if ([string]$snapshot.schema -cne 'codehangar/qa-source-snapshot/1') {
    throw 'The D4 QA source snapshot schema is unsupported.'
  }
  foreach ($field in @('branch', 'head', 'tree', 'trackedFileCount', 'trackedFilesSha256')) {
    if ([string]$snapshot.$field -cne [string]$Source.$field) {
      throw "The D4 QA source snapshot disagrees with the receipt on $field."
    }
  }
  $canonicalFiles = [System.Collections.Generic.List[object]]::new()
  foreach ($file in @($snapshot.files)) {
    Assert-D4ExactProperties -Value $file -Expected @('path', 'bytes', 'sha256') -Label 'A tracked-source snapshot file'
    $path = [string]$file.path
    if ([string]::IsNullOrWhiteSpace($path) -or [System.IO.Path]::IsPathRooted($path) -or
        $path.Contains('\') -or $path.Contains(':') -or $path -eq '..' -or
        $path.StartsWith('../', [System.StringComparison]::Ordinal)) {
      throw "The source snapshot contains an unsafe tracked path: '$path'"
    }
    Assert-D4NonNegativeInteger -Value $file.bytes -Label "Tracked source $path byte count"
    Assert-D4Sha256 -Value ([string]$file.sha256) -Label "Tracked source $path SHA-256"
    $canonicalFiles.Add([ordered]@{ path = $path; bytes = [long]$file.bytes; sha256 = [string]$file.sha256 })
  }
  if ($canonicalFiles.Count -ne [long]$Source.trackedFileCount) {
    throw 'The source snapshot file count does not match the receipt.'
  }
  $canonical = ConvertTo-Json -InputObject @($canonicalFiles) -Depth 4 -Compress
  if ((Get-StringSha256 -Value $canonical).ToLowerInvariant() -cne [string]$Source.trackedFilesSha256) {
    throw 'The source snapshot inventory digest does not match the signing basis.'
  }
  return $snapshotEvidence
}

function Assert-D4ValidationCompanionShape {
  param(
    [Parameter(Mandatory = $true)]$Binding,
    [Parameter(Mandatory = $true)]$ExpectedSource,
    [Parameter(Mandatory = $true)]$ExpectedLocks,
    [Parameter(Mandatory = $true)][string]$ExpectedToolchainContractSha256,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $names = @('localCi', 'connectorBuild', 'npmAuditVulnerabilities', 'cargoAuditVulnerabilities')
  $properties = @(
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
  )
  Assert-D4ExactProperties -Value $Binding -Expected $properties -Label $Label
  foreach ($name in @(
      'sourceHead', 'sourceTree', 'sourceBranch', 'trackedFilesSha256',
      'sourceCommitBlobInventorySha256', 'sourceGitObjectFormat', 'sourceSnapshotMode',
      'packageLockSha256', 'cargoLockSha256', 'toolchainContractSha256', 'pwshSha256',
      'npmCliSha256', 'cargoAuditExecutableSha256', 'toolTrustBoundary',
      'runtimeClosureSha256', 'npmRuntimeClosureSha256', 'buildInputContractSha256',
      'dependencyTreeSha256', 'cargoAdvisoryDbHead', 'cargoAdvisoryDbTree',
      'cargoAdvisoryDbTrackedFilesSha256', 'cargoAdvisoryDbCommitBlobInventorySha256',
      'cargoAdvisoryDbGitObjectFormat', 'cargoAdvisoryDbSnapshotMode',
      'webView2InstallerSha256', 'npmAuditNetworkMode', 'cargoAuditNetworkMode',
      'networkEnforcement'
    )) {
    if ($Binding.$name -isnot [string]) { throw "$Label.$name must be a JSON string." }
  }
  if ([string]$Binding.sourceHead -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
      [string]$Binding.sourceTree -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
      [string]::IsNullOrWhiteSpace([string]$Binding.sourceBranch) -or
      ([string]$Binding.sourceBranch).Length -gt 256 -or
      [string]$Binding.sourceBranch -match '[\x00-\x1f\x7f]') {
    throw "$Label has an invalid source identity."
  }
  foreach ($name in @(
      'trackedFilesSha256', 'sourceCommitBlobInventorySha256',
      'packageLockSha256', 'cargoLockSha256',
      'toolchainContractSha256', 'pwshSha256', 'npmCliSha256',
      'cargoAuditExecutableSha256', 'runtimeClosureSha256', 'npmRuntimeClosureSha256',
      'buildInputContractSha256', 'dependencyTreeSha256',
      'cargoAdvisoryDbTrackedFilesSha256', 'cargoAdvisoryDbCommitBlobInventorySha256',
      'webView2InstallerSha256'
    )) {
    Assert-D4Sha256 -Value ([string]$Binding.$name) -Label "$Label.$name"
  }
  if ([string]$Binding.cargoAdvisoryDbHead -cnotmatch '^[0-9a-f]{40}$' -or
      [string]$Binding.cargoAdvisoryDbTree -cnotmatch '^[0-9a-f]{40}$') {
    throw "$Label must bind one lowercase SHA-1 advisory database HEAD and tree."
  }
  foreach ($name in @(
      'trackedFileCount', 'readLockCount', 'runtimeClosureFileCount', 'npmRuntimeFileCount',
      'dependencyFileCount', 'cargoAdvisoryDbTrackedFileCount', 'cargoAdvisoryDbReadLockCount'
    )) {
    Assert-D4NonNegativeInteger -Value $Binding.$name -Label "$Label.$name"
    if ([long]$Binding.$name -le 0) { throw "$Label.$name must be positive." }
  }
  Assert-D4Boolean -Value $Binding.readLocksHeldThroughout -Expected $true -Label "$Label.readLocksHeldThroughout"
  Assert-D4Boolean -Value $Binding.sourceWorktreeRemovedBeforeReceiptPublication -Expected $true `
    -Label "$Label.sourceWorktreeRemovedBeforeReceiptPublication"
  Assert-D4Boolean -Value $Binding.toolCustodyHeldThroughReceiptPublication -Expected $true `
    -Label "$Label.toolCustodyHeldThroughReceiptPublication"
  Assert-D4Boolean -Value $Binding.cargoAdvisoryDbReadLocksHeldThroughout -Expected $true -Label "$Label.cargoAdvisoryDbReadLocksHeldThroughout"
  Assert-D4Boolean -Value $Binding.cargoAdvisoryDbWorktreeRemovedBeforeReceiptPublication -Expected $true `
    -Label "$Label.cargoAdvisoryDbWorktreeRemovedBeforeReceiptPublication"
  if ([long]$Binding.readLockCount -ne [long]$Binding.trackedFileCount -or
      [long]$Binding.cargoAdvisoryDbReadLockCount -ne [long]$Binding.cargoAdvisoryDbTrackedFileCount) {
    throw "$Label does not bind a complete source/advisory read-lock set."
  }
  $expectedSourceFormat = if ([string]$Binding.sourceHead -cmatch '^[0-9a-f]{40}$') { 'sha1' } else { 'sha256' }
  if ([string]$Binding.sourceGitObjectFormat -cne $expectedSourceFormat -or
      [string]$Binding.cargoAdvisoryDbGitObjectFormat -cne 'sha1' -or
      [string]$Binding.sourceSnapshotMode -cne 'exact-commit-blob-verified-detached-worktree' -or
      [string]$Binding.cargoAdvisoryDbSnapshotMode -cne 'exact-commit-blob-verified-detached-worktree' -or
      [string]$Binding.toolTrustBoundary -cne 'hash-bound local tools and runtime closures; authorship not authenticated' -or
      [string]$Binding.npmAuditNetworkMode -cne 'package-manager-offline-only' -or
      [string]$Binding.cargoAuditNetworkMode -cne 'package-manager-offline-only' -or
      [string]$Binding.networkEnforcement -cne 'package-manager-offline-only; OS egress not proven') {
    throw "$Label does not state the exact snapshot, local-tool and offline-audit boundary."
  }
  [void](Assert-CodeHangarBuildInputEvidence -Evidence $Binding.buildInputs -Label "$Label.buildInputs")
  if ([string]$Binding.buildInputs.contract_sha256 -cne [string]$Binding.buildInputContractSha256 -or
      [string]$Binding.buildInputs.runtime_closure_sha256 -cne [string]$Binding.runtimeClosureSha256 -or
      [long]$Binding.buildInputs.runtime_closure_file_count -ne [long]$Binding.runtimeClosureFileCount -or
      [string]$Binding.buildInputs.npm_runtime_sha256 -cne [string]$Binding.npmRuntimeClosureSha256 -or
      [long]$Binding.buildInputs.npm_runtime_file_count -ne [long]$Binding.npmRuntimeFileCount -or
      [string]$Binding.buildInputs.dependency_sha256 -cne [string]$Binding.dependencyTreeSha256 -or
      [long]$Binding.buildInputs.dependency_file_count -ne [long]$Binding.dependencyFileCount) {
    throw "$Label.buildInputs disagrees with the bound runtime or dependency identity."
  }
  if ($null -ne $Binding.cargoAuditReportedDbCommit) {
    if ($Binding.cargoAuditReportedDbCommit -isnot [string] -or
        [string]$Binding.cargoAuditReportedDbCommit -cnotmatch '^[0-9a-f]{40}$' -or
        [string]$Binding.cargoAuditReportedDbCommit -cne [string]$Binding.cargoAdvisoryDbHead) {
      throw "$Label.cargoAuditReportedDbCommit must be null or the exact bound advisory database HEAD."
    }
  }
  if ([string]$Binding.sourceHead -cne [string]$ExpectedSource.head -or
      [string]$Binding.sourceTree -cne [string]$ExpectedSource.tree -or
      [string]$Binding.sourceBranch -cne [string]$ExpectedSource.branch -or
      [long]$Binding.trackedFileCount -ne [long]$ExpectedSource.trackedFileCount -or
      [string]$Binding.trackedFilesSha256 -cne [string]$ExpectedSource.trackedFilesSha256) {
    throw "$Label does not match the independently checked D4 source snapshot."
  }
  if ([string]$Binding.packageLockSha256 -cne [string]$ExpectedLocks.npm -or
      [string]$Binding.cargoLockSha256 -cne [string]$ExpectedLocks.cargo -or
      [string]$Binding.toolchainContractSha256 -cne $ExpectedToolchainContractSha256) {
    throw "$Label does not match the D4 dependency locks and toolchain contract."
  }
  Assert-D4ExactProperties -Value $Binding.evidence -Expected $names -Label "$Label.evidence"
  foreach ($name in $names) {
    $record = $Binding.evidence.$name
    Assert-D4ExactProperties -Value $record -Expected @('bytes', 'sha256') -Label "$Label.evidence.$name"
    Assert-D4NonNegativeInteger -Value $record.bytes -Label "$Label.evidence.$name.bytes"
    if ([long]$record.bytes -le 0) { throw "$Label.evidence.$name.bytes must be positive." }
    if ($record.sha256 -isnot [string]) { throw "$Label.evidence.$name.sha256 must be a JSON string." }
    Assert-D4Sha256 -Value ([string]$record.sha256) -Label "$Label.evidence.$name.sha256"
  }
}

function Assert-D4ValidationCompanionParity {
  param(
    [Parameter(Mandatory = $true)]$ReceiptBinding,
    [Parameter(Mandatory = $true)]$NormalizedBinding,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $stringFields = @(
    'sourceHead', 'sourceTree', 'sourceBranch', 'trackedFilesSha256',
    'sourceCommitBlobInventorySha256', 'sourceGitObjectFormat', 'sourceSnapshotMode',
    'packageLockSha256',
    'cargoLockSha256', 'toolchainContractSha256', 'pwshSha256', 'npmCliSha256',
    'cargoAuditExecutableSha256', 'toolTrustBoundary', 'runtimeClosureSha256',
    'npmRuntimeClosureSha256', 'buildInputContractSha256', 'dependencyTreeSha256',
    'cargoAdvisoryDbHead', 'cargoAdvisoryDbTree', 'cargoAdvisoryDbTrackedFilesSha256',
    'cargoAdvisoryDbCommitBlobInventorySha256', 'cargoAdvisoryDbGitObjectFormat',
    'cargoAdvisoryDbSnapshotMode', 'webView2InstallerSha256',
    'npmAuditNetworkMode', 'cargoAuditNetworkMode', 'networkEnforcement'
  )
  foreach ($name in $stringFields) {
    if ([string]$NormalizedBinding.$name -cne [string]$ReceiptBinding.$name) {
      throw "$Label disagrees on $name."
    }
  }
  foreach ($name in @(
      'trackedFileCount', 'readLockCount', 'runtimeClosureFileCount', 'npmRuntimeFileCount',
      'dependencyFileCount', 'cargoAdvisoryDbTrackedFileCount', 'cargoAdvisoryDbReadLockCount'
    )) {
    if ([long]$NormalizedBinding.$name -ne [long]$ReceiptBinding.$name) { throw "$Label disagrees on $name." }
  }
  foreach ($name in @(
      'readLocksHeldThroughout', 'sourceWorktreeRemovedBeforeReceiptPublication',
      'toolCustodyHeldThroughReceiptPublication', 'cargoAdvisoryDbReadLocksHeldThroughout',
      'cargoAdvisoryDbWorktreeRemovedBeforeReceiptPublication'
    )) {
    if ([bool]$NormalizedBinding.$name -ne [bool]$ReceiptBinding.$name) { throw "$Label disagrees on $name." }
  }
  if (($null -eq $NormalizedBinding.cargoAuditReportedDbCommit) -ne ($null -eq $ReceiptBinding.cargoAuditReportedDbCommit) -or
      ($null -ne $ReceiptBinding.cargoAuditReportedDbCommit -and
       [string]$NormalizedBinding.cargoAuditReportedDbCommit -cne [string]$ReceiptBinding.cargoAuditReportedDbCommit)) {
    throw "$Label disagrees on cargoAuditReportedDbCommit."
  }
  if ([string]$NormalizedBinding.buildInputs.contract_sha256 -cne [string]$ReceiptBinding.buildInputs.contract_sha256) {
    throw "$Label disagrees on buildInputs."
  }
  foreach ($name in @('localCi', 'connectorBuild', 'npmAuditVulnerabilities', 'cargoAuditVulnerabilities')) {
    if ([long]$NormalizedBinding.evidence.$name.bytes -ne [long]$ReceiptBinding.evidence.$name.bytes -or
        [string]$NormalizedBinding.evidence.$name.sha256 -cne [string]$ReceiptBinding.evidence.$name.sha256) {
      throw "$Label disagrees on evidence.$name."
    }
  }
}

function Assert-D4ValidationBundle {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)]$Validation,
    [Parameter(Mandatory = $true)]$ExpectedSource,
    [Parameter(Mandatory = $true)]$ExpectedLocks,
    [Parameter(Mandatory = $true)][string]$ExpectedToolchainContractSha256,
    [Parameter(Mandatory = $true)][string]$ExpectedReceiptSha256
  )
  Assert-D4ExactProperties -Value $Validation -Expected @('receipt', 'evidence') -Label 'The D4 validation bundle'
  Assert-D4ExactProperties -Value $Validation.receipt -Expected @('path', 'bytes', 'sha256', 'validated') -Label 'The copied validation receipt record'
  if ([string]$Validation.receipt.path -cne 'validation-evidence/validation-receipt.json') {
    throw 'The copied validation receipt has an unexpected path.'
  }
  Assert-D4NonNegativeInteger -Value $Validation.receipt.bytes -Label 'The copied validation receipt byte count'
  Assert-D4Sha256 -Value ([string]$Validation.receipt.sha256) -Label 'The copied validation receipt SHA-256'
  if ([string]$Validation.receipt.sha256 -cne $ExpectedReceiptSha256) {
    throw 'The validation receipt is not the one bound by the signing basis.'
  }
  $receiptPath = Resolve-D4ReceiptRelativeFile -Root $Root -RelativePath ([string]$Validation.receipt.path) -Label 'The copied validation receipt'
  $receiptRead = Read-D4SmallJson -Path $receiptPath -Label 'The copied QA validation receipt' -MaximumBytes 65536 -RejectBom
  if ($receiptRead.Evidence.Length -ne [long]$Validation.receipt.bytes -or
      $receiptRead.Evidence.Sha256 -cne [string]$Validation.receipt.sha256) {
    throw 'The copied validation receipt no longer matches the post-signing receipt.'
  }
  $receipt = $receiptRead.Value
  $names = @('localCi', 'connectorBuild', 'npmAuditVulnerabilities', 'cargoAuditVulnerabilities')
  Assert-D4ExactProperties -Value $receipt -Expected @('schema', 'sourceHead', 'sourceTree', 'companion_bindings', 'results', 'evidence') -Label 'The copied QA validation receipt'
  Assert-D4ExactProperties -Value $receipt.results -Expected $names -Label 'The copied QA validation results'
  Assert-D4ExactProperties -Value $receipt.evidence -Expected $names -Label 'The copied QA validation evidence map'
  if ($receipt.schema -isnot [string] -or [string]$receipt.schema -cne 'codehangar/qa-validation-receipt/3' -or
      $receipt.sourceHead -isnot [string] -or $receipt.sourceTree -isnot [string] -or
      [string]$receipt.sourceHead -cne [string]$ExpectedSource.head -or
      [string]$receipt.sourceTree -cne [string]$ExpectedSource.tree -or
      $receipt.results.localCi -isnot [string] -or [string]$receipt.results.localCi -cne 'passed' -or
      $receipt.results.connectorBuild -isnot [string] -or [string]$receipt.results.connectorBuild -cne 'passed') {
    throw 'The copied QA validation receipt is not a passing receipt for this source.'
  }
  foreach ($auditName in @('npmAuditVulnerabilities', 'cargoAuditVulnerabilities')) {
    Assert-D4NonNegativeInteger -Value $receipt.results.$auditName -Label "Validation result $auditName"
    if ([long]$receipt.results.$auditName -ne 0) { throw "Validation result $auditName is not zero." }
  }
  Assert-D4ValidationCompanionShape -Binding $receipt.companion_bindings `
    -ExpectedSource $ExpectedSource -ExpectedLocks $ExpectedLocks `
    -ExpectedToolchainContractSha256 $ExpectedToolchainContractSha256 `
    -Label 'The copied QA validation receipt companion_bindings'

  Assert-D4ExactProperties -Value $Validation.receipt.validated -Expected @('schema', 'sourceHead', 'sourceTree', 'companion_bindings', 'results', 'evidence') -Label 'The normalized validation receipt'
  if ($Validation.receipt.validated.schema -isnot [string] -or
      $Validation.receipt.validated.sourceHead -isnot [string] -or
      $Validation.receipt.validated.sourceTree -isnot [string] -or
      [string]$Validation.receipt.validated.schema -cne [string]$receipt.schema -or
      [string]$Validation.receipt.validated.sourceHead -cne [string]$receipt.sourceHead -or
      [string]$Validation.receipt.validated.sourceTree -cne [string]$receipt.sourceTree) {
    throw 'The normalized validation receipt disagrees with the copied receipt.'
  }
  Assert-D4ValidationCompanionShape -Binding $Validation.receipt.validated.companion_bindings `
    -ExpectedSource $ExpectedSource -ExpectedLocks $ExpectedLocks `
    -ExpectedToolchainContractSha256 $ExpectedToolchainContractSha256 `
    -Label 'The normalized QA validation receipt companion_bindings'
  Assert-D4ValidationCompanionParity -ReceiptBinding $receipt.companion_bindings `
    -NormalizedBinding $Validation.receipt.validated.companion_bindings `
    -Label 'The normalized QA validation receipt companion_bindings'
  Assert-D4ExactProperties -Value $Validation.receipt.validated.results -Expected $names -Label 'The normalized validation results'
  Assert-D4ExactProperties -Value $Validation.receipt.validated.evidence -Expected $names -Label 'The normalized validation evidence map'
  Assert-D4ExactProperties -Value $Validation.evidence -Expected $names -Label 'The copied validation evidence records'
  $expectedLeaves = [ordered]@{
    localCi = 'local-ci.log'
    connectorBuild = 'connector-build.log'
    npmAuditVulnerabilities = 'npm-audit.json'
    cargoAuditVulnerabilities = 'cargo-audit.json'
  }
  foreach ($name in $names) {
    $sourceRecord = $receipt.evidence.$name
    $normalizedRecord = $Validation.receipt.validated.evidence.$name
    $companionRecord = $receipt.companion_bindings.evidence.$name
    Assert-D4ExactProperties -Value $sourceRecord -Expected @('path', 'sha256') -Label "Validation receipt evidence $name"
    Assert-D4ExactProperties -Value $normalizedRecord -Expected @('path', 'sha256', 'contentContract') -Label "Normalized validation evidence $name"
    $leaf = [string]$sourceRecord.path
    if ($sourceRecord.path -isnot [string] -or $sourceRecord.sha256 -isnot [string] -or
        $normalizedRecord.path -isnot [string] -or $normalizedRecord.sha256 -isnot [string] -or
        $normalizedRecord.contentContract -isnot [string] -or
        $leaf -cne [string]$expectedLeaves[$name] -or
        [string]$normalizedRecord.path -cne $leaf -or
        [string]$normalizedRecord.sha256 -cne [string]$sourceRecord.sha256 -or
        [string]$companionRecord.sha256 -cne [string]$sourceRecord.sha256) {
      throw "Validation evidence $name has an unsafe or inconsistent receipt path."
    }
    Assert-D4Sha256 -Value ([string]$sourceRecord.sha256) -Label "Validation evidence $name SHA-256"
    $copiedEvidence = Assert-D4RecordedFile -Root $Root -Record $Validation.evidence.$name `
      -ExpectedRelativePath "validation-evidence/$leaf" -Label "Copied validation evidence $name"
    if ([string]$Validation.evidence.$name.sha256 -cne [string]$sourceRecord.sha256 -or
        [long]$Validation.evidence.$name.bytes -ne [long]$companionRecord.bytes -or
        $copiedEvidence.Length -ne [long]$companionRecord.bytes) {
      throw "Copied validation evidence $name disagrees with the validation receipt."
    }
    $boundBytes = Read-D4BoundFileBytes -Path $copiedEvidence.Path -ExpectedLength $copiedEvidence.Length `
      -ExpectedSha256 $copiedEvidence.Sha256 -Label "Copied validation evidence $name"
    try {
      $content = Assert-D4ValidationEvidenceContent `
        -Name $name `
        -Bytes $boundBytes.Bytes `
        -CompanionBindings $receipt.companion_bindings
    } finally {
      [System.Array]::Clear($boundBytes.Bytes, 0, $boundBytes.Bytes.Length)
    }
    $contentContract = [string]$content.contract
    if ($normalizedRecord.contentContract -isnot [string] -or
        [string]$normalizedRecord.contentContract -cne $contentContract) {
      throw "Normalized validation evidence $name does not record the proven content contract."
    }
    if ($name -eq 'cargoAuditVulnerabilities' -and
        (($null -eq $content.cargoAuditReportedDbCommit) -ne ($null -eq $receipt.companion_bindings.cargoAuditReportedDbCommit) -or
         ($null -ne $receipt.companion_bindings.cargoAuditReportedDbCommit -and
          [string]$content.cargoAuditReportedDbCommit -cne [string]$receipt.companion_bindings.cargoAuditReportedDbCommit))) {
      throw 'The raw cargo-audit database commit disagrees with companion_bindings.'
    }
  }
  foreach ($name in @('localCi', 'connectorBuild')) {
    if ($Validation.receipt.validated.results.$name -isnot [string] -or
        [string]$Validation.receipt.validated.results.$name -cne [string]$receipt.results.$name) {
      throw "Normalized validation result $name disagrees with the copied receipt."
    }
  }
  foreach ($name in @('npmAuditVulnerabilities', 'cargoAuditVulnerabilities')) {
    Assert-D4NonNegativeInteger -Value $Validation.receipt.validated.results.$name -Label "Normalized validation result $name"
    if ([long]$Validation.receipt.validated.results.$name -ne [long]$receipt.results.$name) {
      throw "Normalized validation result $name disagrees with the copied receipt."
    }
  }
  return $receiptRead.Evidence
}

function Assert-D4BuildRecord {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)]$Record,
    [Parameter(Mandatory = $true)][string]$ExpectedLogPath,
    [Parameter(Mandatory = $true)][ValidateSet('npm', 'helperVerifier', 'parent')][string]$Contract,
    [Parameter(Mandatory = $true)][string]$Label
  )
  Assert-D4ExactProperties -Value $Record -Expected @(
    'name', 'executable', 'arguments', 'workingDirectory', 'exitCode',
    'durationMilliseconds', 'log', 'stdout', 'childEnvironmentPolicy', 'childEnvironmentSha256'
  ) -Label $Label
  # Every D4 child process starts from a cleared environment plus an exact allowlist.
  if ([string]$Record.childEnvironmentPolicy -cne 'clear-then-exact-allowlist/1') {
    throw "$Label child environment policy is not the exact-allowlist policy."
  }
  Assert-D4Sha256 -Value ([string]$Record.childEnvironmentSha256) -Label "$Label child environment SHA-256"
  Assert-D4NonNegativeInteger -Value $Record.exitCode -Label "$Label exit code"
  Assert-D4NonNegativeInteger -Value $Record.durationMilliseconds -Label "$Label duration"
  if ([long]$Record.exitCode -ne 0 -or $null -ne $Record.stdout -or
      [string]::IsNullOrWhiteSpace([string]$Record.name) -or
      -not [System.IO.Path]::IsPathFullyQualified([string]$Record.executable) -or
      -not [System.IO.Path]::IsPathFullyQualified([string]$Record.workingDirectory)) {
    throw "$Label does not describe a successful, non-secret build command."
  }
  if ($Record.arguments -isnot [System.Array]) { throw "$Label arguments must be a JSON array." }
  foreach ($argument in @($Record.arguments)) {
    if ($argument -isnot [string]) { throw "$Label contains a non-string process argument." }
  }
  $arguments = @($Record.arguments)
  $executableLeaf = [System.IO.Path]::GetFileName([string]$Record.executable)
  switch ($Contract) {
    'npm' {
      $expectedTail = @('ci', '--offline', '--ignore-scripts', '--no-audit', '--no-fund')
      # The builder's isolated npm configuration: a pinned cache and its own user and global
      # npmrc files (their exact bytes are bound by the generated-inputs custody).
      if ([string]$Record.name -cne 'Offline npm install' -or $executableLeaf -cne 'node.exe' -or
          $arguments.Count -ne 12 -or -not [System.IO.Path]::IsPathFullyQualified($arguments[0]) -or
          [System.IO.Path]::GetFileName($arguments[0]) -cne 'npm-cli.js' -or
          (@($arguments[1..5]) -join "`n") -cne ($expectedTail -join "`n") -or
          [string]$arguments[6] -cne '--cache' -or
          -not [System.IO.Path]::IsPathFullyQualified($arguments[7]) -or
          [string]$arguments[8] -cne '--userconfig' -or
          -not [System.IO.Path]::IsPathFullyQualified($arguments[9]) -or
          [System.IO.Path]::GetFileName($arguments[9]) -cne 'user.npmrc' -or
          [string]$arguments[10] -cne '--globalconfig' -or
          -not [System.IO.Path]::IsPathFullyQualified($arguments[11]) -or
          [System.IO.Path]::GetFileName($arguments[11]) -cne 'global.npmrc') {
        throw "$Label does not use the exact offline, lifecycle-script-free npm command."
      }
    }
    'helperVerifier' {
      $expected = @('build', '--locked', '--offline', '-p', 'hangar-mutation', '--release', '--features', 'mutation',
        '--bin', 'code-hangar-elevated', '--bin', 'code-hangar-release-verify')
      if ([string]$Record.name -cne 'D4 QA helper and verifier build' -or $executableLeaf -cne 'cargo.exe' -or
          ($arguments -join "`n") -cne ($expected -join "`n")) {
        throw "$Label does not use the exact locked offline helper/verifier Cargo command."
      }
    }
    'parent' {
      $expectedPrefix = @('build', '--no-bundle', '--no-sign', '--ci', '--features', 'mutation', '--config')
      $expectedSuffix = @('--', '--locked', '--offline')
      $normalizedCli = if ($arguments.Count -gt 0) { $arguments[0].Replace('\', '/') } else { '' }
      $configArgument = if ($arguments.Count -gt 8) { $arguments[8].Replace('\', '/') } else { '' }
      if ([string]$Record.name -cne 'D4 QA parent build' -or $executableLeaf -cne 'node.exe' -or
          $arguments.Count -ne 12 -or -not [System.IO.Path]::IsPathFullyQualified($arguments[0]) -or
          -not $normalizedCli.EndsWith('/node_modules/@tauri-apps/cli/tauri.js', [System.StringComparison]::OrdinalIgnoreCase) -or
          (@($arguments[1..7]) -join "`n") -cne ($expectedPrefix -join "`n") -or
          [System.IO.Path]::IsPathFullyQualified($arguments[8]) -or $arguments[8].Contains(':') -or
          -not $configArgument.EndsWith('/qa-d4.conf.json', [System.StringComparison]::Ordinal) -or
          (@($arguments[9..11]) -join "`n") -cne ($expectedSuffix -join "`n") -or
          -not ([string]$Record.workingDirectory).Replace('\', '/').EndsWith('/apps/desktop', [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "$Label does not use the exact locked offline, bundle-free Tauri parent command."
      }
    }
  }
  $logEvidence = Assert-D4RecordedFile -Root $Root -Record $Record.log -ExpectedRelativePath $ExpectedLogPath -Label "$Label log"
  Assert-D4BoundTextExcludesPrivateKey -Evidence $logEvidence -Label "$Label log"
}

function Assert-D4BuildSetContract {
  param(
    [Parameter(Mandatory = $true)]$Builds,
    # The D4 output directory: the Tauri config the parent build used lives there.
    [Parameter(Mandatory = $true)][string]$Root
  )
  $npm = $Builds.npm
  $helper = $Builds.helperVerifier
  $parent = $Builds.parent
  # The builder compiles in an isolated source snapshot (ch-rs-*\source) with its own npm
  # configuration beside it (ch-rs-*\npm-config), and points Tauri at the D4 output's config.
  # Recorded paths use forward slashes, so every path is normalized before comparing.
  $repo = [System.IO.Path]::GetFullPath([string]$npm.workingDirectory)
  $npmConfigRoot = [System.IO.Path]::GetFullPath((Join-Path ([System.IO.Path]::GetDirectoryName($repo)) 'npm-config'))
  $expectedParentWorkingDirectory = [System.IO.Path]::GetFullPath((Join-Path $repo 'apps\desktop'))
  $expectedTauriCli = [System.IO.Path]::GetFullPath((Join-Path $repo 'node_modules\@tauri-apps\cli\tauri.js'))
  $recordedConfig = [System.IO.Path]::GetFullPath((Join-Path $expectedParentWorkingDirectory ([string]$parent.arguments[8])))
  $expectedConfig = [System.IO.Path]::GetFullPath((Join-Path $Root 'qa-d4.conf.json'))
  $same = { param($left, $right) ([System.IO.Path]::GetFullPath([string]$left)).Equals([System.IO.Path]::GetFullPath([string]$right), [System.StringComparison]::OrdinalIgnoreCase) }
  if (-not (& $same $helper.workingDirectory $repo) -or
      -not (& $same $parent.workingDirectory $expectedParentWorkingDirectory) -or
      -not (& $same $parent.executable $npm.executable) -or
      -not (& $same $npm.arguments[9] (Join-Path $npmConfigRoot 'user.npmrc')) -or
      -not (& $same $npm.arguments[11] (Join-Path $npmConfigRoot 'global.npmrc')) -or
      -not (& $same $parent.arguments[0] $expectedTauriCli) -or
      -not $recordedConfig.Equals($expectedConfig, [System.StringComparison]::OrdinalIgnoreCase) -or
      (Test-CodeHangarPathInside -Parent $repo -Child ([string]$npm.arguments[0]))) {
    throw 'The D4 build set does not bind its repo, isolated output, npm config and Tauri config consistently.'
  }
}

function Get-D4SyntheticBaseFileEvidence {
  param([Parameter(Mandatory = $true)][string]$Path, [Parameter(Mandatory = $true)][string]$Label)
  $full = [System.IO.Path]::GetFullPath($Path)
  Assert-FixedLocalPathChain -Path $full -Label $Label -RequireExisting
  $item = Get-Item -LiteralPath $full -Force
  if ($item.PSIsContainer -or
      (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) -or
      $item.Length -le 0) {
    throw "$Label must be a regular, non-reparse, non-empty file: $full"
  }
  $stream = [System.IO.FileStream]::new($full, 'Open', 'Read', 'Read')
  try {
    $length = [long]$stream.Length
    $sha256 = (Get-LockedStreamSha256 -Stream $stream).ToLowerInvariant()
    if ($stream.Length -ne $length) { throw "$Label changed while it was read." }
    return [pscustomobject]@{ Path = $full; Length = $length; Sha256 = $sha256 }
  } finally {
    $stream.Dispose()
  }
}

function Get-D4NamedStreamEvidence {
  param([Parameter(Mandatory = $true)][string]$BasePath, [Parameter(Mandatory = $true)][string]$StreamName)
  if ($StreamName -cnotmatch '^[A-Za-z0-9._-]{1,64}$') { throw 'The D4 fixture named-stream name is unsafe.' }
  $baseEvidence = Get-D4SyntheticBaseFileEvidence -Path $BasePath -Label 'The synthetic D4 named-stream base file'
  $base = $baseEvidence.Path
  $stream = [System.IO.FileStream]::new($base + ':' + $StreamName, 'Open', 'Read', 'Read')
  try {
    $length = [long]$stream.Length
    $sha256 = (Get-LockedStreamSha256 -Stream $stream).ToLowerInvariant()
    return [pscustomobject]@{ Path = $base + ':' + $StreamName; Length = $length; Sha256 = $sha256 }
  } finally {
    $stream.Dispose()
  }
}

function Assert-D4SyntheticProject {
  param([Parameter(Mandatory = $true)][string]$Root, [Parameter(Mandatory = $true)]$Project)
  Assert-D4ExactProperties -Value $Project -Expected @('root', 'cleanupCandidate', 'files') -Label 'The synthetic D4 project receipt'
  if ([string]$Project.root -cne 'synthetic-d4-project' -or
      [string]$Project.cleanupCandidate -cne 'synthetic-d4-project/d4-target/d4-fixture') {
    throw 'The synthetic D4 project paths are not the fixed disposable fixture.'
  }
  Assert-D4ExactProperties -Value $Project.files -Expected @('projectMarker', 'normal', 'readOnly', 'downloadMarked') -Label 'The synthetic D4 project files'
  $specs = @(
    [pscustomobject]@{ Name = 'projectMarker'; Path = 'synthetic-d4-project/package.json'; Extra = @() },
    [pscustomobject]@{ Name = 'normal'; Path = 'synthetic-d4-project/d4-target/d4-fixture/normal.txt'; Extra = @() },
    [pscustomobject]@{ Name = 'readOnly'; Path = 'synthetic-d4-project/d4-target/d4-fixture/read-only.txt'; Extra = @('readOnly') },
    [pscustomobject]@{ Name = 'downloadMarked'; Path = 'synthetic-d4-project/d4-target/d4-fixture/download-mark.txt'; Extra = @('zoneIdentifier') }
  )
  foreach ($spec in $specs) {
    $record = $Project.files.PSObject.Properties[$spec.Name].Value
    Assert-D4ExactProperties -Value $record -Expected (@('path', 'bytes', 'sha256', 'attributes') + $spec.Extra) -Label "Synthetic D4 file $($spec.Name)"
    if ([string]$record.path -cne $spec.Path) { throw "Synthetic D4 file $($spec.Name) has an unexpected path." }
    Assert-D4NonNegativeInteger -Value $record.bytes -Label "Synthetic D4 file $($spec.Name) byte count"
    Assert-D4Sha256 -Value ([string]$record.sha256) -Label "Synthetic D4 file $($spec.Name) SHA-256"
    $path = Resolve-D4ReceiptRelativeFile -Root $Root -RelativePath $spec.Path -Label "Synthetic D4 file $($spec.Name)"
    $evidence = if ($spec.Name -ceq 'downloadMarked') {
      Get-D4SyntheticBaseFileEvidence -Path $path -Label "Synthetic D4 file $($spec.Name)"
    } else {
      Get-StableReleaseArtifactEvidence -Path $path -Label "Synthetic D4 file $($spec.Name)"
    }
    $attributes = [string][System.IO.File]::GetAttributes($path)
    if ($evidence.Length -ne [long]$record.bytes -or $evidence.Sha256 -cne [string]$record.sha256 -or
        $attributes -cne [string]$record.attributes) {
      throw "Synthetic D4 file $($spec.Name) no longer matches its receipt."
    }
    if ($spec.Name -ceq 'readOnly') {
      Assert-D4Boolean -Value $record.readOnly -Expected $true -Label 'Synthetic read-only marker'
      if (([System.IO.File]::GetAttributes($path) -band [System.IO.FileAttributes]::ReadOnly) -eq 0) {
        throw 'The synthetic D4 read-only fixture lost its read-only attribute.'
      }
    }
    if ($spec.Name -ceq 'downloadMarked') {
      Assert-D4ExactProperties -Value $record.zoneIdentifier -Expected @('streamName', 'bytes', 'sha256', 'zoneId') -Label 'The synthetic Zone.Identifier receipt'
      if ([string]$record.zoneIdentifier.streamName -cne 'Zone.Identifier') { throw 'The synthetic named stream has an unexpected name.' }
      Assert-D4NonNegativeInteger -Value $record.zoneIdentifier.bytes -Label 'The synthetic Zone.Identifier byte count'
      Assert-D4NonNegativeInteger -Value $record.zoneIdentifier.zoneId -Label 'The synthetic Zone.Identifier zone id'
      Assert-D4Sha256 -Value ([string]$record.zoneIdentifier.sha256) -Label 'The synthetic Zone.Identifier SHA-256'
      if ([long]$record.zoneIdentifier.zoneId -ne 3) { throw 'The synthetic Zone.Identifier is not ZoneId=3.' }
      $streamEvidence = Get-D4NamedStreamEvidence -BasePath $path -StreamName 'Zone.Identifier'
      if ($streamEvidence.Length -ne [long]$record.zoneIdentifier.bytes -or
          $streamEvidence.Sha256 -cne [string]$record.zoneIdentifier.sha256) {
        throw 'The synthetic Zone.Identifier no longer matches its receipt.'
      }
    }
  }
}

function Assert-D4OutputInventory {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)][string[]]$ExpectedFiles,
    [Parameter(Mandatory = $true)][string[]]$ExpectedDirectories
  )
  $files = [System.Collections.Generic.List[string]]::new()
  $directories = [System.Collections.Generic.List[string]]::new()
  $pending = [System.Collections.Generic.Stack[string]]::new()
  $pending.Push([System.IO.Path]::GetFullPath($Root))
  while ($pending.Count -ne 0) {
    $directory = $pending.Pop()
    foreach ($child in @(Get-ChildItem -LiteralPath $directory -Force)) {
      if (($child.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw "The D4 QA output contains a reparse point: $($child.FullName)"
      }
      $relative = [System.IO.Path]::GetRelativePath($Root, $child.FullName).Replace('\', '/')
      if ($child.PSIsContainer) {
        $directories.Add($relative)
        $pending.Push($child.FullName)
      } else {
        $files.Add($relative)
      }
    }
  }
  $actualFiles = @($files | Sort-Object -CaseSensitive)
  $wantedFiles = @($ExpectedFiles | Sort-Object -CaseSensitive)
  $actualDirectories = @($directories | Sort-Object -CaseSensitive)
  $wantedDirectories = @($ExpectedDirectories | Sort-Object -CaseSensitive)
  if (($actualFiles -join "`n") -cne ($wantedFiles -join "`n")) {
    throw "The D4 QA output file set is not exclusive (actual: $($actualFiles -join ', '))."
  }
  if (($actualDirectories -join "`n") -cne ($wantedDirectories -join "`n")) {
    throw "The D4 QA output directory set is not exclusive (actual: $($actualDirectories -join ', '))."
  }
}

function Assert-D4OutputNamedStreams {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)][string[]]$ExpectedFiles,
    [Parameter(Mandatory = $true)][string[]]$ExpectedDirectories
  )
  $downloadMarkedPath = 'synthetic-d4-project/d4-target/d4-fixture/download-mark.txt'
  foreach ($relativePath in $ExpectedFiles) {
    $path = Resolve-D4ReceiptRelativeFile -Root $Root -RelativePath $relativePath -Label 'A D4 QA stream-inventory file'
    $streams = @(Get-CodeHangarReleasePathStreams `
        -Path $path `
        -Label "The D4 QA stream-inventory file $relativePath")
    $defaultStreams = @($streams | Where-Object { [string]$_.Stream -ceq ':$DATA' })
    if ($defaultStreams.Count -ne 1) { throw "The D4 QA file has an invalid default stream inventory: $relativePath" }
    $alternateStreams = @(
      $streams | Where-Object { [string]$_.Stream -cne ':$DATA' } | ForEach-Object { [string]$_.Stream } | Sort-Object -CaseSensitive
    )
    $expectedAlternates = if ($relativePath -ceq $downloadMarkedPath) { @('Zone.Identifier') } else { @() }
    if (($alternateStreams -join "`n") -cne ($expectedAlternates -join "`n")) {
      throw "The D4 QA file has an unexpected alternate data stream inventory: $relativePath"
    }
  }
  foreach ($directoryPath in @('.') + @($ExpectedDirectories)) {
    $path = if ($directoryPath -ceq '.') {
      [System.IO.Path]::GetFullPath($Root)
    } else {
      Resolve-D4ReceiptRelativeFile -Root $Root -RelativePath $directoryPath -Label 'A D4 QA stream-inventory directory'
    }
    $streams = @(Get-CodeHangarReleasePathStreams `
        -Path $path `
        -Label "The D4 QA stream-inventory directory $directoryPath")
    if ($streams.Count -ne 0) {
      throw "The D4 QA directory has an unexpected alternate data stream inventory: $directoryPath"
    }
  }
}

function Resolve-D4CompletionReceiptPath {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)][bool]$PreCompletionMode
  )
  $path = [System.IO.Path]::GetFullPath((Join-Path $Root 'completion.json'))
  $exists = Test-Path -LiteralPath $path -PathType Leaf
  if ($PreCompletionMode) {
    if ($exists) { throw 'Pre-completion verification refuses an output that already has completion.json.' }
    return $null
  }
  if (-not $exists) { throw 'Complete D4 QA verification requires completion.json.' }
  return $path
}

function Invoke-D4VerifierBehaviorSelfTest {
  $currentSource = [pscustomobject]@{
    head = ('1a' * 20)
    tree = ('2b' * 20)
    branch = 'codex/security-review-fixes-2026-10-08'
  }
  [void](Assert-D4CurrentSourceIdentityEvidence -Source $currentSource `
      -Head ([string]$currentSource.head) -Tree ([string]$currentSource.tree) `
      -Branch ([string]$currentSource.branch) -Status '')
  foreach ($staleFixture in @(
      @{ Head = ('3c' * 20); Tree = [string]$currentSource.tree; Branch = [string]$currentSource.branch; Status = '' },
      @{ Head = [string]$currentSource.head; Tree = ('4d' * 20); Branch = [string]$currentSource.branch; Status = '' },
      @{ Head = [string]$currentSource.head; Tree = [string]$currentSource.tree; Branch = 'other-branch'; Status = '' },
      @{ Head = [string]$currentSource.head; Tree = [string]$currentSource.tree; Branch = [string]$currentSource.branch; Status = ' M tracked.txt' }
    )) {
    $rejected = $false
    try {
      [void](Assert-D4CurrentSourceIdentityEvidence -Source $currentSource `
          -Head $staleFixture.Head -Tree $staleFixture.Tree `
          -Branch $staleFixture.Branch -Status $staleFixture.Status)
    } catch {
      $rejected = $true
    }
    if (-not $rejected) { throw 'The D4 current-source regression accepted stale or dirty source evidence.' }
  }

  $exactMembers = [pscustomobject][ordered]@{
    cargo = [pscustomobject][ordered]@{ bytes = 101; sha256 = ('11' * 32) }
    git = [pscustomobject][ordered]@{ bytes = 102; sha256 = ('22' * 32) }
    node = [pscustomobject][ordered]@{ bytes = 103; sha256 = ('33' * 32) }
    npm_cli = [pscustomobject][ordered]@{ bytes = 104; sha256 = ('44' * 32) }
    rustc = [pscustomobject][ordered]@{ bytes = 105; sha256 = ('55' * 32) }
  }
  $exactCustodyA = [pscustomobject][ordered]@{
    schema = 'codehangar/release-toolchain-custody/1'
    contractSha256 = Get-D4ExactFileCustodyContractSha256 `
      -Schema 'codehangar/release-toolchain-custody/1' -Members $exactMembers
    members = $exactMembers
  }
  [void](Assert-D4ExactFileCustodyEvidence -Evidence $exactCustodyA `
      -ExpectedSchema 'codehangar/release-toolchain-custody/1' `
      -ExpectedMembers @('cargo', 'git', 'node', 'npm_cli', 'rustc') `
      -Label 'Synthetic exact toolchain custody A')
  $exactCustodyA.members.npm_cli.sha256 = ('66' * 32)
  $custodySwapRejected = $false
  try {
    [void](Assert-D4ExactFileCustodyEvidence -Evidence $exactCustodyA `
        -ExpectedSchema 'codehangar/release-toolchain-custody/1' `
        -ExpectedMembers @('cargo', 'git', 'node', 'npm_cli', 'rustc') `
        -Label 'Synthetic transient exact toolchain custody B')
  } catch { $custodySwapRejected = $true }
  if (-not $custodySwapRejected) {
    throw 'The exact-file custody regression accepted member B under contract hash A.'
  }
  $exactCustodyA.members.npm_cli.sha256 = ('44' * 32)
  [void](Assert-D4ExactFileCustodyEvidence -Evidence $exactCustodyA `
      -ExpectedSchema 'codehangar/release-toolchain-custody/1' `
      -ExpectedMembers @('cargo', 'git', 'node', 'npm_cli', 'rustc') `
      -Label 'Synthetic restored exact toolchain custody A')

  $utf8 = [System.Text.UTF8Encoding]::new($false)
  $tempParent = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath())
  $root = [System.IO.Path]::GetFullPath((Join-Path $tempParent ("codehangar-d4-verifier-selftest-{0}" -f [guid]::NewGuid().ToString('N'))))
  if (-not (Test-CodeHangarPathInside -Parent $tempParent -Child $root)) {
    throw 'The D4 verifier self-test root did not resolve beneath the system temporary directory.'
  }
  [void][System.IO.Directory]::CreateDirectory($root)
  $readOnlyFixture = $null
  try {
    $secretName = 'CODEHANGAR_D4_VERIFIER_SELFTEST_SECRET'
    $secretPrior = [System.Environment]::GetEnvironmentVariable($secretName, 'Process')
    $hadSecretPrior = Test-Path -LiteralPath "Env:\$secretName"
    $suspended = @()
    try {
      [System.Environment]::SetEnvironmentVariable($secretName, 'synthetic-verifier-secret', 'Process')
      $suspended = @(Suspend-D4SensitiveEnvironment)
      if (-not [string]::IsNullOrEmpty([System.Environment]::GetEnvironmentVariable($secretName, 'Process')) -or
          @($suspended | Where-Object Name -CEQ $secretName).Count -ne 1) {
        throw 'The verifier sensitive-environment regression did not remove the synthetic secret.'
      }
      Restore-D4SensitiveEnvironment -Materials $suspended
      $suspended = @()
      if ([System.Environment]::GetEnvironmentVariable($secretName, 'Process') -cne 'synthetic-verifier-secret') {
        throw 'The verifier sensitive-environment regression did not restore the synthetic secret.'
      }
    } finally {
      if ($suspended.Count -ne 0) { Restore-D4SensitiveEnvironment -Materials $suspended }
      if ($hadSecretPrior) {
        [System.Environment]::SetEnvironmentVariable($secretName, $secretPrior, 'Process')
      } else {
        [System.Environment]::SetEnvironmentVariable($secretName, $null, 'Process')
      }
    }

    $bomJsonPath = Join-Path $root 'bom-json-regression.json'
    [byte[]]$bomJsonBytes = @(
      0xEF, 0xBB, 0xBF
    ) + $utf8.GetBytes('{"value":1}')
    try {
      [System.IO.File]::WriteAllBytes($bomJsonPath, $bomJsonBytes)
      $bomJson = Read-D4SmallJson -Path $bomJsonPath -Label 'Synthetic BOM JSON'
      if ([int]$bomJson.Value.value -ne 1) { throw 'The BOM JSON regression returned an unexpected value.' }
    } finally {
      [System.Array]::Clear($bomJsonBytes, 0, $bomJsonBytes.Length)
      if ([System.IO.File]::Exists($bomJsonPath)) { [System.IO.File]::Delete($bomJsonPath) }
    }

    $temporalCompletionPath = Join-Path $root 'completion.json'
    $temporalVerificationPath = Join-Path $root 'final-verification.json'
    $temporalFinalizedPath = Join-Path $root 'FINALIZED.json'
    try {
      $realCompletedAtUtc = [DateTimeOffset]::UtcNow.ToString('o')
      $realVerifiedAtUtc = [DateTimeOffset]::UtcNow.AddSeconds(1).ToString('o')
      $realFinalizedAtUtc = [DateTimeOffset]::UtcNow.AddSeconds(2).ToString('o')
      $temporalCompletionBody = [ordered]@{
        schema = 'codehangar/d4-qa-completion/1'; completedAtUtc = $realCompletedAtUtc; label = 'synthetic-d4'
        qaOnly = $true; installer = $false; source = [ordered]@{}; postSigningReceipt = [ordered]@{}
        independentVerification = [ordered]@{}; ownerTest = [ordered]@{}; releaseId = ('11' * 32)
        certificateThumbprint = ('AA' * 20); toolchainContractSha256 = ('22' * 32)
        validationReceiptRevalidated = $true; releaseInputsRevalidated = $true; artifactsRevalidated = $true
        attestation = [ordered]@{}
      }
      [System.IO.File]::WriteAllText(
        $temporalCompletionPath,
        (($temporalCompletionBody | ConvertTo-Json -Depth 5) + "`n"),
        $utf8
      )
      $temporalCompletionRead = Read-D4SmallJson -Path $temporalCompletionPath -Label 'Synthetic temporal completion'
      Assert-D4ExactProperties -Value $temporalCompletionRead.Value -Expected @(
        'schema', 'completedAtUtc', 'label', 'qaOnly', 'installer', 'source',
        'postSigningReceipt', 'independentVerification', 'ownerTest', 'releaseId',
        'certificateThumbprint', 'toolchainContractSha256', 'validationReceiptRevalidated',
        'releaseInputsRevalidated', 'artifactsRevalidated', 'attestation'
      ) -Label 'Synthetic temporal completion'
      Assert-D4UtcTimestampString -Value $temporalCompletionRead.Value.completedAtUtc `
        -Label 'Synthetic completion.completedAtUtc'
      if ([string]$temporalCompletionRead.Value.completedAtUtc -cne $realCompletedAtUtc) {
        throw 'The temporal completion regression did not preserve the exact timestamp string.'
      }

      $temporalVerificationBody = [ordered]@{
        schema = 'codehangar/d4-qa-independent-verification/1'; verifiedAtUtc = $realVerifiedAtUtc
        receiptSha256 = ('33' * 32); releaseId = ('11' * 32); manifestSha256 = ('44' * 32)
        parentSha256 = ('55' * 32); helperSha256 = ('66' * 32); verifierSha256 = ('77' * 32)
        certificateThumbprint = ('AA' * 20); authenticode = 'Valid'; timestamped = $false
        mode = 'complete-candidate'; completionVerified = $true
      }
      [System.IO.File]::WriteAllText(
        $temporalVerificationPath,
        (($temporalVerificationBody | ConvertTo-Json -Depth 4) + "`n"),
        $utf8
      )
      $temporalVerificationRead = Read-D4SmallJson -Path $temporalVerificationPath `
        -Label 'Synthetic temporal final verification'
      Assert-D4UtcTimestampString -Value $temporalVerificationRead.Value.verifiedAtUtc `
        -Label 'Synthetic final verification.verifiedAtUtc'
      if ([string]$temporalVerificationRead.Value.verifiedAtUtc -cne $realVerifiedAtUtc) {
        throw 'The temporal final-verification regression did not preserve the exact timestamp string.'
      }

      $temporalFinalizedBody = [ordered]@{
        schema = 'codehangar/d4-qa-finalized/1'; finalizedAtUtc = $realFinalizedAtUtc
        completion = [ordered]@{
          path = 'completion.json'; bytes = $temporalCompletionRead.Evidence.Length; sha256 = $temporalCompletionRead.Evidence.Sha256
        }
        finalVerification = [ordered]@{
          path = 'final-verification.json'; bytes = $temporalVerificationRead.Evidence.Length
          sha256 = $temporalVerificationRead.Evidence.Sha256; mode = 'complete-candidate'; passed = $true
        }
        source = [ordered]@{ head = ('88' * 20); branch = 'main'; tree = ('99' * 20) }
        releaseId = ('11' * 32); manifestSha256 = ('44' * 32); parentSha256 = ('55' * 32)
        helperSha256 = ('66' * 32); verifierSha256 = ('77' * 32); certificateThumbprint = ('AA' * 20)
      }
      [System.IO.File]::WriteAllText(
        $temporalFinalizedPath,
        (($temporalFinalizedBody | ConvertTo-Json -Depth 6) + "`n"),
        $utf8
      )
      $temporalFinalizedRead = Read-D4SmallJson -Path $temporalFinalizedPath -Label 'Synthetic temporal FINALIZED marker'
      Assert-D4ExactProperties -Value $temporalFinalizedRead.Value -Expected @(
        'schema', 'finalizedAtUtc', 'completion', 'finalVerification', 'source',
        'releaseId', 'manifestSha256', 'parentSha256', 'helperSha256',
        'verifierSha256', 'certificateThumbprint'
      ) -Label 'Synthetic temporal FINALIZED marker'
      Assert-D4UtcTimestampString -Value $temporalFinalizedRead.Value.finalizedAtUtc `
        -Label 'Synthetic FINALIZED.finalizedAtUtc'
      if ([string]$temporalFinalizedRead.Value.finalizedAtUtc -cne $realFinalizedAtUtc) {
        throw 'The temporal FINALIZED regression did not preserve the exact timestamp string.'
      }
      [void](Assert-D4RecordedFile -Root $root -Record $temporalFinalizedRead.Value.completion `
          -ExpectedRelativePath 'completion.json' -Label 'Synthetic FINALIZED completion binding')
      $temporalFinalVerificationRecord = [pscustomobject][ordered]@{
        path = $temporalFinalizedRead.Value.finalVerification.path
        bytes = $temporalFinalizedRead.Value.finalVerification.bytes
        sha256 = $temporalFinalizedRead.Value.finalVerification.sha256
      }
      [void](Assert-D4RecordedFile -Root $root -Record $temporalFinalVerificationRecord `
          -ExpectedRelativePath 'final-verification.json' -Label 'Synthetic FINALIZED final-verification binding')
      Assert-D4Boolean -Value $temporalFinalizedRead.Value.finalVerification.passed -Expected $true `
        -Label 'Synthetic FINALIZED finalVerification.passed'
      if ([string]$temporalFinalizedRead.Value.finalVerification.mode -cne 'complete-candidate') {
        throw 'The temporal FINALIZED regression did not retain the complete-candidate binding.'
      }
    } finally {
      foreach ($path in @($temporalFinalizedPath, $temporalVerificationPath, $temporalCompletionPath)) {
        if ([System.IO.File]::Exists($path)) { [System.IO.File]::Delete($path) }
      }
    }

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
      ownerTest = [pscustomobject]@{ performed = $false; syntheticProjectRecorded = $true }
      releaseId = ('77' * 32); certificateThumbprint = ('AA' * 20); toolchainContractSha256 = ('88' * 32)
      validationReceiptRevalidated = $true; releaseInputsRevalidated = $true; artifactsRevalidated = $true
    }
    $attestationRsa = [System.Security.Cryptography.RSA]::Create()
    $attestationRsa.KeySize = 2048
    [byte[]]$attestationPayload = $null
    [byte[]]$attestationSignature = $null
    [byte[]]$mutatedPayload = $null
    try {
      $attestationPayload = Get-D4CompletionAttestationPayload -Completion $attestationCompletion `
        -ValidationReceiptSha256 ('99' * 32)
      $attestationSignature = $attestationRsa.SignData(
        $attestationPayload,
        [System.Security.Cryptography.HashAlgorithmName]::SHA256,
        [System.Security.Cryptography.RSASignaturePadding]::Pss
      )
      Assert-D4RsaPssSignature -Rsa $attestationRsa -Payload $attestationPayload `
        -Signature $attestationSignature -Label 'Synthetic completion attestation'
      $attestationCompletion.label = 'mutated-d4'
      $mutatedPayload = Get-D4CompletionAttestationPayload -Completion $attestationCompletion `
        -ValidationReceiptSha256 ('99' * 32)
      $rejected = $false
      try {
        Assert-D4RsaPssSignature -Rsa $attestationRsa -Payload $mutatedPayload `
          -Signature $attestationSignature -Label 'Mutated synthetic completion attestation'
      } catch { $rejected = $true }
      if (-not $rejected) { throw 'The completion-attestation regression accepted a mutated payload.' }
    } finally {
      if ($null -ne $attestationPayload) { [System.Array]::Clear($attestationPayload, 0, $attestationPayload.Length) }
      if ($null -ne $attestationSignature) { [System.Array]::Clear($attestationSignature, 0, $attestationSignature.Length) }
      if ($null -ne $mutatedPayload) { [System.Array]::Clear($mutatedPayload, 0, $mutatedPayload.Length) }
      $attestationRsa.Dispose()
    }

    $rejected = $false
    try { [void](Resolve-D4CompletionReceiptPath -Root $root -PreCompletionMode $false) } catch { $rejected = $true }
    if (-not $rejected) { throw 'The completion-mode regression accepted a set without completion.json.' }
    [void](Resolve-D4CompletionReceiptPath -Root $root -PreCompletionMode $true)
    $syntheticCompletionPath = Join-Path $root 'completion.json'
    [System.IO.File]::WriteAllText($syntheticCompletionPath, '{}', $utf8)
    $rejected = $false
    try { [void](Resolve-D4CompletionReceiptPath -Root $root -PreCompletionMode $true) } catch { $rejected = $true }
    if (-not $rejected) { throw 'The pre-completion regression accepted an existing completion.json.' }
    if ((Resolve-D4CompletionReceiptPath -Root $root -PreCompletionMode $false) -cne $syntheticCompletionPath) {
      throw 'The completion-mode regression resolved an unexpected completion receipt.'
    }
    [System.IO.File]::Delete($syntheticCompletionPath)

    $rejected = $false
    try { Assert-D4Boolean -Value 'true' -Expected $true -Label 'synthetic boolean' } catch { $rejected = $true }
    if (-not $rejected) { throw 'The strict-boolean regression accepted a string.' }
    $rejected = $false
    try { [void](Resolve-D4ReceiptRelativeFile -Root $root -RelativePath 'nested/../escape' -Label 'synthetic path') } catch { $rejected = $true }
    if (-not $rejected) { throw 'The relative-path regression accepted a dot segment.' }
    [byte[]]$privateMarkerBytes = $utf8.GetBytes((('-----BEGIN ' + 'PRIVATE KEY-----') + "`nLocal CI passed.`n"))
    try {
      $rejected = $false
      try {
        [void](Assert-D4ValidationEvidenceContent `
          -Name localCi `
          -Bytes $privateMarkerBytes `
          -CompanionBindings ([pscustomobject]@{}))
      } catch { $rejected = $true }
      if (-not $rejected) { throw 'The validation-evidence regression accepted private-key PEM material.' }
    } finally {
      [System.Array]::Clear($privateMarkerBytes, 0, $privateMarkerBytes.Length)
    }

    $head = '11' * 20
    $tree = '22' * 20
    $validationRoot = Join-Path $root 'validation-evidence'
    [void][System.IO.Directory]::CreateDirectory($validationRoot)
    $baselineSha = '33' * 32
    $expectedValidationSource = [pscustomobject]@{
      branch = 'synthetic'; head = $head; tree = $tree; trackedFileCount = 7; trackedFilesSha256 = ('44' * 32)
    }
    $expectedValidationLocks = [pscustomobject]@{ cargo = ('55' * 32); npm = ('66' * 32) }
    $expectedValidationToolchain = '77' * 32
    $companionEvidence = [ordered]@{}
    $validationBuildInputs = [ordered]@{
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
    $validationBuildInputs.contract_sha256 = Get-StringSha256 -Value ($validationBuildInputs | ConvertTo-Json -Compress)
    $companion = [pscustomobject][ordered]@{
      sourceHead = $head; sourceTree = $tree; sourceBranch = 'synthetic'
      trackedFilesSha256 = $expectedValidationSource.trackedFilesSha256
      sourceCommitBlobInventorySha256 = ('45' * 32); sourceGitObjectFormat = 'sha1'
      trackedFileCount = 7; readLockCount = 7; readLocksHeldThroughout = $true
      sourceSnapshotMode = 'exact-commit-blob-verified-detached-worktree'
      sourceWorktreeRemovedBeforeReceiptPublication = $true
      packageLockSha256 = $expectedValidationLocks.npm; cargoLockSha256 = $expectedValidationLocks.cargo
      toolchainContractSha256 = $expectedValidationToolchain
      pwshSha256 = ('88' * 32); npmCliSha256 = ('99' * 32); cargoAuditExecutableSha256 = ('aa' * 32)
      toolTrustBoundary = 'hash-bound local tools and runtime closures; authorship not authenticated'
      runtimeClosureSha256 = $validationBuildInputs.runtime_closure_sha256
      runtimeClosureFileCount = $validationBuildInputs.runtime_closure_file_count
      npmRuntimeClosureSha256 = $validationBuildInputs.npm_runtime_sha256
      npmRuntimeFileCount = $validationBuildInputs.npm_runtime_file_count
      toolCustodyHeldThroughReceiptPublication = $true
      buildInputContractSha256 = $validationBuildInputs.contract_sha256
      dependencyTreeSha256 = $validationBuildInputs.dependency_sha256
      dependencyFileCount = $validationBuildInputs.dependency_file_count
      buildInputs = [pscustomobject]$validationBuildInputs
      cargoAdvisoryDbHead = ('ab' * 20); cargoAdvisoryDbTree = ('bc' * 20)
      cargoAdvisoryDbTrackedFilesSha256 = ('cd' * 32)
      cargoAdvisoryDbCommitBlobInventorySha256 = ('ce' * 32); cargoAdvisoryDbGitObjectFormat = 'sha1'
      cargoAdvisoryDbTrackedFileCount = 4; cargoAdvisoryDbReadLockCount = 4
      cargoAdvisoryDbReadLocksHeldThroughout = $true
      cargoAdvisoryDbSnapshotMode = 'exact-commit-blob-verified-detached-worktree'
      cargoAdvisoryDbWorktreeRemovedBeforeReceiptPublication = $true
      cargoAuditReportedDbCommit = $null
      webView2InstallerSha256 = ('de' * 32)
      npmAuditNetworkMode = 'package-manager-offline-only'
      cargoAuditNetworkMode = 'package-manager-offline-only'
      networkEnforcement = 'package-manager-offline-only; OS egress not proven'
      evidence = $null
    }
    $bindingHeader = ((@(
      'Code Hangar canonical QA validation campaign',
      "QA validation source HEAD: $($companion.sourceHead)",
      "QA validation source tree: $($companion.sourceTree)",
      "QA validation source branch: $($companion.sourceBranch)",
      "QA validation tracked source SHA-256: $($companion.trackedFilesSha256)",
      "QA validation source commit blob inventory SHA-256: $($companion.sourceCommitBlobInventorySha256)",
      "QA validation source Git object format: $($companion.sourceGitObjectFormat)",
      "QA validation package-lock.json SHA-256: $($companion.packageLockSha256)",
      "QA validation Cargo.lock SHA-256: $($companion.cargoLockSha256)",
      "QA validation release toolchain SHA-256: $($companion.toolchainContractSha256)",
      "QA validation pwsh SHA-256: $($companion.pwshSha256)",
      "QA validation npm CLI SHA-256: $($companion.npmCliSha256)",
      "QA validation cargo-audit SHA-256: $($companion.cargoAuditExecutableSha256)",
      "QA validation runtime closure SHA-256: $($companion.runtimeClosureSha256)",
      "QA validation runtime closure files: $($companion.runtimeClosureFileCount)",
      "QA validation npm runtime closure SHA-256: $($companion.npmRuntimeClosureSha256)",
      "QA validation npm runtime files: $($companion.npmRuntimeFileCount)",
      "QA validation build-input contract SHA-256: $($companion.buildInputContractSha256)",
      "QA validation dependency tree SHA-256: $($companion.dependencyTreeSha256)",
      "QA validation dependency files: $($companion.dependencyFileCount)",
      "QA validation cargo advisory DB HEAD: $($companion.cargoAdvisoryDbHead)",
      "QA validation cargo advisory DB tree: $($companion.cargoAdvisoryDbTree)",
      "QA validation cargo advisory DB tracked SHA-256: $($companion.cargoAdvisoryDbTrackedFilesSha256)",
      "QA validation cargo advisory DB commit blob inventory SHA-256: $($companion.cargoAdvisoryDbCommitBlobInventorySha256)",
      "QA validation cargo advisory DB Git object format: $($companion.cargoAdvisoryDbGitObjectFormat)",
      "QA validation cargo advisory DB read locks: $($companion.cargoAdvisoryDbReadLockCount)/$($companion.cargoAdvisoryDbTrackedFileCount)",
      "QA validation WebView2 installer SHA-256: $($companion.webView2InstallerSha256)",
      "QA validation tracked source read locks: $($companion.readLockCount)/$($companion.trackedFileCount)"
    )) -join "`n") + "`n"
    $validationTexts = [ordered]@{
      localCi = $bindingHeader + @"
Local packaging preflight passed. No build or packaging command was run.
Connector packaging preflight passed. No build or packaging command was run.
Perf baseline written to .local/perf-baseline.json with SHA-256 $baselineSha for source $head / tree $tree (2 steps, 300 ms total).
Local CI passed.
Connector packaging preflight passed. No build or packaging command was run.
Perf gate passed against baseline SHA-256 $baselineSha, source $head / tree ${tree}: no step exceeded both 2x and +5000 ms; total 250 ms vs baseline 300 ms (limit 450 ms).
Local CI passed.
"@
      connectorBuild = $bindingHeader + "Connector frontend capability check passed (2 text assets).`n"
      npmAuditVulnerabilities = '{"auditReportVersion":2,"vulnerabilities":{},"metadata":{"vulnerabilities":{"info":0,"low":0,"moderate":0,"high":0,"critical":0,"total":0}}}'
      cargoAuditVulnerabilities = '{"database":{"last-commit":null},"vulnerabilities":{"found":false,"count":0,"list":[]}}'
    }
    $contracts = [ordered]@{
      localCi = 'local-ci-measure-perfgate-source-bound/3'
      connectorBuild = 'connector-capability-source-bound/2'
      npmAuditVulnerabilities = 'npm-audit-zero-raw-json-lock-bound/2'
      cargoAuditVulnerabilities = 'cargo-audit-zero-raw-json-lock-db-bound/2'
    }
    $leafNames = [ordered]@{
      localCi = 'local-ci.log'
      connectorBuild = 'connector-build.log'
      npmAuditVulnerabilities = 'npm-audit.json'
      cargoAuditVulnerabilities = 'cargo-audit.json'
    }
    $sourceEvidence = [ordered]@{}
    $normalizedEvidence = [ordered]@{}
    $copiedEvidence = [ordered]@{}
    foreach ($name in $validationTexts.Keys) {
      [byte[]]$bytes = $utf8.GetBytes([string]$validationTexts[$name])
      try {
        $path = Join-Path $validationRoot $leafNames[$name]
        [System.IO.File]::WriteAllBytes($path, $bytes)
        $sha256 = [System.Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
        $sourceEvidence[$name] = [pscustomobject][ordered]@{ path = $leafNames[$name]; sha256 = $sha256 }
        $normalizedEvidence[$name] = [pscustomobject][ordered]@{ path = $leafNames[$name]; sha256 = $sha256; contentContract = $contracts[$name] }
        $copiedEvidence[$name] = [pscustomobject][ordered]@{ path = "validation-evidence/$($leafNames[$name])"; bytes = [long]$bytes.Length; sha256 = $sha256 }
        $companionEvidence[$name] = [pscustomobject][ordered]@{ bytes = [long]$bytes.Length; sha256 = $sha256 }
      } finally {
        [System.Array]::Clear($bytes, 0, $bytes.Length)
      }
    }
    $results = [ordered]@{
      localCi = 'passed'; connectorBuild = 'passed'
      npmAuditVulnerabilities = 0; cargoAuditVulnerabilities = 0
    }
    $companion.evidence = [pscustomobject]$companionEvidence
    $validationReceiptObject = [ordered]@{
      schema = 'codehangar/qa-validation-receipt/3'; sourceHead = $head; sourceTree = $tree
      companion_bindings = $companion; results = $results; evidence = $sourceEvidence
    }
    $validationReceiptPath = Join-Path $validationRoot 'validation-receipt.json'
    [System.IO.File]::WriteAllText($validationReceiptPath, ($validationReceiptObject | ConvertTo-Json -Depth 8 -Compress), $utf8)
    $validationReceiptEvidence = Get-StableReleaseArtifactEvidence -Path $validationReceiptPath -Label 'Synthetic validation receipt'
    $validationBundle = [pscustomobject]@{
      receipt = [pscustomobject]@{
        path = 'validation-evidence/validation-receipt.json'; bytes = $validationReceiptEvidence.Length; sha256 = $validationReceiptEvidence.Sha256
        validated = [pscustomobject]@{
          schema = 'codehangar/qa-validation-receipt/3'; sourceHead = $head; sourceTree = $tree
          companion_bindings = ($companion | ConvertTo-Json -Depth 8 -Compress | ConvertFrom-Json)
          results = [pscustomobject]$results; evidence = [pscustomobject]$normalizedEvidence
        }
      }
      evidence = [pscustomobject]$copiedEvidence
    }
    [void](Assert-D4ValidationBundle -Root $root -Validation $validationBundle `
        -ExpectedSource $expectedValidationSource -ExpectedLocks $expectedValidationLocks `
        -ExpectedToolchainContractSha256 $expectedValidationToolchain `
        -ExpectedReceiptSha256 $validationReceiptEvidence.Sha256)

    $refreshValidationReceipt = {
      [System.IO.File]::WriteAllText($validationReceiptPath, ($validationReceiptObject | ConvertTo-Json -Depth 12 -Compress), $utf8)
      $refreshed = Get-StableReleaseArtifactEvidence -Path $validationReceiptPath -Label 'Refreshed synthetic validation receipt'
      $validationBundle.receipt.bytes = $refreshed.Length
      $validationBundle.receipt.sha256 = $refreshed.Sha256
      return $refreshed
    }
    [byte[]]$receiptWithoutBom = $utf8.GetBytes(($validationReceiptObject | ConvertTo-Json -Depth 12 -Compress))
    [byte[]]$receiptWithBom = [byte[]]([byte[]](0xEF, 0xBB, 0xBF) + $receiptWithoutBom)
    try {
      [System.IO.File]::WriteAllBytes($validationReceiptPath, $receiptWithBom)
      $bomReceiptEvidence = Get-StableReleaseArtifactEvidence -Path $validationReceiptPath -Label 'Synthetic BOM validation receipt'
      $validationBundle.receipt.bytes = $bomReceiptEvidence.Length
      $validationBundle.receipt.sha256 = $bomReceiptEvidence.Sha256
      $bomRejected = $false
      try {
        [void](Assert-D4ValidationBundle -Root $root -Validation $validationBundle `
            -ExpectedSource $expectedValidationSource -ExpectedLocks $expectedValidationLocks `
            -ExpectedToolchainContractSha256 $expectedValidationToolchain `
            -ExpectedReceiptSha256 $bomReceiptEvidence.Sha256)
      } catch { $bomRejected = $true }
      if (-not $bomRejected) { throw 'The validation-bundle regression accepted a BOM-prefixed QA validation receipt.' }
    } finally {
      [System.Array]::Clear($receiptWithoutBom, 0, $receiptWithoutBom.Length)
      [System.Array]::Clear($receiptWithBom, 0, $receiptWithBom.Length)
    }
    [void](& $refreshValidationReceipt)
    $duplicateReceiptJson = ($validationReceiptObject | ConvertTo-Json -Depth 12 -Compress).Replace(
      '{"schema":"codehangar/qa-validation-receipt/3"',
      '{"schema":"codehangar/qa-validation-receipt/3","schema":"codehangar/qa-validation-receipt/3"')
    [System.IO.File]::WriteAllText($validationReceiptPath, $duplicateReceiptJson, $utf8)
    $duplicateReceiptEvidence = Get-StableReleaseArtifactEvidence -Path $validationReceiptPath -Label 'Synthetic duplicate-property validation receipt'
    $validationBundle.receipt.bytes = $duplicateReceiptEvidence.Length
    $validationBundle.receipt.sha256 = $duplicateReceiptEvidence.Sha256
    $duplicateRejected = $false
    try {
      [void](Assert-D4ValidationBundle -Root $root -Validation $validationBundle `
          -ExpectedSource $expectedValidationSource -ExpectedLocks $expectedValidationLocks `
          -ExpectedToolchainContractSha256 $expectedValidationToolchain `
          -ExpectedReceiptSha256 $duplicateReceiptEvidence.Sha256)
    } catch { $duplicateRejected = $true }
    if (-not $duplicateRejected) { throw 'The validation-bundle regression accepted duplicate JSON properties.' }
    [void](& $refreshValidationReceipt)
    $validationReceiptObject.schema = 'codehangar/qa-validation-receipt/2'
    $validationBundle.receipt.validated.schema = 'codehangar/qa-validation-receipt/2'
    $oldSchemaEvidence = & $refreshValidationReceipt
    $rejected = $false
    try {
      [void](Assert-D4ValidationBundle -Root $root -Validation $validationBundle `
          -ExpectedSource $expectedValidationSource -ExpectedLocks $expectedValidationLocks `
          -ExpectedToolchainContractSha256 $expectedValidationToolchain `
          -ExpectedReceiptSha256 $oldSchemaEvidence.Sha256)
    } catch { $rejected = $true }
    if (-not $rejected) { throw 'The validation-bundle regression accepted the obsolete schema-2 receipt.' }
    $validationReceiptObject.schema = 'codehangar/qa-validation-receipt/3'
    $validationBundle.receipt.validated.schema = 'codehangar/qa-validation-receipt/3'

    $validationReceiptObject.companion_bindings.sourceBranch = 'tampered'
    $validationBundle.receipt.validated.companion_bindings.sourceBranch = 'tampered'
    $tamperedBindingEvidence = & $refreshValidationReceipt
    $rejected = $false
    try {
      [void](Assert-D4ValidationBundle -Root $root -Validation $validationBundle `
          -ExpectedSource $expectedValidationSource -ExpectedLocks $expectedValidationLocks `
          -ExpectedToolchainContractSha256 $expectedValidationToolchain `
          -ExpectedReceiptSha256 $tamperedBindingEvidence.Sha256)
    } catch { $rejected = $true }
    if (-not $rejected) { throw 'The validation-bundle regression accepted companion bindings for another source.' }
    $validationReceiptObject.companion_bindings.sourceBranch = 'synthetic'
    $validationBundle.receipt.validated.companion_bindings.sourceBranch = 'synthetic'
    [void](& $refreshValidationReceipt)

    [byte[]]$badLocalBytes = $utf8.GetBytes("Local CI passed.`nsynthetic trailing failure`n")
    try {
      $badLocalPath = Join-Path $validationRoot $leafNames.localCi
      [System.IO.File]::WriteAllBytes($badLocalPath, $badLocalBytes)
      $badLocalSha = [System.Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData($badLocalBytes)).ToLowerInvariant()
      $sourceEvidence.localCi.sha256 = $badLocalSha
      $normalizedEvidence.localCi.sha256 = $badLocalSha
      $copiedEvidence.localCi.bytes = [long]$badLocalBytes.Length
      $copiedEvidence.localCi.sha256 = $badLocalSha
      $validationReceiptObject.companion_bindings.evidence.localCi.bytes = [long]$badLocalBytes.Length
      $validationReceiptObject.companion_bindings.evidence.localCi.sha256 = $badLocalSha
      $validationBundle.receipt.validated.companion_bindings.evidence.localCi.bytes = [long]$badLocalBytes.Length
      $validationBundle.receipt.validated.companion_bindings.evidence.localCi.sha256 = $badLocalSha
      $badReceiptEvidence = & $refreshValidationReceipt
      $rejected = $false
      try {
        [void](Assert-D4ValidationBundle -Root $root -Validation $validationBundle `
            -ExpectedSource $expectedValidationSource -ExpectedLocks $expectedValidationLocks `
            -ExpectedToolchainContractSha256 $expectedValidationToolchain `
            -ExpectedReceiptSha256 $badReceiptEvidence.Sha256)
      } catch {
        $rejected = $true
      }
      if (-not $rejected) { throw 'The validation-bundle regression accepted hash-consistent evidence with a false terminal marker.' }
    } finally {
      [System.Array]::Clear($badLocalBytes, 0, $badLocalBytes.Length)
    }

    $trackedFile = [ordered]@{ path = 'README.md'; bytes = [long]4; sha256 = ('ab' * 32) }
    $canonicalFiles = ConvertTo-Json -InputObject @($trackedFile) -Depth 4 -Compress
    $trackedDigest = (Get-StringSha256 -Value $canonicalFiles).ToLowerInvariant()
    $snapshotObject = [ordered]@{
      schema = 'codehangar/qa-source-snapshot/1'; createdAtUtc = '2026-10-11T00:00:00Z'
      branch = 'synthetic'; head = $head; tree = $tree; trackedFileCount = 1
      trackedFilesSha256 = $trackedDigest; files = @($trackedFile)
    }
    $snapshotPath = Join-Path $root 'source-snapshot.json'
    [System.IO.File]::WriteAllText($snapshotPath, ($snapshotObject | ConvertTo-Json -Depth 8 -Compress), $utf8)
    $snapshotEvidence = Get-StableReleaseArtifactEvidence -Path $snapshotPath -Label 'Synthetic source snapshot'
    $source = [pscustomobject]@{
      branch = 'synthetic'; head = $head; tree = $tree; cleanBeforeBuild = $true; cleanAfterBuild = $true
      trackedFileCount = 1; trackedFilesSha256 = $trackedDigest
      sourceSnapshot = [pscustomobject]@{ path = 'source-snapshot.json'; bytes = $snapshotEvidence.Length; sha256 = $snapshotEvidence.Sha256 }
    }
    $basisSource = [pscustomobject]@{
      branch = 'synthetic'; head = $head; tree = $tree; trackedFileCount = 1; trackedFilesSha256 = $trackedDigest
    }
    [void](Assert-D4SourceSnapshot -Root $root -Source $source -BasisSource $basisSource)
    $badSource = ($source | ConvertTo-Json -Depth 8 -Compress | ConvertFrom-Json)
    $badBasisSource = ($basisSource | ConvertTo-Json -Depth 8 -Compress | ConvertFrom-Json)
    $badSource.trackedFilesSha256 = '00' * 32
    $badBasisSource.trackedFilesSha256 = '00' * 32
    $rejected = $false
    try { [void](Assert-D4SourceSnapshot -Root $root -Source $badSource -BasisSource $badBasisSource) } catch { $rejected = $true }
    if (-not $rejected) { throw 'The source-snapshot regression accepted an incorrect canonical inventory digest.' }

    $logsRoot = Join-Path $root 'logs'
    [void][System.IO.Directory]::CreateDirectory($logsRoot)
    $buildLogPath = Join-Path $logsRoot 'synthetic-build.log'
    [System.IO.File]::WriteAllText($buildLogPath, "synthetic build passed`n", $utf8)
    $buildLogEvidence = Get-StableReleaseArtifactEvidence -Path $buildLogPath -Label 'Synthetic build log'
    $syntheticRepo = 'C:\synthetic-run\source'
    $syntheticNpmConfig = 'C:\synthetic-run\npm-config'
    $buildRecord = [pscustomobject]@{
      name = 'Offline npm install'; executable = 'C:\Program Files\nodejs\node.exe'
      arguments = [object[]]@(
        'C:\Program Files\nodejs\node_modules\npm\bin\npm-cli.js', 'ci', '--offline', '--ignore-scripts', '--no-audit', '--no-fund',
        '--cache', 'C:\synthetic-npm-cache',
        '--userconfig', (Join-Path $syntheticNpmConfig 'user.npmrc'), '--globalconfig', (Join-Path $syntheticNpmConfig 'global.npmrc')
      )
      workingDirectory = $syntheticRepo; exitCode = 0; durationMilliseconds = 1
      childEnvironmentPolicy = 'clear-then-exact-allowlist/1'; childEnvironmentSha256 = ('ab' * 32)
      log = [pscustomobject]@{ path = 'logs/synthetic-build.log'; bytes = $buildLogEvidence.Length; sha256 = $buildLogEvidence.Sha256 }
      stdout = $null
    }
    Assert-D4BuildRecord -Root $root -Record $buildRecord -ExpectedLogPath 'logs/synthetic-build.log' -Contract npm -Label 'Synthetic build record'
    $badBuildRecord = ($buildRecord | ConvertTo-Json -Depth 8 -Compress | ConvertFrom-Json)
    $badBuildRecord.arguments = '/d'
    $rejected = $false
    try { Assert-D4BuildRecord -Root $root -Record $badBuildRecord -ExpectedLogPath 'logs/synthetic-build.log' -Contract npm -Label 'Invalid synthetic build record' } catch { $rejected = $true }
    if (-not $rejected) { throw 'The build-record regression accepted a scalar arguments field.' }
    $onlineBuildRecord = ($buildRecord | ConvertTo-Json -Depth 8 -Compress | ConvertFrom-Json)
    $onlineBuildRecord.arguments = [object[]]@(
      'C:\Program Files\nodejs\node_modules\npm\bin\npm-cli.js', 'ci', '--ignore-scripts', '--no-audit', '--no-fund',
      '--userconfig', 'C:\synthetic\empty-npmrc', '--globalconfig', 'C:\synthetic\empty-npmrc'
    )
    $rejected = $false
    try { Assert-D4BuildRecord -Root $root -Record $onlineBuildRecord -ExpectedLogPath 'logs/synthetic-build.log' -Contract npm -Label 'Online synthetic build record' } catch { $rejected = $true }
    if (-not $rejected) { throw 'The build-record regression accepted an npm command without --offline.' }
    $syntheticBuildSet = [pscustomobject]@{
      npm = $buildRecord
      helperVerifier = [pscustomobject]@{ workingDirectory = $syntheticRepo }
      parent = [pscustomobject]@{
        workingDirectory = (Join-Path $syntheticRepo 'apps\desktop')
        executable = $buildRecord.executable
        arguments = [object[]]@(
          (Join-Path $syntheticRepo 'node_modules\@tauri-apps\cli\tauri.js'),
          'build', '--no-bundle', '--no-sign', '--ci', '--features', 'mutation', '--config',
          [System.IO.Path]::GetRelativePath((Join-Path $syntheticRepo 'apps\desktop'), (Join-Path $root 'qa-d4.conf.json')), '--', '--locked', '--offline'
        )
      }
    }
    Assert-D4BuildSetContract -Builds $syntheticBuildSet -Root $root
    $wrongNpmConfigBuildSet = ($syntheticBuildSet | ConvertTo-Json -Depth 12 -Compress | ConvertFrom-Json)
    $wrongNpmConfigBuildSet.npm.arguments[9] = 'C:\elsewhere\user.npmrc'
    $wrongNpmConfigBuildSet.npm.arguments[11] = 'C:\elsewhere\global.npmrc'
    $rejected = $false
    try { Assert-D4BuildSetContract -Builds $wrongNpmConfigBuildSet -Root $root } catch { $rejected = $true }
    if (-not $rejected) { throw 'The build-set regression accepted an npm config outside the recorded isolated output.' }
    [System.IO.File]::WriteAllText(
      $buildLogPath,
      (('-----BEGIN ' + 'PRIVATE KEY-----') + "`nsynthetic`n"),
      $utf8
    )
    $privateLogEvidence = Get-StableReleaseArtifactEvidence -Path $buildLogPath -Label 'Synthetic private-marker build log'
    $privateLogRecord = ($buildRecord | ConvertTo-Json -Depth 8 -Compress | ConvertFrom-Json)
    $privateLogRecord.log.bytes = $privateLogEvidence.Length
    $privateLogRecord.log.sha256 = $privateLogEvidence.Sha256
    $rejected = $false
    try { Assert-D4BuildRecord -Root $root -Record $privateLogRecord -ExpectedLogPath 'logs/synthetic-build.log' -Contract npm -Label 'Private-marker synthetic build record' } catch { $rejected = $true }
    if (-not $rejected) { throw 'The build-log regression accepted private-key PEM material with matching bytes and SHA-256.' }
    [System.IO.File]::WriteAllText($buildLogPath, "synthetic build passed`n", $utf8)

    $projectRoot = Join-Path $root 'synthetic-d4-project'
    $fixtureRoot = Join-Path $projectRoot 'd4-target\d4-fixture'
    [void][System.IO.Directory]::CreateDirectory($fixtureRoot)
    $fixturePaths = [ordered]@{
      projectMarker = Join-Path $projectRoot 'package.json'
      normal = Join-Path $fixtureRoot 'normal.txt'
      readOnly = Join-Path $fixtureRoot 'read-only.txt'
      downloadMarked = Join-Path $fixtureRoot 'download-mark.txt'
    }
    [System.IO.File]::WriteAllText($fixturePaths.projectMarker, '{"name":"synthetic"}', $utf8)
    [System.IO.File]::WriteAllText($fixturePaths.normal, "normal`n", $utf8)
    [System.IO.File]::WriteAllText($fixturePaths.readOnly, "read only`n", $utf8)
    [System.IO.File]::WriteAllText($fixturePaths.downloadMarked, "download`n", $utf8)
    $readOnlyFixture = $fixturePaths.readOnly
    [System.IO.File]::SetAttributes($readOnlyFixture, ([System.IO.File]::GetAttributes($readOnlyFixture) -bor [System.IO.FileAttributes]::ReadOnly))
    $zoneText = "[ZoneTransfer]`r`nZoneId=3`r`nHostUrl=https://synthetic.invalid/codehangar-d4`r`n"
    [System.IO.File]::WriteAllText($fixturePaths.downloadMarked + ':Zone.Identifier', $zoneText, $utf8)
    $projectFiles = [ordered]@{}
    foreach ($name in $fixturePaths.Keys) {
      $evidence = if ($name -ceq 'downloadMarked') {
        Get-D4SyntheticBaseFileEvidence -Path $fixturePaths[$name] -Label "Synthetic project $name"
      } else {
        Get-StableReleaseArtifactEvidence -Path $fixturePaths[$name] -Label "Synthetic project $name"
      }
      $relative = [System.IO.Path]::GetRelativePath($root, $fixturePaths[$name]).Replace('\', '/')
      $record = [ordered]@{
        path = $relative; bytes = $evidence.Length; sha256 = $evidence.Sha256
        attributes = [string][System.IO.File]::GetAttributes($fixturePaths[$name])
      }
      if ($name -eq 'readOnly') { $record.readOnly = $true }
      if ($name -eq 'downloadMarked') {
        $zoneEvidence = Get-D4NamedStreamEvidence -BasePath $fixturePaths[$name] -StreamName 'Zone.Identifier'
        $record.zoneIdentifier = [pscustomobject][ordered]@{
          streamName = 'Zone.Identifier'; bytes = $zoneEvidence.Length; sha256 = $zoneEvidence.Sha256; zoneId = 3
        }
      }
      $projectFiles[$name] = [pscustomobject]$record
    }
    $project = [pscustomobject]@{
      root = 'synthetic-d4-project'; cleanupCandidate = 'synthetic-d4-project/d4-target/d4-fixture'
      files = [pscustomobject]$projectFiles
    }
    Assert-D4SyntheticProject -Root $root -Project $project
    $badProject = ($project | ConvertTo-Json -Depth 10 -Compress | ConvertFrom-Json)
    $badProject.files.normal.sha256 = '00' * 32
    $rejected = $false
    try { Assert-D4SyntheticProject -Root $root -Project $badProject } catch { $rejected = $true }
    if (-not $rejected) { throw 'The synthetic-project regression accepted a changed file hash.' }

    $expectedFiles = @(
      'source-snapshot.json', 'logs/synthetic-build.log',
      'validation-evidence/validation-receipt.json',
      'validation-evidence/local-ci.log', 'validation-evidence/connector-build.log',
      'validation-evidence/npm-audit.json', 'validation-evidence/cargo-audit.json',
      'synthetic-d4-project/package.json',
      'synthetic-d4-project/d4-target/d4-fixture/normal.txt',
      'synthetic-d4-project/d4-target/d4-fixture/read-only.txt',
      'synthetic-d4-project/d4-target/d4-fixture/download-mark.txt'
    )
    $expectedDirectories = @(
      'logs', 'validation-evidence', 'synthetic-d4-project',
      'synthetic-d4-project/d4-target', 'synthetic-d4-project/d4-target/d4-fixture'
    )
    Assert-D4OutputInventory -Root $root -ExpectedFiles $expectedFiles -ExpectedDirectories $expectedDirectories
    Assert-D4OutputNamedStreams -Root $root -ExpectedFiles $expectedFiles -ExpectedDirectories $expectedDirectories
    $unexpectedStreamPath = $snapshotPath + ':unexpected'
    [System.IO.File]::WriteAllText($unexpectedStreamPath, 'hidden', $utf8)
    $rejected = $false
    try { Assert-D4OutputNamedStreams -Root $root -ExpectedFiles $expectedFiles -ExpectedDirectories $expectedDirectories } catch { $rejected = $true }
    if (-not $rejected) { throw 'The stream-inventory regression accepted an unrecorded alternate data stream.' }
    [System.IO.File]::Delete($unexpectedStreamPath)
    $unexpectedDirectoryStreamPath = (Join-Path $root 'logs') + ':unexpected-directory-stream'
    [System.IO.File]::WriteAllText($unexpectedDirectoryStreamPath, 'hidden', $utf8)
    $rejected = $false
    try { Assert-D4OutputNamedStreams -Root $root -ExpectedFiles $expectedFiles -ExpectedDirectories $expectedDirectories } catch { $rejected = $true }
    if (-not $rejected) { throw 'The stream-inventory regression accepted an unrecorded directory alternate data stream.' }
    [System.IO.File]::Delete($unexpectedDirectoryStreamPath)
    $extraPath = Join-Path $root 'unexpected.txt'
    [System.IO.File]::WriteAllText($extraPath, 'unexpected', $utf8)
    $rejected = $false
    try { Assert-D4OutputInventory -Root $root -ExpectedFiles $expectedFiles -ExpectedDirectories $expectedDirectories } catch { $rejected = $true }
    if (-not $rejected) { throw 'The output-inventory regression accepted an unrecorded file.' }
    [System.IO.File]::Delete($extraPath)

    Write-Output 'PASS: D4 QA verifier behavioral regressions on disposable synthetic evidence; no release artifact was read or executed.'
  } finally {
    if ($null -ne $readOnlyFixture -and [System.IO.File]::Exists($readOnlyFixture)) {
      [System.IO.File]::SetAttributes($readOnlyFixture, [System.IO.FileAttributes]::Normal)
    }
    if ([System.IO.Directory]::Exists($root)) {
      $resolvedRoot = [System.IO.Path]::GetFullPath($root)
      if (-not (Test-CodeHangarPathInside -Parent $tempParent -Child $resolvedRoot) -or
          [System.IO.Path]::GetFileName($resolvedRoot) -cnotmatch '^codehangar-d4-verifier-selftest-[0-9a-f]{32}$') {
        throw 'The D4 verifier self-test refused to clean an unexpected path.'
      }
      [System.IO.Directory]::Delete($resolvedRoot, $true)
    }
  }
}

if ($SelfTest) {
  Invoke-D4VerifierStructuralSelfTest
  Invoke-D4VerifierBehaviorSelfTest
  return
}

if ($PreCompletion -and $PreFinalization) {
  throw '-PreCompletion and -PreFinalization are mutually exclusive.'
}
if (($PreCompletion -or $PreFinalization) -and $RequireCurrentSource) {
  throw '-RequireCurrentSource is reserved for the normal complete verification mode.'
}

$root = [System.IO.Path]::GetFullPath($OutputDirectory)
Assert-FixedLocalPathChain -Path $root -Label 'The D4 QA output directory' -RequireExisting
$rootItem = Get-Item -LiteralPath $root -Force
if (-not $rootItem.PSIsContainer -or (($rootItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
  throw 'The D4 QA output root must be a real, non-reparse directory.'
}
$readLocks = [System.Collections.Generic.List[System.IDisposable]]::new()
$currentSourceCustody = $null
$verifierSensitiveEnvironment = @()
try {
  $verifierSensitiveEnvironment = @(Suspend-D4SensitiveEnvironment)
  $receiptPath = Join-Path $root 'post-signing-receipt.json'
  $readLocks.Add((Open-ReleaseArtifactReadLock -Path $receiptPath -Label 'Locked D4 QA post-signing receipt'))
  $receiptRead = Read-D4SmallJson -Path $receiptPath -Label 'The D4 QA post-signing receipt'
  $receipt = $receiptRead.Value
  Assert-D4ExactProperties -Value $receipt -Expected @(
    'schema', 'label', 'qaOnly', 'installer', 'edition', 'identifier', 'createdAtUtc',
    'source', 'validation', 'buildCustody', 'signingCustody', 'inputs', 'signing', 'artifacts', 'releaseIdentity',
    'releaseVerifier', 'ownerTest', 'logs', 'toolchain'
  ) -Label 'The D4 QA post-signing receipt'
  Assert-D4Boolean -Value $receipt.qaOnly -Expected $true -Label 'receipt.qaOnly'
  Assert-D4Boolean -Value $receipt.installer -Expected $false -Label 'receipt.installer'
  if ([string]$receipt.schema -cne 'codehangar/d4-qa-post-signing/2' -or
      $receipt.edition -isnot [string] -or [string]$receipt.edition -cne 'Local' -or
      $receipt.label -isnot [string] -or [string]$receipt.label -cnotmatch '^[a-z0-9](?:[a-z0-9.-]{0,62}[a-z0-9])?$' -or
      [string]$receipt.label -match '\.\.' -or
      [string]$receipt.label -match '^(?i:con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)' -or
      $receipt.identifier -isnot [string] -or [string]$receipt.identifier -cnotmatch '^local\.codehangar\.qa-d4-[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?$' -or
      ([string]$receipt.identifier).Length -gt 128 -or [string]$receipt.identifier -match '\.\.') {
    throw 'The post-signing receipt is not the exact isolated Local D4 QA set.'
  }

  $validationNames = @('localCi', 'connectorBuild', 'npmAuditVulnerabilities', 'cargoAuditVulnerabilities')
  $expectedFiles = [System.Collections.Generic.List[string]]::new()
  foreach ($path in @(
      'source-snapshot.json', 'validation-evidence/validation-receipt.json', 'qa-d4.conf.json', 'empty-npmrc',
      'synthetic-d4-project/package.json',
      'synthetic-d4-project/d4-target/d4-fixture/normal.txt',
      'synthetic-d4-project/d4-target/d4-fixture/read-only.txt',
      'synthetic-d4-project/d4-target/d4-fixture/download-mark.txt',
      'Launch-Code-Hangar-D4-QA.cmd', 'OWNER-D4-QUICK-TEST.md',
      'logs/npm-ci.log', 'logs/build-helper-verifier.log', 'logs/build-parent.log',
      'logs/sign-parent.log', 'logs/sign-helper.log', 'logs/sign-verifier.log',
      'bin/code-hangar-desktop.exe', 'bin/code-hangar-elevated.exe',
      'bin/code-hangar-release-verify.exe', 'bin/code-hangar-release-manifest.json',
      'signing-basis.json', 'release-verifier-proof.json', 'post-signing-receipt.json'
    )) { $expectedFiles.Add($path) }
  foreach ($name in $validationNames) {
    $expectedFiles.Add([string]$receipt.validation.evidence.$name.path)
  }
  $resolvedCompletionPath = Resolve-D4CompletionReceiptPath -Root $root -PreCompletionMode ([bool]$PreCompletion)
  if (-not $PreCompletion) {
    foreach ($path in @('logs/independent-verifier.log', 'independent-verification.json', 'completion.json')) {
      $expectedFiles.Add($path)
    }
  }
  if (-not $PreCompletion -and -not $PreFinalization) {
    foreach ($path in @('final-verification.json', 'FINALIZED.json')) { $expectedFiles.Add($path) }
  }
  $expectedDirectories = @(
    'bin', 'logs', 'validation-evidence', 'synthetic-d4-project',
    'synthetic-d4-project/d4-target', 'synthetic-d4-project/d4-target/d4-fixture'
  )
  Assert-D4OutputInventory -Root $root -ExpectedFiles @($expectedFiles) -ExpectedDirectories $expectedDirectories
  Assert-D4OutputNamedStreams -Root $root -ExpectedFiles @($expectedFiles) -ExpectedDirectories $expectedDirectories
  foreach ($relativePath in $expectedFiles) {
    $lockedPath = Resolve-D4ReceiptRelativeFile -Root $root -RelativePath $relativePath -Label 'A D4 QA custody file'
    # The download-mark fixture keeps its Zone.Identifier on purpose; the stream inventory
    # check (Assert-D4OutputNamedStreams) proves it is the only one.
    $lockStreams = if ($relativePath -ceq 'synthetic-d4-project/d4-target/d4-fixture/download-mark.txt') { @('Zone.Identifier') } else { @() }
    $readLocks.Add((Open-ReleaseArtifactReadLock -Path $lockedPath -Label "Locked D4 QA custody file $relativePath" -AllowedStreams $lockStreams))
  }
  $zoneBasePath = Join-Path $root 'synthetic-d4-project\d4-target\d4-fixture\download-mark.txt'
  $readLocks.Add([System.IO.FileStream]::new(
      $zoneBasePath + ':Zone.Identifier', 'Open', 'Read', 'Read'
    ))

  $thumbprint = $ExpectedCertificateThumbprint.Replace(' ', '').ToUpperInvariant()
  if ($thumbprint -cnotmatch '^[0-9A-F]{40}$') { throw 'The expected QA certificate thumbprint is invalid.' }
  Assert-D4ExactProperties -Value $receipt.signing -Expected @('certificate', 'signTool', 'digest', 'timestamped', 'basis') -Label 'The D4 signing receipt'
  Assert-D4ExactProperties -Value $receipt.signing.certificate -Expected @(
    'thumbprint', 'subject', 'notBeforeUtc', 'notAfterUtc', 'derSha256', 'store', 'ekuOids'
  ) -Label 'The D4 signing certificate receipt'
  Assert-D4ExactProperties -Value $receipt.signing.signTool -Expected @(
    'fileName', 'sha256', 'sdkVersion', 'fileVersion', 'signerThumbprint', 'pathSha256', 'custodyContractSha256'
  ) -Label 'The D4 signing-tool receipt'
  Assert-D4Boolean -Value $receipt.signing.timestamped -Expected $false -Label 'receipt.signing.timestamped'
  Assert-D4Sha256 -Value ([string]$receipt.signing.signTool.sha256) -Label 'Signing-tool SHA-256'
  Assert-D4Sha256 -Value ([string]$receipt.signing.signTool.pathSha256) -Label 'Signing-tool path SHA-256'
  Assert-D4Sha256 -Value ([string]$receipt.signing.signTool.custodyContractSha256) -Label 'Signing custody contract SHA-256'
  if ([System.IO.Path]::GetFileName([string]$receipt.signing.signTool.fileName) -cne
      [string]$receipt.signing.signTool.fileName) {
    throw 'The signing-tool receipt must contain only a leaf filename.'
  }
  Assert-D4Sha256 -Value ([string]$receipt.signing.certificate.derSha256) -Label 'Signing certificate DER SHA-256'
  Assert-D4UtcTimestampString -Value $receipt.signing.certificate.notBeforeUtc -Label 'Signing certificate notBeforeUtc'
  Assert-D4UtcTimestampString -Value $receipt.signing.certificate.notAfterUtc -Label 'Signing certificate notAfterUtc'
  if ([string]$receipt.signing.digest -cne 'SHA256' -or
      [string]$receipt.signing.certificate.thumbprint -cne $thumbprint -or
      [string]$receipt.signing.certificate.store -cne 'CurrentUser/My' -or
      [string]$receipt.signing.signTool.signerThumbprint -cnotmatch '^[0-9A-F]{40}$') {
    throw 'The post-signing receipt does not name the authorized offline SHA-256 QA signing contract.'
  }

  $basisEvidence = Assert-D4RecordedFile -Root $root -Record $receipt.signing.basis `
    -ExpectedRelativePath 'signing-basis.json' -Label 'The D4 QA signing basis'
  $basis = (Read-D4SmallJson -Path $basisEvidence.Path -Label 'The D4 QA signing basis').Value
  Assert-D4ExactProperties -Value $basis -Expected @(
    'schema', 'createdAtUtc', 'label', 'qaOnly', 'installer', 'edition', 'identifier',
    'source', 'validationReceiptSha256', 'releaseRootPublicBlobHex',
    'releaseRootPublicBlobSourceSha256', 'certificateThumbprint',
    'toolchainContractSha256', 'buildCustody', 'signingCustody', 'locks', 'builds',
    'qaInputs', 'preparedArtifacts'
  ) -Label 'The D4 QA signing basis'
  Assert-D4Boolean -Value $basis.qaOnly -Expected $true -Label 'basis.qaOnly'
  Assert-D4Boolean -Value $basis.installer -Expected $false -Label 'basis.installer'
  Assert-D4Sha256 -Value ([string]$basis.validationReceiptSha256) -Label 'Basis validation-receipt SHA-256'
  Assert-D4Sha256 -Value ([string]$basis.releaseRootPublicBlobSourceSha256) -Label 'Basis public-blob source SHA-256'
  Assert-D4Sha256 -Value ([string]$basis.toolchainContractSha256) -Label 'Basis toolchain-contract SHA-256'
  if ([string]$basis.schema -cne 'codehangar/d4-qa-signing-basis/1' -or
      [string]$basis.label -cne [string]$receipt.label -or [string]$basis.edition -cne 'Local' -or
      [string]$basis.identifier -cne [string]$receipt.identifier -or
      [string]$basis.certificateThumbprint -cne $thumbprint) {
    throw 'The D4 QA signing basis is not bound to the receipt identity and certificate.'
  }
  $expectedReleaseId = Get-D4ReceiptBoundReleaseId -Edition Local -SigningBasisSha256 $basisEvidence.Sha256

  $sourceSnapshotEvidence = Assert-D4SourceSnapshot -Root $root -Source $receipt.source -BasisSource $basis.source
  $sourceSnapshot = (Read-D4SmallJson -Path $sourceSnapshotEvidence.Path `
      -Label 'The D4 QA source snapshot for current-source verification' -MaximumBytes 4194304).Value
  if (-not $PreCompletion -and -not $PreFinalization) {
    $currentSourceCustody = Open-D4CurrentSourceCustody -RepoRoot $RepoRoot `
      -Source $receipt.source -Snapshot $sourceSnapshot -ReadLocks $readLocks
  }
  [void](Assert-D4ValidationBundle -Root $root -Validation $receipt.validation `
      -ExpectedSource $receipt.source -ExpectedLocks $receipt.inputs.locks `
      -ExpectedToolchainContractSha256 ([string]$basis.toolchainContractSha256) `
      -ExpectedReceiptSha256 ([string]$basis.validationReceiptSha256))

  Assert-D4ExactProperties -Value $receipt.inputs -Expected @('releaseRootPublicBlob', 'offlinePrivateKey', 'locks', 'qaConfig', 'npmConfig') -Label 'The D4 input receipt'
  Assert-D4ExactProperties -Value $receipt.inputs.releaseRootPublicBlob -Expected @('fileName', 'sourceSha256', 'embeddedBlobSha256') -Label 'The public release-root receipt'
  Assert-D4ExactProperties -Value $receipt.inputs.offlinePrivateKey -Expected @('fileName', 'bytes', 'localNonReparse', 'exclusiveOwnerAcl', 'matchesEmbeddedPublicBlob') -Label 'The offline private-key receipt'
  Assert-D4ExactProperties -Value $receipt.inputs.locks -Expected @('cargo', 'npm') -Label 'The dependency-lock receipt'
  Assert-D4Sha256 -Value ([string]$receipt.inputs.releaseRootPublicBlob.sourceSha256) -Label 'Public-blob source SHA-256'
  Assert-D4Sha256 -Value ([string]$receipt.inputs.releaseRootPublicBlob.embeddedBlobSha256) -Label 'Embedded public-blob SHA-256'
  if ([System.IO.Path]::GetFileName([string]$receipt.inputs.releaseRootPublicBlob.fileName) -cne
      [string]$receipt.inputs.releaseRootPublicBlob.fileName) {
    throw 'The public-blob receipt must contain only a leaf filename.'
  }
  foreach ($name in @('localNonReparse', 'exclusiveOwnerAcl', 'matchesEmbeddedPublicBlob')) {
    Assert-D4Boolean -Value $receipt.inputs.offlinePrivateKey.$name -Expected $true -Label "offlinePrivateKey.$name"
  }
  Assert-D4NonNegativeInteger -Value $receipt.inputs.offlinePrivateKey.bytes -Label 'Offline private-key byte count'
  if ([System.IO.Path]::GetFileName([string]$receipt.inputs.offlinePrivateKey.fileName) -cne [string]$receipt.inputs.offlinePrivateKey.fileName) {
    throw 'The private-key receipt must contain only a leaf filename.'
  }
  Assert-D4ExactProperties -Value $basis.locks -Expected @('cargo', 'npm') -Label 'The signing-basis dependency locks'
  foreach ($name in @('cargo', 'npm')) {
    Assert-D4Sha256 -Value ([string]$basis.locks.$name) -Label "Basis $name lock SHA-256"
    if ([string]$basis.locks.$name -cne [string]$receipt.inputs.locks.$name) {
      throw "The signing basis and receipt disagree on the $name lock."
    }
  }
  $publicBlob = Assert-ReleaseRootPublicBlobHex -Value ([string]$basis.releaseRootPublicBlobHex)
  if ([string]$basis.releaseRootPublicBlobSourceSha256 -cne [string]$receipt.inputs.releaseRootPublicBlob.sourceSha256 -or
      (Get-StringSha256 -Value $publicBlob).ToLowerInvariant() -cne [string]$receipt.inputs.releaseRootPublicBlob.embeddedBlobSha256) {
    throw 'The public release-root input is not consistently bound to the signing basis.'
  }
  $qaConfigEvidence = Assert-D4RecordedFile -Root $root -Record $receipt.inputs.qaConfig `
    -ExpectedRelativePath 'qa-d4.conf.json' -Label 'The D4 QA Tauri config'
  Assert-D4ExactProperties -Value $basis.qaInputs -Expected @('config', 'npmConfig', 'launcher', 'instructions', 'syntheticProject') -Label 'The signed D4 QA-input basis'
  Assert-D4ExactProperties -Value $basis.qaInputs.config -Expected @('path', 'bytes', 'sha256') -Label 'The signed D4 QA-config basis'
  foreach ($field in @('path', 'bytes', 'sha256')) {
    if ([string]$basis.qaInputs.config.$field -cne [string]$receipt.inputs.qaConfig.$field) {
      throw "The D4 QA config is not bound by the signed basis on $field."
    }
  }
  $npmConfigEvidence = Assert-D4RecordedFile -Root $root -Record $receipt.inputs.npmConfig `
    -ExpectedRelativePath 'empty-npmrc' -Label 'The empty D4 QA npm config'
  Assert-D4ExactProperties -Value $basis.qaInputs.npmConfig -Expected @('path', 'bytes', 'sha256') -Label 'The signed empty npm-config basis'
  foreach ($field in @('path', 'bytes', 'sha256')) {
    if ([string]$basis.qaInputs.npmConfig.$field -cne [string]$receipt.inputs.npmConfig.$field) {
      throw "The empty D4 QA npm config is not bound by the signed basis on $field."
    }
  }
  $npmConfigBytes = Read-D4BoundFileBytes -Path $npmConfigEvidence.Path -ExpectedLength $npmConfigEvidence.Length `
    -ExpectedSha256 $npmConfigEvidence.Sha256 -Label 'The empty D4 QA npm config' -MaximumBytes 1024
  try {
    $npmConfigText = ConvertFrom-D4StrictUtf8Bytes -Bytes $npmConfigBytes.Bytes -Label 'The empty D4 QA npm config'
    if ($npmConfigText -cne "# Intentionally empty: D4 QA builds are offline and do not inherit user or global npm credentials.`n") {
      throw 'The D4 QA npm config is not the exact credential-free file.'
    }
  } finally {
    [System.Array]::Clear($npmConfigBytes.Bytes, 0, $npmConfigBytes.Bytes.Length)
  }
  $qaConfig = (Read-D4SmallJson -Path $qaConfigEvidence.Path -Label 'The D4 QA Tauri config' -MaximumBytes 16384).Value
  Assert-D4ExactProperties -Value $qaConfig -Expected @('productName', 'identifier', 'app', 'bundle') -Label 'The D4 QA Tauri config'
  Assert-D4ExactProperties -Value $qaConfig.app -Expected @('windows') -Label 'The D4 QA Tauri app config'
  Assert-D4ExactProperties -Value $qaConfig.bundle -Expected @('active', 'externalBin') -Label 'The D4 QA Tauri bundle config'
  Assert-D4Boolean -Value $qaConfig.bundle.active -Expected $false -Label 'qaConfig.bundle.active'
  if ($qaConfig.app.windows -isnot [System.Array] -or
      $qaConfig.bundle.externalBin -isnot [System.Array] -or
      [string]$qaConfig.identifier -cne [string]$receipt.identifier -or
      [string]$qaConfig.productName -cne "Code Hangar D4 QA ($($receipt.label))" -or
      @($qaConfig.app.windows).Count -ne 0 -or @($qaConfig.bundle.externalBin).Count -ne 0) {
    throw 'The D4 QA config is not isolated and bundle-free.'
  }

  Assert-D4ExactProperties -Value $receipt.artifacts -Expected @('parent', 'helper', 'verifier') -Label 'The signed D4 artifacts'
  $parent = Assert-D4SignedArtifact -Root $root -ReceiptArtifact $receipt.artifacts.parent `
    -ExpectedRelativePath 'bin/code-hangar-desktop.exe' -ExpectedThumbprint $thumbprint -Label 'Signed D4 QA parent'
  $helper = Assert-D4SignedArtifact -Root $root -ReceiptArtifact $receipt.artifacts.helper `
    -ExpectedRelativePath 'bin/code-hangar-elevated.exe' -ExpectedThumbprint $thumbprint -Label 'Signed D4 QA helper'
  $verifier = Assert-D4SignedArtifact -Root $root -ReceiptArtifact $receipt.artifacts.verifier `
    -ExpectedRelativePath 'bin/code-hangar-release-verify.exe' -ExpectedThumbprint $thumbprint -Label 'Signed D4 QA verifier'
  $signedArtifactHashes = @($parent.Sha256, $helper.Sha256, $verifier.Sha256) | Sort-Object -Unique
  if ($signedArtifactHashes.Count -ne 3) {
    throw 'The signed parent, helper and verifier must have distinct bytes.'
  }
  if (($basis.signingCustody | ConvertTo-Json -Depth 20 -Compress) -cne
      ($receipt.signingCustody | ConvertTo-Json -Depth 20 -Compress)) {
    throw 'The signing-input custody evidence changed after the signed basis.'
  }
  $parentSignature = Get-AuthenticodeSignature -LiteralPath $parent.Path
  if ($null -eq $parentSignature.SignerCertificate) {
    throw 'The signed D4 QA parent no longer exposes its exact signer certificate.'
  }
  [void](Assert-D4SigningCustodyEvidence -Evidence $receipt.signingCustody `
      -SigningReceipt $receipt.signing -ExpectedThumbprint $thumbprint `
      -SignerCertificate $parentSignature.SignerCertificate -Label 'The D4 signing-input custody evidence')

  Assert-D4ExactProperties -Value $basis.preparedArtifacts -Expected @('parent', 'helper', 'verifier') -Label 'The prepared D4 artifact basis'
  $preparedSpecs = @(
    [pscustomobject]@{ Name = 'parent'; FileName = 'code-hangar-desktop.exe'; Signed = $receipt.artifacts.parent },
    [pscustomobject]@{ Name = 'helper'; FileName = 'code-hangar-elevated.exe'; Signed = $receipt.artifacts.helper },
    [pscustomobject]@{ Name = 'verifier'; FileName = 'code-hangar-release-verify.exe'; Signed = $receipt.artifacts.verifier }
  )
  foreach ($spec in $preparedSpecs) {
    $prepared = $basis.preparedArtifacts.PSObject.Properties[$spec.Name].Value
    Assert-D4ExactProperties -Value $prepared -Expected @('file_name', 'length', 'sha256', 'authenticode_image_sha256') -Label "Prepared D4 $($spec.Name) basis"
    Assert-D4NonNegativeInteger -Value $prepared.length -Label "Prepared D4 $($spec.Name) length"
    Assert-D4Sha256 -Value ([string]$prepared.sha256) -Label "Prepared D4 $($spec.Name) SHA-256"
    Assert-D4Sha256 -Value ([string]$prepared.authenticode_image_sha256) -Label "Prepared D4 $($spec.Name) image SHA-256"
    if ([string]$prepared.file_name -cne $spec.FileName -or
        [long]$prepared.length -ge [long]$spec.Signed.bytes -or
        [string]$prepared.sha256 -ceq [string]$spec.Signed.sha256 -or
        [string]$prepared.authenticode_image_sha256 -cne [string]$spec.Signed.authenticodeImageSha256) {
      throw "Signed D4 $($spec.Name) is not the Authenticode-only transformation recorded by the basis."
    }
  }

  Assert-D4ExactProperties -Value $receipt.toolchain -Expected @(
    'contract', 'contractVerifiedAfterBuild', 'rustTarget', 'npm', 'tauri', 'sourceMapJs', 'builds'
  ) -Label 'The D4 toolchain receipt'
  Assert-D4Boolean -Value $receipt.toolchain.contractVerifiedAfterBuild -Expected $true -Label 'toolchain.contractVerifiedAfterBuild'
  Assert-CodeHangarToolchainEvidence -Evidence $receipt.toolchain.contract `
    -Label 'The D4 release-toolchain contract'
  if ([string]$receipt.toolchain.contract.contract_sha256 -cne [string]$basis.toolchainContractSha256) {
    throw 'The D4 toolchain contract is not basis-bound.'
  }
  if (($basis.buildCustody | ConvertTo-Json -Depth 30 -Compress) -cne
      ($receipt.buildCustody | ConvertTo-Json -Depth 30 -Compress)) {
    throw 'The build-input custody evidence changed after the signed basis.'
  }
  [void](Assert-D4BuildCustodyEvidence -Evidence $receipt.buildCustody `
      -Source $receipt.source -ReceiptInputs $receipt.inputs -ReceiptValidation $receipt.validation `
      -ReceiptToolchain $receipt.toolchain.contract `
      -ExpectedValidationToolchainContractSha256 ([string]$basis.toolchainContractSha256) `
      -Label 'The D4 build-input custody evidence')
  Assert-D4ExactProperties -Value $receipt.toolchain.npm -Expected @('version') -Label 'The npm toolchain receipt'
  Assert-D4ExactProperties -Value $receipt.toolchain.tauri -Expected @('version') -Label 'The Tauri toolchain receipt'
  Assert-D4ExactProperties -Value $receipt.toolchain.sourceMapJs -Expected @('lockedVersion', 'installedVersion') -Label 'The source-map-js receipt'
  if ([string]$receipt.toolchain.sourceMapJs.lockedVersion -cne [string]$receipt.toolchain.sourceMapJs.installedVersion) {
    throw 'The D4 source-map-js lock/install versions disagree.'
  }
  Assert-D4ExactProperties -Value $basis.builds -Expected @('npm', 'helperVerifier', 'parent') -Label 'The signing-basis builds'
  Assert-D4ExactProperties -Value $receipt.toolchain.builds -Expected @('npm', 'helperVerifier', 'parent') -Label 'The post-signing builds'
  $buildSpecs = @(
    [pscustomobject]@{ Name = 'npm'; Log = 'logs/npm-ci.log'; Contract = 'npm' },
    [pscustomobject]@{ Name = 'helperVerifier'; Log = 'logs/build-helper-verifier.log'; Contract = 'helperVerifier' },
    [pscustomobject]@{ Name = 'parent'; Log = 'logs/build-parent.log'; Contract = 'parent' }
  )
  foreach ($spec in $buildSpecs) {
    $basisBuild = $basis.builds.PSObject.Properties[$spec.Name].Value
    $receiptBuild = $receipt.toolchain.builds.PSObject.Properties[$spec.Name].Value
    Assert-D4BuildRecord -Root $root -Record $basisBuild -ExpectedLogPath $spec.Log -Contract $spec.Contract -Label "Basis build $($spec.Name)"
    Assert-D4BuildRecord -Root $root -Record $receiptBuild -ExpectedLogPath $spec.Log -Contract $spec.Contract -Label "Receipt build $($spec.Name)"
    foreach ($field in @('name', 'executable', 'workingDirectory', 'exitCode', 'durationMilliseconds')) {
      if ([string]$basisBuild.$field -cne [string]$receiptBuild.$field) { throw "Build $($spec.Name) changed after the signing basis." }
    }
    if ((@($basisBuild.arguments) -join "`n") -cne (@($receiptBuild.arguments) -join "`n") -or
        [string]$basisBuild.log.path -cne [string]$receiptBuild.log.path -or
        [string]$basisBuild.log.bytes -cne [string]$receiptBuild.log.bytes -or
        [string]$basisBuild.log.sha256 -cne [string]$receiptBuild.log.sha256) {
      throw "Build $($spec.Name) command or log changed after the signing basis."
    }
  }
  Assert-D4BuildSetContract -Builds $basis.builds -Root $root

  Assert-D4ExactProperties -Value $receipt.logs -Expected @('build', 'signing') -Label 'The D4 log receipt'
  Assert-D4ExactProperties -Value $receipt.logs.build -Expected @('npm', 'helperVerifier', 'parent') -Label 'The D4 build-log receipt'
  Assert-D4ExactProperties -Value $receipt.logs.signing -Expected @('parent', 'helper', 'verifier') -Label 'The D4 signing-log receipt'
  foreach ($spec in $buildSpecs) {
    $logRecord = $receipt.logs.build.PSObject.Properties[$spec.Name].Value
    [void](Assert-D4RecordedFile -Root $root -Record $logRecord -ExpectedRelativePath $spec.Log -Label "D4 build log $($spec.Name)")
    $buildRecord = $receipt.toolchain.builds.PSObject.Properties[$spec.Name].Value.log
    if ([string]$logRecord.sha256 -cne [string]$buildRecord.sha256 -or [long]$logRecord.bytes -ne [long]$buildRecord.bytes) {
      throw "D4 build log $($spec.Name) is not the basis-bound log."
    }
  }
  foreach ($spec in @(
      [pscustomobject]@{ Name = 'parent'; Path = 'logs/sign-parent.log' },
      [pscustomobject]@{ Name = 'helper'; Path = 'logs/sign-helper.log' },
      [pscustomobject]@{ Name = 'verifier'; Path = 'logs/sign-verifier.log' }
    )) {
    $signingLogEvidence = Assert-D4RecordedFile -Root $root -Record $receipt.logs.signing.PSObject.Properties[$spec.Name].Value `
      -ExpectedRelativePath $spec.Path -Label "D4 signing log $($spec.Name)"
    Assert-D4BoundTextExcludesPrivateKey -Evidence $signingLogEvidence -Label "D4 signing log $($spec.Name)"
  }

  Assert-D4ExactProperties -Value $receipt.ownerTest -Expected @('performed', 'launcher', 'instructions', 'syntheticProject') -Label 'The D4 owner-test record'
  Assert-D4Boolean -Value $receipt.ownerTest.performed -Expected $false -Label 'ownerTest.performed'
  [void](Assert-D4RecordedFile -Root $root -Record $receipt.ownerTest.launcher `
      -ExpectedRelativePath 'Launch-Code-Hangar-D4-QA.cmd' -Label 'The D4 QA launcher')
  [void](Assert-D4RecordedFile -Root $root -Record $receipt.ownerTest.instructions `
      -ExpectedRelativePath 'OWNER-D4-QUICK-TEST.md' -Label 'The D4 owner instructions')
  Assert-D4SyntheticProject -Root $root -Project $receipt.ownerTest.syntheticProject
  foreach ($name in @('launcher', 'instructions')) {
    Assert-D4ExactProperties -Value $basis.qaInputs.$name -Expected @('path', 'bytes', 'sha256') -Label "Signed D4 owner-test $name basis"
    foreach ($field in @('path', 'bytes', 'sha256')) {
      if ([string]$basis.qaInputs.$name.$field -cne [string]$receipt.ownerTest.$name.$field) {
        throw "The D4 owner-test $name is not bound by the signed basis on $field."
      }
    }
  }
  Assert-D4SyntheticProject -Root $root -Project $basis.qaInputs.syntheticProject
  if (($basis.qaInputs.syntheticProject | ConvertTo-Json -Depth 12 -Compress) -cne
      ($receipt.ownerTest.syntheticProject | ConvertTo-Json -Depth 12 -Compress)) {
    throw 'The synthetic D4 owner-test project is not bound by the signed basis.'
  }

  Assert-D4ExactProperties -Value $receipt.releaseIdentity -Expected @('releaseId', 'signingBasisSha256', 'manifest') -Label 'The D4 release-identity receipt'
  Assert-D4Sha256 -Value ([string]$receipt.releaseIdentity.releaseId) -Label 'D4 release id'
  Assert-D4Sha256 -Value ([string]$receipt.releaseIdentity.signingBasisSha256) -Label 'Release-identity signing-basis SHA-256'
  if ([string]$receipt.releaseIdentity.releaseId -cne $expectedReleaseId -or
      [string]$receipt.releaseIdentity.signingBasisSha256 -cne $basisEvidence.Sha256) {
    throw 'The RSA-PSS release id is not derived from the exact signing basis.'
  }
  $manifestEvidence = Assert-D4RecordedFile -Root $root -Record $receipt.releaseIdentity.manifest `
    -ExpectedRelativePath 'bin/code-hangar-release-manifest.json' -Label 'The D4 QA release manifest'
  $manifest = (Read-D4SmallJson -Path $manifestEvidence.Path -Label 'The D4 QA release manifest' -MaximumBytes 65536).Value
  Assert-D4ExactProperties -Value $manifest -Expected @('schema', 'release_id', 'parent', 'helper', 'signature_rsa_pss_sha256') -Label 'The D4 QA release manifest'
  Assert-D4ExactProperties -Value $manifest.parent -Expected @('file_name', 'sha256') -Label 'The release-manifest parent'
  Assert-D4ExactProperties -Value $manifest.helper -Expected @('file_name', 'sha256') -Label 'The release-manifest helper'
  if ([string]$manifest.schema -cne 'codehangar/release-identity/1' -or
      [string]$manifest.release_id -cne $expectedReleaseId -or
      [string]$manifest.parent.file_name -cne 'code-hangar-desktop.exe' -or
      [string]$manifest.parent.sha256 -cne $parent.Sha256 -or
      [string]$manifest.helper.file_name -cne 'code-hangar-elevated.exe' -or
      [string]$manifest.helper.sha256 -cne $helper.Sha256 -or
      [string]$manifest.signature_rsa_pss_sha256 -cnotmatch '^[0-9a-f]{768,2048}$' -or
      ([string]$manifest.signature_rsa_pss_sha256).Length % 2 -ne 0) {
    throw 'The D4 QA release manifest fields are not exact and receipt-bound.'
  }

  Assert-D4ExactProperties -Value $receipt.releaseVerifier -Expected @('proof', 'result') -Label 'The release-verifier receipt'
  $proofEvidence = Assert-D4RecordedFile -Root $root -Record $receipt.releaseVerifier.proof `
    -ExpectedRelativePath 'release-verifier-proof.json' -Label 'The saved release-verifier proof'
  $proofRead = Read-D4SmallJson -Path $proofEvidence.Path -Label 'The saved release-verifier proof' -MaximumBytes 16384
  Assert-D4ExactProperties -Value $proofRead.Value -Expected @('release_id', 'manifest_sha256', 'parent_sha256', 'helper_sha256') -Label 'The saved release-verifier proof'
  Assert-D4ExactProperties -Value $receipt.releaseVerifier.result -Expected @('release_id', 'manifest_sha256', 'parent_sha256', 'helper_sha256') -Label 'The receipt release-verifier result'
  $proof = Invoke-CodeHangarReleaseVerifier `
    -VerifierPath $verifier.Path `
    -InstallDirectory (Split-Path -Parent $parent.Path) `
    -ExpectedParentSha256 $parent.Sha256 `
    -ExpectedHelperSha256 $helper.Sha256
  foreach ($field in @('release_id', 'manifest_sha256', 'parent_sha256', 'helper_sha256')) {
    if ([string]$proof.$field -cne [string]$proofRead.Value.$field -or
        [string]$proof.$field -cne [string]$receipt.releaseVerifier.result.$field) {
      throw "The independent release verifier disagrees with the saved $field proof."
    }
  }
  if ([string]$proof.release_id -cne $expectedReleaseId -or
      [string]$proof.manifest_sha256 -cne $manifestEvidence.Sha256) {
    throw 'The independently verified release identity does not match the signing basis and manifest.'
  }

  $completionVerified = $false
  $mode = 'pre-completion'
  if (-not $PreCompletion) {
    $completionRead = Read-D4SmallJson -Path $resolvedCompletionPath -Label 'The D4 QA completion receipt' -MaximumBytes 65536
    $completion = $completionRead.Value
    Assert-D4ExactProperties -Value $completion -Expected @(
      'schema', 'completedAtUtc', 'label', 'qaOnly', 'installer', 'source',
      'postSigningReceipt', 'independentVerification', 'ownerTest', 'releaseId',
      'certificateThumbprint', 'toolchainContractSha256', 'validationReceiptRevalidated',
      'releaseInputsRevalidated', 'artifactsRevalidated', 'attestation'
    ) -Label 'The D4 QA completion receipt'
    Assert-D4Boolean -Value $completion.qaOnly -Expected $true -Label 'completion.qaOnly'
    Assert-D4Boolean -Value $completion.installer -Expected $false -Label 'completion.installer'
    foreach ($name in @('validationReceiptRevalidated', 'releaseInputsRevalidated', 'artifactsRevalidated')) {
      Assert-D4Boolean -Value $completion.$name -Expected $true -Label "completion.$name"
    }
    Assert-D4UtcTimestampString -Value $completion.completedAtUtc -Label 'completion.completedAtUtc'
    if ([string]$completion.schema -cne 'codehangar/d4-qa-completion/1' -or
        [string]$completion.label -cne [string]$receipt.label -or
        [string]$completion.releaseId -cne $expectedReleaseId -or
        [string]$completion.certificateThumbprint -cne $thumbprint -or
        [string]$completion.toolchainContractSha256 -cne [string]$basis.toolchainContractSha256) {
      throw 'The completion receipt does not identify this exact D4 QA set.'
    }
    $completionReceipt = Assert-D4RecordedFile -Root $root -Record $completion.postSigningReceipt `
      -ExpectedRelativePath 'post-signing-receipt.json' -Label 'The completion-bound post-signing receipt'
    if ($completionReceipt.Sha256 -cne $receiptRead.Evidence.Sha256) { throw 'Completion binds a different post-signing receipt.' }
    Assert-D4ExactProperties -Value $completion.independentVerification -Expected @('path', 'bytes', 'sha256', 'log', 'passed', 'mode') -Label 'The completion independent-verification record'
    Assert-D4Boolean -Value $completion.independentVerification.passed -Expected $true -Label 'completion.independentVerification.passed'
    if ([string]$completion.independentVerification.mode -cne 'pre-completion') { throw 'Completion does not bind the pre-completion verifier mode.' }
    $savedIndependentPath = Resolve-D4ReceiptRelativeFile -Root $root -RelativePath ([string]$completion.independentVerification.path) -Label 'Saved independent verification'
    if ([string]$completion.independentVerification.path -cne 'independent-verification.json') { throw 'The saved independent verification has an unexpected path.' }
    Assert-D4NonNegativeInteger -Value $completion.independentVerification.bytes -Label 'Saved independent verification byte count'
    Assert-D4Sha256 -Value ([string]$completion.independentVerification.sha256) -Label 'Saved independent verification SHA-256'
    $savedIndependentRead = Read-D4SmallJson -Path $savedIndependentPath -Label 'The saved independent D4 QA verification' -MaximumBytes 65536
    if ($savedIndependentRead.Evidence.Length -ne [long]$completion.independentVerification.bytes -or
        $savedIndependentRead.Evidence.Sha256 -cne [string]$completion.independentVerification.sha256) {
      throw 'The saved independent verification no longer matches completion.'
    }
    $independentLogEvidence = Assert-D4RecordedFile -Root $root -Record $completion.independentVerification.log `
      -ExpectedRelativePath 'logs/independent-verifier.log' -Label 'The independent verifier log'
    Assert-D4BoundTextExcludesPrivateKey -Evidence $independentLogEvidence -Label 'The independent verifier log'
    $savedIndependent = $savedIndependentRead.Value
    Assert-D4ExactProperties -Value $savedIndependent -Expected @(
      'schema', 'verifiedAtUtc', 'receiptSha256', 'releaseId', 'manifestSha256',
      'parentSha256', 'helperSha256', 'verifierSha256', 'certificateThumbprint',
      'authenticode', 'timestamped', 'mode', 'completionVerified'
    ) -Label 'The saved independent D4 QA verification'
    Assert-D4Boolean -Value $savedIndependent.timestamped -Expected $false -Label 'saved independent timestamped'
    Assert-D4Boolean -Value $savedIndependent.completionVerified -Expected $false -Label 'saved independent completionVerified'
    Assert-D4UtcTimestampString -Value $savedIndependent.verifiedAtUtc -Label 'saved independent verifiedAtUtc'
    if ([string]$savedIndependent.schema -cne 'codehangar/d4-qa-independent-verification/1' -or
        [string]$savedIndependent.receiptSha256 -cne $receiptRead.Evidence.Sha256 -or
        [string]$savedIndependent.releaseId -cne $expectedReleaseId -or
        [string]$savedIndependent.manifestSha256 -cne $manifestEvidence.Sha256 -or
        [string]$savedIndependent.parentSha256 -cne $parent.Sha256 -or
        [string]$savedIndependent.helperSha256 -cne $helper.Sha256 -or
        [string]$savedIndependent.verifierSha256 -cne $verifier.Sha256 -or
        [string]$savedIndependent.certificateThumbprint -cne $thumbprint -or
        [string]$savedIndependent.authenticode -cne 'Valid' -or
        [string]$savedIndependent.mode -cne 'pre-completion') {
      throw 'The saved independent verification is not the proof bound by completion.'
    }
    Assert-D4ExactProperties -Value $completion.source -Expected @(
      'head', 'branch', 'tree', 'trackedFileCount', 'trackedFilesSha256',
      'cleanAfterIndependentVerification'
    ) -Label 'The completion source receipt'
    Assert-D4Boolean -Value $completion.source.cleanAfterIndependentVerification -Expected $true -Label 'completion.source.cleanAfterIndependentVerification'
    Assert-D4NonNegativeInteger -Value $completion.source.trackedFileCount -Label 'completion.source.trackedFileCount'
    Assert-D4Sha256 -Value ([string]$completion.source.trackedFilesSha256) -Label 'completion.source.trackedFilesSha256'
    foreach ($field in @('head', 'branch', 'tree', 'trackedFileCount', 'trackedFilesSha256')) {
      if ([string]$completion.source.$field -cne [string]$receipt.source.$field) { throw "Completion source disagrees on $field." }
    }
    Assert-D4ExactProperties -Value $completion.ownerTest -Expected @('performed', 'launcher', 'instructions', 'syntheticProjectRecorded') -Label 'The completion owner-test record'
    Assert-D4Boolean -Value $completion.ownerTest.performed -Expected $false -Label 'completion.ownerTest.performed'
    Assert-D4Boolean -Value $completion.ownerTest.syntheticProjectRecorded -Expected $true -Label 'completion.ownerTest.syntheticProjectRecorded'
    foreach ($name in @('launcher', 'instructions')) {
      Assert-D4ExactProperties -Value $completion.ownerTest.$name -Expected @('path', 'bytes', 'sha256') -Label "Completion owner-test $name"
      foreach ($field in @('path', 'bytes', 'sha256')) {
        if ([string]$completion.ownerTest.$name.$field -cne [string]$receipt.ownerTest.$name.$field) {
          throw "Completion owner-test $name disagrees on $field."
        }
      }
    }
    Assert-D4CompletionAttestation -Completion $completion `
      -ValidationReceiptSha256 ([string]$basis.validationReceiptSha256) `
      -ParentPath $parent.Path -ExpectedThumbprint $thumbprint
    $completionVerified = $true
    $mode = if ($PreFinalization) { 'complete-candidate' } else { 'complete' }
    if (-not $PreFinalization) {
      $finalizedRead = Read-D4SmallJson -Path (Join-Path $root 'FINALIZED.json') `
        -Label 'The authoritative D4 QA finalization marker' -MaximumBytes 65536
      $finalized = $finalizedRead.Value
      Assert-D4ExactProperties -Value $finalized -Expected @(
        'schema', 'finalizedAtUtc', 'completion', 'finalVerification', 'source',
        'releaseId', 'manifestSha256', 'parentSha256', 'helperSha256',
        'verifierSha256', 'certificateThumbprint'
      ) -Label 'The authoritative D4 QA finalization marker'
      if ([string]$finalized.schema -cne 'codehangar/d4-qa-finalized/1') {
        throw 'The authoritative D4 QA finalization marker has an unsupported schema.'
      }
      Assert-D4UtcTimestampString -Value $finalized.finalizedAtUtc -Label 'finalizedAtUtc'
      Assert-D4ExactProperties -Value $finalized.completion -Expected @('path', 'bytes', 'sha256') -Label 'Finalized completion binding'
      $finalizedCompletion = Assert-D4RecordedFile -Root $root -Record $finalized.completion `
        -ExpectedRelativePath 'completion.json' -Label 'The finalized completion receipt'
      if ($finalizedCompletion.Sha256 -cne $completionRead.Evidence.Sha256 -or
          $finalizedCompletion.Length -ne $completionRead.Evidence.Length) {
        throw 'FINALIZED.json binds a different completion receipt.'
      }
      Assert-D4ExactProperties -Value $finalized.finalVerification -Expected @('path', 'bytes', 'sha256', 'mode', 'passed') `
        -Label 'Finalized complete-mode verification binding'
      Assert-D4Boolean -Value $finalized.finalVerification.passed -Expected $true -Label 'finalVerification.passed'
      if ([string]$finalized.finalVerification.mode -cne 'complete-candidate') {
        throw 'FINALIZED.json does not bind the required complete-candidate verifier mode.'
      }
      $finalVerificationRecord = [pscustomobject][ordered]@{
        path = [string]$finalized.finalVerification.path
        bytes = $finalized.finalVerification.bytes
        sha256 = [string]$finalized.finalVerification.sha256
      }
      $finalVerificationEvidence = Assert-D4RecordedFile -Root $root -Record $finalVerificationRecord `
        -ExpectedRelativePath 'final-verification.json' -Label 'The saved complete-mode D4 QA verification'
      $finalVerificationRead = Read-D4SmallJson -Path $finalVerificationEvidence.Path `
        -Label 'The saved complete-mode D4 QA verification' -MaximumBytes 65536
      $finalVerification = $finalVerificationRead.Value
      Assert-D4ExactProperties -Value $finalVerification -Expected @(
        'schema', 'verifiedAtUtc', 'receiptSha256', 'releaseId', 'manifestSha256',
        'parentSha256', 'helperSha256', 'verifierSha256', 'certificateThumbprint',
        'authenticode', 'timestamped', 'mode', 'completionVerified'
      ) -Label 'The saved complete-mode D4 QA verification'
      Assert-D4Boolean -Value $finalVerification.timestamped -Expected $false -Label 'final verification timestamped'
      Assert-D4Boolean -Value $finalVerification.completionVerified -Expected $true -Label 'final verification completionVerified'
      Assert-D4UtcTimestampString -Value $finalVerification.verifiedAtUtc -Label 'final verification verifiedAtUtc'
      if ([string]$finalVerification.schema -cne 'codehangar/d4-qa-independent-verification/1' -or
          [string]$finalVerification.receiptSha256 -cne $receiptRead.Evidence.Sha256 -or
          [string]$finalVerification.releaseId -cne $expectedReleaseId -or
          [string]$finalVerification.manifestSha256 -cne $manifestEvidence.Sha256 -or
          [string]$finalVerification.parentSha256 -cne $parent.Sha256 -or
          [string]$finalVerification.helperSha256 -cne $helper.Sha256 -or
          [string]$finalVerification.verifierSha256 -cne $verifier.Sha256 -or
          [string]$finalVerification.certificateThumbprint -cne $thumbprint -or
          [string]$finalVerification.authenticode -cne 'Valid' -or
          [string]$finalVerification.mode -cne 'complete-candidate') {
        throw 'The saved complete-mode verification is not bound to this D4 QA set.'
      }
      Assert-D4ExactProperties -Value $finalized.source -Expected @('head', 'branch', 'tree') -Label 'Finalized source binding'
      foreach ($field in @('head', 'branch', 'tree')) {
        if ([string]$finalized.source.$field -cne [string]$receipt.source.$field) {
          throw "FINALIZED.json source disagrees on $field."
        }
      }
      foreach ($binding in @(
          @{ Name = 'releaseId'; Expected = $expectedReleaseId },
          @{ Name = 'manifestSha256'; Expected = $manifestEvidence.Sha256 },
          @{ Name = 'parentSha256'; Expected = $parent.Sha256 },
          @{ Name = 'helperSha256'; Expected = $helper.Sha256 },
          @{ Name = 'verifierSha256'; Expected = $verifier.Sha256 },
          @{ Name = 'certificateThumbprint'; Expected = $thumbprint }
        )) {
        if ([string]$finalized.($binding.Name) -cne [string]$binding.Expected) {
          throw "FINALIZED.json disagrees on $($binding.Name)."
        }
      }
    }
  }

  Assert-FixedLocalPathChain -Path $root -Label 'The D4 QA output directory after verification' -RequireExisting
  Assert-D4OutputInventory -Root $root -ExpectedFiles @($expectedFiles) -ExpectedDirectories $expectedDirectories
  Assert-D4OutputNamedStreams -Root $root -ExpectedFiles @($expectedFiles) -ExpectedDirectories $expectedDirectories
  if ($null -ne $currentSourceCustody) {
    [void](Assert-D4CurrentSourceGitState `
        -RepoRoot $currentSourceCustody.RepoRoot `
        -GitExecutable $currentSourceCustody.GitExecutable `
        -Source $currentSourceCustody.Source)
  }

  [ordered]@{
    schema = 'codehangar/d4-qa-independent-verification/1'
    verifiedAtUtc = [DateTimeOffset]::UtcNow.ToString('o')
    receiptSha256 = $receiptRead.Evidence.Sha256
    releaseId = [string]$proof.release_id
    manifestSha256 = [string]$proof.manifest_sha256
    parentSha256 = $parent.Sha256
    helperSha256 = $helper.Sha256
    verifierSha256 = $verifier.Sha256
    certificateThumbprint = $thumbprint
    authenticode = 'Valid'
    timestamped = $false
    mode = $mode
    completionVerified = $completionVerified
  } | ConvertTo-Json -Compress
} finally {
  try {
    foreach ($readLock in $readLocks) { $readLock.Dispose() }
  } finally {
    Restore-D4SensitiveEnvironment -Materials $verifierSensitiveEnvironment
  }
}
