[CmdletBinding()]
param(
  [string]$ReferenceScriptPath,
  [string]$RepresentativeRoot,
  [ValidateRange(1, 1000)][int]$MaximumRepresentativeFiles = 400
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$commonPath = Join-Path $PSScriptRoot 'packaging-common.ps1'
function Get-PathChainDefinition {
  param([string]$ScriptPath)
  $tokens = $null
  $errors = $null
  $ast = [Management.Automation.Language.Parser]::ParseFile($ScriptPath, [ref]$tokens, [ref]$errors)
  if ($errors.Count -ne 0) { throw 'The path-chain source does not parse.' }
  $definitions = @($ast.EndBlock.Statements | Where-Object {
    $_ -is [Management.Automation.Language.FunctionDefinitionAst] -and $_.Name -ceq 'Assert-FixedLocalPathChain'
  })
  if ($definitions.Count -ne 1) { throw 'The actual path-chain helper is missing or ambiguous.' }
  return $definitions[0].Extent.Text
}
. ([scriptblock]::Create((Get-PathChainDefinition -ScriptPath $commonPath)))
$withReference = -not [string]::IsNullOrWhiteSpace($ReferenceScriptPath)
if ($withReference) {
  $referenceDefinition = Get-PathChainDefinition -ScriptPath ([IO.Path]::GetFullPath($ReferenceScriptPath))
  . ([scriptblock]::Create(($referenceDefinition -replace '^function Assert-FixedLocalPathChain', 'function Assert-ReferenceFixedLocalPathChain')))
}
if (-not [string]::IsNullOrWhiteSpace($RepresentativeRoot) -and -not $withReference) {
  throw 'The representative comparison requires the exact reference helper source.'
}

$fixtureParent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd([IO.Path]::DirectorySeparatorChar)
Assert-FixedLocalPathChain -Path $fixtureParent -Label 'The path-chain fixture parent' -RequireExisting
$fixtureRoot = Join-Path $fixtureParent ('path-chain-fixture-' + [guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($fixtureRoot)
$junctionPath = Join-Path $fixtureRoot 'junction'
$caseCount = 0
$comparison = $null

function Assert-PathChainCase {
  param([string]$Name, [string]$Path, [bool]$RequireExisting, [bool]$ExpectedAccepted)
  $outcomes = [Collections.Generic.List[object]]::new()
  $helpers = @('Assert-FixedLocalPathChain')
  if ($withReference) { $helpers += 'Assert-ReferenceFixedLocalPathChain' }
  foreach ($helper in $helpers) {
    $accepted = $true
    $message = ''
    try { & $helper -Path $Path -Label 'Path-chain fixture' -RequireExisting:$RequireExisting }
    catch { $accepted = $false; $message = $_.Exception.Message }
    $outcomes.Add([pscustomobject]@{ Accepted = $accepted; Message = $message })
  }
  if ($outcomes[0].Accepted -ne $ExpectedAccepted) { throw "The production path-chain outcome was wrong: $Name" }
  if ($withReference -and ($outcomes[0].Accepted -ne $outcomes[1].Accepted -or $outcomes[0].Message -cne $outcomes[1].Message)) {
    throw "The production path-chain semantics differ from the reference: $Name"
  }
  $script:caseCount++
}

try {
  $plainDirectory = Join-Path $fixtureRoot 'plain'
  [void][IO.Directory]::CreateDirectory($plainDirectory)
  $plainFile = Join-Path $plainDirectory 'file.md'
  $emptyFile = Join-Path $plainDirectory 'empty.md'
  $literalFile = Join-Path $plainDirectory 'literal [brackets] and spaces.md'
  [IO.File]::WriteAllText($plainFile, 'fixture')
  [IO.File]::WriteAllText($emptyFile, '')
  [IO.File]::WriteAllText($literalFile, 'fixture')
  $junctionTarget = Join-Path $fixtureRoot 'junction-target'
  [void][IO.Directory]::CreateDirectory($junctionTarget)
  [IO.File]::WriteAllText((Join-Path $junctionTarget 'file.md'), 'fixture')
  [void](New-Item -ItemType Junction -Path $junctionPath -Target $junctionTarget)

  Assert-PathChainCase 'regular file optional' $plainFile $false $true
  Assert-PathChainCase 'regular file required' $plainFile $true $true
  Assert-PathChainCase 'existing directory' $plainDirectory $true $true
  Assert-PathChainCase 'fixed drive root' ([IO.Path]::GetPathRoot($fixtureRoot)) $true $true
  Assert-PathChainCase 'empty file' $emptyFile $true $true
  Assert-PathChainCase 'literal brackets and spaces' $literalFile $true $true
  Assert-PathChainCase 'missing leaf allowed' (Join-Path $plainDirectory 'missing.md') $false $true
  Assert-PathChainCase 'missing leaf required' (Join-Path $plainDirectory 'missing.md') $true $false
  Assert-PathChainCase 'missing ancestor allowed' (Join-Path $fixtureRoot 'missing\child\file.md') $false $true
  Assert-PathChainCase 'missing ancestor required' (Join-Path $fixtureRoot 'missing\child\file.md') $true $false
  Assert-PathChainCase 'regular file as ancestor optional' (Join-Path $plainFile 'child.md') $false $true
  Assert-PathChainCase 'regular file as ancestor required' (Join-Path $plainFile 'child.md') $true $false
  Assert-PathChainCase 'junction leaf optional' $junctionPath $false $false
  Assert-PathChainCase 'junction leaf required' $junctionPath $true $false
  Assert-PathChainCase 'junction before existing leaf' (Join-Path $junctionPath 'file.md') $true $false
  Assert-PathChainCase 'junction before missing leaf' (Join-Path $junctionPath 'missing.md') $false $false
  Assert-PathChainCase 'UNC path refused' '\\fixture.invalid\share\file.md' $false $false
  Assert-PathChainCase 'ADS spelling refused' ($plainFile + ':fixture') $false $false
  $priorCurrentDirectory = [Environment]::CurrentDirectory
  [Environment]::CurrentDirectory = $fixtureRoot
  try { Assert-PathChainCase 'relative spelling normalization' '.\plain\file.md' $true $true }
  finally { [Environment]::CurrentDirectory = $priorCurrentDirectory }

  if (-not [string]::IsNullOrWhiteSpace($RepresentativeRoot)) {
    $representativeFullRoot = [IO.Path]::GetFullPath($RepresentativeRoot)
    Assert-FixedLocalPathChain -Path $representativeFullRoot -Label 'The existing representative input tree' -RequireExisting
    $allFiles = @([IO.Directory]::EnumerateFiles($representativeFullRoot, '*', [IO.SearchOption]::AllDirectories))
    if ($allFiles.Count -eq 0) { throw 'The existing representative input tree contains no files.' }
    $sampleCount = [Math]::Min($allFiles.Count, $MaximumRepresentativeFiles)
    $sampleFiles = @(
      for ($sampleIndex = 0; $sampleIndex -lt $sampleCount; $sampleIndex++) {
        $allFiles[[int][Math]::Floor($sampleIndex * $allFiles.Count / $sampleCount)]
      }
    )
    $referenceClock = [Diagnostics.Stopwatch]::StartNew()
    foreach ($path in $sampleFiles) { Assert-ReferenceFixedLocalPathChain -Path $path -Label 'The representative path check' -RequireExisting }
    $referenceClock.Stop()
    $productionClock = [Diagnostics.Stopwatch]::StartNew()
    foreach ($path in $sampleFiles) { Assert-FixedLocalPathChain -Path $path -Label 'The representative path check' -RequireExisting }
    $productionClock.Stop()
    $comparison = [ordered]@{
      sampleFiles = $sampleCount
      availableFiles = $allFiles.Count
      referenceMilliseconds = [Math]::Round($referenceClock.Elapsed.TotalMilliseconds, 3)
      productionMilliseconds = [Math]::Round($productionClock.Elapsed.TotalMilliseconds, 3)
      ratio = [Math]::Round($referenceClock.Elapsed.TotalMilliseconds / [Math]::Max(0.001, $productionClock.Elapsed.TotalMilliseconds), 2)
      meaning = 'Path checks only; no file bodies read, hashes or build executed.'
    }
  }
} finally {
  $resolvedFixtureRoot = [IO.Path]::GetFullPath($fixtureRoot)
  if (-not [string]::Equals([IO.Path]::GetDirectoryName($resolvedFixtureRoot), $fixtureParent, [StringComparison]::OrdinalIgnoreCase) -or
      [IO.Path]::GetFileName($resolvedFixtureRoot) -cnotmatch '^path-chain-fixture-[0-9a-f]{32}$') {
    throw 'The path-chain test refused an unsafe fixture cleanup target.'
  }
  if (Test-Path -LiteralPath $junctionPath) { ([IO.DirectoryInfo]::new($junctionPath)).Delete() }
  if (@(Get-ChildItem -LiteralPath $resolvedFixtureRoot -Recurse -Force | Where-Object {
      ($_.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0
    }).Count -ne 0) { throw 'The path-chain test refused recursive fixture cleanup through a remaining reparse point.' }
  Remove-Item -LiteralPath $resolvedFixtureRoot -Recurse -Force
}

Write-Output "Fixed local path-chain focused tests PASS ($caseCount cases; optional reference semantics matched)."
if ($null -ne $comparison) { Write-Output ($comparison | ConvertTo-Json -Compress) }
