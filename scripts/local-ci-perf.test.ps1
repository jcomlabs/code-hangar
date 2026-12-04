[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$repoRoot = Split-Path -Parent $PSScriptRoot
$localCiPath = Join-Path $PSScriptRoot 'local-ci.ps1'
$machineName = [Environment]::MachineName
$script:PerfMachineName = $machineName
. (Join-Path $PSScriptRoot 'packaging-common.ps1')

$tokens = $null
$parseErrors = $null
$localCiAst = [Management.Automation.Language.Parser]::ParseFile(
  $localCiPath, [ref]$tokens, [ref]$parseErrors)
if ($parseErrors.Count) { throw ($parseErrors | Out-String) }

$functionNames = @(
  'New-PerfConfiguration',
  'Test-PerfIntegerValue',
  'Assert-PerfSourceState',
  'Assert-PerfBaselineObject',
  'Read-PerfBaseline',
  'Assert-PerfStepCoverage',
  'Assert-PerfCurrentTimings',
  'Assert-PerfToolchainContract',
  'Assert-PerfFileHash',
  'Get-PerfRegressions',
  'Write-PerfBaseline'
)
foreach ($functionName in $functionNames) {
  $definitions = @($localCiAst.FindAll({
    param($node)
    $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
    $node.Name -ceq $functionName
  }, $true))
  if ($definitions.Count -ne 1) {
    throw "Expected exactly one $functionName function in local-ci.ps1."
  }
  . ([scriptblock]::Create($definitions[0].Extent.Text))
}

$checks = [Collections.Generic.List[object]]::new()
function Test-PerfCase {
  param([string]$Name, [scriptblock]$Check)
  try {
    & $Check
    $checks.Add([pscustomobject]@{ name = $Name; passed = $true })
  } catch {
    $checks.Add([pscustomobject]@{ name = $Name; passed = $false; error = $_.Exception.Message })
  }
}

function Assert-ThrowsLike {
  param([scriptblock]$Command, [string]$Pattern)
  $caught = $null
  try { & $Command } catch { $caught = $_.Exception.Message }
  if ($null -eq $caught -or $caught -notmatch $Pattern) {
    throw "Expected failure matching '$Pattern', got '$caught'."
  }
}

function New-ValidBaseline {
  param($Configuration, [string]$Machine, [string]$Head, [string]$Tree)
  [pscustomobject]@{
    schema = 'codehangar/perf-baseline/2'
    recordedAt = '2026-10-11T08:00:00.0000000+01:00'
    machine = $Machine
    sourceHead = $Head
    sourceTree = $Tree
    totalMs = 300
    configuration = $Configuration
    steps = @(
      [pscustomobject]@{ name = 'first'; elapsedMs = 100 },
      [pscustomobject]@{ name = 'second'; elapsedMs = 200 }
    )
  }
}

$head = ('a' * 40) -join ''
$tree = ('b' * 40) -join ''
$toolchainContractSha256 = ('d' * 64) -join ''
$pwshSha256 = ('1' * 64) -join ''
$npmCliSha256 = ('2' * 64) -join ''
$webView2Sha256 = ('3' * 64) -join ''
$configuration = New-PerfConfiguration `
  -CoreOnlyValue $false `
  -AgentAutomationValue $true `
  -SkipTauriBuildValue $false `
  -ToolchainContractSha256 $toolchainContractSha256 `
  -PwshSha256 $pwshSha256 `
  -NpmCliSha256 $npmCliSha256 `
  -WebView2InstallerSha256 $webView2Sha256
$tempRoot = Join-Path ([IO.Path]::GetFullPath([IO.Path]::GetTempPath())) (
  'codehangar-local-ci-perf-' + [guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($tempRoot)

try {
  Test-PerfCase 'valid same-source baseline is accepted' {
    $baseline = New-ValidBaseline $configuration $machineName $head $tree
    [void](Assert-PerfBaselineObject `
      -Baseline $baseline `
      -ExpectedMachine $machineName `
      -ExpectedConfiguration $configuration `
      -CurrentSourceHead $head `
      -CurrentSourceTree $tree `
      -RequireCurrentSource)
  }

  Test-PerfCase 'missing baseline fails instead of bootstrapping' {
    $missing = Join-Path $tempRoot 'missing.json'
    Assert-ThrowsLike {
      Read-PerfBaseline `
        -Path $missing `
        -ExpectedMachine $machineName `
        -ExpectedConfiguration $configuration `
        -CurrentSourceHead $head `
        -CurrentSourceTree $tree
    } 'pre-existing baseline'
    if (Test-Path -LiteralPath $missing) {
      throw 'The missing-baseline check created a file.'
    }
  }

  Test-PerfCase 'measured and official source evidence refuses a dirty worktree' {
    [void](Assert-PerfSourceState -StatusExitCode 0 -PorcelainStatus '')
    Assert-ThrowsLike {
      Assert-PerfSourceState -StatusExitCode 0 -PorcelainStatus ' M scripts/local-ci.ps1'
    } 'requires a clean tracked and untracked source worktree'
    Assert-ThrowsLike {
      Assert-PerfSourceState -StatusExitCode 1 -PorcelainStatus ''
    } 'could not verify the Git worktree state'
  }

  Test-PerfCase 'different-machine baseline fails closed' {
    $baseline = New-ValidBaseline $configuration 'OTHER-HOST' $head $tree
    Assert-ThrowsLike {
      Assert-PerfBaselineObject `
        -Baseline $baseline `
        -ExpectedMachine $machineName `
        -ExpectedConfiguration $configuration `
        -CurrentSourceHead $head `
        -CurrentSourceTree $tree
    } 'different machine'
  }

  Test-PerfCase 'configuration mismatch fails closed' {
    $baseline = New-ValidBaseline $configuration $machineName $head $tree
    $otherConfiguration = New-PerfConfiguration $false $true $true $toolchainContractSha256 $pwshSha256 $npmCliSha256 'not-applicable'
    Assert-ThrowsLike {
      Assert-PerfBaselineObject `
        -Baseline $baseline `
        -ExpectedMachine $machineName `
        -ExpectedConfiguration $otherConfiguration `
        -CurrentSourceHead $head `
        -CurrentSourceTree $tree
    } 'configuration does not match|packaging edition does not match'
    $otherConfiguration = New-PerfConfiguration $false $true $false (('e' * 64) -join '') $pwshSha256 $npmCliSha256 $webView2Sha256
    Assert-ThrowsLike {
      Assert-PerfBaselineObject `
        -Baseline $baseline `
        -ExpectedMachine $machineName `
        -ExpectedConfiguration $otherConfiguration `
        -CurrentSourceHead $head `
        -CurrentSourceTree $tree
    } 'release-toolchain contract does not match'
    [void](Assert-PerfToolchainContract $toolchainContractSha256 $toolchainContractSha256)
    Assert-ThrowsLike {
      Assert-PerfToolchainContract $toolchainContractSha256 (('f' * 64) -join '')
    } 'release toolchain changed'
    [void](Assert-PerfFileHash $pwshSha256 $pwshSha256 'pwsh')
    Assert-ThrowsLike {
      Assert-PerfFileHash $pwshSha256 (('4' * 64) -join '') 'pwsh'
    } 'pwsh changed'
  }

  Test-PerfCase 'official gate rejects a baseline from another source' {
    $baseline = New-ValidBaseline $configuration $machineName $head $tree
    $otherHead = ('c' * 40) -join ''
    Assert-ThrowsLike {
      Assert-PerfBaselineObject `
        -Baseline $baseline `
        -ExpectedMachine $machineName `
        -ExpectedConfiguration $configuration `
        -CurrentSourceHead $otherHead `
        -CurrentSourceTree $tree `
        -RequireCurrentSource
    } 'not bound to the current commit and tree'
  }

  Test-PerfCase 'duplicate or malformed steps fail closed' {
    $baseline = New-ValidBaseline $configuration $machineName $head $tree
    $baseline.steps[1].name = 'first'
    Assert-ThrowsLike {
      Assert-PerfBaselineObject `
        -Baseline $baseline `
        -ExpectedMachine $machineName `
        -ExpectedConfiguration $configuration `
        -CurrentSourceHead $head `
        -CurrentSourceTree $tree
    } 'invalid, duplicate or malformed step'
  }

  Test-PerfCase 'booleans and fractional timings fail closed' {
    foreach ($invalid in @(
      [pscustomobject]@{ total = $true; step = $true },
      [pscustomobject]@{ total = 2; step = 1.5 },
      [pscustomobject]@{ total = 1.5; step = 1.5 }
    )) {
      $baseline = New-ValidBaseline $configuration $machineName $head $tree
      $baseline.totalMs = $invalid.total
      $baseline.steps = @([pscustomobject]@{ name = 'only'; elapsedMs = $invalid.step })
      Assert-ThrowsLike {
        Assert-PerfBaselineObject `
          -Baseline $baseline `
          -ExpectedMachine $machineName `
          -ExpectedConfiguration $configuration `
          -CurrentSourceHead $head `
          -CurrentSourceTree $tree
      } 'positive integer|invalid, duplicate or malformed step'
    }
    Assert-ThrowsLike {
      Assert-PerfCurrentTimings -CurrentSteps @(
        [pscustomobject]@{ name = 'clock-step'; elapsedMs = -1 }
      )
    } 'invalid, duplicate or non-monotonic current timing'
  }

  Test-PerfCase 'step totals and exact coverage are enforced' {
    $baseline = New-ValidBaseline $configuration $machineName $head $tree
    $baseline.totalMs = 301
    Assert-ThrowsLike {
      Assert-PerfBaselineObject `
        -Baseline $baseline `
        -ExpectedMachine $machineName `
        -ExpectedConfiguration $configuration `
        -CurrentSourceHead $head `
        -CurrentSourceTree $tree
    } 'does not equal the sum'

    $baseline = New-ValidBaseline $configuration $machineName $head $tree
    Assert-ThrowsLike {
      Assert-PerfStepCoverage `
        -BaselineSteps $baseline.steps `
        -CurrentSteps @([pscustomobject]@{ name = 'first'; elapsedMs = 100 })
    } 'step set differs'
    Assert-ThrowsLike {
      Assert-PerfStepCoverage `
        -BaselineSteps $baseline.steps `
        -CurrentSteps @(
          [pscustomobject]@{ name = 'second'; elapsedMs = 200 },
          [pscustomobject]@{ name = 'first'; elapsedMs = 100 }
        )
    } 'step order or identity differs'
  }

  Test-PerfCase 'regression cardinalities stay exact under StrictMode' {
    $baselineSteps = @(
      [pscustomobject]@{ name = 'first'; elapsedMs = 1000 },
      [pscustomobject]@{ name = 'second'; elapsedMs = 2000 }
    )
    $zeroRegressions = @(Get-PerfRegressions `
      -BaselineSteps $baselineSteps `
      -CurrentSteps @(
        [pscustomobject]@{ name = 'first'; elapsedMs = 1000 },
        [pscustomobject]@{ name = 'second'; elapsedMs = 2000 }
      ) `
      -Tolerance 2.0 `
      -FloorMs 5000)
    if ($null -eq $zeroRegressions -or $zeroRegressions.Count -ne 0) {
      throw 'A zero-regression result was not materialized as an empty collection.'
    }

    $oneRegression = @(Get-PerfRegressions `
      -BaselineSteps $baselineSteps `
      -CurrentSteps @(
        [pscustomobject]@{ name = 'first'; elapsedMs = 7001 },
        [pscustomobject]@{ name = 'second'; elapsedMs = 2000 }
      ) `
      -Tolerance 2.0 `
      -FloorMs 5000)
    if ($oneRegression.Count -ne 1 -or $oneRegression[0].name -cne 'first') {
      throw 'The one-regression result did not contain exactly the expected step.'
    }

    $twoRegressions = @(Get-PerfRegressions `
      -BaselineSteps $baselineSteps `
      -CurrentSteps @(
        [pscustomobject]@{ name = 'first'; elapsedMs = 7001 },
        [pscustomobject]@{ name = 'second'; elapsedMs = 9001 }
      ) `
      -Tolerance 2.0 `
      -FloorMs 5000)
    if ($twoRegressions.Count -ne 2 -or
        (@($twoRegressions.name) -join ',') -cne 'first,second') {
      throw 'The multi-regression result did not contain exactly the expected steps in order.'
    }

    $belowFloor = @(Get-PerfRegressions `
      -BaselineSteps @(
        [pscustomobject]@{ name = 'fast-step'; elapsedMs = 100 }
      ) `
      -CurrentSteps @(
        [pscustomobject]@{ name = 'fast-step'; elapsedMs = 300 }
      ) `
      -Tolerance 2.0 `
      -FloorMs 5000)
    if ($belowFloor.Count -ne 0) {
      throw 'A step above the ratio but below the absolute floor was reported as a regression.'
    }

    $productionAssignments = @($localCiAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.AssignmentStatementAst] -and
      $node.Left.Extent.Text -ceq '$regressions' -and
      $node.Right.Extent.Text -match '^@\(Get-PerfRegressions\b'
    }, $true))
    if ($productionAssignments.Count -ne 1 -or
        $productionAssignments[0].Right.Expression -isnot [Management.Automation.Language.ArrayExpressionAst]) {
      throw 'The production PerfGate must materialize Get-PerfRegressions as an array.'
    }
  }

  Test-PerfCase 'bounded UTF-8 file round-trip keeps provenance' {
    $path = Join-Path $tempRoot 'baseline.json'
    $baseline = New-ValidBaseline $configuration $machineName $head $tree
    [IO.File]::WriteAllText(
      $path,
      (($baseline | ConvertTo-Json -Depth 6) + "`n"),
      [Text.UTF8Encoding]::new($false))
    $loadedEvidence = Read-PerfBaseline `
      -Path $path `
      -ExpectedMachine $machineName `
      -ExpectedConfiguration $configuration `
      -CurrentSourceHead $head `
      -CurrentSourceTree $tree `
      -RequireCurrentSource
    $loaded = $loadedEvidence.baseline
    $expectedHash = [Convert]::ToHexString(
      [Security.Cryptography.SHA256]::HashData([IO.File]::ReadAllBytes($path))).ToLowerInvariant()
    if ([string]$loaded.sourceHead -cne $head -or [string]$loaded.sourceTree -cne $tree -or
        [string]$loadedEvidence.sha256 -cne $expectedHash) {
      throw 'The round-trip lost source provenance.'
    }
  }

  Test-PerfCase 'Measure writes and atomically replaces one plain baseline' {
    $path = Join-Path $tempRoot 'measured.json'
    $script:CurrentSourceHead = $head
    $script:CurrentSourceTree = $tree
    $script:StepTimings = @(
      [pscustomobject]@{ name = 'first'; elapsedMs = 100 },
      [pscustomobject]@{ name = 'second'; elapsedMs = 200 }
    )
    [void](Write-PerfBaseline -Path $path -Configuration $configuration)
    $firstHash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
    $script:StepTimings[1].elapsedMs = 201
    [void](Write-PerfBaseline -Path $path -Configuration $configuration)
    $secondHash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
    if ($firstHash -ceq $secondHash) {
      throw 'Replacing a changed measured baseline did not change its hash.'
    }
    $loadedEvidence = Read-PerfBaseline `
      -Path $path `
      -ExpectedMachine $machineName `
      -ExpectedConfiguration $configuration `
      -CurrentSourceHead $head `
      -CurrentSourceTree $tree `
      -RequireCurrentSource
    $loaded = $loadedEvidence.baseline
    if ([long]$loaded.totalMs -ne 301) {
      throw 'The atomically replaced baseline has the wrong total.'
    }
  }

  Test-PerfCase 'canonical local CI retains D9 and process-custody lanes' {
    $source = [IO.File]::ReadAllText($localCiPath)
    foreach ($fragment in @(
        'Run-Step "Release Git process-boundary self-test"',
        'Run-Step "QA exact-source custody self-test"',
        'Run-Step "sandbox lifecycle agent process-boundary self-test"',
        'Run-Step "Local packaging deterministic self-tests"',
        'Run-Step "Connector packaging deterministic self-tests"',
        'Run-Step "cargo test Connector CLI QA identifier"',
        'Run-Step "cargo clippy Connector CLI QA identifier"',
        'Run-Step "cargo check Connector CLI all-features release"',
        'Run-Step "cargo test Connector CLI all-features release"',
        'Run-Step "cargo check synthetic CLI release hook isolation"',
        'Run-Step "cargo test synthetic CLI subprocess journey"',
        "'local.codehangar.qa-local-ci-binding'",
        "@('test', '--locked', '--offline', '-p', 'code-hangar-cli', '--features', 'qa-identifier')",
        "@('clippy', '--locked', '--offline', '-p', 'code-hangar-cli', '--features', 'qa-identifier', '--all-targets', '--', '-D', 'warnings')",
        '& $cargo check --locked --offline -p code-hangar-cli --all-features --release',
        '& $cargo test --locked --offline -p code-hangar-cli --all-features --release',
        '--release --features synthetic_cli_e2e --bin code-hangar-synthetic-e2e-child',
        '--features synthetic_cli_e2e --test cli_synthetic_e2e'
      )) {
      $first = $source.IndexOf($fragment, [StringComparison]::Ordinal)
      if ($first -lt 0 -or $source.IndexOf($fragment, $first + $fragment.Length, [StringComparison]::Ordinal) -ge 0) {
        throw "The canonical local-CI matrix must contain exactly one required fragment: $fragment"
      }
    }

    $agentD9Blocks = @($localCiAst.FindAll({
          param($node)
          $node -is [Management.Automation.Language.IfStatementAst] -and
          $node.Clauses.Item1.Extent.Text -ceq '$AgentAutomation' -and
          $node.Extent.Text.Contains('cargo test Connector CLI QA identifier')
        }, $true))
    if ($agentD9Blocks.Count -ne 1) {
      throw 'The D9-only local-CI lanes must be in exactly one AgentAutomation block.'
    }
    foreach ($label in @(
        'cargo test Connector CLI QA identifier',
        'cargo clippy Connector CLI QA identifier',
        'cargo check Connector CLI all-features release',
        'cargo test Connector CLI all-features release',
        'cargo check synthetic CLI release hook isolation',
        'cargo test synthetic CLI subprocess journey'
      )) {
      if (-not $agentD9Blocks[0].Extent.Text.Contains($label)) {
        throw "The AgentAutomation D9 block lost lane: $label"
      }
    }

    $packagingCommon = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'packaging-common.ps1'))
    if (-not $packagingCommon.Contains('& (Join-Path $RepoRoot "scripts\cli-packaging-selftest.ps1")')) {
      throw 'The packaging self-test path no longer executes the CLI PATH/install custody self-test.'
    }

    $workflow = [IO.File]::ReadAllText((Join-Path $repoRoot '.github\workflows\ci.yml'))
    foreach ($fragment in @(
        'scripts/test-release-git-boundary.ps1 -SelfTest',
        'scripts/test-qa-source-custody.ps1 -SelfTest',
        'scripts/sandbox-lifecycle-agent.selftest.ps1',
        'scripts/cli-packaging-selftest.ps1',
        'scripts/local-ci-perf.test.ps1',
        'cargo test --locked --offline --workspace --exclude hangar-mcp --exclude code-hangar-mcp --exclude hangar-appconfig --exclude code-hangar-cli --no-default-features --features mutation',
        'cargo test --locked --offline --workspace --exclude hangar-mcp --exclude code-hangar-mcp --exclude hangar-appconfig --exclude code-hangar-cli --no-default-features --features agent_automation'
      )) {
      if (-not $workflow.Contains($fragment)) {
        throw "The Windows CI matrix lost required feature/custody coverage: $fragment"
      }
    }
  }

  Test-PerfCase 'PerfGate never writes and Measure is its only writer' {
    $perfGateBlocks = @($localCiAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.IfStatementAst] -and
      $node.Clauses.Item1.Extent.Text -ceq '$PerfGate'
    }, $true))
    if ($perfGateBlocks.Count -ne 2) {
      throw "Expected two explicit PerfGate blocks, got $($perfGateBlocks.Count)."
    }
    foreach ($block in $perfGateBlocks) {
      if ($block.Extent.Text -match 'Write-PerfBaseline') {
        throw 'A PerfGate branch can write a baseline.'
      }
    }
    $measureWriters = @($localCiAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.IfStatementAst] -and
      $node.Clauses.Item1.Extent.Text -ceq '$Measure' -and
      $node.Extent.Text -match 'Write-PerfBaseline'
    }, $true))
    if ($measureWriters.Count -ne 1) {
      throw 'Exactly one Measure branch must write the baseline.'
    }
    $source = Get-Content -LiteralPath $localCiPath -Raw
    if ($source -match '(?i)bootstrapp|baseline.*skipping') {
      throw 'Local CI still contains a non-blocking PerfGate path.'
    }
    if ($source -match '\$env:COMPUTERNAME') {
      throw 'Performance provenance still trusts the mutable COMPUTERNAME environment variable.'
    }
    $runStep = @($localCiAst.FindAll({
      param($node)
      $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
      $node.Name -ceq 'Run-Step'
    }, $true))
    if ($runStep.Count -ne 1 -or
        $runStep[0].Extent.Text -notmatch '\[Diagnostics\.Stopwatch\]::StartNew\(\)' -or
        $runStep[0].Extent.Text -match '\bGet-Date\b') {
      throw 'Run-Step must measure elapsed time with a monotonic Stopwatch.'
    }
    $lastRunStep = $source.LastIndexOf('Run-Step ', [StringComparison]::Ordinal)
    $regressionFailure = $source.IndexOf('throw "Perf gate failed: gross performance regression vs baseline."', [StringComparison]::Ordinal)
    $gateEndRecheck = $source.IndexOf('$gateEndHead = Invoke-CodeHangarGit', [StringComparison]::Ordinal)
    $gateToolchainRecheck = $source.IndexOf('$gateEndToolchain = Get-CodeHangarReleaseToolchain', [StringComparison]::Ordinal)
    $gatePass = $source.IndexOf('Write-Host ("Perf gate passed against baseline SHA-256', [StringComparison]::Ordinal)
    $localPass = $source.IndexOf('Write-Host "Local CI passed."', [StringComparison]::Ordinal)
    if ($lastRunStep -lt 0 -or $regressionFailure -lt 0 -or $gateEndRecheck -lt 0 -or $gateToolchainRecheck -lt 0 -or
        $gatePass -lt 0 -or $localPass -lt 0 -or
        -not ($lastRunStep -lt $regressionFailure -and
              $regressionFailure -lt $gateEndRecheck -and
              $gateEndRecheck -lt $gateToolchainRecheck -and
              $gateToolchainRecheck -lt $gatePass -and
              $gatePass -lt $localPass)) {
      throw 'The official same-source recheck must run after all steps and comparison, before either PASS marker.'
    }
  }

  $checks | ConvertTo-Json -Depth 4
  $failed = @($checks | Where-Object { -not $_.passed })
  if ($failed.Count) {
    throw "$($failed.Count)/$($checks.Count) local CI performance gate checks failed."
  }
  Write-Host "$($checks.Count)/$($checks.Count) local CI performance gate checks passed. No CI lane was executed."
} finally {
  if ([IO.Directory]::Exists($tempRoot)) {
    [IO.Directory]::Delete($tempRoot, $true)
  }
}
