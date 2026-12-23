param(
  [Parameter(Mandatory = $true)]
  [switch]$SelfTest
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not $SelfTest) { throw 'This script only supports -SelfTest.' }

$runnerResult = @(. (Join-Path $PSScriptRoot 'run-qa-validation.ps1') -SelfTest)
. (Join-Path $PSScriptRoot 'release-git.ps1')

if ($null -eq (Get-Command Get-StringSha256 -CommandType Function -ErrorAction SilentlyContinue)) {
  function Get-StringSha256 {
    param([Parameter(Mandatory = $true)][string]$Value)
    $bytes = [Text.UTF8Encoding]::new($false).GetBytes($Value)
    return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
  }
}
if ($null -eq (Get-Command Assert-FixedLocalPathChain -CommandType Function -ErrorAction SilentlyContinue)) {
  function Assert-FixedLocalPathChain {
    param(
      [Parameter(Mandatory = $true)][string]$Path,
      [Parameter(Mandatory = $true)][string]$Label,
      [switch]$RequireExisting
    )
    $full = [IO.Path]::GetFullPath($Path)
    if (-not [IO.Path]::IsPathFullyQualified($full) -or
        ($RequireExisting -and -not (Test-Path -LiteralPath $full))) {
      throw "$Label is not one existing absolute fixture path."
    }
  }
}

function Invoke-FixtureGit {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$GitExecutable,
    [Parameter(Mandatory = $true)][string[]]$Arguments
  )
  $result = Invoke-CodeHangarGit -RepoRoot $RepoRoot -GitExecutable $GitExecutable -Arguments $Arguments
  if ($result.ExitCode -ne 0) {
    throw "Fixture Git failed: $($result.Stderr.Trim())"
  }
  return $result
}

