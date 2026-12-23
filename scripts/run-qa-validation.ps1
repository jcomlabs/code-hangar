[CmdletBinding(DefaultParameterSetName = 'Run')]
param(
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')]
  [string]$EvidenceDir,
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')]
  [string]$WebView2InstallerPath,
  [Parameter(Mandatory = $true, ParameterSetName = 'SelfTest')]
  [switch]$SelfTest,
  [Parameter(ParameterSetName = 'Run', DontShow = $true)]
  [switch]$InternalExactCampaign,
  [Parameter(ParameterSetName = 'Run', DontShow = $true)]
  [string]$InternalSourceOriginRoot,
  [Parameter(ParameterSetName = 'Run', DontShow = $true)]
  [string]$InternalSourceCommit,
  [Parameter(ParameterSetName = 'Run', DontShow = $true)]
  [string]$InternalSourceTree,
  [Parameter(ParameterSetName = 'Run', DontShow = $true)]
  [string]$InternalSourceBranch,
  [Parameter(ParameterSetName = 'Run', DontShow = $true)]
  [string]$InternalAdvisoryOriginRoot,
  [Parameter(ParameterSetName = 'Run', DontShow = $true)]
  [string]$InternalAdvisoryCommit,
  [Parameter(ParameterSetName = 'Run', DontShow = $true)]
  [string]$InternalAdvisoryTree,
  [Parameter(ParameterSetName = 'Run', DontShow = $true)]
  [string]$InternalAdvisoryWorktreeRoot,
  [Parameter(ParameterSetName = 'Run', DontShow = $true)]
  [string]$InternalReceiptNonce,
  [Parameter(ParameterSetName = 'Run', DontShow = $true)]
  [string]$InternalBootstrapToolchainEvidence
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$script:QvUtf8NoBom = [System.Text.UTF8Encoding]::new($false, $true)
$script:QvNpmUserConfigPath = $null
$script:QvNpmGlobalConfigPath = $null
$script:QvSensitiveMaterial = @()
$script:QvBoundChildEnvironment = $null
$script:QvChildHomeDirectory = $null
$script:QvChildFailureStage = 'setup'
$script:QvChildSuccessSentinel = 79

function Get-QvChildStageExitCode {
  param([Parameter(Mandatory = $true)][string]$Stage)
  switch -CaseSensitive ($Stage) {
    'setup' { return 71 }
    'custody' { return 72 }
    'local_ci' { return 73 }
    'connector_build' { return 74 }
    'npm_audit' { return 75 }
    'cargo_audit' { return 76 }
    'receipt_prepare' { return 77 }
    'cleanup' { return 78 }
    'toolchain_custody' { return 80 }
    'source_snapshot_custody' { return 81 }
    'dependency_materialization' { return 82 }
    'build_input_custody' { return 83 }
    'custody_finalize' { return 84 }
    'local_ci_preflight' { return 85 }
    'local_ci_measure' { return 86 }
    'local_ci_measure_custody' { return 87 }
    'local_ci_perf' { return 88 }
    'local_ci_perf_custody' { return 89 }
    'local_ci_preflight_custody' { return 90 }
    default { return 70 }
  }
}

function Get-QvChildFailureStage {
  param([int]$ExitCode)
  switch ($ExitCode) {
    71 { return 'child_setup' }
    72 { return 'child_custody' }
    73 { return 'child_local_ci' }
    74 { return 'child_connector_build' }
    75 { return 'child_npm_audit' }
    76 { return 'child_cargo_audit' }
    77 { return 'child_receipt_prepare' }
    78 { return 'child_cleanup' }
    80 { return 'child_toolchain_custody' }
    81 { return 'child_source_snapshot_custody' }
    82 { return 'child_dependency_materialization' }
    83 { return 'child_build_input_custody' }
    84 { return 'child_custody_finalize' }
    85 { return 'child_local_ci_preflight' }
    86 { return 'child_local_ci_measure' }
    87 { return 'child_local_ci_measure_custody' }
    88 { return 'child_local_ci_perf' }
    89 { return 'child_local_ci_perf_custody' }
    90 { return 'child_local_ci_preflight_custody' }
    default { return 'child_protocol' }
  }
}

function Get-QvBootstrapFailureMessage {
  param(
    [Parameter(Mandatory = $true)][string]$Stage,
    [switch]$CleanupFailed
  )
  $allowed = @(
    'bootstrap_setup', 'bootstrap_child_validation', 'bootstrap_cleanup',
    'bootstrap_revalidation', 'bootstrap_commit',
    'child_setup', 'child_custody', 'child_local_ci', 'child_connector_build',
    'child_npm_audit', 'child_cargo_audit', 'child_receipt_prepare',
    'child_cleanup', 'child_toolchain_custody', 'child_source_snapshot_custody',
    'child_dependency_materialization', 'child_build_input_custody',
    'child_custody_finalize', 'child_local_ci_preflight',
    'child_local_ci_measure', 'child_local_ci_measure_custody',
    'child_local_ci_perf', 'child_local_ci_perf_custody',
    'child_local_ci_preflight_custody', 'child_protocol'
  )
  if ($Stage -cnotin $allowed) { $Stage = 'child_protocol' }
  if ($CleanupFailed) {
    return "QA validation failed at fixed stage '$Stage'; bootstrap cleanup also failed."
  }
  return "QA validation failed at fixed stage '$Stage'."
}

function Get-QvProcessFailureData {
  param([Parameter(Mandatory = $true)][Management.Automation.ErrorRecord]$ErrorRecord)
  $exception = $ErrorRecord.Exception
  while ($null -ne $exception) {
    if ($exception.Data.Contains('CodeHangarProcessExitCode')) {
      return [pscustomobject]@{
        exitCode = [int]$exception.Data['CodeHangarProcessExitCode']
        stdoutLength = [int]$exception.Data['CodeHangarStdoutLength']
        stderrLength = [int]$exception.Data['CodeHangarStderrLength']
      }
    }
    $exception = $exception.InnerException
  }
  return $null
}

function Assert-QvJsonPropertySet {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
    [Parameter(Mandatory = $true)][string[]]$Expected,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ($Element.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) {
    throw "$Label must be a JSON object."
  }
  $actual = @($Element.EnumerateObject() | ForEach-Object { $_.Name })
  $wanted = @($Expected)
  [Array]::Sort($actual, [StringComparer]::Ordinal)
  [Array]::Sort($wanted, [StringComparer]::Ordinal)
  if (($actual -join "`n") -cne ($wanted -join "`n")) {
    throw "$Label must contain exactly: $($wanted -join ', ')."
  }
}

function Assert-QvUniqueJsonProperties {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ($Element.ValueKind -eq [System.Text.Json.JsonValueKind]::Object) {
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($property in $Element.EnumerateObject()) {
      if (-not $seen.Add($property.Name)) {
        throw "$Label contains duplicate JSON property '$($property.Name)'."
      }
      Assert-QvUniqueJsonProperties -Element $property.Value -Label "$Label.$($property.Name)"
    }
  } elseif ($Element.ValueKind -eq [System.Text.Json.JsonValueKind]::Array) {
    $index = 0
    foreach ($child in $Element.EnumerateArray()) {
      Assert-QvUniqueJsonProperties -Element $child -Label "$Label[$index]"
      $index += 1
    }
  }
}

function Open-QvJsonDocument {
  param(
    [Parameter(Mandatory = $true)][byte[]]$Bytes,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $text = ConvertFrom-QvStrictUtf8Bytes -Bytes $Bytes -Label $Label
  return [System.Text.Json.JsonDocument]::Parse([string]$text)
}

function ConvertFrom-QvStrictUtf8Bytes {
  param(
    [Parameter(Mandatory = $true)][byte[]]$Bytes,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $text = [Text.UTF8Encoding]::new($false, $true).GetString($Bytes)
  if ($text.Length -gt 0 -and $text[0] -eq [char]0xFEFF) {
    throw "$Label must be UTF-8 without a byte-order mark."
  }
  if ($text.IndexOf([char]0) -ge 0) { throw "$Label contains a NUL byte." }
  return $text
}

function Assert-QvGeneratedReceiptDocument {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonDocument]$Document,
    [Parameter(Mandatory = $true)][string]$ExpectedSourceHead,
    [Parameter(Mandatory = $true)][string]$ExpectedSourceTree,
    [Parameter(Mandatory = $true)]$ExpectedBindings,
    [Parameter(Mandatory = $true)]$ExpectedEvidenceBindings,
    [Parameter(Mandatory = $true)][AllowNull()]$ExpectedCargoAuditReportedDbCommit
  )
  $label = 'The generated QA validation receipt'
  $root = $Document.RootElement
  Assert-QvUniqueJsonProperties -Element $root -Label $label
  Assert-QvJsonPropertySet -Element $root `
    -Expected @('schema', 'sourceHead', 'sourceTree', 'companion_bindings', 'results', 'evidence') `
    -Label $label

  $schema = $root.GetProperty('schema')
  $sourceHead = $root.GetProperty('sourceHead')
  $sourceTree = $root.GetProperty('sourceTree')
  if ($schema.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $schema.GetString() -cne 'codehangar/qa-validation-receipt/3' -or
      $sourceHead.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $sourceHead.GetString() -cne $ExpectedSourceHead -or
      $sourceTree.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $sourceTree.GetString() -cne $ExpectedSourceTree) {
    throw "$label does not identify schema /3 and the expected source HEAD/tree."
  }

  $names = @('localCi', 'connectorBuild', 'npmAuditVulnerabilities', 'cargoAuditVulnerabilities')
  $results = $root.GetProperty('results')
  $evidence = $root.GetProperty('evidence')
  $bindings = $root.GetProperty('companion_bindings')
  Assert-QvJsonPropertySet -Element $results -Expected $names -Label "$label results"
  Assert-QvJsonPropertySet -Element $evidence -Expected $names -Label "$label evidence"
  Assert-QvJsonPropertySet -Element $bindings -Expected @(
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
  ) -Label "$label companion_bindings"
  $boundEvidence = $bindings.GetProperty('evidence')
  Assert-QvJsonPropertySet -Element $boundEvidence -Expected $names -Label "$label companion_bindings.evidence"

  $bindingHead = $bindings.GetProperty('sourceHead')
  $bindingTree = $bindings.GetProperty('sourceTree')
  $bindingBranch = $bindings.GetProperty('sourceBranch')
  if ($bindingHead.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $bindingHead.GetString() -cne $ExpectedSourceHead -or
      $bindingTree.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $bindingTree.GetString() -cne $ExpectedSourceTree -or
      $bindingBranch.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      [string]::IsNullOrWhiteSpace($bindingBranch.GetString()) -or
      $bindingBranch.GetString().Length -gt 256 -or
      $bindingBranch.GetString() -match '[\x00-\x1f\x7f]') {
    throw "$label companion bindings do not identify the same valid source."
  }

  foreach ($bindingName in @(
      'sourceHead', 'sourceTree', 'sourceBranch', 'trackedFilesSha256',
      'sourceCommitBlobInventorySha256', 'sourceGitObjectFormat',
      'packageLockSha256', 'cargoLockSha256', 'toolchainContractSha256',
      'pwshSha256', 'npmCliSha256', 'cargoAuditExecutableSha256',
      'runtimeClosureSha256', 'npmRuntimeClosureSha256',
      'buildInputContractSha256', 'dependencyTreeSha256',
      'cargoAdvisoryDbHead', 'cargoAdvisoryDbTree',
      'cargoAdvisoryDbTrackedFilesSha256', 'cargoAdvisoryDbCommitBlobInventorySha256',
      'cargoAdvisoryDbGitObjectFormat', 'webView2InstallerSha256'
    )) {
    $bindingElement = $bindings.GetProperty($bindingName)
    if ($bindingElement.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $bindingElement.GetString() -cne [string]$ExpectedBindings.$bindingName) {
      throw "$label companion_bindings.$bindingName does not match the run's exact source, tool or input binding."
    }
  }

  foreach ($hashName in @(
      'trackedFilesSha256', 'sourceCommitBlobInventorySha256',
      'packageLockSha256', 'cargoLockSha256', 'toolchainContractSha256',
      'pwshSha256', 'npmCliSha256', 'cargoAuditExecutableSha256',
      'runtimeClosureSha256', 'npmRuntimeClosureSha256',
      'buildInputContractSha256', 'dependencyTreeSha256',
      'cargoAdvisoryDbTrackedFilesSha256', 'cargoAdvisoryDbCommitBlobInventorySha256',
      'webView2InstallerSha256'
    )) {
    $hashElement = $bindings.GetProperty($hashName)
    if ($hashElement.ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
      throw "$label companion_bindings.$hashName must be a string."
    }
    Assert-QvHash -Value $hashElement.GetString() -Label "$label companion_bindings.$hashName"
  }
  foreach ($gitName in @('cargoAdvisoryDbHead', 'cargoAdvisoryDbTree')) {
    $gitElement = $bindings.GetProperty($gitName)
    if ($gitElement.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $gitElement.GetString() -cnotmatch '^[0-9a-f]{40}$') {
      throw "$label companion_bindings.$gitName must be an exact Git object ID."
    }
  }
  foreach ($pair in @(
      @('trackedFileCount', 'readLockCount'),
      @('cargoAdvisoryDbTrackedFileCount', 'cargoAdvisoryDbReadLockCount')
    )) {
    [long]$count = 0
    [long]$lockCount = 0
    $countElement = $bindings.GetProperty($pair[0])
    $lockElement = $bindings.GetProperty($pair[1])
    if ($countElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $countElement.TryGetInt64([ref]$count) -or $count -le 0 -or
        $lockElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $lockElement.TryGetInt64([ref]$lockCount) -or $lockCount -ne $count -or
        $count -ne [long]$ExpectedBindings.$($pair[0]) -or
        $lockCount -ne [long]$ExpectedBindings.$($pair[1])) {
      throw "$label companion bindings do not prove a complete positive read-lock count."
    }
  }
  if ($bindings.GetProperty('readLocksHeldThroughout').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
      $bindings.GetProperty('cargoAdvisoryDbReadLocksHeldThroughout').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
      $bindings.GetProperty('sourceWorktreeRemovedBeforeReceiptPublication').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
      $bindings.GetProperty('cargoAdvisoryDbWorktreeRemovedBeforeReceiptPublication').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
      $bindings.GetProperty('toolCustodyHeldThroughReceiptPublication').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
      $bindings.GetProperty('sourceSnapshotMode').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $bindings.GetProperty('sourceSnapshotMode').GetString() -cne 'exact-commit-blob-verified-detached-worktree' -or
      $bindings.GetProperty('cargoAdvisoryDbSnapshotMode').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $bindings.GetProperty('cargoAdvisoryDbSnapshotMode').GetString() -cne 'exact-commit-blob-verified-detached-worktree' -or
      $bindings.GetProperty('sourceGitObjectFormat').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $bindings.GetProperty('sourceGitObjectFormat').GetString() -notin @('sha1', 'sha256') -or
      $bindings.GetProperty('cargoAdvisoryDbGitObjectFormat').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $bindings.GetProperty('cargoAdvisoryDbGitObjectFormat').GetString() -cne 'sha1' -or
      $bindings.GetProperty('toolTrustBoundary').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $bindings.GetProperty('toolTrustBoundary').GetString() -cne 'hash-bound local tools and runtime closures; authorship not authenticated' -or
      $bindings.GetProperty('npmAuditNetworkMode').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $bindings.GetProperty('npmAuditNetworkMode').GetString() -cne 'package-manager-offline-only' -or
      $bindings.GetProperty('cargoAuditNetworkMode').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $bindings.GetProperty('cargoAuditNetworkMode').GetString() -cne 'package-manager-offline-only' -or
      $bindings.GetProperty('networkEnforcement').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $bindings.GetProperty('networkEnforcement').GetString() -cne 'package-manager-offline-only; OS egress not proven') {
    throw "$label companion bindings do not preserve their lock, trust or network contract."
  }
  foreach ($countName in @('runtimeClosureFileCount', 'npmRuntimeFileCount', 'dependencyFileCount')) {
    [long]$count = 0
    $element = $bindings.GetProperty($countName)
    if ($element.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $element.TryGetInt64([ref]$count) -or $count -le 0 -or
        $count -ne [long]$ExpectedBindings.$countName) {
      throw "$label companion_bindings.$countName is invalid."
    }
  }
  $buildInputs = $bindings.GetProperty('buildInputs')
  $buildInputProperties = @(
    'schema', 'cargo_home_mode', 'cargo_config_state', 'target_mode',
    'runtime_closure_file_count', 'runtime_closure_sha256',
    'npm_runtime_file_count', 'npm_runtime_sha256',
    'source_cargo_home_path_sha256', 'cargo_cache_file_count', 'cargo_cache_sha256',
    'cargo_index_file_count', 'cargo_index_sha256', 'cargo_source_file_count',
    'cargo_source_sha256', 'dependency_file_count', 'dependency_sha256', 'npm_config_sha256',
    'rust_sysroot_path_sha256', 'rust_sysroot_file_count', 'rust_sysroot_sha256',
    'msvc_root_path_sha256', 'msvc_file_count', 'msvc_sha256',
    'windows_sdk_root_path_sha256', 'windows_sdk_version', 'windows_sdk_file_count',
    'windows_sdk_sha256', 'nsis_file_count', 'nsis_sha256', 'compiler_sha256',
    'linker_sha256', 'librarian_sha256', 'resource_compiler_sha256', 'manifest_tool_sha256',
    'environment_sha256', 'contract_sha256'
  )
  if ($buildInputProperties.Count -ne 37) {
    throw 'The QA receipt validator must bind exactly 37 release-build-inputs/3 fields.'
  }
  Assert-QvJsonPropertySet -Element $buildInputs -Expected $buildInputProperties `
    -Label "$label companion_bindings.buildInputs"
  $buildInputCountProperties = @(
    'runtime_closure_file_count', 'npm_runtime_file_count',
    'cargo_cache_file_count', 'cargo_index_file_count', 'cargo_source_file_count',
    'dependency_file_count', 'rust_sysroot_file_count', 'msvc_file_count',
    'windows_sdk_file_count', 'nsis_file_count'
  )
  $buildInputHashProperties = @($buildInputProperties | Where-Object { $_ -like '*_sha256' })
  if ($buildInputs.GetProperty('schema').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $buildInputs.GetProperty('schema').GetString() -cne 'codehangar/release-build-inputs/3' -or
      $buildInputs.GetProperty('cargo_home_mode').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $buildInputs.GetProperty('cargo_home_mode').GetString() -cne 'isolated-lockfile-materialized' -or
      $buildInputs.GetProperty('cargo_config_state').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $buildInputs.GetProperty('cargo_config_state').GetString() -cne 'absent-continuously-watched' -or
      $buildInputs.GetProperty('target_mode').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $buildInputs.GetProperty('target_mode').GetString() -cne 'fresh-random-source-snapshot' -or
      $buildInputs.GetProperty('windows_sdk_version').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $buildInputs.GetProperty('windows_sdk_version').GetString() -cnotmatch '^[0-9]+(\.[0-9]+){2,3}$') {
    throw "$label build-input evidence has unsupported /3 semantics."
  }
  $buildInputCounts = @{}
  foreach ($name in $buildInputCountProperties) {
    [long]$count = 0
    $element = $buildInputs.GetProperty($name)
    if ($element.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $element.TryGetInt64([ref]$count) -or $count -le 0) {
      throw "$label companion_bindings.buildInputs.$name must be a positive integer."
    }
    $buildInputCounts[$name] = $count
  }
  foreach ($name in $buildInputHashProperties) {
    $element = $buildInputs.GetProperty($name)
    if ($element.ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
      throw "$label companion_bindings.buildInputs.$name must be a string."
    }
    Assert-QvHash -Value $element.GetString() -Label "$label companion_bindings.buildInputs.$name"
  }
  $buildInputContractBody = [ordered]@{}
  foreach ($name in $buildInputProperties) {
    if ($name -ceq 'contract_sha256') { continue }
    if ($buildInputCountProperties -contains $name) {
      $buildInputContractBody[$name] = [long]$buildInputCounts[$name]
    } else {
      $element = $buildInputs.GetProperty($name)
      if ($element.ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
        throw "$label companion_bindings.buildInputs.$name must be a string."
      }
      $buildInputContractBody[$name] = $element.GetString()
    }
  }
  $buildInputContractJson = $buildInputContractBody | ConvertTo-Json -Compress
  $buildInputContractSha256 = [Convert]::ToHexString(
    [Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($buildInputContractJson))
  ).ToLowerInvariant()
  if ($buildInputs.GetProperty('contract_sha256').GetString() -cne $buildInputContractSha256 -or
      $buildInputContractSha256 -cne [string]$ExpectedBindings.buildInputContractSha256 -or
      $buildInputs.GetProperty('dependency_sha256').GetString() -cne [string]$ExpectedBindings.dependencyTreeSha256 -or
      [long]$buildInputCounts.dependency_file_count -ne [long]$ExpectedBindings.dependencyFileCount -or
      $buildInputs.GetProperty('runtime_closure_sha256').GetString() -cne
        $bindings.GetProperty('runtimeClosureSha256').GetString() -or
      [long]$buildInputCounts.runtime_closure_file_count -ne
        [long]$bindings.GetProperty('runtimeClosureFileCount').GetInt64() -or
      $buildInputs.GetProperty('npm_runtime_sha256').GetString() -cne
        $bindings.GetProperty('npmRuntimeClosureSha256').GetString() -or
      [long]$buildInputCounts.npm_runtime_file_count -ne
        [long]$bindings.GetProperty('npmRuntimeFileCount').GetInt64()) {
    throw "$label build-input evidence does not match its canonical /3 contract and flat runtime bindings."
  }
  $reportedDbCommit = $bindings.GetProperty('cargoAuditReportedDbCommit')
  if ($reportedDbCommit.ValueKind -ne [System.Text.Json.JsonValueKind]::Null -and
      ($reportedDbCommit.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
       $reportedDbCommit.GetString() -cne $bindings.GetProperty('cargoAdvisoryDbHead').GetString())) {
    throw "$label reports a different Cargo advisory database commit."
  }
  $reportedDbCommitValue = if ($reportedDbCommit.ValueKind -eq [System.Text.Json.JsonValueKind]::Null) {
    $null
  } else {
    $reportedDbCommit.GetString()
  }
  if (($null -eq $reportedDbCommitValue) -ne ($null -eq $ExpectedCargoAuditReportedDbCommit) -or
      ($null -ne $reportedDbCommitValue -and
       $reportedDbCommitValue -cne $ExpectedCargoAuditReportedDbCommit)) {
    throw "$label cargoAuditReportedDbCommit does not match the validated raw audit evidence."
  }

  if ($results.GetProperty('localCi').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $results.GetProperty('localCi').GetString() -cne 'passed' -or
      $results.GetProperty('connectorBuild').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $results.GetProperty('connectorBuild').GetString() -cne 'passed') {
    throw "$label does not contain both positive build results."
  }
  foreach ($auditName in @('npmAuditVulnerabilities', 'cargoAuditVulnerabilities')) {
    [long]$auditCount = -1
    $auditElement = $results.GetProperty($auditName)
    if ($auditElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $auditElement.TryGetInt64([ref]$auditCount) -or $auditCount -ne 0) {
      throw "$label result $auditName must be numeric zero."
    }
  }

  $expectedPaths = @{
    localCi = 'local-ci.log'
    connectorBuild = 'connector-build.log'
    npmAuditVulnerabilities = 'npm-audit.json'
    cargoAuditVulnerabilities = 'cargo-audit.json'
  }
  foreach ($name in $names) {
    $record = $evidence.GetProperty($name)
    $bound = $boundEvidence.GetProperty($name)
    Assert-QvJsonPropertySet -Element $record -Expected @('path', 'sha256') -Label "$label evidence.$name"
    Assert-QvJsonPropertySet -Element $bound -Expected @('bytes', 'sha256') -Label "$label companion_bindings.evidence.$name"
    $pathElement = $record.GetProperty('path')
    $receiptSha = $record.GetProperty('sha256')
    $boundSha = $bound.GetProperty('sha256')
    [long]$byteCount = 0
    $bytesElement = $bound.GetProperty('bytes')
    if ($pathElement.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $pathElement.GetString() -cne [string]$expectedPaths[$name] -or
        $receiptSha.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $boundSha.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $receiptSha.GetString() -cne $boundSha.GetString() -or
        $bytesElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $bytesElement.TryGetInt64([ref]$byteCount) -or $byteCount -le 0 -or
        $byteCount -ne [long]$ExpectedEvidenceBindings.$name.bytes -or
        $receiptSha.GetString() -cne [string]$ExpectedEvidenceBindings.$name.sha256) {
      throw "$label has an invalid or inconsistent evidence record for $name."
    }
    Assert-QvHash -Value $receiptSha.GetString() -Label "$label evidence.$name.sha256"
  }
}

function Assert-QvHash {
  param(
    [Parameter(Mandatory = $true)][string]$Value,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ($Value -cnotmatch '^[0-9a-f]{64}$') {
    throw "$Label must be an exact lowercase SHA-256."
  }
}

function Assert-QvBindingHeader {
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
  foreach ($line in $lines) {
    if ([regex]::Matches($Text, "(?m)^$([regex]::Escape($line))`$").Count -ne 1) {
      throw "$Label does not contain exactly one source/tool/input binding line: $line"
    }
  }
}

function Assert-QvEvidenceContent {
  param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('localCi', 'connectorBuild', 'npmAuditVulnerabilities', 'cargoAuditVulnerabilities')]
    [string]$Name,
    [Parameter(Mandatory = $true)][byte[]]$Bytes,
    [Parameter(Mandatory = $true)]$Binding
  )
  $label = "QA validation evidence $Name"
  if ($Bytes.Length -le 0) { throw "$label is empty." }
  $text = ConvertFrom-QvStrictUtf8Bytes -Bytes $Bytes -Label $label
  if ($text -match '(?i)-----BEGIN (?:RSA |EC |OPENSSH |ENCRYPTED )?PRIVATE KEY-----') {
    throw "$label contains private-key PEM material."
  }
  if ($Name -in @('localCi', 'connectorBuild')) {
    $plain = [regex]::Replace($text, "`e\[[0-?]*[ -/]*[@-~]", '')
    $normalized = $plain.Replace("`r`n", "`n").Replace("`r", "`n")
    Assert-QvBindingHeader -Text $normalized -Binding $Binding -Label $label
    $terminal = $normalized.TrimEnd()
    if ($Name -eq 'connectorBuild') {
      if ($terminal -cnotmatch 'Connector frontend capability check passed \([1-9][0-9]* text assets\)\.$') {
        throw 'The Connector build evidence does not end with its exact positive capability marker.'
      }
      return [pscustomobject]@{ contract = 'connector-capability-source-bound/2' }
    }
    $localPreflight = [regex]::Matches($normalized, '(?m)^Local packaging preflight passed\. No build or packaging command was run\.$')
    $connectorPreflight = [regex]::Matches($normalized, '(?m)^Connector packaging preflight passed\. No build or packaging command was run\.$')
    $measure = [regex]::Matches($normalized, '(?m)^Perf baseline written to \.local/perf-baseline\.json with SHA-256 (?<sha>[0-9a-f]{64}) for source (?<head>(?:[0-9a-f]{40}|[0-9a-f]{64})) / tree (?<tree>(?:[0-9a-f]{40}|[0-9a-f]{64})) \((?<steps>[1-9][0-9]*) steps, (?<total>[1-9][0-9]*) ms total\)\.$')
    $gate = [regex]::Matches($normalized, '(?m)^Perf gate passed against baseline SHA-256 (?<sha>[0-9a-f]{64}), source (?<head>(?:[0-9a-f]{40}|[0-9a-f]{64})) / tree (?<tree>(?:[0-9a-f]{40}|[0-9a-f]{64})): no step exceeded both 2x and \+5000 ms; total [1-9][0-9]* ms vs baseline [1-9][0-9]* ms \(limit [1-9][0-9]* ms\)\.$')
    $passes = [regex]::Matches($normalized, '(?m)^Local CI passed\.$')
    if ($localPreflight.Count -ne 1 -or $connectorPreflight.Count -ne 2 -or
        $measure.Count -ne 1 -or $gate.Count -ne 1 -or $passes.Count -ne 2 -or
        -not $terminal.EndsWith('Local CI passed.', [StringComparison]::Ordinal)) {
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
        $normalized.Contains('Perf gate FAILED - gross regression vs baseline:', [StringComparison]::Ordinal)) {
      throw 'The local-CI Measure and PerfGate evidence is stale, reordered, or bound to another source/baseline.'
    }
    return [pscustomobject]@{ contract = 'local-ci-measure-perfgate-source-bound/3' }
  }

  $document = $null
  try {
    $document = [System.Text.Json.JsonDocument]::Parse($text)
    $root = $document.RootElement
    Assert-QvUniqueJsonProperties -Element $root -Label $label
    if ($root.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) {
      throw "$label must be one raw JSON object."
    }
    if ($Name -eq 'npmAuditVulnerabilities') {
      $auditVersion = $root.GetProperty('auditReportVersion')
      $vulnerabilities = $root.GetProperty('vulnerabilities')
      $counts = $root.GetProperty('metadata').GetProperty('vulnerabilities')
      [long]$auditVersionValue = 0
      if ($auditVersion.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
          -not $auditVersion.TryGetInt64([ref]$auditVersionValue) -or $auditVersionValue -lt 1 -or
          $vulnerabilities.ValueKind -ne [System.Text.Json.JsonValueKind]::Object -or
          @($vulnerabilities.EnumerateObject()).Count -ne 0) {
        throw 'The npm audit evidence is not a raw zero-vulnerability JSON report.'
      }
      Assert-QvJsonPropertySet -Element $counts -Expected @('info', 'low', 'moderate', 'high', 'critical', 'total') -Label 'npm audit vulnerability counts'
      foreach ($severity in @('info', 'low', 'moderate', 'high', 'critical', 'total')) {
        [long]$count = -1
        $value = $counts.GetProperty($severity)
        if ($value.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
            -not $value.TryGetInt64([ref]$count) -or $count -ne 0) {
          throw "The npm audit evidence reports a nonzero or invalid '$severity' count."
        }
      }
      return [pscustomobject]@{ contract = 'npm-audit-zero-raw-json-lock-bound/2' }
    }
    $database = $root.GetProperty('database')
    $vulnerabilities = $root.GetProperty('vulnerabilities')
    Assert-QvJsonPropertySet -Element $vulnerabilities -Expected @('found', 'count', 'list') -Label 'cargo audit vulnerabilities'
    [long]$cargoCount = -1
    $found = $vulnerabilities.GetProperty('found')
    $count = $vulnerabilities.GetProperty('count')
    $list = $vulnerabilities.GetProperty('list')
    $databaseCommit = $database.GetProperty('last-commit')
    if ($found.ValueKind -ne [System.Text.Json.JsonValueKind]::False -or
        $count.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $count.TryGetInt64([ref]$cargoCount) -or $cargoCount -ne 0 -or
        $list.ValueKind -ne [System.Text.Json.JsonValueKind]::Array -or $list.GetArrayLength() -ne 0 -or
        ($databaseCommit.ValueKind -ne [System.Text.Json.JsonValueKind]::Null -and
         ($databaseCommit.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
          $databaseCommit.GetString() -cnotmatch '^[0-9a-f]{40}$'))) {
      throw 'The cargo audit evidence is not a raw zero-vulnerability JSON report.'
    }
    return [pscustomobject]@{
      contract = 'cargo-audit-zero-raw-json-lock-db-bound/2'
      advisoryDatabaseCommit = if ($databaseCommit.ValueKind -eq [System.Text.Json.JsonValueKind]::Null) { $null } else { $databaseCommit.GetString() }
    }
  } catch [System.Text.Json.JsonException] {
    throw "$label is not strict JSON: $($_.Exception.Message)"
  } finally {
    if ($null -ne $document) { $document.Dispose() }
  }
}

function Write-QvStreamText {
  param(
    [Parameter(Mandatory = $true)][IO.Stream]$Stream,
    [AllowEmptyString()][string]$Text
  )
  if ([string]::IsNullOrEmpty($Text)) { return }
  $normalized = $Text.Replace("`r`n", "`n").Replace("`r", "`n")
  if (-not $normalized.EndsWith("`n", [StringComparison]::Ordinal)) { $normalized += "`n" }
  $bytes = $script:QvUtf8NoBom.GetBytes($normalized)
  $Stream.Write($bytes, 0, $bytes.Length)
}

function Open-QvNewFileStream {
  param([Parameter(Mandatory = $true)][string]$Path)
  return [IO.FileStream]::new(
    [IO.Path]::GetFullPath($Path),
    [IO.FileMode]::CreateNew,
    [IO.FileAccess]::Write,
    [IO.FileShare]::None
  )
}

function Write-QvNewBytes {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][byte[]]$Bytes
  )
  $stream = $null
  try {
    $stream = Open-QvNewFileStream -Path $Path
    $stream.Write($Bytes, 0, $Bytes.Length)
    $stream.Flush($true)
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
  }
}

