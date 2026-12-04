[CmdletBinding()]
param(
  [switch]$SelfTest
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'release-git.ps1')

# PowerShell's default uncaught-error view includes the script path, line text,
# username and sometimes repository details. Keep operational failures useful
# without turning a local guard-install error into a privacy leak in CI logs or
# copied terminal transcripts.
trap {
  [Console]::Error.WriteLine('Publication guard failed safely. Local paths and exception details were intentionally suppressed; nothing was overwritten by the failing step.')
  exit 1
}

function Test-IsInsidePath([string]$Parent, [string]$Child) {
  $relative = [IO.Path]::GetRelativePath([IO.Path]::GetFullPath($Parent), [IO.Path]::GetFullPath($Child))
  return $relative -eq '.' -or (
    -not $relative.StartsWith("..$([IO.Path]::DirectorySeparatorChar)") -and
    -not [IO.Path]::IsPathRooted($relative)
  )
}

function Assert-PlainPath([string]$Path, [switch]$AllowMissingLeaf) {
  $full = [IO.Path]::GetFullPath($Path)
  $root = [IO.Path]::GetPathRoot($full)
  $current = $root
  $segments = $full.Substring($root.Length).Split(
    @([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar),
    [StringSplitOptions]::RemoveEmptyEntries
  )
  for ($index = 0; $index -lt $segments.Count; $index++) {
    $current = Join-Path $current $segments[$index]
    if (-not (Test-Path -LiteralPath $current)) {
      if ($AllowMissingLeaf -and $index -eq $segments.Count - 1) { return }
      throw 'The publication-guard path contains an unexpected missing directory.'
    }
    $item = Get-Item -LiteralPath $current -Force
    if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw 'The publication-guard path contains a link or reparse point.'
    }
  }
}

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$hook = Join-Path $repoRoot '.githooks\pre-push'
$guardScript = Join-Path $repoRoot 'scripts\pre-push-publication-guard.mjs'

Assert-PlainPath -Path $repoRoot
Assert-PlainPath -Path $hook
if (-not (Test-Path -LiteralPath $hook -PathType Leaf)) {
  throw 'The versioned pre-push hook is missing.'
}
$managedMarker = '# codehangar-managed-publication-guard-v1'
if (-not (Select-String -LiteralPath $hook -SimpleMatch $managedMarker -Quiet)) {
  throw 'The versioned pre-push hook is missing its management marker.'
}

if ($SelfTest) {
  foreach ($name in @(
      'GIT_DIR',
      'GIT_WORK_TREE',
      'GIT_COMMON_DIR',
      'GIT_OBJECT_DIRECTORY',
      'GIT_ALTERNATE_OBJECT_DIRECTORIES',
      'GIT_INDEX_FILE',
      'GIT_CONFIG_GLOBAL',
      'GIT_CONFIG_SYSTEM',
      'GIT_CONFIG_COUNT',
      'GIT_CONFIG_KEY_0',
      'GIT_CONFIG_VALUE_0',
      'GIT_CONFIG_PARAMETERS',
      'GIT_EXEC_PATH',
      'GIT_CEILING_DIRECTORIES',
      'GIT_NAMESPACE',
      'GIT_SHALLOW_FILE',
      'GIT_REPLACE_REF_BASE',
      'GIT_ATTR_NOSYSTEM',
      'GIT_SSH_COMMAND'
    )) {
    $rejected = $false
    try {
      Assert-CodeHangarSafeGitEnvironment -Environment @{ $name = 'untrusted' } -Label 'Publication-guard installation'
    } catch {
      if ($_.Exception.Message -like "*refuses inherited $name*") { $rejected = $true } else { throw }
    }
    if (-not $rejected) { throw "The publication-guard installer accepted inherited $name." }
  }
  Assert-CodeHangarSafeGitEnvironment -Environment @{ GIT_PAGER = 'cat'; GIT_TERMINAL_PROMPT = '0' } -Label 'Publication-guard installation'
}

Assert-CodeHangarSafeGitEnvironment -Label 'Publication-guard installation'
$gitPath = Resolve-CodeHangarGitExecutable -RepoRoot $repoRoot
$gitContext = Get-CodeHangarGitContext -RepoRoot $repoRoot -GitExecutable $gitPath -IncludeUserConfig
$nodeCommand = Get-Command node.exe -ErrorAction Stop
$nodePath = Assert-CodeHangarPlainExistingPath -Path $nodeCommand.Source -Label 'The Node.js executable' -Leaf
if (Test-IsInsidePath -Parent $repoRoot -Child $nodePath) {
  throw 'Refusing to use a Node.js executable from inside the repository.'
}
if ($IsWindows -and (Get-AuthenticodeSignature -LiteralPath $nodePath).Status -ne [System.Management.Automation.SignatureStatus]::Valid) {
  throw 'Refusing to use a Node.js executable without a valid Authenticode signature.'
}

$configuredHooks = Invoke-CodeHangarGit `
  -RepoRoot $repoRoot `
  -GitExecutable $gitPath `
  -IncludeUserConfig `
  -Arguments @('config', '--get', 'core.hooksPath')
