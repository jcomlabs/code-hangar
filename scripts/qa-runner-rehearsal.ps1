[CmdletBinding()]
param(
  [string]$ReportPath,
  [string]$WebView2InstallerPath,
  [switch]$AcceptanceNativeOnly,
  [string]$RuntimeExecutableProof,
  [string]$ExpectedRuntimeExecutableSha256,
  [string]$ExpectedRuntimeFrontendSha256,
  # The real child-binding proof is a separate, small test supplied by the
  # packaging boundary. This switch exists for diagnosing the synthetic runner
  # alone; a report made with it is never a complete rehearsal.
  [switch]$OrchestrationOnly
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($AcceptanceNativeOnly -and $OrchestrationOnly) { throw 'The two focused rehearsal modes are mutually exclusive.' }
$hasRuntimeProofInput = @($RuntimeExecutableProof, $ExpectedRuntimeExecutableSha256, $ExpectedRuntimeFrontendSha256 |
  Where-Object { -not [string]::IsNullOrWhiteSpace($_) }).Count -gt 0
if ($hasRuntimeProofInput -and ($AcceptanceNativeOnly -or $OrchestrationOnly -or
    [string]::IsNullOrWhiteSpace($RuntimeExecutableProof) -or -not [IO.Path]::IsPathFullyQualified($RuntimeExecutableProof) -or
    $ExpectedRuntimeExecutableSha256 -cnotmatch '^[0-9a-f]{64}$' -or
    $ExpectedRuntimeFrontendSha256 -cnotmatch '^[0-9a-f]{64}$')) {
  throw 'The optional prebuilt runtime proof requires a full rehearsal and all three explicit path/hash inputs.'
}
$utf8 = [Text.UTF8Encoding]::new($false, $true)
$repoRoot = [IO.Path]::GetFullPath((Split-Path -Parent $PSScriptRoot))
$runnerPath = Join-Path $PSScriptRoot 'run-qa-validation.ps1'
$packagingPath = Join-Path $PSScriptRoot 'packaging-common.ps1'
$tokens = $null
$parseErrors = $null
$runnerAst = [Management.Automation.Language.Parser]::ParseFile($runnerPath, [ref]$tokens, [ref]$parseErrors)
if ($parseErrors.Count -ne 0) { throw 'The production QA runner does not parse.' }
$runnerText = $runnerAst.Extent.Text
$imports = @($runnerAst.EndBlock.Statements | Where-Object {
  $_ -is [Management.Automation.Language.PipelineAst] -and
  $_.Extent.Text -ceq ". (Join-Path `$PSScriptRoot 'packaging-common.ps1')"
})
if ($imports.Count -ne 1) { throw 'The rehearsal requires exactly one production packaging import seam.' }

# Import actual runner functions, never its top-level execution or a copied
# orchestration. The disposable runner below also retains its complete body.
foreach ($definition in @($runnerAst.EndBlock.Statements | Where-Object {
  $_ -is [Management.Automation.Language.FunctionDefinitionAst]
})) {
  . ([scriptblock]::Create($definition.Extent.Text))
}
. $packagingPath
$script:QvUtf8NoBom = $utf8
$script:QvBoundChildEnvironment = $null
$script:QvSensitiveMaterial = @()
$script:QvNpmUserConfigPath = $null
$script:QvNpmGlobalConfigPath = $null
$script:QvChildSuccessSentinel = 79

$packagingAst = [Management.Automation.Language.Parser]::ParseFile($packagingPath, [ref]$tokens, [ref]$parseErrors)
if ($parseErrors.Count -ne 0) { throw 'The production packaging helpers do not parse.' }
$evidenceValidator = @($packagingAst.EndBlock.Statements | Where-Object {
  $_ -is [Management.Automation.Language.FunctionDefinitionAst] -and $_.Name -ceq 'Assert-CodeHangarBuildInputEvidence'
})
$propertyDeclarations = @($evidenceValidator[0].FindAll({
  param($node)
  $node -is [Management.Automation.Language.AssignmentStatementAst] -and $node.Left.Extent.Text -ceq '$properties'
}, $true))
if ($evidenceValidator.Count -ne 1 -or $propertyDeclarations.Count -ne 1) {
  throw 'The rehearsal could not derive the current build-input schema properties.'
}
$buildProperties = @(& ([scriptblock]::Create($propertyDeclarations[0].Right.Extent.Text)))
$pwsh = [Environment]::ProcessPath
$git = Resolve-CodeHangarGitExecutable -RepoRoot $repoRoot
$rehearsalToolchain = Get-CodeHangarReleaseToolchain -RepoRoot $repoRoot
$script:QvBoundChildEnvironment = Get-CodeHangarSanitizedChildEnvironment -TrustedPathDirectories @(
  [IO.Path]::GetDirectoryName($pwsh), [IO.Path]::GetDirectoryName($git),
  [IO.Path]::GetDirectoryName($rehearsalToolchain.Cargo), [IO.Path]::GetDirectoryName($rehearsalToolchain.Node),
  [IO.Path]::GetDirectoryName($rehearsalToolchain.Perl)
)
$script:QvBoundChildEnvironment['CARGO_HOME'] = $rehearsalToolchain.CargoHome
$script:QvBoundChildEnvironment['RUSTUP_HOME'] = $rehearsalToolchain.RustupHome
$script:QvBoundChildEnvironment['LOCALAPPDATA'] = [Environment]::GetFolderPath([Environment+SpecialFolder]::LocalApplicationData)
$taskRoot = [IO.Path]::GetFullPath((Join-Path ([IO.Path]::GetTempPath()) ('codehangar-qa-rehearsal-' + [guid]::NewGuid().ToString('N'))))
Assert-FixedLocalPathChain -Path ([IO.Path]::GetDirectoryName($taskRoot)) -Label 'The rehearsal parent' -RequireExisting
if ([IO.Path]::GetFileName($taskRoot) -cnotmatch '^codehangar-qa-rehearsal-[0-9a-f]{32}$') { throw 'The rehearsal root is invalid.' }
[void][IO.Directory]::CreateDirectory($taskRoot)
$clock = [Diagnostics.Stopwatch]::StartNew()
$fixtureSource = Join-Path $taskRoot 'source'
$fixtureCargo = Join-Path $taskRoot 'cargo-home'
$fixtureAdvisory = Join-Path $fixtureCargo 'advisory-db'
$eventsPath = Join-Path $taskRoot 'events.txt'
$configPath = Join-Path $taskRoot 'fixture-config.json'
$receiptVerified = $false
$bindingProof = $false
$qaRunnerDeepPreflightProof = $false
$acceptanceNativeProof = $null
$runtimeLifecycleProof = $false
$fixedPathChainProof = $false
$custodyVerificationProof = $false
$prebuiltRuntimeProof = $null
$cleanupVerified = $false
$result = $null

function Write-RehearsalFile {
  param([string]$Path, [string]$Text)
  [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($Path))
  [IO.File]::WriteAllText($Path, $Text, $utf8)
}

function Invoke-RehearsalGit {
  param([string]$Root, [string[]]$Arguments)
  $startInfo = New-QvProcessStartInfo -FilePath $git -WorkingDirectory $Root `
    -Arguments (@('--no-pager', '--no-replace-objects', '-C', $Root, '-c', 'core.hooksPath=NUL', '-c', 'init.templateDir=') + $Arguments)
  $startInfo.Environment['GIT_CONFIG_NOSYSTEM'] = '1'
  $startInfo.Environment['GIT_CONFIG_GLOBAL'] = 'NUL'
  [void](Invoke-QvBoundedProcess -Name 'syntheticGitSetup' -StartInfo $startInfo -TimeoutMilliseconds 30000 `
    -MaximumStdoutBytes 65536 -MaximumStderrBytes 65536)
}