function Write-QvPendingReceipt {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][byte[]]$Bytes
  )
  $fullPath = [IO.Path]::GetFullPath($Path)
  if ([IO.Path]::GetFileName($fullPath) -cnotmatch '^\.validation-receipt\.pending-[0-9a-f]{32}$') {
    throw 'The pending QA validation receipt name is invalid.'
  }
  if ($Bytes.Length -le 0 -or $Bytes.Length -gt 64KB) {
    throw 'The generated QA validation receipt has an invalid byte length.'
  }
  $expectedSha = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Bytes)).ToLowerInvariant()
  [byte[]]$pendingBytes = $null
  $pendingStream = $null
  $created = $false
  try {
    Initialize-QvProcessBoundaryTypes
    $pendingStream = [CodeHangarQvReceiptHandle]::CreateNewPending($fullPath)
    $created = $true
    $pendingStream.Write($Bytes, 0, $Bytes.Length)
    $pendingStream.Flush($true)
    try {
      if ($pendingStream.Length -ne $Bytes.Length) {
        throw 'The pending QA validation receipt did not retain its exact bytes.'
      }
      $pendingStream.Position = 0
      $pendingBytes = [byte[]]::new($Bytes.Length)
      $offset = 0
      while ($offset -lt $pendingBytes.Length) {
        $read = $pendingStream.Read($pendingBytes, $offset, $pendingBytes.Length - $offset)
        if ($read -le 0) { throw 'The pending QA validation receipt ended while it was read back.' }
        $offset += $read
      }
      $pendingSha = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($pendingBytes)).ToLowerInvariant()
      $equal = $pendingSha -ceq $expectedSha
      if ($equal) {
        for ($index = 0; $index -lt $Bytes.Length; $index++) {
          if ($pendingBytes[$index] -ne $Bytes[$index]) { $equal = $false; break }
        }
      }
      if (-not $equal) { throw 'The pending QA validation receipt did not retain its exact bytes.' }
    } finally {
      if ($null -ne $pendingBytes) {
        [Array]::Clear($pendingBytes, 0, $pendingBytes.Length)
        $pendingBytes = $null
      }
    }
    $pendingStream.Position = 0
    $result = [pscustomobject]@{
      path = $fullPath
      length = [long]$Bytes.Length
      sha256 = $expectedSha
      stream = $pendingStream
    }
    $pendingStream = $null
    return $result
  } catch {
    if ($created -and $null -ne $pendingStream) {
      try { [CodeHangarQvReceiptHandle]::DeleteByHandle($pendingStream) } catch { }
    }
    if ($null -ne $pendingStream) { try { $pendingStream.Dispose() } catch { }; $pendingStream = $null }
    if ($null -ne $pendingBytes) { [Array]::Clear($pendingBytes, 0, $pendingBytes.Length); $pendingBytes = $null }
    throw
  }
}

function Close-QvPendingReceiptCustody {
  param(
    $Custody,
    [switch]$Remove
  )
  if ($null -eq $Custody -or $null -eq $Custody.stream) { return }
  $failed = $false
  if ($Remove) {
    try { [CodeHangarQvReceiptHandle]::DeleteByHandle($Custody.stream) }
    catch { $failed = $true }
  }
  try { $Custody.stream.Dispose() } catch { $failed = $true }
  $Custody.stream = $null
  if ($failed) { throw 'The owned pending QA receipt could not be released safely.' }
}

function Open-QvReceiptCommitCustody {
  param(
    [Parameter(Mandatory = $true)][string]$EvidenceDir,
    [Parameter(Mandatory = $true)][string]$PendingPath,
    [Parameter(Mandatory = $true)][string]$ExpectedSourceHead,
    [Parameter(Mandatory = $true)][string]$ExpectedSourceTree
  )
  $resolvedDir = [IO.Path]::GetFullPath($EvidenceDir)
  $resolvedPending = [IO.Path]::GetFullPath($PendingPath)
  Initialize-QvProcessBoundaryTypes
  $directoryItem = Get-Item -LiteralPath $resolvedDir -Force
  if (-not $directoryItem.PSIsContainer -or
      (($directoryItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw 'The evidence directory must be one plain local directory.'
  }
  if (-not ([IO.Path]::GetDirectoryName($resolvedPending)).Equals($resolvedDir, [StringComparison]::OrdinalIgnoreCase) -or
      [IO.Path]::GetFileName($resolvedPending) -cnotmatch '^\.validation-receipt\.pending-[0-9a-f]{32}$') {
    throw 'The pending receipt is not the bootstrap-selected evidence child.'
  }
  $expectedNames = @(
    'local-ci.log', 'connector-build.log', 'npm-audit.json', 'cargo-audit.json',
    [IO.Path]::GetFileName($resolvedPending)
  )
  $directoryHandle = $null
  $streams = [Collections.Generic.List[IO.FileStream]]::new()
  $records = @{}
  try {
    $directoryHandle = [CodeHangarQvReceiptHandle]::OpenPlainDirectory($resolvedDir)
    $actualNames = @(Get-ChildItem -LiteralPath $resolvedDir -Force | ForEach-Object { $_.Name })
    [Array]::Sort($expectedNames, [StringComparer]::OrdinalIgnoreCase)
    [Array]::Sort($actualNames, [StringComparer]::OrdinalIgnoreCase)
    if (($actualNames -join "`n") -cne ($expectedNames -join "`n")) {
      throw 'The child evidence inventory is not exactly four companions and the selected pending receipt.'
    }
    foreach ($name in $expectedNames) {
      $path = Join-Path $resolvedDir $name
      $item = Get-Item -LiteralPath $path -Force
      if ($item.PSIsContainer -or (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0)) {
        throw 'A receipt commit input is not one regular non-reparse file.'
      }
      $stream = if ($path.Equals($resolvedPending, [StringComparison]::OrdinalIgnoreCase)) {
        [CodeHangarQvReceiptHandle]::OpenPendingForRename($path)
      } else {
        [CodeHangarQvReceiptHandle]::OpenReadOnly($path)
      }
      $streams.Add($stream)
      if ($stream.Length -le 0 -or $stream.Length -gt 64MB) {
        throw 'A receipt commit input has an invalid byte length.'
      }
      $bytes = [byte[]]::new($stream.Length)
      $offset = 0
      while ($offset -lt $bytes.Length) {
        $read = $stream.Read($bytes, $offset, $bytes.Length - $offset)
        if ($read -le 0) { throw 'A receipt commit input ended during its custody read.' }
        $offset += $read
      }
      $stream.Position = 0
      $sha = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
      $records[$name] = [pscustomobject]@{ path = $path; bytes = $bytes; length = [long]$bytes.Length; sha256 = $sha; stream = $stream }
    }

    $pendingName = [IO.Path]::GetFileName($resolvedPending)
    $pending = $records[$pendingName]
    if ($pending.length -gt 64KB) {
      throw 'The selected pending receipt exceeds its strict size bound.'
    }
    $receiptDocument = $null
    try {
      $receiptDocument = Open-QvJsonDocument -Bytes $pending.bytes -Label 'The pending QA validation receipt'
      $receiptObject = (ConvertFrom-QvStrictUtf8Bytes -Bytes $pending.bytes -Label 'The pending QA validation receipt') | ConvertFrom-Json
      $bindings = $receiptObject.companion_bindings
      $boundEvidence = $bindings.evidence
      Assert-QvGeneratedReceiptDocument -Document $receiptDocument `
        -ExpectedSourceHead $ExpectedSourceHead -ExpectedSourceTree $ExpectedSourceTree `
        -ExpectedBindings $bindings -ExpectedEvidenceBindings $boundEvidence `
        -ExpectedCargoAuditReportedDbCommit $bindings.cargoAuditReportedDbCommit
    } finally {
      if ($null -ne $receiptDocument) { $receiptDocument.Dispose() }
    }
    $evidenceNames = [ordered]@{
      localCi = 'local-ci.log'
      connectorBuild = 'connector-build.log'
      npmAuditVulnerabilities = 'npm-audit.json'
      cargoAuditVulnerabilities = 'cargo-audit.json'
    }
    foreach ($name in $evidenceNames.Keys) {
      $record = $records[$evidenceNames[$name]]
      $bound = $boundEvidence.$name
      if ($record.length -ne [long]$bound.bytes -or $record.sha256 -cne [string]$bound.sha256) {
        throw 'A locked companion does not match the pending receipt.'
      }
      [void](Assert-QvEvidenceContent -Name $name -Bytes $record.bytes -Binding $bindings)
    }
    return [pscustomobject]@{
      Streams = $streams
      Records = $records
      DirectoryHandle = $directoryHandle
      EvidenceDir = $resolvedDir
      PendingPath = $resolvedPending
      PendingSha256 = [string]$pending.sha256
      Receipt = $receiptObject
    }
  } catch {
    foreach ($record in @($records.Values)) {
      if ($null -ne $record.bytes) { [Array]::Clear($record.bytes, 0, $record.bytes.Length) }
    }
    foreach ($stream in @($streams)) { try { $stream.Dispose() } catch { } }
    if ($null -ne $directoryHandle) { try { $directoryHandle.Dispose() } catch { } }
    throw
  }
}

function Close-QvReceiptCommitCustody {
  param(
    $Custody,
    [switch]$RemovePending
  )
  if ($null -eq $Custody) { return }
  $failed = $false
  if ($RemovePending) {
    $pendingRecord = $Custody.Records[[IO.Path]::GetFileName([string]$Custody.PendingPath)]
    if ($null -eq $pendingRecord -or $null -eq $pendingRecord.stream) {
      $failed = $true
    } else {
      try { [CodeHangarQvReceiptHandle]::DeleteByHandle($pendingRecord.stream) }
      catch { $failed = $true }
    }
  }
  foreach ($record in @($Custody.Records.Values)) {
    if ($null -ne $record.bytes) { [Array]::Clear($record.bytes, 0, $record.bytes.Length) }
  }
  foreach ($stream in @($Custody.Streams)) { try { $stream.Dispose() } catch { $failed = $true } }
  if ($null -ne $Custody.DirectoryHandle) {
    try { $Custody.DirectoryHandle.Dispose() } catch { $failed = $true }
  }
  if ($failed) { throw 'The QA receipt commit custody could not be released safely.' }
}

function Assert-QvReceiptCommitCustodyState {
  param([Parameter(Mandatory = $true)]$Custody)
  $expectedNames = @(
    'local-ci.log', 'connector-build.log', 'npm-audit.json', 'cargo-audit.json',
    [IO.Path]::GetFileName([string]$Custody.PendingPath)
  )
  $actualNames = @(Get-ChildItem -LiteralPath ([string]$Custody.EvidenceDir) -Force | ForEach-Object { $_.Name })
  [Array]::Sort($expectedNames, [StringComparer]::OrdinalIgnoreCase)
  [Array]::Sort($actualNames, [StringComparer]::OrdinalIgnoreCase)
  if (($actualNames -join "`n") -cne ($expectedNames -join "`n")) {
    throw 'The receipt commit inventory changed while held in custody.'
  }
  foreach ($record in @($Custody.Records.Values)) {
    if ($null -eq $record.stream -or $record.stream.Length -ne [long]$record.length) {
      throw 'A receipt commit input changed while held in custody.'
    }
    $record.stream.Position = 0
    $sha = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($record.stream)).ToLowerInvariant()
    $record.stream.Position = 0
    if ($sha -cne [string]$record.sha256) {
      throw 'A receipt commit input changed while held in custody.'
    }
  }
}

function Commit-QvPendingReceipt {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)][string]$FinalPath
  )
  $fullFinalPath = [IO.Path]::GetFullPath($FinalPath)
  if ([IO.Path]::GetFileName($fullFinalPath) -cne 'validation-receipt.json' -or
      -not ([IO.Path]::GetDirectoryName($fullFinalPath)).Equals(
        [IO.Path]::GetDirectoryName([string]$Custody.PendingPath),
        [StringComparison]::OrdinalIgnoreCase
      )) {
    throw 'The final receipt path is not the pending receipt sibling.'
  }
  $pendingRecord = $Custody.Records[[IO.Path]::GetFileName([string]$Custody.PendingPath)]
  if ($null -eq $pendingRecord -or $pendingRecord.stream.Length -ne $pendingRecord.length -or
      $pendingRecord.sha256 -cne [string]$Custody.PendingSha256) {
    throw 'The locked pending QA validation receipt changed before commit.'
  }
  Assert-QvReceiptCommitCustodyState -Custody $Custody
  # A same-user process can still add a name between this exact inventory check
  # and the syscall. The anchored handles prevent receipt substitution; such an
  # active race can only make a later exact-inventory consumer reject the run.
  [CodeHangarQvReceiptHandle]::RenameNoReplace(
    $pendingRecord.stream,
    $Custody.DirectoryHandle,
    'validation-receipt.json'
  )
}

function Initialize-QvNativeDirectoryApi {
  if ($null -ne ('CodeHangarQaValidationNativeDirectory' -as [type])) { return }
  Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class CodeHangarQaValidationNativeDirectory
{
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool CreateDirectoryW(string path, IntPtr securityAttributes);
}
'@
}

function Initialize-QvProcessBoundaryTypes {
  if ($null -ne ('CodeHangarQvBoundedMemoryStream' -as [type]) -and
      $null -ne ('CodeHangarQvProcessJob' -as [type]) -and
      $null -ne ('CodeHangarQvReceiptHandle' -as [type])) { return }
  Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.Win32.SafeHandles;

public sealed class CodeHangarQvBoundedMemoryStream : MemoryStream
{
    private readonly long maximumLength;

    public CodeHangarQvBoundedMemoryStream(long maximumLength)
    {
        if (maximumLength <= 0) throw new ArgumentOutOfRangeException(nameof(maximumLength));
        this.maximumLength = maximumLength;
    }

    private void Guard(int count)
    {
        if (count < 0 || Length > maximumLength - count)
            throw new IOException("The QA validation child exceeded its bounded output limit.");
    }

    public override void Write(byte[] buffer, int offset, int count)
    {
        Guard(count);
        base.Write(buffer, offset, count);
    }

    public override void WriteByte(byte value)
    {
        Guard(1);
        base.WriteByte(value);
    }

    public override Task WriteAsync(byte[] buffer, int offset, int count, CancellationToken cancellationToken)
    {
        Guard(count);
        return base.WriteAsync(buffer, offset, count, cancellationToken);
    }

    public override ValueTask WriteAsync(ReadOnlyMemory<byte> buffer, CancellationToken cancellationToken = default)
    {
        Guard(buffer.Length);
        return base.WriteAsync(buffer, cancellationToken);
    }
}

public static class CodeHangarQvReceiptHandle
{
    private const uint GENERIC_READ = 0x80000000;
    private const uint GENERIC_WRITE = 0x40000000;
    private const uint DELETE = 0x00010000;
    private const uint FILE_LIST_DIRECTORY = 0x00000001;
    private const uint FILE_ADD_FILE = 0x00000002;
    private const uint FILE_TRAVERSE = 0x00000020;
    private const uint FILE_READ_ATTRIBUTES = 0x00000080;
    private const uint SYNCHRONIZE = 0x00100000;
    private const uint FILE_SHARE_READ = 0x00000001;
    private const uint FILE_SHARE_WRITE = 0x00000002;
    private const uint CREATE_NEW = 1;
    private const uint OPEN_EXISTING = 3;
    private const uint FILE_ATTRIBUTE_NORMAL = 0x00000080;
    private const uint FILE_ATTRIBUTE_DIRECTORY = 0x00000010;
    private const uint FILE_ATTRIBUTE_REPARSE_POINT = 0x00000400;
    private const uint FILE_FLAG_OPEN_NO_RECALL = 0x00100000;
    private const uint FILE_FLAG_OPEN_REPARSE_POINT = 0x00200000;
    private const uint FILE_FLAG_BACKUP_SEMANTICS = 0x02000000;
    private const int FileDispositionInfo = 4;
    private const int FileRenameInformation = 10;

    [StructLayout(LayoutKind.Sequential)]
    private struct FILETIME_PARTS
    {
        public uint Low;
        public uint High;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct BY_HANDLE_FILE_INFORMATION
    {
        public uint FileAttributes;
        public FILETIME_PARTS CreationTime;
        public FILETIME_PARTS LastAccessTime;
        public FILETIME_PARTS LastWriteTime;
        public uint VolumeSerialNumber;
        public uint FileSizeHigh;
        public uint FileSizeLow;
        public uint NumberOfLinks;
        public uint FileIndexHigh;
        public uint FileIndexLow;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct FILE_RENAME_INFO_HEADER
    {
        public byte ReplaceIfExists;
        public IntPtr RootDirectory;
        public uint FileNameLength;
        public char FileName;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct FILE_DISPOSITION_INFO
    {
        public byte DeleteFile;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct IO_STATUS_BLOCK
    {
        public IntPtr Status;
        public UIntPtr Information;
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
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetFileInformationByHandle(
        SafeFileHandle file,
        out BY_HANDLE_FILE_INFORMATION information);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetFileInformationByHandle(
        SafeFileHandle file,
        int informationClass,
        ref FILE_DISPOSITION_INFO information,
        uint informationLength);

    [DllImport("ntdll.dll")]
    private static extern int NtSetInformationFile(
        SafeFileHandle file,
        ref IO_STATUS_BLOCK ioStatusBlock,
        IntPtr information,
        uint informationLength,
        int informationClass);

    [DllImport("ntdll.dll")]
    private static extern uint RtlNtStatusToDosError(int status);

    private static string ExtendedPath(string path)
    {
        string full = Path.GetFullPath(path);
        if (full.StartsWith(@"\\?\", StringComparison.Ordinal)) return full;
        if (full.StartsWith(@"\\", StringComparison.Ordinal))
            return @"\\?\UNC\" + full.Substring(2);
        return @"\\?\" + full;
    }

    private static void ValidatePlainHandle(SafeFileHandle handle, bool expectDirectory)
    {
        BY_HANDLE_FILE_INFORMATION information;
        if (!GetFileInformationByHandle(handle, out information))
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not inspect a QA receipt custody handle.");
        bool isDirectory = (information.FileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
        bool isReparse = (information.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
        if (isReparse || isDirectory != expectDirectory)
            throw new IOException("A QA receipt custody object is not the required plain filesystem object.");
    }

    public static SafeFileHandle OpenPlainDirectory(string path)
    {
        SafeFileHandle handle = CreateFileW(
            ExtendedPath(path),
            FILE_LIST_DIRECTORY | FILE_ADD_FILE | FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            IntPtr.Zero,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            IntPtr.Zero);
        if (handle.IsInvalid)
        {
            int error = Marshal.GetLastWin32Error();
            handle.Dispose();
            throw new Win32Exception(error, "Could not open the QA evidence directory for custody.");
        }
        try
        {
            ValidatePlainHandle(handle, true);
            return handle;
        }
        catch
        {
            handle.Dispose();
            throw;
        }
    }

    private static FileStream OpenPlainFile(string path, uint desiredAccess, uint creationDisposition)
    {
        SafeFileHandle handle = CreateFileW(
            ExtendedPath(path),
            desiredAccess,
            FILE_SHARE_READ,
            IntPtr.Zero,
            creationDisposition,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            IntPtr.Zero);
        if (handle.IsInvalid)
        {
            int error = Marshal.GetLastWin32Error();
            handle.Dispose();
            throw new Win32Exception(error, "Could not open a QA receipt file for exact custody.");
        }
        try
        {
            ValidatePlainHandle(handle, false);
            FileAccess access = (desiredAccess & GENERIC_WRITE) != 0 ? FileAccess.ReadWrite : FileAccess.Read;
            return new FileStream(handle, access);
        }
        catch
        {
            handle.Dispose();
            throw;
        }
    }

    public static FileStream CreateNewPending(string path)
    {
        return OpenPlainFile(path, GENERIC_READ | GENERIC_WRITE | DELETE, CREATE_NEW);
    }

    public static FileStream OpenReadOnly(string path)
    {
        return OpenPlainFile(path, GENERIC_READ, OPEN_EXISTING);
    }

    public static FileStream OpenPendingForRename(string path)
    {
        return OpenPlainFile(path, GENERIC_READ | DELETE, OPEN_EXISTING);
    }

    public static void RenameNoReplace(FileStream stream, SafeFileHandle directory, string destinationLeaf)
    {
        if (stream == null) throw new ArgumentNullException(nameof(stream));
        if (directory == null || directory.IsInvalid || directory.IsClosed)
            throw new ArgumentException("The receipt destination directory handle is invalid.", nameof(directory));
        if (String.IsNullOrEmpty(destinationLeaf) ||
            destinationLeaf.IndexOfAny(new[] { '\\', '/', ':' }) >= 0)
            throw new ArgumentException("The receipt destination must be one plain leaf name.", nameof(destinationLeaf));
        byte[] name = Encoding.Unicode.GetBytes(destinationLeaf);
        int rootOffset = Marshal.OffsetOf(typeof(FILE_RENAME_INFO_HEADER), "RootDirectory").ToInt32();
        int lengthOffset = Marshal.OffsetOf(typeof(FILE_RENAME_INFO_HEADER), "FileNameLength").ToInt32();
        int nameOffset = Marshal.OffsetOf(typeof(FILE_RENAME_INFO_HEADER), "FileName").ToInt32();
        int bufferLength = checked(Marshal.SizeOf(typeof(FILE_RENAME_INFO_HEADER)) + name.Length);
        IntPtr buffer = Marshal.AllocHGlobal(bufferLength);
        try
        {
            Marshal.Copy(new byte[bufferLength], 0, buffer, bufferLength);
            Marshal.WriteInt32(buffer, 0, 0);
            Marshal.WriteIntPtr(buffer, rootOffset, directory.DangerousGetHandle());
            Marshal.WriteInt32(buffer, lengthOffset, name.Length);
            Marshal.Copy(name, 0, IntPtr.Add(buffer, nameOffset), name.Length);
            var statusBlock = new IO_STATUS_BLOCK();
            int status = NtSetInformationFile(
                stream.SafeFileHandle,
                ref statusBlock,
                buffer,
                checked((uint)bufferLength),
                FileRenameInformation);
            if (status < 0)
                throw new Win32Exception(
                    checked((int)RtlNtStatusToDosError(status)),
                    "Could not commit the QA receipt by its validated handle and anchored directory.");
        }
        finally
        {
            Marshal.FreeHGlobal(buffer);
        }
    }

    public static void DeleteByHandle(FileStream stream)
    {
        if (stream == null) throw new ArgumentNullException(nameof(stream));
        var information = new FILE_DISPOSITION_INFO { DeleteFile = 1 };
        if (!SetFileInformationByHandle(
                stream.SafeFileHandle,
                FileDispositionInfo,
                ref information,
                checked((uint)Marshal.SizeOf(typeof(FILE_DISPOSITION_INFO)))))
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not remove the pending QA receipt by its owned handle.");
    }
}

public sealed class CodeHangarQvProcessJob : IDisposable
{
    private const uint JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x00002000;
    private const int JobObjectExtendedLimitInformation = 9;
    private IntPtr handle;

    [StructLayout(LayoutKind.Sequential)]
    private struct JOBOBJECT_BASIC_LIMIT_INFORMATION
    {
        public long PerProcessUserTimeLimit;
        public long PerJobUserTimeLimit;
        public uint LimitFlags;
        public UIntPtr MinimumWorkingSetSize;
        public UIntPtr MaximumWorkingSetSize;
        public uint ActiveProcessLimit;
        public UIntPtr Affinity;
        public uint PriorityClass;
        public uint SchedulingClass;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct IO_COUNTERS
    {
        public ulong ReadOperationCount;
        public ulong WriteOperationCount;
        public ulong OtherOperationCount;
        public ulong ReadTransferCount;
        public ulong WriteTransferCount;
        public ulong OtherTransferCount;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION
    {
        public JOBOBJECT_BASIC_LIMIT_INFORMATION BasicLimitInformation;
        public IO_COUNTERS IoInfo;
        public UIntPtr ProcessMemoryLimit;
        public UIntPtr JobMemoryLimit;
        public UIntPtr PeakProcessMemoryUsed;
        public UIntPtr PeakJobMemoryUsed;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr CreateJobObject(IntPtr securityAttributes, string name);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetInformationJobObject(
        IntPtr job,
        int informationClass,
        ref JOBOBJECT_EXTENDED_LIMIT_INFORMATION information,
        uint informationLength);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool TerminateJobObject(IntPtr job, uint exitCode);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CloseHandle(IntPtr handle);

    public CodeHangarQvProcessJob()
    {
        handle = CreateJobObject(IntPtr.Zero, null);
        if (handle == IntPtr.Zero)
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not create the QA validation child job object.");

        var information = new JOBOBJECT_EXTENDED_LIMIT_INFORMATION();
        information.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if (!SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                ref information,
                (uint)Marshal.SizeOf(typeof(JOBOBJECT_EXTENDED_LIMIT_INFORMATION))))
        {
            int error = Marshal.GetLastWin32Error();
            CloseHandle(handle);
            handle = IntPtr.Zero;
            throw new Win32Exception(error, "Could not configure the QA validation child job object.");
        }
    }

    public void Assign(Process process)
    {
        if (process == null) throw new ArgumentNullException(nameof(process));
        if (handle == IntPtr.Zero) throw new ObjectDisposedException(nameof(CodeHangarQvProcessJob));
        if (!AssignProcessToJobObject(handle, process.Handle))
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not assign the QA validation child to its kill-on-close job object.");
    }

    public void Terminate()
    {
        if (handle != IntPtr.Zero && !TerminateJobObject(handle, 1))
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not terminate the QA validation child job object.");
    }

    public void Dispose()
    {
        IntPtr current = Interlocked.Exchange(ref handle, IntPtr.Zero);
        if (current != IntPtr.Zero) CloseHandle(current);
    }
}
'@
}

function New-QvEvidenceDirectory {
  param([Parameter(Mandatory = $true)][string]$Path)
  Initialize-QvNativeDirectoryApi
  if (-not [CodeHangarQaValidationNativeDirectory]::CreateDirectoryW($Path, [IntPtr]::Zero)) {
    $code = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
    throw [ComponentModel.Win32Exception]::new($code, 'The evidence directory must be new and was not created; no existing path is reused.')
  }
  return [IO.Path]::GetFullPath($Path)
}

function Test-QvSensitiveEnvironmentName {
  param([Parameter(Mandatory = $true)][string]$Name)
  return $Name -match '(?i)(^|[_:])(TOKEN|SECRET|PASSWORD|PASSWD|API_?KEY|PRIVATE_?KEY|ACCESS_?KEY|CREDENTIALS?|AUTH(?:ORIZATION|TOKEN)?|PAT)([_:]|$)'
}

function Test-QvChildEnvironmentNameToRemove {
  param([Parameter(Mandatory = $true)][string]$Name)
  return (
    $Name -match '^(?i:NPM_CONFIG_|GIT_|SSH_|HTTP_PROXY$|HTTPS_PROXY$|ALL_PROXY$|NO_PROXY$)' -or
    (Test-QvSensitiveEnvironmentName -Name $Name)
  )
}

function Get-QvSensitiveEnvironmentMaterial {
  $materials = [Collections.Generic.List[object]]::new()
  foreach ($entry in [Environment]::GetEnvironmentVariables().GetEnumerator()) {
    $name = [string]$entry.Key
    $value = [string]$entry.Value
    if ((Test-QvChildEnvironmentNameToRemove -Name $name) -and
        -not [string]::IsNullOrWhiteSpace($value)) {
      $materials.Add([pscustomobject]@{ name = $name; value = $value })
    }
  }
  return @($materials)
}

function Protect-QvText {
  param([AllowEmptyString()][string]$Text)
  $protected = [string]$Text
  if ($protected -match '(?i)-----BEGIN (?:RSA |EC |OPENSSH |ENCRYPTED )?PRIVATE KEY-----') {
    throw 'Refusing to retain validation output containing private-key PEM material.'
  }
  foreach ($material in @($script:QvSensitiveMaterial | Sort-Object { $_.value.Length } -Descending)) {
    if ($material.value.Length -ge 6 -and
        $protected.IndexOf($material.value, [StringComparison]::Ordinal) -ge 0) {
      $protected = $protected.Replace($material.value, '[REDACTED]')
    }
  }
  return $protected
}

# Diagnostic only, never evidence: when a child exits with the wrong code, the redacted tail of
# its output goes to a new file beside (never inside) the evidence directory, so a failed
# campaign says why it failed. Any problem here is swallowed; it cannot change the outcome.
$script:QvFailureDiagnosticBase = $null
function Save-QvFailureDiagnostic {
  param(
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][int]$ExitCode,
    [AllowNull()][byte[]]$Stdout,
    [AllowNull()][byte[]]$Stderr
  )
  if ([string]::IsNullOrWhiteSpace($script:QvFailureDiagnosticBase)) { return }
  try {
    $tailBytes = 262144
    $parts = foreach ($stream in @(@{ label = 'stderr'; bytes = $Stderr }, @{ label = 'stdout'; bytes = $Stdout })) {
      [byte[]]$bytes = [byte[]]::new(0)
      if ($null -ne $stream.bytes) { [byte[]]$bytes = [byte[]]$stream.bytes }
      $start = [Math]::Max(0, $bytes.Length - $tailBytes)
      $text = [Text.Encoding]::UTF8.GetString($bytes, $start, $bytes.Length - $start)
      try { $text = Protect-QvText -Text $text } catch { $text = '[withheld: the output contained private-key material]' }
      "--- $($stream.label) (last $($bytes.Length - $start) of $($bytes.Length) bytes) ---`n$text"
    }
    $safeName = $Name -replace '[^A-Za-z0-9_-]', '_'
    $path = "$($script:QvFailureDiagnosticBase).failure-$safeName-$([guid]::NewGuid().ToString('N')).log"
    $header = "DIAGNOSTIC ONLY - not validation evidence. $Name exited $ExitCode; redacted tails follow.`n"
    $content = [Text.UTF8Encoding]::new($false).GetBytes($header + ($parts -join "`n"))
    $file = [IO.FileStream]::new($path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try { $file.Write($content, 0, $content.Length) } finally { $file.Dispose() }
  } catch { }
}

# The same diagnostic for a failure in the campaign child itself (before or after any
# subprocess): the stage, the redacted exception message and the script position. Before the
# evidence directory exists, the base is the requested evidence path, so the file still lands
# beside it.
function Save-QvFailureException {
  param(
    [Parameter(Mandatory = $true)][string]$Stage,
    [Parameter(Mandatory = $true)][Management.Automation.ErrorRecord]$ErrorRecord
  )
  try {
    $base = $script:QvFailureDiagnosticBase
    if ([string]::IsNullOrWhiteSpace($base)) {
      if ([string]::IsNullOrWhiteSpace($EvidenceDir)) { return }
      $base = [IO.Path]::GetFullPath($EvidenceDir).TrimEnd([IO.Path]::DirectorySeparatorChar)
    }
    $detail = "$($ErrorRecord.Exception.GetType().FullName): $($ErrorRecord.Exception.Message)`n" +
      "at: $($ErrorRecord.InvocationInfo.PositionMessage)`n" +
      "stack:`n$($ErrorRecord.ScriptStackTrace)"
    $inner = $ErrorRecord.Exception.InnerException
    while ($null -ne $inner) {
      $detail += "`ninner $($inner.GetType().FullName): $($inner.Message)"
      $inner = $inner.InnerException
    }
    try { $detail = Protect-QvText -Text $detail } catch { $detail = '[withheld: the message contained private-key material]' }
    $path = "$base.failure-stage-$($Stage -replace '[^A-Za-z0-9_-]', '_')-$([guid]::NewGuid().ToString('N')).log"
    $content = [Text.UTF8Encoding]::new($false).GetBytes("DIAGNOSTIC ONLY - not validation evidence. Campaign child failed at stage '$Stage'.`n$detail`n")
    $file = [IO.FileStream]::new($path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try { $file.Write($content, 0, $content.Length) } finally { $file.Dispose() }
  } catch { }
}

function Get-QvAllowlistedChildEnvironment {
  param([Parameter(Mandatory = $true)][string]$ExecutablePath)

  $environment = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::OrdinalIgnoreCase)
  if ($null -ne $script:QvBoundChildEnvironment) {
    foreach ($pair in $script:QvBoundChildEnvironment.GetEnumerator()) {
      $environment[[string]$pair.Key] = [string]$pair.Value
    }
  } else {
    foreach ($name in @('SystemRoot', 'WINDIR', 'TEMP', 'TMP')) {
      $value = [Environment]::GetEnvironmentVariable($name, 'Process')
      if (-not [string]::IsNullOrWhiteSpace($value)) { $environment[$name] = $value }
    }
    if (-not $environment.ContainsKey('SystemRoot')) {
      throw 'The QA child environment requires SystemRoot.'
    }
    $system32 = [IO.Path]::GetFullPath((Join-Path $environment['SystemRoot'] 'System32'))
    $pathEntries = [Collections.Generic.List[string]]::new()
    if ([IO.Path]::IsPathRooted($ExecutablePath)) {
      $executableDirectory = [IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($ExecutablePath))
      if (Test-Path -LiteralPath $executableDirectory -PathType Container) { $pathEntries.Add($executableDirectory) }
    }
    $pathEntries.Add($system32)
    $environment['PATH'] = @($pathEntries | Select-Object -Unique) -join [IO.Path]::PathSeparator
    $environment['TEMP'] = [IO.Path]::GetFullPath($environment['TEMP'])
    $environment['TMP'] = [IO.Path]::GetFullPath($environment['TMP'])
  }

  $systemRoot = [IO.Path]::GetFullPath([string]$environment['SystemRoot'])
  $system32 = [IO.Path]::GetFullPath((Join-Path $systemRoot 'System32'))
  $environment['SystemRoot'] = $systemRoot
  $environment['WINDIR'] = $systemRoot
  $environment['COMSPEC'] = [IO.Path]::GetFullPath((Join-Path $system32 'cmd.exe'))
  $environment['PATHEXT'] = '.COM;.EXE;.BAT;.CMD;.CPL'
  $environment['CARGO_NET_OFFLINE'] = 'true'
  $environment['npm_config_offline'] = 'true'
  $environment['npm_config_audit'] = 'false'
  $environment['npm_config_fund'] = 'false'
  $environment['npm_config_update_notifier'] = 'false'
  if (-not [string]::IsNullOrWhiteSpace($script:QvNpmUserConfigPath)) {
    $environment['npm_config_userconfig'] = $script:QvNpmUserConfigPath
  }
  if (-not [string]::IsNullOrWhiteSpace($script:QvNpmGlobalConfigPath)) {
    $environment['npm_config_globalconfig'] = $script:QvNpmGlobalConfigPath
  }
  $childHomeVariable = Get-Variable -Name QvChildHomeDirectory -Scope Script -ErrorAction SilentlyContinue
  if ($null -ne $childHomeVariable -and -not [string]::IsNullOrWhiteSpace([string]$childHomeVariable.Value)) {
    $environment['HOME'] = [string]$childHomeVariable.Value
    $environment['USERPROFILE'] = [string]$childHomeVariable.Value
  }
  $environment['CARGO_TERM_COLOR'] = 'never'
  $environment['NO_COLOR'] = '1'
  $environment['DOTNET_CLI_TELEMETRY_OPTOUT'] = '1'
  $environment['POWERSHELL_TELEMETRY_OPTOUT'] = '1'
  return $environment
}

function New-QvProcessStartInfo {
  param(
    [Parameter(Mandatory = $true)][string]$FilePath,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$WorkingDirectory
  )
  $start = [Diagnostics.ProcessStartInfo]::new()
  $start.FileName = $FilePath
  $start.WorkingDirectory = $WorkingDirectory
  $start.UseShellExecute = $false
  $start.CreateNoWindow = $true
  $start.RedirectStandardOutput = $true
  $start.RedirectStandardError = $true
  $start.StandardOutputEncoding = $script:QvUtf8NoBom
  $start.StandardErrorEncoding = $script:QvUtf8NoBom
  foreach ($argument in $Arguments) { [void]$start.ArgumentList.Add($argument) }
  $start.Environment.Clear()
  foreach ($pair in (Get-QvAllowlistedChildEnvironment -ExecutablePath $FilePath).GetEnumerator()) {
    $start.Environment[[string]$pair.Key] = [string]$pair.Value
  }
  return $start
}

function Invoke-QvBoundedProcess {
  param(
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][Diagnostics.ProcessStartInfo]$StartInfo,
    [Parameter(Mandatory = $true)][int]$TimeoutMilliseconds,
    [Parameter(Mandatory = $true)][int]$MaximumStdoutBytes,
    [Parameter(Mandatory = $true)][int]$MaximumStderrBytes,
    [ValidateRange(0, 255)][int]$ExpectedExitCode = 0
  )
  if ($TimeoutMilliseconds -lt 1 -or $TimeoutMilliseconds -gt 21600000 -or
      $MaximumStdoutBytes -lt 1 -or $MaximumStdoutBytes -gt 67108864 -or
      $MaximumStderrBytes -lt 1 -or $MaximumStderrBytes -gt 67108864) {
    throw "$Name has invalid subprocess bounds."
  }
  if (-not $StartInfo.RedirectStandardOutput -or -not $StartInfo.RedirectStandardError -or
      $StartInfo.UseShellExecute) {
    throw "$Name requires separate redirected stdout and stderr with shell execution disabled."
  }

  Initialize-QvProcessBoundaryTypes
  $process = [Diagnostics.Process]::new()
  $process.StartInfo = $StartInfo
  $stdoutMemory = [CodeHangarQvBoundedMemoryStream]::new($MaximumStdoutBytes)
  $stderrMemory = [CodeHangarQvBoundedMemoryStream]::new($MaximumStderrBytes)
  $copyCancellation = [Threading.CancellationTokenSource]::new()
  $stdoutTask = $null
  $stderrTask = $null
  $job = $null
  $started = $false
  $accepted = $false
  [byte[]]$stdoutBytes = $null
  [byte[]]$stderrBytes = $null
  $clock = [Diagnostics.Stopwatch]::StartNew()
  try {
    $job = [CodeHangarQvProcessJob]::new()
    if (-not $process.Start()) { throw "$Name could not be started." }
    $started = $true
    $job.Assign($process)
    $stdoutTask = $process.StandardOutput.BaseStream.CopyToAsync($stdoutMemory, 81920, $copyCancellation.Token)
    $stderrTask = $process.StandardError.BaseStream.CopyToAsync($stderrMemory, 81920, $copyCancellation.Token)
    $processExited = $false
    while (-not $processExited -or -not $stdoutTask.IsCompleted -or -not $stderrTask.IsCompleted) {
      if ($stdoutTask.IsFaulted) {
        throw "$Name exceeded its standard output limit of $MaximumStdoutBytes bytes; no output was accepted."
      }
      if ($stderrTask.IsFaulted) {
        throw "$Name exceeded its standard error limit of $MaximumStderrBytes bytes; no output was accepted."
      }
      if ($stdoutTask.IsCanceled -or $stderrTask.IsCanceled) {
        throw "$Name stream capture was cancelled; no output was accepted."
      }
      if ($clock.ElapsedMilliseconds -ge $TimeoutMilliseconds) {
        throw "$Name timed out after $TimeoutMilliseconds milliseconds before the process tree and redirected streams completed; no output was accepted."
      }
      $remaining = $TimeoutMilliseconds - [int]$clock.ElapsedMilliseconds
      $slice = [Math]::Max(1, [Math]::Min(50, $remaining))
      if (-not $processExited) {
        $processExited = $process.WaitForExit($slice)
      } else {
        [Threading.Thread]::Sleep($slice)
      }
    }
    if ($stdoutTask.IsFaulted) {
      throw "$Name exceeded its standard output limit of $MaximumStdoutBytes bytes; no output was accepted."
    }
    if ($stderrTask.IsFaulted) {
      throw "$Name exceeded its standard error limit of $MaximumStderrBytes bytes; no output was accepted."
    }
    if ($stdoutTask.IsCanceled -or $stderrTask.IsCanceled) {
      throw "$Name stream capture was cancelled; no output was accepted."
    }
    if ($clock.ElapsedMilliseconds -ge $TimeoutMilliseconds) {
      throw "$Name timed out after $TimeoutMilliseconds milliseconds before the process tree and redirected streams completed; no output was accepted."
    }
    [void]$stdoutTask.GetAwaiter().GetResult()
    [void]$stderrTask.GetAwaiter().GetResult()
    $stdoutBytes = $stdoutMemory.ToArray()
    $stderrBytes = $stderrMemory.ToArray()
    if ($process.ExitCode -ne $ExpectedExitCode) {
      Save-QvFailureDiagnostic -Name $Name -ExitCode ([int]$process.ExitCode) -Stdout $stdoutBytes -Stderr $stderrBytes
      $failure = [InvalidOperationException]::new("$Name failed; no output was accepted.")
      $failure.Data['CodeHangarProcessExitCode'] = [int]$process.ExitCode
      $failure.Data['CodeHangarStdoutLength'] = [int]$stdoutBytes.Length
      $failure.Data['CodeHangarStderrLength'] = [int]$stderrBytes.Length
      throw $failure
    }
    $accepted = $true
    return [pscustomobject]@{
      stdout = $stdoutBytes
      stderr = $stderrBytes
      exitCode = [int]$process.ExitCode
      elapsedMilliseconds = [long]$clock.ElapsedMilliseconds
    }
  } finally {
    $clock.Stop()
    if (-not $accepted -and $started) {
      $copyCancellation.Cancel()
      try { $process.Kill($true) } catch { }
      if ($null -ne $job) {
        try { $job.Terminate() } catch { }
        $job.Dispose()
        $job = $null
      }
      try { [void]$process.WaitForExit(5000) } catch { }
      try { $process.StandardOutput.BaseStream.Dispose() } catch { }
      try { $process.StandardError.BaseStream.Dispose() } catch { }
      $pendingCopies = @(@($stdoutTask, $stderrTask) | Where-Object { $null -ne $_ -and -not $_.IsCompleted })
      if ($pendingCopies.Count -ne 0) {
        try { [void][Threading.Tasks.Task]::WaitAll([Threading.Tasks.Task[]]$pendingCopies, 5000) } catch { }
      }
    }
    if ($null -ne $job) { $job.Dispose() }
    if (-not $accepted -and $null -ne $stdoutBytes) { [Array]::Clear($stdoutBytes, 0, $stdoutBytes.Length) }
    if (-not $accepted -and $null -ne $stderrBytes) { [Array]::Clear($stderrBytes, 0, $stderrBytes.Length) }
    foreach ($memory in @($stdoutMemory, $stderrMemory)) {
      try {
        $internalBuffer = $memory.GetBuffer()
        [Array]::Clear($internalBuffer, 0, $internalBuffer.Length)
      } catch { }
    }
    $copyCancellation.Dispose()
    $stdoutMemory.Dispose()
    $stderrMemory.Dispose()
    $process.Dispose()
  }
}

function Invoke-QvTextCommand {
  param(
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][string]$FilePath,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$WorkingDirectory,
    [Parameter(Mandatory = $true)][IO.Stream]$LogStream,
    [Parameter(Mandatory = $true)][int]$TimeoutMilliseconds,
    [Parameter(Mandatory = $true)][int]$MaximumStdoutBytes,
    [Parameter(Mandatory = $true)][int]$MaximumStderrBytes
  )
  $result = $null
  try {
    $result = Invoke-QvBoundedProcess -Name $Name `
      -StartInfo (New-QvProcessStartInfo -FilePath $FilePath -Arguments $Arguments -WorkingDirectory $WorkingDirectory) `
      -TimeoutMilliseconds $TimeoutMilliseconds -MaximumStdoutBytes $MaximumStdoutBytes `
      -MaximumStderrBytes $MaximumStderrBytes
    $stderr = $script:QvUtf8NoBom.GetString($result.stderr)
    $stdout = $script:QvUtf8NoBom.GetString($result.stdout)
    $safeStderr = Protect-QvText -Text $stderr
    $safeStdout = Protect-QvText -Text $stdout
    Write-QvStreamText -Stream $LogStream -Text "`n=== $Name ==="
    if (-not [string]::IsNullOrWhiteSpace($safeStderr)) {
      Write-QvStreamText -Stream $LogStream -Text "--- stderr ---`n$safeStderr"
    }
    Write-QvStreamText -Stream $LogStream -Text $safeStdout
    $LogStream.Flush($true)
  } finally {
    if ($null -ne $result) {
      if ($null -ne $result.stdout) { [Array]::Clear($result.stdout, 0, $result.stdout.Length) }
      if ($null -ne $result.stderr) { [Array]::Clear($result.stderr, 0, $result.stderr.Length) }
    }
  }
}

function Invoke-QvRawCommand {
  param(
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][string]$FilePath,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$WorkingDirectory,
    [Parameter(Mandatory = $true)][string]$OutputPath,
    [Parameter(Mandatory = $true)][int]$TimeoutMilliseconds,
    [Parameter(Mandatory = $true)][int]$MaximumStdoutBytes,
    [Parameter(Mandatory = $true)][int]$MaximumStderrBytes,
    [switch]$EnableNpmAudit
  )
  $pendingPath = "$OutputPath.pending-$([guid]::NewGuid().ToString('N'))"
  $stream = $null
  $result = $null
  try {
    $startInfo = New-QvProcessStartInfo -FilePath $FilePath -Arguments $Arguments -WorkingDirectory $WorkingDirectory
    if ($EnableNpmAudit) { $startInfo.Environment['npm_config_audit'] = 'true' }
    $result = Invoke-QvBoundedProcess -Name $Name -StartInfo $startInfo `
      -TimeoutMilliseconds $TimeoutMilliseconds -MaximumStdoutBytes $MaximumStdoutBytes `
      -MaximumStderrBytes $MaximumStderrBytes
    [void](Protect-QvText -Text $script:QvUtf8NoBom.GetString($result.stderr))
    $stream = Open-QvNewFileStream -Path $pendingPath
    $stream.Write($result.stdout, 0, $result.stdout.Length)
    $stream.Flush($true)
    return $pendingPath
  } catch {
    if ($null -ne $stream) {
      $stream.Dispose()
      $stream = $null
    }
    if (Test-Path -LiteralPath $pendingPath -PathType Leaf) {
      [IO.File]::Delete($pendingPath)
    }
    throw
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
    if ($null -ne $result) {
      if ($null -ne $result.stdout) { [Array]::Clear($result.stdout, 0, $result.stdout.Length) }
      if ($null -ne $result.stderr) { [Array]::Clear($result.stderr, 0, $result.stderr.Length) }
    }
  }
}

