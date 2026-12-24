[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$qaRepo = Split-Path -Parent $PSScriptRoot
$qaWrapper = Join-Path $PSScriptRoot 'acceptance-v011.ps1'
$qaHelper = Join-Path $PSScriptRoot 'acceptance-test-evidence.ps1'
if (Test-Path -LiteralPath $qaHelper) { . $qaHelper }

$qaCommonPath = Join-Path $PSScriptRoot 'packaging-common.ps1'
$qaCommonTokens = $null
$qaCommonParseErrors = $null
$qaCommonAst = [Management.Automation.Language.Parser]::ParseFile(
  $qaCommonPath,
  [ref]$qaCommonTokens,
  [ref]$qaCommonParseErrors
)
if ($qaCommonParseErrors.Count) { throw ($qaCommonParseErrors | Out-String) }
$qaFixedPathFunction = @($qaCommonAst.FindAll({
  param($node)
  $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
  $node.Name -eq 'Assert-FixedLocalPathChain'
}, $true))
if ($qaFixedPathFunction.Count -ne 1) {
  throw 'Expected the actual fixed-local path-chain function exactly once.'
}
. ([scriptblock]::Create($qaFixedPathFunction[0].Extent.Text))
$qaReleaseGitTokens = $null
$qaReleaseGitErrors = $null
$qaReleaseGitAst = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot 'release-git.ps1'), [ref]$qaReleaseGitTokens, [ref]$qaReleaseGitErrors)
if ($qaReleaseGitErrors.Count) { throw 'The shared release path helper does not parse.' }
$qaPathInsideFunction = @($qaReleaseGitAst.FindAll({
  param($node)
  $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -ceq 'Test-CodeHangarPathInside'
}, $true))
if ($qaPathInsideFunction.Count -ne 1) { throw 'Expected the actual path-containment function exactly once.' }
. ([scriptblock]::Create($qaPathInsideFunction[0].Extent.Text))

# Load only the real function declaration, never the acceptance script's lanes,
# environment setup, native commands, profiles or manifest side effects.
$qaTokens = $null
$qaParseErrors = $null
$qaAst = [Management.Automation.Language.Parser]::ParseFile($qaWrapper, [ref]$qaTokens, [ref]$qaParseErrors)
if ($qaParseErrors.Count) { throw ($qaParseErrors | Out-String) }
$qaFunction = @($qaAst.FindAll({
  param($node)
  $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Invoke-AcceptanceStep'
}, $true))
if ($qaFunction.Count -ne 1) { throw 'Expected the actual acceptance step function exactly once.' }
. ([scriptblock]::Create($qaFunction[0].Extent.Text))
$qaBaselineEvidenceFunctionNames = @(
  'Assert-AcceptanceJsonPropertySet'
  'Assert-AcceptanceUniqueJsonProperties'
  'ConvertFrom-AcceptanceStrictUtf8Bytes'
  'Get-AcceptanceUtf8Sha256'
  'Get-AcceptanceLockedFileEvidence'
  'Open-AcceptanceArtifactCustody'
  'Initialize-AcceptanceNativeProcessBoundary'
  'Protect-AcceptanceEvidenceText'
  'Write-AcceptanceEvidenceLog'
  'New-AcceptanceChildEnvironment'
  'Invoke-AcceptanceBoundedProcess'
  'Assert-AcceptanceBaselineQaEvidence'
)
foreach ($functionName in $qaBaselineEvidenceFunctionNames) {
  $definitions = @($qaAst.FindAll({
    param($node)
    $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
    $node.Name -eq $functionName
  }, $true))
  if ($definitions.Count -ne 1) {
    throw "Expected the Baseline evidence function '$functionName' exactly once."
  }
  . ([scriptblock]::Create($definitions[0].Extent.Text))
}

$qaRuntimeMeasurePath = Join-Path $PSScriptRoot 'measure-runtime.ps1'
$qaRuntimeMeasureTokens = $null
$qaRuntimeMeasureErrors = $null
$qaRuntimeMeasureAst = [Management.Automation.Language.Parser]::ParseFile(
  $qaRuntimeMeasurePath,
  [ref]$qaRuntimeMeasureTokens,
  [ref]$qaRuntimeMeasureErrors
)
if ($qaRuntimeMeasureErrors.Count) { throw ($qaRuntimeMeasureErrors | Out-String) }
$qaRuntimeCustodyFunctions = @($qaRuntimeMeasureAst.FindAll({
  param($node)
  $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
  $node.Name -eq 'Open-RuntimeExecutableCustody'
}, $true))
if ($qaRuntimeCustodyFunctions.Count -ne 1) {
  throw 'Expected the runtime executable custody function exactly once.'
}
. ([scriptblock]::Create($qaRuntimeCustodyFunctions[0].Extent.Text))

$qaMcpSmokePath = Join-Path $PSScriptRoot 'mcp-fixture-smoke.ps1'
$qaMcpSmokeTokens = $null
$qaMcpSmokeErrors = $null
$qaMcpSmokeAst = [Management.Automation.Language.Parser]::ParseFile(
  $qaMcpSmokePath,
  [ref]$qaMcpSmokeTokens,
  [ref]$qaMcpSmokeErrors
)
if ($qaMcpSmokeErrors.Count) { throw ($qaMcpSmokeErrors | Out-String) }
foreach ($functionName in @(
    'Resolve-McpEvidenceBoundRuntimePaths',
    'Assert-McpCallerBoundRuntimeCustody'
  )) {
  $definitions = @($qaMcpSmokeAst.FindAll({
    param($node)
    $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
    $node.Name -eq $functionName
  }, $true))
  if ($definitions.Count -ne 1) {
    throw "Expected the MCP runtime binding function '$functionName' exactly once."
  }
  . ([scriptblock]::Create($definitions[0].Extent.Text))
}