function Invoke-RehearsalAcceptanceNative {
  param([string]$OwnedRoot, [string]$ProductRoot)

  $acceptancePath = Join-Path $PSScriptRoot 'acceptance-v011.ps1'
  $acceptanceTokens = $null
  $acceptanceErrors = $null
  $acceptanceAst = [Management.Automation.Language.Parser]::ParseFile($acceptancePath, [ref]$acceptanceTokens, [ref]$acceptanceErrors)
  if ($acceptanceErrors.Count -ne 0) { throw 'The actual acceptance runner does not parse.' }
  foreach ($definition in @($acceptanceAst.EndBlock.Statements | Where-Object {
    $_ -is [Management.Automation.Language.FunctionDefinitionAst]
  })) { . ([scriptblock]::Create($definition.Extent.Text)) }
  $processDefinition = @($acceptanceAst.EndBlock.Statements | Where-Object {
    $_ -is [Management.Automation.Language.FunctionDefinitionAst] -and $_.Name -ceq 'Invoke-AcceptanceBoundedProcess'
  })
  if ($processDefinition.Count -ne 1) { throw 'The native rehearsal requires the actual acceptance process boundary exactly once.' }
  $originalAcceptanceProcess = (Get-Command Invoke-AcceptanceBoundedProcess -CommandType Function).ScriptBlock
  # The actual step intentionally reduces exceptions to a fixed FAIL reason.
  # Expose the boundary's own diagnostic first, without changing its execution
  # or retaining the captured byte streams when it rejects a process.
  $diagnosticWrapper = 'function Invoke-AcceptanceBoundedProcess {' + $processDefinition[0].Body.ParamBlock.Extent.Text + @'
    try { return & $originalAcceptanceProcess @PSBoundParameters }
    catch {
      $diagnostic = Protect-AcceptanceEvidenceText -Text $_.Exception.Message -SensitiveValues @($OwnedRoot)
      [Console]::Error.WriteLine('Acceptance native boundary diagnostic: ' + $diagnostic)
      throw
    }
  }
'@
  . ([scriptblock]::Create($diagnosticWrapper))
  . (Join-Path $PSScriptRoot 'acceptance-test-evidence.ps1')

  # Execute the actual selection/map block, including future native PATH fixes.
  # Skip only the lane/evidence/source-clean gates, since this is a tiny owned
  # crate while the reviewed scripts may still be uncommitted.
  $selectionStart = @($acceptanceAst.EndBlock.Statements | Where-Object {
    $_ -is [Management.Automation.Language.AssignmentStatementAst] -and $_.Left.Extent.Text -ceq '$acceptanceToolchain'
  })
  $selectionEnd = @($acceptanceAst.EndBlock.Statements | Where-Object {
    $_ -is [Management.Automation.Language.AssignmentStatementAst] -and $_.Left.Extent.Text -ceq '$sourceStateBefore'
  })
  if ($selectionStart.Count -ne 1 -or $selectionEnd.Count -ne 1 -or
      $selectionEnd[0].Extent.StartOffset -le $selectionStart[0].Extent.StartOffset) {
    throw 'The acceptance environment selection seam changed; update the focused rehearsal explicitly.'
  }
  $repoRoot = $ProductRoot
  $selectionText = $acceptanceAst.Extent.Text.Substring($selectionStart[0].Extent.StartOffset,
    $selectionEnd[0].Extent.StartOffset - $selectionStart[0].Extent.StartOffset)
  . ([scriptblock]::Create($selectionText))
  $EvidenceDir = Join-Path $OwnedRoot 'acceptance-native-evidence'
  [void][IO.Directory]::CreateDirectory($EvidenceDir)
  $results = [Collections.Generic.List[object]]::new()
  $crateRoot = Join-Path $OwnedRoot 'acceptance-native-crate'
  [void][IO.Directory]::CreateDirectory((Join-Path $crateRoot 'src'))
  $lockText = [IO.File]::ReadAllText((Join-Path $ProductRoot 'Cargo.lock'))
  $blakeVersion = [regex]::Match($lockText, '(?m)^name = "blake3"\r?\nversion = "(?<version>[0-9]+\.[0-9]+\.[0-9]+)"').Groups['version'].Value
  $ccVersion = [regex]::Match($lockText, '(?m)^name = "cc"\r?\nversion = "(?<version>[0-9]+\.[0-9]+\.[0-9]+)"').Groups['version'].Value
  if ([string]::IsNullOrEmpty($blakeVersion) -or [string]::IsNullOrEmpty($ccVersion)) {
    throw 'The native rehearsal requires the actual pinned BLAKE3 and cc versions.'
  }
  $manifest = @"
[package]
name = "codehangar-acceptance-native-rehearsal"
version = "0.0.0"
edition = "2021"
[workspace]
[dependencies]
blake3 = "=$blakeVersion"
[build-dependencies]
cc = "=$ccVersion"
"@
  $buildSource = @'
use std::process::Command;
fn main() {
    let perl = Command::new("perl").args(["-e", "print q(CODEHANGAR_PERL_OK)"])
        .output().expect("acceptance native PATH must resolve Perl");
    assert!(perl.status.success(), "Perl must execute under the acceptance child environment");
    assert_eq!(String::from_utf8(perl.stdout).unwrap().trim(), "CODEHANGAR_PERL_OK");
    let nmake = Command::new("nmake").arg("/?").output()
        .expect("acceptance native PATH must resolve nmake");
    assert!(nmake.status.success(), "nmake help must execute under the acceptance child environment");
    assert!(!nmake.stdout.is_empty() || !nmake.stderr.is_empty());
    cc::Build::new().file("probe.c").compile("hangar_acceptance_native_probe");
    println!("cargo:rerun-if-changed=probe.c");
}
'@
  $testSource = @'