function Assert-QvBytesExcludeSensitiveMaterial {
  param(
    [Parameter(Mandatory = $true)][byte[]]$Bytes,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $text = ConvertFrom-QvStrictUtf8Bytes -Bytes $Bytes -Label $Label
  if ($text -match '(?i)-----BEGIN (?:RSA |EC |OPENSSH |ENCRYPTED )?PRIVATE KEY-----') {
    throw "$Label contains private-key PEM material."
  }
  foreach ($material in $script:QvSensitiveMaterial) {
    if ($material.value.Length -ge 6 -and $text.IndexOf($material.value, [StringComparison]::Ordinal) -ge 0) {
      throw "$Label contains inherited sensitive environment material."
    }
  }
}

function Complete-QvRawEvidence {
  param(
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][string]$PendingPath,
    [Parameter(Mandatory = $true)][string]$OutputPath,
    [Parameter(Mandatory = $true)]$Binding
  )
  [byte[]]$bytes = $null
  $moved = $false
  try {
    $pending = Get-QvStableFileEvidence -Path $PendingPath -Label "$Name pending raw evidence" -IncludeBytes -MaximumBytes 64MB
    $bytes = $pending.bytes
    Assert-QvBytesExcludeSensitiveMaterial -Bytes $bytes -Label "$Name raw evidence"
    $content = Assert-QvEvidenceContent -Name $Name -Bytes $bytes -Binding $Binding
    if (Test-Path -LiteralPath $OutputPath) { throw "$Name final evidence path already exists." }
    [IO.File]::Move($PendingPath, $OutputPath, $false)
    $moved = $true
    $final = Get-QvStableFileEvidence -Path $OutputPath -Label "$Name final raw evidence" -MaximumBytes 64MB
    if ($final.length -ne $pending.length -or $final.sha256 -cne $pending.sha256) {
      throw "$Name raw evidence changed during its no-overwrite finalization."
    }
    return [pscustomobject]@{ evidence = $final; content = $content }
  } catch {
    if ($moved -and (Test-Path -LiteralPath $OutputPath -PathType Leaf)) {
      [IO.File]::Delete($OutputPath)
    }
    if (Test-Path -LiteralPath $PendingPath -PathType Leaf) { [IO.File]::Delete($PendingPath) }
    throw
  } finally {
    if ($null -ne $bytes) { [Array]::Clear($bytes, 0, $bytes.Length) }
  }
}

function Complete-QvTextEvidence {
  param(
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][string]$PendingPath,
    [Parameter(Mandatory = $true)][string]$OutputPath,
    [Parameter(Mandatory = $true)]$Binding
  )
  [byte[]]$bytes = $null
  $moved = $false
  try {
    $pending = Get-QvStableFileEvidence -Path $PendingPath -Label "$Name pending text evidence" -IncludeBytes -MaximumBytes 64MB
    $bytes = $pending.bytes
    Assert-QvBytesExcludeSensitiveMaterial -Bytes $bytes -Label "$Name text evidence"
    $content = Assert-QvEvidenceContent -Name $Name -Bytes $bytes -Binding $Binding
    if (Test-Path -LiteralPath $OutputPath) { throw "$Name final evidence path already exists." }
    [IO.File]::Move($PendingPath, $OutputPath, $false)
    $moved = $true
    $final = Get-QvStableFileEvidence -Path $OutputPath -Label "$Name final text evidence" -MaximumBytes 64MB
    if ($final.length -ne $pending.length -or $final.sha256 -cne $pending.sha256) {
      throw "$Name text evidence changed during its no-overwrite finalization."
    }
    return [pscustomobject]@{ evidence = $final; content = $content }
  } catch {
    if ($moved -and (Test-Path -LiteralPath $OutputPath -PathType Leaf)) {
      [IO.File]::Delete($OutputPath)
    }
    if (Test-Path -LiteralPath $PendingPath -PathType Leaf) {
      [IO.File]::Delete($PendingPath)
    }
    throw
  } finally {
    if ($null -ne $bytes) { [Array]::Clear($bytes, 0, $bytes.Length) }
  }
}

function Get-QvStableFileEvidence {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$IncludeBytes,
    [long]$MaximumBytes = 0
  )
  $fullPath = [IO.Path]::GetFullPath($Path)
  Assert-FixedLocalPathChain -Path $fullPath -Label $Label -RequireExisting
  $item = Get-Item -LiteralPath $fullPath -Force
  if ($item.PSIsContainer -or (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "$Label must be one regular, non-reparse file."
  }
  $stream = $null
  try {
    $stream = [IO.FileStream]::new($fullPath, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    $length = [long]$stream.Length
    if ($length -le 0) { throw "$Label is empty." }
    if ($MaximumBytes -gt 0 -and $length -gt $MaximumBytes) {
      throw "$Label exceeds the maximum accepted size of $MaximumBytes bytes."
    }
    if ($IncludeBytes -and $length -gt [int]::MaxValue) { throw "$Label is too large to buffer." }
    [byte[]]$bytes = $null
    if ($IncludeBytes) {
      $bytes = [byte[]]::new([int]$length)
      $offset = 0
      while ($offset -lt $bytes.Length) {
        $read = $stream.Read($bytes, $offset, $bytes.Length - $offset)
        if ($read -le 0) { throw "$Label ended while it was read." }
        $offset += $read
      }
      $sha256 = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
    } else {
      $stream.Position = 0
      $sha256 = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)).ToLowerInvariant()
    }
    if ($stream.Length -ne $length) { throw "$Label changed while it was read." }
    return [pscustomobject]@{
      path = $fullPath
      length = $length
      sha256 = $sha256
      bytes = $bytes
    }
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
  }
}

function Invoke-QvGitText {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$GitExecutable,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $result = Invoke-CodeHangarGit -RepoRoot $RepoRoot -GitExecutable $GitExecutable -Arguments $Arguments
  if ($result.ExitCode -ne 0) { throw "$Label failed with exit code $($result.ExitCode)." }
  return $result.Stdout.Trim()
}

function Get-QvSourceState {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$GitExecutable,
    [Parameter(Mandatory = $true)][string]$Label
  )
  [void](Get-CodeHangarGitContext -RepoRoot $RepoRoot -GitExecutable $GitExecutable)
  $head = Invoke-QvGitText -RepoRoot $RepoRoot -GitExecutable $GitExecutable -Arguments @('rev-parse', '--verify', 'HEAD') -Label "$Label HEAD"
  $tree = Invoke-QvGitText -RepoRoot $RepoRoot -GitExecutable $GitExecutable -Arguments @('show', '-s', '--format=%T', 'HEAD') -Label "$Label tree"
  $branch = Invoke-QvGitText -RepoRoot $RepoRoot -GitExecutable $GitExecutable -Arguments @('symbolic-ref', '--quiet', '--short', 'HEAD') -Label "$Label branch"
  $status = Invoke-CodeHangarGit -RepoRoot $RepoRoot -GitExecutable $GitExecutable -Arguments @('status', '--porcelain=v1', '--untracked-files=all')
  if ($head -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
      $tree -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
      [string]::IsNullOrWhiteSpace($branch) -or $branch.Length -gt 256 -or $branch -match '[\x00-\x1f\x7f]' -or
      $status.ExitCode -ne 0 -or -not [string]::IsNullOrWhiteSpace($status.Stdout)) {
    throw "$Label requires one clean, attached Git HEAD/tree/branch with no tracked or untracked source changes."
  }
  return [pscustomobject]@{ head = $head; tree = $tree; branch = $branch }
}