$qaTempParent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\')
$qaTestRoot = Join-Path $qaTempParent ('codehangar-acceptance-guard-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $qaTestRoot -ErrorAction Stop | Out-Null
$qaSavedExit = $global:LASTEXITCODE
$qaChecks = [Collections.Generic.List[object]]::new()
$script:repoRoot = $qaRepo
$script:EvidenceDir = $qaTestRoot
$script:results = [Collections.Generic.List[object]]::new()
$script:acceptanceTrustedPathDirectories = @()
$script:acceptanceBaseEnvironment = @{}
$script:acceptanceNativeBuildEnvironment = @{}
$script:acceptanceNativeCompilerHelperPath = $null

function Assert-QaEqual {
  param($Actual, $Expected)
  if ($Actual -ne $Expected) { throw "Expected '$Expected', got '$Actual'." }
}

function Get-QaLiteralArrayValues {
  param(
    [Parameter(Mandatory = $true)]$ScriptAst,
    [Parameter(Mandatory = $true)][string]$VariableName
  )
  $assignments = @($ScriptAst.FindAll({
    param($node)
    $node -is [Management.Automation.Language.AssignmentStatementAst] -and
    $node.Left.Extent.Text -eq ('$' + $VariableName)
  }, $true))
  if ($assignments.Count -ne 1) { throw "Expected one literal assignment for `$$VariableName." }
  @($assignments[0].Right.FindAll({
    param($node)
    $node -is [Management.Automation.Language.StringConstantExpressionAst]
  }, $true) | ForEach-Object Value)
}

function Test-QaCase {
  param([string]$Name, [scriptblock]$Check)
  try {
    & $Check
    $qaChecks.Add([pscustomobject]@{ name = $Name; passed = $true })
  } catch {
    $qaChecks.Add([pscustomobject]@{ name = $Name; passed = $false; error = $_.Exception.Message })
  }
}

function Invoke-QaTranscript {
  param([string]$Transcript, [bool]$ShouldPass, [int]$NativeExit = 0, [int]$ExpectedPassedTests = 0)
  $script:qaTranscript = $Transcript
  $script:qaNativeExit = $NativeExit
  $script:results.Clear()
  $actualBoundary = (Get-Command Invoke-AcceptanceBoundedProcess -CommandType Function).ScriptBlock
  $transcriptLog = Join-Path $script:EvidenceDir 'synthetic-cargo-test.log'
  if (Test-Path -LiteralPath $transcriptLog) {
    Remove-Item -LiteralPath $transcriptLog -Force
  }
  $caught = $null
  try {
    Set-Item -LiteralPath Function:\Invoke-AcceptanceBoundedProcess -Value {
      [pscustomobject]@{
        ExitCode = $script:qaNativeExit
        Stdout = $script:qaTranscript
        Stderr = ''
        ElapsedMilliseconds = 1
        ActiveProcessesAtCompletion = 0
      }
    }
    Invoke-AcceptanceStep `
      -Name 'Synthetic cargo test' `
      -ExpectedPassedTests $ExpectedPassedTests `
      -DisplayCommand 'cargo test -p synthetic -- --exact' `
      -FilePath (Get-Process -Id $PID).Path `
      -Arguments @('-NoProfile') | Out-Null
  } catch { $caught = $_ } finally {
    Set-Item -LiteralPath Function:\Invoke-AcceptanceBoundedProcess -Value $actualBoundary
  }
  Assert-QaEqual $script:results.Count 1
  Assert-QaEqual ($null -eq $caught) $ShouldPass
  Assert-QaEqual $script:results[0].status $(if ($ShouldPass) { 'PASS' } else { 'FAIL' })
  if (-not $ShouldPass -and $script:results[0].exitCode -eq 0) { throw 'A refused step needs a failing exit code.' }
  if ($ShouldPass) {
    Assert-QaEqual $script:results[0].testEvidence.format 'rust-libtest'
    if ($script:results[0].testEvidence.passed -lt 1) { throw 'A passing step must retain its executed test count.' }
  } else {
    if (-not $script:results[0].failureReason) { throw 'A failed step must retain its factual reason.' }
  }
}

function Write-QaUtf8File {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Text
  )
  [IO.File]::WriteAllText($Path, $Text, [Text.UTF8Encoding]::new($false))
}

function Get-QaFileSha256 {
  param([Parameter(Mandatory = $true)][string]$Path)
  $stream = [IO.File]::Open($Path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
  try {
    $sha = [Security.Cryptography.SHA256]::Create()
    try { return [Convert]::ToHexString($sha.ComputeHash($stream)).ToLowerInvariant() }
    finally { $sha.Dispose() }
  } finally {
    $stream.Dispose()
  }
}

function New-QaBaselineEvidenceFixture {
  param(
    [scriptblock]$MutateReceipt,
    [scriptblock]$MutateFiles,
    [scriptblock]$MutateRun
  )

  $fixtureDirectory = Join-Path $qaTestRoot ('baseline-receipt-' + [guid]::NewGuid().ToString('N'))
  [void][IO.Directory]::CreateDirectory($fixtureDirectory)
  $head = '11' * 20
  $tree = '22' * 20
  $branch = 'fixture-main'
  $webView2Sha256 = '33' * 32
  $trackedFilesSha256 = '44' * 32
  $evidenceContents = [ordered]@{
    localCi = [pscustomobject]@{ path = 'local-ci.log'; text = "Local CI passed.`n" }
    connectorBuild = [pscustomobject]@{ path = 'connector-build.log'; text = "Connector build passed.`n" }
    npmAuditVulnerabilities = [pscustomobject]@{ path = 'npm-audit.json'; text = "{`"metadata`":{`"vulnerabilities`":{`"total`":0}}}`n" }
    cargoAuditVulnerabilities = [pscustomobject]@{ path = 'cargo-audit.json'; text = "{`"vulnerabilities`":{`"found`":false}}`n" }
  }
  $evidenceRecords = [ordered]@{}
  $boundEvidence = [ordered]@{}
  foreach ($name in $evidenceContents.Keys) {
    $entry = $evidenceContents[$name]
    $path = Join-Path $fixtureDirectory $entry.path
    Write-QaUtf8File -Path $path -Text $entry.text
    $item = Get-Item -LiteralPath $path
    $sha256 = Get-QaFileSha256 -Path $path
    $evidenceRecords[$name] = [ordered]@{ path = $entry.path; sha256 = $sha256 }
    $boundEvidence[$name] = [ordered]@{ bytes = [long]$item.Length; sha256 = $sha256 }
  }

  $buildInputs = [ordered]@{
    schema = 'codehangar/release-build-inputs/3'
    cargo_home_mode = 'isolated-lockfile-materialized'
    cargo_config_state = 'absent-continuously-watched'
    target_mode = 'fresh-random-source-snapshot'
    runtime_closure_file_count = 3
    runtime_closure_sha256 = '4c' * 32
    npm_runtime_file_count = 3
    npm_runtime_sha256 = '4d' * 32
    source_cargo_home_path_sha256 = '60' * 32
    cargo_cache_file_count = 2
    cargo_cache_sha256 = '61' * 32
    cargo_index_file_count = 2
    cargo_index_sha256 = '62' * 32
    cargo_source_file_count = 2
    cargo_source_sha256 = '63' * 32
    dependency_file_count = 4
    dependency_sha256 = '4f' * 32
    npm_config_sha256 = '64' * 32
    rust_sysroot_path_sha256 = '65' * 32
    rust_sysroot_file_count = 2
    rust_sysroot_sha256 = '66' * 32
    msvc_root_path_sha256 = '67' * 32
    msvc_file_count = 2
    msvc_sha256 = '68' * 32
    windows_sdk_root_path_sha256 = '69' * 32
    windows_sdk_version = '10.0.26100.0'
    windows_sdk_file_count = 2
    windows_sdk_sha256 = '6a' * 32
    nsis_file_count = 2
    nsis_sha256 = '6b' * 32
    compiler_sha256 = '6c' * 32
    linker_sha256 = '6d' * 32
    librarian_sha256 = '6e' * 32
    resource_compiler_sha256 = '6f' * 32
    manifest_tool_sha256 = '70' * 32
    environment_sha256 = '71' * 32
  }
  $buildInputs['contract_sha256'] = Get-AcceptanceUtf8Sha256 `
    -Text ($buildInputs | ConvertTo-Json -Compress)

  $receipt = [ordered]@{
    schema = 'codehangar/qa-validation-receipt/3'
    sourceHead = $head
    sourceTree = $tree
    companion_bindings = [ordered]@{
      sourceHead = $head
      sourceTree = $tree
      sourceBranch = $branch
      trackedFilesSha256 = $trackedFilesSha256
      sourceCommitBlobInventorySha256 = '45' * 32
      sourceGitObjectFormat = 'sha1'
      trackedFileCount = 2
      readLockCount = 2
      readLocksHeldThroughout = $true
      sourceSnapshotMode = 'exact-commit-blob-verified-detached-worktree'
      sourceWorktreeRemovedBeforeReceiptPublication = $true
      packageLockSha256 = '46' * 32
      cargoLockSha256 = '47' * 32
      toolchainContractSha256 = '48' * 32
      pwshSha256 = '49' * 32
      npmCliSha256 = '4a' * 32
      cargoAuditExecutableSha256 = '4b' * 32
      toolTrustBoundary = 'hash-bound local tools and runtime closures; authorship not authenticated'
      runtimeClosureSha256 = '4c' * 32
      runtimeClosureFileCount = 3
      npmRuntimeClosureSha256 = '4d' * 32
      npmRuntimeFileCount = 3
      toolCustodyHeldThroughReceiptPublication = $true
      buildInputContractSha256 = $buildInputs.contract_sha256
      dependencyTreeSha256 = '4f' * 32
      dependencyFileCount = 4
      buildInputs = $buildInputs
      cargoAdvisoryDbHead = '55' * 20
      cargoAdvisoryDbTree = '56' * 20
      cargoAdvisoryDbTrackedFilesSha256 = '57' * 32
      cargoAdvisoryDbCommitBlobInventorySha256 = '58' * 32
      cargoAdvisoryDbGitObjectFormat = 'sha1'
      cargoAdvisoryDbTrackedFileCount = 1
      cargoAdvisoryDbReadLockCount = 1
      cargoAdvisoryDbReadLocksHeldThroughout = $true
      cargoAdvisoryDbSnapshotMode = 'exact-commit-blob-verified-detached-worktree'
      cargoAdvisoryDbWorktreeRemovedBeforeReceiptPublication = $true
      cargoAuditReportedDbCommit = $null
      webView2InstallerSha256 = $webView2Sha256
      npmAuditNetworkMode = 'package-manager-offline-only'
      cargoAuditNetworkMode = 'package-manager-offline-only'
      networkEnforcement = 'package-manager-offline-only; OS egress not proven'
      evidence = $boundEvidence
    }
    results = [ordered]@{
      localCi = 'passed'
      connectorBuild = 'passed'
      npmAuditVulnerabilities = 0
      cargoAuditVulnerabilities = 0
    }
    evidence = $evidenceRecords
  }
  if ($null -ne $MutateReceipt) { & $MutateReceipt $receipt $fixtureDirectory }
  $receiptPath = Join-Path $fixtureDirectory 'validation-receipt.json'
  Write-QaUtf8File -Path $receiptPath -Text (($receipt | ConvertTo-Json -Depth 12) + "`n")

  $run = [ordered]@{
    schema = 'codehangar/qa-validation-run/2'
    evidenceDirectory = $fixtureDirectory
    receipt = $receiptPath
    receiptSha256 = Get-QaFileSha256 -Path $receiptPath
    sourceHead = $head
    sourceTree = $tree
    sourceBranch = $branch
    trackedFileCount = 2
    trackedFilesSha256 = $trackedFilesSha256
  }
  if ($null -ne $MutateRun) { & $MutateRun $run $fixtureDirectory }
  if ($null -ne $MutateFiles) { & $MutateFiles $fixtureDirectory $receiptPath }
  return [pscustomobject]@{
    Directory = $fixtureDirectory
    ReceiptPath = $receiptPath
    RunOutput = ($run | ConvertTo-Json -Compress -Depth 6)
    Head = $head
    Tree = $tree
    Branch = $branch
    WebView2Sha256 = $webView2Sha256
  }
}

function Assert-QaBaselineFixture {
  param(
    [Parameter(Mandatory = $true)]$Fixture,
    [Parameter(Mandatory = $true)][bool]$ShouldPass,
    [string]$Label = 'fixture'
  )

  $caught = $null
  $proof = $null
  try {
    $proof = Assert-AcceptanceBaselineQaEvidence `
      -RunOutput $Fixture.RunOutput `
      -EvidenceDirectory $Fixture.Directory `
      -ExpectedSourceHead $Fixture.Head `
      -ExpectedSourceTree $Fixture.Tree `
      -ExpectedSourceBranch $Fixture.Branch `
      -ExpectedWebView2Sha256 $Fixture.WebView2Sha256
  } catch {
    $caught = $_
  }
  if (($null -eq $caught) -ne $ShouldPass) {
    $detail = if ($null -eq $caught) { 'was accepted' } else { $caught.Exception.Message }
    throw "Baseline evidence $Label had an unexpected result: $detail"
  }
  if ($ShouldPass) {
    Assert-QaEqual $proof.schema 'codehangar/acceptance-baseline-proof/1'
    Assert-QaEqual $proof.runSchema 'codehangar/qa-validation-run/2'
    Assert-QaEqual $proof.receiptSchema 'codehangar/qa-validation-receipt/3'
    Assert-QaEqual $proof.sourceHead $Fixture.Head
    Assert-QaEqual $proof.sourceTree $Fixture.Tree
    if ($proof.receiptSha256 -cnotmatch '^[0-9a-f]{64}$') {
      throw 'The accepted Baseline proof omitted the final receipt hash.'
    }
  }
}

$qaPass = "running 1 test`ntest tests::synthetic ... ok`n`ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s`n"
$qaHostPwsh = (Get-Process -Id $PID).Path
$qaSystemRoot = [IO.Path]::GetFullPath([Environment]::GetEnvironmentVariable('SystemRoot', 'Process'))
$qaBoundaryPaths = @(
  [IO.Path]::GetDirectoryName($qaHostPwsh)
  (Join-Path $qaSystemRoot 'System32')
  $qaSystemRoot
)
$qaBoundaryBase = @{
  SystemRoot = $qaSystemRoot
  WINDIR = $qaSystemRoot
  COMSPEC = (Join-Path $qaSystemRoot 'System32\cmd.exe')
  PATHEXT = '.COM;.EXE;.BAT;.CMD'
  POWERSHELL_TELEMETRY_OPTOUT = '1'
}
try {
  Test-QaCase 'local CI runs this pure suite once as an unconditional Run-Step' {
    $ciTokens = $null
    $ciErrors = $null
    $ciAst = [Management.Automation.Language.Parser]::ParseFile(
      (Join-Path $PSScriptRoot 'local-ci.ps1'), [ref]$ciTokens, [ref]$ciErrors)
    if ($ciErrors.Count) { throw ($ciErrors | Out-String) }
    $calls = @($ciAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Run-Step' -and
      $node.Extent.Text -match 'acceptance-test-evidence\.test\.ps1'
    }, $true))
    Assert-QaEqual $calls.Count 1
    Assert-QaEqual $calls[0].Parent.Parent $ciAst.EndBlock
    $commands = @($calls[0].CommandElements | Where-Object {
      $_ -is [Management.Automation.Language.ScriptBlockExpressionAst]
    })
    Assert-QaEqual $commands.Count 1
    Assert-QaEqual $commands[0].ScriptBlock.EndBlock.Statements.Count 1
    # The step calls the resolved, absolute interpreter (`$pwsh`, pinned and Authenticode-checked
    # in local-ci.ps1) rather than a bare `pwsh` that PATH could shadow. Assert the guarantee, so
    # further hardening of the invocation does not need this pin rewritten.
    $stepText = $commands[0].ScriptBlock.EndBlock.Statements[0].Extent.Text.Trim()
    if ($stepText -notmatch '^&\s+\$pwsh\s+-NoProfile\s+-File\s+scripts/acceptance-test-evidence\.test\.ps1$') {
      throw "Expected the absolute-interpreter invocation, got '$stepText'."
    }
    $ciSource = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'local-ci.ps1') -Raw
    if ($ciSource -notmatch '\$pwsh\s*=\s*Resolve-CodeHangarReleaseExecutable\s+-Name\s+''pwsh''') {
      throw 'local-ci.ps1 must resolve $pwsh through Resolve-CodeHangarReleaseExecutable.'
    }
  }
  Test-QaCase 'every acceptance lane command uses the single bounded process step' {
    $steps = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Invoke-AcceptanceStep'
    }, $true))
    if ($steps.Count -lt 10) { throw 'Acceptance no longer exposes the expected lane command coverage.' }
    foreach ($step in $steps) {
      if ($step.Extent.Text -notmatch '-FilePath\b' -or
          $step.Extent.Text -notmatch '-Arguments\b' -or
          $step.Extent.Text -match '-Command\b') {
        throw "An acceptance lane bypasses the unified process step: $($step.Extent.Text)"
      }
      if ($step.Extent.Text -match '-FilePath\s+\$cargo\b' -and
          $step.Extent.Text -notmatch '-NativeBuildEnvironment\b') {
        throw "A direct Cargo lane omitted its explicit native-build profile: $($step.Extent.Text)"
      }
      if ($step.Extent.Text -match '-FilePath\s+\$pwsh\b' -and
          $step.Extent.Text -match '-NativeBuildEnvironment\b') {
        throw "A PowerShell wrapper received the direct Cargo native-build profile: $($step.Extent.Text)"
      }
    }
    $stepFunctions = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
      $node.Name -eq 'Invoke-AcceptanceStep'
    }, $true))
    Assert-QaEqual $stepFunctions.Count 1
    $boundaryCalls = @($stepFunctions[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Invoke-AcceptanceBoundedProcess'
    }, $true))
    Assert-QaEqual $boundaryCalls.Count 1
    $directLaneCommands = @($qaAst.EndBlock.FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.Extent.Text -match '^\s*&\s+\$(?:cargo|node|pwsh)\b'
    }, $true))
    Assert-QaEqual $directLaneCommands.Count 0
  }
  Test-QaCase 'McpHarness builds into one fresh target and keeps both artifacts under caller-bound custody' {
    $mcpBlocks = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.IfStatementAst] -and
      $node.Clauses.Item1.Extent.Text -eq '$Lane -contains "McpHarness"'
    }, $true))
    Assert-QaEqual $mcpBlocks.Count 1

    $buildSteps = @($mcpBlocks[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Invoke-AcceptanceStep' -and
      $node.Extent.Text -match '-Name\s+"Build connected-app sidecar and acceptance harness"'
    }, $true))
    $smokeSteps = @($mcpBlocks[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Invoke-AcceptanceStep' -and
      $node.Extent.Text -match '-Name\s+"MCP sentinel lifecycle harness"'
    }, $true))
    Assert-QaEqual $buildSteps.Count 1
    Assert-QaEqual $smokeSteps.Count 1
    $mcpText = $mcpBlocks[0].Extent.Text
    $buildText = $buildSteps[0].Extent.Text
    foreach ($fragment in @(
        '-FilePath $cargo',
        '-NativeBuildEnvironment',
        'cargo build --locked --offline --release -p code-hangar-mcp --bin code-hangar-mcp --example acceptance_fixture --target-dir <fresh-mcp-target>',
        "@('build','--locked','--offline','--release','-p','code-hangar-mcp','--bin','code-hangar-mcp','--example','acceptance_fixture','--target-dir',`$mcpTargetDir)"
      )) {
      if (-not $buildText.Contains($fragment)) {
        throw "The MCP current-source build omitted: $fragment"
      }
    }
    foreach ($fragment in @(
        "Join-Path `$EvidenceDir 'mcp-target'",
        "New-Item -ItemType Directory -Path `$mcpTargetDir -ErrorAction Stop",
        "Join-Path `$mcpTargetDir 'release\code-hangar-mcp.exe'",
        "Join-Path `$mcpTargetDir 'release\examples\acceptance_fixture.exe'",
        "'-ServerPath',`$mcpServerPath",
        "'-ExpectedServerSha256',`$mcpServerCustody.Sha256",
        "'-AcceptanceHarnessPath',`$mcpAcceptanceHarnessPath",
        "'-ExpectedAcceptanceHarnessSha256',`$mcpAcceptanceHarnessCustody.Sha256",
        '$mcpAcceptanceHarnessCustody.Stream.Dispose()',
        '$mcpServerCustody.Stream.Dispose()'
      )) {
      if (-not $mcpText.Contains($fragment)) {
        throw "The MCP fresh-target custody contract omitted: $fragment"
      }
    }
    if ($mcpText -match 'Join-Path\s+\$repoRoot\s+["'']target\\release' -or
        $mcpText -match 'Join-Path\s+\$repoRoot\s+["'']target/release') {
      throw 'McpHarness fell back to the shared repository release target.'
    }
    $custodyCalls = @($mcpBlocks[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Open-AcceptanceArtifactCustody'
    }, $true))
    Assert-QaEqual $custodyCalls.Count 2
    if ($buildSteps[0].Extent.StartOffset -ge $custodyCalls[0].Extent.StartOffset -or
        $custodyCalls[1].Extent.StartOffset -ge $smokeSteps[0].Extent.StartOffset) {
      throw 'McpHarness no longer builds, pins both artifacts and runs the child in that order.'
    }
    $custodyTry = @($mcpBlocks[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.TryStatementAst] -and
      $node.Body.Extent.Text -match 'MCP sentinel lifecycle harness' -and
      $null -ne $node.Finally
    }, $true))
    Assert-QaEqual $custodyTry.Count 1
    foreach ($disposeExpression in @(
        '$mcpAcceptanceHarnessCustody.Stream.Dispose()',
        '$mcpServerCustody.Stream.Dispose()'
      )) {
      if ($custodyTry[0].Finally.Extent.Text -notmatch [regex]::Escape($disposeExpression)) {
        throw "McpHarness no longer releases caller custody in finally: $disposeExpression"
      }
    }

    $mcpSource = Get-Content -LiteralPath $qaMcpSmokePath -Raw
    foreach ($fragment in @(
        "[CmdletBinding(DefaultParameterSetName = 'Run')]",
        "ParameterSetName = 'Run')][string]`$ServerPath",
        "ParameterSetName = 'Run')][string]`$AcceptanceHarnessPath",
        'Resolve-McpEvidenceBoundRuntimePaths',
        'Assert-McpCallerBoundRuntimeCustody',
        '-ExpectedServerSha256 $ExpectedServerSha256',
        '-ExpectedAcceptanceHarnessSha256 $ExpectedAcceptanceHarnessSha256',
        "finalEvidenceSecretScanScope = 'evidence-excluding-prebuilt-cargo-target'"
      )) {
      if (-not $mcpSource.Contains($fragment)) {
        throw "The MCP child artifact binding omitted: $fragment"
      }
    }
    if ($mcpSource -match 'Join-Path\s+\$repoRoot\s+["'']target\\release\\code-hangar-mcp\.exe' -or
        $mcpSource -match 'Join-Path\s+\$repoRoot\s+["'']target\\release\\examples\\acceptance_fixture\.exe') {
      throw 'The MCP child rediscovered artifacts through the shared repository target.'
    }
  }
  Test-QaCase 'MCP child rejects substituted evidence paths and caller hash drift' {
    $mcpEvidence = Join-Path $qaTestRoot ('mcp-binding-' + [guid]::NewGuid().ToString('N'))
    $mcpExamples = Join-Path $mcpEvidence 'mcp-target\release\examples'
    New-Item -ItemType Directory -Path $mcpExamples -Force -ErrorAction Stop | Out-Null
    $mcpServer = Join-Path $mcpEvidence 'mcp-target\release\code-hangar-mcp.exe'
    $mcpHarness = Join-Path $mcpExamples 'acceptance_fixture.exe'
    [IO.File]::WriteAllText($mcpServer, 'sidecar', [Text.UTF8Encoding]::new($false))
    [IO.File]::WriteAllText($mcpHarness, 'harness', [Text.UTF8Encoding]::new($false))
    $resolved = Resolve-McpEvidenceBoundRuntimePaths `
      -EvidenceDirectory $mcpEvidence `
      -RequestedServerPath $mcpServer `
      -RequestedAcceptanceHarnessPath $mcpHarness
    Assert-QaEqual $resolved.Server ([IO.Path]::GetFullPath($mcpServer))
    Assert-QaEqual $resolved.AcceptanceHarness ([IO.Path]::GetFullPath($mcpHarness))

    $pathMismatch = $null
    try {
      [void](Resolve-McpEvidenceBoundRuntimePaths `
          -EvidenceDirectory $mcpEvidence `
          -RequestedServerPath $mcpHarness `
          -RequestedAcceptanceHarnessPath $mcpHarness)
    } catch { $pathMismatch = $_ }
    if ($null -eq $pathMismatch -or
        $pathMismatch.Exception.Message -notlike '*exact binaries in this evidence directory*') {
      throw 'The MCP child accepted a substituted runtime artifact path.'
    }

    $serverHash = 'a' * 64
    $harnessHash = 'b' * 64
    $syntheticCustody = [pscustomobject]@{
      Entries = @(
        [pscustomobject]@{ Name = 'production_sidecar'; Sha256 = $serverHash },
        [pscustomobject]@{ Name = 'acceptance_harness'; Sha256 = $harnessHash }
      )
    }
    [void](Assert-McpCallerBoundRuntimeCustody `
        -Custody $syntheticCustody `
        -ExpectedServerSha256 $serverHash `
        -ExpectedAcceptanceHarnessSha256 $harnessHash)
    $hashMismatch = $null
    try {
      [void](Assert-McpCallerBoundRuntimeCustody `
          -Custody $syntheticCustody `
          -ExpectedServerSha256 ('c' * 64) `
          -ExpectedAcceptanceHarnessSha256 $harnessHash)
    } catch { $hashMismatch = $_ }
    if ($null -eq $hashMismatch -or
        $hashMismatch.Exception.Message -notlike '*sidecar SHA-256 does not match*') {
      throw 'The MCP child accepted a runtime artifact outside the caller-bound hash.'
    }
  }
  Test-QaCase 'RuntimePerf builds into one fresh target and keeps executable custody across measurement' {
    $runtimeBlocks = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.IfStatementAst] -and
      $node.Clauses.Item1.Extent.Text -eq '$Lane -contains "RuntimePerf"'
    }, $true))
    Assert-QaEqual $runtimeBlocks.Count 1
    $runtimeText = $runtimeBlocks[0].Extent.Text
    foreach ($fragment in @(
        "Join-Path `$EvidenceDir 'runtime-target'",
        "Join-Path `$repoRoot 'apps\desktop\dist'",
        "New-Item -ItemType Directory -Path `$runtimeTargetDir -ErrorAction Stop",
        "'--target-dir',`$runtimeTargetDir",
        'Open-CodeHangarImmutableBuildTreeCustody',
        "-Schema 'codehangar/runtimeperf-frontend/1'",
        'Assert-CodeHangarImmutableBuildTreeCustodyState',
        'Invoke-CodeHangarFrontendEditionCheck',
        '-Edition Local',
        'Open-AcceptanceArtifactCustody',
        "'-Executable',`$runtimeExecutable",
        "'-ExpectedExecutableSha256',`$runtimeCustody.Sha256",
        "'-ExpectedFrontendDistCustodySha256',`$runtimeFrontendCustody.ContractSha256",
        '$runtimeCustody.Stream.Dispose()',
        'Close-CodeHangarImmutableBuildTreeCustody -Custody $runtimeFrontendCustody'
      )) {
      if (-not $runtimeText.Contains($fragment)) {
        throw "RuntimePerf artifact custody omitted: $fragment"
      }
    }
    if ($runtimeText -match 'target\\release\\code-hangar-desktop\.exe') {
      throw 'RuntimePerf fell back to the shared repository release executable.'
    }
    $buildSteps = @($runtimeBlocks[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Invoke-AcceptanceStep' -and
      $node.Extent.Text -match '-Name\s+"Build isolated runtime desktop"'
    }, $true))
    $frontendBuildSteps = @($runtimeBlocks[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Invoke-AcceptanceStep' -and
      $node.Extent.Text -match '-Name\s+"Build isolated runtime frontend"'
    }, $true))
    $frontendCustodyCalls = @($runtimeBlocks[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Open-CodeHangarImmutableBuildTreeCustody'
    }, $true))
    $frontendEditionChecks = @($runtimeBlocks[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Invoke-CodeHangarFrontendEditionCheck'
    }, $true))
    $custodyCalls = @($runtimeBlocks[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Open-AcceptanceArtifactCustody'
    }, $true))
    $measurementSteps = @($runtimeBlocks[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Invoke-AcceptanceStep' -and
      $node.Extent.Text -match '-Name\s+"Responsive start and process-tree memory"'
    }, $true))
    Assert-QaEqual $frontendBuildSteps.Count 1
    Assert-QaEqual $frontendCustodyCalls.Count 1
    Assert-QaEqual $buildSteps.Count 1
    $runtimeBuildElements = @($buildSteps[0].CommandElements)
    $runtimeArgumentsIndex = -1
    for ($index = 0; $index -lt $runtimeBuildElements.Count; $index++) {
      if ($runtimeBuildElements[$index] -is [Management.Automation.Language.CommandParameterAst] -and
          $runtimeBuildElements[$index].ParameterName -ceq 'Arguments') { $runtimeArgumentsIndex = $index + 1; break }
    }
    if ($runtimeArgumentsIndex -lt 0 -or $runtimeArgumentsIndex -ge $runtimeBuildElements.Count) {
      throw 'RuntimePerf desktop compilation has no explicit Cargo argument array.'
    }
    $runtimeArgumentStrings = @($runtimeBuildElements[$runtimeArgumentsIndex].FindAll({
      param($node)
      $node -is [Management.Automation.Language.StringConstantExpressionAst]
    }, $true) | ForEach-Object Value)
    $runtimeFeaturesIndex = [array]::IndexOf($runtimeArgumentStrings, '--features')
    if ($runtimeFeaturesIndex -lt 0 -or $runtimeFeaturesIndex + 1 -ge $runtimeArgumentStrings.Count -or
        $runtimeArgumentStrings[$runtimeFeaturesIndex + 1] -cne 'core,tauri/custom-protocol') {
      throw 'RuntimePerf must embed the production frontend with core,tauri/custom-protocol; --release alone loads devUrl.'
    }
    Assert-QaEqual $frontendEditionChecks.Count 1
    Assert-QaEqual $custodyCalls.Count 1
    Assert-QaEqual $measurementSteps.Count 1
    if ($frontendBuildSteps[0].Extent.StartOffset -ge $frontendCustodyCalls[0].Extent.StartOffset -or
        $frontendCustodyCalls[0].Extent.StartOffset -ge $buildSteps[0].Extent.StartOffset -or
        $buildSteps[0].Extent.StartOffset -ge $frontendEditionChecks[0].Extent.StartOffset -or
        $frontendEditionChecks[0].Extent.StartOffset -ge $custodyCalls[0].Extent.StartOffset -or
        $custodyCalls[0].Extent.StartOffset -ge $measurementSteps[0].Extent.StartOffset) {
      throw 'RuntimePerf no longer builds, pins and rechecks the frontend before pinning and measuring the artifact.'
    }
    $custodyTry = @($runtimeBlocks[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.TryStatementAst] -and
      $node.Body.Extent.Text -match 'Responsive start and process-tree memory' -and
      $null -ne $node.Finally
    }, $true))
    Assert-QaEqual $custodyTry.Count 1
    if ($custodyTry[0].Finally.Extent.Text -notmatch [regex]::Escape('$runtimeCustody.Stream.Dispose()') -or
        $custodyTry[0].Finally.Extent.Text -notmatch [regex]::Escape('Close-CodeHangarImmutableBuildTreeCustody -Custody $runtimeFrontendCustody')) {
      throw 'RuntimePerf no longer releases executable and frontend custody in a finally block.'
    }

    $measureSource = Get-Content -LiteralPath $qaRuntimeMeasurePath -Raw
    foreach ($fragment in @(
        "Join-Path `$EvidenceDir 'runtime-target'",
        "Join-Path `$repoRoot 'apps\desktop\dist'",
        '[IO.FileShare]::Read',
        '[string]$ExpectedFrontendDistCustodySha256',
        'Open-CodeHangarImmutableBuildTreeCustody',
        "-Schema 'codehangar/runtimeperf-frontend/1'",
        '$frontendCustody.ContractSha256 -cne $ExpectedFrontendDistCustodySha256.ToLowerInvariant()',
        '-ExpectedSha256 $ExpectedExecutableSha256',
        'executableSha256 = $runtimeCustody.Sha256',
        "executableCustody = 'caller-bound-sha256-and-continuous-read-handle-with-write-delete-sharing-denied'",
        'frontendDistCustodySha256 = $frontendCustody.ContractSha256',
        "frontendDistCustody = 'caller-bound-canonical-tree-contract-with-overlapping-parent-child-handles-and-change-watchers'",
        '$runtimeCustody.Stream.Dispose()',
        'Close-CodeHangarImmutableBuildTreeCustody -Custody $frontendCustody'
      )) {
      if (-not $measureSource.Contains($fragment)) {
        throw "The runtime measurement boundary omitted: $fragment"
      }
    }
    if ($measureSource -match 'Get-FileHash\s+-Algorithm\s+SHA256\s+-LiteralPath\s+\$Executable') {
      throw 'Runtime evidence hashes the executable path after execution instead of the held handle.'
    }
  }
  Test-QaCase 'runtime artifact custody pins bytes and refuses replacement or a mismatched hash' {
    $artifactPath = Join-Path $qaTestRoot ('runtime-artifact-' + [guid]::NewGuid().ToString('N') + '.exe')
    [byte[]]$artifactBytes = [Text.UTF8Encoding]::new($false).GetBytes('current-runtime-artifact')
    [IO.File]::WriteAllBytes($artifactPath, $artifactBytes)
    $expectedHash = Get-QaFileSha256 -Path $artifactPath

    foreach ($openCustody in @(
        { Open-AcceptanceArtifactCustody -Path $artifactPath -Label 'Synthetic runtime artifact' },
        { Open-RuntimeExecutableCustody -Path $artifactPath -ExpectedSha256 $expectedHash }
      )) {
      $custody = & $openCustody
      try {
        Assert-QaEqual $custody.Sha256 $expectedHash
        $writeWasBlocked = $false
        try {
          $writer = [IO.File]::Open(
            $artifactPath,
            [IO.FileMode]::Open,
            [IO.FileAccess]::Write,
            [IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete
          )
          $writer.Dispose()
        } catch {
          $writeWasBlocked = $true
        }
        if (-not $writeWasBlocked) {
          throw 'Executable custody allowed a concurrent writer.'
        }
        $deleteWasBlocked = $false
        try {
          [IO.File]::Delete($artifactPath)
        } catch {
          $deleteWasBlocked = $true
        }
        if (-not $deleteWasBlocked -or -not (Test-Path -LiteralPath $artifactPath -PathType Leaf)) {
          throw 'Executable custody allowed path deletion or replacement.'
        }
      } finally {
        $custody.Stream.Dispose()
      }
    }

    $parentCustody = Open-AcceptanceArtifactCustody `
      -Path $artifactPath `
      -Label 'Synthetic parent-held runtime artifact'
    $childCustody = $null
    try {
      $childCustody = Open-RuntimeExecutableCustody `
        -Path $artifactPath `
        -ExpectedSha256 $parentCustody.Sha256
      Assert-QaEqual $childCustody.Sha256 $parentCustody.Sha256
      $overlapWriteWasBlocked = $false
      try {
        $writer = [IO.File]::Open(
          $artifactPath,
          [IO.FileMode]::Open,
          [IO.FileAccess]::Write,
          [IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete
        )
        $writer.Dispose()
      } catch {
        $overlapWriteWasBlocked = $true
      }
      if (-not $overlapWriteWasBlocked) {
        throw 'Overlapping parent and child custody allowed a concurrent writer.'
      }
      $overlapDeleteWasBlocked = $false
      try {
        [IO.File]::Delete($artifactPath)
      } catch {
        $overlapDeleteWasBlocked = $true
      }
      if (-not $overlapDeleteWasBlocked -or
          -not (Test-Path -LiteralPath $artifactPath -PathType Leaf)) {
        throw 'Overlapping parent and child custody allowed path deletion or replacement.'
      }
    } finally {
      if ($null -ne $childCustody) { $childCustody.Stream.Dispose() }
      $parentCustody.Stream.Dispose()
    }

    $mismatch = $null
    try {
      Open-RuntimeExecutableCustody -Path $artifactPath -ExpectedSha256 ('0' * 64) | Out-Null
    } catch {
      $mismatch = $_
    }
    if ($null -eq $mismatch -or
        $mismatch.Exception.Message -notmatch 'SHA-256 does not match') {
      throw 'Runtime measurement accepted an executable outside the caller-bound hash.'
    }
    # The mismatch path must dispose its own handle rather than leaving the fixture locked.
    [IO.File]::WriteAllBytes($artifactPath, $artifactBytes)
  }
  Test-QaCase 'acceptance child environment has one exact reviewed base allowlist' {
    $assignments = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.AssignmentStatementAst] -and
      $node.Left.Extent.Text -eq '$acceptanceBaseEnvironment'
    }, $true))
    Assert-QaEqual $assignments.Count 1
    $baseMap = $assignments[0].Right
    if ($baseMap -is [Management.Automation.Language.CommandExpressionAst]) {
      $baseMap = $baseMap.Expression
    }
    if ($baseMap -isnot [Management.Automation.Language.HashtableAst]) {
      throw 'The acceptance base environment is no longer one auditable literal map.'
    }
    $actual = @($baseMap.KeyValuePairs | ForEach-Object {
      [string]$_.Item1.SafeGetValue()
    } | Sort-Object)
    $expected = @(
      'APPDATA','CARGO_INCREMENTAL','CARGO_NET_OFFLINE','CARGO_TERM_COLOR',
      'CARGO_HOME','COMSPEC','DOTNET_CLI_TELEMETRY_OPTOUT',
      'GIT_CONFIG_GLOBAL','GIT_CONFIG_NOSYSTEM','GIT_NO_LAZY_FETCH','GIT_NO_REPLACE_OBJECTS',
      'GIT_OPTIONAL_LOCKS','GIT_PAGER','GIT_TERMINAL_PROMPT',
      'LOCALAPPDATA','NO_COLOR','npm_config_audit','npm_config_fund','npm_config_offline',
      'npm_config_update_notifier','PATHEXT','POWERSHELL_TELEMETRY_OPTOUT','ProgramData',
      'ProgramFiles','ProgramFiles(x86)','RUSTUP_HOME','SystemDrive','SystemRoot','USERPROFILE','WINDIR'
    ) | Sort-Object
    Assert-QaEqual $actual.Count $expected.Count
    if (@(Compare-Object -CaseSensitive -ReferenceObject $expected -DifferenceObject $actual).Count -ne 0) {
      throw "Acceptance base environment drifted: $($actual -join ', ')."
    }
    $nativeAssignments = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.AssignmentStatementAst] -and
      $node.Left.Extent.Text -eq '$acceptanceNativeBuildEnvironment'
    }, $true))
    Assert-QaEqual $nativeAssignments.Count 1
    $nativeMap = $nativeAssignments[0].Right
    if ($nativeMap -is [Management.Automation.Language.CommandExpressionAst]) {
      $nativeMap = $nativeMap.Expression
    }
    if ($nativeMap -isnot [Management.Automation.Language.HashtableAst]) {
      throw 'The acceptance native-build environment is no longer one auditable literal map.'
    }
    $actualNative = @($nativeMap.KeyValuePairs | ForEach-Object {
      [string]$_.Item1.SafeGetValue()
    } | Sort-Object)
    $expectedNative = @(
      'AR','CC','CXX','INCLUDE','LIB','LIBPATH','OPENSSL_RUST_USE_NASM','RC','RUSTC','RUSTUP_TOOLCHAIN',
      'UniversalCRTSdkDir','UCRTVersion','VCINSTALLDIR','VCToolsInstallDir',
      'WindowsSdkDir','WindowsSDKVersion'
    ) | Sort-Object
    Assert-QaEqual $actualNative.Count $expectedNative.Count
    if (@(Compare-Object -CaseSensitive -ReferenceObject $expectedNative -DifferenceObject $actualNative).Count -ne 0) {
      throw "Acceptance native-build environment drifted: $($actualNative -join ', ')."
    }
    $globalCompiler = @($nativeMap.KeyValuePairs | Where-Object { $_.Item1.SafeGetValue() -ceq 'CC' })
    Assert-QaEqual $globalCompiler.Count 1
    Assert-QaEqual $globalCompiler[0].Item2.SafeGetValue() ''
    # BLAKE3 recognizes only empty/cl/cl.exe globally; cc-rs uses the absolute target binding below.
    $trustedPaths = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.AssignmentStatementAst] -and
      $node.Left.Extent.Text -ceq '$acceptanceTrustedPathDirectories'
    }, $true))
    Assert-QaEqual $trustedPaths.Count 1
    if ($trustedPaths[0].Extent.Text -notmatch '\$acceptanceToolchain\.Perl') {
      throw 'Acceptance no longer carries independently resolved native Perl to its sanitized child PATH.'
    }
    if ($trustedPaths[0].Extent.Text -notmatch '\$acceptanceToolchain\.Nasm\)\s*\)$') {
      throw 'Acceptance no longer carries the release assembler, last, to its sanitized child PATH.'
    }
    $assembler = @($nativeMap.KeyValuePairs | Where-Object { $_.Item1.SafeGetValue() -ceq 'OPENSSL_RUST_USE_NASM' })
    Assert-QaEqual $assembler.Count 1
    Assert-QaEqual $assembler[0].Item2.SafeGetValue() '1'
    $dynamicNativeAssignments = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.AssignmentStatementAst] -and
      $node.Left.Extent.Text -match '^\$acceptanceNativeBuildEnvironment\['
    }, $true) | ForEach-Object { $_.Left.Extent.Text })
    $expectedDynamicNative = @(
      '$acceptanceNativeBuildEnvironment["CC_$targetSuffix"]',
      '$acceptanceNativeBuildEnvironment["CXX_$targetSuffix"]',
      '$acceptanceNativeBuildEnvironment["AR_$targetSuffix"]',
      '$acceptanceNativeBuildEnvironment["CARGO_TARGET_${targetSuffix}_LINKER"]'
    )
    Assert-QaEqual $dynamicNativeAssignments.Count $expectedDynamicNative.Count
    if (@(Compare-Object -CaseSensitive -ReferenceObject $expectedDynamicNative -DifferenceObject $dynamicNativeAssignments).Count -ne 0) {
      throw "Acceptance native-build target overrides drifted: $($dynamicNativeAssignments -join ', ')."
    }
    $environmentFunctions = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
      $node.Name -eq 'New-AcceptanceChildEnvironment'
    }, $true))
    Assert-QaEqual $environmentFunctions.Count 1
    $environmentText = $environmentFunctions[0].Extent.Text
    foreach ($fragment in @(
        "'CODEHANGAR_REAL_DATA_REQUIRED'",
        "'CODE_HANGAR_TEST_SESSION_CWD'",
        "'CODEHANGAR_TEST_ACTIVE_PROJECT_PATH'",
        "`$environment['TEMP'] = [IO.Path]::GetFullPath(`$PrivateTempPath)",
        "`$environment['TMP'] = [IO.Path]::GetFullPath(`$PrivateTempPath)",
        "`$environment['npm_config_userconfig']",
        "`$environment['npm_config_globalconfig']",
        "`$environment['PATH'] = `$pathEntries -join [IO.Path]::PathSeparator"
      )) {
      if (-not $environmentText.Contains($fragment)) {
        throw "Acceptance environment boundary omitted: $fragment"
      }
    }
    if ($environmentText -match 'GetEnvironmentVariables|HTTP_PROXY|HTTPS_PROXY|ALL_PROXY|API_KEY|TOKEN|PASSWORD') {
      throw 'Acceptance child environment started importing ambient variables or credential names.'
    }
  }
  Test-QaCase 'native build settings are merged only for an explicitly selected Cargo profile' {
    $actualBoundary = (Get-Command Invoke-AcceptanceBoundedProcess -CommandType Function).ScriptBlock
    $profileDirectory = Join-Path $qaTestRoot 'native-profile-selection'
    [void][IO.Directory]::CreateDirectory($profileDirectory)
    $script:EvidenceDir = $profileDirectory
    $script:acceptanceBaseEnvironment = @{ NEUTRAL_SETTING = 'base' }
    $script:acceptanceNativeBuildEnvironment = @{ RUSTC = 'trusted-rustc'; CC = 'trusted-cc' }
    $script:qaCapturedStepEnvironments = [Collections.Generic.List[object]]::new()
    $script:results.Clear()
    try {
      Set-Item -LiteralPath Function:\Invoke-AcceptanceBoundedProcess -Value {
        param(
          $Name, $FilePath, $Arguments, $WorkingDirectory, $CaptureDirectory,
          $TimeoutMilliseconds, $MaximumStdoutBytes, $MaximumStderrBytes,
          $TrustedPathDirectories, $BaseEnvironment, $ExplicitLaneEnvironment,
          $SensitiveValues
        )
        $copy = @{}
        foreach ($pair in $BaseEnvironment.GetEnumerator()) {
          $copy[[string]$pair.Key] = [string]$pair.Value
        }
        $script:qaCapturedStepEnvironments.Add($copy)
        return [pscustomobject]@{
          ExitCode = 0
          Stdout = ''
          Stderr = ''
          ElapsedMilliseconds = 1
          ActiveProcessesAtCompletion = 0
        }
      }
      Invoke-AcceptanceStep `
        -Name 'Synthetic neutral wrapper profile' `
        -DisplayCommand 'pwsh <neutral-profile>' `
        -FilePath $qaHostPwsh `
        -Arguments @('-NoProfile') | Out-Null
      Invoke-AcceptanceStep `
        -Name 'Synthetic direct Cargo profile' `
        -DisplayCommand 'cargo metadata' `
        -FilePath $qaHostPwsh `
        -Arguments @('-NoProfile') `
        -NativeBuildEnvironment | Out-Null
      Assert-QaEqual $script:qaCapturedStepEnvironments.Count 2
      Assert-QaEqual $script:qaCapturedStepEnvironments[0].NEUTRAL_SETTING 'base'
      Assert-QaEqual $script:qaCapturedStepEnvironments[0].ContainsKey('RUSTC') $false
      Assert-QaEqual $script:qaCapturedStepEnvironments[0].ContainsKey('CC') $false
      Assert-QaEqual $script:qaCapturedStepEnvironments[1].NEUTRAL_SETTING 'base'
      Assert-QaEqual $script:qaCapturedStepEnvironments[1].RUSTC 'trusted-rustc'
      Assert-QaEqual $script:qaCapturedStepEnvironments[1].CC 'trusted-cc'
    } finally {
      Set-Item -LiteralPath Function:\Invoke-AcceptanceBoundedProcess -Value $actualBoundary
      $script:EvidenceDir = $qaTestRoot
      $script:acceptanceBaseEnvironment = @{}
      $script:acceptanceNativeBuildEnvironment = @{}
      $script:qaCapturedStepEnvironments = $null
      $script:results.Clear()
    }
  }
  Test-QaCase 'Baseline delegates only to the canonical exact-commit QA runner' {
    $assertBaselineContract = {
      param($candidateAst)

      $parameters = @($candidateAst.ParamBlock.Parameters | Where-Object {
        $_.Name.VariablePath.UserPath -eq 'WebView2InstallerPath'
      })
      Assert-QaEqual $parameters.Count 1
      $inputAssignments = @($candidateAst.FindAll({
        param($node)
        $node -is [Management.Automation.Language.AssignmentStatementAst] -and
        $node.Left -is [Management.Automation.Language.VariableExpressionAst] -and
        $node.Left.VariablePath.UserPath -eq 'WebView2InstallerPath'
      }, $true))
      Assert-QaEqual $inputAssignments.Count 0

      $webViewPreflights = @($candidateAst.FindAll({
        param($node)
        $node -is [Management.Automation.Language.IfStatementAst] -and
        $node.Clauses.Item1.Extent.Text -eq '$Lane -contains ''Baseline''' -and
        $node.Extent.Text -match 'IsPathFullyQualified\(\$WebView2InstallerPath\)' -and
        $node.Extent.Text -match 'Assert-FixedLocalPathChain'
      }, $true))
      Assert-QaEqual $webViewPreflights.Count 1
      $webViewText = $webViewPreflights[0].Extent.Text
      foreach ($fragment in @(
          '[string]::IsNullOrWhiteSpace($WebView2InstallerPath)',
          '-not [IO.Path]::IsPathFullyQualified($WebView2InstallerPath)',
          '$resolvedWebView2InstallerPath = [IO.Path]::GetFullPath($WebView2InstallerPath)',
          '-Path $resolvedWebView2InstallerPath',
          '-RequireExisting',
          '$webView2InstallerItem.PSIsContainer'
        )) {
        if (-not $webViewText.Contains($fragment)) {
          throw "Baseline WebView2 preflight omitted: $fragment"
        }
      }

      $runnerAssignments = @($candidateAst.FindAll({
        param($node)
        $node -is [Management.Automation.Language.AssignmentStatementAst] -and
        $node.Left.Extent.Text -eq '$qaValidationScript'
      }, $true))
      Assert-QaEqual $runnerAssignments.Count 1
      if ($runnerAssignments[0].Extent.Text -notmatch 'Assert-RegularReleaseFile' -or
          $runnerAssignments[0].Extent.Text -notmatch 'Join-Path\s+\$PSScriptRoot\s+''run-qa-validation\.ps1''') {
        throw 'Baseline no longer resolves the canonical QA runner as one trusted local file.'
      }

      $childAssignments = @($candidateAst.FindAll({
        param($node)
        $node -is [Management.Automation.Language.AssignmentStatementAst] -and
        $node.Left.Extent.Text -eq '$baselineQaEvidenceDir'
      }, $true))
      Assert-QaEqual $childAssignments.Count 2
      if ($childAssignments[0].Right.Extent.Text -cne '$null' -or
          $childAssignments[1].Right.Extent.Text -notmatch 'GetFullPath' -or
          $childAssignments[1].Right.Extent.Text -notmatch 'Join-Path\s+\$EvidenceDir\s+''baseline-exact-commit-qa''') {
        throw 'Baseline no longer derives one explicit fresh child evidence directory.'
      }
      $childCreates = @($candidateAst.FindAll({
        param($node)
        $node -is [Management.Automation.Language.CommandAst] -and
        $node.GetCommandName() -eq 'New-Item' -and
        $node.Extent.Text -match '\$baselineQaEvidenceDir'
      }, $true))
      Assert-QaEqual $childCreates.Count 0

      $baselineBlocks = @($candidateAst.FindAll({
        param($node)
        $node -is [Management.Automation.Language.IfStatementAst] -and
        $node.Clauses.Item1.Extent.Text -eq '$Lane -contains "Baseline"' -and
        $node.Extent.Text -match '-Name\s+"Exact-commit QA validation"'
      }, $true))
      Assert-QaEqual $baselineBlocks.Count 1
      $baselineText = $baselineBlocks[0].Extent.Text
      if ($baselineText -match '(?i)local-ci\.ps1' -or
          $baselineText -match '(?i)-Skip[A-Za-z0-9]*' -or
          $baselineText -match '(?i)-Internal[A-Za-z0-9]*' -or
          $baselineText -notmatch 'scripts/run-qa-validation\.ps1' -or
          $baselineText -notmatch '<fresh-baseline-child>' -or
          $baselineText -notmatch '<explicit-pinned-webview2-installer>') {
        throw 'Baseline contains a current-checkout fallback, bypass flag or incomplete canonical display contract.'
      }

      $directNativeCommands = @($baselineBlocks[0].FindAll({
        param($node)
        $node -is [Management.Automation.Language.CommandAst] -and
        $node.Extent.Text -match '^\s*&\s+\$pwsh\b'
      }, $true))
      Assert-QaEqual $directNativeCommands.Count 0

      $boundedCalls = @($baselineBlocks[0].FindAll({
        param($node)
        $node -is [Management.Automation.Language.CommandAst] -and
        $node.GetCommandName() -eq 'Invoke-AcceptanceStep' -and
        $node.Extent.Text -match '-Name\s+"Exact-commit QA validation"'
      }, $true))
      Assert-QaEqual $boundedCalls.Count 1
      $boundedText = $boundedCalls[0].Extent.Text
      foreach ($fragment in @(
          '-Name "Exact-commit QA validation"',
          '-FilePath $pwsh',
          "'-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass'",
          "'-File', `$qaValidationScript",
          "'-EvidenceDir', `$baselineQaEvidenceDir",
          "'-WebView2InstallerPath', `$resolvedWebView2InstallerPath",
          '-SensitiveValues @($resolvedWebView2InstallerPath)',
          '-TimeoutMilliseconds 19800000',
          '-MaximumStdoutBytes 1048576',
          '-MaximumStderrBytes 1048576'
        )) {
        if (-not $boundedText.Contains($fragment)) {
          throw "Baseline bounded runner invocation omitted: $fragment"
        }
      }

      $boundaryFunctions = @($candidateAst.FindAll({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -eq 'Invoke-AcceptanceBoundedProcess'
      }, $true))
      Assert-QaEqual $boundaryFunctions.Count 1
      $boundaryText = $boundaryFunctions[0].Extent.Text
      foreach ($fragment in @(
          'New-AcceptanceChildEnvironment',
          'Initialize-AcceptanceNativeProcessBoundary',
          '[CodeHangarAcceptanceNativeBoundary]::Run',
          '$nativeResult.ActiveProcessesAtCompletion -ne 0',
          'ConvertFrom-AcceptanceStrictUtf8Bytes',
          'Protect-AcceptanceEvidenceText',
          'ch-ac-',
          'Remove-Item -LiteralPath $privateTemp -Recurse -Force'
        )) {
        if (-not $boundaryText.Contains($fragment)) {
          throw "The outer Baseline process boundary omitted: $fragment"
        }
      }
      if ($boundaryText -match '(?i)ProcessStartInfo|Tee-Object|ReadToEnd' -or
          $boundaryText -notmatch 'MaximumStdoutBytes' -or
          $boundaryText -notmatch 'MaximumStderrBytes') {
        throw 'The acceptance process boundary bypasses native bounded capture.'
      }

      $nativeFunctions = @($candidateAst.FindAll({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -eq 'Initialize-AcceptanceNativeProcessBoundary'
      }, $true))
      Assert-QaEqual $nativeFunctions.Count 1
      $nativeText = $nativeFunctions[0].Extent.Text
      foreach ($fragment in @(
          'CREATE_SUSPENDED',
          'PROC_THREAD_ATTRIBUTE_HANDLE_LIST',
          'JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE',
          'AssignProcessToJobObject',
          'ResumeThread',
          'ActiveProcessCount(job)',
          'TerminateJobObject',
          'if (output.Length + count > maximumBytes)',
          'ReadBounded(stdoutReaderHandle, maximumStdoutBytes)',
          'ReadBounded(stderrReaderHandle, maximumStderrBytes)',
          'BuildEnvironmentBlock(environment)',
          'result.ActiveProcessesAtCompletion = 0'
        )) {
        if (-not $nativeText.Contains($fragment)) {
          throw "The native acceptance boundary omitted: $fragment"
        }
      }

      $lockedEvidenceFunctions = @($candidateAst.FindAll({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -eq 'Get-AcceptanceLockedFileEvidence'
      }, $true))
      Assert-QaEqual $lockedEvidenceFunctions.Count 1
      if ($lockedEvidenceFunctions[0].Extent.Text -notmatch
          'Assert-FixedLocalPathChain\s+-Path\s+\$fullPath\s+-Label\s+\$Label\s+-RequireExisting') {
        throw 'Final receipt/evidence reads no longer reject ADS and reparse path components.'
      }

      $freshnessGuards = @($baselineBlocks[0].FindAll({
        param($node)
        $node -is [Management.Automation.Language.IfStatementAst] -and
        $node.Clauses.Item1.Extent.Text -eq 'Test-Path -LiteralPath $baselineQaEvidenceDir'
      }, $true))
      Assert-QaEqual $freshnessGuards.Count 1
      if ($freshnessGuards[0].Extent.StartOffset -ge $boundedCalls[0].Extent.StartOffset) {
        throw 'Baseline checks freshness after starting the canonical QA runner.'
      }

      $stderrGuards = @($baselineBlocks[0].FindAll({
        param($node)
        $node -is [Management.Automation.Language.IfStatementAst] -and
        $node.Clauses.Item1.Extent.Text -eq '-not [string]::IsNullOrWhiteSpace($baselineRun.Stderr)'
      }, $true))
      Assert-QaEqual $stderrGuards.Count 1
      if ($stderrGuards[0].Extent.StartOffset -le $boundedCalls[0].Extent.EndOffset) {
        throw 'Baseline does not reject unexpected captured stderr after the bounded step.'
      }

      $validators = @($baselineBlocks[0].FindAll({
        param($node)
        $node -is [Management.Automation.Language.CommandAst] -and
        $node.GetCommandName() -eq 'Assert-AcceptanceBaselineQaEvidence'
      }, $true))
      Assert-QaEqual $validators.Count 1
      if ($validators[0].Extent.StartOffset -le $stderrGuards[0].Extent.EndOffset) {
        throw 'Baseline validates evidence before the canonical runner is known to have completed.'
      }
      $validatorText = $validators[0].Extent.Text
      foreach ($fragment in @(
          '-RunOutput $baselineRun.Stdout',
          '-EvidenceDirectory $baselineQaEvidenceDir',
          '-ExpectedSourceHead $sourceStateBefore.Commit',
          '-ExpectedSourceTree $sourceStateBefore.Tree',
          '-ExpectedSourceBranch $sourceStateBefore.Branch',
          '-ExpectedWebView2Sha256 $webView2Evidence.Sha256'
        )) {
        if (-not $validatorText.Contains($fragment)) {
          throw "Baseline final evidence validation omitted: $fragment"
        }
      }
    }

    & $assertBaselineContract $qaAst

    $canonicalTokens = $null
    $canonicalErrors = $null
    $canonicalAst = [Management.Automation.Language.Parser]::ParseFile(
      (Join-Path $PSScriptRoot 'run-qa-validation.ps1'),
      [ref]$canonicalTokens,
      [ref]$canonicalErrors
    )
    Assert-QaEqual $canonicalErrors.Count 0
    $bootstrapFunctions = @($canonicalAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
      $node.Name -eq 'Invoke-QvBootstrap'
    }, $true))
    Assert-QaEqual $bootstrapFunctions.Count 1
    $boundedCampaigns = @($bootstrapFunctions[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Invoke-QvBoundedProcess' -and
      $node.Extent.Text -match "-Name\s+'exactCommitQaCampaign'"
    }, $true))
    Assert-QaEqual $boundedCampaigns.Count 1
    foreach ($fragment in @(
        '-TimeoutMilliseconds 18000000',
        '-MaximumStdoutBytes 1048576',
        '-MaximumStderrBytes 1048576',
        '-ExpectedExitCode $script:QvChildSuccessSentinel'
      )) {
      if (-not $boundedCampaigns[0].Extent.Text.Contains($fragment)) {
        throw "The canonical exact-commit campaign lost its bounded capture contract: $fragment"
      }
    }

    $bootstrapText = $bootstrapFunctions[0].Extent.Text
    $childIndex = $bootstrapText.IndexOf("-Name 'exactCommitQaCampaign'", [StringComparison]::Ordinal)
    $pendingCustodyIndex = $bootstrapText.IndexOf('$receiptCustody = Open-QvReceiptCommitCustody', [StringComparison]::Ordinal)
    $snapshotPresenceIndex = $bootstrapText.IndexOf('Assert-QvBootstrapSnapshotPresence', [StringComparison]::Ordinal)
    $cleanupIndex = $bootstrapText.IndexOf('Remove-QvBootstrapWorktreeSnapshot', [StringComparison]::Ordinal)
    $revalidationIndex = $bootstrapText.IndexOf('$finalSourceState = Get-QvSourceState', [StringComparison]::Ordinal)
    $commitIndex = $bootstrapText.IndexOf('Commit-QvPendingReceipt -Custody $receiptCustody', [StringComparison]::Ordinal)
    $postCommitIndex = $bootstrapText.IndexOf('# The no-overwrite move above is the irreversible PASS commit.', [StringComparison]::Ordinal)
    $successTextIndex = $bootstrapText.IndexOf('$successText = [ordered]@{', [StringComparison]::Ordinal)
    if ($childIndex -lt 0 -or $pendingCustodyIndex -lt $childIndex -or
        $snapshotPresenceIndex -lt $pendingCustodyIndex -or
        $cleanupIndex -lt $snapshotPresenceIndex -or $revalidationIndex -lt $cleanupIndex -or
        $commitIndex -lt $revalidationIndex -or $postCommitIndex -lt $commitIndex -or
        $successTextIndex -lt $postCommitIndex) {
      throw 'The canonical exact-commit campaign lost its two-phase receipt order.'
    }
    $commitCalls = @($bootstrapFunctions[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Commit-QvPendingReceipt'
    }, $true))
    Assert-QaEqual $commitCalls.Count 1
    $commitFunctions = @($canonicalAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
      $node.Name -eq 'Commit-QvPendingReceipt'
    }, $true))
    Assert-QaEqual $commitFunctions.Count 1
    $commitText = $commitFunctions[0].Extent.Text
    foreach ($fragment in @(
        '[CodeHangarQvReceiptHandle]::RenameNoReplace(',
        '$Custody.DirectoryHandle',
        "'validation-receipt.json'"
      )) {
      if (-not $commitText.Contains($fragment)) {
        throw "The receipt commit lost its identity-bound anchored rename contract: $fragment"
      }
    }
    if ($commitText.Contains('[IO.File]::Move(')) {
      throw 'The receipt commit regressed to a pathname-based move.'
    }
    $canonicalSource = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'run-qa-validation.ps1'))
    foreach ($fragment in @('NtSetInformationFile(', 'FileRenameInformation = 10', 'OpenPendingForRename')) {
      if (-not $canonicalSource.Contains($fragment)) {
        throw "The canonical runner lost a Windows handle-rename primitive: $fragment"
      }
    }
    Assert-QaEqual ([regex]::Matches(
        $bootstrapText,
        [regex]::Escape('Close-QvReceiptCommitCustody -Custody $receiptCustody -RemovePending')
      )).Count 3

    $consumerFunctions = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
      $node.Name -eq 'Assert-AcceptanceBaselineQaEvidence'
    }, $true))
    Assert-QaEqual $consumerFunctions.Count 1
    $consumerBuildInputAssignments = @($consumerFunctions[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.AssignmentStatementAst] -and
      $node.Left.Extent.Text -eq '$buildInputNames'
    }, $true))
    Assert-QaEqual $consumerBuildInputAssignments.Count 1
    $consumerBuildInputNames = @($consumerBuildInputAssignments[0].Right.FindAll({
      param($node)
      $node -is [Management.Automation.Language.StringConstantExpressionAst]
    }, $true) | ForEach-Object Value)
    $commonBuildInputFunctions = @($qaCommonAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
      $node.Name -eq 'Assert-CodeHangarBuildInputEvidence'
    }, $true))
    Assert-QaEqual $commonBuildInputFunctions.Count 1
    $commonBuildInputAssignments = @($commonBuildInputFunctions[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.AssignmentStatementAst] -and
      $node.Left.Extent.Text -eq '$properties'
    }, $true))
    Assert-QaEqual $commonBuildInputAssignments.Count 1
    $commonBuildInputNames = @($commonBuildInputAssignments[0].Right.FindAll({
      param($node)
      $node -is [Management.Automation.Language.StringConstantExpressionAst]
    }, $true) | ForEach-Object Value)
    Assert-QaEqual $consumerBuildInputNames.Count 37
    Assert-QaEqual $commonBuildInputNames.Count 37
    if (($commonBuildInputNames -join "`n") -cne ($consumerBuildInputNames -join "`n") -or
        @(Compare-Object `
          -ReferenceObject $commonBuildInputNames `
          -DifferenceObject $consumerBuildInputNames `
          -CaseSensitive).Count -ne 0) {
      throw 'The Baseline receipt consumer drifted from the exact release-build-inputs /3 property set.'
    }

    $qaSource = Get-Content -LiteralPath $qaWrapper -Raw
    $mutations = @(
      [pscustomobject]@{
        name = 'fallback runner file'
        old = '(Join-Path $PSScriptRoot ''run-qa-validation.ps1'')'
        new = '(Join-Path $PSScriptRoot ''local-ci.ps1'')'
      },
      [pscustomobject]@{
        name = 'direct current-checkout local CI fallback'
        old = "'-File', `$qaValidationScript"
        new = "'-File', (Join-Path `$PSScriptRoot 'local-ci.ps1')"
      },
      [pscustomobject]@{
        name = 'parent evidence directory reuse'
        old = "'-EvidenceDir', `$baselineQaEvidenceDir"
        new = "'-EvidenceDir', `$EvidenceDir"
      },
      [pscustomobject]@{
        name = 'skip flag'
        old = "'-File', `$qaValidationScript"
        new = "'-File', `$qaValidationScript, '-SkipTauriBuild'"
      },
      [pscustomobject]@{
        name = 'internal campaign bypass'
        old = "'-File', `$qaValidationScript"
        new = "'-File', `$qaValidationScript, '-InternalExactCampaign'"
      },
      [pscustomobject]@{
        name = 'unvalidated WebView2 input'
        old = "'-WebView2InstallerPath', `$resolvedWebView2InstallerPath"
        new = "'-WebView2InstallerPath', `$WebView2InstallerPath"
      },
      [pscustomobject]@{
        name = 'freshness guard inverted'
        old = 'if (Test-Path -LiteralPath $baselineQaEvidenceDir) {'
        new = 'if (-not (Test-Path -LiteralPath $baselineQaEvidenceDir)) {'
      },
      [pscustomobject]@{
        name = 'outer deadline relaxed'
        old = '-TimeoutMilliseconds 19800000'
        new = '-TimeoutMilliseconds 21600000'
      },
      [pscustomobject]@{
        name = 'outer stdout cap relaxed'
        old = '-MaximumStdoutBytes 1048576'
        new = '-MaximumStdoutBytes 16777216'
      },
      [pscustomobject]@{
        name = 'outer stream cap disabled'
        old = 'if (output.Length + count > maximumBytes)'
        new = '$false'
      },
      [pscustomobject]@{
        name = 'fixed local evidence path guard removed'
        old = @'
    [switch]$IncludeBytes,
    [switch]$AllowEmpty
  )

  $fullPath = [IO.Path]::GetFullPath($Path)
  Assert-FixedLocalPathChain -Path $fullPath -Label $Label -RequireExisting
'@
        new = @'
    [switch]$IncludeBytes,
    [switch]$AllowEmpty
  )

  $fullPath = [IO.Path]::GetFullPath($Path)
  Write-Verbose $fullPath