extern "C" { fn hangar_acceptance_native_probe() -> i32; }
#[test]
fn native_c_archive_links_and_runs() {
    assert_eq!(unsafe { hangar_acceptance_native_probe() }, 42);
}
#[test]
fn actual_blake3_native_assembly_links_and_runs() {
    let whole = blake3::hash(b"Code Hangar acceptance native rehearsal");
    let mut incremental = blake3::Hasher::new();
    incremental.update(b"Code Hangar ");
    incremental.update(b"acceptance native rehearsal");
    assert_eq!(whole, incremental.finalize());
}
'@
  [IO.File]::WriteAllText((Join-Path $crateRoot 'Cargo.toml'), $manifest, [Text.UTF8Encoding]::new($false))
  [IO.File]::WriteAllText((Join-Path $crateRoot 'build.rs'), $buildSource, [Text.UTF8Encoding]::new($false))
  [IO.File]::WriteAllText((Join-Path $crateRoot 'probe.c'), 'int hangar_acceptance_native_probe(void) { return 42; }', [Text.UTF8Encoding]::new($false))
  [IO.File]::WriteAllText((Join-Path $crateRoot 'src\lib.rs'), $testSource, [Text.UTF8Encoding]::new($false))
  $manifestPath = Join-Path $crateRoot 'Cargo.toml'
  [void](Invoke-AcceptanceStep -Name 'Native rehearsal offline lockfile' -DisplayCommand 'cargo generate-lockfile --offline --manifest-path <owned-native-crate>' `
    -FilePath $cargo -NativeBuildEnvironment -Arguments @('generate-lockfile', '--offline', '--manifest-path', $manifestPath) `
    -TimeoutMilliseconds 30000 -MaximumStdoutBytes 262144 -MaximumStderrBytes 262144 -SensitiveValues @($OwnedRoot))
  try {
    [void](Invoke-AcceptanceStep -Name 'Native rehearsal BLAKE3 C Perl and nmake' -DisplayCommand 'cargo test --locked --offline --manifest-path <owned-native-crate> --target-dir <fresh-native-target>' `
      -FilePath $cargo -NativeBuildEnvironment -Arguments @('test', '--locked', '--offline', '--manifest-path', $manifestPath, '--target-dir', (Join-Path $OwnedRoot 'acceptance-native-target')) `
      -ExpectedPassedTests 2 -TimeoutMilliseconds 120000 -MaximumStdoutBytes 1048576 -MaximumStderrBytes 1048576 -SensitiveValues @($OwnedRoot))
  } catch {
    # This log contains only the owned crate/tool diagnostic output, already
    # scrubbed by the actual acceptance logger. It is deleted with OwnedRoot.
    $diagnosticPath = Join-Path $EvidenceDir 'native-rehearsal-blake3-c-perl-and-nmake.log'
    if (Test-Path -LiteralPath $diagnosticPath) {
      [Console]::Out.WriteLine('Native rehearsal failure: ' + [string]$results[$results.Count - 1].failureReason)
      [Console]::Out.WriteLine(([IO.File]::ReadAllLines($diagnosticPath) | Select-Object -Last 24) -join "`n")
    }
    throw
  }
  if ($results.Count -ne 2 -or @($results | Where-Object { $_.status -cne 'PASS' }).Count -ne 0) {
    throw 'The actual acceptance native process path did not pass both focused steps.'
  }
  return [pscustomobject]@{
    runnerSha256 = (Get-FileHash -LiteralPath $acceptancePath -Algorithm SHA256).Hash.ToLowerInvariant()
    blake3Version = $blakeVersion; ccVersion = $ccVersion; passedTests = 2
    perlAndNmakeFromActualPath = $true
  }
}