function Get-QvTrackedSnapshot {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$GitExecutable
  )
  $listing = Invoke-CodeHangarGit -RepoRoot $RepoRoot -GitExecutable $GitExecutable -Arguments @('ls-files', '--cached', '-z')
  if ($listing.ExitCode -ne 0) { throw 'git ls-files failed while creating the QA validation source snapshot.' }
  $paths = @($listing.Stdout.Split([char]0, [StringSplitOptions]::RemoveEmptyEntries))
  if ($paths.Count -le 0) { throw 'The QA validation source snapshot contains no tracked files.' }
  [Array]::Sort($paths, [StringComparer]::Ordinal)
  $files = [Collections.Generic.List[object]]::new()
  foreach ($relativePath in $paths) {
    if ([IO.Path]::IsPathRooted($relativePath) -or $relativePath.Contains('\') -or
        $relativePath.Contains(':') -or $relativePath -match '[\x00-\x1f\x7f]' -or
        $relativePath -eq '..' -or $relativePath.StartsWith('../', [StringComparison]::Ordinal)) {
      throw "Tracked source has an unsafe path: '$relativePath'"
    }
    $fullPath = [IO.Path]::GetFullPath((Join-Path $RepoRoot $relativePath.Replace('/', '\')))
    if (-not (Test-CodeHangarPathInside -Parent $RepoRoot -Child $fullPath)) {
      throw "Tracked source escaped the worktree: '$relativePath'"
    }
    $evidence = Get-QvStableFileEvidence -Path $fullPath -Label "Tracked source $relativePath"
    $files.Add([pscustomobject]@{ path = $relativePath; bytes = $evidence.length; sha256 = $evidence.sha256 })
  }
  $canonical = @($files) | ConvertTo-Json -Depth 4 -Compress
  return [pscustomobject]@{
    files = @($files)
    count = $files.Count
    trackedFilesSha256 = (Get-StringSha256 -Value $canonical).ToLowerInvariant()
  }
}

function Get-QvCommittedState {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$GitExecutable,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$RequireAttachedBranch
  )
  [void](Get-CodeHangarGitContext -RepoRoot $RepoRoot -GitExecutable $GitExecutable)
  $head = Invoke-QvGitText -RepoRoot $RepoRoot -GitExecutable $GitExecutable `
    -Arguments @('rev-parse', '--verify', 'HEAD^{commit}') -Label "$Label commit"
  $tree = Invoke-QvGitText -RepoRoot $RepoRoot -GitExecutable $GitExecutable `
    -Arguments @('show', '-s', '--format=%T', $head) -Label "$Label tree"
  if ($head -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
      $tree -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$') {
    throw "$Label did not resolve exact lowercase commit and tree object IDs."
  }
  $branchResult = Invoke-CodeHangarGit -RepoRoot $RepoRoot -GitExecutable $GitExecutable `
    -Arguments @('symbolic-ref', '--quiet', '--short', 'HEAD')
  $branch = if ($branchResult.ExitCode -eq 0) { $branchResult.Stdout.Trim() } else { '' }
  if ($RequireAttachedBranch -and
      ([string]::IsNullOrWhiteSpace($branch) -or $branch.Length -gt 256 -or $branch -match '[\x00-\x1f\x7f]')) {
    throw "$Label requires one valid attached branch before its exact commit is snapshotted."
  }
  return [pscustomobject]@{ head = $head; tree = $tree; branch = $branch }
}

function Get-QvCommitBlobInventory {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$GitExecutable,
    [Parameter(Mandatory = $true)][string]$Commit,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ($Commit -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$') {
    throw "$Label requires one exact lowercase commit object ID."
  }
  $result = Invoke-CodeHangarGit -RepoRoot $RepoRoot -GitExecutable $GitExecutable -Arguments @(
    'ls-tree', '-r', '-z', '--full-tree', '-l', $Commit
  ) -TimeoutMilliseconds 120000 -MaximumStdoutBytes 67108864 -MaximumStderrBytes 1048576
  if ($result.ExitCode -ne 0) { throw "$Label commit blob inventory query failed." }

  $records = [Collections.Generic.List[object]]::new()
  $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  $objectLength = $Commit.Length
  foreach ($record in @($result.Stdout.Split([char]0, [StringSplitOptions]::RemoveEmptyEntries))) {
    if ($record -cnotmatch '^(?<mode>[0-9]{6}) (?<type>[a-z]+) (?<oid>[0-9a-f]+) +(?<size>[0-9]+)\t(?<path>.*)$') {
      throw "$Label returned a malformed commit tree record."
    }
    $mode = [string]$Matches.mode
    $type = [string]$Matches.type
    $oid = [string]$Matches.oid
    $relative = [string]$Matches.path
    [long]$length = 0
    if ($type -cne 'blob' -or $mode -notin @('100644', '100755') -or
        $oid.Length -ne $objectLength -or
        -not [long]::TryParse([string]$Matches.size, [Globalization.NumberStyles]::None,
          [Globalization.CultureInfo]::InvariantCulture, [ref]$length) -or $length -lt 0) {
      throw "$Label contains an unsupported Git entry, object ID or size."
    }
    if ([string]::IsNullOrWhiteSpace($relative) -or [IO.Path]::IsPathRooted($relative) -or
        $relative.Contains('\') -or $relative.Contains(':') -or $relative -match '[\x00-\x1f\x7f]' -or
        $relative -eq '..' -or $relative.StartsWith('../', [StringComparison]::Ordinal) -or
        -not $seen.Add($relative)) {
      throw "$Label contains an unsafe or duplicate commit path: '$relative'"
    }
    $records.Add([pscustomobject]@{
        path = $relative
        mode = $mode
        oid = $oid
        bytes = $length
      })
  }
  if ($records.Count -le 0) { throw "$Label commit blob inventory is empty." }
  # Ordinal path order, the same as packaging-common's commit inventory (which build-qa-pair
  # and build-d4-qa-set recompute), not the current culture's.
  $records.Sort([Comparison[object]]{
      param($left, $right)
      [string]::CompareOrdinal([string]$left.path, [string]$right.path)
    })
  $ordered = @($records)
  $canonical = $ordered | ConvertTo-Json -Depth 4 -Compress
  return [pscustomobject]@{
    files = $ordered
    count = [long]$ordered.Count
    objectFormat = if ($objectLength -eq 40) { 'sha1' } else { 'sha256' }
    commitBlobInventorySha256 = (Get-StringSha256 -Value $canonical).ToLowerInvariant()
  }
}

function Get-QvMaterializedBlobEvidence {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][ValidateSet('sha1', 'sha256')][string]$ObjectFormat,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $fullPath = [IO.Path]::GetFullPath($Path)
  Assert-FixedLocalPathChain -Path $fullPath -Label $Label -RequireExisting
  $item = Get-Item -LiteralPath $fullPath -Force
  if ($item.PSIsContainer -or (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "$Label must be one regular, non-reparse file."
  }
  $stream = $null
  $sha256 = $null
  $objectHash = $null
  try {
    $stream = [IO.FileStream]::new($fullPath, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    $length = [long]$stream.Length
    $sha256 = [Security.Cryptography.IncrementalHash]::CreateHash([Security.Cryptography.HashAlgorithmName]::SHA256)
    $objectAlgorithm = if ($ObjectFormat -ceq 'sha1') {
      [Security.Cryptography.HashAlgorithmName]::SHA1
    } else {
      [Security.Cryptography.HashAlgorithmName]::SHA256
    }
    $objectHash = [Security.Cryptography.IncrementalHash]::CreateHash($objectAlgorithm)
    $header = [Text.Encoding]::ASCII.GetBytes("blob $length" + [char]0)
    $objectHash.AppendData($header)
    $buffer = [byte[]]::new(1048576)
    [long]$observed = 0
    while (($read = $stream.Read($buffer, 0, $buffer.Length)) -gt 0) {
      $sha256.AppendData($buffer, 0, $read)
      $objectHash.AppendData($buffer, 0, $read)
      $observed += $read
    }
    if ($observed -ne $length -or $stream.Length -ne $length) {
      throw "$Label changed while its Git blob identity was computed."
    }
    return [pscustomobject]@{
      path = $fullPath
      length = $length
      sha256 = [Convert]::ToHexString($sha256.GetHashAndReset()).ToLowerInvariant()
      oid = [Convert]::ToHexString($objectHash.GetHashAndReset()).ToLowerInvariant()
    }
  } finally {
    if ($null -ne $objectHash) { $objectHash.Dispose() }
    if ($null -ne $sha256) { $sha256.Dispose() }
    if ($null -ne $stream) { $stream.Dispose() }
  }
}

function Get-QvSnapshotInventoryFromEntries {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][object[]]$Entries,
    [Parameter(Mandatory = $true)]$BlobInventory,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if (@($Entries).Count -ne [long]$BlobInventory.count) {
    throw "$Label archive membership differs from the exact commit blob inventory."
  }
  $blobs = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
  foreach ($blob in @($BlobInventory.files)) { $blobs.Add([string]$blob.path, $blob) }
  $files = [Collections.Generic.List[object]]::new()
  $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  # Ordinal order (not the current culture's), so the tracked-files hash is the same on every PC
  # and matches run-jev-live-smoke.ps1, which hashes the same records in the same order.
  $orderedEntries = [Collections.Generic.List[object]]::new([object[]]@($Entries))
  $orderedEntries.Sort([Comparison[object]]{
      param($left, $right)
      [string]::CompareOrdinal([string]$left.RelativePath, [string]$right.RelativePath)
    })
  foreach ($entry in $orderedEntries) {
    $relative = [string]$entry.RelativePath
    if ([string]::IsNullOrWhiteSpace($relative) -or [IO.Path]::IsPathRooted($relative) -or
        $relative.Contains('\') -or $relative.Contains(':') -or $relative -match '[\x00-\x1f\x7f]' -or
        $relative -eq '..' -or $relative.StartsWith('../', [StringComparison]::Ordinal)) {
      throw "$Label has an unsafe exact-commit archive path: '$relative'"
    }
    $path = [IO.Path]::GetFullPath((Join-Path $RepoRoot $relative.Replace('/', '\')))
    if (-not (Test-CodeHangarPathInside -Parent $RepoRoot -Child $path)) {
      throw "$Label archive path escaped its detached worktree: '$relative'"
    }
    if (-not $blobs.ContainsKey($relative) -or -not $seen.Add($relative)) {
      throw "$Label archive membership differs from the exact commit at '$relative'."
    }
    $blob = $blobs[$relative]
    $actual = Get-QvMaterializedBlobEvidence -Path $path -ObjectFormat $BlobInventory.objectFormat -Label "$Label file $relative"
    if ([long]$actual.length -ne [long]$entry.Length -or
        [long]$actual.length -ne [long]$blob.bytes -or
        [string]$actual.sha256 -cne [string]$entry.Sha256 -or
        [string]$actual.oid -cne [string]$blob.oid) {
      throw "$Label worktree bytes do not match both the archive and exact commit blob: '$relative' (length $($actual.length)/$($entry.Length)/$($blob.bytes), blob $($actual.oid)/$($blob.oid))."
    }
    $files.Add([pscustomobject]@{
        path = $relative
        mode = [string]$blob.mode
        oid = [string]$blob.oid
        bytes = [long]$actual.length
        sha256 = [string]$actual.sha256
      })
  }
  if ($files.Count -le 0 -or $seen.Count -ne $blobs.Count) {
    throw "$Label archive does not contain every exact commit blob."
  }
  # The tracked-files hash every other runner computes (build-qa-pair, run-jev-live-smoke, build-d4-qa-set):
  # path, bytes and SHA-256 in ordinal order. Modes and object ids are bound separately by
  # commitBlobInventorySha256.
  $canonical = @($files | ForEach-Object {
      [pscustomobject]@{ path = [string]$_.path; bytes = [long]$_.bytes; sha256 = [string]$_.sha256 }
    }) | ConvertTo-Json -Depth 4 -Compress
  return [pscustomobject]@{
    files = @($files)
    count = $files.Count
    trackedFilesSha256 = (Get-StringSha256 -Value $canonical).ToLowerInvariant()
    commitBlobInventorySha256 = [string]$BlobInventory.commitBlobInventorySha256
    objectFormat = [string]$BlobInventory.objectFormat
  }
}

function Assert-QvWorktreeMatchesArchiveInventory {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)]$Inventory,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $expected = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  foreach ($record in @($Inventory.files)) { [void]$expected.Add([string]$record.path) }
  [void]$expected.Add('.git')
  $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  foreach ($item in @(Get-ChildItem -LiteralPath $RepoRoot -Recurse -Force -ErrorAction Stop)) {
    if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw "$Label contains a reparse point: $($item.FullName)"
    }
    if ($item.PSIsContainer) { continue }
    $relative = [IO.Path]::GetRelativePath($RepoRoot, $item.FullName).Replace('\', '/')
    if (-not $expected.Contains($relative) -or -not $seen.Add($relative)) {
      throw "$Label contains an unbound or colliding file: $relative"
    }
  }
  if ($seen.Count -ne $expected.Count) {
    throw "$Label does not contain exactly the archive files and its Git worktree marker."
  }
}

function Convert-QvArchiveSnapshotToDetachedWorktree {
  param(
    [Parameter(Mandatory = $true)]$Snapshot,
    [Parameter(Mandatory = $true)][string]$OriginRoot,
    [Parameter(Mandatory = $true)][string]$GitExecutable,
    [Parameter(Mandatory = $true)][string]$ExpectedTree,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $runRoot = Assert-CodeHangarReleaseSnapshotRunPath -RunRoot $Snapshot.RunRoot -RequireExisting
  $worktreeRoot = [IO.Path]::GetFullPath([string]$Snapshot.RepoRoot)
  $archiveRoot = Join-Path $runRoot 'archive-materialized'
  $sourceRecords = @($Snapshot.SourceEntries | ForEach-Object {
      [pscustomobject]@{
        RelativePath = [string]$_.RelativePath
        Length = [long]$_.Length
        Sha256 = [string]$_.Sha256
      }
    })
  $registered = $false
  $markerCustody = $null
  try {
    Close-ReleaseArtifactLocks -Locks $Snapshot.SourceLocks
    $Snapshot.SourceLocks = $null
    if (Test-Path -LiteralPath $archiveRoot) { throw "$Label staging directory already exists." }
    [IO.Directory]::Move($worktreeRoot, $archiveRoot)

    $add = Invoke-CodeHangarGit -RepoRoot $OriginRoot -GitExecutable $GitExecutable `
      -Arguments @('worktree', 'add', '--detach', '--no-checkout', $worktreeRoot, [string]$Snapshot.SourceCommit) `
      -TimeoutMilliseconds 120000 -MaximumStdoutBytes 1048576 -MaximumStderrBytes 1048576
    if ($add.ExitCode -ne 0) { throw "$Label detached worktree registration failed: $($add.Stderr.Trim())" }
    $registered = $true

    foreach ($item in @(Get-ChildItem -LiteralPath $archiveRoot -Force -ErrorAction Stop)) {
      $destination = Join-Path $worktreeRoot $item.Name
      if (Test-Path -LiteralPath $destination) { throw "$Label worktree materialization collided at $($item.Name)." }
      if ($item.PSIsContainer) {
        [IO.Directory]::Move($item.FullName, $destination)
      } else {
        [IO.File]::Move($item.FullName, $destination)
      }
    }
    [IO.Directory]::Delete($archiveRoot, $false)

    $readTree = Invoke-CodeHangarGit -RepoRoot $worktreeRoot -GitExecutable $GitExecutable `
      -Arguments @('read-tree', [string]$Snapshot.SourceCommit)
    if ($readTree.ExitCode -ne 0) { throw "$Label could not bind its private index to the exact commit tree." }
    $state = Get-QvCommittedState -RepoRoot $worktreeRoot -GitExecutable $GitExecutable -Label $Label
    if ($state.head -cne [string]$Snapshot.SourceCommit -or $state.tree -cne $ExpectedTree) {
      throw "$Label resolved a different commit or tree after materialization."
    }
    $status = Invoke-CodeHangarGit -RepoRoot $worktreeRoot -GitExecutable $GitExecutable `
      -Arguments @('status', '--porcelain=v1', '--untracked-files=all')
    if ($status.ExitCode -ne 0 -or -not [string]::IsNullOrWhiteSpace($status.Stdout)) {
      throw "$Label is not a clean private worktree after archive materialization."
    }

    $blobInventory = Get-QvCommitBlobInventory -RepoRoot $OriginRoot -GitExecutable $GitExecutable -Commit ([string]$Snapshot.SourceCommit) -Label $Label
    $inventory = Get-QvSnapshotInventoryFromEntries -RepoRoot $worktreeRoot -Entries $sourceRecords -BlobInventory $blobInventory -Label $Label
    Assert-QvWorktreeMatchesArchiveInventory -RepoRoot $worktreeRoot -Inventory $inventory -Label $Label
    $mappedEntries = @($sourceRecords | ForEach-Object {
        [pscustomobject]@{
          RelativePath = [string]$_.RelativePath
          Path = [IO.Path]::GetFullPath((Join-Path $worktreeRoot ([string]$_.RelativePath).Replace('/', '\')))
          Length = [long]$_.Length
          Sha256 = [string]$_.Sha256
        }
      })
    $Snapshot.SourceEntries = $mappedEntries
    $Snapshot.RepoRoot = $worktreeRoot
    Add-Member -InputObject $Snapshot -NotePropertyName OriginRoot -NotePropertyValue ([IO.Path]::GetFullPath($OriginRoot)) -Force
    Add-Member -InputObject $Snapshot -NotePropertyName TrackedInventory -NotePropertyValue $inventory -Force
    Add-Member -InputObject $Snapshot -NotePropertyName DetachedWorktree -NotePropertyValue $true -Force
    $markerCustody = Open-CodeHangarExactFileCustody `
      -Files @([pscustomobject]@{ Name = 'git_marker'; Path = (Join-Path $worktreeRoot '.git'); Label = "$Label Git worktree marker" }) `
      -Schema 'codehangar/qa-worktree-marker/1' -Label "$Label Git worktree marker"
    Add-Member -InputObject $Snapshot -NotePropertyName GitMarkerCustody -NotePropertyValue $markerCustody -Force
    $markerCustody = $null
    return $Snapshot
  } catch {
    Close-CodeHangarExactFileCustody -Custody $markerCustody
    if ($registered) {
      try {
        [void](Invoke-CodeHangarGit -RepoRoot $OriginRoot -GitExecutable $GitExecutable `
            -Arguments @('worktree', 'remove', '--force', $worktreeRoot) `
            -TimeoutMilliseconds 120000 -MaximumStdoutBytes 1048576 -MaximumStderrBytes 1048576)
      } catch { }
    }
    throw
  }
}

function Open-QvDetachedWorktreeCustody {
  param(
    [Parameter(Mandatory = $true)][string]$WorktreeRoot,
    [Parameter(Mandatory = $true)][string]$OriginRoot,
    [Parameter(Mandatory = $true)][string]$Commit,
    [Parameter(Mandatory = $true)][string]$ExpectedTree,
    [Parameter(Mandatory = $true)][string]$GitExecutable,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $expected = $null
  $readLocks = @()
  $metadataCustody = $null
  $markerStream = $null
  try {
    $expected = New-CodeHangarReleaseSourceSnapshot `
      -SourceRepoRoot $OriginRoot -SourceCommit $Commit -GitExecutable $GitExecutable
    $inventory = Get-QvSnapshotInventoryFromEntries `
      -RepoRoot $WorktreeRoot -Entries @($expected.SourceEntries) -BlobInventory (Get-QvCommitBlobInventory -RepoRoot $OriginRoot -GitExecutable $GitExecutable -Commit $Commit -Label $Label) -Label $Label
    Assert-QvWorktreeMatchesArchiveInventory -RepoRoot $WorktreeRoot -Inventory $inventory -Label $Label
    $state = Get-QvCommittedState -RepoRoot $WorktreeRoot -GitExecutable $GitExecutable -Label $Label
    if ($state.head -cne $Commit -or $state.tree -cne $ExpectedTree) {
      throw "$Label no longer resolves the bootstrap-bound commit and tree."
    }

    $readLocks = @(Open-QvTrackedReadLocks -RepoRoot $WorktreeRoot -Snapshot $inventory)
    Assert-QvTrackedReadLocks -Snapshot $inventory -Locks $readLocks -Rehash
    $marker = Get-QvStableFileEvidence -Path (Join-Path $WorktreeRoot '.git') -Label "$Label Git marker"
    $markerStream = [IO.FileStream]::new($marker.path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    $sourceLocks = [Collections.Generic.List[IDisposable]]::new()
    foreach ($lock in $readLocks) { $sourceLocks.Add($lock.stream) }
    $sourceLocks.Add($markerStream)
    $markerStream = $null
    $mappedEntries = [Collections.Generic.List[object]]::new()
    foreach ($entry in @($expected.SourceEntries)) {
      $mappedEntries.Add([pscustomobject]@{
          RelativePath = [string]$entry.RelativePath
          Path = [IO.Path]::GetFullPath((Join-Path $WorktreeRoot ([string]$entry.RelativePath).Replace('/', '\')))
          Length = [long]$entry.Length
          Sha256 = [string]$entry.Sha256
        })
    }
    $mappedEntries.Add([pscustomobject]@{
        RelativePath = '.git'; Path = $marker.path; Length = $marker.length; Sha256 = $marker.sha256
      })

    $gitDirectory = Invoke-QvGitText -RepoRoot $WorktreeRoot -GitExecutable $GitExecutable `
      -Arguments @('rev-parse', '--absolute-git-dir') -Label "$Label private Git directory"
    $metadataFiles = @(
      [pscustomobject]@{ Name = 'head'; Path = (Join-Path $gitDirectory 'HEAD'); Label = "$Label private HEAD" },
      [pscustomobject]@{ Name = 'index'; Path = (Join-Path $gitDirectory 'index'); Label = "$Label private index" },
      [pscustomobject]@{ Name = 'commondir'; Path = (Join-Path $gitDirectory 'commondir'); Label = "$Label common-dir binding" },
      [pscustomobject]@{ Name = 'gitdir'; Path = (Join-Path $gitDirectory 'gitdir'); Label = "$Label worktree-path binding" }
    )
    $metadataCustody = Open-CodeHangarExactFileCustody `
      -Files $metadataFiles -Schema 'codehangar/qa-worktree-metadata/1' -Label "$Label Git metadata"
    $snapshot = [pscustomobject]@{
      RunRoot = [IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($WorktreeRoot))
      RepoRoot = [IO.Path]::GetFullPath($WorktreeRoot)
      SourceCommit = $Commit
      SourceTree = $expected.SourceTree
      SourceEntries = @($mappedEntries)
      SourceLocks = $sourceLocks
      DependencyCustody = $null
      DependencyLocks = $null
      DependencyTree = $null
      DependencyPaths = $null
      NpmConfigCustody = $null
      NpmUserConfig = $null
      NpmGlobalConfig = $null
      AllowedGeneratedPrefixes = @(
        '.local/packaging-generated/', '.local/packaging.lock', '.local/perf-baseline.json', 'apps/desktop/dist/', 'apps/desktop/node_modules/',
        'apps/desktop/src-tauri/binaries/', 'apps/desktop/src-tauri/gen/', 'node_modules/', 'target/'
      )
    }
    [void](Assert-CodeHangarReleaseSourceSnapshotState -Snapshot $snapshot -Label $Label)
    return [pscustomobject]@{
      Snapshot = $snapshot
      Inventory = $inventory
      ReadLocks = $readLocks
      MetadataCustody = $metadataCustody
      OriginRoot = [IO.Path]::GetFullPath($OriginRoot)
      GitExecutable = $GitExecutable
      Released = $false
      Removed = $false
    }
  } catch {
    Close-CodeHangarExactFileCustody -Custody $metadataCustody
    if ($null -ne $markerStream) { $markerStream.Dispose() }
    foreach ($lock in @($readLocks)) { if ($null -ne $lock.stream) { $lock.stream.Dispose() } }
    throw
  } finally {
    if ($null -ne $expected) { Remove-CodeHangarReleaseSourceSnapshot -Snapshot $expected }
  }
}

function Close-QvDetachedWorktreeCustody {
  param([Parameter(Mandatory = $true)]$Custody)
  if ([bool]$Custody.Released) { return }
  $snapshot = $Custody.Snapshot
  Close-CodeHangarExactFileCustody -Custody $snapshot.NpmConfigCustody
  $snapshot.NpmConfigCustody = $null
  Close-CodeHangarReleaseDependencyTreeCustody -Custody $snapshot.DependencyCustody
  $snapshot.DependencyCustody = $null
  $snapshot.DependencyLocks = $null
  Close-ReleaseArtifactLocks -Locks $snapshot.SourceLocks
  $snapshot.SourceLocks = $null
  Close-CodeHangarExactFileCustody -Custody $Custody.MetadataCustody
  $Custody.MetadataCustody = $null
  $Custody.Released = $true
}

function Remove-QvDetachedWorktreeCustody {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ([bool]$Custody.Removed) { return }
  $snapshot = $Custody.Snapshot
  Close-QvDetachedWorktreeCustody -Custody $Custody

  $worktreeRoot = [IO.Path]::GetFullPath([string]$snapshot.RepoRoot)
  if (Test-Path -LiteralPath $worktreeRoot) {
    $remove = Invoke-CodeHangarGit -RepoRoot $Custody.OriginRoot -GitExecutable $Custody.GitExecutable `
      -Arguments @('-c', 'core.longpaths=true', 'worktree', 'remove', '--force', $worktreeRoot) `
      -TimeoutMilliseconds 120000 -MaximumStdoutBytes 1048576 -MaximumStderrBytes 1048576
    if ($remove.ExitCode -ne 0 -or (Test-Path -LiteralPath $worktreeRoot)) {
      throw "$Label detached Git worktree could not be removed before receipt publication: $($remove.Stderr.Trim())"
    }
  }
  $prune = Invoke-CodeHangarGit -RepoRoot $Custody.OriginRoot -GitExecutable $Custody.GitExecutable `
    -Arguments @('worktree', 'prune', '--expire=now') `
    -TimeoutMilliseconds 120000 -MaximumStdoutBytes 1048576 -MaximumStderrBytes 1048576
  if ($prune.ExitCode -ne 0) { throw "$Label stale worktree metadata could not be pruned." }

  if (Test-Path -LiteralPath $snapshot.RunRoot -PathType Container) {
    $safeRunRoot = Assert-CodeHangarReleaseSnapshotRunPath -RunRoot $snapshot.RunRoot -RequireExisting
    Remove-Item -LiteralPath $safeRunRoot -Recurse -Force -ErrorAction Stop
  }
  if (Test-Path -LiteralPath $snapshot.RunRoot) {
    throw "$Label temporary run root still exists after cleanup."
  }
  $Custody.Removed = $true
}

function Remove-QvBootstrapWorktreeSnapshot {
  param(
    $Snapshot,
    [Parameter(Mandatory = $true)][string]$GitExecutable,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ($null -eq $Snapshot) { return }
  Close-ReleaseArtifactLocks -Locks $Snapshot.SourceLocks
  $Snapshot.SourceLocks = $null
  if ($Snapshot.PSObject.Properties.Name -contains 'GitMarkerCustody') {
    Close-CodeHangarExactFileCustody -Custody $Snapshot.GitMarkerCustody
    $Snapshot.GitMarkerCustody = $null
  }
  $worktreeRoot = [IO.Path]::GetFullPath([string]$Snapshot.RepoRoot)
  $originRoot = [IO.Path]::GetFullPath([string]$Snapshot.OriginRoot)
  if (Test-Path -LiteralPath $worktreeRoot) {
    $remove = Invoke-CodeHangarGit -RepoRoot $originRoot -GitExecutable $GitExecutable `
      -Arguments @('-c', 'core.longpaths=true', 'worktree', 'remove', '--force', $worktreeRoot) `
      -TimeoutMilliseconds 120000 -MaximumStdoutBytes 1048576 -MaximumStderrBytes 1048576
    if ($remove.ExitCode -ne 0 -or (Test-Path -LiteralPath $worktreeRoot)) {
      throw "$Label bootstrap worktree cleanup failed."
    }
  }
  $prune = Invoke-CodeHangarGit -RepoRoot $originRoot -GitExecutable $GitExecutable `
      -Arguments @('worktree', 'prune', '--expire=now') `
      -TimeoutMilliseconds 120000 -MaximumStdoutBytes 1048576 -MaximumStderrBytes 1048576
  if ($prune.ExitCode -ne 0) { throw "$Label bootstrap worktree prune failed." }
  if (Test-Path -LiteralPath $Snapshot.RunRoot -PathType Container) {
    $safeRunRoot = Assert-CodeHangarReleaseSnapshotRunPath -RunRoot $Snapshot.RunRoot -RequireExisting
    Remove-Item -LiteralPath $safeRunRoot -Recurse -Force -ErrorAction Stop
  }
  if (Test-Path -LiteralPath $Snapshot.RunRoot) {
    throw "$Label bootstrap snapshot root remains after cleanup."
  }
}

function Assert-QvBootstrapSnapshotPresence {
  param(
    [Parameter(Mandatory = $true)]$SourceSnapshot,
    [Parameter(Mandatory = $true)]$AdvisorySnapshot
  )
  foreach ($snapshot in @($SourceSnapshot, $AdvisorySnapshot)) {
    if ($null -eq $snapshot) { throw 'A bootstrap-owned snapshot is missing before parent cleanup.' }
    $runRoot = [IO.Path]::GetFullPath([string]$snapshot.RunRoot).TrimEnd([IO.Path]::DirectorySeparatorChar)
    $repoRoot = [IO.Path]::GetFullPath([string]$snapshot.RepoRoot).TrimEnd([IO.Path]::DirectorySeparatorChar)
    $runPrefix = $runRoot + [IO.Path]::DirectorySeparatorChar
    if (-not $repoRoot.StartsWith($runPrefix, [StringComparison]::OrdinalIgnoreCase) -or
        -not (Test-Path -LiteralPath $runRoot -PathType Container) -or
        -not (Test-Path -LiteralPath $repoRoot -PathType Container)) {
      throw 'A bootstrap-owned snapshot disappeared before parent cleanup.'
    }
  }
}

function Set-QvBoundChildEnvironment {
  param([Parameter(Mandatory = $true)][string[]]$TrustedPathDirectories)
  $script:QvBoundChildEnvironment = Get-CodeHangarSanitizedChildEnvironment `
    -TrustedPathDirectories $TrustedPathDirectories
}

function Invoke-QvBootstrap {
  param(
    [Parameter(Mandatory = $true)][string]$SourceOriginRoot,
    [Parameter(Mandatory = $true)][string]$ResolvedEvidenceDir,
    [Parameter(Mandatory = $true)][string]$ResolvedWebView2
  )
  $toolchainCustody = $null
  $bootstrapInputs = $null
  $sourceSnapshot = $null
  $advisorySnapshot = $null
  $receiptCustody = $null
  $childResult = $null
  $primaryStage = $null
  $cleanupFailed = $false
  $currentStage = 'bootstrap_setup'
  $sourceState = $null
  $advisoryState = $null
  $toolchain = $null
  $nonce = [guid]::NewGuid().ToString('N')
  $pendingName = ".validation-receipt.pending-$nonce"
  $pendingPath = Join-Path $ResolvedEvidenceDir $pendingName
  try {
    $toolchainCustody = Open-CodeHangarReleaseToolchainCustody -RepoRoot $SourceOriginRoot -DeferFullVerification
    $toolchain = Get-CodeHangarReleaseToolchain -RepoRoot $SourceOriginRoot
    [void](Assert-CodeHangarReleaseToolchainCustodyState `
        -Custody $toolchainCustody -Toolchain $toolchain -Label 'The QA bootstrap toolchain')
    $pwshPath = [string]$toolchainCustody.Pwsh
    $bootstrapLocalAppData = [Environment]::GetFolderPath(
      [Environment+SpecialFolder]::LocalApplicationData
    )
    if ([string]::IsNullOrWhiteSpace($bootstrapLocalAppData)) {
      throw 'The QA bootstrap could not resolve the Local Application Data known folder.'
    }
    $bootstrapLocalAppData = [IO.Path]::GetFullPath($bootstrapLocalAppData)
    Assert-FixedLocalPathChain `
      -Path $bootstrapLocalAppData -Label 'The QA bootstrap LOCALAPPDATA' -RequireExisting
    if (-not (Get-Item -LiteralPath $bootstrapLocalAppData -Force).PSIsContainer) {
      throw 'The QA bootstrap LOCALAPPDATA must be a directory.'
    }
    $bootstrapCargoAudit = Join-Path $SourceOriginRoot '.local\tools\cargo-audit\bin\cargo-audit.exe'
    $bootstrapInputs = Open-CodeHangarExactFileCustody `
      -Files @(
        [pscustomobject]@{ Name = 'cargo_audit'; Path = $bootstrapCargoAudit; Label = 'The QA bootstrap cargo-audit executable' },
        [pscustomobject]@{ Name = 'webview'; Path = $ResolvedWebView2; Label = 'The QA bootstrap WebView2 installer' }
      ) `
      -Schema 'codehangar/qa-bootstrap-inputs/2' `
      -Label 'The QA bootstrap cargo-audit and WebView2 inputs'

    $sourceState = Get-QvSourceState -RepoRoot $SourceOriginRoot -GitExecutable $toolchainCustody.Git `
      -Label 'The QA source origin'
    $advisoryOrigin = Join-Path $toolchain.CargoHome 'advisory-db'
    $advisoryState = Get-QvCommittedState -RepoRoot $advisoryOrigin -GitExecutable $toolchainCustody.Git `
      -Label 'The Cargo advisory database origin'
    if ($advisoryState.head -cnotmatch '^[0-9a-f]{40}$' -or $advisoryState.tree -cnotmatch '^[0-9a-f]{40}$') {
      throw 'The Cargo advisory database requires exact SHA-1 commit and tree IDs.'
    }

    $sourceSnapshot = New-CodeHangarReleaseSourceSnapshot `
      -SourceRepoRoot $SourceOriginRoot -SourceCommit $sourceState.head -GitExecutable $toolchainCustody.Git
    $sourceSnapshot = Convert-QvArchiveSnapshotToDetachedWorktree `
      -Snapshot $sourceSnapshot -OriginRoot $SourceOriginRoot -GitExecutable $toolchainCustody.Git `
      -ExpectedTree $sourceState.tree -Label 'The exact QA source worktree'
    $advisorySnapshot = New-CodeHangarReleaseSourceSnapshot `
      -SourceRepoRoot $advisoryOrigin -SourceCommit $advisoryState.head -GitExecutable $toolchainCustody.Git
    $advisorySnapshot = Convert-QvArchiveSnapshotToDetachedWorktree `
      -Snapshot $advisorySnapshot -OriginRoot $advisoryOrigin -GitExecutable $toolchainCustody.Git `
      -ExpectedTree $advisoryState.tree -Label 'The exact Cargo advisory worktree'

    Set-QvBoundChildEnvironment -TrustedPathDirectories @(
      [IO.Path]::GetDirectoryName($pwshPath),
      [IO.Path]::GetDirectoryName($toolchain.Cargo),
      [IO.Path]::GetDirectoryName($toolchain.Node),
      [IO.Path]::GetDirectoryName($toolchain.Git),
      [IO.Path]::GetDirectoryName($toolchain.Perl)
    )
    # The bootstrap resolved and validated these exact directories while toolchain
    # custody was active. Preserve those bindings explicitly for the exact
    # campaign child instead of asking the child to infer a conventional
    # layout from its deliberately sanitized environment.
    $script:QvBoundChildEnvironment['CARGO_HOME'] = [string]$toolchain.CargoHome
    $script:QvBoundChildEnvironment['RUSTUP_HOME'] = [string]$toolchain.RustupHome
    $script:QvBoundChildEnvironment['LOCALAPPDATA'] = $bootstrapLocalAppData
    $childScript = Join-Path $sourceSnapshot.RepoRoot 'scripts\run-qa-validation.ps1'
    $childArguments = @(
      '-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
      '-File', $childScript,
      '-EvidenceDir', $ResolvedEvidenceDir,
      '-WebView2InstallerPath', $ResolvedWebView2,
      '-InternalExactCampaign',
      '-InternalSourceOriginRoot', $SourceOriginRoot,
      '-InternalSourceCommit', $sourceState.head,
      '-InternalSourceTree', $sourceState.tree,
      '-InternalSourceBranch', $sourceState.branch,
      '-InternalAdvisoryOriginRoot', $advisoryOrigin,
      '-InternalAdvisoryCommit', $advisoryState.head,
      '-InternalAdvisoryTree', $advisoryState.tree,
      '-InternalAdvisoryWorktreeRoot', $advisorySnapshot.RepoRoot,
      '-InternalReceiptNonce', $nonce,
      '-InternalBootstrapToolchainEvidence', ($toolchain.Evidence | ConvertTo-Json -Compress)
    )
    $currentStage = 'bootstrap_child_validation'
    try {
      $childResult = Invoke-QvBoundedProcess `
        -Name 'exactCommitQaCampaign' `
        -StartInfo (New-QvProcessStartInfo -FilePath $pwshPath -Arguments $childArguments -WorkingDirectory $SourceOriginRoot) `
        -TimeoutMilliseconds 18000000 -MaximumStdoutBytes 1048576 -MaximumStderrBytes 1048576 `
        -ExpectedExitCode $script:QvChildSuccessSentinel
      if ($childResult.stdout.Length -ne 0 -or $childResult.stderr.Length -ne 0) {
        throw 'The exact campaign success sentinel carried forbidden output.'
      }
      $receiptCustody = Open-QvReceiptCommitCustody `
        -EvidenceDir $ResolvedEvidenceDir -PendingPath $pendingPath `
        -ExpectedSourceHead $sourceState.head -ExpectedSourceTree $sourceState.tree
    } catch {
      $failure = Get-QvProcessFailureData -ErrorRecord $_
      if ($null -ne $failure -and $failure.stdoutLength -eq 0 -and $failure.stderrLength -eq 0) {
        $primaryStage = Get-QvChildFailureStage -ExitCode $failure.exitCode
      } else {
        $primaryStage = 'child_protocol'
      }
    } finally {
      if ($null -ne $childResult) {
        if ($null -ne $childResult.stdout) { [Array]::Clear($childResult.stdout, 0, $childResult.stdout.Length) }
        if ($null -ne $childResult.stderr) { [Array]::Clear($childResult.stderr, 0, $childResult.stderr.Length) }
        $childResult = $null
      }
    }
  } catch {
    if ($null -eq $primaryStage) { $primaryStage = $currentStage }
  }

  if ($null -eq $primaryStage -and $null -ne $receiptCustody) {
    $currentStage = 'bootstrap_child_validation'
    try {
      Assert-QvBootstrapSnapshotPresence `
        -SourceSnapshot $sourceSnapshot -AdvisorySnapshot $advisorySnapshot
      foreach ($item in @(
          [pscustomobject]@{ Snapshot = $sourceSnapshot; Label = 'The exact QA source worktree' },
          [pscustomobject]@{ Snapshot = $advisorySnapshot; Label = 'The exact Cargo advisory worktree' }
        )) {
        [void](Assert-CodeHangarReleaseSourceSnapshotState -Snapshot $item.Snapshot -Label $item.Label)
      }
    } catch {
      $primaryStage = $currentStage
    }
  }

  foreach ($item in @(
      [pscustomobject]@{ Snapshot = $advisorySnapshot; Label = 'Cargo advisory' },
      [pscustomobject]@{ Snapshot = $sourceSnapshot; Label = 'QA source' }
    )) {
    if ($null -eq $item.Snapshot -or $null -eq $toolchainCustody) { continue }
    try { Remove-QvBootstrapWorktreeSnapshot -Snapshot $item.Snapshot -GitExecutable $toolchainCustody.Git -Label $item.Label }
    catch { $cleanupFailed = $true }
  }
  $script:QvBoundChildEnvironment = $null

  if ($null -eq $primaryStage -and $null -eq $receiptCustody) {
    $primaryStage = 'bootstrap_child_validation'
  }
  if ($null -ne $primaryStage -or $cleanupFailed) {
    if ($null -eq $primaryStage) { $primaryStage = 'bootstrap_cleanup' }
    try { Close-QvReceiptCommitCustody -Custody $receiptCustody -RemovePending } catch { $cleanupFailed = $true }
    try { Close-CodeHangarExactFileCustody -Custody $bootstrapInputs } catch { $cleanupFailed = $true }
    try { Close-CodeHangarReleaseToolchainCustody -Custody $toolchainCustody } catch { $cleanupFailed = $true }
    throw (Get-QvBootstrapFailureMessage -Stage $primaryStage -CleanupFailed:$cleanupFailed)
  }

  $currentStage = 'bootstrap_revalidation'
  try {
    if ((Test-Path -LiteralPath $sourceSnapshot.RepoRoot) -or
        (Test-Path -LiteralPath $sourceSnapshot.RunRoot) -or
        (Test-Path -LiteralPath $advisorySnapshot.RepoRoot) -or
        (Test-Path -LiteralPath $advisorySnapshot.RunRoot)) {
      throw 'A bootstrap snapshot remains before receipt commit.'
    }
    $finalSourceState = Get-QvSourceState -RepoRoot $SourceOriginRoot -GitExecutable $toolchainCustody.Git `
      -Label 'The final QA source origin'
    $finalAdvisoryState = Get-QvCommittedState -RepoRoot $advisoryOrigin -GitExecutable $toolchainCustody.Git `
      -Label 'The final Cargo advisory database origin'
    if ($finalSourceState.head -cne $sourceState.head -or
        $finalSourceState.tree -cne $sourceState.tree -or
        $finalSourceState.branch -cne $sourceState.branch -or
        $finalAdvisoryState.head -cne $advisoryState.head -or
        $finalAdvisoryState.tree -cne $advisoryState.tree) {
      throw 'The source or advisory identity changed before receipt commit.'
    }
    [void](Assert-CodeHangarReleaseToolchainCustodyState `
        -Custody $toolchainCustody -Toolchain $toolchain -Label 'The final QA bootstrap toolchain')
    [void](Assert-CodeHangarExactFileCustodyState `
        -Custody $bootstrapInputs -Label 'The final QA bootstrap cargo-audit and WebView2 inputs')
    $finalToolBinding = Get-QvToolBinding `
      -RepoRoot $SourceOriginRoot -ToolRoot $SourceOriginRoot -WebViewPath $ResolvedWebView2
    $receiptBindings = $receiptCustody.Receipt.companion_bindings
    foreach ($name in @(
        'pwshSha256', 'npmCliSha256', 'cargoAuditExecutableSha256',
        'webView2InstallerSha256'
      )) {
      if ([string]$receiptBindings.$name -cne [string]$finalToolBinding.$name) {
        throw 'A receipt-bound tool or input changed before commit.'
      }
    }
    # The receipt carries the normal-environment contract the next runners recompute.
    if ([string]$receiptBindings.toolchainContractSha256 -cne [string]$finalToolBinding.toolchainContractSha256) {
      throw 'The receipt toolchain contract differs from the bootstrap environment.'
    }
    if ([string]$receiptBindings.runtimeClosureSha256 -cne
          [string]$toolchainCustody.RuntimeClosure.ContractSha256 -or
        [long]$receiptBindings.runtimeClosureFileCount -ne
          [long]$toolchainCustody.RuntimeClosure.Count -or
        [string]$receiptBindings.npmRuntimeClosureSha256 -cne
          [string]$toolchainCustody.RuntimeClosure.NpmContractSha256 -or
        [long]$receiptBindings.npmRuntimeFileCount -ne
          [long]$toolchainCustody.RuntimeClosure.NpmFileCount) {
      throw 'A receipt-bound runtime closure changed before commit.'
    }
    if ([string]$receiptCustody.Receipt.sourceHead -cne $sourceState.head -or
        [string]$receiptCustody.Receipt.sourceTree -cne $sourceState.tree -or
        [string]$receiptBindings.sourceBranch -cne $sourceState.branch -or
        [string]$receiptBindings.cargoAdvisoryDbHead -cne $advisoryState.head -or
        [string]$receiptBindings.cargoAdvisoryDbTree -cne $advisoryState.tree) {
      throw 'The pending receipt does not match the final source identities.'
    }
    Assert-QvReceiptCommitCustodyState -Custody $receiptCustody
  } catch {
    $primaryStage = $currentStage
  }
  if ($null -ne $primaryStage) {
    try { Close-QvReceiptCommitCustody -Custody $receiptCustody -RemovePending } catch { $cleanupFailed = $true }
    try { Close-CodeHangarExactFileCustody -Custody $bootstrapInputs } catch { $cleanupFailed = $true }
    try { Close-CodeHangarReleaseToolchainCustody -Custody $toolchainCustody } catch { $cleanupFailed = $true }
    throw (Get-QvBootstrapFailureMessage -Stage $primaryStage -CleanupFailed:$cleanupFailed)
  }

  $receiptPath = Join-Path $ResolvedEvidenceDir 'validation-receipt.json'
  try {
    Commit-QvPendingReceipt -Custody $receiptCustody -FinalPath $receiptPath
  } catch {
    try { Close-QvReceiptCommitCustody -Custody $receiptCustody -RemovePending } catch { $cleanupFailed = $true }
    try { Close-CodeHangarExactFileCustody -Custody $bootstrapInputs } catch { $cleanupFailed = $true }
    try { Close-CodeHangarReleaseToolchainCustody -Custody $toolchainCustody } catch { $cleanupFailed = $true }
    throw (Get-QvBootstrapFailureMessage -Stage 'bootstrap_commit' -CleanupFailed:$cleanupFailed)
  }

  # The no-overwrite move above is the irreversible PASS commit. Everything
  # after it is best effort and cannot turn the published receipt into failure.
  try { Close-QvReceiptCommitCustody -Custody $receiptCustody } catch { }
  try { Close-CodeHangarExactFileCustody -Custody $bootstrapInputs } catch { }
  try { Close-CodeHangarReleaseToolchainCustody -Custody $toolchainCustody } catch { }
  try {
    $successText = [ordered]@{
      schema = 'codehangar/qa-validation-run/2'
      evidenceDirectory = $ResolvedEvidenceDir
      receipt = $receiptPath
      receiptSha256 = [string]$receiptCustody.PendingSha256
      sourceHead = $sourceState.head
      sourceTree = $sourceState.tree
      sourceBranch = $sourceState.branch
      trackedFileCount = [long]$receiptCustody.Receipt.companion_bindings.trackedFileCount
      trackedFilesSha256 = [string]$receiptCustody.Receipt.companion_bindings.trackedFilesSha256
    } | ConvertTo-Json -Compress
    [Console]::Out.WriteLine($successText)
  } catch { }
}
function Get-QvAdvisoryDbState {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$GitExecutable,
    [Parameter(Mandatory = $true)][string]$Label
  )
  [void](Get-CodeHangarGitContext -RepoRoot $Path -GitExecutable $GitExecutable)
  $head = Invoke-QvGitText -RepoRoot $Path -GitExecutable $GitExecutable -Arguments @('rev-parse', '--verify', 'HEAD') -Label "$Label HEAD"
  $tree = Invoke-QvGitText -RepoRoot $Path -GitExecutable $GitExecutable -Arguments @('show', '-s', '--format=%T', 'HEAD') -Label "$Label tree"
  $status = Invoke-CodeHangarGit -RepoRoot $Path -GitExecutable $GitExecutable -Arguments @('status', '--porcelain=v1', '--untracked-files=all')
  if ($head -cnotmatch '^[0-9a-f]{40}$' -or $tree -cnotmatch '^[0-9a-f]{40}$' -or
      $status.ExitCode -ne 0 -or -not [string]::IsNullOrWhiteSpace($status.Stdout)) {
    throw "$Label must be one clean local Git advisory database with exact HEAD and tree."
  }
  return [pscustomobject]@{ head = $head; tree = $tree }
}

function Open-QvTrackedReadLocks {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)]$Snapshot
  )
  $locks = [Collections.Generic.List[object]]::new()
  try {
    foreach ($record in @($Snapshot.files)) {
      $path = [IO.Path]::GetFullPath((Join-Path $RepoRoot ([string]$record.path).Replace('/', '\')))
      Assert-FixedLocalPathChain -Path $path -Label "Tracked read lock $($record.path)" -RequireExisting
      $stream = [IO.FileStream]::new($path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
      try {
        $length = [long]$stream.Length
        $stream.Position = 0
        $sha = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)).ToLowerInvariant()
        if ($length -ne [long]$record.bytes -or $sha -cne [string]$record.sha256) {
          throw "Tracked source changed before its campaign read lock was acquired: '$($record.path)'"
        }
        $locks.Add([pscustomobject]@{ path = $record.path; stream = $stream; bytes = $length; sha256 = $sha })
        $stream = $null
      } finally {
        if ($null -ne $stream) { $stream.Dispose() }
      }
    }
    if ($locks.Count -ne $Snapshot.count) { throw 'The tracked source read-lock set is incomplete.' }
    return @($locks)
  } catch {
    foreach ($lock in $locks) { $lock.stream.Dispose() }
    throw
  }
}

function Assert-QvTrackedReadLocks {
  param(
    [Parameter(Mandatory = $true)]$Snapshot,
    [Parameter(Mandatory = $true)][object[]]$Locks,
    [switch]$Rehash
  )
  if ($Locks.Count -ne $Snapshot.count -or $Locks.Count -le 0) {
    throw 'The tracked source read-lock set is incomplete during the QA validation campaign.'
  }
  if ($Rehash) {
    for ($index = 0; $index -lt $Locks.Count; $index++) {
      $lock = $Locks[$index]
      $record = $Snapshot.files[$index]
      if ([string]$lock.path -cne [string]$record.path -or $lock.stream.Length -ne [long]$record.bytes) {
        throw 'A tracked source read lock no longer matches the source snapshot.'
      }
      $lock.stream.Position = 0
      $sha = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($lock.stream)).ToLowerInvariant()
      if ($sha -cne [string]$record.sha256) { throw "Tracked source bytes changed during validation: '$($record.path)'" }
    }
  }
}

function Get-QvToolBinding {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$WebViewPath,
    [string]$ToolRoot = $RepoRoot
  )
  $release = Get-CodeHangarReleaseToolchain -RepoRoot $RepoRoot
  $pwsh = Resolve-CodeHangarReleaseExecutable -Name 'pwsh' -RepoRoot $RepoRoot -RequireAuthenticode
  $npmCli = [string]$release.NpmCli
  Assert-FixedLocalPathChain -Path $npmCli -Label 'The npm CLI entry point' -RequireExisting
  $resolvedToolRoot = [IO.Path]::GetFullPath($ToolRoot)
  $cargoAudit = Join-Path $resolvedToolRoot '.local\tools\cargo-audit\bin\cargo-audit.exe'
  $cargoAuditOutside = -not $resolvedToolRoot.Equals([IO.Path]::GetFullPath($RepoRoot), [StringComparison]::OrdinalIgnoreCase)
  Assert-FixedLocalPathChain -Path $cargoAudit -Label 'The pinned cargo-audit executable' -RequireExisting
  foreach ($spec in @(
      [pscustomobject]@{ path = $npmCli; label = 'The npm CLI entry point'; outside = $true },
      [pscustomobject]@{ path = $cargoAudit; label = 'The pinned cargo-audit executable'; outside = $cargoAuditOutside },
      [pscustomobject]@{ path = $WebViewPath; label = 'The pinned WebView2 installer'; outside = $true }
    )) {
    $item = Get-Item -LiteralPath $spec.path -Force
    if ($item.PSIsContainer -or (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) -or $item.Length -le 0) {
      throw "$($spec.label) must be one nonempty regular file."
    }
    if ($spec.outside -and (Test-CodeHangarPathInside -Parent $RepoRoot -Child $spec.path)) {
      throw "$($spec.label) must resolve outside the source worktree."
    }
  }
  return [pscustomobject]@{
    release = $release
    pwsh = $pwsh
    npmCli = [IO.Path]::GetFullPath($npmCli)
    cargoAudit = [IO.Path]::GetFullPath($cargoAudit)
    toolchainContractSha256 = [string]$release.Evidence.contract_sha256
    pwshSha256 = (Get-FileHash -LiteralPath $pwsh -Algorithm SHA256).Hash.ToLowerInvariant()
    npmCliSha256 = (Get-FileHash -LiteralPath $npmCli -Algorithm SHA256).Hash.ToLowerInvariant()
    cargoAuditExecutableSha256 = (Get-FileHash -LiteralPath $cargoAudit -Algorithm SHA256).Hash.ToLowerInvariant()
    webView2InstallerSha256 = (Get-FileHash -LiteralPath $WebViewPath -Algorithm SHA256).Hash.ToLowerInvariant()
  }
}

# The receipt's toolchainContractSha256 is the contract of the normal environment the
# bootstrap ran in, which build-qa-pair and build-d4-qa-set recompute in that same kind of
# environment. The child's own contract also hashes its deliberately sanitized PATH,
# isolated CARGO_HOME and build-input custody, so it can never match theirs. The child
# accepts the bootstrap's contract only when it re-derives to the same hash and names the
# very same cargo, rustc, Node.js, npm and Git files and versions the child itself uses.
function Get-QvBootstrapToolchainContract {
  param(
    [Parameter(Mandatory = $true)][string]$EvidenceJson,
    [Parameter(Mandatory = $true)]$ChildEvidence
  )
  $outer = $EvidenceJson | ConvertFrom-Json -ErrorAction Stop
  $bodyNames = @(
    'schema', 'cargo_sha256', 'cargo_version_sha256', 'rustc_sha256', 'rustc_version_sha256',
    'node_sha256', 'node_version', 'npm_cli_sha256', 'npm_version', 'git_sha256', 'git_version',
    'cargo_config', 'build_environment_sha256'
  )
  $names = @($outer.PSObject.Properties.Name)
  if (($names -join ',') -cne (($bodyNames + 'contract_sha256') -join ',')) {
    throw 'The bootstrap toolchain evidence has an unexpected shape.'
  }
  $body = [ordered]@{}
  foreach ($name in $bodyNames) { $body[$name] = [string]$outer.$name }
  $derived = (Get-StringSha256 -Value ($body | ConvertTo-Json -Compress)).ToLowerInvariant()
  if ($derived -cne [string]$outer.contract_sha256 -or $derived -cnotmatch '^[0-9a-f]{64}$') {
    throw 'The bootstrap toolchain evidence does not re-derive its contract.'
  }
  foreach ($name in @(
      'schema', 'cargo_sha256', 'cargo_version_sha256', 'rustc_sha256', 'rustc_version_sha256',
      'node_sha256', 'node_version', 'npm_cli_sha256', 'npm_version', 'git_sha256', 'git_version',
      'cargo_config'
    )) {
    if ([string]$outer.$name -cne [string]$ChildEvidence.$name) {
      throw "The QA child toolchain differs from the bootstrap toolchain: $name."
    }
  }
  return $derived
}

function Assert-QvToolBinding {
  param(
    [Parameter(Mandatory = $true)]$Expected,
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$WebViewPath
  )
  $actual = Get-QvToolBinding -RepoRoot $RepoRoot -WebViewPath $WebViewPath
  foreach ($name in @('toolchainContractSha256', 'pwshSha256', 'npmCliSha256', 'cargoAuditExecutableSha256', 'webView2InstallerSha256')) {
    if ([string]$actual.$name -cne [string]$Expected.$name) { throw "QA validation tool/input drift: $name changed." }
  }
  foreach ($name in @('pwsh', 'npmCli', 'cargoAudit')) {
    if (-not ([string]$actual.$name).Equals([string]$Expected.$name, [StringComparison]::OrdinalIgnoreCase)) {
      throw "QA validation executable resolution drifted: $name changed."
    }
  }
}

function Assert-QvCampaignInvariant {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)]$InitialState,
    [Parameter(Mandatory = $true)]$InitialToolBinding,
    [Parameter(Mandatory = $true)]$Snapshot,
    [Parameter(Mandatory = $true)][object[]]$ReadLocks,
    [Parameter(Mandatory = $true)][string]$WebViewPath,
    [switch]$RehashTracked
  )
  Assert-QvTrackedReadLocks -Snapshot $Snapshot -Locks $ReadLocks -Rehash:$RehashTracked
  $current = Get-QvSourceState -RepoRoot $RepoRoot -GitExecutable $InitialToolBinding.release.Git -Label 'QA validation campaign source'
  if ($current.head -cne $InitialState.head -or $current.tree -cne $InitialState.tree -or $current.branch -cne $InitialState.branch) {
    throw 'The Git HEAD, tree or branch changed during the QA validation campaign.'
  }
  Assert-QvToolBinding -Expected $InitialToolBinding -RepoRoot $RepoRoot -WebViewPath $WebViewPath
}

function Assert-QvExactCampaignCustody {
  param(
    [Parameter(Mandatory = $true)]$SourceCustody,
    [Parameter(Mandatory = $true)]$AdvisoryCustody,
    [Parameter(Mandatory = $true)]$ToolchainCustody,
    [Parameter(Mandatory = $true)]$Toolchain,
    [Parameter(Mandatory = $true)]$ExtraToolCustody,
    [Parameter(Mandatory = $true)]$BuildInputCustody,
    [switch]$RehashSource
  )
  Assert-QvTrackedReadLocks -Snapshot $SourceCustody.Inventory -Locks $SourceCustody.ReadLocks -Rehash:$RehashSource
  Assert-QvTrackedReadLocks -Snapshot $AdvisoryCustody.Inventory -Locks $AdvisoryCustody.ReadLocks -Rehash:$RehashSource
  [void](Assert-CodeHangarReleaseSourceSnapshotState `
      -Snapshot $SourceCustody.Snapshot -SkipDependencyRehash -Label 'The exact QA source worktree')
  [void](Assert-CodeHangarReleaseSourceSnapshotState `
      -Snapshot $AdvisoryCustody.Snapshot -Label 'The exact Cargo advisory worktree')
  [void](Assert-CodeHangarExactFileCustodyState `
      -Custody $SourceCustody.MetadataCustody -Label 'The exact QA source Git metadata')
  [void](Assert-CodeHangarExactFileCustodyState `
      -Custody $AdvisoryCustody.MetadataCustody -Label 'The exact Cargo advisory Git metadata')
  [void](Assert-CodeHangarReleaseToolchainCustodyState `
      -Custody $ToolchainCustody -Toolchain $Toolchain -SkipRuntimeClosureRehash -Label 'The exact QA release toolchain')
  [void](Assert-CodeHangarExactFileCustodyState `
      -Custody $ExtraToolCustody -Label 'The exact QA cargo-audit and WebView2 inputs')
  [void](Assert-CodeHangarReleaseBuildInputCustodyState `
      -Custody $BuildInputCustody -Label 'The exact QA dependency and native build inputs')
  $sourceState = Get-QvCommittedState `
    -RepoRoot $SourceCustody.Snapshot.RepoRoot -GitExecutable $ToolchainCustody.Git -Label 'The exact QA source worktree'
  $advisoryState = Get-QvCommittedState `
    -RepoRoot $AdvisoryCustody.Snapshot.RepoRoot -GitExecutable $ToolchainCustody.Git -Label 'The exact Cargo advisory worktree'
  if ($sourceState.head -cne [string]$SourceCustody.Snapshot.SourceCommit -or
      $advisoryState.head -cne [string]$AdvisoryCustody.Snapshot.SourceCommit) {
    throw 'A detached campaign worktree changed commit identity while under custody.'
  }
}

function Assert-QvFreshGeneratedOutputs {
  param([Parameter(Mandatory = $true)][string]$RepoRoot)
  foreach ($relative in @('node_modules', 'apps\desktop\node_modules', 'apps\desktop\dist', 'target')) {
    if (Test-Path -LiteralPath (Join-Path $RepoRoot $relative)) {
      throw "The exact QA source worktree contains reusable output before materialization: $relative"
    }
  }
}

function Remove-QvGeneratedDirectory {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][ValidateSet('apps\desktop\dist')][string]$RelativePath
  )
  $root = [IO.Path]::GetFullPath($RepoRoot).TrimEnd([IO.Path]::DirectorySeparatorChar)
  $path = [IO.Path]::GetFullPath((Join-Path $root $RelativePath))
  if (-not (Test-CodeHangarPathInside -Parent $root -Child $path) -or $path.Equals($root, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Refusing to remove a generated directory outside the exact QA worktree.'
  }
  if (-not (Test-Path -LiteralPath $path)) { return }
  Assert-FixedLocalPathChain -Path $path -Label 'The generated Connector frontend output' -RequireExisting
  foreach ($item in @(Get-ChildItem -LiteralPath $path -Recurse -Force -ErrorAction Stop)) {
    if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw 'Refusing to remove generated output containing a reparse point.'
    }
  }
  Remove-Item -LiteralPath $path -Recurse -Force -ErrorAction Stop
  if (Test-Path -LiteralPath $path) { throw 'The stale frontend output was not removed.' }
}

