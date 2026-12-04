[CmdletBinding()]
param(
  [switch]$SelfTest,
  [string]$Executable,
  [string]$ExecutableSha256,
  [string]$ExpectedCommit,
  [string]$RuntimeDirectory,
  [string]$RuntimeVersion,
  [switch]$Launch,
  [switch]$EnableVGpu,
  [string]$SignedHelper,
  [string]$SignedHelperSha256,
  [string]$ReleaseManifest,
  [string]$ReleaseManifestSha256,
  [string]$SignedMcp,
  [string]$SignedMcpSha256
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'qa-native-ui-common.ps1')
. (Join-Path $PSScriptRoot 'release-git.ps1')

if ($SelfTest) {
  if ($Launch -or $EnableVGpu -or $Executable -or $ExecutableSha256 -or $ExpectedCommit -or $RuntimeDirectory -or $RuntimeVersion -or
      $SignedHelper -or $SignedHelperSha256 -or $ReleaseManifest -or $ReleaseManifestSha256 -or $SignedMcp -or $SignedMcpSha256) {
    throw 'SelfTest cannot be combined with staging or launch inputs.'
  }
  $script:checks = 0
  function Check([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw "SelfTest failed: $Message" }
    $script:checks++
  }
  function Reject([scriptblock]$Action, [string]$Message) {
    $rejected = $false
    try { & $Action | Out-Null } catch { $rejected = $true }
    Check $rejected $Message
  }
  Check ((Assert-QaChildPath 'C:\qa\run\input' 'C:\qa\run') -eq 'C:\qa\run\input') 'child containment'
  foreach ($bad in @('C:\qa\run', 'C:\qa\runner\input', 'C:\qa\run\..\outside', '\\server\share\file', 'C:\qa\run\x:stream')) {
    Reject { Assert-QaChildPath $bad 'C:\qa\run' } "reject $bad"
  }
  foreach ($bad in @('../outside', 'fixtures/../outside', 'runtime/C:/file', 'runtime/NUL.txt', 'fixtures/a. /x', 'fixtures//x', 'runtime/x\y', 'fixtures/a?b')) {
    Reject { Assert-QaRelativeInput $bad } "reject relative $bad"
  }
  Check (Test-QaSandboxEvidence 'SANDBOX\WDAGUtilityAccount' 'Microsoft Corporation' 'Virtual Machine' $true) 'real guest evidence shape'
  Check (-not (Test-QaSandboxEvidence 'HOST\user' 'Microsoft Corporation' 'Virtual Machine' $true)) 'host user rejected in VM'
  Check (-not (Test-QaSandboxEvidence 'HOST\WDAGUtilityAccount' 'Other' 'Physical machine' $true)) 'name alone is insufficient'
  Check (-not (Test-QaSandboxEvidence 'GUEST\WDAGUtilityAccount' 'Microsoft Corporation' 'Virtual Machine' $false)) 'hypervisor evidence required'
  Check (-not (Test-QaCatalogFileEvidence @())) 'empty directory is not catalog evidence'
  Check (-not (Test-QaCatalogFileEvidence @('shell-open-inbox', 'shell-open-inbox/request-1.json'))) 'fixed shell inbox is not a production catalog'
  Check (Test-QaCatalogFileEvidence @('codehangar.sqlite3')) 'exact database file is catalog evidence'
  Check (Test-QaCatalogFileEvidence @('codehangar.sqlite3.key.dpapi')) 'exact key file is catalog evidence'
  Check (-not (Test-QaCatalogFileEvidence @('codehangar.sqlite3.backup', 'nested/codehangar.sqlite3'))) 'similar or nested filenames are not catalog evidence'
  $hash = 'a' * 64
  $manifest = [pscustomobject]@{
    schemaVersion = 1; purpose = 'synthetic-native-ui-only'; applicationIdentifier = 'local.codehangar.ux-acceptance'
    runId = '20260908-120000-' + ('a' * 32); sourceCommit = 'b' * 40; executableSha256 = $hash
    files = @('app/code-hangar-desktop.exe', 'runtime/msedgewebview2.exe', 'fixtures/README.md', 'bootstrap.ps1', 'common.ps1', 'uia.ps1') | ForEach-Object {
      [pscustomobject]@{ path = $_; bytes = 1; sha256 = $hash }
    }
  }
  Assert-QaManifest $manifest
  Check $true 'valid manifest'
  $manifest.files += $manifest.files[0]
  Reject { Assert-QaManifest $manifest } 'duplicate manifest row'
  $manifest.files = $manifest.files[0..5]
  $manifest.files[0].sha256 = 'c' * 64
  Reject { Assert-QaManifest $manifest } 'executable identity mismatch'
  $manifest.files[0].sha256 = $hash
  $manifest.files[2].path = 'fixtures/../outside'
  Reject { Assert-QaManifest $manifest } 'manifest traversal'
  [xml]$wsb = New-QaSandboxXml 'C:\qa\run\input' 'C:\qa\run\logs' $hash
  Check ($wsb.Configuration.MemoryInMB -eq '4096') '4 GiB Sandbox'
  foreach ($option in @('Networking', 'VGpu', 'AudioInput', 'VideoInput', 'PrinterRedirection', 'ClipboardRedirection')) {
    Check ($wsb.Configuration.$option -eq 'Disable') "$option disabled"
  }
  $maps = @($wsb.Configuration.MappedFolders.MappedFolder)
  Check ($maps.Count -eq 2 -and $maps[0].ReadOnly -eq 'true' -and $maps[1].ReadOnly -eq 'false') 'only input RO and logs RW'
  [xml]$gpuWsb = New-QaSandboxXml 'C:\qa\run\input' 'C:\qa\run\logs' $hash $true
  Check ($gpuWsb.Configuration.VGpu -ceq 'Enable') 'explicit guest graphics diagnostic enables only vGPU'
  foreach ($option in @('Networking', 'AudioInput', 'VideoInput', 'PrinterRedirection', 'ClipboardRedirection')) {
    Check ($gpuWsb.Configuration.$option -ceq 'Disable') "vGPU diagnostic preserves disabled $option"
  }
  Check ($gpuWsb.Configuration.MappedFolders.OuterXml -ceq $wsb.Configuration.MappedFolders.OuterXml) 'vGPU diagnostic preserves exact mappings'
  Check ($gpuWsb.Configuration.LogonCommand.Command -ceq $wsb.Configuration.LogonCommand.Command) 'vGPU diagnostic preserves preparation command'
  $expectedLogon = 'C:\Windows\System32\cmd.exe /d /v:off /s /c "mkdir C:\CodeHangarOutput\logon && C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe -NoProfile -WindowStyle Hidden -ExecutionPolicy RemoteSigned -File C:\CodeHangarInput\bootstrap.ps1 -ManifestSha256 ' + $hash + ' 1>C:\CodeHangarOutput\logon\stdout.log 2>C:\CodeHangarOutput\logon\stderr.log"'
  Check ($wsb.Configuration.LogonCommand.Command -ceq $expectedLogon) 'XML round-trip preserves the exact pre-script capture command'
  $rawXml = New-QaSandboxXml 'C:\qa\run\input' 'C:\qa\run\logs' $hash
  Check ($rawXml.Contains('&amp;&amp;') -and $rawXml.Contains('1&gt;') -and $rawXml.Contains('2&gt;') -and $rawXml.Contains('&quot;')) 'entire wrapper is XML escaped'
  Check ($wsb.Configuration.LogonCommand.Command -notmatch 'CODEHANGAR_SANDBOX_AGENT') 'no sentinel override'
  Check ($wsb.Configuration.LogonCommand.Command -cmatch ' -ExecutionPolicy RemoteSigned -File ') 'only process-local RemoteSigned for guest preparation'
  Check ($wsb.Configuration.LogonCommand.Command -notmatch 'Bypass|Unrestricted|Set-ExecutionPolicy|Unblock-File') 'no unrestricted, persistent or origin-unblocking policy command'
  Check ($wsb.Configuration.LogonCommand.Command -notmatch 'EncodedCommand') 'no encoded command'
  $rootEntries = @([pscustomobject]@{ name = 'logon'; directory = $true; reparse = $false })
  $streamEntries = @('stdout.log', 'stderr.log') | ForEach-Object { [pscustomobject]@{ name = $_; directory = $false; reparse = $false } }
  Assert-QaInitialLogLayout $rootEntries $streamEntries
  Check $true 'only the two wrapper-created regular streams are accepted'
  Reject { Assert-QaInitialLogLayout @() $streamEntries } 'missing wrapper directory'
  Reject { Assert-QaInitialLogLayout $rootEntries @($streamEntries[0]) } 'missing redirected stream'
  Reject { Assert-QaInitialLogLayout $rootEntries @($streamEntries[0], $streamEntries[0]) } 'duplicated stream name'
  Reject { Assert-QaInitialLogLayout @($rootEntries[0], [pscustomobject]@{ name = 'old.json'; directory = $false; reparse = $false }) $streamEntries } 'prior or extra root output'
  foreach ($bad in @(
      [pscustomobject]@{ name = 'stdout.log.extra'; directory = $false; reparse = $false },
      [pscustomobject]@{ name = 'stdout.log'; directory = $true; reparse = $false },
      [pscustomobject]@{ name = 'stdout.log'; directory = $false; reparse = $true }
    )) {
    Reject { Assert-QaInitialLogLayout $rootEntries @($bad, $streamEntries[1]) } 'unlisted stream, subdirectory or reparse refused'
  }
  Reject { Assert-QaInitialLogLayout @([pscustomobject]@{ name = 'logon'; directory = $true; reparse = $true }) $streamEntries } 'logon reparse directory refused'
  Reject { New-QaSandboxXml 'C:\qa\run\input' 'C:\qa\run\logs' ($hash + '&whoami') } 'wrapper hash cannot inject command syntax'
  Reject { New-QaSandboxXml 'C:\qa\run\input' 'C:\' $hash } 'broad write mapping rejected'
  Reject { New-QaSandboxXml 'C:\qa\run\input' 'C:\qa\other\logs' $hash } 'unrelated logs mapping rejected'
  Check ((Get-QaSha256Text 'abc') -eq 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad') 'SHA-256 text'
  # The manifest writer uses UTF-8 without a BOM. Prove the decoder contract in
  # memory only; code points keep this test script itself safe for Windows PS 5.1.
  $unicodeInput = 'runtime/' + [char]0x65E5 + [char]0x672C + '.pak'
  $unicodeStatus = '?? a' + [char]0xE7 + [char]0xE3 + 'o.md'
  $unicodeJson = [pscustomobject]@{
    files = @([pscustomobject]@{ path = $unicodeInput }); sourceStatus = @($unicodeStatus)
  } | ConvertTo-Json -Depth 4
  $utf8 = [Text.UTF8Encoding]::new($false)
  $unicodeBytes = $utf8.GetBytes($unicodeJson)
  Check ($unicodeJson.Contains($unicodeInput) -and $unicodeJson.Contains($unicodeStatus)) 'Unicode JSON fixture contains literal non-ASCII text'
  Check ($utf8.GetPreamble().Length -eq 0 -and -not ($unicodeBytes[0] -eq 239 -and $unicodeBytes[1] -eq 187 -and $unicodeBytes[2] -eq 191)) 'manifest round-trip input has no BOM'
  $unicodeRead = $utf8.GetString($unicodeBytes) | ConvertFrom-Json
  Check ($unicodeRead.files[0].path -ceq $unicodeInput) 'UTF-8 preserves manifest input path'
  Check ($unicodeRead.sourceStatus[0] -ceq $unicodeStatus) 'UTF-8 preserves manifest source-status provenance'
  $ansiRead = [Text.Encoding]::GetEncoding(1252).GetString($unicodeBytes) | ConvertFrom-Json
  Check ($ansiRead.files[0].path -cne $unicodeInput -and $ansiRead.sourceStatus[0] -cne $unicodeStatus) 'ANSI decoding is not an acceptable manifest fallback'
  foreach ($name in @('qa-native-ui.ps1', 'qa-native-ui-common.ps1', 'qa-native-ui-guest.ps1', 'qa-native-ui-uia.ps1')) {
    $parseErrors = $null
    $parseTokens = $null
    $parsedScript = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot $name), [ref]$parseTokens, [ref]$parseErrors)
    Check ($parseErrors.Count -eq 0) "PowerShell parser: $name"
    Check (-not ((Get-Content -LiteralPath (Join-Path $PSScriptRoot $name) -Raw) -match '[^\x00-\x7f]')) "ASCII script source is compatible with Windows PowerShell 5.1: $name"
    if ($name -eq 'qa-native-ui-guest.ps1') {
      $manifestAssignments = @($parsedScript.FindAll({
        param($node)
        return ($node -is [Management.Automation.Language.AssignmentStatementAst] -and
          $node.Left -is [Management.Automation.Language.VariableExpressionAst] -and
          $node.Left.VariablePath.UserPath -in @('initialManifest', 'manifest'))
      }, $true))
      Check ($manifestAssignments.Count -eq 2) 'both guest manifest assignments remain independently checked'
      foreach ($target in @('initialManifest', 'manifest')) {
        $assignment = @($manifestAssignments | Where-Object { $_.Left.VariablePath.UserPath -eq $target })
        Check ($assignment.Count -eq 1) "exactly one $target read"
        $reads = @($assignment[0].Right.FindAll({
          param($node)
          return ($node -is [Management.Automation.Language.CommandAst] -and $node.GetCommandName() -eq 'Get-Content')
        }, $true))
        Check ($reads.Count -eq 1) "$target uses one explicit Get-Content read"
        $elements = $reads[0].CommandElements
        $encodings = @(for ($index = 0; $index -lt $elements.Count; $index++) {
          if ($elements[$index] -is [Management.Automation.Language.CommandParameterAst] -and $elements[$index].ParameterName -eq 'Encoding') {
            if ($null -ne $elements[$index].Argument) { $elements[$index].Argument }
            elseif ($index + 1 -lt $elements.Count) { $elements[$index + 1] }
          }
        })
        Check ($encodings.Count -eq 1 -and $encodings[0] -is [Management.Automation.Language.StringConstantExpressionAst] -and $encodings[0].Value -ieq 'UTF8') "$target explicitly decodes UTF-8 independent of host defaults"
      }
    }
  }
  $launcherSource = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'qa-native-ui.ps1') -Raw
  Check ($launcherSource -match 'identitySidecarCount -notin @\(0, 4\)') 'signed helper and release manifest are paired'
  Check ($launcherSource -match 'MCP staging requires the signed helper and release manifest') 'MCP sidecar cannot stage alone'
  Check ($launcherSource -match "Add-QaInput \`$reviewedHelper 'app/code-hangar-elevated.exe'") 'reviewed helper is staged next to the desktop exe'
  Check ($launcherSource -match "Add-QaInput \`$reviewedManifest 'app/code-hangar-release-manifest.json'") 'reviewed release manifest is staged next to the desktop exe'
  Check ($launcherSource -match 'A signing-directory desktop executable requires the matching signed helper') 'signing-directory desktop cannot stage without identity sidecars'
  Check ($launcherSource -match 'must come from the same signing directory') 'signing-directory identity files must share one directory'
  . (Join-Path $PSScriptRoot 'qa-native-ui-uia.ps1')
  $uiaPass = Invoke-QaUiaSelfTest
  Check ($uiaPass -like 'PASS:*') 'UIA helper self-test'
  "PASS: $script:checks pure native-UI launcher checks; no staging, application, Sandbox or registry actions."
  return
}

