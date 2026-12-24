[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Assert-True {
  param([bool]$Condition, [string]$Message)
  if (-not $Condition) { throw $Message }
}

function Assert-Contains {
  param([string]$Text, [string]$Needle, [string]$Label)
  Assert-True ($Text.Contains($Needle, [System.StringComparison]::Ordinal)) "$Label is missing '$Needle'."
}

function Get-PathParts {
  param([string]$Value)
  return @($Value.Split([char]';', [System.StringSplitOptions]::None))
}

function Test-ExactPathPart {
  param([string]$Left, [string]$Right)
  return $Left.Equals($Right, [System.StringComparison]::OrdinalIgnoreCase)
}

function Test-SupportedPathState {
  param([bool]$ValuePresent, [string]$ValueType)
  if (-not $ValuePresent) { return $ValueType -ceq 'absent' }
  return $ValueType -cin @('REG_SZ', 'REG_EXPAND_SZ')
}

function Test-CompletePathOwner {
  param($Owner)
  if ($null -eq $Owner) { return $false }
  $names = @($Owner.PSObject.Properties.Name)
  foreach ($required in @('InstallDirectory', 'Entry', 'Product', 'State',
      'PriorPathValuePresent', 'PriorPathValue', 'PriorPathValueType',
      'OwnedPathValue', 'OwnedPathValueType')) {
    if ($required -cnotin $names) { return $false }
  }
  if ([string]$Owner.OwnedPathValueType -cnotin @('REG_SZ', 'REG_EXPAND_SZ')) { return $false }
  if ([string]::IsNullOrEmpty([string]$Owner.OwnedPathValue)) { return $false }
  if ([bool]$Owner.PriorPathValuePresent) {
    return [string]$Owner.PriorPathValueType -cin @('REG_SZ', 'REG_EXPAND_SZ')
  }
  return [string]$Owner.PriorPathValueType -ceq 'absent' -and
    [string]$Owner.PriorPathValue -ceq ''
}

function Invoke-PathInstallModel {
  param(
    [bool]$Connector,
    [bool]$CliExists,
    [bool]$ValuePresent,
    [string]$Path,
    [string]$ValueType,
    [string]$Entry,
    $Owner
  )
  $original = [pscustomobject]@{ ValuePresent = $ValuePresent; Path = $Path; ValueType = $ValueType; Owner = $Owner; Changed = $false; Success = $true }
  if (-not $Connector) { return $original }
  if (-not $CliExists -or $Entry.Contains(';') -or $Entry.Contains('%') -or -not (Test-SupportedPathState $ValuePresent $ValueType)) {
    $original.Success = $false
    return $original
  }
  if ($null -ne $Owner -and -not (Test-CompletePathOwner $Owner)) {
    $original.Success = $false
    return $original
  }
  if ($null -ne $Owner -and
      ((-not (Test-ExactPathPart ([string]$Owner.Entry) $Entry)) -or
       (-not (Test-ExactPathPart ([string]$Owner.InstallDirectory) $Entry)) -or
       [string]$Owner.Product -cne 'Code Hangar AI Connector' -or
       [string]$Owner.State -notin @('installed', 'installing'))) {
    $original.Success = $false
    return $original
  }
  $matches = @((Get-PathParts $Path) | Where-Object { Test-ExactPathPart $_ $Entry }).Count
  if ($matches -gt 1) {
    $original.Success = $false
    return $original
  }
  if ($matches -eq 1) {
    if ($null -ne $Owner) { $Owner.State = 'installed' }
    return [pscustomobject]@{ ValuePresent = $ValuePresent; Path = $Path; ValueType = $ValueType; Owner = $Owner; Changed = $false; Success = $true }
  }
  $result = if ([string]::IsNullOrEmpty($Path)) {
    $Entry
  } elseif ($Path.EndsWith(';', [System.StringComparison]::Ordinal)) {
    "$Path$Entry"
  } else {
    "$Path;$Entry"
  }
  $newOwner = [pscustomobject]@{
    InstallDirectory = $Entry
    Entry = $Entry
    Product = 'Code Hangar AI Connector'
    State = 'installed'
    PriorPathValuePresent = $ValuePresent
    PriorPathValue = $Path
    PriorPathValueType = $ValueType
    OwnedPathValue = $result
    OwnedPathValueType = $(if ($ValuePresent) { $ValueType } else { 'REG_EXPAND_SZ' })
  }
  return [pscustomobject]@{ ValuePresent = $true; Path = $result; ValueType = $newOwner.OwnedPathValueType; Owner = $newOwner; Changed = $true; Success = $true }
}

function Invoke-PathUninstallModel {
  param(
    [bool]$Connector,
    [bool]$UpdateMode,
    [bool]$ValuePresent,
    [string]$Path,
    [string]$ValueType,
    [string]$Entry,
    $Owner
  )
  $unchanged = [pscustomobject]@{ ValuePresent = $ValuePresent; Path = $Path; ValueType = $ValueType; Owner = $Owner; Changed = $false }
  if (-not $Connector -or $UpdateMode -or $null -eq $Owner) { return $unchanged }
  if (-not (Test-SupportedPathState $ValuePresent $ValueType) -or
      -not (Test-CompletePathOwner $Owner) -or
      (-not (Test-ExactPathPart ([string]$Owner.InstallDirectory) $Entry)) -or
      (-not (Test-ExactPathPart ([string]$Owner.Entry) $Entry)) -or
      [string]$Owner.Product -cne 'Code Hangar AI Connector' -or
      [string]$Owner.State -cne 'installed') {
    return $unchanged
  }
  if ($Path.Equals([string]$Owner.OwnedPathValue, [System.StringComparison]::Ordinal) -and
      $ValueType -ceq [string]$Owner.OwnedPathValueType) {
    return [pscustomobject]@{
      ValuePresent = [bool]$Owner.PriorPathValuePresent
      Path = [string]$Owner.PriorPathValue
      ValueType = [string]$Owner.PriorPathValueType
      Owner = $null
      Changed = $true
    }
  }
  $parts = @(Get-PathParts $Path)
  $matches = @($parts | Where-Object { Test-ExactPathPart $_ $Entry }).Count
  if ($matches -gt 1) { return $unchanged }
  if ($matches -eq 0) {
    return [pscustomobject]@{ ValuePresent = $ValuePresent; Path = $Path; ValueType = $ValueType; Owner = $null; Changed = $false }
  }
  $kept = @($parts | Where-Object { -not (Test-ExactPathPart $_ $Entry) })
  $result = $kept -join ';'
  # Once text or type differs from the owned receipt, the current value is an
  # outside edit. Preserve its presence and exact type even if removing the one
  # owned component leaves an empty string.
  return [pscustomobject]@{ ValuePresent = $true; Path = $result; ValueType = $ValueType; Owner = $null; Changed = $true }
}

$repoRoot = [System.IO.Path]::GetFullPath((Split-Path -Parent $PSScriptRoot))
$packagingPath = Join-Path $repoRoot 'scripts\packaging-common.ps1'
$connectorWrapperPath = Join-Path $repoRoot 'scripts\package-connector.ps1'
$localWrapperPath = Join-Path $repoRoot 'scripts\package-local.ps1'
$hookPath = Join-Path $repoRoot 'apps\desktop\src-tauri\windows\shell-integration.nsh'
$packaging = [System.IO.File]::ReadAllText($packagingPath)
$connectorWrapper = [System.IO.File]::ReadAllText($connectorWrapperPath)
$localWrapper = [System.IO.File]::ReadAllText($localWrapperPath)
$hook = [System.IO.File]::ReadAllText($hookPath)

$tokens = $null
$parseErrors = $null
[void][System.Management.Automation.Language.Parser]::ParseFile($packagingPath, [ref]$tokens, [ref]$parseErrors)
Assert-True ($parseErrors.Count -eq 0) 'packaging-common.ps1 has PowerShell parser errors.'
[void][System.Management.Automation.Language.Parser]::ParseFile($connectorWrapperPath, [ref]$tokens, [ref]$parseErrors)
Assert-True ($parseErrors.Count -eq 0) 'package-connector.ps1 has PowerShell parser errors.'

Assert-Contains $packaging 'codehangar/signing-preparation/9' 'Signing receipt schema'
Assert-Contains $packaging '"build", "--locked", "--offline", "-p", "code-hangar-cli", "--release"' 'Locked offline CLI build'
Assert-Contains $packaging '-FileName "code-hangar.exe" -IncludeAuthenticodeImageSha256' 'CLI signing receipt'
Assert-Contains $packaging 'Signed CLI must be the canonical in-place code-hangar.exe in the receipt-bound SigningDirectory.' 'Canonical signed CLI gate'
Assert-Contains $packaging 'Assert-CodeHangarValidAuthenticodeLeaf' 'CLI Authenticode validation gate'
Assert-Contains $packaging '"code-hangar-$compileTriple.exe"' 'Compile-only CLI staging'
Assert-Contains $packaging '"code-hangar-$triple.exe"' 'BundleSigned CLI staging'
Assert-Contains $packaging '$locks.Add((Open-ReleaseArtifactReadLock -Path $stagedCli' 'CLI bundle-duration read lock'
Assert-True (-not $packaging.Contains('$bundleInputLocks.Add((Open-ReleaseArtifactReadLock -Path $stagedCli', [System.StringComparison]::Ordinal)) 'CLI read lock must not be released immediately before bundling.'
Assert-Contains $packaging 'if ($cliAfter.Sha256 -cne $stagedCliEvidence.Sha256)' 'Post-bundle CLI hash check'
Assert-Contains $packaging 'Local -BundleSigned does not accept -SignedCliPath.' 'Local signed CLI rejection'
Assert-Contains $packaging 'Local signing preparation must not contain CLI evidence.' 'Local CLI receipt rejection'
Assert-Contains $connectorWrapper '[string]$SignedCliPath' 'Connector wrapper signed CLI parameter'
Assert-Contains $connectorWrapper '-SignedCliPath $SignedCliPath' 'Connector wrapper signed CLI forwarding'
Assert-True (-not $localWrapper.Contains('SignedCliPath', [System.StringComparison]::Ordinal)) 'Local wrapper must not expose SignedCliPath.'

$connectorDev = Get-Content -LiteralPath (Join-Path $repoRoot 'apps\desktop\src-tauri\tauri.connector.conf.json') -Raw | ConvertFrom-Json
$connectorRelease = Get-Content -LiteralPath (Join-Path $repoRoot 'apps\desktop\src-tauri\tauri.release-connector.conf.json') -Raw | ConvertFrom-Json
$localRelease = Get-Content -LiteralPath (Join-Path $repoRoot 'apps\desktop\src-tauri\tauri.release-local.conf.json') -Raw | ConvertFrom-Json
Assert-True ((@($connectorDev.bundle.externalBin) -join '|') -ceq 'binaries/code-hangar-mcp|binaries/code-hangar') 'Connector compile config must contain MCP then CLI only.'
Assert-True ((@($connectorRelease.bundle.externalBin) -join '|') -ceq 'binaries/code-hangar-elevated|binaries/code-hangar-mcp|binaries/code-hangar') 'Connector release config must contain helper, MCP and CLI exactly.'
Assert-True ((@($localRelease.bundle.externalBin) -join '|') -ceq 'binaries/code-hangar-elevated') 'Local release config must not contain CLI or MCP.'

foreach ($needle in @(
    '!ifdef CODEHANGAR_CONNECTOR_EDITION',
    'Local\JCOMLabs.CodeHangar.ShellIntegration.v1',
    'HKCU "Environment" "Path"',
    '"OwnerInstallDirectory" "$INSTDIR"',
    '"Entry" "$INSTDIR"',
    '"OwnerProduct" "${PRODUCTNAME}"',
    '"State" "installed"',
    'ReadRegStr $0 HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "State"',
    '"PriorPathValue" "$CodeHangarCommandPathOriginal"',
    '"PriorPathValueType" $CodeHangarCommandPathPriorType',
    '"OwnedPathValue" "$CodeHangarCommandPathResult"',
    '"OwnedPathValueType" $CodeHangarCommandPathOwnedType',
    'CODEHANGAR_QUERY_USER_PATH_TYPE',
    'CODEHANGAR_WRITE_USER_PATH',
    'RegQueryValueExW',
    'CodeHangarCommandPathMatches > 1',
    'CODEHANGAR_DELETE_EXACT_COMMAND_PATH_OWNER',
    'SendMessageTimeoutW',
    '${If} $UpdateMode <> 1',
    '${FileExists} "$INSTDIR\code-hangar.exe"',
    "The AI Connector's install directory contains an expandable-variable marker; refusing PATH registration."
  )) {
  Assert-Contains $hook $needle 'Connector PATH hook'
}
Assert-True ($hook -notmatch '(?im)WriteReg(?:Str|ExpandStr|DWORD)\s+HKLM\s+"Environment"') 'Connector PATH hook must never write the machine PATH.'
Assert-True ($hook -notmatch '(?im)DeleteRegKey\s+HKCU\s+"Environment"') 'Connector PATH hook must never delete the user Environment key.'
$postInstall = $hook.Substring($hook.IndexOf('!macro NSIS_HOOK_POSTINSTALL', [System.StringComparison]::Ordinal))
$postInstall = $postInstall.Substring(0, $postInstall.IndexOf('!macroend', [System.StringComparison]::Ordinal))
Assert-True ($postInstall -notmatch '(?m)^\s*Abort\b') 'A PATH that cannot be changed must not end the installation: the app works without the command.'
$pathNotice = $postInstall.IndexOf("MessageBox MB_OK|MB_ICONINFORMATION `"Code Hangar AI Connector is installed, but", [System.StringComparison]::Ordinal)
Assert-True ($pathNotice -gt $postInstall.IndexOf('!insertmacro CODEHANGAR_UNLOCK_SHELL', [System.StringComparison]::Ordinal)) 'The PATH notice must open only after the lock both editions share is released.'
Assert-True ($packaging.Contains("if (`$Edition -eq 'Connector') { '!define CODEHANGAR_CONNECTOR_EDITION 1' }", [System.StringComparison]::Ordinal)) 'Generated NSIS hook must define Connector PATH integration only for Connector.'

$entry = 'C:\Apps\Code Hangar AI Connector'
$emptyInstall = Invoke-PathInstallModel $true $true $false '' 'absent' $entry $null
Assert-True ($emptyInstall.Success -and $emptyInstall.Changed -and $emptyInstall.Path -ceq $entry -and $emptyInstall.ValuePresent -and $emptyInstall.ValueType -ceq 'REG_EXPAND_SZ') 'Empty user PATH install model failed.'
$roundTrip = Invoke-PathUninstallModel $true $false $emptyInstall.ValuePresent $emptyInstall.Path $emptyInstall.ValueType $entry $emptyInstall.Owner
Assert-True ($roundTrip.Changed -and -not $roundTrip.ValuePresent -and $roundTrip.Path -ceq '' -and $roundTrip.ValueType -ceq 'absent' -and $null -eq $roundTrip.Owner) 'Absent-PATH round trip did not restore exact absence.'

$expandableEntry = 'C:\Apps\%CODEHANGAR_TEST%\Connector'
$expandableAbsent = Invoke-PathInstallModel $true $true $false '' 'absent' $expandableEntry $null
Assert-True (-not $expandableAbsent.Success -and -not $expandableAbsent.Changed -and -not $expandableAbsent.ValuePresent -and $expandableAbsent.Path -ceq '' -and $null -eq $expandableAbsent.Owner) 'An expandable marker in a new PATH entry must fail before creating PATH or a receipt.'
foreach ($pathType in @('REG_SZ', 'REG_EXPAND_SZ')) {
  $existingPath = 'C:\Windows;C:\Tools'
  $expandableExisting = Invoke-PathInstallModel $true $true $true $existingPath $pathType $expandableEntry $null
  Assert-True (-not $expandableExisting.Success -and -not $expandableExisting.Changed -and $expandableExisting.ValuePresent -and $expandableExisting.Path -ceq $existingPath -and $expandableExisting.ValueType -ceq $pathType -and $null -eq $expandableExisting.Owner) "An expandable marker must preserve an existing $pathType PATH and leave no receipt."
}

$foreignPath = 'C:\Windows;;C:\Tools;'
$installed = Invoke-PathInstallModel $true $true $true $foreignPath 'REG_EXPAND_SZ' $entry $null
Assert-True ($installed.Path -ceq "$foreignPath$entry" -and $installed.ValueType -ceq 'REG_EXPAND_SZ') 'Install model did not preserve unknown and empty PATH entries.'
$removed = Invoke-PathUninstallModel $true $false $installed.ValuePresent $installed.Path $installed.ValueType $entry $installed.Owner
Assert-True ($removed.Path -ceq $foreignPath -and $removed.ValuePresent -and $removed.ValueType -ceq 'REG_EXPAND_SZ') 'Uninstall model did not preserve every unknown PATH entry and its type exactly.'

$literalVariablePath = '%CODEHANGAR_SYNTH_ROOT%\bin;C:\Literal'
$regSzInstall = Invoke-PathInstallModel $true $true $true $literalVariablePath 'REG_SZ' $entry $null
Assert-True ($regSzInstall.Success -and $regSzInstall.ValueType -ceq 'REG_SZ' -and $regSzInstall.Owner.PriorPathValueType -ceq 'REG_SZ' -and $regSzInstall.Owner.OwnedPathValueType -ceq 'REG_SZ') 'REG_SZ install changed the original PATH type or expansion semantics.'
$regSzRoundTrip = Invoke-PathUninstallModel $true $false $regSzInstall.ValuePresent $regSzInstall.Path $regSzInstall.ValueType $entry $regSzInstall.Owner
Assert-True ($regSzRoundTrip.Path -ceq $literalVariablePath -and $regSzRoundTrip.ValueType -ceq 'REG_SZ') 'REG_SZ uninstall did not restore the exact text and type.'

$regExpandInstall = Invoke-PathInstallModel $true $true $true $literalVariablePath 'REG_EXPAND_SZ' $entry $null
Assert-True ($regExpandInstall.Success -and $regExpandInstall.ValueType -ceq 'REG_EXPAND_SZ') 'REG_EXPAND_SZ install changed the original PATH type.'
$regExpandRoundTrip = Invoke-PathUninstallModel $true $false $regExpandInstall.ValuePresent $regExpandInstall.Path $regExpandInstall.ValueType $entry $regExpandInstall.Owner
Assert-True ($regExpandRoundTrip.Path -ceq $literalVariablePath -and $regExpandRoundTrip.ValueType -ceq 'REG_EXPAND_SZ') 'REG_EXPAND_SZ uninstall did not restore the exact text and type.'

$preexisting = Invoke-PathInstallModel $true $true $true "C:\Windows;$entry;C:\Tools" 'REG_SZ' $entry $null
Assert-True ($preexisting.Success -and -not $preexisting.Changed -and $null -eq $preexisting.Owner) 'Pre-existing unowned entry was incorrectly claimed or duplicated.'
$duplicatePath = "C:\Windows;$entry;$entry;C:\Tools"
$duplicate = Invoke-PathInstallModel $true $true $true $duplicatePath 'REG_EXPAND_SZ' $entry $null
Assert-True (-not $duplicate.Success -and $duplicate.Path -ceq $duplicatePath) 'Duplicate PATH install must fail closed without mutation.'
$owned = [pscustomobject]@{ InstallDirectory = $entry; Entry = $entry; Product = 'Code Hangar AI Connector'; State = 'installed'; PriorPathValuePresent = $true; PriorPathValue = 'C:\Windows'; PriorPathValueType = 'REG_EXPAND_SZ'; OwnedPathValue = "C:\Windows;$entry"; OwnedPathValueType = 'REG_EXPAND_SZ' }
$duplicateRemoval = Invoke-PathUninstallModel $true $false $true $duplicatePath 'REG_EXPAND_SZ' $entry $owned
Assert-True (-not $duplicateRemoval.Changed -and $duplicateRemoval.Path -ceq $duplicatePath -and $null -ne $duplicateRemoval.Owner) 'Ambiguous duplicate uninstall must preserve PATH and ownership receipt.'
$foreignOwner = [pscustomobject]@{ InstallDirectory = 'C:\Other'; Entry = 'C:\Other'; Product = 'Code Hangar AI Connector'; State = 'installed'; PriorPathValuePresent = $true; PriorPathValue = 'C:\Windows'; PriorPathValueType = 'REG_EXPAND_SZ'; OwnedPathValue = 'C:\Windows;C:\Other'; OwnedPathValueType = 'REG_EXPAND_SZ' }
$foreignOwnerInstall = Invoke-PathInstallModel $true $true $true 'C:\Windows' 'REG_EXPAND_SZ' $entry $foreignOwner
Assert-True (-not $foreignOwnerInstall.Success -and $foreignOwnerInstall.Path -ceq 'C:\Windows') 'Foreign owner install must not mutate PATH.'
$foreignOwnerRemoval = Invoke-PathUninstallModel $true $false $true "C:\Windows;$entry" 'REG_EXPAND_SZ' $entry $foreignOwner
Assert-True (-not $foreignOwnerRemoval.Changed -and $foreignOwnerRemoval.Path -ceq "C:\Windows;$entry") 'Foreign owner uninstall must not remove a PATH entry.'
$upgrade = Invoke-PathUninstallModel $true $true $true "C:\Windows;$entry" 'REG_EXPAND_SZ' $entry $owned
Assert-True (-not $upgrade.Changed -and $upgrade.ValueType -ceq 'REG_EXPAND_SZ' -and $null -ne $upgrade.Owner) 'Upgrade mode must retain Connector PATH ownership and type.'
$local = Invoke-PathInstallModel $false $true $true 'C:\Windows' 'REG_SZ' $entry $null
Assert-True (-not $local.Changed -and $local.Path -ceq 'C:\Windows' -and $null -eq $local.Owner) 'Local install model changed PATH.'

$legacyOwner = [pscustomobject]@{ InstallDirectory = $entry; Entry = $entry; Product = 'Code Hangar AI Connector'; State = 'installed'; PriorPathValuePresent = $true; PriorPathValue = 'C:\Windows'; OwnedPathValue = "C:\Windows;$entry" }
$legacyUpgrade = Invoke-PathInstallModel $true $true $true "C:\Windows;$entry" 'REG_EXPAND_SZ' $entry $legacyOwner
Assert-True (-not $legacyUpgrade.Success -and -not $legacyUpgrade.Changed -and $null -ne $legacyUpgrade.Owner) 'Legacy type-less receipt must block upgrade without touching PATH or its receipt.'
$legacyRemoval = Invoke-PathUninstallModel $true $false $true "C:\Windows;$entry" 'REG_EXPAND_SZ' $entry $legacyOwner
Assert-True (-not $legacyRemoval.Changed -and $legacyRemoval.Path -ceq "C:\Windows;$entry" -and $null -ne $legacyRemoval.Owner) 'Legacy type-less receipt must survive uninstall for manual repair.'

$unsupported = Invoke-PathInstallModel $true $true $true 'C:\Windows' 'REG_BINARY' $entry $null
Assert-True (-not $unsupported.Success -and -not $unsupported.Changed -and $unsupported.Path -ceq 'C:\Windows') 'Unsupported PATH registry types must fail closed.'

$externalTypeEdit = Invoke-PathUninstallModel $true $false $true "C:\Windows;$entry" 'REG_SZ' $entry $owned
Assert-True ($externalTypeEdit.Changed -and $externalTypeEdit.Path -ceq 'C:\Windows' -and $externalTypeEdit.ValueType -ceq 'REG_SZ' -and $null -eq $externalTypeEdit.Owner) 'Uninstall did not preserve an outside registry-type edit.'
$externalTextEdit = Invoke-PathUninstallModel $true $false $true "C:\Outside;$entry" 'REG_SZ' $entry $owned
Assert-True ($externalTextEdit.Changed -and $externalTextEdit.Path -ceq 'C:\Outside' -and $externalTextEdit.ValueType -ceq 'REG_SZ') 'Uninstall did not preserve outside text and type edits.'

$emptyPriorInstall = Invoke-PathInstallModel $true $true $false '' 'absent' $entry $null
$outsideTypeOnly = Invoke-PathUninstallModel $true $false $true $emptyPriorInstall.Path 'REG_SZ' $entry $emptyPriorInstall.Owner
Assert-True ($outsideTypeOnly.Changed -and $outsideTypeOnly.ValuePresent -and $outsideTypeOnly.Path -ceq '' -and $outsideTypeOnly.ValueType -ceq 'REG_SZ') 'A type-only outside edit must preserve an empty present REG_SZ value.'

$nsis = Join-Path $env:LOCALAPPDATA 'tauri\NSIS\makensis.exe'
if (Test-Path -LiteralPath $nsis) {
  $allowedRoot = [System.IO.Path]::GetFullPath((Join-Path $repoRoot '.local'))
  if (-not (Test-Path -LiteralPath $allowedRoot)) { [void][System.IO.Directory]::CreateDirectory($allowedRoot) }
  $tempRoot = [System.IO.Path]::GetFullPath((Join-Path $allowedRoot ("cli-packaging-selftest-{0}" -f [guid]::NewGuid().ToString('N'))))
  if (-not $tempRoot.StartsWith($allowedRoot + [System.IO.Path]::DirectorySeparatorChar, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "Unsafe CLI packaging self-test directory: $tempRoot"
  }
  [void][System.IO.Directory]::CreateDirectory($tempRoot)
  try {
    $output = Join-Path $tempRoot 'must-not-exist.exe'
    $source = Join-Path $tempRoot 'path-macros.nsi'
    $sourceText = @"
Unicode true
!include "LogicLib.nsh"
!define CODEHANGAR_PINNED_WEBVIEW2_READY 1
!define CODEHANGAR_CONNECTOR_EDITION 1
!define PRODUCTNAME "Code Hangar AI Connector"
!define BUNDLEID "local.codehangar.desktop"
!define MAINBINARYNAME "code-hangar-desktop"
!macro CODEHANGAR_INSTALL_PINNED_WEBVIEW2
!macroend
!macro IsShortcutTarget Shortcut Target
  Push 0
!macroend
!macro SetLnkAppUserModelId Shortcut
!macroend
Name "Code Hangar CLI packaging self-test"
OutFile "$output"
InstallDir "`$LOCALAPPDATA\Code Hangar AI Connector"
Var PassiveMode
Var DeleteAppDataCheckboxState
Var UpdateMode
!include "$hookPath"
Section
  !insertmacro NSIS_HOOK_PREINSTALL
  !insertmacro NSIS_HOOK_POSTINSTALL
SectionEnd
Section "Uninstall"
  !insertmacro NSIS_HOOK_PREUNINSTALL
  !insertmacro NSIS_HOOK_POSTUNINSTALL
SectionEnd
"@
    [System.IO.File]::WriteAllText($source, $sourceText, [System.Text.UTF8Encoding]::new($false))
    $compilerOutput = @(& $nsis /NOCD /PPO $source 2>&1)
    if ($LASTEXITCODE -ne 0) { throw "NSIS PATH macro syntax check failed: $($compilerOutput -join [Environment]::NewLine)" }
    Assert-True (-not (Test-Path -LiteralPath $output)) 'NSIS /PPO unexpectedly produced an executable.'
  } finally {
    $resolved = [System.IO.Path]::GetFullPath($tempRoot)
    if ($resolved.StartsWith($allowedRoot + [System.IO.Path]::DirectorySeparatorChar, [System.StringComparison]::OrdinalIgnoreCase) -and
        [System.IO.Path]::GetFileName($resolved).StartsWith('cli-packaging-selftest-', [System.StringComparison]::Ordinal)) {
      Remove-Item -LiteralPath $resolved -Recurse -Force
    } else {
      throw "Refusing unsafe CLI packaging self-test cleanup: $resolved"
    }
  }
}

Write-Host 'CLI packaging and user-PATH self-test passed.'