function New-QvTemporaryNpmConfig {
  param([Parameter(Mandatory = $true)][string]$Label)
  $tempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
  Assert-FixedLocalPathChain -Path $tempRoot -Label 'The QA validation temporary directory' -RequireExisting
  $path = Join-Path $tempRoot ("codehangar-qa-validation-{0}-{1}.npmrc" -f $Label, [guid]::NewGuid().ToString('N'))
  $stream = [IO.FileStream]::new($path, [IO.FileMode]::CreateNew, [IO.FileAccess]::ReadWrite, [IO.FileShare]::Read)
  try {
    $bytes = $script:QvUtf8NoBom.GetBytes("# intentionally empty QA validation npm config`n")
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Flush($true)
    return [pscustomobject]@{ path = $path; stream = $stream }
  } catch {
    $stream.Dispose()
    if (Test-Path -LiteralPath $path -PathType Leaf) { [IO.File]::Delete($path) }
    throw
  }
}

function Remove-QvTemporaryNpmConfig {
  param([Parameter(Mandatory = $true)]$Config)
  $path = [IO.Path]::GetFullPath([string]$Config.path)
  $tempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd([IO.Path]::DirectorySeparatorChar)
  if (-not ([IO.Path]::GetDirectoryName($path)).Equals($tempRoot, [StringComparison]::OrdinalIgnoreCase) -or
      [IO.Path]::GetFileName($path) -cnotmatch '^codehangar-qa-validation-(?:user|global)-[0-9a-f]{32}\.npmrc$') {
    throw 'Refusing to remove a temporary npm config outside the exact QA validation namespace.'
  }
  if ($null -ne $Config.stream) { $Config.stream.Dispose() }
  if (Test-Path -LiteralPath $path -PathType Leaf) { [IO.File]::Delete($path) }
  if (Test-Path -LiteralPath $path) { throw 'A temporary QA validation npm config could not be removed.' }
}

function Write-QvBindingHeader {
  param(
    [Parameter(Mandatory = $true)][IO.Stream]$Stream,
    [Parameter(Mandatory = $true)]$Binding
  )
  Write-QvStreamText -Stream $Stream -Text ((@(
        "Code Hangar canonical QA validation campaign",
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
      )) -join "`n")
  $Stream.Flush($true)
}