if ($ExecutableSha256 -notmatch '^[a-fA-F0-9]{64}$' -or $ExpectedCommit -notmatch '^[a-fA-F0-9]{40}$' -or $RuntimeVersion -notmatch '^\d+\.\d+\.\d+\.\d+$') {
  throw 'Provide an explicitly reviewed Executable, its SHA-256, ExpectedCommit, RuntimeDirectory and four-part RuntimeVersion; or use -SelfTest.'
}
$repoRoot = Get-QaLocalPath (Split-Path -Parent $PSScriptRoot)
$identitySidecarCount = @($SignedHelper, $SignedHelperSha256, $ReleaseManifest, $ReleaseManifestSha256).Where({ $_ }).Count
if ($identitySidecarCount -notin @(0, 4)) { throw 'Signed helper and release manifest must be provided together, with SHA-256 values.' }
$mcpSidecarCount = @($SignedMcp, $SignedMcpSha256).Where({ $_ }).Count
if ($mcpSidecarCount -notin @(0, 2)) { throw 'Signed MCP and its SHA-256 must be provided together.' }
if ($mcpSidecarCount -eq 2 -and $identitySidecarCount -ne 4) { throw 'MCP staging requires the signed helper and release manifest.' }
$exe = Get-QaLocalPath $Executable
$allowedTargetExecutables = @("$repoRoot\target\debug\code-hangar-desktop.exe", "$repoRoot\target\release\code-hangar-desktop.exe")
$signingPrefix = "$repoRoot\.local\signing\"
$fromSigningDir = $exe.StartsWith($signingPrefix, [StringComparison]::OrdinalIgnoreCase) -and ((Split-Path $exe -Leaf) -ceq 'code-hangar-desktop.exe')
if ($exe -notin $allowedTargetExecutables -and -not $fromSigningDir) {
  throw 'Only this worktree target/debug, target/release, or .local/signing desktop executable is allowed.'
}
if ($fromSigningDir -and $identitySidecarCount -ne 4) {
  throw 'A signing-directory desktop executable requires the matching signed helper and release manifest.'
}
Assert-QaPathChain $exe -Existing
$runtime = Get-QaLocalPath $RuntimeDirectory
Assert-QaPathChain $runtime -Existing
if ((Split-Path $runtime -Leaf) -notmatch '^\d+\.\d+\.\d+\.\d+$') { throw 'RuntimeDirectory must be an explicit four-part version directory, not a profile or installation root.' }
$runtimeExe = Join-Path $runtime 'msedgewebview2.exe'
Assert-QaPathChain $runtimeExe -Existing
if ((Get-Item -LiteralPath $runtimeExe).VersionInfo.FileVersion -ne $RuntimeVersion) { throw 'The runtime version differs from the explicitly reviewed version.' }
$gitContext = Get-CodeHangarGitContext -RepoRoot $repoRoot
$commitResult = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $gitContext.GitExecutable -Arguments @('rev-parse', 'HEAD')
$currentCommit = $commitResult.Stdout.Trim()
if ($commitResult.ExitCode -ne 0 -or $currentCommit -cne $ExpectedCommit.ToLowerInvariant()) { throw 'The worktree HEAD differs from ExpectedCommit.' }
$statusResult = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $gitContext.GitExecutable -Arguments @('status', '--porcelain=v1', '--untracked-files=all')
if ($statusResult.ExitCode -ne 0) { throw 'Cannot record source status.' }
$sourceStatus = @($statusResult.Stdout -split '\r?\n' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
if ((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ine $ExecutableSha256) { throw 'Executable SHA-256 mismatch.' }
function Get-QaReviewedSidecar {
  param([string]$Path, [string]$Sha256, [string]$ExpectedLeaf)
  if (-not $Path -or -not $Sha256) { throw "Both path and SHA-256 are required for $ExpectedLeaf." }
  if ($Sha256 -notmatch '^[a-fA-F0-9]{64}$') { throw "SHA-256 for $ExpectedLeaf is malformed." }
  $resolved = Get-QaLocalPath $Path
  Assert-QaPathChain $resolved -Existing
  if ((Split-Path $resolved -Leaf) -cne $ExpectedLeaf) { throw "Reviewed sidecar must be named $ExpectedLeaf." }
  $signingPrefix = "$repoRoot\.local\signing\"
  $releaseLeaf = "$repoRoot\target\release\$ExpectedLeaf"
  $underSigning = $resolved.StartsWith($signingPrefix, [StringComparison]::OrdinalIgnoreCase)
  if (-not $underSigning -and $resolved -cne $releaseLeaf) {
    throw "Reviewed $ExpectedLeaf must come from this worktree target/release or .local/signing."
  }
  if ((Get-FileHash -LiteralPath $resolved -Algorithm SHA256).Hash -ine $Sha256) { throw "SHA-256 mismatch for $ExpectedLeaf." }
  return $resolved
}
$reviewedHelper = $null
$reviewedManifest = $null
$reviewedMcp = $null
if ($identitySidecarCount -eq 4) {
  $reviewedHelper = Get-QaReviewedSidecar $SignedHelper $SignedHelperSha256 'code-hangar-elevated.exe'
  $reviewedManifest = Get-QaReviewedSidecar $ReleaseManifest $ReleaseManifestSha256 'code-hangar-release-manifest.json'
}
if ($mcpSidecarCount -eq 2) {
  $reviewedMcp = Get-QaReviewedSidecar $SignedMcp $SignedMcpSha256 'code-hangar-mcp.exe'
}
if ($fromSigningDir) {
  $parentDir = Split-Path $exe -Parent
  if ((Split-Path $reviewedHelper -Parent) -cne $parentDir -or (Split-Path $reviewedManifest -Parent) -cne $parentDir) {
    throw 'Signing-directory desktop, helper and manifest must come from the same signing directory.'
  }
  if ($reviewedMcp -and ((Split-Path $reviewedMcp -Parent) -cne $parentDir)) {
    throw 'Signing-directory MCP must come from the same signing directory as the desktop executable.'
  }
}
$sandboxExe = Join-Path ([Environment]::GetFolderPath('System')) 'WindowsSandbox.exe'
if ($Launch -and -not (Test-Path -LiteralPath $sandboxExe -PathType Leaf)) { throw 'Windows Sandbox is unavailable; this launcher will not enable or install it.' }

$acceptance = Join-Path $repoRoot '.local\acceptance\native-ui'
Assert-QaPathChain $acceptance
if (-not (Test-Path -LiteralPath $acceptance)) { New-QaDirectory $acceptance }
$runId = (Get-Date).ToUniversalTime().ToString('yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N')
$runRoot = Assert-QaChildPath (Join-Path $acceptance $runId) $acceptance
New-QaDirectory $runRoot
$inputRoot = Join-Path $runRoot 'input'
$logsRoot = Join-Path $runRoot 'logs'
foreach ($directory in @($inputRoot, $logsRoot, "$inputRoot\app", "$inputRoot\runtime", "$inputRoot\fixtures")) { New-QaDirectory $directory }
$records = [Collections.Generic.List[object]]::new()
function Add-QaInput([string]$Source, [string]$Relative) {
  Assert-QaRelativeInput $Relative
  Assert-QaPathChain $Source -Existing
  $destination = Assert-QaChildPath (Join-Path $inputRoot $Relative.Replace('/', '\')) $inputRoot
  $parent = Split-Path $destination -Parent
  if (-not (Test-Path -LiteralPath $parent)) { New-QaDirectory $parent }
  Assert-QaPathChain $destination
  $before = (Get-FileHash -LiteralPath $Source -Algorithm SHA256).Hash.ToLowerInvariant()
  [IO.File]::Copy($Source, $destination, $false)
  Assert-QaPathChain $Source -Existing
  Assert-QaPathChain $destination -Existing
  if ((Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash -ine $before -or
      (Get-FileHash -LiteralPath $Source -Algorithm SHA256).Hash -ine $before) { throw 'Input changed while being copied; partial staging is retained, not launched.' }
  $records.Add([pscustomobject]@{ path = $Relative; bytes = (Get-Item -LiteralPath $destination).Length; sha256 = $before })
}
Add-QaInput $exe 'app/code-hangar-desktop.exe'
if ($reviewedHelper) { Add-QaInput $reviewedHelper 'app/code-hangar-elevated.exe' }
if ($reviewedManifest) { Add-QaInput $reviewedManifest 'app/code-hangar-release-manifest.json' }
if ($reviewedMcp) { Add-QaInput $reviewedMcp 'app/code-hangar-mcp.exe' }
foreach ($file in Get-QaTreeFiles $runtime) {
  Add-QaInput $file.FullName ('runtime/' + $file.FullName.Substring($runtime.Length + 1).Replace('\', '/'))
}
# App-local CRT dependencies come only from the reviewed runtime, never arbitrary system directories.
foreach ($dll in @('vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll')) {
  if (Test-Path -LiteralPath (Join-Path $runtime $dll) -PathType Leaf) { Add-QaInput (Join-Path $runtime $dll) "app/$dll" }
}
Add-QaInput (Join-Path $PSScriptRoot 'qa-native-ui-guest.ps1') 'bootstrap.ps1'
Add-QaInput (Join-Path $PSScriptRoot 'qa-native-ui-common.ps1') 'common.ps1'
Add-QaInput (Join-Path $PSScriptRoot 'qa-native-ui-uia.ps1') 'uia.ps1'
$unicodeExample = -join @('a', [char]0xE7, [char]0xE3, 'o, na', [char]0xEF, 've, ', [char]0x65E5, [char]0x672C, [char]0x8A9E)
$fixtures = [ordered]@{
  'README.md' = "# Synthetic native UI acceptance`n`nOnly files under C:\CodeHangarUx\fixtures are test projects. No real projects or AI configurations are mounted.`n`nAdd the Alpha or Beta folder through the normal folder picker. Do not enable startup or file associations.`n"
  'Alpha/README.md' = "# Alpha - synthetic project`n`n## Read and navigate`n`nUnicode: $unicodeExample. [Guide](docs/guide.md).`n`n| Value | Meaning |`n| --- | --- |`n| demo | Synthetic only |`n"
  'Alpha/docs/guide.md' = "# Synthetic guide`n`n[Back](../README.md)`n`n## Editing`n`nChange only these disposable guest files. Existing backend restrictions remain in effect.`n"
  'Alpha/package.json' = "{`"name`":`"synthetic-alpha`",`"version`":`"1.0.0`",`"private`":true,`"description`":`"Disposable native UI fixture`"}`n"
  'Beta/README.md' = "# Beta - another synthetic project`n`nThis second README tests distinguishing file drafts and switching projects.`n"
}
for ($ordinal = 1; $ordinal -le 240; $ordinal++) {
  $fixtures[('Alpha/pagination/item-{0:D3}.md' -f $ordinal)] = "# Pagination item $ordinal`n`nSynthetic file for native tree paging, selection and refresh acceptance.`n"
}
foreach ($entry in $fixtures.GetEnumerator()) {
  $relative = 'fixtures/' + $entry.Key
  $path = Join-Path $inputRoot $relative.Replace('/', '\')
  $parent = Split-Path $path -Parent
  if (-not (Test-Path -LiteralPath $parent)) { New-QaDirectory $parent }
  Write-QaNewText $path $entry.Value
  $records.Add([pscustomobject]@{ path = $relative; bytes = (Get-Item -LiteralPath $path).Length; sha256 = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant() })
}
$manifest = [ordered]@{
  schemaVersion = 1; purpose = 'synthetic-native-ui-only'; applicationIdentifier = 'local.codehangar.ux-acceptance'
  runId = $runId; sourceCommit = $currentCommit; sourceStatus = $sourceStatus
  sourceBuildBinding = 'Caller-reviewed executable hash; source status is provenance, not proof of the build inputs.'
  executableSha256 = $ExecutableSha256.ToLowerInvariant(); runtimeVersion = $RuntimeVersion
  runtimeSource = $runtime; executableSource = $exe; files = @($records.ToArray() | Sort-Object path)
}
Assert-QaManifest ([pscustomobject]$manifest)
$manifestPath = Join-Path $inputRoot 'manifest.json'
Write-QaNewText $manifestPath ($manifest | ConvertTo-Json -Depth 8)
$manifestHash = (Get-FileHash -LiteralPath $manifestPath -Algorithm SHA256).Hash.ToLowerInvariant()
$wsbPath = Join-Path $runRoot 'native-ui.wsb'
Write-QaNewText $wsbPath (New-QaSandboxXml $inputRoot $logsRoot $manifestHash ([bool]$EnableVGpu))
Write-QaNewText (Join-Path $runRoot 'READY.txt') "QA ONLY. Manifest SHA-256: $manifestHash`nNo installer. No release acceptance. No real projects. Review native-ui.wsb and input/manifest.json before opening.`n"
if ($Launch) {
  Assert-QaPathChain $wsbPath -Existing
  Start-Process -FilePath $sandboxExe -ArgumentList ('"' + $wsbPath + '"') -WindowStyle Hidden | Out-Null
  "Sandbox launch requested, not UI acceptance: $runRoot"
} else {
  "Prepared only; nothing launched. Review manifest and WSB: $runRoot"
}