function Invoke-RehearsalRuntimePrebuilt {
  param([string]$ProductRoot, [string]$SourceExecutable, [string]$ExecutableSha256, [string]$FrontendSha256)

  $acceptanceParent = [IO.Path]::GetFullPath((Join-Path $ProductRoot '.local\acceptance'))
  Assert-FixedLocalPathChain -Path $acceptanceParent -Label 'The prebuilt runtime rehearsal parent' -RequireExisting
  $runtimeRoot = Join-Path $acceptanceParent ('qa-runtime-rehearsal-' + [guid]::NewGuid().ToString('N'))
  [void](New-QvEvidenceDirectory -Path $runtimeRoot)
  $sourceLock = $null
  $frontendLock = $null
  $processCapture = $null
  try {
    Assert-FixedLocalPathChain -Path $SourceExecutable -Label 'The explicit prebuilt runtime source' -RequireExisting
    $sourceLock = Open-ReleaseArtifactReadLock -Path $SourceExecutable -Label 'The byte-pinned prebuilt runtime source'
    if ((Get-LockedStreamSha256 -Stream $sourceLock).ToLowerInvariant() -cne $ExecutableSha256) {
      throw 'The prebuilt runtime source does not match the supplied out-of-band SHA-256.'
    }
    $frontendLock = Open-CodeHangarImmutableBuildTreeCustody `
      -Roots @([pscustomobject]@{ Prefix = 'frontend'; Root = (Join-Path $ProductRoot 'apps\desktop\dist') }) `
      -Schema 'codehangar/runtimeperf-frontend/1' -Label 'The prebuilt rehearsal current frontend input'
    if ($frontendLock.ContractSha256 -cne $FrontendSha256) {
      throw 'The current frontend differs from the supplied prebuilt-artifact frontend contract.'
    }
    $copiedExecutable = Join-Path $runtimeRoot 'runtime-target\release\code-hangar-desktop.exe'
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($copiedExecutable))
    $copyStream = [IO.FileStream]::new($copiedExecutable, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try { $sourceLock.Position = 0; $sourceLock.CopyTo($copyStream); $copyStream.Flush($true) }
    finally { $copyStream.Dispose() }
    if ((Get-FileHash -LiteralPath $copiedExecutable -Algorithm SHA256).Hash.ToLowerInvariant() -cne $ExecutableSha256) {
      throw 'The owned runtime rehearsal copy is not byte-identical to the pinned input.'
    }
    $runtimeStart = New-QvProcessStartInfo -FilePath $pwsh -WorkingDirectory $ProductRoot -Arguments @(
      '-NoLogo', '-NoProfile', '-NonInteractive', '-File', (Join-Path $PSScriptRoot 'measure-runtime.ps1'),
      '-Executable', $copiedExecutable, '-ExpectedExecutableSha256', $ExecutableSha256,
      '-ExpectedFrontendDistCustodySha256', $FrontendSha256, '-EvidenceDir', $runtimeRoot, '-Runs', '1'
    )
    try {
      $processCapture = Invoke-QvBoundedProcess -Name 'prebuiltRuntimeRunnerRehearsal' -StartInfo $runtimeStart `
        -TimeoutMilliseconds 120000 -MaximumStdoutBytes 1048576 -MaximumStderrBytes 1048576
    } catch {
      $failedReportPath = Join-Path $runtimeRoot 'runtime-performance.json'
      if (Test-Path -LiteralPath $failedReportPath -PathType Leaf) {
        $failedRuntime = [IO.File]::ReadAllText($failedReportPath) | ConvertFrom-Json
        $failureReasons = @($failedRuntime.thresholdFailures) + @($failedRuntime.results | Where-Object status -CEQ 'FAIL' | ForEach-Object { $_.error })
        [Console]::Error.WriteLine('Prebuilt runtime rehearsal diagnostic: ' + ($failureReasons -join '; '))
      }
      throw
    }
    $runtimeReport = [IO.File]::ReadAllText((Join-Path $runtimeRoot 'runtime-performance.json'), [Text.UTF8Encoding]::new($false, $true)) | ConvertFrom-Json
    if ($runtimeReport.status -cne 'PASS' -or $runtimeReport.summary.runs -ne 1 -or $runtimeReport.summary.passingRuns -ne 1 -or
        $runtimeReport.executableSha256 -cne $ExecutableSha256 -or $runtimeReport.frontendDistCustodySha256 -cne $FrontendSha256) {
      throw 'The actual runtime runner did not pass its pinned one-run rehearsal.'
    }
    [void](Assert-CodeHangarImmutableBuildTreeCustodyState -Custody $frontendLock -Label 'The frontend after the real prebuilt runtime rehearsal')
    return [pscustomobject]@{
      schema = 'codehangar/prebuilt-runtime-runner-rehearsal/1'
      artifactFreshness = 'prebuilt-byte-pinned-rehearsal-only'
      releaseEvidence = $false
      measurementScriptSha256 = (Get-FileHash -LiteralPath (Join-Path $PSScriptRoot 'measure-runtime.ps1') -Algorithm SHA256).Hash.ToLowerInvariant()
      executableSha256 = $ExecutableSha256; frontendSha256 = $FrontendSha256
      limits = $runtimeReport.limits; summary = $runtimeReport.summary; result = @($runtimeReport.results)[0]
    }
  } finally {
    if ($null -ne $processCapture) {
      [Array]::Clear($processCapture.stdout, 0, $processCapture.stdout.Length)
      [Array]::Clear($processCapture.stderr, 0, $processCapture.stderr.Length)
    }
    if ($null -ne $sourceLock) { $sourceLock.Dispose() }
    Close-CodeHangarImmutableBuildTreeCustody -Custody $frontendLock
    $resolvedRuntimeRoot = [IO.Path]::GetFullPath($runtimeRoot)
    if (-not [string]::Equals([IO.Path]::GetDirectoryName($resolvedRuntimeRoot), $acceptanceParent, [StringComparison]::OrdinalIgnoreCase) -or
        [IO.Path]::GetFileName($resolvedRuntimeRoot) -cnotmatch '^qa-runtime-rehearsal-[0-9a-f]{32}$') {
      throw 'The runtime rehearsal refused an unsafe cleanup target.'
    }
    if (Test-Path -LiteralPath $resolvedRuntimeRoot) {
      # WebView2 creates an INetCache junction inside its isolated profile. Walk
      # only plain directories; validate and unlink an internal junction itself
      # without ever enumerating its target or recursively deleting through it.
      Assert-FixedLocalPathChain -Path $resolvedRuntimeRoot -Label 'The owned runtime rehearsal cleanup root' -RequireExisting
      $rootPrefix = $resolvedRuntimeRoot + [IO.Path]::DirectorySeparatorChar
      $pendingDirectories = [Collections.Generic.Stack[string]]::new()
      $plainDirectories = [Collections.Generic.List[string]]::new()
      $plainFiles = [Collections.Generic.List[string]]::new()
      $junctions = [Collections.Generic.List[object]]::new()
      $pendingDirectories.Push($resolvedRuntimeRoot)
      while ($pendingDirectories.Count -gt 0) {
        $directoryPath = $pendingDirectories.Pop()
        $plainDirectories.Add($directoryPath)
        foreach ($entryPath in [IO.Directory]::EnumerateFileSystemEntries($directoryPath)) {
          $entryAttributes = [IO.File]::GetAttributes($entryPath)
          if (($entryAttributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            $entry = Get-Item -LiteralPath $entryPath -Force
            if (($entryAttributes -band [IO.FileAttributes]::Directory) -eq 0 -or $entry.LinkType -cne 'Junction') {
              throw 'The runtime rehearsal refused cleanup of an unknown reparse point.'
            }
            $target = ([IO.DirectoryInfo]::new($entryPath)).ResolveLinkTarget($false)
            if ($null -eq $target -or -not $target.FullName.StartsWith($rootPrefix, [StringComparison]::OrdinalIgnoreCase)) {
              throw 'The runtime rehearsal refused cleanup of a junction outside its owned scratch root.'
            }
            Assert-FixedLocalPathChain -Path $target.FullName -Label 'The owned runtime rehearsal junction target' -RequireExisting
            $junctions.Add([pscustomobject]@{ Path = $entryPath; Target = $target.FullName })
          } elseif (($entryAttributes -band [IO.FileAttributes]::Directory) -ne 0) {
            $pendingDirectories.Push($entryPath)
          } else {
            $plainFiles.Add($entryPath)
          }
        }
      }
      foreach ($junction in $junctions) {
        $link = [IO.DirectoryInfo]::new($junction.Path)
        $currentTarget = $link.ResolveLinkTarget($false)
        if ($null -eq $currentTarget -or -not [string]::Equals($currentTarget.FullName, $junction.Target, [StringComparison]::OrdinalIgnoreCase)) {
          throw 'The runtime rehearsal junction changed before its own link cleanup.'
        }
        $link.Delete()
      }
      foreach ($filePath in $plainFiles) {
        if (([IO.File]::GetAttributes($filePath) -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
          throw 'The runtime rehearsal file changed to a reparse point before cleanup.'
        }
        Remove-Item -LiteralPath $filePath -Force
      }
      for ($directoryIndex = $plainDirectories.Count - 1; $directoryIndex -ge 0; $directoryIndex--) {
        $directoryPath = $plainDirectories[$directoryIndex]
        if (([IO.File]::GetAttributes($directoryPath) -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
          throw 'The runtime rehearsal directory changed to a reparse point before cleanup.'
        }
        ([IO.DirectoryInfo]::new($directoryPath)).Delete()
      }
    }
    if (Test-Path -LiteralPath $resolvedRuntimeRoot) { throw 'The owned prebuilt runtime rehearsal evidence remains after cleanup.' }
  }
}

try {
  if (-not $OrchestrationOnly) {
    if (-not $AcceptanceNativeOnly) {
      $pathChainStart = New-QvProcessStartInfo -FilePath $pwsh -WorkingDirectory $repoRoot `
        -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', (Join-Path $PSScriptRoot 'fixed-local-path-chain.test.ps1'))
      $pathChainCapture = Invoke-QvBoundedProcess -Name 'fixedPathChainSelfTest' -StartInfo $pathChainStart `
        -TimeoutMilliseconds 60000 -MaximumStdoutBytes 1048576 -MaximumStderrBytes 1048576
      if ($utf8.GetString($pathChainCapture.stdout) -notmatch '(?m)^Fixed local path-chain focused tests PASS \(19 cases; optional reference semantics matched\)\.\r?$') {
        throw 'The path-chain self-test lacks its exact nineteen-case PASS marker.'
      }
      $fixedPathChainProof = $true
      $custodyVerificationStart = New-QvProcessStartInfo -FilePath $pwsh -WorkingDirectory $repoRoot `
        -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', (Join-Path $PSScriptRoot 'custody-verification.test.ps1'))
      $custodyVerificationCapture = Invoke-QvBoundedProcess -Name 'custodyVerificationSelfTest' -StartInfo $custodyVerificationStart `
        -TimeoutMilliseconds 60000 -MaximumStdoutBytes 1048576 -MaximumStderrBytes 1048576
      if ($utf8.GetString($custodyVerificationCapture.stdout) -notmatch '(?m)^Custody verification focused tests PASS \(4 cases; locks/watchers and default callers preserved\)\.\r?$') {
        throw 'The custody-verification self-test lacks its exact four-case PASS marker.'
      }
      $custodyVerificationProof = $true
    }
    $acceptanceNativeProof = Invoke-RehearsalAcceptanceNative -OwnedRoot $taskRoot -ProductRoot $repoRoot
    if ($AcceptanceNativeOnly) {
      Write-Output 'PASS: actual acceptance runner native path compiled and ran pinned BLAKE3/C and resolved Perl/nmake; two tests passed.'
      return
    }
    $runtimeLifecycleTest = Join-Path $PSScriptRoot 'measure-runtime-shutdown.test.ps1'
    if (-not (Test-Path -LiteralPath $runtimeLifecycleTest -PathType Leaf)) {
      throw 'The real runtime lifecycle self-test is missing; this cannot be a complete rehearsal.'
    }
    $lifecycleStart = New-QvProcessStartInfo -FilePath $pwsh -WorkingDirectory $repoRoot `
      -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $runtimeLifecycleTest)
    $lifecycleCapture = Invoke-QvBoundedProcess -Name 'runtimeLifecycleSelfTest' -StartInfo $lifecycleStart `
      -TimeoutMilliseconds 60000 -MaximumStdoutBytes 1048576 -MaximumStderrBytes 1048576
    if ($utf8.GetString($lifecycleCapture.stdout) -notmatch '(?m)^Runtime shutdown focused tests PASS \(9 cases; performance defaults unchanged\)\.\r?$') {
      throw 'The runtime lifecycle self-test lacks its exact nine-case PASS marker.'
    }
    $runtimeLifecycleProof = $true
    if ($hasRuntimeProofInput) {
      $prebuiltRuntimeProof = Invoke-RehearsalRuntimePrebuilt -ProductRoot $repoRoot -SourceExecutable $RuntimeExecutableProof `
        -ExecutableSha256 $ExpectedRuntimeExecutableSha256 -FrontendSha256 $ExpectedRuntimeFrontendSha256
    }
    if ([string]::IsNullOrWhiteSpace($WebView2InstallerPath) -or -not [IO.Path]::IsPathFullyQualified($WebView2InstallerPath)) {
      throw 'The full rehearsal requires the explicit pinned WebView2 installer path.'
    }
    $bindingTest = Join-Path $PSScriptRoot 'child-build-environment.test.ps1'
    if (-not (Test-Path -LiteralPath $bindingTest -PathType Leaf)) {
      throw 'The real child-build-environment proof is missing; this cannot be a complete pre-campaign rehearsal.'
    }
    $bindingStart = New-QvProcessStartInfo -FilePath $pwsh -WorkingDirectory $repoRoot `
      -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $bindingTest, '-PreflightBoundary', '-WebView2InstallerPath', $WebView2InstallerPath)
    $bindingResult = Invoke-QvBoundedProcess -Name 'rehearsalRealChildBinding' -StartInfo $bindingStart `
      -TimeoutMilliseconds 180000 -MaximumStdoutBytes 1048576 -MaximumStderrBytes 1048576
    $bindingText = $utf8.GetString($bindingResult.stdout)
    if ($bindingText -notmatch '(?m)^PASS:') { throw 'The real child-binding proof lacks its explicit PASS marker.' }
    if (-not $bindingText.Contains('; actual bound JavaScript toolchain and deep Local/Connector preflights through the real QA launch boundary')) {
      throw 'The real child proof did not attest its deep Local/Connector preflights through the canonical QA launcher.'
    }
    $bindingProof = $true
    $qaRunnerDeepPreflightProof = $true
  }

  foreach ($directory in @($fixtureSource, $fixtureAdvisory, (Join-Path $taskRoot 'rustup-home'))) {
    [void][IO.Directory]::CreateDirectory($directory)
  }
  $fixtureInput = Join-Path $taskRoot 'fixture-tool-input.bin'
  $fixtureWebview = Join-Path $taskRoot 'fixture-webview.bin'
  Write-RehearsalFile $fixtureInput 'Synthetic runtime input. Never a product tool or release proof.'
  Write-RehearsalFile $fixtureWebview 'Synthetic WebView input. Never an installer.'
  Write-RehearsalFile (Join-Path $fixtureSource '.local\tools\cargo-audit\bin\cargo-audit.exe') 'Synthetic audit input. Never executable.'
  $fixtureHash = (Get-FileHash -LiteralPath $fixtureInput -Algorithm SHA256).Hash.ToLowerInvariant()
  $config = [ordered]@{
    source = $fixtureSource; cargoHome = $fixtureCargo; rustupHome = (Join-Path $taskRoot 'rustup-home')
    pwsh = $pwsh; git = $git; input = $fixtureInput; events = $eventsPath
    fixtureSha256 = $fixtureHash; buildProperties = $buildProperties
  }
  Write-RehearsalFile $configPath ($config | ConvertTo-Json -Depth 4 -Compress)
  $configLiteral = "'" + $configPath.Replace("'", "''") + "'"

  # Only expensive backends are replaced. These replacements cannot run in a
  # product checkout: they exist solely in the new synthetic Git source.
  $backends = @'