'@
      },
      [pscustomobject]@{
        name = 'unexpected stderr accepted'
        old = 'if (-not [string]::IsNullOrWhiteSpace($baselineRun.Stderr)) {'
        new = 'if ($false -and -not [string]::IsNullOrWhiteSpace($baselineRun.Stderr)) {'
      },
      [pscustomobject]@{
        name = 'receipt validation removed'
        old = '$baselineProof = Assert-AcceptanceBaselineQaEvidence'
        new = '$baselineProof = Write-Output'
      },
      [pscustomobject]@{
        name = 'wrong expected commit'
        old = '-ExpectedSourceHead $sourceStateBefore.Commit'
        new = '-ExpectedSourceHead $sourceStateBefore.Tree'
      },
      [pscustomobject]@{
        name = 'wrong expected tree'
        old = '-ExpectedSourceTree $sourceStateBefore.Tree'
        new = '-ExpectedSourceTree $sourceStateBefore.Commit'
      },
      [pscustomobject]@{
        name = 'static stale child directory'
        old = '(Join-Path $EvidenceDir ''baseline-exact-commit-qa'')'
        new = '(Join-Path $acceptanceRoot ''baseline-exact-commit-qa'')'
      }
    )
    foreach ($mutation in $mutations) {
      Assert-QaEqual ([regex]::Matches($qaSource, [regex]::Escape($mutation.old))).Count 1
      $mutatedSource = $qaSource.Replace($mutation.old, $mutation.new)
      $mutatedTokens = $null
      $mutatedErrors = $null
      $mutatedAst = [Management.Automation.Language.Parser]::ParseInput(
        $mutatedSource,
        [ref]$mutatedTokens,
        [ref]$mutatedErrors
      )
      Assert-QaEqual $mutatedErrors.Count 0
      $caught = $null
      try { & $assertBaselineContract $mutatedAst } catch { $caught = $_ }
      if ($null -eq $caught) {
        throw "Baseline guard accepted negative mutation: $($mutation.name)"
      }
    }
  }
  Test-QaCase 'Baseline receipt consumer accepts one complete final canonical fixture' {
    $fixture = New-QaBaselineEvidenceFixture
    Assert-QaBaselineFixture -Fixture $fixture -ShouldPass $true -Label 'complete canonical fixture'
  }
  Test-QaCase 'Baseline receipt consumer rejects stale partial pending and identity-drift evidence' {
    $cases = @(
      [pscustomobject]@{
        label = 'stale evidence directory'
        fixture = { New-QaBaselineEvidenceFixture -MutateRun { param($run, $dir) $run.evidenceDirectory = (Join-Path $dir 'stale') } }
      },
      [pscustomobject]@{
        label = 'wrong run schema'
        fixture = { New-QaBaselineEvidenceFixture -MutateRun { param($run) $run.schema = 'codehangar/qa-validation-run/1' } }
      },
      [pscustomobject]@{
        label = 'wrong receipt schema'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt.schema = 'codehangar/qa-validation-receipt/2' } }
      },
      [pscustomobject]@{
        label = 'wrong final receipt hash'
        fixture = { New-QaBaselineEvidenceFixture -MutateRun { param($run) $run.receiptSha256 = 'ff' * 32 } }
      },
      [pscustomobject]@{
        label = 'stale source commit'
        fixture = { New-QaBaselineEvidenceFixture -MutateRun { param($run) $run.sourceHead = 'aa' * 20 } }
      },
      [pscustomobject]@{
        label = 'wrong source tree'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt.sourceTree = 'bb' * 20 } }
      },
      [pscustomobject]@{
        label = 'pending result'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt.results.localCi = 'pending' } }
      },
      [pscustomobject]@{
        label = 'pending receipt file'
        fixture = { New-QaBaselineEvidenceFixture -MutateFiles { param($dir) Write-QaUtf8File -Path (Join-Path $dir '.validation-receipt.pending-001122') -Text '{}' } }
      },
      [pscustomobject]@{
        label = 'partial receipt removed'
        fixture = { New-QaBaselineEvidenceFixture -MutateFiles { param($dir, $receiptPath) Remove-Item -LiteralPath $receiptPath -Force } }
      },
      [pscustomobject]@{
        label = 'partial evidence file missing'
        fixture = { New-QaBaselineEvidenceFixture -MutateFiles { param($dir) Remove-Item -LiteralPath (Join-Path $dir 'connector-build.log') -Force } }
      },
      [pscustomobject]@{
        label = 'evidence file hash drift'
        fixture = { New-QaBaselineEvidenceFixture -MutateFiles { param($dir) [IO.File]::AppendAllText((Join-Path $dir 'local-ci.log'), 'tampered', [Text.UTF8Encoding]::new($false)) } }
      },
      [pscustomobject]@{
        label = 'unexpected run property'
        fixture = { New-QaBaselineEvidenceFixture -MutateRun { param($run) $run['unexpected'] = $true } }
      },
      [pscustomobject]@{
        label = 'unexpected receipt property'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt['unexpected'] = $true } }
      },
      [pscustomobject]@{
        label = 'unexpected companion property'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt.companion_bindings['unexpected'] = $true } }
      },
      [pscustomobject]@{
        label = 'unexpected nested buildInputs property'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt.companion_bindings.buildInputs['unexpected'] = $true } }
      },
      [pscustomobject]@{
        label = 'unexpected results property'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt.results['unexpected'] = 'passed' } }
      },
      [pscustomobject]@{
        label = 'unexpected evidence record property'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt.evidence.localCi['unexpected'] = $true } }
      },
      [pscustomobject]@{
        label = 'unexpected bound evidence record property'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt.companion_bindings.evidence.localCi['unexpected'] = $true } }
      },
      [pscustomobject]@{
        label = 'wrong nested buildInputs schema'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt.companion_bindings.buildInputs.schema = 'codehangar/release-build-inputs/2' } }
      },
      [pscustomobject]@{
        label = 'non-positive nested buildInputs count'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt.companion_bindings.buildInputs.cargo_cache_file_count = 0 } }
      },
      [pscustomobject]@{
        label = 'runtime closure buildInputs relation drift'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt.companion_bindings.runtimeClosureFileCount = 4 } }
      },
      [pscustomobject]@{
        label = 'npm runtime buildInputs relation drift'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt.companion_bindings.buildInputs.npm_runtime_sha256 = 'aa' * 32 } }
      },
      [pscustomobject]@{
        label = 'dependency buildInputs relation drift'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt.companion_bindings.dependencyFileCount = 5 } }
      },
      [pscustomobject]@{
        label = 'buildInputs companion contract relation drift'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt.companion_bindings.buildInputContractSha256 = 'ab' * 32 } }
      },
      [pscustomobject]@{
        label = 'invalid nested buildInputs contract hash'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt.companion_bindings.buildInputs.cargo_cache_sha256 = 'ac' * 32 } }
      },
      [pscustomobject]@{
        label = 'wrong exact tool trust boundary'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt.companion_bindings.toolTrustBoundary = 'hash-bound tools' } }
      },
      [pscustomobject]@{
        label = 'wrong exact network enforcement'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt.companion_bindings.networkEnforcement = 'offline' } }
      },
      [pscustomobject]@{
        label = 'wrong reported advisory commit'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt.companion_bindings.cargoAuditReportedDbCommit = 'dd' * 20 } }
      },
      [pscustomobject]@{
        label = 'wrong trusted WebView2 hash'
        fixture = { New-QaBaselineEvidenceFixture -MutateReceipt { param($receipt) $receipt.companion_bindings.webView2InstallerSha256 = 'cc' * 32 } }
      }
    )
    foreach ($case in $cases) {
      $fixture = & $case.fixture
      Assert-QaBaselineFixture -Fixture $fixture -ShouldPass $false -Label $case.label
    }
  }
  Test-QaCase 'acceptance process boundary captures separate bounded streams and reaches zero active processes' {
    $captureDirectory = Join-Path $qaTestRoot 'bounded-process-success'
    [void][IO.Directory]::CreateDirectory($captureDirectory)
    $result = Invoke-AcceptanceBoundedProcess `
      -Name 'synthetic bounded success' `
      -FilePath $qaHostPwsh `
      -Arguments @(
        '-NoLogo', '-NoProfile', '-NonInteractive', '-Command',
        '[Console]::Out.Write("{""ok"":true}"); [Console]::Error.Write("")'
      ) `
      -WorkingDirectory $qaRepo `
      -CaptureDirectory $captureDirectory `
      -TimeoutMilliseconds 10000 `
      -MaximumStdoutBytes 1024 `
      -MaximumStderrBytes 1024 `
      -TrustedPathDirectories $qaBoundaryPaths `
      -BaseEnvironment $qaBoundaryBase
    Assert-QaEqual $result.ExitCode 0
    Assert-QaEqual $result.Stdout '{"ok":true}'
    Assert-QaEqual $result.Stderr ''
    Assert-QaEqual $result.ActiveProcessesAtCompletion 0
    Assert-QaEqual @(Get-ChildItem -LiteralPath $captureDirectory -Force).Count 0
  }
  Test-QaCase 'acceptance process boundary rejects output overflow and deadline expiry without residue' {
    $negativeCases = @(
      [pscustomobject]@{
        Name = 'synthetic stdout overflow'
        Arguments = @('-NoLogo', '-NoProfile', '-NonInteractive', '-Command', '[Console]::Out.Write("x" * 4096)')
        Timeout = 10000
        MaximumStdout = 128
        ExpectedFailure = 'output-limit-or-capture-failed'
      },
      [pscustomobject]@{
        Name = 'synthetic deadline expiry'
        Arguments = @('-NoLogo', '-NoProfile', '-NonInteractive', '-Command', 'Start-Sleep -Seconds 5')
        Timeout = 250
        MaximumStdout = 1024
        ExpectedFailure = '\(timeout\)'
      }
    )
    foreach ($case in $negativeCases) {
      $captureDirectory = Join-Path $qaTestRoot ([guid]::NewGuid().ToString('N'))
      [void][IO.Directory]::CreateDirectory($captureDirectory)
      $clock = [Diagnostics.Stopwatch]::StartNew()
      $caught = $null
      try {
        Invoke-AcceptanceBoundedProcess `
          -Name $case.Name `
          -FilePath $qaHostPwsh `
          -Arguments $case.Arguments `
          -WorkingDirectory $qaRepo `
          -CaptureDirectory $captureDirectory `
          -TimeoutMilliseconds $case.Timeout `
          -MaximumStdoutBytes $case.MaximumStdout `
          -MaximumStderrBytes 1024 `
          -TrustedPathDirectories $qaBoundaryPaths `
          -BaseEnvironment $qaBoundaryBase | Out-Null
      } catch {
        $caught = $_
      } finally {
        $clock.Stop()
      }
      if ($null -eq $caught -or $caught.Exception.Message -notmatch $case.ExpectedFailure) {
        $actualFailure = if ($null -eq $caught) { '<no failure>' } else { $caught.Exception.Message }
        throw "$($case.Name) was not rejected by the expected boundary: $actualFailure"
      }
      if ($clock.ElapsedMilliseconds -gt 10000) {
        throw "$($case.Name) exceeded the synthetic test's outer completion bound."
      }
      Assert-QaEqual @(Get-ChildItem -LiteralPath $captureDirectory -Force).Count 0
    }
  }
  Test-QaCase 'acceptance process boundary waits for and kills a descendant that outlives its parent' {
    $captureDirectory = Join-Path $qaTestRoot 'bounded-descendant'
    [void][IO.Directory]::CreateDirectory($captureDirectory)
    $pidPath = Join-Path $qaTestRoot 'descendant.pid'
    $descendantPayload = [Convert]::ToBase64String(
      [Text.Encoding]::Unicode.GetBytes('Start-Sleep -Seconds 30')
    )
    $escapedHost = $qaHostPwsh.Replace("'", "''")
    $escapedPidPath = $pidPath.Replace("'", "''")
    $parentCommand = @"
`$start = [Diagnostics.ProcessStartInfo]::new()
`$start.FileName = '$escapedHost'
`$start.UseShellExecute = `$false
`$start.CreateNoWindow = `$true
`$start.WindowStyle = [Diagnostics.ProcessWindowStyle]::Hidden
foreach (`$argument in @('-NoLogo','-NoProfile','-NonInteractive','-EncodedCommand','$descendantPayload')) {
  [void]`$start.ArgumentList.Add(`$argument)
}
`$child = [Diagnostics.Process]::Start(`$start)
[IO.File]::WriteAllText('$escapedPidPath', [string]`$child.Id)
"@
    $fakeNativeRoot = Join-Path $qaTestRoot 'selected-native-helper'
    $fakeHelper = Join-Path $fakeNativeRoot 'bin\Hostx64\x64\vctip.exe'
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($fakeHelper))
    [IO.File]::WriteAllText($fakeHelper, 'Synthetic allowed-path marker; no executable is run from this path.')
    # The parent must exit before the deadline for the boundary to report the descendant
    # (otherwise it reports a plain timeout). A bare pwsh start alone can take ~0.5 s,
    # so 750 ms would leave no margin.
    foreach ($nativeCleanupEnabled in @($false, $true)) {
      $descendantBase = @{}
      foreach ($entry in $qaBoundaryBase.GetEnumerator()) { $descendantBase[$entry.Key] = $entry.Value }
      $helperPath = $null
      if ($nativeCleanupEnabled) {
        $descendantBase['VCToolsInstallDir'] = $fakeNativeRoot
        $helperPath = $fakeHelper
      }
      $caught = $null
      try {
        Invoke-AcceptanceBoundedProcess `
        -Name 'synthetic descendant escape' `
        -FilePath $qaHostPwsh `
        -Arguments @('-NoLogo','-NoProfile','-NonInteractive','-Command',$parentCommand) `
        -WorkingDirectory $qaRepo `
        -CaptureDirectory $captureDirectory `
        -TimeoutMilliseconds 3000 `
        -MaximumStdoutBytes 1024 `
        -MaximumStderrBytes 1024 `
        -TrustedPathDirectories $qaBoundaryPaths `
        -BaseEnvironment $descendantBase -NativeCompilerHelperPath $helperPath | Out-Null
      } catch { $caught = $_ }
      if ($null -eq $caught -or $caught.Exception.Message -notmatch 'descendants-remained-active') {
        throw 'An unknown descendant was accepted, including with native-helper cleanup enabled.'
      }
      if (-not (Test-Path -LiteralPath $pidPath -PathType Leaf)) {
        throw 'The synthetic parent did not prove that it started a descendant.'
      }
      $descendantId = [int]([IO.File]::ReadAllText($pidPath))
      Start-Sleep -Milliseconds 100
      if ($null -ne (Get-Process -Id $descendantId -ErrorAction SilentlyContinue)) {
        throw 'The rejected acceptance descendant remained alive after Job cleanup.'
      }
      Assert-QaEqual @(Get-ChildItem -LiteralPath $captureDirectory -Force).Count 0
    }
  }
  Test-QaCase 'acceptance child environment excludes ambient proxy credential build npm Cargo and provider variables' {
    $ambientNames = @(
      'HTTP_PROXY','HTTPS_PROXY','ALL_PROXY','OPENAI_API_KEY','ANTHROPIC_API_KEY',
      'HF_TOKEN','GITHUB_TOKEN','RUSTFLAGS','CARGO_ENCODED_RUSTFLAGS',
      'npm_config_proxy','CARGO_REGISTRIES_CRATES_IO_TOKEN','OLLAMA_HOST',
      'CODEHANGAR_OPENROUTER_API_KEY'
    )
    $saved = @{}
    try {
      foreach ($name in $ambientNames) {
        $saved[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
        [Environment]::SetEnvironmentVariable($name, "ambient-secret-$name", 'Process')
      }
      $probe = @'
$names = @('HTTP_PROXY','HTTPS_PROXY','ALL_PROXY','OPENAI_API_KEY','ANTHROPIC_API_KEY','HF_TOKEN','GITHUB_TOKEN','RUSTFLAGS','CARGO_ENCODED_RUSTFLAGS','npm_config_proxy','CARGO_REGISTRIES_CRATES_IO_TOKEN','OLLAMA_HOST','CODEHANGAR_OPENROUTER_API_KEY')
$values = [ordered]@{
  AMBIENT_DENYLIST_ABSENT = (@($names | Where-Object { $null -ne [Environment]::GetEnvironmentVariable($_, 'Process') }).Count -eq 0)
}
$values['TEMP'] = [Environment]::GetEnvironmentVariable('TEMP', 'Process')
$values['TMP'] = [Environment]::GetEnvironmentVariable('TMP', 'Process')
$values['EXPLICIT'] = [Environment]::GetEnvironmentVariable('CODEHANGAR_REAL_DATA_REQUIRED', 'Process')
[Console]::Out.Write(($values | ConvertTo-Json -Compress))
'@
      $captureDirectory = Join-Path $qaTestRoot 'bounded-environment'
      [void][IO.Directory]::CreateDirectory($captureDirectory)
      $result = Invoke-AcceptanceBoundedProcess `
        -Name 'synthetic environment probe' `
        -FilePath $qaHostPwsh `
        -Arguments @('-NoLogo','-NoProfile','-NonInteractive','-Command',$probe) `
        -WorkingDirectory $qaRepo `
        -CaptureDirectory $captureDirectory `
        -TimeoutMilliseconds 10000 `
        -MaximumStdoutBytes 8192 `
        -MaximumStderrBytes 1024 `
        -TrustedPathDirectories $qaBoundaryPaths `
        -BaseEnvironment $qaBoundaryBase `
        -ExplicitLaneEnvironment @{ CODEHANGAR_REAL_DATA_REQUIRED = '1' }
      $values = $result.Stdout | ConvertFrom-Json -AsHashtable
      Assert-QaEqual $values.AMBIENT_DENYLIST_ABSENT $true
      Assert-QaEqual $values.EXPLICIT '1'
      Assert-QaEqual $values.TEMP $values.TMP
      if (-not ([IO.Path]::GetFileName($values.TEMP)).StartsWith('ch-ac-', [StringComparison]::Ordinal) -or
          (Test-Path -LiteralPath $values.TEMP)) {
        throw 'Acceptance TEMP/TMP was not one cleaned private directory.'
      }
    } finally {
      foreach ($name in $ambientNames) {
        [Environment]::SetEnvironmentVariable($name, $saved[$name], 'Process')
      }
    }
  }
  Test-QaCase 'acceptance output is redacted before step evidence and failureReason is fixed' {
    $secretValue = 'fixture-sensitive-value-938104'
    $tokenValue = 'sk-' + 'ABCDEFGHIJKLMNOPQRSTUVWX'
    $numericPassword = '938104729'
    $awsSecret = 'aws-secret-fixture-4L1v3Th1s0ut'
    $npmToken = 'fixture-npmrc-auth-value-938104'
    $uriUser = 'fixture-uri-user'
    $uriPassword = 'fixture-uri-password'
    $genericCredential = '2468013579'
    $compositeSecret = 'nested-credential-value-938104'
    $sensitivePath = 'C:\Fixture User\Private Project\session-db-938104.json'
    $escapedSensitivePath = $sensitivePath.Replace('\', '\\')
    $uriSensitivePath = [Uri]::EscapeDataString($sensitivePath)
    $formSensitivePath = [Net.WebUtility]::UrlEncode($sensitivePath)
    $captureDirectory = Join-Path $qaTestRoot 'bounded-redaction'
    [void][IO.Directory]::CreateDirectory($captureDirectory)
    try {
      $script:EvidenceDir = $captureDirectory
      $script:acceptanceTrustedPathDirectories = $qaBoundaryPaths
      $script:acceptanceBaseEnvironment = $qaBoundaryBase
      $script:results.Clear()
      $upperSensitiveValue = $secretValue.ToUpperInvariant()
      $syntheticOutput = @(
        'authorization: Bearer rawbearer'
        'api_key=rawkey'
        'OPENAI_API_KEY="providerraw"'
        '{"CARGO_REGISTRIES_CRATES_IO_TOKEN":"cargoraw"}'
        ('HTTPS_PROXY=http://proxy-user:proxy' + '-pass@127.0.0.1')
        "{`"password`":$numericPassword}"
        "AWS_SECRET_ACCESS_KEY=$awsSecret"
        "//registry.npmjs.org/:_authToken=$npmToken"
        "uri=https://${uriUser}:${uriPassword}@example.invalid/private"
        "generic_credential_id=$genericCredential"
        $upperSensitiveValue
        $tokenValue
        $sensitivePath
        "debug-path=Some(`"$escapedSensitivePath`")"
        "json-path={`"path`":`"$escapedSensitivePath`"}"
        "uri-path=$uriSensitivePath"
        "form-path=$formSensitivePath"
        '{"credential": {'
        "  `"value`": `"$compositeSecret`""
        '}}'
      ) -join "`n"
      $outputBase64 = [Convert]::ToBase64String([Text.UTF8Encoding]::new($false).GetBytes($syntheticOutput))
      $command = "[Console]::Out.Write([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('$outputBase64')))"
      Invoke-AcceptanceStep `
        -Name 'Synthetic redaction evidence' `
        -DisplayCommand 'pwsh <redaction-fixture>' `
        -FilePath $qaHostPwsh `
        -Arguments @('-NoLogo','-NoProfile','-NonInteractive','-Command',$command) `
        -SensitiveValues @($secretValue,$sensitivePath) | Out-Null
      $logPath = Join-Path $captureDirectory 'synthetic-redaction-evidence.log'
      $log = [IO.File]::ReadAllText($logPath)
      foreach ($secret in @(
        'rawbearer','rawkey','providerraw','cargoraw','proxy-user','proxy-pass',
        $secretValue,$upperSensitiveValue,$tokenValue,$numericPassword,$awsSecret,
        $npmToken,$uriUser,$uriPassword,$genericCredential,$sensitivePath,
        $escapedSensitivePath,$uriSensitivePath,$formSensitivePath,$compositeSecret
      )) {
        if ($log.Contains($secret)) { throw 'A secret reached acceptance evidence.' }
      }
      if ($log -notmatch '<redacted>' -or $log -notmatch '<redacted-token>') {
        throw 'The acceptance evidence did not retain explicit redaction markers.'
      }
      Assert-QaEqual $script:results[0].failureReason $null

      $script:results.Clear()
      $caught = $null
      try {
        Invoke-AcceptanceStep `
          -Name 'Synthetic safe failure' `
          -DisplayCommand 'pwsh <safe-failure-fixture>' `
          -FilePath $qaHostPwsh `
          -Arguments @('-NoLogo','-NoProfile','-NonInteractive','-Command','exit 19') | Out-Null
      } catch { $caught = $_ }
      if ($null -eq $caught) { throw 'The synthetic nonzero child was accepted.' }
      Assert-QaEqual $script:results[0].failureReason 'native-exit:19'
      if ($script:results[0].failureReason -match 'secret|path|Exception') {
        throw 'The step failureReason retained unsafe child or exception text.'
      }
    } finally {
      $script:EvidenceDir = $qaTestRoot
      $script:acceptanceTrustedPathDirectories = @()
      $script:acceptanceBaseEnvironment = @{}
      $script:acceptanceNativeBuildEnvironment = @{}
    }
  }
  Test-QaCase 'private RealData output is validated in memory and never persisted' {
    $captureDirectory = Join-Path $qaTestRoot 'private-realdata-evidence'
    [void][IO.Directory]::CreateDirectory($captureDirectory)
    $privatePath = 'C:\Users\sample-user\Private Sessions\case-938104\session.jsonl'
    $privateSession = 'private-session-name-938104'
    $privateDatabaseId = 'db-7f74e8d2-9c53-41ba-8a19-938104private'
    $privateMetadata = 'latest-topic=synthetic-private-topic-938104'
    $privatePrefix = @(
      "discoveredPath=$privatePath"
      "sessionName=$privateSession"
      "databaseId=$privateDatabaseId"
      $privateMetadata
    ) -join "`n"
    $privateFragments = @(
      $privatePath
      $privatePath.Replace('\', '\\')
      $privateSession
      $privateDatabaseId
      $privateMetadata
    )
    $actualBoundary = (Get-Command Invoke-AcceptanceBoundedProcess -CommandType Function).ScriptBlock
    try {
      $script:EvidenceDir = $captureDirectory
      $script:acceptanceBaseEnvironment = @{}
      $script:acceptanceNativeBuildEnvironment = @{}
      $script:results.Clear()
      Set-Item -LiteralPath Function:\Invoke-AcceptanceBoundedProcess -Value {
        [pscustomobject]@{
          ExitCode = 0
          Stdout = $script:qaPrivateTranscript
          Stderr = ''
          ElapsedMilliseconds = 1
          ActiveProcessesAtCompletion = 0
        }
      }

      $script:qaPrivateTranscript = $privatePrefix + "`n" + $qaPass
      $privateResult = Invoke-AcceptanceStep `
        -Name 'Synthetic private RealData success' `
        -DisplayCommand 'cargo test -p synthetic -- --exact' `
        -FilePath $qaHostPwsh `
        -Arguments @('-NoProfile') `
        -ExpectedPassedTests 1 `
        -ExplicitLaneEnvironment @{ CODEHANGAR_REAL_DATA_REQUIRED = '1' }
      Assert-QaEqual $privateResult.Stdout ''
      Assert-QaEqual $privateResult.Stderr ''

      $successLogPath = Join-Path $captureDirectory 'synthetic-private-realdata-success.log'
      $successLog = [IO.File]::ReadAllText($successLogPath)
      $expectedSuccessLines = @(
        '$ <private-output-withheld>'
        '[private-output-withheld]'
        'status=PASS'
        'nativeExit=0'
        'testFormat=rust-libtest'
        'completeSuites=1'
        'passed=1'
        'ignored=0'
        'measured=0'
        'expectedPassed=1'
      )
      $actualSuccessLines = @($successLog -split '\r?\n' | Where-Object { $_.Length -gt 0 })
      if (@(Compare-Object -ReferenceObject $expectedSuccessLines -DifferenceObject $actualSuccessLines -SyncWindow 0).Count -ne 0) {
        throw 'A successful private-output step persisted something other than its fixed evidence summary.'
      }
      $successManifest = [pscustomobject]@{ results = @($script:results) } | ConvertTo-Json -Depth 8
      foreach ($privateFragment in $privateFragments) {
        if ($successLog.Contains($privateFragment) -or $successManifest.Contains($privateFragment)) {
          throw 'Synthetic private RealData content reached a success log or manifest.'
        }
      }
      if ($successLog -match '\[(?:stdout|stderr)\]') {
        throw 'A private-output success log retained a raw output section.'
      }

      $script:results.Clear()
      $script:qaPrivateTranscript = $privatePrefix + "`nWarning: truncated output`n" + $qaPass
      $caught = $null
      try {
        Invoke-AcceptanceStep `
          -Name 'Synthetic private RealData refusal' `
          -DisplayCommand 'cargo test -p synthetic -- --exact' `
          -FilePath $qaHostPwsh `
          -Arguments @('-NoProfile') `
          -ExpectedPassedTests 1 `
          -ExplicitLaneEnvironment @{ CODEHANGAR_REAL_DATA_REQUIRED = '1' } | Out-Null
      } catch {
        $caught = $_
      }
      if ($null -eq $caught) { throw 'A malformed private RealData transcript was accepted.' }
      Assert-QaEqual $script:results.Count 1
      Assert-QaEqual $script:results[0].status 'FAIL'
      Assert-QaEqual $script:results[0].failureReason 'test-evidence-rejected'
      $failureLogPath = Join-Path $captureDirectory 'synthetic-private-realdata-refusal.log'
      $failureLog = [IO.File]::ReadAllText($failureLogPath)
      $expectedFailureLines = @(
        '$ <private-output-withheld>'
        '[private-output-withheld]'
        'status=FAIL'
        'nativeExit=1'
        'failureReason=test-evidence-rejected'
      )
      $actualFailureLines = @($failureLog -split '\r?\n' | Where-Object { $_.Length -gt 0 })
      if (@(Compare-Object -ReferenceObject $expectedFailureLines -DifferenceObject $actualFailureLines -SyncWindow 0).Count -ne 0) {
        throw 'A refused private-output step persisted something other than its fixed evidence summary.'
      }
      $failureManifest = [pscustomobject]@{ results = @($script:results) } | ConvertTo-Json -Depth 8
      foreach ($privateFragment in $privateFragments) {
        if ($failureLog.Contains($privateFragment) -or $failureManifest.Contains($privateFragment)) {
          throw 'Synthetic private RealData content reached a failure log or manifest.'
        }
      }
      if ($failureLog -match '\[(?:stdout|stderr)\]') {
        throw 'A private-output failure log retained a raw output section.'
      }
    } finally {
      Set-Item -LiteralPath Function:\Invoke-AcceptanceBoundedProcess -Value $actualBoundary
      $script:qaPrivateTranscript = $null
      $script:EvidenceDir = $qaTestRoot
      $script:acceptanceTrustedPathDirectories = @()
      $script:acceptanceBaseEnvironment = @{}
      $script:acceptanceNativeBuildEnvironment = @{}
    }
  }
  Test-QaCase 'acceptance binds one clean commit tree and branch before lanes and rechecks it in finally' {
    $stateFunctions = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
      $node.Name -eq 'Get-AcceptanceCleanSourceState'
    }, $true))
    Assert-QaEqual $stateFunctions.Count 1
    $gitCalls = @($stateFunctions[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Invoke-CodeHangarGit'
    }, $true))
    Assert-QaEqual $gitCalls.Count 4
    foreach ($pattern in @(
      "'rev-parse',\s*'--verify',\s*'HEAD'",
      "'rev-parse',\s*'--verify',\s*'HEAD\^\{tree\}'",
      "'branch',\s*'--show-current'",
      "'status',\s*'--porcelain=v1',\s*'--untracked-files=all'"
    )) {
      Assert-QaEqual @($gitCalls | Where-Object { $_.Extent.Text -match $pattern }).Count 1
    }
    $cleanChecks = @($stateFunctions[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Assert-CodeHangarCleanSourceState'
    }, $true))
    Assert-QaEqual $cleanChecks.Count 1
    if ($cleanChecks[0].Extent.Text -notmatch '-HeadExitCode\s+\$head\.ExitCode' -or
        $cleanChecks[0].Extent.Text -notmatch '-StatusExitCode\s+\$status\.ExitCode' -or
        $cleanChecks[0].Extent.Text -notmatch '-Porcelain\s+\$porcelain') {
      throw 'The acceptance clean-source helper no longer uses the fail-closed release validator.'
    }

    $before = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.AssignmentStatementAst] -and
      $node.Left.Extent.Text -eq '$sourceStateBefore'
    }, $true))
    $after = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.AssignmentStatementAst] -and
      $node.Left.Extent.Text -eq '$sourceStateAfter'
    }, $true))
    Assert-QaEqual $before.Count 1
    Assert-QaEqual $after.Count 1
    Assert-QaEqual $before[0].Parent $qaAst.EndBlock
    $laneTry = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.TryStatementAst] -and
      $node.Parent -eq $qaAst.EndBlock -and
      $node.Body.Extent.Text -match '\$Lane\s+-contains\s+"Baseline"'
    }, $true))
    Assert-QaEqual $laneTry.Count 1
    if ($before[0].Extent.StartOffset -ge $laneTry[0].Extent.StartOffset) {
      throw 'Clean-source preflight moved after lane execution.'
    }
    if ($null -eq $laneTry[0].Finally -or
        $after[0].Extent.StartOffset -lt $laneTry[0].Finally.Extent.StartOffset -or
        $after[0].Extent.EndOffset -gt $laneTry[0].Finally.Extent.EndOffset) {
      throw 'The final clean-source proof is no longer inside the lane finally block.'
    }
    $finallyText = $laneTry[0].Finally.Extent.Text
    foreach ($comparison in @(
      '$sourceStateAfter.Commit -cne $sourceStateBefore.Commit',
      '$sourceStateAfter.Tree -cne $sourceStateBefore.Tree',
      '$sourceStateAfter.Branch -cne $sourceStateBefore.Branch'
    )) {
      if ($finallyText -notmatch [regex]::Escape($comparison)) {
        throw "Final provenance omitted exact comparison: $comparison"
      }
    }
    if ($finallyText -notmatch [regex]::Escape('$sourceClean = $sourceStateAfter.SourceClean -eq $true')) {
      throw 'Final provenance no longer records a successful clean-state proof.'
    }
    $provenanceSource = Get-Content -LiteralPath $qaWrapper -Raw
    if ($provenanceSource -match '\$env:COMPUTERNAME' -or
        $provenanceSource -notmatch 'machine\s*=\s*\[Environment\]::MachineName') {
      throw 'The acceptance manifest must use the OS machine name, not a mutable environment variable.'
    }
  }
  Test-QaCase 'EvidenceDir is a new fixed-local plain directory and is never force-created' {
    $creations = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'New-Item' -and
      $node.Extent.Text -match '\$EvidenceDir\b'
    }, $true))
    Assert-QaEqual $creations.Count 1
    if ($creations[0].Extent.Text -match '(?i)-Force\b' -or
        $creations[0].Extent.Text -notmatch '(?i)-ItemType\s+Directory\b' -or
        $creations[0].Extent.Text -notmatch '(?i)-ErrorAction\s+Stop\b') {
      throw 'EvidenceDir creation must be a non-forcing, fail-closed directory create.'
    }
    $sourcePreflight = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.AssignmentStatementAst] -and
      $node.Left.Extent.Text -eq '$sourceStateBefore'
    }, $true))
    Assert-QaEqual $sourcePreflight.Count 1
    if ($sourcePreflight[0].Extent.StartOffset -ge $creations[0].Extent.StartOffset) {
      throw 'EvidenceDir creation moved before the clean-source preflight.'
    }
    $existence = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Test-Path' -and
      $node.Extent.Text -match '-LiteralPath\s+\$EvidenceDir\b'
    }, $true))
    Assert-QaEqual $existence.Count 1
    if ($existence[0].Extent.StartOffset -ge $creations[0].Extent.StartOffset) {
      throw 'EvidenceDir is not refused before creation when the path already exists.'
    }
    $containment = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.IfStatementAst] -and
      $node.Extent.StartOffset -lt $creations[0].Extent.StartOffset -and
      $node.Extent.Text -match '\$EvidenceDir\.StartsWith\(\$allowedPrefix' -and
      $node.Extent.Text -match 'OrdinalIgnoreCase'
    }, $true))
    Assert-QaEqual $containment.Count 1
    $pathChecks = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Assert-FixedLocalPathChain' -and
      $node.Extent.Text -match '-Path\s+\$EvidenceDir\b'
    }, $true))
    Assert-QaEqual $pathChecks.Count 2
    if (@($pathChecks | Where-Object {
          $_.Extent.StartOffset -lt $creations[0].Extent.StartOffset -and
          $_.Extent.Text -notmatch '-RequireExisting\b'
        }).Count -ne 1 -or
        @($pathChecks | Where-Object {
          $_.Extent.StartOffset -gt $creations[0].Extent.StartOffset -and
          $_.Extent.Text -match '-RequireExisting\b'
        }).Count -ne 1) {
      throw 'EvidenceDir must be checked as fixed-local both before and after creation.'
    }
    $plainDirectoryGuards = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.IfStatementAst] -and
      $node.Extent.StartOffset -gt $creations[0].Extent.StartOffset -and
      $node.Extent.Text -match '\$evidenceItem\.Attributes\s+-band\s+\[System\.IO\.FileAttributes\]::ReparsePoint' -and
      $node.Extent.Text -match '\$evidenceItem\.PSIsContainer'
    }, $true))
    Assert-QaEqual $plainDirectoryGuards.Count 1
  }
  Test-QaCase 'manifest binds clean source provenance, fails on drift and never replaces prior evidence' {
    $laneTry = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.TryStatementAst] -and
      $node.Parent -eq $qaAst.EndBlock -and
      $node.Body.Extent.Text -match '\$Lane\s+-contains\s+"Baseline"'
    }, $true))
    Assert-QaEqual $laneTry.Count 1
    $finallyText = $laneTry[0].Finally.Extent.Text
    foreach ($contract in @(
      'schemaVersion = 2',
      'gitCommit     = $sourceStateBefore.Commit',
      'gitTree       = $sourceStateBefore.Tree',
      'gitBranch     = $sourceStateBefore.Branch',
      'sourceClean   = $sourceClean',
      'status        = $manifestStatus',
      'failureReason = $failureReason',
      "'acceptance-lane-failed'",
      "'source-provenance-validation-failed'",
      'provenanceFailureReason = if ($null -eq $provenanceFailure)'
    )) {
      if ($finallyText -notmatch [regex]::Escape($contract)) {
        throw "Acceptance manifest omitted provenance contract: $contract"
      }
    }
    if ($finallyText -notmatch [regex]::Escape('$manifestStatus = if ($null -eq $failure -and $null -eq $provenanceFailure)') -or
        $finallyText -notmatch '\[System\.IO\.FileMode\]::CreateNew' -or
        $finallyText -match 'Set-Content[^\r\n]*manifest\.json') {
      throw 'Manifest status or create-new semantics no longer fail closed.'
    }
    $terminal = @($qaAst.EndBlock.Statements | Where-Object {
      $_ -is [Management.Automation.Language.IfStatementAst] -and
      $_.Extent.StartOffset -gt $laneTry[0].Extent.EndOffset
    })
    Assert-QaEqual $terminal.Count 3
    if ($terminal[0].Extent.Text -notmatch '^if\s*\(\$null -ne \$failure\)' -or
        $terminal[0].Extent.Text -notmatch "throw\s+'Acceptance lane failed; inspect its bounded step log and manifest\.'" -or
        $terminal[1].Extent.Text -notmatch '^if\s*\(\$null -ne \$provenanceFailure\)' -or
        $terminal[1].Extent.Text -notmatch "throw\s+'Acceptance source provenance validation failed; inspect the manifest\.'" -or
        $terminal[2].Extent.Text -notmatch '^if\s*\(\$null -ne \$manifestFailure\)' -or
        ($finallyText + ($terminal.Extent.Text -join "`n")) -match '\.Exception\.Message') {
      throw 'Acceptance terminal failures are no longer ordered and safely summarized.'
    }
  }
  Test-QaCase 'one executed test passes' { Invoke-QaTranscript $qaPass $true }
  Test-QaCase 'separate Cargo diagnostic announcements reconcile with complete stdout suites' {
    $stdout = @"
running 2 tests
test native_c_archive_links_and_runs ... ok
test actual_blake3_native_assembly_links_and_runs ... ok
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
"@
    $stderr = "Finished test profile`nRunning unittests src/lib.rs (native-fixture.exe)`nDoc-tests native_fixture`n"
    $evidence = Assert-CargoTestEvidence -StandardOutput $stdout -StandardError $stderr -ExpectedPassedTests 2
    Assert-QaEqual $evidence.completeSuites 2
    Assert-QaEqual $evidence.passed 2
    foreach ($invalidDiagnostic in @($stderr + "Running unittests unfinished.rs (unfinished.exe)`n",
        $stderr + "error: test failed`n", $stderr + "truncated output`n")) {
      $rejected = $false
      try { Assert-CargoTestEvidence -StandardOutput $stdout -StandardError $invalidDiagnostic -ExpectedPassedTests 2 | Out-Null } catch { $rejected = $true }
      if (-not $rejected) { throw 'Separate Cargo streams admitted an unfinished announced suite, test failure or truncation.' }
    }
  }
  Test-QaCase 'zero matching tests refuses exit-code-only green' {
    Invoke-QaTranscript "running 0 tests`ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 179 filtered out; finished in 0.00s`n" $false
  }
  Test-QaCase 'only ignored tests refuses green' {
    Invoke-QaTranscript "running 1 test`ntest tests::synthetic ... ignored`ntest result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s`n" $false
  }
  Test-QaCase 'missing output refuses green' { Invoke-QaTranscript '' $false }
  Test-QaCase 'missing terminal summary refuses green' { Invoke-QaTranscript "running 1 test`ntest tests::synthetic ... ok`n" $false }
  Test-QaCase 'truncated terminal summary refuses green' {
    Invoke-QaTranscript "running 1 test`ntest result: ok. 1 passed; 0 failed;" $false
  }
  Test-QaCase 'later unfinished suite cannot reuse earlier success' { Invoke-QaTranscript ($qaPass + "running 2 tests`n") $false }
  Test-QaCase 'failed summary refuses even if native exit was lost' {
    Invoke-QaTranscript "running 1 test`ntest tests::synthetic ... FAILED`ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s`n" $false
  }
  Test-QaCase 'valid stdout never overrides nonzero native exit' { Invoke-QaTranscript $qaPass $false 101 }
  Test-QaCase 'summary without running count refuses green' {
    Invoke-QaTranscript ($qaPass -replace 'running 1 test\r?\n', '') $false
  }
  Test-QaCase 'running count must equal completed outcomes' {
    Invoke-QaTranscript ($qaPass -replace 'running 1 test', 'running 2 tests') $false
  }
  Test-QaCase 'explicit truncation marker refuses earlier success' { Invoke-QaTranscript ($qaPass + 'Warning: truncated output') $false }
  Test-QaCase 'zero-test doc suite may accompany genuinely executed tests' {
    Invoke-QaTranscript ($qaPass + "   Doc-tests synthetic`nrunning 0 tests`ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s`n") $true
    Assert-QaEqual $script:results[0].testEvidence.completeSuites 2
    Assert-QaEqual $script:results[0].testEvidence.passed 1
  }
  Test-QaCase 'later announced suite without a header is incomplete' { Invoke-QaTranscript ($qaPass + '   Running unittests next.rs (synthetic.exe)') $false }
  Test-QaCase 'multiple completed suites aggregate actual passes' {
    Invoke-QaTranscript ($qaPass + $qaPass) $true 0 2
    Assert-QaEqual $script:results[0].testEvidence.passed 2
    Assert-QaEqual $script:results[0].testEvidence.expectedPassed 2
  }
  Test-QaCase 'exact selected-test count is enforced' { Invoke-QaTranscript $qaPass $false 0 2 }
  Test-QaCase 'one passing and one ignored test is not all-ignored' {
    Invoke-QaTranscript "running 2 tests`ntest first ... ok`ntest second ... ignored`ntest result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s`n" $true 0 1
    Assert-QaEqual $script:results[0].testEvidence.ignored 1
  }
  Test-QaCase 'trailing test failure cannot reuse earlier success' { Invoke-QaTranscript ($qaPass + 'test another ... FAILED') $false }
  Test-QaCase 'non-test steps retain their exit-code contract' {
    $script:results.Clear()
    $script:EvidenceDir = $qaTestRoot
    $script:acceptanceTrustedPathDirectories = $qaBoundaryPaths
    $script:acceptanceBaseEnvironment = $qaBoundaryBase
    Invoke-AcceptanceStep `
      -Name 'Synthetic non-test command' `
      -DisplayCommand 'pwsh <synthetic-noop>' `
      -FilePath $qaHostPwsh `
      -Arguments @('-NoLogo','-NoProfile','-NonInteractive','-Command','exit 0') | Out-Null
    Assert-QaEqual $script:results[0].status 'PASS'
    Assert-QaEqual $script:results[0].testEvidence $null
  }
  Test-QaCase 'all exact cargo selections declare an expected count' {
    $steps = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and $node.GetCommandName() -eq 'Invoke-AcceptanceStep'
    }, $true))
    foreach ($step in $steps) {
      if ($step.Extent.Text -match 'cargo test' -and $step.Extent.Text -match '--exact') {
        if ($step.Extent.Text -notmatch '-ExpectedPassedTests 1\b') { throw 'An exact cargo selection omitted its expected count.' }
      }
    }
  }
  Test-QaCase 'ignored discovery tests are explicitly and exhaustively classified by lane' {
    $realDiscovery = @(Get-QaLiteralArrayValues -ScriptAst $qaAst -VariableName 'realDiscoveryTestNames')
    $dataStressDiscovery = @(Get-QaLiteralArrayValues -ScriptAst $qaAst -VariableName 'dataStressDiscoveryTestNames')
    Assert-QaEqual $realDiscovery.Count 16
    Assert-QaEqual $dataStressDiscovery.Count 1
    Assert-QaEqual $dataStressDiscovery[0] 'tests::synthetic_folder_search_memo_and_time'

    $declared = @($realDiscovery) + @($dataStressDiscovery)
    $duplicates = @($declared | Group-Object | Where-Object Count -gt 1)
    if ($duplicates.Count) { throw "Discovery acceptance classifications overlap: $($duplicates.Name -join ', ')." }

    $discoveryRoot = Join-Path $qaRepo 'crates/hangar-discovery'
    $ignoredPattern = '(?ms)#\[ignore(?:\s*=\s*"[^"]*")?\]\s*(?:#\[[^\]]+\]\s*)*fn\s+([A-Za-z0-9_]+)\s*\('
    $ignored = @(Get-ChildItem -LiteralPath $discoveryRoot -Recurse -File -Filter '*.rs' | ForEach-Object {
      $relative = [IO.Path]::GetRelativePath($discoveryRoot, $_.FullName).Replace('\', '/')
      $source = Get-Content -LiteralPath $_.FullName -Raw
      [regex]::Matches($source, $ignoredPattern) | ForEach-Object {
        if ($relative -eq 'src/lib.rs') {
          'tests::' + $_.Groups[1].Value
        } else {
          # A future ignored integration/module test must fail this comparison and be reviewed;
          # its Cargo target/module prefix cannot safely be inferred from a file name here.
          $relative + '::' + $_.Groups[1].Value
        }
      }
    })
    $difference = @(Compare-Object -ReferenceObject $ignored -DifferenceObject $declared)
    if ($difference.Count) {
      throw "Ignored hangar-discovery tests and acceptance classifications differ: $($difference | Out-String)"
    }

    $realLoops = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.ForEachStatementAst] -and
      $node.Condition.Extent.Text -eq '$realDiscoveryTestNames'
    }, $true))
    Assert-QaEqual $realLoops.Count 1
    if ($realLoops[0].Extent.Text -notmatch [regex]::Escape('$realDiscoveryTestName -- --ignored --exact') -or
        $realLoops[0].Extent.Text -notmatch '-ExpectedPassedTests\s+1\b') {
      throw 'RealData no longer selects each classified discovery test exactly once.'
    }

    $stressLoops = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.ForEachStatementAst] -and
      $node.Condition.Extent.Text -eq '$dataStressDiscoveryTestNames'
    }, $true))
    Assert-QaEqual $stressLoops.Count 1
    if ($stressLoops[0].Extent.Text -notmatch [regex]::Escape('$dataStressDiscoveryTestName -- --ignored --exact') -or
        $stressLoops[0].Extent.Text -notmatch '-ExpectedPassedTests\s+1\b') {
      throw 'DataStress no longer selects its classified discovery fixture exactly once.'
    }
  }
  Test-QaCase 'every RealData discovery test fail-closes its missing prerequisite' {
    $realDiscovery = @(Get-QaLiteralArrayValues -ScriptAst $qaAst -VariableName 'realDiscoveryTestNames')
    Assert-QaEqual $realDiscovery.Count 16
    $clearedOverrides = @(Get-QaLiteralArrayValues -ScriptAst $qaAst -VariableName 'realDataClearedOverrideNames')
    $expectedClearedOverrides = @(
      'CODEHANGAR_DISCOVERY_INCLUDE_TECHNICAL'
      'CODEHANGAR_DISCOVERY_SMOKE_ROOT'
      'CODEHANGAR_DISCOVERY_SOURCE_KIND'
    )
    Assert-QaEqual $clearedOverrides.Count $expectedClearedOverrides.Count
    if (@(Compare-Object -ReferenceObject $expectedClearedOverrides -DifferenceObject $clearedOverrides).Count -ne 0) {
      throw "RealData fixture override denylist changed: $($clearedOverrides -join ', ')"
    }

    $explicitInputs = @(Get-QaLiteralArrayValues -ScriptAst $qaAst -VariableName 'realDataExplicitInputNames')
    $expectedExplicitInputs = @(
      'CODE_HANGAR_TEST_SESSION_CWD'
    )
    Assert-QaEqual $explicitInputs.Count $expectedExplicitInputs.Count
    if (@(Compare-Object -ReferenceObject $expectedExplicitInputs -DifferenceObject $explicitInputs).Count -ne 0) {
      throw "RealData explicit input list changed: $($explicitInputs -join ', ')"
    }

    $realDataBlocks = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.IfStatementAst] -and
      $node.Clauses.Item1.Extent.Text -eq '$Lane -contains "RealData"' -and
      $node.Extent.Text -match 'foreach\s*\(\$realDiscoveryTestName\s+in\s+\$realDiscoveryTestNames\)'
    }, $true))
    Assert-QaEqual $realDataBlocks.Count 1
    $realDataBlockText = $realDataBlocks[0].Extent.Text
    foreach ($requiredFragment in @(
      "`$explicitValues = @{ CODEHANGAR_REAL_DATA_REQUIRED = '1' }",
      "if (`$realDiscoveryTestName -eq 'tests::configured_session_cwd_discovery')",
      "`$explicitValues['CODE_HANGAR_TEST_SESSION_CWD'] = `$resolvedRealSessionCwd",
      '-FilePath $cargo',
      '-NativeBuildEnvironment',
      '-PrivateOutputSummary',
      '-ExplicitLaneEnvironment $explicitValues',
      '-SensitiveValues $sensitiveValues'
    )) {
      if (-not $realDataBlockText.Contains($requiredFragment)) {
        throw "RealData no longer clears and restores its fixture overrides: missing $requiredFragment"
      }
    }
    if ($realDataBlockText -match 'Invoke-WithAcceptanceProcessEnvironment|\$env:') {
      throw 'RealData mutates the parent environment instead of using the child allowlist.'
    }
    $realDataSteps = @($realDataBlocks[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Invoke-AcceptanceStep'
    }, $true))
    Assert-QaEqual $realDataSteps.Count 2
    foreach ($realDataStep in $realDataSteps) {
      if ($realDataStep.Extent.Text -notmatch '(?m)^\s*-PrivateOutputSummary\s*`?\s*$') {
        throw 'A RealData step can persist its discovered stdout or stderr.'
      }
    }

    $realDataPreflight = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.IfStatementAst] -and
      $node.Clauses.Item1.Extent.Text -eq '$Lane -contains ''RealData''' -and
      $node.Extent.Text -match 'RealSessionCwd'
    }, $true))
    Assert-QaEqual $realDataPreflight.Count 1
    if ($realDataPreflight[0].Extent.Text -notmatch 'Assert-FixedLocalPathChain' -or
        $realDataPreflight[0].Extent.Text -notmatch 'RequireExisting') {
      throw 'RealData explicit inputs are no longer validated as existing fixed-local paths.'
    }

    $discoverySource = Get-Content -LiteralPath (Join-Path $qaRepo 'crates/hangar-discovery/src/lib.rs') -Raw
    if ($discoverySource -notmatch '(?s)fn\s+real_data_is_required\s*\(\).*?CODEHANGAR_REAL_DATA_REQUIRED' -or
        $discoverySource -notmatch '(?s)macro_rules!\s+require_real_data\s*\{.*?skip_or_fail_missing_real_data\(\$message\).*?return;') {
      throw 'The shared RealData missing-prerequisite guard is absent or no longer fail-closed.'
    }
    foreach ($qualifiedName in $realDiscovery) {
      $functionName = $qualifiedName.Split('::')[-1]
      $pattern = '(?ms)^\s*fn\s+' + [regex]::Escape($functionName) +
        '\s*\(\)\s*\{(?<body>.*?)(?=^\s*#\[test\]|\z)'
      $matches = @([regex]::Matches($discoverySource, $pattern))
      if ($matches.Count -ne 1 -or
          $matches[0].Groups['body'].Value -notmatch '\brequire_real_data!\s*\(') {
        throw "RealData test '$qualifiedName' can pass without invoking the shared prerequisite guard."
      }
    }
  }
  Test-QaCase 'every real hangar-api acceptance test is exact and fail-closed' {
    $realApi = @(Get-QaLiteralArrayValues -ScriptAst $qaAst -VariableName 'realApiTestNames')
    Assert-QaEqual $realApi.Count 3
    $wslApi = 'tests::real_wsl_opt_out_does_not_start_a_stopped_distro'

    $apiSource = Get-Content -LiteralPath (Join-Path $qaRepo 'crates/hangar-api/src/lib.rs') -Raw
    $ignoredRealPattern = '(?ms)#\[ignore(?:\s*=\s*"[^"]*")?\]\s*(?:#\[[^\]]+\]\s*)*fn\s+(real_[A-Za-z0-9_]+)\s*\('
    $ignoredReal = @([regex]::Matches($apiSource, $ignoredRealPattern) | ForEach-Object {
      'tests::' + $_.Groups[1].Value
    })
    $declaredReal = @($realApi) + @($wslApi)
    $difference = @(Compare-Object -ReferenceObject $ignoredReal -DifferenceObject $declaredReal)
    if ($difference.Count) {
      throw "Ignored real hangar-api tests and acceptance classifications differ: $($difference | Out-String)"
    }

    if ($apiSource -notmatch '(?s)fn\s+real_data_is_required\s*\(\).*?CODEHANGAR_REAL_DATA_REQUIRED' -or
        $apiSource -notmatch '(?s)macro_rules!\s+require_real_data\s*\{.*?skip_or_fail_missing_real_data\(\$message\).*?return;') {
      throw 'The shared hangar-api real-data guard is absent or no longer fail-closed.'
    }
    foreach ($qualifiedName in $declaredReal) {
      $functionName = $qualifiedName.Split('::')[-1]
      $pattern = '(?ms)^\s*fn\s+' + [regex]::Escape($functionName) +
        '\s*\(\)\s*\{(?<body>.*?)(?=^\s*#\[test\]|\z)'
      $matches = @([regex]::Matches($apiSource, $pattern))
      if ($matches.Count -ne 1 -or
          $matches[0].Groups['body'].Value -notmatch '\brequire_real_data!\s*\(') {
        throw "Real hangar-api test '$qualifiedName' can pass without invoking the shared prerequisite guard."
      }
    }

    $realApiLoops = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.ForEachStatementAst] -and
      $node.Condition.Extent.Text -eq '$realApiTestNames'
    }, $true))
    Assert-QaEqual $realApiLoops.Count 1
    if ($realApiLoops[0].Extent.Text -notmatch [regex]::Escape('$realApiTestName -- --ignored --exact') -or
        $realApiLoops[0].Extent.Text -notmatch '-ExpectedPassedTests\s+1\b' -or
        $realApiLoops[0].Extent.Text -notmatch [regex]::Escape('CODEHANGAR_TEST_ACTIVE_PROJECT_PATH = $repoRoot') -or
        $realApiLoops[0].Extent.Text -notmatch '-ExplicitLaneEnvironment' -or
        $realApiLoops[0].Extent.Text -notmatch '-NativeBuildEnvironment' -or
        $realApiLoops[0].Extent.Text -notmatch '-PrivateOutputSummary') {
      throw 'RealData no longer selects each hangar-api test exactly once with its active-project precondition.'
    }

    $wslSteps = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Invoke-AcceptanceStep' -and
      $node.Extent.Text -match '-Name\s+"WSL opt-out lifecycle"'
    }, $true))
    Assert-QaEqual $wslSteps.Count 1
    if ($wslSteps[0].Extent.Text -notmatch [regex]::Escape($wslApi) -or
        $wslSteps[0].Extent.Text -notmatch '--ignored\s+--exact' -or
        $wslSteps[0].Extent.Text -notmatch '-ExpectedPassedTests\s+1\b' -or
        $wslSteps[0].Extent.Text -notmatch [regex]::Escape("-ExplicitLaneEnvironment @{ CODEHANGAR_REAL_DATA_REQUIRED = '1' }") -or
        $wslSteps[0].Extent.Text -notmatch '-NativeBuildEnvironment' -or
        $wslSteps[0].Extent.Text -notmatch '-PrivateOutputSummary') {
      throw 'WslOff no longer selects its fail-closed real-machine test exactly once.'
    }
  }
  Test-QaCase 'Gate3 executes the exact ignored fixture-transport journey once' {
    $gate = @($qaAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.GetCommandName() -eq 'Invoke-AcceptanceStep' -and
      $node.Extent.Text -match '-Name "Gate 3 fixture-transport real-file journey"'
    }, $true))
    Assert-QaEqual $gate.Count 1
    # The lane selects one deliberately ignored, crate-internal fixture journey.
    if ($gate[0].Extent.Text -notmatch 'gate3_final_remove_journey_on_real_files' -or
        $gate[0].Extent.Text -match 'gate3_primary_final_remove_preview_on_real_files' -or
        $gate[0].Extent.Text -notmatch '-ExpectedPassedTests\s+1\b' -or
        $gate[0].Extent.Text -notmatch '-FilePath\s+\$cargo' -or
        $gate[0].Extent.Text -notmatch "'--locked','--offline','-p','hangar-mutation'" -or
        $gate[0].Extent.Text -notmatch "'--ignored','--exact','--nocapture','--test-threads=1'") {
      throw 'Gate3 was silently redefined.'
    }
    $nativeCommands = @($gate[0].FindAll({
      param($node)
      $node -is [Management.Automation.Language.CommandAst] -and
      $node.Extent.Text -match '^\s*&\s+\$cargo\s+test\b'
    }, $true))
    Assert-QaEqual $nativeCommands.Count 0
  }
} finally {
  $global:LASTEXITCODE = $qaSavedExit
  # This test owns only the unique directory it just created, not the temp root.
  $qaResolved = [IO.Path]::GetFullPath($qaTestRoot)
  if (-not $qaResolved.StartsWith($qaTempParent + '\codehangar-acceptance-guard-', [StringComparison]::OrdinalIgnoreCase) -or
      ((Get-Item -LiteralPath $qaResolved).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'Synthetic test cleanup refused: unexpected owned directory.'
  }
  Remove-Item -LiteralPath $qaResolved -Recurse -Force
}

$qaChecks | ConvertTo-Json -Depth 3
$qaFailed = @($qaChecks | Where-Object { -not $_.passed })
if ($qaFailed.Count) { throw "$($qaFailed.Count)/$($qaChecks.Count) acceptance evidence checks failed." }
Write-Output "$($qaChecks.Count)/$($qaChecks.Count) acceptance evidence checks passed. No Cargo, Git or acceptance lane was executed."