function Invoke-QvStructuralSelfTest {
  $source = [IO.File]::ReadAllText($PSCommandPath)
  $tokens = $null
  $errors = $null
  $ast = [Management.Automation.Language.Parser]::ParseInput($source, [ref]$tokens, [ref]$errors)
  if ($errors.Count -ne 0) { throw "run-qa-validation.ps1 has $($errors.Count) parse error(s)." }
  $selfDefinitions = @($ast.FindAll({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -ceq 'Invoke-QvStructuralSelfTest'
      }, $false))
  if ($selfDefinitions.Count -ne 1) { throw 'The QA validation structural self-test boundary is ambiguous.' }
  $extent = $selfDefinitions[0].Extent
  $implementation = $source.Remove($extent.StartOffset, $extent.EndOffset - $extent.StartOffset)
  $stageMappings = @(
    [pscustomobject]@{ stage = 'setup'; code = 71; failure = 'child_setup' },
    [pscustomobject]@{ stage = 'custody'; code = 72; failure = 'child_custody' },
    [pscustomobject]@{ stage = 'local_ci'; code = 73; failure = 'child_local_ci' },
    [pscustomobject]@{ stage = 'connector_build'; code = 74; failure = 'child_connector_build' },
    [pscustomobject]@{ stage = 'npm_audit'; code = 75; failure = 'child_npm_audit' },
    [pscustomobject]@{ stage = 'cargo_audit'; code = 76; failure = 'child_cargo_audit' },
    [pscustomobject]@{ stage = 'receipt_prepare'; code = 77; failure = 'child_receipt_prepare' },
    [pscustomobject]@{ stage = 'cleanup'; code = 78; failure = 'child_cleanup' },
    [pscustomobject]@{ stage = 'toolchain_custody'; code = 80; failure = 'child_toolchain_custody' },
    [pscustomobject]@{ stage = 'source_snapshot_custody'; code = 81; failure = 'child_source_snapshot_custody' },
    [pscustomobject]@{ stage = 'dependency_materialization'; code = 82; failure = 'child_dependency_materialization' },
    [pscustomobject]@{ stage = 'build_input_custody'; code = 83; failure = 'child_build_input_custody' },
    [pscustomobject]@{ stage = 'custody_finalize'; code = 84; failure = 'child_custody_finalize' },
    [pscustomobject]@{ stage = 'local_ci_preflight'; code = 85; failure = 'child_local_ci_preflight' },
    [pscustomobject]@{ stage = 'local_ci_measure'; code = 86; failure = 'child_local_ci_measure' },
    [pscustomobject]@{ stage = 'local_ci_measure_custody'; code = 87; failure = 'child_local_ci_measure_custody' },
    [pscustomobject]@{ stage = 'local_ci_perf'; code = 88; failure = 'child_local_ci_perf' },
    [pscustomobject]@{ stage = 'local_ci_perf_custody'; code = 89; failure = 'child_local_ci_perf_custody' },
    [pscustomobject]@{ stage = 'local_ci_preflight_custody'; code = 90; failure = 'child_local_ci_preflight_custody' }
  )
  $stageCodes = [Collections.Generic.HashSet[int]]::new()
  foreach ($mapping in $stageMappings) {
    if (-not $stageCodes.Add([int]$mapping.code) -or
        [int]$mapping.code -eq $script:QvChildSuccessSentinel -or
        (Get-QvChildStageExitCode -Stage $mapping.stage) -ne [int]$mapping.code -or
        (Get-QvChildFailureStage -ExitCode ([int]$mapping.code)) -cne [string]$mapping.failure -or
        (Get-QvBootstrapFailureMessage -Stage $mapping.failure) -cne
          "QA validation failed at fixed stage '$($mapping.failure)'.") {
      throw "The fixed child stage mapping for '$($mapping.stage)' is invalid."
    }
  }
  if ((Get-QvChildStageExitCode -Stage 'unknown-stage') -ne 70 -or
      (Get-QvChildFailureStage -ExitCode 70) -cne 'child_protocol' -or
      (Get-QvBootstrapFailureMessage -Stage 'untrusted-stage') -cne
        "QA validation failed at fixed stage 'child_protocol'.") {
    throw 'The unknown child stage did not fail closed to the protocol stage.'
  }
  $required = @(
    'Invoke-QvBootstrap',
    '$sourceState = Get-QvSourceState',
    'Convert-QvArchiveSnapshotToDetachedWorktree',
    'Get-QvCommitBlobInventory',
    "'ls-tree', '-r', '-z', '--full-tree', '-l'",
    'Get-QvMaterializedBlobEvidence',
    '"blob $length" + [char]0',
    'Open-QvDetachedWorktreeCustody',
    'Open-QvTrackedReadLocks',
    'Assert-QvTrackedReadLocks',
    '$toolchainCustody.RuntimeClosure',
    'runtime_closure_file_count',
    'npm_runtime_file_count',
    'Initialize-CodeHangarReleaseSourceDependencies',
    'Initialize-CodeHangarReleaseBuildInputCustody',
    '-ToolchainCustody $toolchainCustody',
    'Assert-QvExactCampaignCustody',
    'Close-QvDetachedWorktreeCustody',
    'Assert-QvBootstrapSnapshotPresence',
    'Remove-QvBootstrapWorktreeSnapshot',
    'New-QvEvidenceDirectory',
    '[IO.FileMode]::CreateNew',
    '[IO.FileShare]::None',
    '[IO.FileShare]::Read',
    'ProcessStartInfo',
    'ArgumentList.Add',
    'JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE',
    'AssignProcessToJobObject',
    '$process.Kill($true)',
    'CopyToAsync',
    'before the process tree and redirected streams completed',
    "`$script:QvChildFailureStage = 'local_ci_preflight'",
    "-Name 'localPreflight'",
    "`$script:QvChildFailureStage = 'local_ci_measure'",
    "-Name 'agentAutomationMeasure'",
    "`$script:QvChildFailureStage = 'local_ci_perf'",
    "-Name 'agentAutomationPerfGate'",
    "-Name 'connectorBuild'",
    "-Name 'npmAuditVulnerabilities'",
    "-Name 'cargoAuditVulnerabilities'",
    "'--offline'",
    "'--no-fetch'",
    'Complete-QvRawEvidence',
    'Complete-QvTextEvidence',
    '[IO.File]::Delete($localPendingPath)',
    'Assert-QvEvidenceContent',
    'cargoAdvisoryDbTrackedFilesSha256',
    'cargoAdvisoryDbCommitBlobInventorySha256',
    'cargoAdvisoryDbReadLocksHeldThroughout',
    'cargoAuditReportedDbCommit',
    "toolTrustBoundary = 'hash-bound local tools and runtime closures; authorship not authenticated'",
    "networkEnforcement = 'package-manager-offline-only; OS egress not proven'",
    '[CodeHangarQvReceiptHandle]::CreateNewPending($fullPath)',
    '$stream.Flush($true)',
    '[CodeHangarQvReceiptHandle]::RenameNoReplace(',
    '$names = @(Get-ChildItem -LiteralPath $resolvedEvidenceDir -Force',
    "codehangar/qa-validation-receipt/3",
    'companion_bindings',
    'Open-QvJsonDocument -Bytes $receiptBytes',
    'Write-QvPendingReceipt -Path $pendingReceiptPath',
    'Commit-QvPendingReceipt -Custody $receiptCustody',
    '-ExpectedExitCode $script:QvChildSuccessSentinel'
  )
  foreach ($fragment in $required) {
    if ($implementation.IndexOf($fragment, [StringComparison]::Ordinal) -lt 0) {
      throw "The QA validation runner is missing required structural fragment: $fragment"
    }
  }
  foreach ($forbidden in @(
      'Out-File', 'Set-Content', 'Add-Content', '[IO.File]::WriteAllText', '[IO.File]::WriteAllBytes',
      ('.ReadTo' + 'End('), ('.ReadTo' + 'EndAsync('), ('$process.WaitFor' + 'Exit()')
    )) {
    if ($implementation.IndexOf($forbidden, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
      throw "The QA validation runner contains overwrite-capable output primitive: $forbidden"
    }
  }
  $implementationTokens = $null
  $implementationErrors = $null
  $implementationAst = [Management.Automation.Language.Parser]::ParseInput(
    $implementation,
    [ref]$implementationTokens,
    [ref]$implementationErrors
  )
  if ($implementationErrors.Count -ne 0) { throw 'The QA validation implementation-only AST did not parse.' }
  $bootstrapDefinitions = @($implementationAst.FindAll({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -ceq 'Invoke-QvBootstrap'
      }, $false))
  if ($bootstrapDefinitions.Count -ne 1) { throw 'The QA validation bootstrap boundary is ambiguous.' }
  $bootstrapCleanStateCalls = @($bootstrapDefinitions[0].FindAll({
        param($node)
        $node -is [Management.Automation.Language.CommandAst] -and
        $node.GetCommandName() -ceq 'Get-QvSourceState'
      }, $true))
  if ($bootstrapCleanStateCalls.Count -ne 2) {
    throw 'The QA validation bootstrap must perform initial and pre-commit clean source-state checks.'
  }
  foreach ($cleanStateCall in $bootstrapCleanStateCalls) {
    $bootstrapCleanStateParameters = @($cleanStateCall.CommandElements | Where-Object {
        $_ -is [Management.Automation.Language.CommandParameterAst]
      } | ForEach-Object ParameterName)
    foreach ($requiredParameter in @('RepoRoot', 'GitExecutable', 'Label')) {
      if ($bootstrapCleanStateParameters -cnotcontains $requiredParameter) {
        throw "A QA validation bootstrap clean-state check omits -$requiredParameter."
      }
    }
  }
  $bootstrapText = $bootstrapDefinitions[0].Extent.Text
  $bootstrapCleanIndex = $bootstrapText.IndexOf('$sourceState = Get-QvSourceState', [StringComparison]::Ordinal)
  $bootstrapSnapshotIndex = $bootstrapText.IndexOf('$sourceSnapshot = New-CodeHangarReleaseSourceSnapshot', [StringComparison]::Ordinal)
  if ($bootstrapCleanIndex -lt 0 -or $bootstrapSnapshotIndex -lt $bootstrapCleanIndex) {
    throw 'The QA validation bootstrap can snapshot source before rejecting a dirty origin worktree.'
  }
  foreach ($callName in @(
      'Initialize-CodeHangarReleaseSourceDependencies',
      'Initialize-CodeHangarReleaseBuildInputCustody'
    )) {
    $custodyCalls = @($implementationAst.FindAll({
          param($node)
          $node -is [Management.Automation.Language.CommandAst] -and
          $node.GetCommandName() -ceq $callName
        }, $true))
    if ($custodyCalls.Count -ne 1) {
      throw "The QA validation runner must contain exactly one $callName call."
    }
    $custodyParameterNames = @($custodyCalls[0].CommandElements | Where-Object {
        $_ -is [Management.Automation.Language.CommandParameterAst]
      } | ForEach-Object { $_.ParameterName })
    if ($custodyParameterNames -notcontains 'ToolchainCustody') {
      throw "$callName must consume the continuously held COMMON ToolchainCustody."
    }
  }
  $processCalls = @($implementationAst.FindAll({
        param($node)
        if ($node -isnot [Management.Automation.Language.CommandAst]) { return $false }
        $name = $node.GetCommandName()
        return $name -ceq 'Invoke-QvTextCommand' -or $name -ceq 'Invoke-QvRawCommand'
      }, $true))
  if ($processCalls.Count -ne 6) { throw 'The QA validation release process call-site count changed unexpectedly.' }
  foreach ($call in $processCalls) {
    $parameterNames = @($call.CommandElements | Where-Object {
        $_ -is [Management.Automation.Language.CommandParameterAst]
      } | ForEach-Object ParameterName)
    foreach ($requiredParameter in @('TimeoutMilliseconds', 'MaximumStdoutBytes', 'MaximumStderrBytes')) {
      if ($parameterNames -cnotcontains $requiredParameter) {
        throw "$($call.GetCommandName()) release call omits explicit -$requiredParameter."
      }
    }
  }
  foreach ($boundary in @(
      [pscustomobject]@{
        function = 'Invoke-QvTextCommand'; execute = 'Invoke-QvBoundedProcess'; publish = 'Write-QvStreamText -Stream $LogStream'
      },
      [pscustomobject]@{
        function = 'Invoke-QvRawCommand'; execute = 'Invoke-QvBoundedProcess'; publish = 'Open-QvNewFileStream -Path $pendingPath'
      }
    )) {
    $definitions = @($ast.FindAll({
          param($node)
          $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
          $node.Name -ceq $boundary.function
        }, $false))
    if ($definitions.Count -ne 1) { throw "The $($boundary.function) publication boundary is ambiguous." }
    $functionText = $definitions[0].Extent.Text
    $executeIndex = $functionText.IndexOf($boundary.execute, [StringComparison]::Ordinal)
    $publishIndex = $functionText.IndexOf($boundary.publish, [StringComparison]::Ordinal)
    if ($executeIndex -lt 0 -or $publishIndex -lt $executeIndex) {
      throw "$($boundary.function) can publish output before the bounded child succeeds."
    }
  }
  $snapshotIndex = $implementation.LastIndexOf('$sourceCustody = Open-QvDetachedWorktreeCustody', [StringComparison]::Ordinal)
  $toolchainStageIndex = $implementation.LastIndexOf("`$script:QvChildFailureStage = 'toolchain_custody'", [StringComparison]::Ordinal)
  $toolchainIndex = $implementation.LastIndexOf('$toolchainCustody = Open-CodeHangarReleaseToolchainCustody', [StringComparison]::Ordinal)
  $extraToolIndex = $implementation.LastIndexOf('$extraToolCustody = Open-CodeHangarExactFileCustody', [StringComparison]::Ordinal)
  $sourceStageIndex = $implementation.LastIndexOf("`$script:QvChildFailureStage = 'source_snapshot_custody'", [StringComparison]::Ordinal)
  $freshOutputsIndex = $implementation.LastIndexOf('Assert-QvFreshGeneratedOutputs -RepoRoot $repoRoot', [StringComparison]::Ordinal)
  $dependencyStageIndex = $implementation.LastIndexOf("`$script:QvChildFailureStage = 'dependency_materialization'", [StringComparison]::Ordinal)
  $dependenciesIndex = $implementation.LastIndexOf('Initialize-CodeHangarReleaseSourceDependencies', [StringComparison]::Ordinal)
  $dependencyOutputGuardIndex = $implementation.LastIndexOf("throw 'Offline dependency materialization produced reusable build output.'", [StringComparison]::Ordinal)
  $buildInputStageIndex = $implementation.LastIndexOf("`$script:QvChildFailureStage = 'build_input_custody'", [StringComparison]::Ordinal)
  $buildInputIndex = $implementation.LastIndexOf('$buildInputCustody = Initialize-CodeHangarReleaseBuildInputCustody', [StringComparison]::Ordinal)
  $buildInputBoundAssertIndex = $implementation.LastIndexOf("-Label 'The build-input-bound exact QA toolchain'", [StringComparison]::Ordinal)
  $custodyFinalizeStageIndex = $implementation.LastIndexOf("`$script:QvChildFailureStage = 'custody_finalize'", [StringComparison]::Ordinal)
  $boundEnvironmentIndex = $implementation.LastIndexOf('Set-QvBoundChildEnvironment -TrustedPathDirectories', [StringComparison]::Ordinal)
  $readLockIndex = $implementation.LastIndexOf('Open-QvTrackedReadLocks', [StringComparison]::Ordinal)
  $evidenceDirIndex = $implementation.LastIndexOf('New-QvEvidenceDirectory', [StringComparison]::Ordinal)
  $localWrapperStageIndex = $implementation.IndexOf(
    "`$script:QvChildFailureStage = 'local_ci'",
    $evidenceDirIndex,
    [StringComparison]::Ordinal
  )
  $preflightStageIndex = $implementation.LastIndexOf("`$script:QvChildFailureStage = 'local_ci_preflight'", [StringComparison]::Ordinal)
  $localIndex = $implementation.LastIndexOf("Invoke-QvTextCommand -Name 'localPreflight'", [StringComparison]::Ordinal)
  $measureStageIndex = $implementation.LastIndexOf("`$script:QvChildFailureStage = 'local_ci_measure'", [StringComparison]::Ordinal)
  $measureIndex = $implementation.LastIndexOf("Invoke-QvTextCommand -Name 'agentAutomationMeasure'", [StringComparison]::Ordinal)
  $perfStageIndex = $implementation.LastIndexOf("`$script:QvChildFailureStage = 'local_ci_perf'", [StringComparison]::Ordinal)
  $gateIndex = $implementation.LastIndexOf("Invoke-QvTextCommand -Name 'agentAutomationPerfGate'", [StringComparison]::Ordinal)
  $postPerfFinalizeStageIndex = $implementation.IndexOf(
    "`$script:QvChildFailureStage = 'local_ci'",
    $gateIndex,
    [StringComparison]::Ordinal
  )
  $localPerfDisposeIndex = $implementation.IndexOf(
    '$localStream.Dispose()',
    $postPerfFinalizeStageIndex,
    [StringComparison]::Ordinal
  )
  $localFinalizeStageIndex = $implementation.LastIndexOf("`$script:QvChildFailureStage = 'local_ci'", [StringComparison]::Ordinal)
  $connectorIndex = $implementation.LastIndexOf("Invoke-QvTextCommand -Name 'connectorBuild'", [StringComparison]::Ordinal)
  $localTextFinalizeIndex = $implementation.LastIndexOf("`$localValidation = Complete-QvTextEvidence", [StringComparison]::Ordinal)
  $localPendingDeleteIndex = $implementation.LastIndexOf('[IO.File]::Delete($localPendingPath)', [StringComparison]::Ordinal)
  $connectorTextFinalizeIndex = $implementation.LastIndexOf("`$connectorValidation = Complete-QvTextEvidence", [StringComparison]::Ordinal)
  $npmIndex = $implementation.LastIndexOf("Invoke-QvRawCommand -Name 'npmAuditVulnerabilities'", [StringComparison]::Ordinal)
  $cargoIndex = $implementation.LastIndexOf("Invoke-QvRawCommand -Name 'cargoAuditVulnerabilities'", [StringComparison]::Ordinal)
  $finalInvariantIndex = $implementation.LastIndexOf('Assert-QvExactCampaignCustody @custodyAssertionParameters -RehashSource', [StringComparison]::Ordinal)
  $childPendingIndex = $implementation.LastIndexOf(
    'Write-QvPendingReceipt -Path $pendingReceiptPath',
    [StringComparison]::Ordinal
  )
  $closeBuildIndex = $implementation.IndexOf(
    'Close-CodeHangarReleaseBuildInputCustody -Custody $buildInputCustody',
    $childPendingIndex,
    [StringComparison]::Ordinal
  )
  $closeAdvisoryIndex = $implementation.IndexOf(
    'Close-QvDetachedWorktreeCustody -Custody $advisoryCustody',
    $closeBuildIndex,
    [StringComparison]::Ordinal
  )
  $closeSourceIndex = $implementation.IndexOf(
    'Close-QvDetachedWorktreeCustody -Custody $sourceCustody',
    $closeAdvisoryIndex,
    [StringComparison]::Ordinal
  )
  $childSentinelIndex = $implementation.LastIndexOf('exit $script:QvChildSuccessSentinel', [StringComparison]::Ordinal)
  if ($toolchainStageIndex -lt 0 -or $toolchainIndex -lt $toolchainStageIndex -or
      $extraToolIndex -lt $toolchainIndex -or $sourceStageIndex -lt $extraToolIndex -or
      $snapshotIndex -lt $sourceStageIndex -or $freshOutputsIndex -lt $snapshotIndex -or
      $dependencyStageIndex -lt $freshOutputsIndex -or $dependenciesIndex -lt $dependencyStageIndex -or
      $dependencyOutputGuardIndex -lt $dependenciesIndex -or $buildInputStageIndex -lt $dependencyOutputGuardIndex -or
      $buildInputIndex -lt $buildInputStageIndex -or $buildInputBoundAssertIndex -lt $buildInputIndex -or
      $custodyFinalizeStageIndex -lt $buildInputBoundAssertIndex -or $boundEnvironmentIndex -lt $custodyFinalizeStageIndex -or
      $snapshotIndex -lt 0 -or $readLockIndex -lt 0 -or
      $dependenciesIndex -lt $snapshotIndex -or $buildInputIndex -lt $dependenciesIndex -or
      $evidenceDirIndex -lt $buildInputIndex -or $localWrapperStageIndex -lt $evidenceDirIndex -or
      $preflightStageIndex -lt $localWrapperStageIndex -or $localIndex -lt $preflightStageIndex -or
      $measureStageIndex -lt $localIndex -or
      $measureIndex -lt $measureStageIndex -or $perfStageIndex -lt $measureIndex -or
      $gateIndex -lt $perfStageIndex -or $postPerfFinalizeStageIndex -lt $gateIndex -or
      $localPerfDisposeIndex -lt $postPerfFinalizeStageIndex -or $localFinalizeStageIndex -lt $localPerfDisposeIndex -or
      $localTextFinalizeIndex -lt $localFinalizeStageIndex -or $localPendingDeleteIndex -lt $localTextFinalizeIndex -or
      $connectorIndex -lt $localPendingDeleteIndex -or $connectorTextFinalizeIndex -lt $connectorIndex -or
      $npmIndex -lt $connectorTextFinalizeIndex -or $cargoIndex -lt $npmIndex -or
      $finalInvariantIndex -lt $cargoIndex -or $childPendingIndex -lt $finalInvariantIndex -or
      $closeBuildIndex -lt $childPendingIndex -or $closeAdvisoryIndex -lt $closeBuildIndex -or
      $closeSourceIndex -lt $closeAdvisoryIndex -or $childSentinelIndex -lt $closeSourceIndex) {
    throw 'The QA validation campaign ordering is not fail-closed.'
  }
  $campaignAssertions = [regex]::Matches($implementation,
    '(?m)^ +Assert-QvExactCampaignCustody @custodyAssertionParameters -RehashSource\r?$')
  if ($campaignAssertions.Count -ne 2 -or $campaignAssertions[0].Index -gt $evidenceDirIndex -or
      $campaignAssertions[1].Index -lt $cargoIndex) {
    throw 'The campaign must hold continuous custody with exactly one start and one final full source/input verification.'
  }
  foreach ($name in @('Open-CodeHangarReleaseToolchainCustody', 'Initialize-CodeHangarReleaseSourceDependencies',
      'Initialize-CodeHangarReleaseBuildInputCustody')) {
    $constructors = @($ast.FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and $node.GetCommandName() -ceq $name
    }, $true))
    $expectedCount = if ($name -ceq 'Open-CodeHangarReleaseToolchainCustody') { 2 } else { 1 }
    if ($constructors.Count -ne $expectedCount -or @($constructors | Where-Object {
      @($_.CommandElements | Where-Object {
        $_ -is [Management.Automation.Language.CommandParameterAst] -and $_.ParameterName -ceq 'DeferFullVerification'
      }).Count -ne 1
    }).Count -ne 0) {
      throw "The canonical campaign must defer duplicate constructor verification: $name"
    }
  }
  $campaignFullGuard = @($ast.EndBlock.Statements | Where-Object {
    $_ -is [Management.Automation.Language.FunctionDefinitionAst] -and $_.Name -ceq 'Assert-QvExactCampaignCustody'
  })[0].Extent.Text
  if ($campaignFullGuard -notmatch '-SkipDependencyRehash' -or
      $campaignFullGuard -notmatch '-SkipRuntimeClosureRehash' -or
      $campaignFullGuard -notmatch 'Assert-CodeHangarReleaseBuildInputCustodyState') {
    throw 'The canonical full checkpoints must verify dependencies/runtime once through the complete build-input guard.'
  }
  $pendingDefinitions = @($ast.FindAll({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -ceq 'Write-QvPendingReceipt'
      }, $false))
  if ($pendingDefinitions.Count -ne 1) { throw 'The pending receipt boundary is ambiguous.' }
  $pendingText = $pendingDefinitions[0].Extent.Text
  $pendingWriteIndex = $pendingText.IndexOf('[CodeHangarQvReceiptHandle]::CreateNewPending($fullPath)', [StringComparison]::Ordinal)
  $pendingVerifyIndex = $pendingText.IndexOf('$pendingStream.Flush($true)', [StringComparison]::Ordinal)
  if ($pendingWriteIndex -lt 0 -or $pendingVerifyIndex -lt $pendingWriteIndex -or
      $pendingText.IndexOf('[IO.File]::Delete($fullPath)', [StringComparison]::Ordinal) -ge 0 -or
      $implementation.IndexOf('[IO.File]::Delete($pendingReceiptPath)', [StringComparison]::Ordinal) -ge 0) {
    throw 'The child pending receipt is not exclusively created and byte-verified without unsafe deletion.'
  }
  $bootstrapChildIndex = $bootstrapText.IndexOf("-Name 'exactCommitQaCampaign'", [StringComparison]::Ordinal)
  $bootstrapLocalAppDataResolutionIndex = $bootstrapText.IndexOf(
    '$bootstrapLocalAppData = [Environment]::GetFolderPath(',
    [StringComparison]::Ordinal
  )
  $bootstrapLocalAppDataValidationIndex = $bootstrapText.IndexOf(
    '-Path $bootstrapLocalAppData -Label ''The QA bootstrap LOCALAPPDATA'' -RequireExisting',
    [StringComparison]::Ordinal
  )
  $bootstrapEnvironmentIndex = $bootstrapText.IndexOf('Set-QvBoundChildEnvironment', [StringComparison]::Ordinal)
  $bootstrapCargoHomeIndex = $bootstrapText.IndexOf(
    '$script:QvBoundChildEnvironment[''CARGO_HOME''] = [string]$toolchain.CargoHome',
    [StringComparison]::Ordinal
  )
  $bootstrapRustupHomeIndex = $bootstrapText.IndexOf(
    '$script:QvBoundChildEnvironment[''RUSTUP_HOME''] = [string]$toolchain.RustupHome',
    [StringComparison]::Ordinal
  )
  $bootstrapLocalAppDataIndex = $bootstrapText.IndexOf(
    '$script:QvBoundChildEnvironment[''LOCALAPPDATA''] = $bootstrapLocalAppData',
    [StringComparison]::Ordinal
  )
  $bootstrapStartInfoIndex = $bootstrapText.IndexOf(
    '(New-QvProcessStartInfo -FilePath $pwshPath -Arguments $childArguments',
    [StringComparison]::Ordinal
  )
  $bootstrapCustodyIndex = $bootstrapText.IndexOf('$receiptCustody = Open-QvReceiptCommitCustody', [StringComparison]::Ordinal)
  $bootstrapSnapshotPresenceIndex = $bootstrapText.IndexOf('Assert-QvBootstrapSnapshotPresence', [StringComparison]::Ordinal)
  $bootstrapCleanupIndex = $bootstrapText.IndexOf('Remove-QvBootstrapWorktreeSnapshot', [StringComparison]::Ordinal)
  $bootstrapRevalidationIndex = $bootstrapText.IndexOf('$finalSourceState = Get-QvSourceState', [StringComparison]::Ordinal)
  $bootstrapCommitIndex = $bootstrapText.IndexOf('Commit-QvPendingReceipt -Custody $receiptCustody', [StringComparison]::Ordinal)
  $postCommitIndex = $bootstrapText.IndexOf('# The no-overwrite move above is the irreversible PASS commit.', [StringComparison]::Ordinal)
  $successTextIndex = $bootstrapText.IndexOf('$successText = [ordered]@{', [StringComparison]::Ordinal)
  if ($bootstrapLocalAppDataResolutionIndex -lt 0 -or
      $bootstrapLocalAppDataValidationIndex -lt $bootstrapLocalAppDataResolutionIndex -or
      $bootstrapEnvironmentIndex -lt $bootstrapLocalAppDataValidationIndex -or
      $bootstrapCargoHomeIndex -lt $bootstrapEnvironmentIndex -or
      $bootstrapRustupHomeIndex -lt $bootstrapCargoHomeIndex -or
      $bootstrapLocalAppDataIndex -lt $bootstrapRustupHomeIndex -or
      $bootstrapChildIndex -lt $bootstrapLocalAppDataIndex -or
      $bootstrapStartInfoIndex -lt $bootstrapChildIndex -or
      $bootstrapCustodyIndex -lt $bootstrapStartInfoIndex -or
      $bootstrapSnapshotPresenceIndex -lt $bootstrapCustodyIndex -or
      $bootstrapCleanupIndex -lt $bootstrapSnapshotPresenceIndex -or
      $bootstrapRevalidationIndex -lt $bootstrapCleanupIndex -or
      $bootstrapCommitIndex -lt $bootstrapRevalidationIndex -or $postCommitIndex -lt $bootstrapCommitIndex -or
      $successTextIndex -lt $postCommitIndex) {
    throw 'The bootstrap two-phase receipt order is not fail-closed.'
  }
  if ($implementation.IndexOf('if ($SelfTest)', [StringComparison]::Ordinal) -gt
      $implementation.IndexOf(". (Join-Path `$PSScriptRoot 'packaging-common.ps1')", [StringComparison]::Ordinal)) {
    throw 'SelfTest must return before release helpers or external commands are loaded.'
  }

  foreach ($name in @('PATH', 'Path', 'PATHEXT')) {
    if ((Test-QvSensitiveEnvironmentName -Name $name) -or
        (Test-QvChildEnvironmentNameToRemove -Name $name)) {
      throw "$name was incorrectly classified as sensitive child environment material."
    }
  }
  foreach ($name in @('QA_PAT', 'QA_TOKEN', 'OPENAI_API_KEY', 'HTTPS_PROXY', 'NPM_CONFIG_REGISTRY', 'GIT_DIR', 'SSH_AUTH_SOCK')) {
    if (-not (Test-QvChildEnvironmentNameToRemove -Name $name)) {
      throw "$name was not classified for child-environment removal."
    }
  }
  $tokenName = 'CODEHANGAR_QA_VALIDATION_SELFTEST_TOKEN'
  $oldToken = [Environment]::GetEnvironmentVariable($tokenName, 'Process')
  $hadToken = Test-Path -LiteralPath "Env:\$tokenName"
  $oldUserConfig = $script:QvNpmUserConfigPath
  $oldGlobalConfig = $script:QvNpmGlobalConfigPath
  $pathBefore = [Environment]::GetEnvironmentVariable('PATH', 'Process')
  $pathExtBefore = [Environment]::GetEnvironmentVariable('PATHEXT', 'Process')
  $proxyBefore = [Environment]::GetEnvironmentVariable('HTTPS_PROXY', 'Process')
  $nodeOptionsBefore = [Environment]::GetEnvironmentVariable('NODE_OPTIONS', 'Process')
  $hadNodeOptions = Test-Path -LiteralPath 'Env:\NODE_OPTIONS'
  $oldBoundChildEnvironment = $script:QvBoundChildEnvironment
  try {
    [Environment]::SetEnvironmentVariable($tokenName, 'fixture-secret-value', 'Process')
    [Environment]::SetEnvironmentVariable('NODE_OPTIONS', '--require C:\poison.js', 'Process')
    $script:QvNpmUserConfigPath = 'C:\fixture-user.npmrc'
    $script:QvNpmGlobalConfigPath = 'C:\fixture-global.npmrc'
    $start = New-QvProcessStartInfo -FilePath 'fixture.exe' -Arguments @('fixture') -WorkingDirectory $PSScriptRoot
    $expectedSystem32 = [IO.Path]::GetFullPath((Join-Path $start.Environment['SystemRoot'] 'System32'))
    if ([string]$start.Environment['PATH'] -cne $expectedSystem32 -or
        [string]$start.Environment['PATHEXT'] -cne '.COM;.EXE;.BAT;.CMD;.CPL' -or
        [string]$start.Environment['COMSPEC'] -cne (Join-Path $expectedSystem32 'cmd.exe') -or
        $start.Environment.ContainsKey('LOCALAPPDATA') -or
        $start.Environment.ContainsKey($tokenName) -or
        $start.Environment.ContainsKey('HTTPS_PROXY') -or
        $start.Environment.ContainsKey('NODE_OPTIONS')) {
      throw 'Child environment isolation did not rebuild its allowlist or remove poisoned generic variables.'
    }

    $syntheticCargoHome = 'C:\fixture\cargo-home'
    $syntheticRustupHome = 'D:\separate-fixture\rustup-home'
    $syntheticLocalAppData = 'E:\known-folder-fixture\local-app-data'
    $script:QvBoundChildEnvironment = [Collections.Generic.Dictionary[string,string]]::new(
      [StringComparer]::OrdinalIgnoreCase
    )
    foreach ($pair in $start.Environment.GetEnumerator()) {
      $script:QvBoundChildEnvironment[[string]$pair.Key] = [string]$pair.Value
    }
    $script:QvBoundChildEnvironment['CARGO_HOME'] = $syntheticCargoHome
    $script:QvBoundChildEnvironment['RUSTUP_HOME'] = $syntheticRustupHome
    $script:QvBoundChildEnvironment['LOCALAPPDATA'] = $syntheticLocalAppData
    $boundStart = New-QvProcessStartInfo -FilePath 'fixture.exe' -Arguments @('fixture') -WorkingDirectory $PSScriptRoot
    if ([string]$boundStart.Environment['CARGO_HOME'] -cne $syntheticCargoHome -or
        [string]$boundStart.Environment['RUSTUP_HOME'] -cne $syntheticRustupHome -or
        [string]$boundStart.Environment['LOCALAPPDATA'] -cne $syntheticLocalAppData -or
        $boundStart.Environment.ContainsKey($tokenName) -or
        $boundStart.Environment.ContainsKey('HTTPS_PROXY') -or
        $boundStart.Environment.ContainsKey('NODE_OPTIONS')) {
      throw 'The exact QA child did not preserve only its validated Cargo, Rustup and Local Application Data bindings.'
    }
  } finally {
    $script:QvBoundChildEnvironment = $oldBoundChildEnvironment
    $script:QvNpmUserConfigPath = $oldUserConfig
    $script:QvNpmGlobalConfigPath = $oldGlobalConfig
    if ($hadToken) {
      [Environment]::SetEnvironmentVariable($tokenName, $oldToken, 'Process')
    } else {
      [Environment]::SetEnvironmentVariable($tokenName, $null, 'Process')
    }
    if ($hadNodeOptions) {
      [Environment]::SetEnvironmentVariable('NODE_OPTIONS', $nodeOptionsBefore, 'Process')
    } else {
      [Environment]::SetEnvironmentVariable('NODE_OPTIONS', $null, 'Process')
    }
  }
  $restoreMismatches = @(
    if ([Environment]::GetEnvironmentVariable('PATH', 'Process') -cne $pathBefore) { 'PATH' }
    if ([Environment]::GetEnvironmentVariable('PATHEXT', 'Process') -cne $pathExtBefore) { 'PATHEXT' }
    if ([Environment]::GetEnvironmentVariable('HTTPS_PROXY', 'Process') -cne $proxyBefore) { 'HTTPS_PROXY' }
    if ([string][Environment]::GetEnvironmentVariable('NODE_OPTIONS', 'Process') -cne [string]$nodeOptionsBefore) { 'NODE_OPTIONS' }
  )
  if ($restoreMismatches.Count -ne 0) {
    throw "The child environment self-test did not restore process state: $($restoreMismatches -join ', ')."
  }

  $head = '11' * 20
  $tree = '22' * 20
  $hash = '33' * 32
  $fixtureBuildInputBody = [ordered]@{
    schema = 'codehangar/release-build-inputs/3'
    cargo_home_mode = 'isolated-lockfile-materialized'
    cargo_config_state = 'absent-continuously-watched'
    target_mode = 'fresh-random-source-snapshot'
    runtime_closure_file_count = 8; runtime_closure_sha256 = ('91' * 32)
    npm_runtime_file_count = 4; npm_runtime_sha256 = ('92' * 32)
    source_cargo_home_path_sha256 = ('01' * 32)
    cargo_cache_file_count = 1; cargo_cache_sha256 = ('02' * 32)
    cargo_index_file_count = 1; cargo_index_sha256 = ('03' * 32)
    cargo_source_file_count = 1; cargo_source_sha256 = ('04' * 32)
    dependency_file_count = 5; dependency_sha256 = ('94' * 32)
    npm_config_sha256 = ('05' * 32)
    rust_sysroot_path_sha256 = ('06' * 32); rust_sysroot_file_count = 1; rust_sysroot_sha256 = ('07' * 32)
    msvc_root_path_sha256 = ('08' * 32); msvc_file_count = 1; msvc_sha256 = ('09' * 32)
    windows_sdk_root_path_sha256 = ('0a' * 32); windows_sdk_version = '10.0.26100.0'
    windows_sdk_file_count = 1; windows_sdk_sha256 = ('0b' * 32)
    nsis_file_count = 1; nsis_sha256 = ('0c' * 32)
    compiler_sha256 = ('0d' * 32); linker_sha256 = ('0e' * 32); librarian_sha256 = ('0f' * 32)
    resource_compiler_sha256 = ('10' * 32); manifest_tool_sha256 = ('11' * 32)
    environment_sha256 = ('12' * 32)
  }
  $fixtureBuildInputContract = [Convert]::ToHexString(
    [Security.Cryptography.SHA256]::HashData(
      [Text.Encoding]::UTF8.GetBytes(($fixtureBuildInputBody | ConvertTo-Json -Compress)))
  ).ToLowerInvariant()
  $fixtureBuildInputs = [ordered]@{}
  foreach ($name in $fixtureBuildInputBody.Keys) { $fixtureBuildInputs[$name] = $fixtureBuildInputBody[$name] }
  $fixtureBuildInputs.contract_sha256 = $fixtureBuildInputContract
  if ($fixtureBuildInputs.Count -ne 37) { throw 'The /3 build-input self-test fixture is incomplete.' }
  $binding = [pscustomobject]@{
    sourceHead = $head; sourceTree = $tree; sourceBranch = 'fixture/main'
    trackedFilesSha256 = ('44' * 32); sourceCommitBlobInventorySha256 = ('41' * 32); sourceGitObjectFormat = 'sha1'
    packageLockSha256 = ('55' * 32); cargoLockSha256 = ('66' * 32)
    toolchainContractSha256 = ('77' * 32); pwshSha256 = ('dd' * 32); npmCliSha256 = ('88' * 32)
    cargoAuditExecutableSha256 = ('99' * 32); webView2InstallerSha256 = ('aa' * 32)
    runtimeClosureSha256 = ('91' * 32); runtimeClosureFileCount = 8
    npmRuntimeClosureSha256 = ('92' * 32); npmRuntimeFileCount = 4
    buildInputContractSha256 = $fixtureBuildInputContract; dependencyTreeSha256 = ('94' * 32); dependencyFileCount = 5
    cargoAdvisoryDbHead = ('ab' * 20); cargoAdvisoryDbTree = ('bc' * 20)
    cargoAdvisoryDbTrackedFilesSha256 = ('cd' * 32); cargoAdvisoryDbCommitBlobInventorySha256 = ('ce' * 32)
    cargoAdvisoryDbGitObjectFormat = 'sha1'; cargoAdvisoryDbReadLockCount = 4; cargoAdvisoryDbTrackedFileCount = 4
    readLockCount = 3; trackedFileCount = 3
  }
  $header = (@(
      "QA validation source HEAD: $head", "QA validation source tree: $tree",
      'QA validation source branch: fixture/main', "QA validation tracked source SHA-256: $('44' * 32)",
      "QA validation source commit blob inventory SHA-256: $('41' * 32)", 'QA validation source Git object format: sha1',
      "QA validation package-lock.json SHA-256: $('55' * 32)", "QA validation Cargo.lock SHA-256: $('66' * 32)",
      "QA validation release toolchain SHA-256: $('77' * 32)", "QA validation pwsh SHA-256: $('dd' * 32)",
      "QA validation npm CLI SHA-256: $('88' * 32)",
      "QA validation cargo-audit SHA-256: $('99' * 32)",
      "QA validation runtime closure SHA-256: $('91' * 32)", 'QA validation runtime closure files: 8',
      "QA validation npm runtime closure SHA-256: $('92' * 32)", 'QA validation npm runtime files: 4',
      "QA validation build-input contract SHA-256: $fixtureBuildInputContract",
      "QA validation dependency tree SHA-256: $('94' * 32)", 'QA validation dependency files: 5',
      "QA validation cargo advisory DB HEAD: $('ab' * 20)", "QA validation cargo advisory DB tree: $('bc' * 20)",
      "QA validation cargo advisory DB tracked SHA-256: $('cd' * 32)",
      "QA validation cargo advisory DB commit blob inventory SHA-256: $('ce' * 32)",
      'QA validation cargo advisory DB Git object format: sha1', 'QA validation cargo advisory DB read locks: 4/4',
      "QA validation WebView2 installer SHA-256: $('aa' * 32)",
      'QA validation tracked source read locks: 3/3'
    ) -join "`n") + "`n"
  $local = $header + @"