$hooksConfigExit = $configuredHooks.ExitCode
if ($hooksConfigExit -eq 0) {
  throw 'core.hooksPath is explicitly configured, including an empty value. Remove or merge that policy manually; nothing was changed.'
}
if ($hooksConfigExit -ne 1) {
  throw 'Code Hangar could not prove that core.hooksPath is unset; nothing was changed.'
}

$common = $gitContext.CommonDirectory
$hooksDir = Join-Path $common 'hooks'
$installed = Join-Path $hooksDir 'pre-push'
$effectiveResult = Invoke-CodeHangarGit `
  -RepoRoot $repoRoot `
  -GitExecutable $gitPath `
  -IncludeUserConfig `
  -Arguments @('rev-parse', '--path-format=absolute', '--git-path', 'hooks/pre-push')
$effectiveRaw = $effectiveResult.Stdout.Trim()
if ($effectiveResult.ExitCode -ne 0 -or [string]::IsNullOrWhiteSpace($effectiveRaw)) {
  throw 'Could not resolve Git''s effective pre-push hook path.'
}
if (-not [string]::Equals(
  [IO.Path]::GetFullPath($effectiveRaw),
  [IO.Path]::GetFullPath($installed),
  [StringComparison]::OrdinalIgnoreCase
)) {
  throw 'Git''s effective pre-push hook path does not match the common repository hook path.'
}

if (-not (Test-Path -LiteralPath $hooksDir)) {
  New-Item -ItemType Directory -Path $hooksDir | Out-Null
}
Assert-PlainPath -Path $hooksDir
if (Test-Path -LiteralPath $installed) {
  Assert-PlainPath -Path $installed
  if (-not (Test-Path -LiteralPath $installed -PathType Leaf)) {
    throw 'The effective pre-push hook is not a plain file.'
  }
}

$sourceHash = (Get-FileHash -LiteralPath $hook -Algorithm SHA256).Hash
$knownManagedHashes = @(
  '61639301BF440AB124316BA1BD77711CCD06A42427572AB83C1D7A95716E85DA',
  '4AEBB0E7A4CAC620AFE0A692F0B3E92E3366B920532E3C6D30179A4B1477CEEC',
  '1FEDF6CFD25C4A42E6751A42A4AA3107C3D13C057B3E40F44F751587D0BCA8CD',
  'E5543FFDCD3978FA26CD550A196836E673C8FF4424932A16D4FCD650DBBC7217',
  '24CA532DC2F95E468A778EFF25209EB33803FC5F5F94846116BB4558FE1B933B',
  'E52AB430771F671CC15203852B91EB1770F892E4AADB252CA3071FD828BECDDA'
)
$needsInstall = -not (Test-Path -LiteralPath $installed -PathType Leaf)
if (-not $needsInstall) {
  $installedHash = (Get-FileHash -LiteralPath $installed -Algorithm SHA256).Hash
  if ($sourceHash -ne $installedHash) {
    if ($knownManagedHashes -notcontains $installedHash) {
      throw 'A different or locally edited pre-push hook already exists. Merge the guards manually; nothing was overwritten.'
    }
    $needsInstall = $true
  }
}

if ($SelfTest) {
  if ($needsInstall) {
    throw 'The installed publication guard is absent or outdated. Run the installer without -SelfTest first.'
  }
  & $nodePath $guardScript --self-test
  if ($LASTEXITCODE -ne 0) { throw 'The installed publication guard failed its parser self-test.' }
  Write-Host 'Publication guard self-test passed; the effective installed hook matches the reviewed source. This local guard remains bypassable with Git --no-verify.'
  exit 0
}

if ($needsInstall) {
  $temporary = "$installed.codehangar-$PID.tmp"
  try {
    if (Test-Path -LiteralPath $temporary) {
      throw 'The temporary publication-guard path already exists; nothing was overwritten.'
    }
    Copy-Item -LiteralPath $hook -Destination $temporary -ErrorAction Stop
    Assert-PlainPath -Path $temporary
    if ((Get-FileHash -LiteralPath $temporary -Algorithm SHA256).Hash -ne $sourceHash) {
      throw 'The temporary publication guard did not verify.'
    }
    Move-Item -LiteralPath $temporary -Destination $installed -Force -ErrorAction Stop
  } finally {
    Remove-Item -LiteralPath $temporary -Force -ErrorAction SilentlyContinue
  }
}

Assert-PlainPath -Path $installed
if ($sourceHash -ne (Get-FileHash -LiteralPath $installed -Algorithm SHA256).Hash) {
  throw 'The installed publication guard did not verify.'
}
& $nodePath $guardScript --self-test
if ($LASTEXITCODE -ne 0) { throw 'The installed publication guard failed its parser self-test.' }

Write-Host 'Publication guard installed and verified at Git''s effective pre-push hook. It blocks ordinary pushes that fail the privacy audits, regardless of repository visibility; Git --no-verify can bypass local hooks.'