Set-StrictMode -Version Latest
$script:RehearsalConfig = Get-Content -LiteralPath __CONFIG__ -Raw | ConvertFrom-Json
$script:RehearsalOriginalStartInfo = (Get-Command New-QvProcessStartInfo -CommandType Function).ScriptBlock
$script:RehearsalOriginalReceiptOpen = (Get-Command Open-QvReceiptCommitCustody -CommandType Function).ScriptBlock
$script:RehearsalOriginalBoundedProcess = (Get-Command Invoke-QvBoundedProcess -CommandType Function).ScriptBlock
$script:RehearsalOriginalSourceAssert = (Get-Command Assert-CodeHangarReleaseSourceSnapshotState -CommandType Function).ScriptBlock
$script:RehearsalOriginalConvert = (Get-Command Convert-QvArchiveSnapshotToDetachedWorktree -CommandType Function).ScriptBlock
function Add-RehearsalEvent { param([string]$Name) [IO.File]::AppendAllText($script:RehearsalConfig.events, $Name + "`n", [Text.UTF8Encoding]::new($false)) }
function Open-QvReceiptCommitCustody {
  param([string]$EvidenceDir,[string]$PendingPath,[string]$ExpectedSourceHead,[string]$ExpectedSourceTree)
  try{return & $script:RehearsalOriginalReceiptOpen @PSBoundParameters}
  catch{[IO.File]::WriteAllText(($script:RehearsalConfig.events+'.failure'),$_.Exception.Message,[Text.UTF8Encoding]::new($false));throw}
}
function Invoke-QvBoundedProcess {
  param([string]$Name,[Diagnostics.ProcessStartInfo]$StartInfo,[int]$TimeoutMilliseconds,[int]$MaximumStdoutBytes,[int]$MaximumStderrBytes,[int]$ExpectedExitCode=0)
  try{return & $script:RehearsalOriginalBoundedProcess @PSBoundParameters}
  catch{
    $failure=Get-QvProcessFailureData -ErrorRecord $_
    if($null-ne $failure){[IO.File]::WriteAllText(($script:RehearsalConfig.events+'.failure'),('fixed-exit='+$failure.exitCode+';stdout='+$failure.stdoutLength+';stderr='+$failure.stderrLength),[Text.UTF8Encoding]::new($false))}
    throw
  }
}
function Assert-CodeHangarReleaseSourceSnapshotState {
  param($Snapshot,[string]$Label,[switch]$SkipDependencyRehash)
  try{return & $script:RehearsalOriginalSourceAssert @PSBoundParameters}
  catch{[IO.File]::WriteAllText(($script:RehearsalConfig.events+'.failure'),$_.Exception.Message,[Text.UTF8Encoding]::new($false));throw}
}
function Convert-QvArchiveSnapshotToDetachedWorktree {
  param($Snapshot,[string]$OriginRoot,[string]$GitExecutable,[string]$ExpectedTree,[string]$Label)
  $converted=& $script:RehearsalOriginalConvert @PSBoundParameters
  $markerEntry=@($converted.GitMarkerCustody.Entries)[0]
  $writeRefused=$false
  try{[IO.File]::AppendAllText($markerEntry.Path,'synthetic-tamper')}catch [IO.IOException]{$writeRefused=$true}
  if(-not $writeRefused){throw 'The actual converted Git marker was writable during its held custody.'}
  $originalPath=$markerEntry.Path;$pathRefused=$false
  try{
    $markerEntry.Path=Join-Path $converted.RunRoot 'unexpected-git-marker'
    try{[void](Assert-CodeHangarReleaseSourceSnapshotState -Snapshot $converted -Label 'Synthetic marker path regression')}catch{$pathRefused=$true}
  }finally{$markerEntry.Path=$originalPath}
  if(-not $pathRefused){throw 'The actual snapshot validator accepted a replaced marker path binding.'}
  [void](Assert-CodeHangarReleaseSourceSnapshotState -Snapshot $converted -Label 'The restored real marker binding')
  Add-RehearsalEvent 'marker-regression-passed'
  return $converted
}
function Get-CodeHangarReleaseToolchain {
  param([string]$RepoRoot)
  $cfg = $script:RehearsalConfig
  return [pscustomobject]@{
    Cargo=$cfg.pwsh; Rustc=$cfg.pwsh; Node=$cfg.pwsh; NpmCli=$cfg.input; Git=$cfg.git; Perl=$cfg.pwsh
    CargoHome=$cfg.cargoHome; SourceCargoHome=$cfg.cargoHome; RustupHome=$cfg.rustupHome
    Evidence=[pscustomobject]@{ contract_sha256=$cfg.fixtureSha256 }
  }
}
function Open-CodeHangarReleaseToolchainCustody {
  param([string]$RepoRoot,[switch]$DeferFullVerification)
  if($InternalExactCampaign-and -not $DeferFullVerification){throw 'The canonical child did not defer duplicate constructor verification.'}
  Add-RehearsalEvent 'toolchain-open'
  $cfg=$script:RehearsalConfig
  $exact=Open-CodeHangarExactFileCustody -Files @(
    [pscustomobject]@{Name='pwsh';Path=$cfg.pwsh;Label='Rehearsal PowerShell'},
    [pscustomobject]@{Name='git';Path=$cfg.git;Label='Rehearsal Git'},
    [pscustomobject]@{Name='fixture';Path=$cfg.input;Label='Rehearsal finite runtime input'}
  ) -Schema 'codehangar/rehearsal-tool-inputs/1' -Label 'The synthetic rehearsal tools'
  return [pscustomobject]@{
    Pwsh=$cfg.pwsh; Git=$cfg.git; NpmCli=$cfg.input; ExactFiles=$exact
    RuntimeClosure=[pscustomobject]@{Count=1;ContractSha256=$cfg.fixtureSha256;NpmFileCount=1;NpmContractSha256=$cfg.fixtureSha256}
  }
}
function Assert-CodeHangarReleaseToolchainCustodyState {
  param($Custody,$Toolchain,[string]$Label,[switch]$SkipRuntimeClosureRehash)
  return Assert-CodeHangarExactFileCustodyState -Custody $Custody.ExactFiles -Label $Label
}
function Close-CodeHangarReleaseToolchainCustody { param($Custody) if($null-ne $Custody){Close-CodeHangarExactFileCustody -Custody $Custody.ExactFiles;Add-RehearsalEvent 'toolchain-close'} }
function Initialize-CodeHangarOfflinePackagingEnvironment { param([string]$RepoRoot) $env:CARGO_TARGET_DIR=Join-Path $RepoRoot 'target';$env:CARGO_NET_OFFLINE='true';$env:npm_config_offline='true';return $env:CARGO_TARGET_DIR }
function Initialize-CodeHangarReleaseSourceDependencies {
  param($Snapshot,$Toolchain,$ToolchainCustody,[switch]$DeferFullVerification)
  if(-not $DeferFullVerification){throw 'The canonical child did not defer duplicate dependency verification.'}
  Add-RehearsalEvent 'dependency-materialization'
  $npmRoot=Join-Path $Snapshot.RunRoot 'npm-config';[void][IO.Directory]::CreateDirectory($npmRoot)
  foreach($name in @('user.npmrc','global.npmrc')){[IO.File]::WriteAllText((Join-Path $npmRoot $name),"# Code Hangar isolated release configuration`n",[Text.UTF8Encoding]::new($false))}
  $Snapshot.NpmUserConfig=Join-Path $npmRoot 'user.npmrc';$Snapshot.NpmGlobalConfig=Join-Path $npmRoot 'global.npmrc'
  [void][IO.Directory]::CreateDirectory((Join-Path $Snapshot.RepoRoot 'node_modules'))
  $deepCleanupDirectory=Join-Path $Snapshot.RepoRoot ('node_modules\cleanup-long-path-fixture\'+('a'*80)+'\'+('b'*80)+'\'+('c'*80))
  [void][IO.Directory]::CreateDirectory($deepCleanupDirectory)
  $deepCleanupFile=Join-Path $deepCleanupDirectory 'fixture.txt'
  if($deepCleanupFile.Length-le 260){throw 'The rehearsal cleanup fixture did not exceed the Windows legacy path limit.'}
  [IO.File]::WriteAllText($deepCleanupFile,'Synthetic ignored long-path cleanup fixture.',[Text.UTF8Encoding]::new($false))
  Add-RehearsalEvent 'long-path-cleanup-fixture'
}
function Initialize-CodeHangarReleaseBuildInputCustody {
  param($Snapshot,$Toolchain,$ToolchainCustody,[switch]$DeferFullVerification)
  if(-not $DeferFullVerification){throw 'The canonical child did not defer duplicate build-input verification.'}
  Add-RehearsalEvent 'build-input-open'
  $cfg=$script:RehearsalConfig;$body=[ordered]@{}
  foreach($name in $cfg.buildProperties){
    if($name-ceq 'contract_sha256'){continue}
    $body[$name]=switch($name){
      'schema' {'codehangar/release-build-inputs/3'}
      'cargo_home_mode' {'isolated-lockfile-materialized'}
      'cargo_config_state' {'absent-continuously-watched'}
      'target_mode' {'fresh-random-source-snapshot'}
      'windows_sdk_version' {'10.0.0.0'}
      default {if($name-like '*_file_count'){[long]1}else{$cfg.fixtureSha256}}
    }
  }
  $body.contract_sha256=Get-StringSha256 -Value ($body|ConvertTo-Json -Compress)
  [void](Assert-CodeHangarBuildInputEvidence -Evidence ([pscustomobject]$body) -Label 'Synthetic rehearsal schema fixture')
  $context=[pscustomobject]@{
    Rehearsal=$true;Closed=$false;Evidence=[pscustomobject]$body;Toolchain=$Toolchain;ToolchainCustody=$ToolchainCustody
    SourceCargoHome=$cfg.cargoHome;IsolatedCargoHome=$cfg.cargoHome;ChildEnvironmentContract=$null
    BoundEnvironment=[Collections.Generic.Dictionary[string,string]]::new([StringComparer]::OrdinalIgnoreCase)
  }
  $script:CodeHangarReleaseBuildInputCustody=$context
  return $context
}
function Get-CodeHangarBuildInputEvidence {param($Custody) return $Custody.Evidence}
function Assert-CodeHangarReleaseBuildInputCustodyState {
  param($Custody,[string]$Label)
  Add-RehearsalEvent 'build-input-verification'
  if(-not $Custody.Rehearsal-or $Custody.Closed-or $script:CodeHangarReleaseBuildInputCustody-ne $Custody){throw 'The rehearsal finite input view is no longer active.'}
  if($null-ne $Custody.ChildEnvironmentContract){
    if((Get-LockedStreamSha256 -Stream $Custody.ChildEnvironmentContract.Stream).ToLowerInvariant()-cne $Custody.ChildEnvironmentContract.Sha256){throw 'The parent-held rehearsal child contract changed.'}
  }
  return Assert-CodeHangarBuildInputEvidence -Evidence $Custody.Evidence -Label $Label
}
function Close-CodeHangarReleaseBuildInputCustody {
  param($Custody)
  if($null-eq $Custody){return}
  if($null-ne $Custody.ChildEnvironmentContract){
    $contract=$Custody.ChildEnvironmentContract;$contract.Stream.Dispose();[IO.File]::Delete($contract.Path)
    foreach($entry in $contract.Prior.GetEnumerator()){[Environment]::SetEnvironmentVariable($entry.Key,$entry.Value,'Process')}
  }
  $Custody.Closed=$true;$script:CodeHangarReleaseBuildInputCustody=$null;Add-RehearsalEvent 'build-input-close'
}
function New-QvProcessStartInfo {
  param([string]$FilePath,[string[]]$Arguments,[string]$WorkingDirectory)
  $mode=$null
  if($Arguments -contains '-InternalExactCampaign'){Add-RehearsalEvent 'bootstrap-child';return & $script:RehearsalOriginalStartInfo -FilePath $FilePath -Arguments $Arguments -WorkingDirectory $WorkingDirectory}
  if($Arguments -contains 'scripts\package-local.ps1' -and $Arguments -contains '-PreflightOnly'){$mode='preflight'}
  elseif($Arguments -contains 'scripts\local-ci.ps1' -and $Arguments -contains '-Measure'){$mode='measure'}
  elseif($Arguments -contains 'scripts\local-ci.ps1' -and $Arguments -contains '-PerfGate' -and $Arguments -contains '-PerfRequireCurrentSource'){$mode='perf'}
  elseif($Arguments -contains 'build:connector'){$mode='connector'}
  elseif($Arguments -contains 'audit' -and $Arguments -contains '--no-fetch'){$mode='cargo-audit'}
  elseif($Arguments -contains 'audit' -and $Arguments -contains '--offline'){$mode='npm-audit'}
  else{throw 'The production runner requested an unexpected expensive command; rehearsal must be updated explicitly.'}
  Add-RehearsalEvent $mode
  return & $script:RehearsalOriginalStartInfo -FilePath $script:RehearsalConfig.pwsh -WorkingDirectory $WorkingDirectory -Arguments @(
    '-NoLogo','-NoProfile','-NonInteractive','-File',(Join-Path $PSScriptRoot 'rehearsal-worker.ps1'),
    '-Mode',$mode,'-SourceHead',$InternalSourceCommit,'-SourceTree',$InternalSourceTree,'-AdvisoryHead',$InternalAdvisoryCommit
  )
}
'@
  $backends = $backends.Replace('__CONFIG__', $configLiteral)
  $worker = @'
param([ValidateSet('preflight','measure','perf','connector','npm-audit','cargo-audit')][string]$Mode,[string]$SourceHead,[string]$SourceTree,[string]$AdvisoryHead)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
$hash='ab'*32
switch($Mode){
  'preflight' {'Local packaging preflight passed. No build or packaging command was run.'}
  'measure' {"Connector packaging preflight passed. No build or packaging command was run.";"Perf baseline written to .local/perf-baseline.json with SHA-256 $hash for source $SourceHead / tree $SourceTree (2 steps, 300 ms total).";'Local CI passed.'}
  'perf' {"Connector packaging preflight passed. No build or packaging command was run.";"Perf gate passed against baseline SHA-256 $hash, source $SourceHead / tree ${SourceTree}: no step exceeded both 2x and +5000 ms; total 250 ms vs baseline 300 ms (limit 450 ms).";'Local CI passed.'}
  'connector' {'Connector frontend capability check passed (1 text assets).'}
  'npm-audit' {'{"auditReportVersion":2,"vulnerabilities":{},"metadata":{"vulnerabilities":{"info":0,"low":0,"moderate":0,"high":0,"critical":0,"total":0}}}'}
  'cargo-audit' {'{"database":{"last-commit":"'+$AdvisoryHead+'"},"vulnerabilities":{"found":false,"count":0,"list":[]}}'}
}
'@
  foreach ($name in @('packaging-common.ps1', 'packaging-intelligence.ps1', 'release-git.ps1')) {
    $destination = Join-Path $fixtureSource "scripts\$name"
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($destination))
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot $name) -Destination $destination
  }
  $injection = "`n. (Join-Path `$PSScriptRoot 'rehearsal-backends.ps1')`n"
  $syntheticRunner = $runnerText.Insert($imports[0].Extent.EndOffset, $injection)
  Write-RehearsalFile (Join-Path $fixtureSource 'scripts\run-qa-validation.ps1') $syntheticRunner
  Write-RehearsalFile (Join-Path $fixtureSource 'scripts\rehearsal-backends.ps1') $backends
  Write-RehearsalFile (Join-Path $fixtureSource 'scripts\rehearsal-worker.ps1') $worker
  Write-RehearsalFile (Join-Path $fixtureSource '.gitignore') ".local/`nnode_modules/`ntarget/`napps/desktop/dist/`n"
  Write-RehearsalFile (Join-Path $fixtureSource 'package-lock.json') '{"name":"synthetic-qa-rehearsal","lockfileVersion":3,"packages":{}}'
  Write-RehearsalFile (Join-Path $fixtureSource 'Cargo.lock') "# Synthetic rehearsal only`nversion = 4`n"
  Write-RehearsalFile (Join-Path $fixtureAdvisory 'fixture.toml') '# Synthetic advisory fixture only'
  foreach ($root in @($fixtureSource, $fixtureAdvisory)) {
    Invoke-RehearsalGit $root @('init', '--initial-branch=rehearsal')
    Invoke-RehearsalGit $root @('add', '--all')
    Invoke-RehearsalGit $root @('-c', 'user.name=Code Hangar QA fixture', '-c', 'user.email=fixture@example.invalid', 'commit', '-m', 'Disposable synthetic runner rehearsal')
  }
  $evidencePath = Join-Path $taskRoot 'synthetic-evidence'
  $start = New-QvProcessStartInfo -FilePath $pwsh -WorkingDirectory $fixtureSource -Arguments @(
    '-NoLogo', '-NoProfile', '-NonInteractive', '-File', (Join-Path $fixtureSource 'scripts\run-qa-validation.ps1'),
    '-EvidenceDir', $evidencePath, '-WebView2InstallerPath', $fixtureWebview
  )
  try {
    $result = Invoke-QvBoundedProcess -Name 'syntheticCompleteRunnerRehearsal' -StartInfo $start `
      -TimeoutMilliseconds 180000 -MaximumStdoutBytes 1048576 -MaximumStderrBytes 1048576
  } catch {
    if (Test-Path -LiteralPath $eventsPath) {
      $fixedEvents = @([IO.File]::ReadAllLines($eventsPath) | Where-Object { $_ -cmatch '^[a-z][a-z-]{0,63}$' })
      Write-Output ('Rehearsal backend sequence before failure: ' + ($fixedEvents -join ', '))
    }
    throw
  }
  $errorText = $utf8.GetString($result.stderr)
  $fixedStage = [regex]::Match($errorText, "QA validation failed at fixed stage '[a-z_]+'")
  if ($fixedStage.Success) {
    if (Test-Path -LiteralPath ($eventsPath + '.failure')) { Write-Output ([IO.File]::ReadAllText($eventsPath + '.failure')) }
    throw $fixedStage.Value
  }
  $outputText = $utf8.GetString($result.stdout).Trim()
  $runReport = $outputText | ConvertFrom-Json
  if ($runReport.schema -cne 'codehangar/qa-validation-run/2' -or $runReport.sourceHead -ceq ((& $git -C $repoRoot rev-parse HEAD).Trim())) {
    throw 'The synthetic runner result is missing or incorrectly claims the product source.'
  }
  $receiptPath = Join-Path $evidencePath 'validation-receipt.json'
  if ((Get-FileHash -LiteralPath $receiptPath -Algorithm SHA256).Hash.ToLowerInvariant() -cne $runReport.receiptSha256) {
    throw 'The actual runner published a receipt hash that differs from its final file.'
  }
  $receipt = Get-Content -LiteralPath $receiptPath -Raw | ConvertFrom-Json
  if ($receipt.schema -cne 'codehangar/qa-validation-receipt/3' -or -not $receipt.companion_bindings.sourceWorktreeRemovedBeforeReceiptPublication) {
    throw 'The actual runner did not complete receipt publication after snapshot cleanup.'
  }
  $receiptVerified = $true
  $events = @([IO.File]::ReadAllLines($eventsPath))
  $expectedModes = @('bootstrap-child', 'dependency-materialization', 'build-input-open', 'preflight', 'measure', 'perf', 'connector', 'npm-audit', 'cargo-audit', 'build-input-close')
  $previous = -1
  foreach ($mode in $expectedModes) {
    $index = [Array]::IndexOf($events, $mode)
    if ($index -le $previous) { throw 'The actual production runner skipped or reordered a rehearsal stage.' }
    $previous = $index
  }
  if (@($events | Where-Object { $_ -ceq 'toolchain-open' }).Count -ne 2 -or
      @($events | Where-Object { $_ -ceq 'toolchain-close' }).Count -ne 2) {
    throw 'The actual bootstrap/child did not close both finite toolchain custody scopes.'
  }
  if (@($events | Where-Object { $_ -ceq 'marker-regression-passed' }).Count -ne 2) {
    throw 'The actual source and advisory marker custody regression checks did not both execute.'
  }
  if (@($events | Where-Object { $_ -ceq 'long-path-cleanup-fixture' }).Count -ne 1) {
    throw 'The actual runner teardown did not exercise the ignored long-path fixture.'
  }
  $verificationIndices = @(for ($eventIndex = 0; $eventIndex -lt $events.Count; $eventIndex++) {
    if ($events[$eventIndex] -ceq 'build-input-verification') { $eventIndex }
  })
  if ($verificationIndices.Count -ne 2 -or
      $verificationIndices[0] -ge [Array]::IndexOf($events, 'preflight') -or
      $verificationIndices[0] -le [Array]::IndexOf($events, 'build-input-open') -or
      $verificationIndices[1] -le [Array]::IndexOf($events, 'cargo-audit') -or
      $verificationIndices[1] -ge [Array]::IndexOf($events, 'build-input-close')) {
    throw 'The actual campaign did not retain exactly one complete custody verification at its start and end.'
  }
} finally {
  if ($null -ne $result) {
    [Array]::Clear($result.stdout, 0, $result.stdout.Length)
    [Array]::Clear($result.stderr, 0, $result.stderr.Length)
  }
  # Verify the exact absolute disposable target in one shell before deletion.
  $resolvedTaskRoot = [IO.Path]::GetFullPath($taskRoot)
  $expectedParent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\')
  if (-not [string]::Equals([IO.Path]::GetDirectoryName($resolvedTaskRoot), $expectedParent, [StringComparison]::OrdinalIgnoreCase) -or
      [IO.Path]::GetFileName($resolvedTaskRoot) -cnotmatch '^codehangar-qa-rehearsal-[0-9a-f]{32}$') {
    throw 'The rehearsal refused an unsafe cleanup target.'
  }
  if (Test-Path -LiteralPath $resolvedTaskRoot) {
    Remove-Item -LiteralPath $resolvedTaskRoot -Recurse -Force
  }
  $cleanupVerified = -not (Test-Path -LiteralPath $resolvedTaskRoot)
  $clock.Stop()
}

if (-not $receiptVerified -or -not $cleanupVerified) { throw 'The rehearsal did not complete its publication and cleanup checks.' }
if ([string]::IsNullOrWhiteSpace($ReportPath)) {
  $reportRoot = Join-Path $repoRoot '.local\qa-rehearsal'
  [void][IO.Directory]::CreateDirectory($reportRoot)
  $ReportPath = Join-Path $reportRoot ('rehearsal-' + [guid]::NewGuid().ToString('N') + '.json')
}
if (-not [IO.Path]::IsPathFullyQualified($ReportPath) -or (Test-Path -LiteralPath $ReportPath)) {
  throw 'The rehearsal report requires a new absolute file path.'
}
Assert-FixedLocalPathChain -Path ([IO.Path]::GetDirectoryName($ReportPath)) -Label 'The rehearsal report parent' -RequireExisting
$report = [ordered]@{
  schema = 'codehangar/qa-runner-rehearsal/1'
  status = if ($bindingProof) { 'PASS' } else { 'ORCHESTRATION_ONLY' }
  runnerSha256 = (Get-FileHash -LiteralPath $runnerPath -Algorithm SHA256).Hash.ToLowerInvariant()
  packagingSha256 = (Get-FileHash -LiteralPath $packagingPath -Algorithm SHA256).Hash.ToLowerInvariant()
  realChildBindingProof = $bindingProof
  realPackagingPreflightProof = $bindingProof
  realQaRunnerDeepPreflightProof = $qaRunnerDeepPreflightProof
  realAcceptanceNativeProof = $acceptanceNativeProof
  runtimeLifecycleSelfTest = $runtimeLifecycleProof
  fixedPathChainSelfTest = $fixedPathChainProof
  custodyVerificationSelfTest = $custodyVerificationProof
  prebuiltRuntimeRunnerProof = $prebuiltRuntimeProof
  actualRunnerOrchestration = $true
  actualRunnerCustodyVerificationCount = $verificationIndices.Count
  actualHeldGitMarkerRegressions = $true
  actualLongPathWorktreeCleanup = $true
  syntheticReceiptDeleted = $cleanupVerified
  elapsedMs = [long]$clock.ElapsedMilliseconds
  stages = $expectedModes
  limits = @('Synthetic build, audit and large custody backends; no product build or vulnerability conclusion.',
    'Real Git snapshots, source custody, bounded child processes, evidence parsing, receipt publication and cleanup.',
    'Separate rehearsal schema. This report cannot replace canonical QA validation or release acceptance.')
}
$reportBytes = $utf8.GetBytes(($report | ConvertTo-Json -Depth 4))
$reportStream = Open-QvNewFileStream -Path $ReportPath
try { $reportStream.Write($reportBytes, 0, $reportBytes.Length); $reportStream.Flush($true) }
finally { $reportStream.Dispose() }
if ($bindingProof) { Write-Output "PASS: complete minimal QA runner rehearsal; report $ReportPath" }
else { Write-Output "ORCHESTRATION_ONLY: real child binding was not tested; report $ReportPath" }