Local packaging preflight passed. No build or packaging command was run.
Connector packaging preflight passed. No build or packaging command was run.
Perf baseline written to .local/perf-baseline.json with SHA-256 $hash for source $head / tree $tree (2 steps, 300 ms total).
Local CI passed.
Connector packaging preflight passed. No build or packaging command was run.
Perf gate passed against baseline SHA-256 $hash, source $head / tree ${tree}: no step exceeded both 2x and +5000 ms; total 250 ms vs baseline 300 ms (limit 450 ms).
Local CI passed.
"@
  $fixtures = @(
    [pscustomobject]@{ name = 'localCi'; text = $local },
    [pscustomobject]@{ name = 'connectorBuild'; text = $header + "Connector frontend capability check passed (3 text assets).`n" },
    [pscustomobject]@{ name = 'npmAuditVulnerabilities'; text = '{"auditReportVersion":2,"vulnerabilities":{},"metadata":{"vulnerabilities":{"info":0,"low":0,"moderate":0,"high":0,"critical":0,"total":0}}}' },
    [pscustomobject]@{ name = 'cargoAuditVulnerabilities'; text = '{"database":{"last-commit":null},"vulnerabilities":{"found":false,"count":0,"list":[]}}' }
  )
  foreach ($fixture in $fixtures) {
    [void](Assert-QvEvidenceContent -Name $fixture.name -Bytes $script:QvUtf8NoBom.GetBytes($fixture.text) -Binding $binding)
  }
  foreach ($invalid in @(
      [pscustomobject]@{ name = 'npmAuditVulnerabilities'; text = $fixtures[2].text.Replace('"total":0', '"total":1') },
      [pscustomobject]@{ name = 'cargoAuditVulnerabilities'; text = $fixtures[3].text.Replace('"found":false', '"found":true') },
      [pscustomobject]@{ name = 'cargoAuditVulnerabilities'; text = $fixtures[3].text.Replace('"last-commit":null', '"last-commit":"not-a-git-id"') }
    )) {
    $rejected = $false
    try {
      [void](Assert-QvEvidenceContent -Name $invalid.name -Bytes $script:QvUtf8NoBom.GetBytes($invalid.text) -Binding $binding)
    } catch { $rejected = $true }
    if (-not $rejected) { throw "The semantic evidence regression fabricated a pass for $($invalid.name)." }
  }
  $rejected = $false
  try {
    [void](Assert-QvEvidenceContent -Name 'connectorBuild' `
        -Bytes $script:QvUtf8NoBom.GetBytes(($fixtures[1].text).Replace($head, ('ab' * 20))) -Binding $binding)
  } catch { $rejected = $true }
  if (-not $rejected) { throw 'The source-bound companion-log regression accepted a stale Connector log.' }
  $priorMaterial = $script:QvSensitiveMaterial
  try {
    $script:QvSensitiveMaterial = @([pscustomobject]@{ name = 'QA_TOKEN'; value = 'fixture-secret-value' })
    $rejected = $false
    try { Assert-QvBytesExcludeSensitiveMaterial -Bytes $script:QvUtf8NoBom.GetBytes('{"x":"fixture-secret-value"}') -Label 'fixture raw audit' } catch { $rejected = $true }
    if (-not $rejected) { throw 'The raw-audit regression accepted inherited sensitive material.' }
  } finally {
    $script:QvSensitiveMaterial = $priorMaterial
  }
  $rawDirectory = Join-Path ([IO.Path]::GetTempPath()) ('codehangar-qa-validation-raw-selftest-' + [guid]::NewGuid().ToString('N'))
  $rawOutputPath = Join-Path $rawDirectory 'raw-evidence.json'
  $rawPendingPath = $null
  [void][IO.Directory]::CreateDirectory($rawDirectory)
  try {
    $rawFixtureBytes = $script:QvUtf8NoBom.GetBytes('{"fixture":"raw"}')
    $rawFixtureBase64 = [Convert]::ToBase64String($rawFixtureBytes)
    $rawFixtureCommand = '$bytes=[Convert]::FromBase64String("{0}");[Console]::OpenStandardOutput().Write($bytes,0,$bytes.Length)' -f $rawFixtureBase64
    $pwshPath = [Environment]::ProcessPath
    if ([string]::IsNullOrWhiteSpace($pwshPath) -or -not (Test-Path -LiteralPath $pwshPath -PathType Leaf)) {
      throw 'The raw-command self-test could not resolve the current PowerShell executable.'
    }
    $rawPendingPath = Invoke-QvRawCommand -Name 'rawCommandSelfTest' -FilePath $pwshPath `
      -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-Command', $rawFixtureCommand) `
      -WorkingDirectory $rawDirectory -OutputPath $rawOutputPath `
      -TimeoutMilliseconds 10000 -MaximumStdoutBytes 4096 -MaximumStderrBytes 4096
    if ($rawPendingPath -isnot [string]) {
      throw 'The raw-command self-test did not return exactly one scalar string path.'
    }
    if (-not $rawPendingPath.StartsWith("$rawOutputPath.pending-", [StringComparison]::Ordinal) -or
        $rawPendingPath.Substring(("$rawOutputPath.pending-").Length) -cnotmatch '^[0-9a-f]{32}$') {
      throw 'The raw-command self-test returned an unexpected pending path.'
    }
    $observedRawBytes = [IO.File]::ReadAllBytes($rawPendingPath)
    if ($observedRawBytes.Length -ne $rawFixtureBytes.Length) {
      throw 'The raw-command self-test did not preserve the exact byte length.'
    }
    for ($index = 0; $index -lt $rawFixtureBytes.Length; $index++) {
      if ($observedRawBytes[$index] -ne $rawFixtureBytes[$index]) {
        throw 'The raw-command self-test did not preserve the exact bytes.'
      }
    }
    [IO.File]::Delete($rawPendingPath)
    if (Test-Path -LiteralPath $rawPendingPath -PathType Leaf) {
      throw 'The raw-command self-test did not clean its pending evidence file.'
    }
    $rawPendingPath = $null
    $boundaryFixturePath = Join-Path $rawDirectory 'process-boundary-fixture.ps1'
    $boundaryFixture = @'
param([Parameter(Mandatory = $true)][string]$Mode, [string]$PidFile = '')
$utf8 = [Text.UTF8Encoding]::new($false)
switch ($Mode) {
  'stdout-overflow' {
    $bytes = [Text.Encoding]::ASCII.GetBytes('A' * 8192)
    $stream = [Console]::OpenStandardOutput()
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Flush()
    exit 0
  }
  'stderr-overflow' {
    $bytes = [Text.Encoding]::ASCII.GetBytes('B' * 8192)
    $stream = [Console]::OpenStandardError()
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Flush()
    exit 0
  }
  'pipe-parent' {
    Start-Sleep -Milliseconds 250
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = [Environment]::ProcessPath
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    foreach ($argument in @('-NoLogo','-NoProfile','-NonInteractive','-File',$PSCommandPath,'-Mode','pipe-holder')) {
      [void]$start.ArgumentList.Add($argument)
    }
    $child = [Diagnostics.Process]::new()
    $child.StartInfo = $start
    try {
      if (-not $child.Start()) { exit 19 }
      [IO.File]::WriteAllText($PidFile, [string]$child.Id, $utf8)
    } finally {
      $child.Dispose()
    }
    exit 0
  }
  'pipe-holder' {
    $bytes = [Text.Encoding]::ASCII.GetBytes("descendant holds inherited pipes`n")
    $stream = [Console]::OpenStandardOutput()
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Flush()
    Start-Sleep -Seconds 30
    exit 0
  }
  'stage-failure' { exit 83 }
  'local-ci-preflight-failure' { exit 85 }
  'local-ci-measure-failure' { exit 86 }
  'local-ci-measure-custody-failure' { exit 87 }
  'local-ci-perf-failure' { exit 88 }
  'local-ci-perf-custody-failure' { exit 89 }
  'local-ci-preflight-custody-failure' { exit 90 }
  'success-sentinel' { exit 79 }
  'wrong-zero' { exit 0 }
  'noisy-sentinel' {
    $bytes = [Text.Encoding]::ASCII.GetBytes("C:\sensitive\must-not-escape`n")
    $stream = [Console]::OpenStandardError()
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Flush()
    exit 79
  }
  default { exit 23 }
}
'@
    [IO.File]::WriteAllText($boundaryFixturePath, $boundaryFixture, $script:QvUtf8NoBom)

    $sentinelStart = New-QvProcessStartInfo -FilePath $pwshPath `
      -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $boundaryFixturePath, '-Mode', 'success-sentinel') `
      -WorkingDirectory $rawDirectory
    $sentinelResult = Invoke-QvBoundedProcess -Name 'qvSuccessSentinel' -StartInfo $sentinelStart `
      -TimeoutMilliseconds 5000 -MaximumStdoutBytes 1024 -MaximumStderrBytes 1024 -ExpectedExitCode 79
    if ($sentinelResult.exitCode -ne 79 -or $sentinelResult.stdout.Length -ne 0 -or $sentinelResult.stderr.Length -ne 0) {
      throw 'The reserved child success sentinel did not require exact empty streams.'
    }

    $stageFailure = $null
    try {
      $stageStart = New-QvProcessStartInfo -FilePath $pwshPath `
        -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $boundaryFixturePath, '-Mode', 'stage-failure') `
        -WorkingDirectory $rawDirectory
      [void](Invoke-QvBoundedProcess -Name 'qvStageFailure' -StartInfo $stageStart `
          -TimeoutMilliseconds 5000 -MaximumStdoutBytes 1024 -MaximumStderrBytes 1024 -ExpectedExitCode 79)
    } catch { $stageFailure = Get-QvProcessFailureData -ErrorRecord $_ }
    if ($null -eq $stageFailure -or $stageFailure.exitCode -ne 83 -or
        $stageFailure.stdoutLength -ne 0 -or $stageFailure.stderrLength -ne 0 -or
        (Get-QvChildFailureStage -ExitCode $stageFailure.exitCode) -cne 'child_build_input_custody') {
      throw 'The fixed child failure stage was not preserved through the bounded process boundary.'
    }

    $localCiStageFixtures = @(
      [pscustomobject]@{ mode = 'local-ci-preflight-failure'; code = 85; stage = 'child_local_ci_preflight' },
      [pscustomobject]@{ mode = 'local-ci-measure-failure'; code = 86; stage = 'child_local_ci_measure' },
      [pscustomobject]@{ mode = 'local-ci-measure-custody-failure'; code = 87; stage = 'child_local_ci_measure_custody' },
      [pscustomobject]@{ mode = 'local-ci-perf-failure'; code = 88; stage = 'child_local_ci_perf' },
      [pscustomobject]@{ mode = 'local-ci-perf-custody-failure'; code = 89; stage = 'child_local_ci_perf_custody' },
      [pscustomobject]@{ mode = 'local-ci-preflight-custody-failure'; code = 90; stage = 'child_local_ci_preflight_custody' }
    )
    $stageFixtureNamesBefore = @(Get-ChildItem -LiteralPath $rawDirectory -Force | ForEach-Object Name | Sort-Object)
    foreach ($fixture in $localCiStageFixtures) {
      $localCiStageFailure = $null
      try {
        $localCiStageStart = New-QvProcessStartInfo -FilePath $pwshPath `
          -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $boundaryFixturePath, '-Mode', $fixture.mode) `
          -WorkingDirectory $rawDirectory
        [void](Invoke-QvBoundedProcess -Name 'qvLocalCiStageFailure' -StartInfo $localCiStageStart `
            -TimeoutMilliseconds 5000 -MaximumStdoutBytes 1024 -MaximumStderrBytes 1024 -ExpectedExitCode 79)
      } catch { $localCiStageFailure = Get-QvProcessFailureData -ErrorRecord $_ }
      $fixedStageMessage = Get-QvBootstrapFailureMessage -Stage $fixture.stage
      if ($null -eq $localCiStageFailure -or
          $localCiStageFailure.exitCode -ne [int]$fixture.code -or
          $localCiStageFailure.stdoutLength -ne 0 -or
          $localCiStageFailure.stderrLength -ne 0 -or
          (Get-QvChildFailureStage -ExitCode $localCiStageFailure.exitCode) -cne [string]$fixture.stage -or
          $fixedStageMessage -cne "QA validation failed at fixed stage '$($fixture.stage)'.") {
        throw "The fixed $($fixture.stage) boundary was not preserved as a sanitized empty-stream failure."
      }
    }
    $stageFixtureNamesAfter = @(Get-ChildItem -LiteralPath $rawDirectory -Force | ForEach-Object Name | Sort-Object)
    if (($stageFixtureNamesAfter -join "`n") -cne ($stageFixtureNamesBefore -join "`n")) {
      throw 'A fixed local-CI substage failure created a diagnostic artifact.'
    }

    $zeroFailure = $null
    try {
      $zeroStart = New-QvProcessStartInfo -FilePath $pwshPath `
        -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $boundaryFixturePath, '-Mode', 'wrong-zero') `
        -WorkingDirectory $rawDirectory
      [void](Invoke-QvBoundedProcess -Name 'qvWrongZero' -StartInfo $zeroStart `
          -TimeoutMilliseconds 5000 -MaximumStdoutBytes 1024 -MaximumStderrBytes 1024 -ExpectedExitCode 79)
    } catch { $zeroFailure = Get-QvProcessFailureData -ErrorRecord $_ }
    if ($null -eq $zeroFailure -or $zeroFailure.exitCode -ne 0) {
      throw 'The exact campaign boundary accepted exit zero instead of the reserved sentinel.'
    }

    $noisyStart = New-QvProcessStartInfo -FilePath $pwshPath `
      -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $boundaryFixturePath, '-Mode', 'noisy-sentinel') `
      -WorkingDirectory $rawDirectory
    $noisyResult = Invoke-QvBoundedProcess -Name 'qvNoisySentinel' -StartInfo $noisyStart `
      -TimeoutMilliseconds 5000 -MaximumStdoutBytes 1024 -MaximumStderrBytes 1024 -ExpectedExitCode 79
    if ($noisyResult.stderr.Length -eq 0) {
      throw 'The noisy sentinel fixture did not exercise the empty-stream rejection boundary.'
    }
    [Array]::Clear($noisyResult.stderr, 0, $noisyResult.stderr.Length)
    $fixedCleanupMessage = Get-QvBootstrapFailureMessage -Stage 'child_build_input_custody' -CleanupFailed
    if ($fixedCleanupMessage -cne "QA validation failed at fixed stage 'child_build_input_custody'; bootstrap cleanup also failed.") {
      throw 'Bootstrap cleanup replaced or expanded the primary fixed child stage.'
    }
    if (Test-Path -LiteralPath (Join-Path $rawDirectory 'validation-receipt.json')) {
      throw 'A fixed child failure produced a final validation receipt.'
    }

    $overflowFinalPath = Join-Path $rawDirectory 'must-not-exist.json'
    $overflowMessage = $null
    try {
      [void](Invoke-QvRawCommand -Name 'qvStdoutOverflow' -FilePath $pwshPath `
          -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $boundaryFixturePath, '-Mode', 'stdout-overflow') `
          -WorkingDirectory $rawDirectory -OutputPath $overflowFinalPath `
          -TimeoutMilliseconds 5000 -MaximumStdoutBytes 1024 -MaximumStderrBytes 1024)
    } catch {
      $overflowMessage = $_.Exception.Message
    }
    if ($overflowMessage -cne 'qvStdoutOverflow exceeded its standard output limit of 1024 bytes; no output was accepted.') {
      throw "The raw stdout-overflow boundary returned an unexpected error: '$overflowMessage'"
    }
    if ((Test-Path -LiteralPath $overflowFinalPath) -or
        @(Get-ChildItem -LiteralPath $rawDirectory -Force -File -Filter 'must-not-exist.json.pending-*').Count -ne 0) {
      throw 'The raw stdout-overflow boundary left partial final or pending evidence.'
    }

    $stderrLog = [IO.MemoryStream]::new()
    try {
      $stderrMessage = $null
      try {
        Invoke-QvTextCommand -Name 'qvStderrOverflow' -FilePath $pwshPath `
          -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $boundaryFixturePath, '-Mode', 'stderr-overflow') `
          -WorkingDirectory $rawDirectory -LogStream $stderrLog `
          -TimeoutMilliseconds 5000 -MaximumStdoutBytes 1024 -MaximumStderrBytes 1024
      } catch {
        $stderrMessage = $_.Exception.Message
      }
      if ($stderrMessage -cne 'qvStderrOverflow exceeded its standard error limit of 1024 bytes; no output was accepted.') {
        throw "The text stderr-overflow boundary returned an unexpected error: '$stderrMessage'"
      }
      if ($stderrLog.Length -ne 0) { throw 'The text stderr-overflow boundary appended partial log evidence.' }
    } finally {
      $stderrLog.Dispose()
    }

    $descendantPidPath = Join-Path $rawDirectory 'pipe-descendant.pid'
    $timeoutLog = [IO.MemoryStream]::new()
    try {
      $timeoutMessage = $null
      try {
        Invoke-QvTextCommand -Name 'qvInheritedPipeTimeout' -FilePath $pwshPath `
          -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $boundaryFixturePath, '-Mode', 'pipe-parent', '-PidFile', $descendantPidPath) `
          -WorkingDirectory $rawDirectory -LogStream $timeoutLog `
          -TimeoutMilliseconds 1200 -MaximumStdoutBytes 4096 -MaximumStderrBytes 4096
      } catch {
        $timeoutMessage = $_.Exception.Message
      }
      $expectedTimeoutMessage = 'qvInheritedPipeTimeout timed out after 1200 milliseconds before the process tree and redirected streams completed; no output was accepted.'
      if ($timeoutMessage -cne $expectedTimeoutMessage) {
        throw "The inherited-pipe boundary returned an unexpected error: '$timeoutMessage'"
      }
      if ($timeoutLog.Length -ne 0) { throw 'The inherited-pipe timeout appended partial log evidence.' }
    } finally {
      $timeoutLog.Dispose()
    }
    if (-not (Test-Path -LiteralPath $descendantPidPath -PathType Leaf)) {
      throw 'The inherited-pipe boundary did not record its real descendant PID.'
    }
    [int]$descendantPid = [IO.File]::ReadAllText($descendantPidPath).Trim()
    $treeKillClock = [Diagnostics.Stopwatch]::StartNew()
    while ($null -ne (Get-Process -Id $descendantPid -ErrorAction SilentlyContinue) -and
        $treeKillClock.ElapsedMilliseconds -lt 5000) {
      Start-Sleep -Milliseconds 50
    }
    if ($null -ne (Get-Process -Id $descendantPid -ErrorAction SilentlyContinue)) {
      throw "The kill-on-close Job Object left descendant PID $descendantPid running."
    }
    [IO.File]::Delete($descendantPidPath)
    [IO.File]::Delete($boundaryFixturePath)

    function Assert-FixedLocalPathChain {
      param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][string]$Label,
        [switch]$RequireExisting
      )
      if (-not [IO.Path]::IsPathFullyQualified($Path)) { throw "$Label must be absolute." }
      if ($RequireExisting -and -not (Test-Path -LiteralPath $Path)) { throw "$Label must exist." }
    }

    $invalidTextFinalPath = Join-Path $rawDirectory 'must-not-publish.log'
    $invalidTextPendingPath = "$invalidTextFinalPath.pending-$([guid]::NewGuid().ToString('N'))"
    Write-QvNewBytes -Path $invalidTextPendingPath -Bytes $script:QvUtf8NoBom.GetBytes("invalid connector evidence`n")
    $invalidTextRejected = $false
    try {
      [void](Complete-QvTextEvidence -Name 'connectorBuild' -PendingPath $invalidTextPendingPath `
          -OutputPath $invalidTextFinalPath -Binding $binding)
    } catch {
      $invalidTextRejected = $true
    }
    if (-not $invalidTextRejected -or (Test-Path -LiteralPath $invalidTextFinalPath) -or
        (Test-Path -LiteralPath $invalidTextPendingPath)) {
      throw 'Invalid text evidence was published or left pending after semantic validation failed.'
    }

    $validTextFinalPath = Join-Path $rawDirectory 'validated-connector.log'
    $validTextPendingPath = "$validTextFinalPath.pending-$([guid]::NewGuid().ToString('N'))"
    $validTextBytes = $script:QvUtf8NoBom.GetBytes($fixtures[1].text)
    Write-QvNewBytes -Path $validTextPendingPath -Bytes $validTextBytes
    $validText = Complete-QvTextEvidence -Name 'connectorBuild' -PendingPath $validTextPendingPath `
      -OutputPath $validTextFinalPath -Binding $binding
    if (-not (Test-Path -LiteralPath $validTextFinalPath -PathType Leaf) -or
        (Test-Path -LiteralPath $validTextPendingPath) -or
        $validText.evidence.length -ne $validTextBytes.Length) {
      throw 'Valid text evidence did not finalize exactly once from pending to final.'
    }
    [IO.File]::Delete($validTextFinalPath)
    if (@(Get-ChildItem -LiteralPath $rawDirectory -Force).Count -ne 0) {
      throw 'The raw-command and process-boundary self-tests left an unexpected file behind.'
    }
  } finally {
    foreach ($rawFile in @(Get-ChildItem -LiteralPath $rawDirectory -Force -File -ErrorAction SilentlyContinue)) {
      [IO.File]::Delete($rawFile.FullName)
    }
    if (Test-Path -LiteralPath $rawDirectory -PathType Container) { [IO.Directory]::Delete($rawDirectory, $false) }
  }
  $snapshotPresenceRoot = Join-Path ([IO.Path]::GetTempPath()) ('codehangar-qa-snapshot-selftest-' + [guid]::NewGuid().ToString('N'))
  $sourcePresenceRun = Join-Path $snapshotPresenceRoot 'source-run'
  $sourcePresenceRepo = Join-Path $sourcePresenceRun 'repo'
  $advisoryPresenceRun = Join-Path $snapshotPresenceRoot 'advisory-run'
  $advisoryPresenceRepo = Join-Path $advisoryPresenceRun 'repo'
  [void][IO.Directory]::CreateDirectory($sourcePresenceRepo)
  [void][IO.Directory]::CreateDirectory($advisoryPresenceRepo)
  try {
    $sourcePresence = [pscustomobject]@{ RunRoot = $sourcePresenceRun; RepoRoot = $sourcePresenceRepo }
    $advisoryPresence = [pscustomobject]@{ RunRoot = $advisoryPresenceRun; RepoRoot = $advisoryPresenceRepo }
    Assert-QvBootstrapSnapshotPresence `
      -SourceSnapshot $sourcePresence -AdvisorySnapshot $advisoryPresence
    [IO.Directory]::Delete($sourcePresenceRepo, $false)
    $missingSnapshotRejected = $false
    try {
      Assert-QvBootstrapSnapshotPresence `
        -SourceSnapshot $sourcePresence -AdvisorySnapshot $advisoryPresence
    } catch { $missingSnapshotRejected = $true }
    if (-not $missingSnapshotRejected) {
      throw 'The bootstrap snapshot-presence boundary accepted a child-removed snapshot.'
    }
  } finally {
    foreach ($path in @($sourcePresenceRepo, $advisoryPresenceRepo, $sourcePresenceRun, $advisoryPresenceRun, $snapshotPresenceRoot)) {
      if (Test-Path -LiteralPath $path -PathType Container) { [IO.Directory]::Delete($path, $false) }
    }
  }
  $publicationDirectory = Join-Path ([IO.Path]::GetTempPath()) ('codehangar-qa-validation-selftest-' + [guid]::NewGuid().ToString('N'))
  $publicationPath = Join-Path $publicationDirectory 'validation-receipt.json'
  $publicationPendingPath = Join-Path $publicationDirectory ('.validation-receipt.pending-' + ('ab' * 16))
  $publicationParkedPath = Join-Path $publicationDirectory '.validation-receipt.path-swap'
  $publicationExtraPath = Join-Path $publicationDirectory 'unexpected-after-custody'
  $publicationPendingCustody = $null
  $publicationCustody = $null
  [void][IO.Directory]::CreateDirectory($publicationDirectory)
  try {
    $publicationBoundEvidence = [ordered]@{}
    $publicationEvidence = [ordered]@{}
    $publicationPaths = [ordered]@{
      localCi = 'local-ci.log'
      connectorBuild = 'connector-build.log'
      npmAuditVulnerabilities = 'npm-audit.json'
      cargoAuditVulnerabilities = 'cargo-audit.json'
    }
    foreach ($name in $publicationPaths.Keys) {
      $fixture = @($fixtures | Where-Object { $_.name -ceq $name })
      if ($fixture.Count -ne 1) { throw "The publication self-test is missing fixture $name." }
      $fixtureBytes = $script:QvUtf8NoBom.GetBytes([string]$fixture[0].text)
      $fixtureSha = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($fixtureBytes)).ToLowerInvariant()
      Write-QvNewBytes -Path (Join-Path $publicationDirectory $publicationPaths[$name]) -Bytes $fixtureBytes
      $publicationBoundEvidence[$name] = [ordered]@{ bytes = $fixtureBytes.Length; sha256 = $fixtureSha }
      $publicationEvidence[$name] = [ordered]@{ path = $publicationPaths[$name]; sha256 = $fixtureSha }
    }
    $publicationReceipt = [ordered]@{
      schema = 'codehangar/qa-validation-receipt/3'
      sourceHead = $head
      sourceTree = $tree
      companion_bindings = [ordered]@{
        sourceHead = $head; sourceTree = $tree; sourceBranch = 'fixture/main'
        trackedFilesSha256 = $binding.trackedFilesSha256
        sourceCommitBlobInventorySha256 = $binding.sourceCommitBlobInventorySha256
        sourceGitObjectFormat = $binding.sourceGitObjectFormat; trackedFileCount = 3
        readLockCount = 3; readLocksHeldThroughout = $true
        sourceSnapshotMode = 'exact-commit-blob-verified-detached-worktree'
        sourceWorktreeRemovedBeforeReceiptPublication = $true
        packageLockSha256 = $binding.packageLockSha256; cargoLockSha256 = $binding.cargoLockSha256
        toolchainContractSha256 = $binding.toolchainContractSha256; pwshSha256 = $binding.pwshSha256
        npmCliSha256 = $binding.npmCliSha256; cargoAuditExecutableSha256 = $binding.cargoAuditExecutableSha256
        toolTrustBoundary = 'hash-bound local tools and runtime closures; authorship not authenticated'
        runtimeClosureSha256 = $binding.runtimeClosureSha256; runtimeClosureFileCount = $binding.runtimeClosureFileCount
        npmRuntimeClosureSha256 = $binding.npmRuntimeClosureSha256; npmRuntimeFileCount = $binding.npmRuntimeFileCount
        toolCustodyHeldThroughReceiptPublication = $true
        buildInputContractSha256 = $binding.buildInputContractSha256
        dependencyTreeSha256 = $binding.dependencyTreeSha256; dependencyFileCount = $binding.dependencyFileCount
        buildInputs = $fixtureBuildInputs
        cargoAdvisoryDbHead = $binding.cargoAdvisoryDbHead; cargoAdvisoryDbTree = $binding.cargoAdvisoryDbTree
        cargoAdvisoryDbTrackedFilesSha256 = $binding.cargoAdvisoryDbTrackedFilesSha256
        cargoAdvisoryDbCommitBlobInventorySha256 = $binding.cargoAdvisoryDbCommitBlobInventorySha256
        cargoAdvisoryDbGitObjectFormat = $binding.cargoAdvisoryDbGitObjectFormat
        cargoAdvisoryDbTrackedFileCount = 4; cargoAdvisoryDbReadLockCount = 4
        cargoAdvisoryDbReadLocksHeldThroughout = $true; cargoAuditReportedDbCommit = $null
        cargoAdvisoryDbSnapshotMode = 'exact-commit-blob-verified-detached-worktree'
        cargoAdvisoryDbWorktreeRemovedBeforeReceiptPublication = $true
        webView2InstallerSha256 = $binding.webView2InstallerSha256
        npmAuditNetworkMode = 'package-manager-offline-only'; cargoAuditNetworkMode = 'package-manager-offline-only'
        networkEnforcement = 'package-manager-offline-only; OS egress not proven'
        evidence = $publicationBoundEvidence
      }
      results = [ordered]@{
        localCi = 'passed'; connectorBuild = 'passed'
        npmAuditVulnerabilities = 0; cargoAuditVulnerabilities = 0
      }
      evidence = $publicationEvidence
    }
    $publicationJson = ($publicationReceipt | ConvertTo-Json -Depth 12 -Compress)
    $publicationBytes = $script:QvUtf8NoBom.GetBytes($publicationJson + "`n")
    $publicationDocument = $null
    try {
      $publicationDocuments = @(Open-QvJsonDocument -Bytes $publicationBytes -Label 'The generated receipt parse self-test')
      if ($publicationDocuments.Count -ne 1 -or $publicationDocuments[0] -isnot [System.Text.Json.JsonDocument]) {
        throw 'The generated receipt parse self-test did not return exactly one JsonDocument.'
      }
      $publicationDocument = $publicationDocuments[0]
      Assert-QvGeneratedReceiptDocument -Document $publicationDocument `
        -ExpectedSourceHead $head -ExpectedSourceTree $tree `
        -ExpectedBindings $binding -ExpectedEvidenceBindings $publicationBoundEvidence `
        -ExpectedCargoAuditReportedDbCommit $null
      $publicationSchema = $publicationDocument.RootElement.GetProperty('schema')
      if ($publicationSchema.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
          $publicationSchema.GetString() -cne 'codehangar/qa-validation-receipt/3') {
        throw 'The generated receipt parse self-test did not preserve its JSON content.'
      }
    } finally {
      if ($null -ne $publicationDocument) { $publicationDocument.Dispose() }
    }
    $invalidPublicationBytes = @(
      [pscustomobject]@{ label = 'BOM'; bytes = [byte[]](0xEF, 0xBB, 0xBF) + $publicationBytes },
      [pscustomobject]@{ label = 'malformed UTF-8'; bytes = [byte[]](0x7B, 0x22, 0x78, 0x22, 0x3A, 0x22, 0xC3, 0x28, 0x22, 0x7D) },
      [pscustomobject]@{ label = 'NUL'; bytes = $publicationBytes + [byte[]](0x00) },
      [pscustomobject]@{ label = 'multiple JSON roots'; bytes = $script:QvUtf8NoBom.GetBytes('{}{}') },
      [pscustomobject]@{ label = 'duplicate JSON properties'; bytes = $script:QvUtf8NoBom.GetBytes('{"schema":"fixture","schema":"other"}') }
    )
    foreach ($invalidPublication in $invalidPublicationBytes) {
      $invalidDocument = $null
      $invalidRejected = $false
      try {
        $invalidDocument = Open-QvJsonDocument -Bytes $invalidPublication.bytes -Label "The $($invalidPublication.label) generated receipt parse self-test"
        Assert-QvUniqueJsonProperties -Element $invalidDocument.RootElement -Label "The $($invalidPublication.label) generated receipt parse self-test"
      } catch {
        $invalidRejected = $true
      } finally {
        if ($null -ne $invalidDocument) { $invalidDocument.Dispose() }
      }
      if (-not $invalidRejected) {
        throw "The generated receipt parse self-test accepted $($invalidPublication.label)."
      }
    }
    $invalidReceiptContracts = @(
      [pscustomobject]@{
        label = 'wrong source tree'
        json = $publicationJson.Replace('"sourceTree":"' + $tree + '"', '"sourceTree":"' + ('00' * 20) + '"')
      },
      [pscustomobject]@{
        label = 'zero evidence bytes'
        json = $publicationJson.Replace(
          '"bytes":' + [string]$publicationBoundEvidence.localCi.bytes,
          '"bytes":0')
      },
      [pscustomobject]@{
        label = 'different positive evidence bytes'
        json = $publicationJson.Replace(
          '"bytes":' + [string]$publicationBoundEvidence.localCi.bytes,
          '"bytes":' + [string]([long]$publicationBoundEvidence.localCi.bytes + 1))
      },
      [pscustomobject]@{
        label = 'different hash-bound PowerShell tool'
        json = $publicationJson.Replace('"pwshSha256":"' + ('dd' * 32) + '"', '"pwshSha256":"' + ('ee' * 32) + '"')
      },
      [pscustomobject]@{
        label = 'different flat runtime closure hash'
        json = $publicationJson.Replace(
          '"runtimeClosureSha256":"' + $binding.runtimeClosureSha256 + '"',
          '"runtimeClosureSha256":"' + ('95' * 32) + '"')
      },
      [pscustomobject]@{
        label = 'different embedded runtime closure hash'
        json = $publicationJson.Replace(
          '"runtime_closure_sha256":"' + $binding.runtimeClosureSha256 + '"',
          '"runtime_closure_sha256":"' + ('95' * 32) + '"')
      },
      [pscustomobject]@{
        label = 'different embedded npm runtime file count'
        json = $publicationJson.Replace('"npm_runtime_file_count":4', '"npm_runtime_file_count":5')
      },
      [pscustomobject]@{
        label = 'legacy build-input schema'
        json = $publicationJson.Replace(
          '"schema":"codehangar/release-build-inputs/3"',
          '"schema":"codehangar/release-build-inputs/2"')
      },
      [pscustomobject]@{
        label = 'build-input substitution under stale contract'
        json = $publicationJson.Replace(
          '"cargo_cache_sha256":"' + ('02' * 32) + '"',
          '"cargo_cache_sha256":"' + ('20' * 32) + '"')
      },
      [pscustomobject]@{
        label = 'unexpected build-input field'
        json = $publicationJson.Replace(
          '"contract_sha256":"' + $binding.buildInputContractSha256 + '"},"cargoAdvisoryDbHead"',
          '"contract_sha256":"' + $binding.buildInputContractSha256 + '","unexpected":true},"cargoAdvisoryDbHead"')
      },
      [pscustomobject]@{
        label = 'unreported Cargo advisory commit'
        json = $publicationJson.Replace(
          '"cargoAuditReportedDbCommit":null',
          '"cargoAuditReportedDbCommit":"' + ('ab' * 20) + '"')
      },
      [pscustomobject]@{
        label = 'divergent evidence hash'
        json = $publicationJson.Replace(
          '"path":"local-ci.log","sha256":"' + [string]$publicationEvidence.localCi.sha256 + '"',
          '"path":"local-ci.log","sha256":"' + ('ee' * 32) + '"')
      },
      [pscustomobject]@{
        label = 'unexpected root property'
        json = $publicationJson.Substring(0, $publicationJson.Length - 1) + ',"unexpected":true}'
      }
    )
    foreach ($invalidReceiptContract in $invalidReceiptContracts) {
      $invalidDocument = $null
      $invalidRejected = $false
      try {
        $invalidDocument = Open-QvJsonDocument -Bytes $script:QvUtf8NoBom.GetBytes($invalidReceiptContract.json) `
          -Label 'The generated receipt contract self-test'
        Assert-QvGeneratedReceiptDocument -Document $invalidDocument `
          -ExpectedSourceHead $head -ExpectedSourceTree $tree `
          -ExpectedBindings $binding -ExpectedEvidenceBindings $publicationBoundEvidence `
          -ExpectedCargoAuditReportedDbCommit $null
      } catch {
        $invalidRejected = $true
      } finally {
        if ($null -ne $invalidDocument) { $invalidDocument.Dispose() }
      }
      if (-not $invalidRejected) {
        throw "The generated receipt contract self-test accepted $($invalidReceiptContract.label)."
      }
      if (Test-Path -LiteralPath $publicationPath -PathType Leaf) {
        throw "The generated receipt contract self-test published a stale receipt after rejecting $($invalidReceiptContract.label)."
      }
      if (@(Get-ChildItem -LiteralPath $publicationDirectory -Force -File -Filter '.validation-receipt.pending-*').Count -ne 0) {
        throw "The generated receipt contract self-test left a pending receipt after rejecting $($invalidReceiptContract.label)."
      }
    }
    $expectedPublicationSha = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($publicationBytes)).ToLowerInvariant()
    $publicationPendingCustody = Write-QvPendingReceipt -Path $publicationPendingPath -Bytes $publicationBytes
    $publicationSha = [string]$publicationPendingCustody.sha256
    $pendingCollisionRejected = $false
    try {
      [void](Write-QvPendingReceipt -Path $publicationPendingPath `
          -Bytes $script:QvUtf8NoBom.GetBytes("{`"schema`":`"replacement`"}`n"))
    } catch { $pendingCollisionRejected = $true }
    if (-not $pendingCollisionRejected -or $publicationSha -cne $expectedPublicationSha) {
      throw 'The pending receipt collision self-test deleted or replaced the existing file.'
    }
    Close-QvPendingReceiptCustody -Custody $publicationPendingCustody
    $publicationPendingCustody = $null
    if ((Get-FileHash -LiteralPath $publicationPendingPath -Algorithm SHA256).Hash.ToLowerInvariant() -cne $expectedPublicationSha) {
      throw 'The pending receipt collision self-test changed the owned file.'
    }
    $publicationCustody = Open-QvReceiptCommitCustody `
      -EvidenceDir $publicationDirectory -PendingPath $publicationPendingPath `
      -ExpectedSourceHead $head -ExpectedSourceTree $tree
    $pathSwapBlocked = $false
    try { [IO.File]::Move($publicationPendingPath, $publicationParkedPath, $false) }
    catch { $pathSwapBlocked = $true }
    if (-not $pathSwapBlocked -or (Test-Path -LiteralPath $publicationParkedPath)) {
      throw 'The validated pending receipt name could be swapped while its identity custody was held.'
    }
    Write-QvNewBytes -Path $publicationExtraPath -Bytes ([byte[]](0x58))
    $extraInventoryRejected = $false
    try { Assert-QvReceiptCommitCustodyState -Custody $publicationCustody }
    catch { $extraInventoryRejected = $true }
    if (-not $extraInventoryRejected -or (Test-Path -LiteralPath $publicationPath)) {
      throw 'The pre-commit inventory recheck accepted an unexpected post-custody entry.'
    }
    Close-QvReceiptCommitCustody -Custody $publicationCustody -RemovePending
    $publicationCustody = $null
    if (Test-Path -LiteralPath $publicationPendingPath) {
      throw 'The rejected post-custody inventory left its owned pending receipt behind.'
    }
    [IO.File]::Delete($publicationExtraPath)
    $publicationPendingCustody = Write-QvPendingReceipt -Path $publicationPendingPath -Bytes $publicationBytes
    Close-QvPendingReceiptCustody -Custody $publicationPendingCustody
    $publicationPendingCustody = $null
    $publicationCustody = Open-QvReceiptCommitCustody `
      -EvidenceDir $publicationDirectory -PendingPath $publicationPendingPath `
      -ExpectedSourceHead $head -ExpectedSourceTree $tree
    Assert-QvReceiptCommitCustodyState -Custody $publicationCustody
    $collisionBytes = $script:QvUtf8NoBom.GetBytes("{`"collision`":true}`n")
    Write-QvNewBytes -Path $publicationPath -Bytes $collisionBytes
    $collisionSha = (Get-FileHash -LiteralPath $publicationPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $commitCollisionRejected = $false
    try { Commit-QvPendingReceipt -Custody $publicationCustody -FinalPath $publicationPath }
    catch { $commitCollisionRejected = $true }
    $collisionRejected = $false
    $collisionPendingRecord = $publicationCustody.Records[[IO.Path]::GetFileName($publicationPendingPath)]
    try {
      [CodeHangarQvReceiptHandle]::RenameNoReplace(
        $collisionPendingRecord.stream,
        $publicationCustody.DirectoryHandle,
        'validation-receipt.json'
      )
    }
    catch { $collisionRejected = $true }
    $collisionPendingRecord.stream.Position = 0
    $collisionPendingSha = [Convert]::ToHexString(
      [Security.Cryptography.SHA256]::HashData($collisionPendingRecord.stream)
    ).ToLowerInvariant()
    $collisionPendingRecord.stream.Position = 0
    if (-not $commitCollisionRejected -or -not $collisionRejected -or
        -not (Test-Path -LiteralPath $publicationPendingPath -PathType Leaf) -or
        $collisionPendingSha -cne $expectedPublicationSha -or
        (Get-FileHash -LiteralPath $publicationPath -Algorithm SHA256).Hash.ToLowerInvariant() -cne $collisionSha) {
      throw 'The final receipt collision self-test replaced a file or consumed the pending receipt.'
    }
    Close-QvReceiptCommitCustody -Custody $publicationCustody -RemovePending
    $publicationCustody = $null
    if (Test-Path -LiteralPath $publicationPendingPath) {
      throw 'Pre-commit failure cleanup left the owned pending receipt behind.'
    }
    [IO.File]::Delete($publicationPath)
    $publicationPendingCustody = Write-QvPendingReceipt -Path $publicationPendingPath -Bytes $publicationBytes
    if ([string]$publicationPendingCustody.sha256 -cne $expectedPublicationSha) {
      throw 'The post-cleanup receipt fixture changed before its successful commit.'
    }
    Close-QvPendingReceiptCustody -Custody $publicationPendingCustody
    $publicationPendingCustody = $null
    $publicationCustody = Open-QvReceiptCommitCustody `
      -EvidenceDir $publicationDirectory -PendingPath $publicationPendingPath `
      -ExpectedSourceHead $head -ExpectedSourceTree $tree
    Assert-QvReceiptCommitCustodyState -Custody $publicationCustody
    Commit-QvPendingReceipt -Custody $publicationCustody -FinalPath $publicationPath
    Close-QvReceiptCommitCustody -Custody $publicationCustody
    $publicationCustody = $null
    $observedPublicationBytes = [IO.File]::ReadAllBytes($publicationPath)
    if ($publicationSha -cne $expectedPublicationSha -or $observedPublicationBytes.Length -ne $publicationBytes.Length) {
      throw 'The receipt publication self-test did not retain the exact receipt hash and length.'
    }
    for ($index = 0; $index -lt $publicationBytes.Length; $index++) {
      if ($observedPublicationBytes[$index] -ne $publicationBytes[$index]) {
        throw 'The receipt publication self-test did not retain the exact receipt bytes.'
      }
    }
    if (Test-Path -LiteralPath $publicationPendingPath) {
      throw 'The final receipt commit left its selected pending name behind.'
    }
  } finally {
    try { Close-QvPendingReceiptCustody -Custody $publicationPendingCustody -Remove } catch { }
    try { Close-QvReceiptCommitCustody -Custody $publicationCustody -RemovePending } catch { }
    foreach ($name in @(
        'validation-receipt.json', '.validation-receipt.pending-' + ('ab' * 16),
        '.validation-receipt.path-swap', 'unexpected-after-custody',
        'local-ci.log', 'connector-build.log', 'npm-audit.json', 'cargo-audit.json'
      )) {
      $ownedPath = Join-Path $publicationDirectory $name
      if (Test-Path -LiteralPath $ownedPath -PathType Leaf) { [IO.File]::Delete($ownedPath) }
    }
    if (Test-Path -LiteralPath $publicationDirectory -PathType Container) { [IO.Directory]::Delete($publicationDirectory, $false) }
  }
  Write-Output "PASS: canonical QA validation runner structural, ordering, environment, separate stream bounds, one process-and-drain deadline, inherited-pipe tree kill, no-partial-evidence, raw-capture, source-binding and semantic self-tests; no Git, build, audit or network command ran."
}

if ($SelfTest) {
  $unexpected = @($PSBoundParameters.Keys | Where-Object { $_ -ne 'SelfTest' })
  if ($unexpected.Count -ne 0) { throw '-SelfTest cannot be combined with campaign parameters.' }
  Invoke-QvStructuralSelfTest
  return
}

trap {
  if ($InternalExactCampaign) {
    Save-QvFailureException -Stage $script:QvChildFailureStage -ErrorRecord $_
    exit (Get-QvChildStageExitCode -Stage $script:QvChildFailureStage)
  }
  break
}

. (Join-Path $PSScriptRoot 'packaging-common.ps1')

$repoRoot = [IO.Path]::GetFullPath((Split-Path -Parent $PSScriptRoot))
Assert-FixedLocalPathChain -Path $repoRoot -Label 'The QA validation source worktree' -RequireExisting
if (-not [IO.Path]::IsPathFullyQualified($EvidenceDir)) {
  throw '-EvidenceDir must be an explicit absolute path to a new fixed-local directory.'
}
if (-not [IO.Path]::IsPathFullyQualified($WebView2InstallerPath)) {
  throw '-WebView2InstallerPath must be the explicit absolute path of the pinned offline installer.'
}
$resolvedEvidenceDir = [IO.Path]::GetFullPath($EvidenceDir)
$resolvedWebView2 = [IO.Path]::GetFullPath($WebView2InstallerPath)
$evidenceParent = [IO.Path]::GetDirectoryName($resolvedEvidenceDir)
if ([string]::IsNullOrWhiteSpace($evidenceParent) -or (Test-Path -LiteralPath $resolvedEvidenceDir)) {
  throw '-EvidenceDir must name a new child directory whose parent already exists.'
}
Assert-FixedLocalPathChain -Path $evidenceParent -Label 'The QA validation evidence parent' -RequireExisting
$parentItem = Get-Item -LiteralPath $evidenceParent -Force
if (-not $parentItem.PSIsContainer -or (($parentItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0)) {
  throw 'The QA validation evidence parent must be a plain fixed-local directory.'
}
Assert-FixedLocalPathChain -Path $resolvedWebView2 -Label 'The pinned WebView2 installer' -RequireExisting

$internalNames = @(
  'InternalSourceOriginRoot', 'InternalSourceCommit', 'InternalSourceTree', 'InternalSourceBranch',
  'InternalAdvisoryOriginRoot', 'InternalAdvisoryCommit', 'InternalAdvisoryTree', 'InternalAdvisoryWorktreeRoot',
  'InternalReceiptNonce', 'InternalBootstrapToolchainEvidence'
)
if (-not $InternalExactCampaign) {
  $unexpectedInternal = @($internalNames | Where-Object { $PSBoundParameters.ContainsKey($_) })
  if ($unexpectedInternal.Count -ne 0) { throw 'Internal exact-campaign parameters require the internal campaign switch.' }
  Invoke-QvBootstrap `
    -SourceOriginRoot $repoRoot `
    -ResolvedEvidenceDir $resolvedEvidenceDir `
    -ResolvedWebView2 $resolvedWebView2
  return
}
foreach ($name in $internalNames) {
  if (-not $PSBoundParameters.ContainsKey($name) -or [string]::IsNullOrWhiteSpace([string](Get-Variable -Name $name -ValueOnly))) {
    throw "The internal exact campaign is missing $name."
  }
}
if ($InternalSourceCommit -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
    $InternalSourceTree -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
    $InternalAdvisoryCommit -cnotmatch '^[0-9a-f]{40}$' -or
    $InternalAdvisoryTree -cnotmatch '^[0-9a-f]{40}$' -or
    $InternalReceiptNonce -cnotmatch '^[0-9a-f]{32}$' -or
    $InternalSourceBranch.Length -gt 256 -or $InternalSourceBranch -match '[\x00-\x1f\x7f]') {
  throw 'The internal exact campaign received invalid source or advisory identity values.'
}
$sourceRunRoot = [IO.Path]::GetDirectoryName($repoRoot)
[void](Assert-CodeHangarReleaseSnapshotRunPath -RunRoot $sourceRunRoot -RequireExisting)
$resolvedAdvisoryWorktree = [IO.Path]::GetFullPath($InternalAdvisoryWorktreeRoot)
$advisoryRunRoot = [IO.Path]::GetDirectoryName($resolvedAdvisoryWorktree)
[void](Assert-CodeHangarReleaseSnapshotRunPath -RunRoot $advisoryRunRoot -RequireExisting)

