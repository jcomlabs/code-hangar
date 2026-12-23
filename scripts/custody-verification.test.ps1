[CmdletBinding()]
param([switch]$RepresentativeRuntimeCost)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'packaging-common.ps1')
$originalFileSetAssert = (Get-Command Assert-CodeHangarBuildFileSetCustodyState -CommandType Function).ScriptBlock
$script:CustodyFullChecks = 0
function Assert-CodeHangarBuildFileSetCustodyState {
  param($Custody, [string]$Label)
  $script:CustodyFullChecks++
  return & $originalFileSetAssert -Custody $Custody -Label $Label
}
function Assert-CustodyFixture {
  param([bool]$Condition, [string]$Message)
  if (-not $Condition) { throw $Message }
}
$fixture = Join-Path ([IO.Path]::GetTempPath()) ('codehangar-custody-verification-' + [guid]::NewGuid().ToString('N'))
Assert-FixedLocalPathChain -Path $fixture -Label 'The owned custody fixture'
[void][IO.Directory]::CreateDirectory($fixture)
[IO.File]::WriteAllText((Join-Path $fixture 'input.txt'), 'Synthetic immutable input.', [Text.UTF8Encoding]::new($false))
$roots = @([pscustomobject]@{ Prefix = 'fixture'; Root = $fixture })
$custody = $null
$cases = 0
try {
  $script:CustodyFullChecks = 0
  $custody = Open-CodeHangarImmutableBuildTreeCustody -Roots $roots -Schema 'codehangar/custody-verification-fixture/1' -Label 'Default constructor coverage'
  Assert-CustodyFixture ($script:CustodyFullChecks -eq 2) 'Default callers lost their constructor full verification.'
  Close-CodeHangarImmutableBuildTreeCustody -Custody $custody; $custody = $null
  $cases++

  $script:CustodyFullChecks = 0
  $custody = Open-CodeHangarImmutableBuildTreeCustody -Roots $roots -Schema 'codehangar/custody-verification-fixture/1' -Label 'Deferred constructor coverage' -DeferFullVerification
  Assert-CustodyFixture ($script:CustodyFullChecks -eq 0 -and $custody.Count -eq 1 -and
    $custody.FileSet.Entries[0].Stream.CanRead -and $custody.Watchers[0].EnableRaisingEvents) 'Deferring duplicate verification must preserve initial hashes, real locks and live watchers.'
  $writeRejected = $false
  try { [IO.File]::WriteAllText((Join-Path $fixture 'input.txt'), 'Must not replace a held input.') }
  catch [IO.IOException] { $writeRejected = $true }
  Assert-CustodyFixture $writeRejected 'The deferred constructor did not retain its write-denying file handle.'
  [void](Assert-CodeHangarImmutableBuildTreeCustodyState -Custody $custody -Label 'The mandatory initial full check')
  [void](Assert-CodeHangarImmutableBuildTreeCustodyState -Custody $custody -Label 'The mandatory final full check')
  Assert-CustodyFixture ($script:CustodyFullChecks -eq 2) 'The explicit initial/final checkpoints did not perform exactly two full checks.'
  Close-CodeHangarImmutableBuildTreeCustody -Custody $custody; $custody = $null
  $cases++

  $custody = Open-CodeHangarImmutableBuildTreeCustody -Roots $roots -Schema 'codehangar/custody-verification-fixture/1' -Label 'Late addition coverage' -DeferFullVerification
  [void](Assert-CodeHangarImmutableBuildTreeCustodyState -Custody $custody -Label 'The initial late-addition check')
  [IO.File]::WriteAllText((Join-Path $fixture 'unexpected.txt'), 'An unbound file must fail the final check.')
  $additionRejected = $false
  try { [void](Assert-CodeHangarImmutableBuildTreeCustodyState -Custody $custody -Label 'The final late-addition check') }
  catch { $additionRejected = $true }
  Assert-CustodyFixture $additionRejected 'The deferred constructor allowed an added file through final verification.'
  Close-CodeHangarImmutableBuildTreeCustody -Custody $custody; $custody = $null
  $cases++

  $tokens = $null; $parseErrors = $null
  $commonAst = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot 'packaging-common.ps1'), [ref]$tokens, [ref]$parseErrors)
  if ($parseErrors.Count -ne 0) { throw 'Packaging helpers do not parse.' }
  foreach ($name in @('Open-CodeHangarBuildFileSetCustody', 'Open-CodeHangarImmutableBuildTreeCustody',
      'Open-CodeHangarToolRuntimeClosureCustody', 'Open-CodeHangarReleaseToolchainCustody',
      'Open-CodeHangarAmbientCargoInputCustody', 'Initialize-CodeHangarReleaseBuildInputCustody',
      'Initialize-CodeHangarReleaseSourceDependencies', 'Complete-CodeHangarReleaseSourceDependencies')) {
    $definition = @($commonAst.EndBlock.Statements | Where-Object {
      $_ -is [Management.Automation.Language.FunctionDefinitionAst] -and $_.Name -ceq $name
    })
    $flag = @($definition[0].Body.ParamBlock.Parameters | Where-Object { $_.Name.VariablePath.UserPath -ceq 'DeferFullVerification' })
    Assert-CustodyFixture ($definition.Count -eq 1 -and $flag.Count -eq 1 -and $null -eq $flag[0].DefaultValue) "Deferral must remain an explicit opt-in for $name."
  }
  $cases++
} finally {
  if ($null -ne $custody) { Close-CodeHangarImmutableBuildTreeCustody -Custody $custody }
  Assert-FixedLocalPathChain -Path $fixture -Label 'The owned custody fixture cleanup' -RequireExisting
  if ([IO.Path]::GetFileName($fixture) -cnotmatch '^codehangar-custody-verification-[0-9a-f]{32}$') { throw 'The cleanup path is not the owned fixture.' }
  Remove-Item -LiteralPath $fixture -Recurse -Force
}
Write-Host "Custody verification focused tests PASS ($cases cases; locks/watchers and default callers preserved)."

