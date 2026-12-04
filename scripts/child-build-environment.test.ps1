[CmdletBinding()]
param([string]$FixtureRoot, [switch]$Child, [switch]$Nested, [switch]$PackageBoundary, [switch]$PreflightBoundary, [string]$WebView2InstallerPath)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'packaging-common.ps1')

if ($Child) {
  $script:CodeHangarPackagingScriptsRoot = Join-Path $FixtureRoot 'worktree-probe\scripts'
  Assert-PackagingEnvironmentOverrides
  $view = Get-CodeHangarVerifiedChildBuildEnvironment
  if ($null -eq $view -or $null -ne $script:CodeHangarReleaseBuildInputCustody) {
    throw 'A fresh child did not obtain an independently verified view without active custody.'
  }
  $toolchain = Get-CodeHangarReleaseToolchain -RepoRoot (Join-Path $FixtureRoot 'worktree-probe')
  if ($toolchain.CargoHome -cne (Join-Path $FixtureRoot 'cargo-home') -or
      $toolchain.SourceCargoHome -cne $view.SourceCargoHome) { throw 'The isolated Cargo home lost its executable owner binding.' }
  $signingFailure = $null
  try {
    Invoke-CodeHangarReleasePackaging -Edition Local -RepoRoot (Join-Path $FixtureRoot 'worktree-probe') -PrepareSigning
  } catch { $signingFailure = $_.Exception.Message }
  if ($signingFailure -notlike 'An imported child environment binding cannot authorize release signing*') {
    throw 'A child binding was allowed to authorize a release signing mode.'
  }
  if (-not $Nested) {
    $pwsh = Resolve-CodeHangarReleaseExecutable -Name 'pwsh' -RepoRoot (Join-Path $FixtureRoot 'worktree-probe') -RequireAuthenticode
    $nativeProof = Invoke-CodeHangarBoundedChildProcess -Executable $toolchain.Cargo `
      -Arguments @('test', '--quiet', '--locked', '--offline', '--manifest-path', (Join-Path $FixtureRoot 'worktree-probe\.local\binding-crate\Cargo.toml')) `
      -WorkingDirectory (Join-Path $FixtureRoot 'worktree-probe') -TimeoutMilliseconds 120000 `
      -MaximumStdoutBytes 16384 -MaximumStderrBytes 16384 -Label 'The tiny isolated native Cargo child proof'
    if ([Text.UTF8Encoding]::new($false, $true).GetString($nativeProof.StdoutBytes) -notmatch 'test result: ok\. 1 passed; 0 failed') {
      throw 'The tiny native C/link/BLAKE3 proof did not execute its actual test.'
    }
    $perlProof = Invoke-CodeHangarBoundedChildProcess -Executable $toolchain.Perl `
      -Arguments @('-MConfig', '-e', 'die "native Perl required" unless $^O eq "MSWin32"; print "native-perl-ok";') `
      -WorkingDirectory (Join-Path $FixtureRoot 'worktree-probe') -TimeoutMilliseconds 30000 `
      -MaximumStdoutBytes 16384 -MaximumStderrBytes 16384 -Label 'The native Perl Config module child proof'
    if ([Text.UTF8Encoding]::new($false, $true).GetString($perlProof.StdoutBytes) -cne 'native-perl-ok') {
      throw 'The native Perl runtime proof did not complete.'
    }
    if ($PackageBoundary -or $PreflightBoundary) {
      Invoke-CheckedExternalCommand -FilePath $toolchain.Node -SuppressStandardOutput -ReadOnlyNodePreflight `
        -Arguments @((Join-Path $FixtureRoot 'worktree-probe\scripts\packaging-preflight.mjs'), '--toolchain') `
        -FailureLabel 'The actual bound read-only JavaScript toolchain preflight'
      # Exercise the canonical launch boundary at the same deep Temp layout as
      # acceptance. A direct common-helper launch misses Qv environment wiring.
      $tokens = $null; $runnerErrors = $null
      $runnerAst = [Management.Automation.Language.Parser]::ParseFile((Join-Path $FixtureRoot 'worktree-probe\scripts\run-qa-validation.ps1'), [ref]$tokens, [ref]$runnerErrors)
      if ($runnerErrors.Count) { throw 'The actual QA runner does not parse.' }
      foreach ($definition in @($runnerAst.EndBlock.Statements | Where-Object {
        $_ -is [Management.Automation.Language.FunctionDefinitionAst]
      })) { . ([scriptblock]::Create($definition.Extent.Text)) }
      $script:QvUtf8NoBom = [Text.UTF8Encoding]::new($false, $true)
      $script:QvSensitiveMaterial = @()
      $script:QvNpmUserConfigPath = $view.BoundEnvironment['npm_config_userconfig']
      $script:QvNpmGlobalConfigPath = $view.BoundEnvironment['npm_config_globalconfig']
      Set-QvBoundChildEnvironment -TrustedPathDirectories @(
        [IO.Path]::GetDirectoryName($pwsh), [IO.Path]::GetDirectoryName($toolchain.Cargo),
        [IO.Path]::GetDirectoryName($toolchain.Rustc), [IO.Path]::GetDirectoryName($toolchain.Node),
        [IO.Path]::GetDirectoryName($toolchain.Git), [IO.Path]::GetDirectoryName($toolchain.Perl)
      )
      foreach ($edition in @('local', 'connector')) {
        if ($PackageBoundary -and $edition -ceq 'local') {
          Invoke-CheckedExternalCommand -FilePath $pwsh -SuppressStandardOutput -TimeoutMilliseconds 180000 `
            -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', (Join-Path $FixtureRoot "worktree-probe\scripts\package-$edition.ps1"), '-SelfTest') `
            -FailureLabel 'The actual bound Local packaging shared self-test'
        }
        $preflightStart = New-QvProcessStartInfo -FilePath $pwsh -WorkingDirectory (Join-Path $FixtureRoot 'worktree-probe') `
          -Arguments @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "scripts\package-$edition.ps1", '-PreflightOnly', '-WebView2InstallerPath', $WebView2InstallerPath)
        $preflightResult = Invoke-QvBoundedProcess -Name "$edition packaging preflight" -StartInfo $preflightStart `
          -TimeoutMilliseconds 180000 -MaximumStdoutBytes 4194304 -MaximumStderrBytes 4194304
        $expectedMarker = "$($edition.Substring(0, 1).ToUpperInvariant())$($edition.Substring(1)) packaging preflight passed. No build or packaging command was run."
        $preflightOutput = [Text.UTF8Encoding]::new($false, $true).GetString($preflightResult.stdout).Replace("`r`n", "`n")
        if ([regex]::Matches($preflightOutput, '(?m)^' + [regex]::Escape($expectedMarker) + '$').Count -ne 1) {
          throw 'The real deep QA preflight did not emit its exact success marker.'
        }
        $stagedInput = [regex]::Match($preflightOutput, '(?m)^Pinned WebView2: (?<path>[^\n]+)$').Groups['path'].Value
        if ($stagedInput.Length -le 260) {
          throw 'The real QA preflight fixture did not exercise its pinned WebView2 staged path beyond MAX_PATH.'
        }
      }
    }
    $result = Invoke-CodeHangarBoundedChildProcess -Executable $pwsh `
      -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $PSCommandPath, '-Child', '-Nested', '-FixtureRoot', $FixtureRoot) `
      -WorkingDirectory (Join-Path $FixtureRoot 'worktree-probe') -TimeoutMilliseconds 120000 `
      -MaximumStdoutBytes 16384 -MaximumStderrBytes 16384 -Label 'The nested verified child binding probe'
    if ([Text.UTF8Encoding]::new($false, $true).GetString($result.StdoutBytes).Trim() -cne 'PASS: nested child environment binding') {
      throw 'The nested fresh PowerShell process did not verify its inherited binding.'
    }
  }
  Write-Output $(if ($Nested) { 'PASS: nested child environment binding' } else { 'PASS: fresh and nested child environment binding' })
  return
}

function Assert-ContractRejected {
  param([byte[]]$Bytes)
  $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Bytes)).ToLowerInvariant()
  $rejected = $false
  try { [void](Read-CodeHangarChildBuildEnvironmentDocument -Bytes $Bytes -ExpectedSha256 $hash) } catch { $rejected = $true }
  if (-not $rejected) { throw 'Malformed child binding JSON was accepted.' }
}

function Copy-TestPlainTree {
  param([string]$Source, [string]$Destination)
  Assert-FixedLocalPathChain -Path $Source -Label 'A provisioned probe input tree' -RequireExisting
  foreach ($item in @(Get-ChildItem -LiteralPath $Source -Recurse -Force)) {
    $target = Join-Path $Destination ([IO.Path]::GetRelativePath($Source, $item.FullName))
    if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
      $knownAlias = Join-Path $Source '@codehangar\desktop'
      $knownOwner = Join-Path (Split-Path -Parent $Source) 'apps\desktop'
      if ([IO.Path]::GetFileName($Source) -ceq 'node_modules' -and $item.PSIsContainer -and
          $item.FullName.Equals($knownAlias, [StringComparison]::OrdinalIgnoreCase) -and
          ([string]$item.Target).Equals($knownOwner, [StringComparison]::OrdinalIgnoreCase)) {
        # Materialize the one documented workspace alias from the already copied plain source.
        Copy-TestPlainTree -Source (Join-Path (Split-Path -Parent $Destination) 'apps\desktop') -Destination $target
        continue
      }
      throw 'A probe input tree contains an unsupported reparse point.'
    }
    if ($item.PSIsContainer) { [void][IO.Directory]::CreateDirectory($target) }
    else {
      [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($target))
      [IO.File]::Copy($item.FullName, $target, $false)
    }
  }
}

$repoRoot = Split-Path -Parent $PSScriptRoot
if (($PackageBoundary -or $PreflightBoundary) -and ([string]::IsNullOrWhiteSpace($WebView2InstallerPath) -or -not [IO.Path]::IsPathFullyQualified($WebView2InstallerPath))) {
  throw 'The actual package boundary proof requires one explicitly pinned absolute WebView2 installer path.'
}
$toolchain = Get-CodeHangarReleaseToolchain -RepoRoot $repoRoot
$pwsh = Resolve-CodeHangarReleaseExecutable -Name 'pwsh' -RepoRoot $repoRoot -RequireAuthenticode
$rust = Get-CodeHangarRustSysrootSelection -Toolchain $toolchain
$native = Get-CodeHangarNativeBuildSelection
$probeTempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\')
$probeParent = $probeTempRoot
if ($PackageBoundary -or $PreflightBoundary) {
  # Deliberately deeper than the canonical campaign (whose private TEMP ID is 8 characters and
  # snapshot prefix ch-rs-): 52 hex characters keep the staged WebView2 path beyond MAX_PATH,
  # so the extended-length handling stays exercised.
  $probeParent = Join-Path $probeTempRoot ('ch-ac-' + [guid]::NewGuid().ToString('N') + [guid]::NewGuid().ToString('N').Substring(0, 20))
  Assert-FixedLocalPathChain -Path $probeParent -Label 'The owned deep preflight parent'
  [void][IO.Directory]::CreateDirectory($probeParent)
}
$ownedRoot = Join-Path $probeParent ('ch-rs-' + [guid]::NewGuid().ToString('N'))
$savedRoot = $script:CodeHangarPackagingScriptsRoot
$prior = @{}
$contractLock = $null
try {
  # The extra six basename characters keep staged WebView2 beyond MAX_PATH
  # while the native target stays deeper than the canonical source target.
  $fixtureRepo = Join-Path $ownedRoot 'worktree-probe'
  foreach ($relative in @('worktree-probe\scripts', 'cargo-home', 'temp', 'npm-runtime-cache', 'local-app-data', 'npm-config')) {
    [void][IO.Directory]::CreateDirectory((Join-Path $ownedRoot $relative))
  }
  [IO.File]::WriteAllText((Join-Path $fixtureRepo 'README.md'), "synthetic child binding fixture`n", [Text.UTF8Encoding]::new($false))
  if ($PackageBoundary -or $PreflightBoundary) {
    $files = (Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $toolchain.Git -Arguments @('ls-files', '-z')).Stdout.Split([char]0)
    foreach ($relative in $files) {
      if ([string]::IsNullOrEmpty($relative)) { continue }
      $source = Join-Path $repoRoot $relative
      $target = Join-Path $fixtureRepo $relative
      Assert-FixedLocalPathChain -Path $source -Label 'A copied package proof source file' -RequireExisting
      if ((Get-Item -LiteralPath $source -Force).PSIsContainer) { throw 'A copied source file is not a file.' }
      [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($target))
      [IO.File]::Copy($source, $target, $true)
    }
    Copy-TestPlainTree -Source (Join-Path $repoRoot 'node_modules') -Destination (Join-Path $fixtureRepo 'node_modules')
    Copy-TestPlainTree -Source (Join-Path $env:LOCALAPPDATA 'tauri\NSIS') -Destination (Join-Path $ownedRoot 'local-app-data\tauri\NSIS')
  }
  $tinyCrate = Join-Path $fixtureRepo '.local\binding-crate'
  [void][IO.Directory]::CreateDirectory((Join-Path $tinyCrate 'src'))
  [IO.File]::WriteAllText((Join-Path $tinyCrate 'src\main.rs'), @'
extern "C" { fn binding_native_answer() -> i32; }
fn main() {}
#[test]
fn native_c_link_and_blake3_work() {
    assert_eq!(unsafe { binding_native_answer() }, 42);
    assert_eq!(blake3::hash(b"abc"), blake3::Hasher::new().update(b"abc").finalize());
}
'@, [Text.UTF8Encoding]::new($false))
  [IO.File]::WriteAllText((Join-Path $tinyCrate 'native.c'), "int binding_native_answer(void) { return 42; }`n", [Text.UTF8Encoding]::new($false))
  [IO.File]::WriteAllText((Join-Path $tinyCrate 'build.rs'),
    'fn main() { cc::Build::new().file("native.c").compile("binding_native"); }', [Text.UTF8Encoding]::new($false))
  [IO.File]::WriteAllText((Join-Path $tinyCrate 'Cargo.toml'),
    "[package]`nname = `"binding`"`nversion = `"0.0.0`"`nedition = `"2021`"`n[dependencies]`nblake3 = `"=1.8.5`"`n[build-dependencies]`ncc = `"=1.2.63`"`n[workspace]`n", [Text.UTF8Encoding]::new($false))
  [void](Invoke-CodeHangarBoundedChildProcess -Executable $toolchain.Cargo `
    -Arguments @('generate-lockfile', '--quiet', '--offline', '--manifest-path', (Join-Path $tinyCrate 'Cargo.toml')) `
    -WorkingDirectory $fixtureRepo -TimeoutMilliseconds 30000 -MaximumStdoutBytes 16384 -MaximumStderrBytes 16384 `
    -Label 'The offline tiny native fixture lockfile generation')
  $fixtureCargo = Open-CodeHangarAmbientCargoInputCustody -CargoLockPath (Join-Path $tinyCrate 'Cargo.lock') -SourceCargoHome $toolchain.CargoHome
  try {
    foreach ($entry in $fixtureCargo.Custody.Entries) {
      [void](Copy-CodeHangarLockedBuildInput -Entry $entry `
        -DestinationPath (Join-Path (Join-Path $ownedRoot 'cargo-home') ([string]$entry.Identity).Replace('/', '\')) `
        -Label 'One lockfile-selected offline native fixture input' -AllowEmpty:([bool]$fixtureCargo.Custody.AllowEmpty))
    }
  } finally { Close-CodeHangarBuildFileSetCustody -Custody $fixtureCargo.Custody }
  foreach ($name in @('user.npmrc', 'global.npmrc')) {
    [IO.File]::WriteAllText((Join-Path $ownedRoot "npm-config\$name"), "# Code Hangar isolated release configuration`n", [Text.UTF8Encoding]::new($false))
  }
  $gitInit = Invoke-CodeHangarBoundedChildProcess -Executable $toolchain.Git `
    -Arguments @('-c', 'core.hooksPath=NUL', 'init', '--quiet', '--template=', $fixtureRepo) `
    -WorkingDirectory $ownedRoot -TimeoutMilliseconds 30000 -MaximumStdoutBytes 16384 -MaximumStderrBytes 16384 -Label 'The synthetic local Git fixture initialization'
  [void](Invoke-CodeHangarGit -RepoRoot $fixtureRepo -GitExecutable $toolchain.Git -Arguments @('-c', 'core.longpaths=true', 'add', '--', '.'))
  [void](Invoke-CodeHangarGit -RepoRoot $fixtureRepo -GitExecutable $toolchain.Git `
    -Arguments @('-c', 'core.hooksPath=NUL', '-c', 'user.name=CodeHangar synthetic QA', '-c', 'user.email=fixture@example.invalid', 'commit', '--quiet', '-m', 'Synthetic binding fixture'))
  $head = (Invoke-CodeHangarGit -RepoRoot $fixtureRepo -GitExecutable $toolchain.Git -Arguments @('rev-parse', 'HEAD')).Stdout.Trim()
  $tree = (Invoke-CodeHangarGit -RepoRoot $fixtureRepo -GitExecutable $toolchain.Git -Arguments @('show', '-s', '--format=%T', 'HEAD')).Stdout.Trim()
  $bound = New-CodeHangarBoundBuildEnvironment -Toolchain $toolchain -ToolchainCustody ([pscustomobject]@{ Pwsh = $pwsh }) `
    -RustSelection $rust -NativeSelection $native -IsolatedCargoHome (Join-Path $ownedRoot 'cargo-home') `
    -IsolatedTargetDirectory (Join-Path $fixtureRepo 'target') -IsolatedRunRoot $ownedRoot `
    -NpmUserConfig (Join-Path $ownedRoot 'npm-config\user.npmrc') -NpmGlobalConfig (Join-Path $ownedRoot 'npm-config\global.npmrc')
  $tools = [ordered]@{}
  $hashes = [ordered]@{}
  foreach ($name in @('Cargo', 'Rustc', 'Node', 'NpmCli', 'Git', 'Pwsh')) {
    $path = if ($name -ceq 'Pwsh') { $pwsh } else { [string]$toolchain.$name }
    $tools[$name] = $path
    $hashes[$name] = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
  }
  $contract = [ordered]@{
    schema = 'codehangar/child-build-environment/1'; repoRoot = $fixtureRepo; runRoot = $ownedRoot
    sourceHead = $head; sourceTree = $tree; sourceCargoHome = $toolchain.CargoHome; rustupHome = $toolchain.RustupHome
    buildInputContractSha256 = ('0' * 64); tools = $tools; toolHashes = $hashes; environment = $bound
  }
  $json = $contract | ConvertTo-Json -Depth 5 -Compress
  $bytes = [Text.UTF8Encoding]::new($false).GetBytes($json + "`n")
  $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
  [void](Read-CodeHangarChildBuildEnvironmentDocument -Bytes $bytes -ExpectedSha256 $hash)
  Assert-ContractRejected -Bytes ([Text.UTF8Encoding]::new($false).GetBytes($json.Replace('"schema":', '"unknown":0,"schema":')))
  Assert-ContractRejected -Bytes ([Text.UTF8Encoding]::new($false).GetBytes($json.Replace('"schema":', '"Schema":"duplicate","schema":')))
  Assert-ContractRejected -Bytes ([Text.UTF8Encoding]::new($false).GetBytes($json.Replace('"environment":{', '"environment":{"RUSTC":true,')))
  Assert-ContractRejected -Bytes ([Text.UTF8Encoding]::new($false).GetBytes($json.Replace('"environment":{', '"environment":{"RUSTC":"duplicate",')))
  Assert-ContractRejected -Bytes ([byte[]]@(239, 187, 191) + $bytes)
  Assert-ContractRejected -Bytes ([byte[]]@(0) + $bytes)
  $badHashAccepted = $false
  try { [void](Read-CodeHangarChildBuildEnvironmentDocument -Bytes $bytes -ExpectedSha256 ('f' * 64)); $badHashAccepted = $true } catch { }
  if ($badHashAccepted) { throw 'An unpinned child contract was accepted.' }
  $contractPath = Join-Path $ownedRoot 'child-build-environment.json'
  [IO.File]::WriteAllBytes($contractPath, $bytes)
  $contractLock = Open-ReleaseArtifactReadLock -Path $contractPath -Label 'The synthetic continuously held child contract'
  foreach ($name in @($bound.Keys) + @('CODE_HANGAR_BUILD_ENVIRONMENT_CONTRACT_PATH', 'CODE_HANGAR_BUILD_ENVIRONMENT_CONTRACT_SHA256')) {
    $prior[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
  }
  foreach ($entry in $bound.GetEnumerator()) { [Environment]::SetEnvironmentVariable($entry.Key, $entry.Value, 'Process') }
  $env:CODE_HANGAR_BUILD_ENVIRONMENT_CONTRACT_PATH = $contractPath
  $env:CODE_HANGAR_BUILD_ENVIRONMENT_CONTRACT_SHA256 = $hash
  $script:CodeHangarPackagingScriptsRoot = Join-Path $fixtureRepo 'scripts'
  Assert-PackagingEnvironmentOverrides
  $childArguments = @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $PSCommandPath, '-Child', '-FixtureRoot', $ownedRoot)
  if ($PackageBoundary) { $childArguments += '-PackageBoundary' }
  if ($PreflightBoundary) { $childArguments += '-PreflightBoundary' }
  if ($PackageBoundary -or $PreflightBoundary) { $childArguments += @('-WebView2InstallerPath', $WebView2InstallerPath) }
  $result = Invoke-CodeHangarBoundedChildProcess -Executable $pwsh `
    -Arguments $childArguments `
    -WorkingDirectory $fixtureRepo -TimeoutMilliseconds 600000 -MaximumStdoutBytes 16384 -MaximumStderrBytes 16384 `
    -Label 'The fresh verified child binding probe'
  if ([Text.UTF8Encoding]::new($false, $true).GetString($result.StdoutBytes).Trim() -cne 'PASS: fresh and nested child environment binding') {
    throw 'The fresh verified child binding probe did not complete.'
  }
  $env:RUSTC = Join-Path $ownedRoot 'untrusted.exe'
  $mismatchRejected = $false
  try { Assert-PackagingEnvironmentOverrides } catch { $mismatchRejected = $true }
  if (-not $mismatchRejected) { throw 'A changed inherited compiler override was accepted.' }
  [Environment]::SetEnvironmentVariable('RUSTC', $bound['RUSTC'], 'Process')
  $script:CodeHangarVerifiedChildBuildEnvironment.Stream.Dispose()
  $script:CodeHangarVerifiedChildBuildEnvironment = $null
  $contractLock.Dispose()
  $contractLock = $null
  foreach ($mutation in @('extraEnvironment', 'wrongToolHash', 'wrongCargoOwner', 'wrongSource')) {
    $invalid = ConvertFrom-Json -InputObject $json -AsHashtable
    switch ($mutation) {
      'extraEnvironment' { $invalid.environment['UNKNOWN_BUILD_OVERRIDE'] = 'untrusted' }
      'wrongToolHash' { $invalid.toolHashes.Cargo = 'f' * 64 }
      'wrongCargoOwner' { $invalid.sourceCargoHome = Join-Path $ownedRoot 'cargo-home' }
      'wrongSource' { $invalid.sourceHead = '0' * 40 }
    }
    $invalidBytes = [Text.UTF8Encoding]::new($false).GetBytes(($invalid | ConvertTo-Json -Depth 5 -Compress) + "`n")
    [IO.File]::WriteAllBytes($contractPath, $invalidBytes)
    $env:CODE_HANGAR_BUILD_ENVIRONMENT_CONTRACT_SHA256 = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($invalidBytes)).ToLowerInvariant()
    $rejected = $false
    try { [void](Get-CodeHangarVerifiedChildBuildEnvironment) } catch { $rejected = $true }
    if (-not $rejected -or $null -ne $script:CodeHangarVerifiedChildBuildEnvironment -or $null -ne $script:CodeHangarReleaseBuildInputCustody) {
      throw "The independently verified importer accepted $mutation or fabricated active custody."
    }
  }
  Remove-Item Env:\CODE_HANGAR_BUILD_ENVIRONMENT_CONTRACT_PATH
  Remove-Item Env:\CODE_HANGAR_BUILD_ENVIRONMENT_CONTRACT_SHA256
  $unboundRejected = $false
  try { Assert-PackagingEnvironmentOverrides } catch { $unboundRejected = $true }
  if (-not $unboundRejected) { throw 'An ordinary unbound invocation accepted inherited compiler/native overrides.' }
  $covered = 'PASS: strict JSON, source/input binding, real tool discovery, native C/link/BLAKE3 Cargo test and Perl runtime, fresh/nested PowerShell, malicious contract rejection and signing refusal'
  if ($PackageBoundary -or $PreflightBoundary) { $covered += '; actual bound JavaScript toolchain and deep Local/Connector preflights through the real QA launch boundary' }
  if ($PackageBoundary) { $covered += '; actual bound Local shared packaging self-test' }
  Write-Output $covered
} finally {
  if ($null -ne $script:CodeHangarVerifiedChildBuildEnvironment) {
    $script:CodeHangarVerifiedChildBuildEnvironment.Stream.Dispose()
    $script:CodeHangarVerifiedChildBuildEnvironment = $null
  }
  if ($null -ne $contractLock) { $contractLock.Dispose() }
  foreach ($entry in $prior.GetEnumerator()) { [Environment]::SetEnvironmentVariable($entry.Key, $entry.Value, 'Process') }
  $script:CodeHangarPackagingScriptsRoot = $savedRoot
  $expectedParent = [IO.Path]::GetFullPath($probeParent).TrimEnd([IO.Path]::DirectorySeparatorChar)
  $deepParentValid = $expectedParent.Equals($probeTempRoot, [StringComparison]::OrdinalIgnoreCase) -or (
    ([IO.Path]::GetDirectoryName($expectedParent)).Equals($probeTempRoot, [StringComparison]::OrdinalIgnoreCase) -and
    [IO.Path]::GetFileName($expectedParent) -cmatch '^ch-ac-[0-9a-f]{52}$'
  )
  $resolvedRoot = [IO.Path]::GetFullPath($ownedRoot)
  if ($deepParentValid -and ([IO.Path]::GetDirectoryName($resolvedRoot)).Equals($expectedParent, [StringComparison]::OrdinalIgnoreCase) -and
      [IO.Path]::GetFileName($resolvedRoot) -cmatch '^ch-rs-[0-9a-f]{32}$') {
    Assert-FixedLocalPathChain -Path $resolvedRoot -Label 'The owned child binding fixture cleanup' -RequireExisting
    Remove-Item -LiteralPath $resolvedRoot -Recurse -Force
    if (-not $expectedParent.Equals($probeTempRoot, [StringComparison]::OrdinalIgnoreCase)) {
      [IO.Directory]::Delete($expectedParent, $false)
    }
  } else { throw 'Refusing unsafe synthetic child binding fixture cleanup.' }
}