function Get-FixtureEntries {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [string[]]$OnlyPaths
  )
  $rootFull = [IO.Path]::GetFullPath($Root)
  $paths = if ($PSBoundParameters.ContainsKey('OnlyPaths')) {
    @($OnlyPaths)
  } else {
    @(Get-ChildItem -LiteralPath $rootFull -Recurse -Force -File | ForEach-Object {
        [IO.Path]::GetRelativePath($rootFull, $_.FullName).Replace('\', '/')
      })
  }
  $entries = [Collections.Generic.List[object]]::new()
  foreach ($relative in @($paths | Sort-Object)) {
    $path = Join-Path $rootFull $relative.Replace('/', '\')
    $item = Get-Item -LiteralPath $path -Force
    $sha = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
    $entries.Add([pscustomobject]@{
        RelativePath = $relative
        Length = [long]$item.Length
        Sha256 = $sha
      })
  }
  return @($entries)
}

function Assert-FixtureRejected {
  param(
    [Parameter(Mandatory = $true)][scriptblock]$Action,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $rejected = $false
  try { & $Action } catch { $rejected = $true }
  if (-not $rejected) { throw "$Label was accepted." }
}

$tempParent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd([IO.Path]::DirectorySeparatorChar)
$runRoot = Join-Path $tempParent ('codehangar-qa-source-custody-selftest-' + [guid]::NewGuid().ToString('N'))
$origin = Join-Path $runRoot 'origin'
$archiveRoot = Join-Path $runRoot 'archive'
$fullRoot = Join-Path $runRoot 'full'
$archivePath = Join-Path $runRoot 'source.zip'
[void][IO.Directory]::CreateDirectory($origin)
[void][IO.Directory]::CreateDirectory($archiveRoot)
[void][IO.Directory]::CreateDirectory($fullRoot)

try {
  $gitPath = [IO.Path]::GetFullPath((Get-Command git.exe -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source)
  $initStart = New-QvProcessStartInfo -FilePath $gitPath -Arguments @('init', '--initial-branch=main', '--quiet', $origin) -WorkingDirectory $runRoot
  $init = Invoke-QvBoundedProcess -Name 'qaSourceCustodyGitInit' -StartInfo $initStart -TimeoutMilliseconds 30000 -MaximumStdoutBytes 1048576 -MaximumStderrBytes 1048576
  if ($init.exitCode -ne 0) { throw 'The source-custody fixture repository could not be initialized.' }
  # Inside the canonical campaign TEMP is nested twice, so object paths in this fixture pass
  # Windows' 260-character limit; the repository-local setting covers every later Git call.
  [void](Invoke-FixtureGit -RepoRoot $origin -GitExecutable $gitPath -Arguments @('config', 'core.longpaths', 'true'))

  $committedText = [ordered]@{
    '.gitattributes' = 'omitted.txt export-ignore' + [char]10 + 'substituted.txt export-subst' + [char]10
    'normal.txt' = 'committed-normal' + [char]10
    'skipped.txt' = 'committed-skipped' + [char]10
    'index-only.txt' = 'committed-index' + [char]10
    'omitted.txt' = 'committed-omitted' + [char]10
    'substituted.txt' = '$Format:%H$' + [char]10
  }
  foreach ($relative in $committedText.Keys) {
    [IO.File]::WriteAllText((Join-Path $origin $relative), [string]$committedText[$relative], [Text.UTF8Encoding]::new($false))
    [IO.File]::WriteAllText((Join-Path $fullRoot $relative), [string]$committedText[$relative], [Text.UTF8Encoding]::new($false))
  }
  [void](Invoke-FixtureGit -RepoRoot $origin -GitExecutable $gitPath -Arguments @('add', '--', '.'))
  [void](Invoke-FixtureGit -RepoRoot $origin -GitExecutable $gitPath -Arguments @(
      '-c', 'user.name=Code Hangar Fixture', '-c', 'user.email=fixture@example.invalid',
      'commit', '--quiet', '-m', 'fixture'
    ))
  $commit = (Invoke-FixtureGit -RepoRoot $origin -GitExecutable $gitPath -Arguments @(
      'rev-parse', '--verify', 'HEAD^{commit}'
    )).Stdout.Trim()
  $cleanState = Get-QvSourceState -RepoRoot $origin -GitExecutable $gitPath -Label 'Clean fixture source'
  if ($cleanState.head -cne $commit -or $cleanState.branch -cne 'main') {
    throw 'The clean source-state fixture did not retain its exact commit and attached branch.'
  }

  $untrackedPath = Join-Path $origin 'untracked.txt'
  [IO.File]::WriteAllText($untrackedPath, 'untracked' + [char]10, [Text.UTF8Encoding]::new($false))
  Assert-FixtureRejected -Label 'A source origin with an untracked file' -Action {
    [void](Get-QvSourceState -RepoRoot $origin -GitExecutable $gitPath -Label 'Untracked fixture source')
  }
  [IO.File]::Delete($untrackedPath)

  $normalPath = Join-Path $origin 'normal.txt'
  [IO.File]::WriteAllText($normalPath, 'ordinary-dirty-change' + [char]10, [Text.UTF8Encoding]::new($false))
  Assert-FixtureRejected -Label 'A source origin with a tracked modification' -Action {
    [void](Get-QvSourceState -RepoRoot $origin -GitExecutable $gitPath -Label 'Dirty fixture source')
  }
  [IO.File]::WriteAllText($normalPath, [string]$committedText['normal.txt'], [Text.UTF8Encoding]::new($false))
  [void](Get-QvSourceState -RepoRoot $origin -GitExecutable $gitPath -Label 'Restored fixture source')

  $blobInventory = Get-QvCommitBlobInventory -RepoRoot $origin -GitExecutable $gitPath -Commit $commit -Label 'Fixture source'
  $fullEntries = @(Get-FixtureEntries -Root $fullRoot)
  $accepted = Get-QvSnapshotInventoryFromEntries -RepoRoot $fullRoot -Entries $fullEntries -BlobInventory $blobInventory -Label 'Fixture full commit'
  if ($accepted.count -ne $blobInventory.count -or
      $accepted.commitBlobInventorySha256 -cne $blobInventory.commitBlobInventorySha256) {
    throw 'The exact committed fixture did not retain its blob inventory.'
  }

  [void](Invoke-FixtureGit -RepoRoot $origin -GitExecutable $gitPath -Arguments @(
      'archive', '--format=zip', "--output=$archivePath", $commit
    ))
  [IO.Compression.ZipFile]::ExtractToDirectory($archivePath, $archiveRoot)
  $archiveEntries = @(Get-FixtureEntries -Root $archiveRoot)
  Assert-FixtureRejected -Label 'An export-ignore/export-subst archive' -Action {
    [void](Get-QvSnapshotInventoryFromEntries -RepoRoot $archiveRoot -Entries $archiveEntries -BlobInventory $blobInventory -Label 'Fixture Git archive')
  }

  [void](Invoke-FixtureGit -RepoRoot $origin -GitExecutable $gitPath -Arguments @(
      'update-index', '--assume-unchanged', '--', 'normal.txt'
    ))
  [void](Invoke-FixtureGit -RepoRoot $origin -GitExecutable $gitPath -Arguments @(
      'update-index', '--skip-worktree', '--', 'skipped.txt'
    ))
  [IO.File]::WriteAllText((Join-Path $origin 'normal.txt'), 'poisoned-normal' + [char]10, [Text.UTF8Encoding]::new($false))
  [IO.File]::WriteAllText((Join-Path $origin 'skipped.txt'), 'poisoned-skipped' + [char]10, [Text.UTF8Encoding]::new($false))
  $originEntries = @(Get-FixtureEntries -Root $origin -OnlyPaths @($committedText.Keys))
  Assert-FixtureRejected -Label 'Assume-unchanged/skip-worktree poisoned bytes' -Action {
    [void](Get-QvSnapshotInventoryFromEntries -RepoRoot $origin -Entries $originEntries -BlobInventory $blobInventory -Label 'Fixture poisoned worktree')
  }

  [void](Invoke-FixtureGit -RepoRoot $origin -GitExecutable $gitPath -Arguments @(
      'rm', '--cached', '--quiet', '--', 'index-only.txt'
    ))
  $indexPaths = @((Invoke-FixtureGit -RepoRoot $origin -GitExecutable $gitPath -Arguments @(
        'ls-files', '-z'
      )).Stdout.Split([char]0, [StringSplitOptions]::RemoveEmptyEntries))
  $indexEntries = @(Get-FixtureEntries -Root $fullRoot -OnlyPaths $indexPaths)
  Assert-FixtureRejected -Label 'A mutable-index-derived omission' -Action {
    [void](Get-QvSnapshotInventoryFromEntries -RepoRoot $fullRoot -Entries $indexEntries -BlobInventory $blobInventory -Label 'Fixture index omission')
  }

  foreach ($relative in @('apps\desktop\dist', 'target')) {
    $staleRoot = Join-Path $runRoot ('stale-' + [guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory((Join-Path $staleRoot $relative))
    Assert-FixtureRejected -Label "Stale $relative output" -Action {
      Assert-QvFreshGeneratedOutputs -RepoRoot $staleRoot
    }
  }

  Write-Output 'PASS: clean-source bootstrap rejects tracked/untracked dirt; exact commit custody rejects export attributes, hidden worktree mutations, mutable-index omission and stale dist/target using temporary fixtures only.'
} finally {
  if (Test-Path -LiteralPath $runRoot -PathType Container) {
    $resolved = [IO.Path]::GetFullPath($runRoot)
    if (-not ([IO.Path]::GetDirectoryName($resolved)).Equals($tempParent, [StringComparison]::OrdinalIgnoreCase) -or
        [IO.Path]::GetFileName($resolved) -cnotmatch '^codehangar-qa-source-custody-selftest-[0-9a-f]{32}$') {
      throw 'Refusing unsafe source-custody fixture cleanup.'
    }
    Remove-Item -LiteralPath $resolved -Recurse -Force -ErrorAction Stop
  }
}