$script:QvSensitiveMaterial = @(Get-QvSensitiveEnvironmentMaterial)
$toolchainCustody = $null
$extraToolCustody = $null
$buildInputCustody = $null
$sourceCustody = $null
$advisoryCustody = $null
$childFailureExitCode = $null
$childCleanupFailed = $false
$pendingReceiptCustody = $null
$pendingReceiptPath = Join-Path $resolvedEvidenceDir ".validation-receipt.pending-$InternalReceiptNonce"
$script:QvChildFailureStage = 'custody'
try {
  $script:QvChildFailureStage = 'toolchain_custody'
  # Opening custody still binds every input and holds its locks/watchers. The
  # canonical start/end assertions perform the complete verification once each.
  $toolchainCustody = Open-CodeHangarReleaseToolchainCustody -RepoRoot $repoRoot -DeferFullVerification
  $initialToolchain = Get-CodeHangarReleaseToolchain -RepoRoot $repoRoot
  [void](Assert-CodeHangarReleaseToolchainCustodyState `
      -Custody $toolchainCustody -Toolchain $initialToolchain -SkipRuntimeClosureRehash -Label 'The initial exact QA toolchain')
  $initialToolBinding = Get-QvToolBinding `
    -RepoRoot $repoRoot -ToolRoot $InternalSourceOriginRoot -WebViewPath $resolvedWebView2
  if (-not ([IO.Path]::GetFullPath([string]$initialToolBinding.pwsh)).Equals(
      [IO.Path]::GetFullPath([string]$toolchainCustody.Pwsh),
      [StringComparison]::OrdinalIgnoreCase
    ) -or
      -not ([IO.Path]::GetFullPath([string]$initialToolBinding.npmCli)).Equals(
        [IO.Path]::GetFullPath([string]$toolchainCustody.NpmCli),
        [StringComparison]::OrdinalIgnoreCase
      )) {
    throw 'The QA execution binding differs from the custody-bound PowerShell or npm CLI.'
  }
  $extraToolCustody = Open-CodeHangarExactFileCustody `
    -Files @(
      [pscustomobject]@{ Name = 'cargo_audit'; Path = $initialToolBinding.cargoAudit; Label = 'The exact QA cargo-audit executable' },
      [pscustomobject]@{ Name = 'webview'; Path = $resolvedWebView2; Label = 'The exact QA WebView2 installer' }
    ) `
    -Schema 'codehangar/qa-extra-tool-inputs/1' `
    -Label 'The exact QA cargo-audit and WebView2 inputs'

  $script:QvChildFailureStage = 'source_snapshot_custody'
  $sourceCustody = Open-QvDetachedWorktreeCustody `
    -WorktreeRoot $repoRoot -OriginRoot $InternalSourceOriginRoot `
    -Commit $InternalSourceCommit -ExpectedTree $InternalSourceTree `
    -GitExecutable $toolchainCustody.Git -Label 'The exact QA source worktree'
  $advisoryCustody = Open-QvDetachedWorktreeCustody `
    -WorktreeRoot $resolvedAdvisoryWorktree -OriginRoot $InternalAdvisoryOriginRoot `
    -Commit $InternalAdvisoryCommit -ExpectedTree $InternalAdvisoryTree `
    -GitExecutable $toolchainCustody.Git -Label 'The exact Cargo advisory worktree'
  Assert-QvFreshGeneratedOutputs -RepoRoot $repoRoot

  $script:QvChildFailureStage = 'dependency_materialization'
  [void](Initialize-CodeHangarOfflinePackagingEnvironment -RepoRoot $repoRoot)
  $snapshotToolchain = Get-CodeHangarReleaseToolchain -RepoRoot $repoRoot
  [void](Assert-CodeHangarReleaseToolchainCustodyState `
      -Custody $toolchainCustody -Toolchain $snapshotToolchain -SkipRuntimeClosureRehash -Label 'The dependency-materialization QA toolchain')
  [void](Initialize-CodeHangarReleaseSourceDependencies `
      -Snapshot $sourceCustody.Snapshot -Toolchain $snapshotToolchain -ToolchainCustody $toolchainCustody -DeferFullVerification)
  if ((Test-Path -LiteralPath (Join-Path $repoRoot 'apps\desktop\dist')) -or
      (Test-Path -LiteralPath (Join-Path $repoRoot 'target'))) {
    throw 'Offline dependency materialization produced reusable build output.'
  }
  $script:QvChildFailureStage = 'build_input_custody'
  $buildInputCustody = Initialize-CodeHangarReleaseBuildInputCustody `
    -Snapshot $sourceCustody.Snapshot -Toolchain $snapshotToolchain -ToolchainCustody $toolchainCustody -DeferFullVerification
  New-CodeHangarChildBuildEnvironmentContract -Custody $buildInputCustody -Snapshot $sourceCustody.Snapshot `
    -SourceHead $InternalSourceCommit -SourceTree $InternalSourceTree
  $toolBinding = Get-QvToolBinding `
    -RepoRoot $repoRoot -ToolRoot $InternalSourceOriginRoot -WebViewPath $resolvedWebView2
  $outerToolchainContract = Get-QvBootstrapToolchainContract `
    -EvidenceJson $InternalBootstrapToolchainEvidence -ChildEvidence $toolBinding.release.Evidence
  if (-not ([IO.Path]::GetFullPath([string]$toolBinding.pwsh)).Equals(
      [IO.Path]::GetFullPath([string]$toolchainCustody.Pwsh),
      [StringComparison]::OrdinalIgnoreCase
    ) -or
      -not ([IO.Path]::GetFullPath([string]$toolBinding.npmCli)).Equals(
        [IO.Path]::GetFullPath([string]$toolchainCustody.NpmCli),
        [StringComparison]::OrdinalIgnoreCase
      )) {
    throw 'The build-phase QA execution binding differs from the custody-bound PowerShell or npm CLI.'
  }
  $toolchain = $toolBinding.release
  [void](Assert-CodeHangarReleaseToolchainCustodyState `
      -Custody $toolchainCustody -Toolchain $toolchain -SkipRuntimeClosureRehash -Label 'The build-input-bound exact QA toolchain')
  $script:QvChildFailureStage = 'custody_finalize'
  Set-QvBoundChildEnvironment -TrustedPathDirectories @(
    [IO.Path]::GetDirectoryName($toolBinding.pwsh),
    [IO.Path]::GetDirectoryName($toolBinding.release.Cargo),
    [IO.Path]::GetDirectoryName($toolBinding.release.Rustc),
    [IO.Path]::GetDirectoryName($toolBinding.release.Node),
    [IO.Path]::GetDirectoryName($toolBinding.release.Git),
    [IO.Path]::GetDirectoryName($toolBinding.release.Perl),
    [IO.Path]::GetDirectoryName($toolBinding.cargoAudit)
  )
  $script:QvNpmUserConfigPath = [string]$sourceCustody.Snapshot.NpmUserConfig
  $script:QvNpmGlobalConfigPath = [string]$sourceCustody.Snapshot.NpmGlobalConfig

  $initialState = [pscustomobject]@{
    head = $InternalSourceCommit; tree = $InternalSourceTree; branch = $InternalSourceBranch
  }
  $snapshot = $sourceCustody.Inventory
  $readLocks = @($sourceCustody.ReadLocks)
  $advisoryDbState = [pscustomobject]@{ head = $InternalAdvisoryCommit; tree = $InternalAdvisoryTree }
  $advisorySnapshot = $advisoryCustody.Inventory
  $advisoryReadLocks = @($advisoryCustody.ReadLocks)
  $advisoryDb = $resolvedAdvisoryWorktree
  $packageLockSha256 = (Get-FileHash -LiteralPath (Join-Path $repoRoot 'package-lock.json') -Algorithm SHA256).Hash.ToLowerInvariant()
  $cargoLockSha256 = (Get-FileHash -LiteralPath (Join-Path $repoRoot 'Cargo.lock') -Algorithm SHA256).Hash.ToLowerInvariant()
  $buildInputEvidence = Get-CodeHangarBuildInputEvidence -Custody $buildInputCustody
  if ([string]$buildInputEvidence.runtime_closure_sha256 -cne
        [string]$toolchainCustody.RuntimeClosure.ContractSha256 -or
      [long]$buildInputEvidence.runtime_closure_file_count -ne
        [long]$toolchainCustody.RuntimeClosure.Count -or
      [string]$buildInputEvidence.npm_runtime_sha256 -cne
        [string]$toolchainCustody.RuntimeClosure.NpmContractSha256 -or
      [long]$buildInputEvidence.npm_runtime_file_count -ne
        [long]$toolchainCustody.RuntimeClosure.NpmFileCount) {
    throw 'The /3 build-input runtime closure differs from the continuously held toolchain custody.'
  }
  $binding = [pscustomobject]@{
    sourceHead = $initialState.head
    sourceTree = $initialState.tree
    sourceBranch = $initialState.branch
    trackedFilesSha256 = $snapshot.trackedFilesSha256
    sourceCommitBlobInventorySha256 = $snapshot.commitBlobInventorySha256
    sourceGitObjectFormat = $snapshot.objectFormat
    trackedFileCount = $snapshot.count
    readLockCount = $readLocks.Count
    packageLockSha256 = $packageLockSha256
    cargoLockSha256 = $cargoLockSha256
    toolchainContractSha256 = $outerToolchainContract
    pwshSha256 = $toolBinding.pwshSha256
    npmCliSha256 = $toolBinding.npmCliSha256
    cargoAuditExecutableSha256 = $toolBinding.cargoAuditExecutableSha256
    webView2InstallerSha256 = $toolBinding.webView2InstallerSha256
    cargoAdvisoryDbHead = $advisoryDbState.head
    cargoAdvisoryDbTree = $advisoryDbState.tree
    cargoAdvisoryDbTrackedFilesSha256 = $advisorySnapshot.trackedFilesSha256
    cargoAdvisoryDbCommitBlobInventorySha256 = $advisorySnapshot.commitBlobInventorySha256
    cargoAdvisoryDbGitObjectFormat = $advisorySnapshot.objectFormat
    cargoAdvisoryDbTrackedFileCount = $advisorySnapshot.count
    cargoAdvisoryDbReadLockCount = $advisoryReadLocks.Count
    buildInputContractSha256 = [string]$buildInputEvidence.contract_sha256
    dependencyTreeSha256 = [string]$buildInputEvidence.dependency_sha256
    dependencyFileCount = [long]$buildInputEvidence.dependency_file_count
    runtimeClosureSha256 = [string]$buildInputEvidence.runtime_closure_sha256
    runtimeClosureFileCount = [long]$buildInputEvidence.runtime_closure_file_count
    npmRuntimeClosureSha256 = [string]$buildInputEvidence.npm_runtime_sha256
    npmRuntimeFileCount = [long]$buildInputEvidence.npm_runtime_file_count
    buildInputs = $buildInputEvidence
  }
  $custodyAssertionParameters = @{
    SourceCustody = $sourceCustody
    AdvisoryCustody = $advisoryCustody
    ToolchainCustody = $toolchainCustody
    Toolchain = $toolchain
    ExtraToolCustody = $extraToolCustody
    BuildInputCustody = $buildInputCustody
  }
  Assert-QvExactCampaignCustody @custodyAssertionParameters -RehashSource
  [void](New-QvEvidenceDirectory -Path $resolvedEvidenceDir)
  Assert-FixedLocalPathChain -Path $resolvedEvidenceDir -Label 'The new QA validation evidence directory' -RequireExisting
  $script:QvFailureDiagnosticBase = [IO.Path]::GetFullPath($resolvedEvidenceDir).TrimEnd([IO.Path]::DirectorySeparatorChar)

  $script:QvChildFailureStage = 'local_ci'
  # The sanitized child environment carries no USERPROFILE/HOME, but the product's local Git
  # reader, its connected-app home check and the MCP server's Roaming AppData known-folder lookup
  # (and their tests) need a verified user folder. Local CI gets a fresh, empty one inside the
  # child's own TEMP -- never the person's profile -- for this block only. Windows resolves the
  # Roaming AppData known folder only when that directory exists.
  $childTempForHome = [string](Get-QvAllowlistedChildEnvironment -ExecutablePath $toolBinding.pwsh)['TEMP']
  $childHome = Join-Path $childTempForHome ('ch-home-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
  if (Test-Path -LiteralPath $childHome) { throw 'The local CI home directory already exists.' }
  [void][IO.Directory]::CreateDirectory((Join-Path $childHome 'AppData\Roaming'))
  Assert-FixedLocalPathChain -Path $childHome -Label 'The local CI home directory' -RequireExisting
  $script:QvChildHomeDirectory = $childHome
  $localCiPath = Join-Path $resolvedEvidenceDir 'local-ci.log'
  $localPendingPath = "$localCiPath.pending-$([guid]::NewGuid().ToString('N'))"
  $localStream = $null
  try {
    $localStream = Open-QvNewFileStream -Path $localPendingPath
    Write-QvBindingHeader -Stream $localStream -Binding $binding
    $script:QvChildFailureStage = 'local_ci_preflight'
    Invoke-QvTextCommand -Name 'localPreflight' -FilePath $toolBinding.pwsh -WorkingDirectory $repoRoot -LogStream $localStream `
      -TimeoutMilliseconds 600000 -MaximumStdoutBytes 4194304 -MaximumStderrBytes 4194304 `
      -Arguments @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', 'scripts\package-local.ps1', '-PreflightOnly', '-WebView2InstallerPath', $resolvedWebView2)
    $script:QvChildFailureStage = 'local_ci_measure'
    Invoke-QvTextCommand -Name 'agentAutomationMeasure' -FilePath $toolBinding.pwsh -WorkingDirectory $repoRoot -LogStream $localStream `
      -TimeoutMilliseconds 5400000 -MaximumStdoutBytes 12582912 -MaximumStderrBytes 12582912 `
      -Arguments @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', 'scripts\local-ci.ps1', '-AgentAutomation', '-Measure', '-WebView2InstallerPath', $resolvedWebView2)
    $script:QvChildFailureStage = 'local_ci_perf'
    Invoke-QvTextCommand -Name 'agentAutomationPerfGate' -FilePath $toolBinding.pwsh -WorkingDirectory $repoRoot -LogStream $localStream `
      -TimeoutMilliseconds 5400000 -MaximumStdoutBytes 12582912 -MaximumStderrBytes 12582912 `
      -Arguments @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', 'scripts\local-ci.ps1', '-AgentAutomation', '-PerfGate', '-PerfRequireCurrentSource', '-WebView2InstallerPath', $resolvedWebView2)
    $script:QvChildFailureStage = 'local_ci'
    $localStream.Dispose()
    $localStream = $null
    $script:QvChildFailureStage = 'local_ci'
    $localValidation = Complete-QvTextEvidence -Name 'localCi' -PendingPath $localPendingPath -OutputPath $localCiPath -Binding $binding
  } catch {
    if ($null -ne $localStream) {
      $localStream.Dispose()
      $localStream = $null
    }
    if (Test-Path -LiteralPath $localPendingPath -PathType Leaf) { [IO.File]::Delete($localPendingPath) }
    throw
  } finally {
    if ($null -ne $localStream) { $localStream.Dispose() }
    $script:QvChildHomeDirectory = $null
  }
  $localEvidence = $localValidation.evidence
  $localContent = $localValidation.content

  $script:QvChildFailureStage = 'connector_build'
  Remove-QvGeneratedDirectory -RepoRoot $repoRoot -RelativePath 'apps\desktop\dist'
  if (Test-Path -LiteralPath (Join-Path $repoRoot 'apps\desktop\dist')) {
    throw 'The Connector build did not begin from a fresh frontend output path.'
  }
  $connectorPath = Join-Path $resolvedEvidenceDir 'connector-build.log'
  $connectorPendingPath = "$connectorPath.pending-$([guid]::NewGuid().ToString('N'))"
  $connectorStream = $null
  try {
    $connectorStream = Open-QvNewFileStream -Path $connectorPendingPath
    Write-QvBindingHeader -Stream $connectorStream -Binding $binding
    Invoke-QvTextCommand -Name 'connectorBuild' -FilePath $toolBinding.release.Node -WorkingDirectory $repoRoot -LogStream $connectorStream `
      -TimeoutMilliseconds 2700000 -MaximumStdoutBytes 25165824 -MaximumStderrBytes 25165824 `
      -Arguments @($toolBinding.npmCli, '--offline', '--ignore-scripts', '--workspace', 'apps/desktop', 'run', 'build:connector')
    $connectorStream.Dispose()
    $connectorStream = $null
    $connectorValidation = Complete-QvTextEvidence -Name 'connectorBuild' -PendingPath $connectorPendingPath -OutputPath $connectorPath -Binding $binding
  } catch {
    if ($null -ne $connectorStream) {
      $connectorStream.Dispose()
      $connectorStream = $null
    }
    if (Test-Path -LiteralPath $connectorPendingPath -PathType Leaf) { [IO.File]::Delete($connectorPendingPath) }
    throw
  } finally {
    if ($null -ne $connectorStream) { $connectorStream.Dispose() }
  }
  $connectorEvidence = $connectorValidation.evidence
  $connectorContent = $connectorValidation.content

  $script:QvChildFailureStage = 'npm_audit'
  $npmPath = Join-Path $resolvedEvidenceDir 'npm-audit.json'
  $npmPending = Invoke-QvRawCommand -Name 'npmAuditVulnerabilities' -FilePath $toolBinding.release.Node -WorkingDirectory $repoRoot -OutputPath $npmPath -EnableNpmAudit `
    -TimeoutMilliseconds 900000 -MaximumStdoutBytes 67108864 -MaximumStderrBytes 8388608 `
    -Arguments @($toolBinding.npmCli, 'audit', '--offline', '--ignore-scripts', '--json', '--audit-level=info')
  $npmValidation = Complete-QvRawEvidence -Name 'npmAuditVulnerabilities' -PendingPath $npmPending -OutputPath $npmPath -Binding $binding

  $script:QvChildFailureStage = 'cargo_audit'
  $cargoPath = Join-Path $resolvedEvidenceDir 'cargo-audit.json'
  Assert-QvTrackedReadLocks -Snapshot $advisorySnapshot -Locks $advisoryReadLocks
  $preAuditAdvisoryDbState = Get-QvCommittedState -RepoRoot $advisoryDb -GitExecutable $toolBinding.release.Git -Label 'Pre-audit cargo-audit advisory database'
  if ($preAuditAdvisoryDbState.head -cne $advisoryDbState.head -or $preAuditAdvisoryDbState.tree -cne $advisoryDbState.tree) {
    throw 'The cargo-audit advisory database changed before the audit command.'
  }
  $cargoPending = Invoke-QvRawCommand -Name 'cargoAuditVulnerabilities' -FilePath $toolBinding.cargoAudit -WorkingDirectory $repoRoot -OutputPath $cargoPath `
    -TimeoutMilliseconds 900000 -MaximumStdoutBytes 67108864 -MaximumStderrBytes 8388608 `
    -Arguments @('audit', '--db', $advisoryDb, '--json', '--no-fetch', '--file', 'Cargo.lock')
  $cargoValidation = Complete-QvRawEvidence -Name 'cargoAuditVulnerabilities' -PendingPath $cargoPending -OutputPath $cargoPath -Binding $binding
  if ($null -ne $cargoValidation.content.advisoryDatabaseCommit -and
      [string]$cargoValidation.content.advisoryDatabaseCommit -cne $advisoryDbState.head) {
    throw 'The raw cargo-audit report does not name the exact clean advisory database HEAD used by this campaign.'
  }
  $finalAdvisoryDbState = Get-QvCommittedState -RepoRoot $advisoryDb -GitExecutable $toolBinding.release.Git -Label 'Final cargo-audit advisory database'
  if ($finalAdvisoryDbState.head -cne $advisoryDbState.head -or $finalAdvisoryDbState.tree -cne $advisoryDbState.tree) {
    throw 'The cargo-audit advisory database changed during the QA validation campaign.'
  }

  $script:QvChildFailureStage = 'receipt_prepare'
  Assert-QvExactCampaignCustody @custodyAssertionParameters -RehashSource
  $evidenceRecords = [ordered]@{
    localCi = [ordered]@{ path = 'local-ci.log'; sha256 = $localEvidence.sha256 }
    connectorBuild = [ordered]@{ path = 'connector-build.log'; sha256 = $connectorEvidence.sha256 }
    npmAuditVulnerabilities = [ordered]@{ path = 'npm-audit.json'; sha256 = $npmValidation.evidence.sha256 }
    cargoAuditVulnerabilities = [ordered]@{ path = 'cargo-audit.json'; sha256 = $cargoValidation.evidence.sha256 }
  }
  $boundFiles = [ordered]@{
    localCi = [ordered]@{ bytes = $localEvidence.length; sha256 = $localEvidence.sha256 }
    connectorBuild = [ordered]@{ bytes = $connectorEvidence.length; sha256 = $connectorEvidence.sha256 }
    npmAuditVulnerabilities = [ordered]@{ bytes = $npmValidation.evidence.length; sha256 = $npmValidation.evidence.sha256 }
    cargoAuditVulnerabilities = [ordered]@{ bytes = $cargoValidation.evidence.length; sha256 = $cargoValidation.evidence.sha256 }
  }
  $receipt = [ordered]@{
    schema = 'codehangar/qa-validation-receipt/3'
    sourceHead = $initialState.head
    sourceTree = $initialState.tree
    companion_bindings = [ordered]@{
      sourceHead = $initialState.head
      sourceTree = $initialState.tree
      sourceBranch = $initialState.branch
      trackedFilesSha256 = $snapshot.trackedFilesSha256
      sourceCommitBlobInventorySha256 = $snapshot.commitBlobInventorySha256
      sourceGitObjectFormat = $snapshot.objectFormat
      trackedFileCount = $snapshot.count
      readLockCount = $readLocks.Count
      readLocksHeldThroughout = $true
      sourceSnapshotMode = 'exact-commit-blob-verified-detached-worktree'
      sourceWorktreeRemovedBeforeReceiptPublication = $true
      packageLockSha256 = $packageLockSha256
      cargoLockSha256 = $cargoLockSha256
      toolchainContractSha256 = $outerToolchainContract
      pwshSha256 = $toolBinding.pwshSha256
      npmCliSha256 = $toolBinding.npmCliSha256
      cargoAuditExecutableSha256 = $toolBinding.cargoAuditExecutableSha256
      toolTrustBoundary = 'hash-bound local tools and runtime closures; authorship not authenticated'
      runtimeClosureSha256 = $binding.runtimeClosureSha256
      runtimeClosureFileCount = $binding.runtimeClosureFileCount
      npmRuntimeClosureSha256 = $binding.npmRuntimeClosureSha256
      npmRuntimeFileCount = $binding.npmRuntimeFileCount
      toolCustodyHeldThroughReceiptPublication = $true
      buildInputContractSha256 = $binding.buildInputContractSha256
      dependencyTreeSha256 = $binding.dependencyTreeSha256
      dependencyFileCount = $binding.dependencyFileCount
      buildInputs = $buildInputEvidence
      cargoAdvisoryDbHead = $advisoryDbState.head
      cargoAdvisoryDbTree = $advisoryDbState.tree
      cargoAdvisoryDbTrackedFilesSha256 = $advisorySnapshot.trackedFilesSha256
      cargoAdvisoryDbCommitBlobInventorySha256 = $advisorySnapshot.commitBlobInventorySha256
      cargoAdvisoryDbGitObjectFormat = $advisorySnapshot.objectFormat
      cargoAdvisoryDbTrackedFileCount = $advisorySnapshot.count
      cargoAdvisoryDbReadLockCount = $advisoryReadLocks.Count
      cargoAdvisoryDbReadLocksHeldThroughout = $true
      cargoAdvisoryDbSnapshotMode = 'exact-commit-blob-verified-detached-worktree'
      cargoAdvisoryDbWorktreeRemovedBeforeReceiptPublication = $true
      cargoAuditReportedDbCommit = $cargoValidation.content.advisoryDatabaseCommit
      webView2InstallerSha256 = $toolBinding.webView2InstallerSha256
      npmAuditNetworkMode = 'package-manager-offline-only'
      cargoAuditNetworkMode = 'package-manager-offline-only'
      networkEnforcement = 'package-manager-offline-only; OS egress not proven'
      evidence = $boundFiles
    }
    results = [ordered]@{
      localCi = 'passed'
      connectorBuild = 'passed'
      npmAuditVulnerabilities = 0
      cargoAuditVulnerabilities = 0
    }
    evidence = $evidenceRecords
  }
  $receiptBytes = $script:QvUtf8NoBom.GetBytes(($receipt | ConvertTo-Json -Depth 12) + "`n")

  $receiptDocument = $null
  try {
    $receiptDocument = Open-QvJsonDocument -Bytes $receiptBytes -Label 'The generated QA validation receipt'
    Assert-QvGeneratedReceiptDocument -Document $receiptDocument `
      -ExpectedSourceHead $initialState.head -ExpectedSourceTree $initialState.tree `
      -ExpectedBindings $binding -ExpectedEvidenceBindings $boundFiles `
      -ExpectedCargoAuditReportedDbCommit $cargoValidation.content.advisoryDatabaseCommit
  } finally {
    if ($null -ne $receiptDocument) { $receiptDocument.Dispose() }
  }
  $names = @(Get-ChildItem -LiteralPath $resolvedEvidenceDir -Force | ForEach-Object { $_.Name })
  $expectedNames = @('local-ci.log', 'connector-build.log', 'npm-audit.json', 'cargo-audit.json')
  [Array]::Sort($names, [StringComparer]::OrdinalIgnoreCase)
  [Array]::Sort($expectedNames, [StringComparer]::OrdinalIgnoreCase)
  if (($names -join "`n") -cne ($expectedNames -join "`n") -or
      (Test-Path -LiteralPath (Join-Path $resolvedEvidenceDir 'validation-receipt.json'))) {
    throw 'The child evidence directory is not exactly four companions before pending receipt creation.'
  }
  $pendingReceiptCustody = Write-QvPendingReceipt -Path $pendingReceiptPath -Bytes $receiptBytes
} catch {
  $childFailureExitCode = Get-QvChildStageExitCode -Stage $script:QvChildFailureStage
  Save-QvFailureException -Stage $script:QvChildFailureStage -ErrorRecord $_
} finally {
  $script:QvChildFailureStage = 'cleanup'
  if ($null -ne $buildInputCustody) {
    try {
      Close-CodeHangarReleaseBuildInputCustody -Custody $buildInputCustody
      $buildInputCustody = $null
    } catch { $childCleanupFailed = $true }
  }
  if ($null -ne $advisoryCustody -and -not [bool]$advisoryCustody.Released) {
    try { Close-QvDetachedWorktreeCustody -Custody $advisoryCustody } catch { $childCleanupFailed = $true }
  }
  if ($null -ne $sourceCustody -and -not [bool]$sourceCustody.Released) {
    try { Close-QvDetachedWorktreeCustody -Custody $sourceCustody } catch { $childCleanupFailed = $true }
  }
  try { Close-CodeHangarExactFileCustody -Custody $extraToolCustody } catch { $childCleanupFailed = $true }
  try { Close-CodeHangarReleaseToolchainCustody -Custody $toolchainCustody } catch { $childCleanupFailed = $true }
  if ($null -ne $pendingReceiptCustody) {
    if ($null -ne $childFailureExitCode -or $childCleanupFailed) {
      try { Close-QvPendingReceiptCustody -Custody $pendingReceiptCustody -Remove }
      catch { $childCleanupFailed = $true }
    } else {
      try { Close-QvPendingReceiptCustody -Custody $pendingReceiptCustody }
      catch { $childCleanupFailed = $true }
    }
  }
  $script:QvBoundChildEnvironment = $null
  $script:QvNpmUserConfigPath = $null
  $script:QvNpmGlobalConfigPath = $null
}
if ($null -ne $childFailureExitCode -or $childCleanupFailed) {
  if ($null -ne $childFailureExitCode) { exit $childFailureExitCode }
  exit (Get-QvChildStageExitCode -Stage 'cleanup')
}
exit $script:QvChildSuccessSentinel