if ($RepresentativeRuntimeCost) {
  $toolchain = Get-CodeHangarReleaseToolchain -RepoRoot $repoRoot
  $npmCli = Resolve-CodeHangarNpmCli -NodePath $toolchain.Node -RepoRoot $repoRoot
  $pwsh = Resolve-CodeHangarReleaseExecutable -Name 'pwsh' -RepoRoot $repoRoot -RequireAuthenticode
  $runtimeCustody = $null
  $script:CustodyFullChecks = 0
  $totalClock = [Diagnostics.Stopwatch]::StartNew()
  try {
    $phaseClock = [Diagnostics.Stopwatch]::StartNew()
    $runtimeCustody = Open-CodeHangarToolRuntimeClosureCustody -NpmCliPath $npmCli -GitExecutable $toolchain.Git -PwshPath $pwsh -PerlPath $toolchain.Perl -DeferFullVerification
    $openMilliseconds = $phaseClock.ElapsedMilliseconds
    $phaseClock.Restart()
    [void](Assert-CodeHangarImmutableBuildTreeCustodyState -Custody $runtimeCustody -Label 'The representative initial runtime check')
    $initialMilliseconds = $phaseClock.ElapsedMilliseconds
    $phaseClock.Restart()
    [void](Assert-CodeHangarImmutableBuildTreeCustodyState -Custody $runtimeCustody -Label 'The representative final runtime check')
    $finalMilliseconds = $phaseClock.ElapsedMilliseconds
    Assert-CustodyFixture ($script:CustodyFullChecks -eq 2) 'Representative custody repeated a full verification outside its initial/final checkpoints.'
    $totalClock.Stop()
    [pscustomobject]@{
      schema = 'codehangar/custody-runtime-cost-proof/1'; releaseEvidence = $false
      fileCount = $runtimeCustody.Count
      byteCount = [long](($runtimeCustody.FileSet.Entries | Measure-Object Length -Sum).Sum)
      contractSha256 = $runtimeCustody.ContractSha256
      fullCheckCount = $script:CustodyFullChecks
      openMilliseconds = $openMilliseconds; initialMilliseconds = $initialMilliseconds
      finalMilliseconds = $finalMilliseconds; totalMilliseconds = $totalClock.ElapsedMilliseconds
    } | ConvertTo-Json -Compress | Write-Host
  } finally {
    if ($null -ne $runtimeCustody) { Close-CodeHangarImmutableBuildTreeCustody -Custody $runtimeCustody }
  }
}
