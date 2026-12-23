#requires -Version 7.0

[CmdletBinding(DefaultParameterSetName = 'Run')]
param(
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')]
  [string]$CliPath,
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')]
  [string]$ExpectedCliSha256,
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')]
  [string]$ExpectedBrokerIdentifier,
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')]
  [string]$FixturePath,
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')]
  [ValidatePattern('^[a-z][a-z0-9]*(?:-[a-z0-9]+)*$')]
  [string]$Profile,
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')]
  [string]$ReceiptPath,
  [Parameter(ParameterSetName = 'Run')]
  [ValidateSet('portable', 'installed')]
  [string]$CliMode = 'portable',
  [Parameter(ParameterSetName = 'Run')]
  [string]$ExpectedInstallDirectory,
  [Parameter(ParameterSetName = 'Run')]
  [ValidateSet('queue-review', 'verify-rejected', 'verify-revoked')]
  [string]$Stage = 'queue-review',
  [Parameter(ParameterSetName = 'Run')]
  [string]$PriorReceiptPath,
  [Parameter(Mandatory = $true, ParameterSetName = 'SelfTest')]
  [switch]$SelfTest
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$script:Utf8NoBom = [System.Text.UTF8Encoding]::new($false)
$script:MaximumCliOutputBytes = 8MB
$script:CliTimeoutMilliseconds = 30000
$script:ExpectedScopes = @(
  'build_plan',
  'execute_plan',
  'read_body',
  'read_graph',
  'read_structure'
)
$script:ExpectedFixtureDirectories = @('.cache', 'dist')
$script:ExpectedFixtureText = [ordered]@{
  'README.md' = (@(
      '# Code Hangar QA synthetic project',
      '',
      'This folder is a deterministic fixture generated with the QA executable pair.',
      'It exists only for the quick test and contains no real user data, credentials or secrets.',
      '',
      '## Files',
      '',
      '- `README.md` introduces the fixture.',
      '- `AGENTS.md` contains local fixture instructions.',
      '- `CONTEXT.md` contains the preview marker.',
      '- `.cache/` and `dist/` contain deliberately regenerable sample output.',
      '',
      'Use this project to add a folder, browse project documents, compare Rendered with Source preview, and queue then reject one CLI cleanup review.',
      'Do not approve or execute that request. Do not delete, move, back up, restore or otherwise mutate files during the quick test.'
    ) -join "`n") + "`n"
  'AGENTS.md' = (@(
      '# Synthetic QA instructions',
      '',
      '- Treat every file in this folder as generated fixture data.',
      '- Keep the test local and offline.',
      '- Do not add credentials, tokens, personal files or account data.',
      '- A CLI cleanup inspection and a queued review are allowed because they change no fixture bytes.',
      '- Reject the queued request. Do not approve, execute, move, back up, restore or delete anything during the quick test.'
    ) -join "`n") + "`n"
  'CONTEXT.md' = (@(
      '# Synthetic project context',
      '',
      'Purpose: verify folder addition, project-document ranking and Markdown preview with synthetic data.',
      '',
      'Expected preview marker: `CODEHANGAR_SYNTHETIC_PREVIEW_OK`',
      '',
      'Expected modes: Rendered and Source.'
    ) -join "`n") + "`n"
  '.cache/rebuildable-index.txt' = (@(
      'CODEHANGAR_QA_REGENERABLE_CACHE',
      'This synthetic cache file can be recreated from the fixed QA fixture.'
    ) -join "`n") + "`n"
  'dist/rebuildable-preview.txt' = (@(
      'CODEHANGAR_QA_REGENERABLE_OUTPUT',
      'This synthetic output file is disposable and contains no source or user data.'
    ) -join "`n") + "`n"
}

function Assert-AcceptanceCondition {
  param(
    [Parameter(Mandatory = $true)][bool]$Condition,
    [Parameter(Mandatory = $true)][string]$Message
  )
  if (-not $Condition) { throw $Message }
}

function Get-AcceptanceBytesSha256 {
  param([Parameter(Mandatory = $true)][byte[]]$Bytes)
  return [System.Convert]::ToHexString(
    [System.Security.Cryptography.SHA256]::HashData($Bytes)
  ).ToLowerInvariant()
}

function Get-AcceptanceTextSha256 {
  param([Parameter(Mandatory = $true)][AllowEmptyString()][string]$Text)
  return Get-AcceptanceBytesSha256 -Bytes $script:Utf8NoBom.GetBytes($Text)
}

function Get-AcceptanceStreamSha256 {
  param([Parameter(Mandatory = $true)][System.IO.Stream]$Stream)
  $Stream.Position = 0
  $sha = [System.Security.Cryptography.SHA256]::Create()
  try {
    return [System.Convert]::ToHexString($sha.ComputeHash($Stream)).ToLowerInvariant()
  } finally {
    $sha.Dispose()
    $Stream.Position = 0
  }
}

function Get-AcceptanceCanonicalPath {
  param([Parameter(Mandatory = $true)][string]$Path)
  if ([string]::IsNullOrWhiteSpace($Path) -or $Path.IndexOf([char]0) -ge 0) {
    throw 'A required path is empty or contains an invalid character.'
  }
  $full = [System.IO.Path]::GetFullPath($Path)
  if ($full.StartsWith('\\?\UNC\', [System.StringComparison]::OrdinalIgnoreCase)) {
    $full = '\\' + $full.Substring(8)
  } elseif ($full.StartsWith('\\?\', [System.StringComparison]::OrdinalIgnoreCase)) {
    $full = $full.Substring(4)
  }
  $root = [System.IO.Path]::GetPathRoot($full)
  if ([string]::IsNullOrWhiteSpace($root) -or $root.StartsWith('\\')) {
    throw 'Acceptance paths must be on a local drive.'
  }
  if ($full.Length -gt $root.Length) { $full = $full.TrimEnd('\', '/') }
  if ($full.Substring($root.Length).Contains(':', [System.StringComparison]::Ordinal)) {
    throw 'Alternate data stream paths are not accepted.'
  }
  $drive = [System.IO.DriveInfo]::new($root)
  if (-not $drive.IsReady -or $drive.DriveType -ne [System.IO.DriveType]::Fixed) {
    throw 'Acceptance paths must be on a ready fixed local drive.'
  }
  return $full
}

function Assert-AcceptanceNoReparseChain {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [switch]$LeafMayBeMissing
  )
  $full = Get-AcceptanceCanonicalPath -Path $Path
  $cursor = $full
  if ($LeafMayBeMissing -and -not (Test-Path -LiteralPath $cursor)) {
    $cursor = [System.IO.Path]::GetDirectoryName($cursor)
  }
  while (-not [string]::IsNullOrWhiteSpace($cursor)) {
    if (-not (Test-Path -LiteralPath $cursor)) {
      throw "A path component does not exist: $cursor"
    }
    $item = Get-Item -LiteralPath $cursor -Force
    if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw "A reparse point is not accepted in this path: $cursor"
    }
    $parent = [System.IO.Directory]::GetParent($cursor)
    if ($null -eq $parent) { break }
    $cursor = $parent.FullName
  }
  return $full
}

function Assert-AcceptanceNoNamedStreams {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $fullPath = [System.IO.Path]::GetFullPath($Path)
  if ($fullPath.StartsWith('\\', [System.StringComparison]::Ordinal)) {
    throw "$Label stream inventory requires a canonical local DOS path."
  }
  try {
    $streams = @(Get-Item `
        -LiteralPath ('\\?\' + $fullPath) `
        -Stream * `
        -Force `
        -ErrorAction Stop)
  } catch {
    throw [System.InvalidOperationException]::new(
      "$Label alternate-data-stream inventory failed: $fullPath",
      $_.Exception
    )
  }
  $named = @($streams | Where-Object { [string]$_.Stream -cne ':$DATA' })
  if ($named.Count -ne 0) { throw "$Label contains an alternate data stream." }
}

function Resolve-AcceptanceRegularFile {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $full = Assert-AcceptanceNoReparseChain -Path $Path
  if (-not [System.IO.File]::Exists($full)) { throw "$Label is not a regular file." }
  Assert-AcceptanceNoNamedStreams -Path $full -Label $Label
  return $full
}

function Test-AcceptancePathWithin {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)][string]$Candidate
  )
  $relative = [System.IO.Path]::GetRelativePath($Root, $Candidate)
  return $relative -ne '..' -and
    -not $relative.StartsWith('..\', [System.StringComparison]::Ordinal) -and
    -not $relative.StartsWith('../', [System.StringComparison]::Ordinal) -and
    -not [System.IO.Path]::IsPathRooted($relative)
}

function Assert-AcceptanceReceiptLocation {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$FixtureRoot
  )
  $full = Get-AcceptanceCanonicalPath -Path $Path
  $helperRoot = Get-AcceptanceCanonicalPath -Path $PSScriptRoot
  if (Test-AcceptancePathWithin -Root $FixtureRoot -Candidate $full) {
    throw 'Receipt paths must be outside the synthetic fixture.'
  }
  if (Test-AcceptancePathWithin -Root $helperRoot -Candidate $full) {
    throw 'Receipt paths must be outside the helper directory and sealed QA pair.'
  }
  return $full
}

function Get-AcceptanceStableFileEvidence {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $full = Resolve-AcceptanceRegularFile -Path $Path -Label $Label
  $stream = [System.IO.FileStream]::new(
    $full,
    [System.IO.FileMode]::Open,
    [System.IO.FileAccess]::Read,
    [System.IO.FileShare]::Read
  )
  try {
    $length = $stream.Length
    $sha256 = Get-AcceptanceStreamSha256 -Stream $stream
    if ($stream.Length -ne $length) { throw "$Label changed while it was read." }
    return [pscustomobject]@{ Path = $full; Bytes = [long]$length; Sha256 = $sha256 }
  } finally {
    $stream.Dispose()
  }
}

function Get-AcceptanceFixtureInventory {
  param([Parameter(Mandatory = $true)][string]$Path)
  $root = Assert-AcceptanceNoReparseChain -Path $Path
  $rootItem = Get-Item -LiteralPath $root -Force
  if (-not $rootItem.PSIsContainer) { throw 'FixturePath must be a directory.' }
  if ([System.IO.Path]::GetFileName($root) -cne 'synthetic-test-project') {
    throw 'FixturePath must be the QA pair synthetic-test-project directory.'
  }
  Assert-AcceptanceNoNamedStreams -Path $root -Label 'The synthetic fixture root'

  $pending = [System.Collections.Generic.Stack[string]]::new()
  $pending.Push($root)
  $directories = [System.Collections.Generic.List[string]]::new()
  $files = [System.Collections.Generic.List[object]]::new()
  while ($pending.Count -ne 0) {
    $directory = $pending.Pop()
    foreach ($child in @(Get-ChildItem -LiteralPath $directory -Force)) {
      if (($child.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw "The synthetic fixture contains a reparse point: $($child.Name)"
      }
      Assert-AcceptanceNoNamedStreams -Path $child.FullName -Label 'A synthetic fixture entry'
      $relative = [System.IO.Path]::GetRelativePath($root, $child.FullName).Replace('\', '/')
      if ($relative -eq '..' -or $relative.StartsWith('../', [System.StringComparison]::Ordinal)) {
        throw 'The synthetic fixture contains an entry outside its root.'
      }
      if ($child.PSIsContainer) {
        $directories.Add($relative)
        $pending.Push($child.FullName)
      } else {
        if ($files.Count -ge 16) { throw 'The synthetic fixture contains too many files.' }
        $evidence = Get-AcceptanceStableFileEvidence -Path $child.FullName -Label "Synthetic fixture file $relative"
        $files.Add([pscustomobject][ordered]@{
            path = $relative
            bytes = $evidence.Bytes
            sha256 = $evidence.Sha256
          })
      }
    }
  }

  $sortedDirectories = @($directories | Sort-Object -CaseSensitive)
  $sortedFiles = @($files | Sort-Object -Property path -CaseSensitive)
  if (($sortedDirectories -join "`n") -cne (($script:ExpectedFixtureDirectories | Sort-Object -CaseSensitive) -join "`n")) {
    throw 'The fixture directory set does not match the generated QA fixture.'
  }
  $expectedPaths = @($script:ExpectedFixtureText.Keys | Sort-Object -CaseSensitive)
  $actualPaths = @($sortedFiles | ForEach-Object { $_.path })
  if (($actualPaths -join "`n") -cne ($expectedPaths -join "`n")) {
    throw 'The fixture file set does not match the generated QA fixture.'
  }
  foreach ($file in $sortedFiles) {
    $expectedBytes = $script:Utf8NoBom.GetBytes([string]$script:ExpectedFixtureText[$file.path])
    $expectedSha256 = Get-AcceptanceBytesSha256 -Bytes $expectedBytes
    if ($file.bytes -ne $expectedBytes.Length -or $file.sha256 -cne $expectedSha256) {
      throw "The synthetic fixture file '$($file.path)' differs from the generated QA fixture."
    }
  }
  [long]$totalBytes = 0
  foreach ($file in $sortedFiles) { $totalBytes += [long]$file.bytes }
  $digestInput = [ordered]@{
    directories = $sortedDirectories
    files = $sortedFiles
  } | ConvertTo-Json -Depth 5 -Compress
  return [pscustomobject]@{
    Path = $root
    DirectoryCount = $sortedDirectories.Count
    Directories = $sortedDirectories
    FileCount = $sortedFiles.Count
    TotalBytes = $totalBytes
    InventorySha256 = Get-AcceptanceTextSha256 -Text $digestInput
    Files = $sortedFiles
  }
}

function Assert-AcceptanceUniqueJsonProperties {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ($Element.ValueKind -eq [System.Text.Json.JsonValueKind]::Object) {
    $seen = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    foreach ($property in $Element.EnumerateObject()) {
      if (-not $seen.Add($property.Name)) { throw "$Label contains duplicate JSON property '$($property.Name)'." }
      Assert-AcceptanceUniqueJsonProperties -Element $property.Value -Label "$Label.$($property.Name)"
    }
  } elseif ($Element.ValueKind -eq [System.Text.Json.JsonValueKind]::Array) {
    $index = 0
    foreach ($child in $Element.EnumerateArray()) {
      Assert-AcceptanceUniqueJsonProperties -Element $child -Label "$Label[$index]"
      $index++
    }
  }
}

function ConvertFrom-AcceptanceStrictJson {
  param(
    [Parameter(Mandatory = $true)][string]$Json,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $document = [System.Text.Json.JsonDocument]::Parse($Json)
  try {
    if ($document.RootElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) {
      throw "$Label must be one JSON object."
    }
    Assert-AcceptanceUniqueJsonProperties -Element $document.RootElement -Label $Label
  } finally {
    $document.Dispose()
  }
  return $Json | ConvertFrom-Json -Depth 100
}

function Invoke-CliProcess {
  param(
    [Parameter(Mandatory = $true)][string]$Executable,
    [Parameter(Mandatory = $true)][AllowEmptyCollection()][string[]]$Arguments
  )
  foreach ($argument in $Arguments) {
    if ($null -eq $argument -or $argument.Length -gt 16384 -or
        $argument.ToCharArray().Where({ [char]::IsControl($_) }).Count -ne 0) {
      throw 'A CLI argument failed the local safety bound.'
    }
  }
  $start = [System.Diagnostics.ProcessStartInfo]::new()
  $start.FileName = $Executable
  $start.WorkingDirectory = [System.IO.Path]::GetDirectoryName($Executable)
  $start.UseShellExecute = $false
  $start.CreateNoWindow = $true
  $start.WindowStyle = [System.Diagnostics.ProcessWindowStyle]::Hidden
  $start.RedirectStandardOutput = $true
  $start.RedirectStandardError = $true
  $start.StandardOutputEncoding = $script:Utf8NoBom
  $start.StandardErrorEncoding = $script:Utf8NoBom
  foreach ($argument in $Arguments) { [void]$start.ArgumentList.Add($argument) }

  $process = [System.Diagnostics.Process]::new()
  $process.StartInfo = $start
  try {
    if (-not $process.Start()) { throw 'The CLI process could not be started.' }
    $stdoutTask = $process.StandardOutput.ReadToEndAsync()
    $stderrTask = $process.StandardError.ReadToEndAsync()
    if (-not $process.WaitForExit($script:CliTimeoutMilliseconds)) {
      try { $process.Kill($true) } catch { }
      throw 'The CLI command exceeded the 30 second acceptance timeout.'
    }
    $stdout = $stdoutTask.GetAwaiter().GetResult()
    $stderr = $stderrTask.GetAwaiter().GetResult()
    if ($script:Utf8NoBom.GetByteCount($stdout) -gt $script:MaximumCliOutputBytes -or
        $script:Utf8NoBom.GetByteCount($stderr) -gt $script:MaximumCliOutputBytes) {
      throw 'The CLI command exceeded the bounded acceptance output size.'
    }
    if ($stderr.Length -ne 0) { throw 'The CLI wrote unexpected text to standard error.' }
    if (-not $stdout.EndsWith("`n", [System.StringComparison]::Ordinal)) {
      throw 'The CLI did not return one newline-terminated JSON document.'
    }
    $json = $stdout.Substring(0, $stdout.Length - 1)
    if ($json.EndsWith("`r", [System.StringComparison]::Ordinal)) {
      $json = $json.Substring(0, $json.Length - 1)
    }
    if ($json.Contains("`n", [System.StringComparison]::Ordinal) -or
        $json.Contains("`r", [System.StringComparison]::Ordinal) -or
        ($json.Length -gt 0 -and $json[0] -eq [char]0xFEFF)) {
      throw 'The CLI returned extra lines or a byte-order marker instead of one JSON document.'
    }
    $envelope = ConvertFrom-AcceptanceStrictJson -Json $json -Label 'The CLI response'
    return [pscustomobject]@{
      ExitCode = $process.ExitCode
      Envelope = $envelope
      StdoutSha256 = Get-AcceptanceTextSha256 -Text $stdout
    }
  } finally {
    $process.Dispose()
  }
}

function Assert-AcceptanceEnvelope {
  param(
    [Parameter(Mandatory = $true)]$Result,
    [Parameter(Mandatory = $true)][string]$ExpectedCommand,
    [Parameter(Mandatory = $true)][int[]]$ExpectedExitCodes,
    [Parameter(Mandatory = $true)][bool]$ExpectedOk
  )
  $envelope = $Result.Envelope
  $expectedProperties = @(
    'schema', 'ok', 'command', 'status', 'requestId', 'clientRequestId',
    'data', 'warnings', 'error'
  ) | Sort-Object -CaseSensitive
  $actualProperties = @($envelope.PSObject.Properties.Name | Sort-Object -CaseSensitive)
  Assert-AcceptanceCondition (($actualProperties -join "`n") -ceq ($expectedProperties -join "`n")) 'The CLI response envelope property set changed.'
  Assert-AcceptanceCondition ([string]$envelope.schema -ceq 'codehangar/cli-response/1') 'The CLI response schema changed.'
  Assert-AcceptanceCondition ([string]$envelope.command -ceq $ExpectedCommand) 'The CLI response command label does not match the invocation.'
  Assert-AcceptanceCondition ($Result.ExitCode -in $ExpectedExitCodes) "The CLI command '$ExpectedCommand' returned an unexpected exit code."
  Assert-AcceptanceCondition ([bool]$envelope.ok -eq $ExpectedOk) "The CLI command '$ExpectedCommand' returned an unexpected ok state."
  Assert-AcceptanceCondition (@($envelope.warnings).Count -eq 0) "The CLI command '$ExpectedCommand' returned a warning that requires review."
  if ($ExpectedOk) {
    Assert-AcceptanceCondition ($Result.ExitCode -eq 0) "The CLI command '$ExpectedCommand' did not exit successfully."
    Assert-AcceptanceCondition ($null -ne $envelope.data -and $null -eq $envelope.error) "The CLI command '$ExpectedCommand' returned an invalid success envelope."
  } else {
    Assert-AcceptanceCondition ($null -eq $envelope.data -and $null -ne $envelope.error) "The CLI command '$ExpectedCommand' returned an invalid failure envelope."
  }
  return $envelope
}

function Add-AcceptanceCommandEvidence {
  param(
    [Parameter(Mandatory = $true)][AllowEmptyCollection()][System.Collections.Generic.List[object]]$List,
    [Parameter(Mandatory = $true)]$Result,
    [Parameter(Mandatory = $true)]$Summary
  )
  $List.Add([pscustomobject][ordered]@{
      command = [string]$Result.Envelope.command
      exitCode = [int]$Result.ExitCode
      ok = [bool]$Result.Envelope.ok
      status = [string]$Result.Envelope.status
      stdoutSha256 = [string]$Result.StdoutSha256
      result = $Summary
    })
}

function Invoke-AcceptanceSuccessCommand {
  param(
    [Parameter(Mandatory = $true)][scriptblock]$Invoker,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$Command
  )
  $result = & $Invoker $Arguments
  [void](Assert-AcceptanceEnvelope -Result $result -ExpectedCommand $Command -ExpectedExitCodes @(0) -ExpectedOk $true)
  return $result
}

function Assert-AcceptanceIdentityAndProject {
  param(
    [Parameter(Mandatory = $true)][scriptblock]$Invoker,
    [Parameter(Mandatory = $true)][string]$ProfileName,
    [Parameter(Mandatory = $true)][string]$FixtureRoot,
    [Parameter(Mandatory = $true)][AllowEmptyCollection()][System.Collections.Generic.List[object]]$Evidence
  )
  $who = Invoke-AcceptanceSuccessCommand -Invoker $Invoker -Arguments @('--profile', $ProfileName, 'whoami') -Command 'whoami'
  $agent = $who.Envelope.data.agent
  Assert-AcceptanceCondition ($null -ne $agent -and [bool]$agent.enabled) 'The CLI profile is not an enabled paired identity.'
  $scopes = @($agent.scopes | ForEach-Object { [string]$_ } | Sort-Object -CaseSensitive)
  Assert-AcceptanceCondition (($scopes -join "`n") -ceq (($script:ExpectedScopes | Sort-Object -CaseSensitive) -join "`n")) 'The CLI profile does not have exactly the five test scopes.'
  $projectIds = @($agent.projectIds)
  Assert-AcceptanceCondition ($projectIds.Count -eq 1 -and [long]$projectIds[0] -gt 0) 'The CLI profile must be restricted to exactly one project.'
  Assert-AcceptanceCondition (-not [bool]$who.Envelope.data.policy.pauseAllAiChanges) 'Pause all AI changes is on; cleanup review cannot be tested.'
  Assert-AcceptanceCondition ([bool]$who.Envelope.data.policy.biggerChangesEnabled) 'Let AI apps make changes is off.'
  Add-AcceptanceCommandEvidence -List $Evidence -Result $who -Summary ([ordered]@{
      enabled = $true; scopeCount = $scopes.Count; projectCount = 1; policyAllowsReviewQueue = $true
    })

  $projects = Invoke-AcceptanceSuccessCommand -Invoker $Invoker -Arguments @('--profile', $ProfileName, 'projects') -Command 'projects'
  $visible = @($projects.Envelope.data.projects)
  Assert-AcceptanceCondition ($visible.Count -eq 1) 'The CLI returned a project set other than the single synthetic fixture.'
  Assert-AcceptanceCondition ([long]$visible[0].id -eq [long]$projectIds[0]) 'The project catalog disagrees with the paired project grant.'
  $visiblePath = Get-AcceptanceCanonicalPath -Path ([string]$visible[0].path)
  Assert-AcceptanceCondition ($visiblePath.Equals($FixtureRoot, [System.StringComparison]::OrdinalIgnoreCase)) 'The paired project is not the supplied synthetic fixture.'
  Add-AcceptanceCommandEvidence -List $Evidence -Result $projects -Summary ([ordered]@{
      projectCount = 1; fixturePathMatched = $true
    })
  return [long]$visible[0].id
}

function Get-AcceptanceNavigationEvidence {
  param(
    [Parameter(Mandatory = $true)][scriptblock]$Invoker,
    [Parameter(Mandatory = $true)][string]$ProfileName,
    [Parameter(Mandatory = $true)][long]$ProjectId,
    [Parameter(Mandatory = $true)][AllowEmptyCollection()][System.Collections.Generic.List[object]]$Evidence
  )
  $itemsByPath = [System.Collections.Generic.Dictionary[string, object]]::new([System.StringComparer]::Ordinal)
  # `.cache` and `dist` are opaque navigation zones by design. Their child files
  # remain in the on-disk custody inventory but need not be disclosed by nav.
  # The `.cache` folder node returned here proves the opaque zone is listed; the
  # review request itself targets README.md (see ReviewTargetNodeId below).
  $nav = Invoke-AcceptanceSuccessCommand -Invoker $Invoker -Arguments @(
    '--profile', $ProfileName, 'nav', '--project-id', $ProjectId.ToString(), '--limit', '500'
  ) -Command 'nav'
  $pageItems = @($nav.Envelope.data.items)
  Assert-AcceptanceCondition (-not [bool]$nav.Envelope.data.hasMore) 'The synthetic root navigation page was unexpectedly truncated.'
  Assert-AcceptanceCondition ([long]$nav.Envelope.data.total -eq $pageItems.Count) 'The synthetic root navigation total disagrees with the returned page.'
  foreach ($item in $pageItems) {
    $relative = ([string]$item.path).Replace('\', '/')
    Assert-AcceptanceCondition (-not [string]::IsNullOrWhiteSpace($relative)) 'Navigation returned an empty fixture path.'
    Assert-AcceptanceCondition (-not $itemsByPath.ContainsKey($relative)) 'Navigation returned a duplicate fixture path.'
    $itemsByPath.Add($relative, $item)
  }
  Add-AcceptanceCommandEvidence -List $Evidence -Result $nav -Summary ([ordered]@{
      parent = 'root'; itemCount = $pageItems.Count; complete = $true; opaqueChildrenRequired = $false
    })

  $expected = @('README.md', 'AGENTS.md', 'CONTEXT.md', '.cache', 'dist') | Sort-Object -CaseSensitive
  $actual = @($itemsByPath.Keys | Sort-Object -CaseSensitive)
  Assert-AcceptanceCondition (($actual -join "`n") -ceq ($expected -join "`n")) 'Navigation did not return exactly the synthetic fixture root.'
  foreach ($required in @('CONTEXT.md', 'README.md', '.cache')) {
    Assert-AcceptanceCondition ($itemsByPath.ContainsKey($required)) "Navigation did not return $required."
    Assert-AcceptanceCondition ([long]$itemsByPath[$required].nodeId -gt 0) "Navigation returned no node id for $required."
  }
  Assert-AcceptanceCondition ([string]$itemsByPath['.cache'].itemKind -ceq 'directory') 'The .cache cleanup target is not a directory.'
  return [pscustomobject]@{
    ContextNodeId = [long]$itemsByPath['CONTEXT.md'].nodeId
    CacheNodeId = [long]$itemsByPath['.cache'].nodeId
    # The review request targets an ordinary file. Code Hangar keeps `.cache` and
    # `dist` as one item each and never queues a move of them, so an inspection of
    # `.cache` answers `retained_items_present`.
    ReviewTargetNodeId = [long]$itemsByPath['README.md'].nodeId
    ItemCount = $actual.Count
  }
}

function Assert-AcceptanceFixtureUnchanged {
  param(
    [Parameter(Mandatory = $true)]$Before,
    [Parameter(Mandatory = $true)][string]$FixtureRoot
  )
  $after = Get-AcceptanceFixtureInventory -Path $FixtureRoot
  if ($after.DirectoryCount -ne $Before.DirectoryCount -or
      $after.FileCount -ne $Before.FileCount -or
      $after.TotalBytes -ne $Before.TotalBytes -or
      $after.InventorySha256 -cne $Before.InventorySha256) {
    throw 'The synthetic fixture inventory or bytes changed during CLI acceptance.'
  }
  return $after
}

function Invoke-AcceptanceQueueReview {
  param(
    [Parameter(Mandatory = $true)][scriptblock]$Invoker,
    [Parameter(Mandatory = $true)][string]$ProfileName,
    [Parameter(Mandatory = $true)][string]$ExpectedBrokerIdentifier,
    [Parameter(Mandatory = $true)][string]$ExpectedBindingMode,
    [Parameter(Mandatory = $true)][string]$ExpectedCredentialAccountPrefix,
    [Parameter(Mandatory = $true)]$Fixture,
    [Parameter(Mandatory = $true)][AllowEmptyCollection()][System.Collections.Generic.List[object]]$Evidence
  )
  $help = Invoke-AcceptanceSuccessCommand -Invoker $Invoker -Arguments @('help') -Command 'help'
  Assert-AcceptanceCondition ([string]$help.Envelope.data.schema -ceq 'codehangar/cli-help/1') 'The CLI help schema changed.'
  Assert-AcceptanceCondition ([string]$help.Envelope.data.brokerBinding.schema -ceq 'codehangar/cli-broker-binding/1') 'The CLI help has no trusted broker binding schema.'
  Assert-AcceptanceCondition ([string]$help.Envelope.data.brokerBinding.appIdentifier -ceq $ExpectedBrokerIdentifier) 'The CLI is bound to a different desktop app identifier.'
  Assert-AcceptanceCondition ([string]$help.Envelope.data.brokerBinding.mode -ceq $ExpectedBindingMode) 'The CLI broker binding mode is unexpected.'
  Assert-AcceptanceCondition ([string]$help.Envelope.data.brokerBinding.credentialBindingSchema -ceq 'codehangar/cli-credential-binding/1') 'The CLI help has no trusted credential binding schema.'
  Assert-AcceptanceCondition ([string]$help.Envelope.data.brokerBinding.credentialAccountPrefix -ceq $ExpectedCredentialAccountPrefix) 'The CLI is bound to a different Credential Manager namespace.'
  $commands = @($help.Envelope.data.commands | ForEach-Object { [string]$_ })
  foreach ($required in @('status', 'whoami', 'capabilities', 'projects', 'nav', 'markdown read', 'requests', 'cleanup inspect', 'cleanup request-review', 'revocation verify')) {
    Assert-AcceptanceCondition ($required -cin $commands) "CLI help does not advertise the required command '$required'."
  }
  Assert-AcceptanceCondition ([string]$help.Envelope.data.machineContract.cleanupExecution -ceq 'unavailable') 'CLI help no longer declares cleanup execution unavailable.'
  Assert-AcceptanceCondition ([string]$help.Envelope.data.machineContract.arbitraryMethodsOrJson -ceq 'rejected') 'CLI help no longer declares arbitrary methods rejected.'
  foreach ($forbidden in @('cleanup approve', 'cleanup reject', 'cleanup execute', 'delete', 'permanent-delete')) {
    Assert-AcceptanceCondition ($forbidden -cnotin $commands) "CLI help unexpectedly advertises '$forbidden'."
  }
  Add-AcceptanceCommandEvidence -List $Evidence -Result $help -Summary ([ordered]@{
      helpSchema = 'codehangar/cli-help/1'; brokerBindingSchema = 'codehangar/cli-broker-binding/1'
      brokerAppIdentifier = $ExpectedBrokerIdentifier; brokerBindingMode = $ExpectedBindingMode
      credentialBindingSchema = 'codehangar/cli-credential-binding/1'; credentialAccountPrefix = $ExpectedCredentialAccountPrefix
      requiredCommandsPresent = $true; cleanupExecution = 'unavailable'
    })

  $status = Invoke-AcceptanceSuccessCommand -Invoker $Invoker -Arguments @('status') -Command 'status'
  Assert-AcceptanceCondition ([string]$status.Envelope.status -ceq 'ok') 'The Connector broker status is not ok.'
  Add-AcceptanceCommandEvidence -List $Evidence -Result $status -Summary ([ordered]@{ broker = 'ok' })

  $projectId = Assert-AcceptanceIdentityAndProject -Invoker $Invoker -ProfileName $ProfileName -FixtureRoot $Fixture.Path -Evidence $Evidence

  $capabilities = Invoke-AcceptanceSuccessCommand -Invoker $Invoker -Arguments @('--profile', $ProfileName, 'capabilities') -Command 'capabilities'
  Assert-AcceptanceCondition ([string]$capabilities.Envelope.data.cliCommands.vocabulary -ceq 'codehangar/cli-help/1') 'Capabilities does not use the CLI help vocabulary.'
  $advertised = @(
    @($capabilities.Envelope.data.cliCommands.direct) +
    @($capabilities.Envelope.data.cliCommands.queued) +
    @($capabilities.Envelope.data.cliCommands.conditional)
  ) | ForEach-Object { [string]$_ }
  foreach ($advertisedCommand in $advertised) {
    Assert-AcceptanceCondition ($advertisedCommand -cin $commands) "Capabilities advertised an unknown CLI command '$advertisedCommand'."
  }
  Assert-AcceptanceCondition ('cleanup inspect' -cin @($capabilities.Envelope.data.cliCommands.direct)) 'Capabilities does not advertise cleanup inspect as direct.'
  Assert-AcceptanceCondition ('cleanup request-review' -cin @($capabilities.Envelope.data.cliCommands.queued)) 'Capabilities does not advertise cleanup request-review as queued.'
  Add-AcceptanceCommandEvidence -List $Evidence -Result $capabilities -Summary ([ordered]@{
      vocabulary = 'codehangar/cli-help/1'; allCommandsKnown = $true; reviewQueueAdvertised = $true
    })

  $navigation = Get-AcceptanceNavigationEvidence -Invoker $Invoker -ProfileName $ProfileName -ProjectId $projectId -Evidence $Evidence
  $markdown = Invoke-AcceptanceSuccessCommand -Invoker $Invoker -Arguments @('--profile', $ProfileName, 'markdown', 'read', '--node-id', $navigation.ContextNodeId.ToString()) -Command 'markdown read'
  Assert-AcceptanceCondition ([string]$markdown.Envelope.data.state -ceq 'ready') 'CONTEXT.md was not ready for source preview.'
  Assert-AcceptanceCondition ([string]$markdown.Envelope.data.mode -ceq 'source') 'The Markdown command did not return source mode.'
  Assert-AcceptanceCondition (-not [bool]$markdown.Envelope.data.truncated) 'The synthetic Markdown source was unexpectedly truncated.'
  Assert-AcceptanceCondition ([string]$markdown.Envelope.data.source -ceq [string]$script:ExpectedFixtureText['CONTEXT.md']) 'The Markdown source bytes do not match the synthetic fixture.'
  Add-AcceptanceCommandEvidence -List $Evidence -Result $markdown -Summary ([ordered]@{
      state = 'ready'; mode = 'source'; markerMatched = $true; truncated = $false
    })

  $requestsBefore = Invoke-AcceptanceSuccessCommand -Invoker $Invoker -Arguments @('--profile', $ProfileName, 'requests') -Command 'requests'
  Assert-AcceptanceCondition (@($requestsBefore.Envelope.data.requests).Count -eq 0) 'The QA profile already has requests; revoke and pair a fresh QA profile before retrying.'
  Add-AcceptanceCommandEvidence -List $Evidence -Result $requestsBefore -Summary ([ordered]@{ requestCount = 0 })

  $inspection = Invoke-AcceptanceSuccessCommand -Invoker $Invoker -Arguments @(
    '--profile', $ProfileName,
    'cleanup', 'inspect',
    '--target-node-id', $navigation.ReviewTargetNodeId.ToString(),
    '--operation', 'move-to-holding',
    '--action-label', 'Review synthetic QA document'
  ) -Command 'cleanup inspect'
  $inspectionData = $inspection.Envelope.data
  Assert-AcceptanceCondition ([string]$inspectionData.schema -ceq 'codehangar/cleanup-inspection/1') 'The cleanup inspection schema changed.'
  Assert-AcceptanceCondition ([bool]$inspectionData.queueEligible) 'The synthetic cleanup inspection is not eligible to queue.'
  Assert-AcceptanceCondition (@($inspectionData.queueBlockers).Count -eq 0) 'The synthetic cleanup inspection returned blockers.'
  Assert-AcceptanceCondition ([string]$inspectionData.modelAdviceAuthority -ceq 'advisory_only') 'The cleanup inspection no longer marks model advice as advisory only.'
  $inspectionId = [string]$inspectionData.inspectionId
  Assert-AcceptanceCondition ($inspectionId -cmatch '^[0-9a-f]{64}$') 'The cleanup inspection did not return a valid one-use capability.'
  Add-AcceptanceCommandEvidence -List $Evidence -Result $inspection -Summary ([ordered]@{
      schema = 'codehangar/cleanup-inspection/1'; queueEligible = $true; blockerCount = 0; modelAdviceAuthority = 'advisory_only'
    })

  $randomBytes = [byte[]]::new(12)
  [System.Security.Cryptography.RandomNumberGenerator]::Fill($randomBytes)
  $clientRequestId = 'owner-qa:{0}:{1}' -f $ProfileName, ([System.Convert]::ToHexString($randomBytes).ToLowerInvariant())
  [System.Array]::Clear($randomBytes, 0, $randomBytes.Length)
  $reviewArguments = @(
    '--profile', $ProfileName,
    'cleanup', 'request-review',
    '--inspection-id', $inspectionId,
    '--client-request-id', $clientRequestId
  )
  $queued = Invoke-AcceptanceSuccessCommand -Invoker $Invoker -Arguments $reviewArguments -Command 'cleanup request-review'
  $queuedData = $queued.Envelope.data
  Assert-AcceptanceCondition ([string]$queued.Envelope.status -ceq 'awaiting_human') 'The cleanup request did not remain awaiting human review.'
  Assert-AcceptanceCondition ([string]$queuedData.schema -ceq 'codehangar/cleanup-review-request/1') 'The cleanup review response schema changed.'
  Assert-AcceptanceCondition ([string]$queuedData.status -ceq 'awaiting_human' -and -not [bool]$queuedData.executed -and -not [bool]$queuedData.replayed) 'The first cleanup review response was not a new, unexecuted human review.'
  $requestId = [string]$queuedData.requestId
  Assert-AcceptanceCondition ($requestId -cmatch '^[1-9][0-9]*$') 'The cleanup review returned an invalid request id.'
  Assert-AcceptanceCondition ([string]$queuedData.clientRequestId -ceq $clientRequestId) 'The cleanup review changed the client request id.'
  Add-AcceptanceCommandEvidence -List $Evidence -Result $queued -Summary ([ordered]@{
      requestCreated = $true; status = 'awaiting_human'; executed = $false; replayed = $false
    })

  $replay = Invoke-AcceptanceSuccessCommand -Invoker $Invoker -Arguments $reviewArguments -Command 'cleanup request-review'
  Assert-AcceptanceCondition ([string]$replay.Envelope.status -ceq 'awaiting_human') 'The exact pending replay changed the public request status.'
  Assert-AcceptanceCondition ([string]$replay.Envelope.data.requestId -ceq $requestId -and
    [string]$replay.Envelope.data.clientRequestId -ceq $clientRequestId -and
    [bool]$replay.Envelope.data.replayed -and
    -not [bool]$replay.Envelope.data.executed) 'The exact pending replay was not idempotent and unexecuted.'
  Add-AcceptanceCommandEvidence -List $Evidence -Result $replay -Summary ([ordered]@{
      sameRequest = $true; status = 'awaiting_human'; executed = $false; replayed = $true
    })
  $inspectionId = $null
  $reviewArguments = $null

  $requestsAfter = Invoke-AcceptanceSuccessCommand -Invoker $Invoker -Arguments @('--profile', $ProfileName, 'requests') -Command 'requests'
  $currentRequests = @($requestsAfter.Envelope.data.requests)
  Assert-AcceptanceCondition ($currentRequests.Count -eq 1) 'The exact replay created an unexpected additional request.'
  Assert-AcceptanceCondition ([string]$currentRequests[0].id -ceq $requestId -and
    [string]$currentRequests[0].method -ceq 'move_to_holding' -and
    [string]$currentRequests[0].status -ceq 'pending') 'The profile request list does not contain exactly the pending synthetic review.'
  Add-AcceptanceCommandEvidence -List $Evidence -Result $requestsAfter -Summary ([ordered]@{
      requestCount = 1; sameRequest = $true; internalStatus = 'pending'
    })

  [void](Assert-AcceptanceFixtureUnchanged -Before $Fixture -FixtureRoot $Fixture.Path)
  return [pscustomobject]@{
    RequestId = $requestId
    ClientRequestId = $clientRequestId
    Status = 'awaiting_human'
    Executed = $false
    PendingReplayVerified = $true
    TerminalReplayVerified = $false
    RequestCount = 1
    NavigationItemCount = $navigation.ItemCount
  }
}

function Read-AcceptancePriorReceipt {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$FixtureRoot,
    [Parameter(Mandatory = $true)][string]$ExpectedStage,
    [Parameter(Mandatory = $true)][string]$ExpectedProfile,
    [Parameter(Mandatory = $true)][string]$ExpectedCliHash,
    [Parameter(Mandatory = $true)][string]$ExpectedBrokerIdentifier,
    [Parameter(Mandatory = $true)][string]$ExpectedBindingMode,
    [Parameter(Mandatory = $true)][string]$ExpectedCredentialAccountPrefix,
    [Parameter(Mandatory = $true)][string]$ExpectedFixtureHash
  )
  $full = Assert-AcceptanceReceiptLocation -Path $Path -FixtureRoot $FixtureRoot
  $full = Resolve-AcceptanceRegularFile -Path $full -Label 'Prior acceptance receipt'
  $bytes = [System.IO.File]::ReadAllBytes($full)
  $receiptSha256 = $null
  try {
    if ($bytes.Length -gt 1MB) { throw 'The prior acceptance receipt is too large.' }
    $receiptSha256 = Get-AcceptanceBytesSha256 -Bytes $bytes
    $json = $script:Utf8NoBom.GetString($bytes)
    $receipt = ConvertFrom-AcceptanceStrictJson -Json $json -Label 'The prior acceptance receipt'
  } finally {
    [System.Array]::Clear($bytes, 0, $bytes.Length)
  }
  Assert-AcceptanceCondition ([string]$receipt.schema -ceq 'codehangar/cli-acceptance/1') 'The prior receipt schema is invalid.'
  Assert-AcceptanceCondition ([string]$receipt.status -ceq 'pass' -and [string]$receipt.stage -ceq $ExpectedStage) 'The prior receipt is not the required successful stage.'
  Assert-AcceptanceCondition ([string]$receipt.profile -ceq $ExpectedProfile) 'The prior receipt belongs to a different profile.'
  Assert-AcceptanceCondition ([string]$receipt.cli.sha256 -ceq $ExpectedCliHash) 'The prior receipt belongs to different CLI bytes.'
  Assert-AcceptanceCondition ([string]$receipt.cli.brokerBinding.schema -ceq 'codehangar/cli-broker-binding/1' -and
    [string]$receipt.cli.brokerBinding.appIdentifier -ceq $ExpectedBrokerIdentifier -and
    [string]$receipt.cli.brokerBinding.mode -ceq $ExpectedBindingMode -and
    [string]$receipt.cli.brokerBinding.credentialBindingSchema -ceq 'codehangar/cli-credential-binding/1' -and
    [string]$receipt.cli.brokerBinding.credentialAccountPrefix -ceq $ExpectedCredentialAccountPrefix) 'The prior receipt belongs to a different CLI broker or credential binding.'
  Assert-AcceptanceCondition ([string]$receipt.fixture.inventorySha256 -ceq $ExpectedFixtureHash) 'The prior receipt belongs to different fixture bytes.'
  Assert-AcceptanceCondition ([string]$receipt.request.id -cmatch '^[1-9][0-9]*$') 'The prior receipt has no safe request id.'
  $clientRequestPattern = '^owner-qa:' + [regex]::Escape($ExpectedProfile) + ':[0-9a-f]{24}$'
  Assert-AcceptanceCondition ([string]$receipt.request.clientRequestId -cmatch $clientRequestPattern) 'The prior receipt has no exact 96-bit request id for this profile.'
  return [pscustomobject]@{
    FullPath = $full
    Sha256 = $receiptSha256
    Value = $receipt
  }
}

function Invoke-AcceptanceVerifyRejected {
  param(
    [Parameter(Mandatory = $true)][scriptblock]$Invoker,
    [Parameter(Mandatory = $true)][string]$ProfileName,
    [Parameter(Mandatory = $true)]$Fixture,
    [Parameter(Mandatory = $true)]$PriorReceipt,
    [Parameter(Mandatory = $true)][AllowEmptyCollection()][System.Collections.Generic.List[object]]$Evidence
  )
  $status = Invoke-AcceptanceSuccessCommand -Invoker $Invoker -Arguments @('status') -Command 'status'
  Assert-AcceptanceCondition ([string]$status.Envelope.status -ceq 'ok') 'The Connector broker status is not ok.'
  Add-AcceptanceCommandEvidence -List $Evidence -Result $status -Summary ([ordered]@{ broker = 'ok' })
  [void](Assert-AcceptanceIdentityAndProject -Invoker $Invoker -ProfileName $ProfileName -FixtureRoot $Fixture.Path -Evidence $Evidence)
  $requests = Invoke-AcceptanceSuccessCommand -Invoker $Invoker -Arguments @('--profile', $ProfileName, 'requests') -Command 'requests'
  $items = @($requests.Envelope.data.requests)
  Assert-AcceptanceCondition ($items.Count -eq [int]$PriorReceipt.Value.request.requestCount) 'The request count changed after human rejection.'
  $matches = @($items | Where-Object { [string]$_.id -ceq [string]$PriorReceipt.Value.request.id })
  Assert-AcceptanceCondition ($matches.Count -eq 1 -and [string]$matches[0].method -ceq 'move_to_holding' -and [string]$matches[0].status -ceq 'rejected') 'The synthetic cleanup request is not rejected or is no longer unique.'
  Add-AcceptanceCommandEvidence -List $Evidence -Result $requests -Summary ([ordered]@{
      requestCount = $items.Count; sameRequest = $true; internalStatus = 'rejected'; executed = $false
    })
  [void](Assert-AcceptanceFixtureUnchanged -Before $Fixture -FixtureRoot $Fixture.Path)
  return [pscustomobject]@{
    RequestId = [string]$PriorReceipt.Value.request.id
    ClientRequestId = [string]$PriorReceipt.Value.request.clientRequestId
    Status = 'rejected'
    Executed = $false
    PendingReplayVerified = $false
    TerminalReplayVerified = $false
    RequestCount = $items.Count
  }
}

function Invoke-AcceptanceVerifyRevoked {
  param(
    [Parameter(Mandatory = $true)][scriptblock]$Invoker,
    [Parameter(Mandatory = $true)][string]$ProfileName,
    [Parameter(Mandatory = $true)]$Fixture,
    [Parameter(Mandatory = $true)]$PriorReceipt,
    [Parameter(Mandatory = $true)][AllowEmptyCollection()][System.Collections.Generic.List[object]]$Evidence
  )
  $status = Invoke-AcceptanceSuccessCommand -Invoker $Invoker -Arguments @('status') -Command 'status'
  Assert-AcceptanceCondition ([string]$status.Envelope.status -ceq 'ok') 'The Connector broker status is not ok after profile revocation.'
  Add-AcceptanceCommandEvidence -List $Evidence -Result $status -Summary ([ordered]@{ broker = 'ok' })

  $proof = Invoke-AcceptanceSuccessCommand -Invoker $Invoker -Arguments @(
    '--profile', $ProfileName,
    'revocation', 'verify',
    '--request-id', [string]$PriorReceipt.Value.request.id,
    '--client-request-id', [string]$PriorReceipt.Value.request.clientRequestId
  ) -Command 'revocation verify'
  $attestation = $proof.Envelope.data
  $expectedProperties = @(
    'authorityEpochAdvancedExactlyOnce', 'executed', 'inspectionConsumed',
    'liveReadGrants', 'requestMatched', 'requestRejected', 'revocationAuditRecorded',
    'revoked', 'schema'
  ) | Sort-Object -CaseSensitive
  $actualProperties = @($attestation.PSObject.Properties.Name | Sort-Object -CaseSensitive)
  Assert-AcceptanceCondition (($actualProperties -join "`n") -ceq ($expectedProperties -join "`n")) 'The server revocation attestation exposed unexpected fields or omitted required proof.'
  foreach ($booleanProperty in @(
      'authorityEpochAdvancedExactlyOnce', 'executed', 'inspectionConsumed',
      'requestMatched', 'requestRejected', 'revocationAuditRecorded', 'revoked'
    )) {
    Assert-AcceptanceCondition ($attestation.$booleanProperty -is [bool]) "The server revocation attestation field '$booleanProperty' is not a JSON boolean."
  }
  Assert-AcceptanceCondition (($attestation.liveReadGrants -is [int]) -or
    ($attestation.liveReadGrants -is [long])) 'The server revocation attestation liveReadGrants field is not a JSON integer.'
  Assert-AcceptanceCondition ([string]$attestation.schema -ceq 'codehangar/cli-revocation-attestation/1') 'The server revocation attestation schema changed.'
  Assert-AcceptanceCondition ([bool]$attestation.revoked -and
    [bool]$attestation.requestMatched -and
    [bool]$attestation.inspectionConsumed -and
    [bool]$attestation.requestRejected -and
    -not [bool]$attestation.executed -and
    [bool]$attestation.authorityEpochAdvancedExactlyOnce -and
    [int]$attestation.liveReadGrants -eq 0 -and
    [bool]$attestation.revocationAuditRecorded) 'The broker did not prove the exact rejected request and complete server-side revocation.'
  Add-AcceptanceCommandEvidence -List $Evidence -Result $proof -Summary ([ordered]@{
      exactRequestProof = $true; rejected = $true; executed = $false
      authorityEpochAdvancedExactlyOnce = $true; liveReadGrants = 0; revocationAuditRecorded = $true
    })

  $who = & $Invoker @('--profile', $ProfileName, 'whoami')
  $whoEnvelope = Assert-AcceptanceEnvelope -Result $who -ExpectedCommand 'whoami' -ExpectedExitCodes @(10) -ExpectedOk $false
  Assert-AcceptanceCondition ([string]$whoEnvelope.error.code -ceq 'authentication_required') 'The local CLI credential is still present or the credential check was not the expected absence.'
  Add-AcceptanceCommandEvidence -List $Evidence -Result $who -Summary ([ordered]@{
      localCredentialAbsent = $true; errorCode = 'authentication_required'
    })
  [void](Assert-AcceptanceFixtureUnchanged -Before $Fixture -FixtureRoot $Fixture.Path)
  return [pscustomobject]@{
    RequestId = [string]$PriorReceipt.Value.request.id
    ClientRequestId = [string]$PriorReceipt.Value.request.clientRequestId
    Status = 'rejected'
    Executed = $false
    PendingReplayVerified = $false
    TerminalReplayVerified = $false
    RequestCount = [int]$PriorReceipt.Value.request.requestCount
  }
}

function Open-AcceptanceReceiptReservation {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$FixtureRoot
  )
  $full = Assert-AcceptanceReceiptLocation -Path $Path -FixtureRoot $FixtureRoot
  $parent = [System.IO.Path]::GetDirectoryName($full)
  [void](Assert-AcceptanceNoReparseChain -Path $parent)
  return [pscustomobject]@{
    Path = $full
    Stream = [System.IO.FileStream]::new(
      $full,
      [System.IO.FileMode]::CreateNew,
      [System.IO.FileAccess]::Write,
      [System.IO.FileShare]::None
    )
  }
}

function Write-AcceptanceReservedReceipt {
  param(
    [Parameter(Mandatory = $true)][System.IO.FileStream]$Stream,
    [Parameter(Mandatory = $true)]$Value
  )
  $json = ($Value | ConvertTo-Json -Depth 16) + "`n"
  $bytes = $script:Utf8NoBom.GetBytes($json)
  try {
    $Stream.SetLength(0)
    $Stream.Position = 0
    $Stream.Write($bytes, 0, $bytes.Length)
    $Stream.Flush($true)
  } finally {
    [System.Array]::Clear($bytes, 0, $bytes.Length)
  }
}

function New-AcceptancePassReceipt {
  param(
    [Parameter(Mandatory = $true)][string]$CurrentStage,
    [Parameter(Mandatory = $true)][string]$ProfileName,
    [Parameter(Mandatory = $true)][string]$CliFileName,
    [Parameter(Mandatory = $true)][string]$CliHash,
    [Parameter(Mandatory = $true)][string]$BrokerAppIdentifier,
    [Parameter(Mandatory = $true)][string]$BrokerBindingMode,
    [Parameter(Mandatory = $true)][string]$CredentialAccountPrefix,
    [Parameter(Mandatory = $true)][string]$CurrentCliMode,
    [Parameter(Mandatory = $true)]$InstalledResolution,
    [Parameter(Mandatory = $true)]$Fixture,
    [Parameter(Mandatory = $true)]$Request,
    [Parameter(Mandatory = $true)][AllowEmptyCollection()][System.Collections.Generic.List[object]]$Evidence,
    $PriorReceipt
  )
  $next = switch ($CurrentStage) {
    'queue-review' {
      'In Code Hangar, inspect this one synthetic request and choose Reject. Do not approve it. Then run this helper with -Stage verify-rejected and -PriorReceiptPath pointing to this receipt.'
    }
    'verify-rejected' {
      'In Code Hangar, turn off "Let AI apps make changes", then revoke the CLI profile. Run this helper with -Stage verify-revoked and -PriorReceiptPath pointing to this receipt.'
    }
    'verify-revoked' {
      'Keep this receipt with the QA evidence. The automated CLI portion is complete; finish the visual and native checks in the guide.'
    }
  }
  return [ordered]@{
    schema = 'codehangar/cli-acceptance/1'
    status = 'pass'
    stage = $CurrentStage
    createdAtUtc = [DateTimeOffset]::UtcNow.ToString('o')
    profile = $ProfileName
    cli = [ordered]@{
      fileName = $CliFileName
      sha256 = $CliHash
      mode = $CurrentCliMode
      brokerBinding = [ordered]@{
        schema = 'codehangar/cli-broker-binding/1'
        appIdentifier = $BrokerAppIdentifier
        mode = $BrokerBindingMode
        credentialBindingSchema = 'codehangar/cli-credential-binding/1'
        credentialAccountPrefix = $CredentialAccountPrefix
      }
      installedResolution = $InstalledResolution
    }
    fixture = [ordered]@{
      name = 'synthetic-test-project'
      directoryCount = $Fixture.DirectoryCount
      fileCount = $Fixture.FileCount
      totalBytes = $Fixture.TotalBytes
      inventorySha256 = $Fixture.InventorySha256
      unchanged = $true
    }
    request = [ordered]@{
      id = [string]$Request.RequestId
      clientRequestId = [string]$Request.ClientRequestId
      status = [string]$Request.Status
      executed = [bool]$Request.Executed
      pendingReplayVerified = [bool]$Request.PendingReplayVerified
      terminalReplayVerified = [bool]$Request.TerminalReplayVerified
      requestCount = [int]$Request.RequestCount
    }
    commands = @($Evidence)
    redaction = [ordered]@{
      argumentsIncluded = $false
      rawResultsIncluded = $false
      pathsIncluded = $false
      markdownBodyIncluded = $false
      inspectionCapabilityIncluded = $false
      credentialsReadByHelper = $false
    }
    priorReceiptSha256 = $(if ($null -eq $PriorReceipt) { $null } else { [string]$PriorReceipt.Sha256 })
    nextHumanAction = $next
  }
}

function Invoke-CliAcceptanceSelfTest {
  $testRoot = Join-Path ([System.IO.Path]::GetTempPath()) ('.codehangar-cli-selftest-{0}' -f [guid]::NewGuid().ToString('N'))
  $fixture = Join-Path $testRoot 'synthetic-test-project'
  $receiptPath = Join-Path $testRoot 'receipt.json'
  try {
    [void][System.IO.Directory]::CreateDirectory((Join-Path $fixture '.cache'))
    [void][System.IO.Directory]::CreateDirectory((Join-Path $fixture 'dist'))
    foreach ($relative in $script:ExpectedFixtureText.Keys) {
      $destination = Join-Path $fixture $relative
      [System.IO.File]::WriteAllText($destination, [string]$script:ExpectedFixtureText[$relative], $script:Utf8NoBom)
    }
    $before = Get-AcceptanceFixtureInventory -Path $fixture
    Assert-AcceptanceCondition ($before.FileCount -eq 5 -and $before.DirectoryCount -eq 2 -and $before.InventorySha256 -cmatch '^[0-9a-f]{64}$') 'Fixture inventory self-test failed.'

    # Exercise the complete queue workflow with a deterministic in-memory CLI
    # transcript. This never launches the real app, reads a credential or opens
    # a broker, but it proves ID discovery and every response assertion together.
    $fakeState = [pscustomobject]@{
      RequestReviewCalls = 0
      RequestStatus = 'pending'
      Revoked = $false
      RevocationProofValid = $false
      MalformedRevocationProofTypes = $false
      ClientRequestId = $null
      CredentialAccountPrefix = 'automation-cli/v1/qa/local.codehangar.qa-cli-selftest/'
    }
    $fakeProjectId = 7001L
    $fakeFixtureRoot = $before.Path
    $fakeScopes = @($script:ExpectedScopes)
    $fakeContextSource = [string]$script:ExpectedFixtureText['CONTEXT.md']
    $fakeInvoker = {
      param([string[]]$Arguments)
      $offset = 0
      if ($Arguments.Count -ge 2 -and $Arguments[0] -ceq '--profile') { $offset = 2 }
      $verb = [string]$Arguments[$offset]
      $subverb = if ($Arguments.Count -gt ($offset + 1)) { [string]$Arguments[$offset + 1] } else { '' }
      $command = switch ($verb) {
        'markdown' { 'markdown read' }
        'cleanup' { "cleanup $subverb" }
        'revocation' { "revocation $subverb" }
        default { $verb }
      }
      if ($command -ceq 'whoami' -and $fakeState.Revoked) {
        return [pscustomobject]@{
          ExitCode = 10
          StdoutSha256 = ('9' * 64)
          Envelope = [pscustomobject][ordered]@{
            schema = 'codehangar/cli-response/1'
            ok = $false
            command = 'whoami'
            status = 'failed'
            requestId = $null
            clientRequestId = $null
            data = $null
            warnings = @()
            error = [pscustomobject][ordered]@{ code = 'authentication_required'; message = 'Synthetic refusal.'; retryable = $false }
          }
        }
      }
      if ($command -ceq 'revocation verify') {
        $requestIndex = [Array]::IndexOf($Arguments, '--request-id')
        $clientIndex = [Array]::IndexOf($Arguments, '--client-request-id')
        $proofMatches = $requestIndex -ge 0 -and $clientIndex -ge 0 -and
          [string]$Arguments[$requestIndex + 1] -ceq '41' -and
          [string]$Arguments[$clientIndex + 1] -ceq [string]$fakeState.ClientRequestId
        if (-not $fakeState.RevocationProofValid -or -not $proofMatches) {
          return [pscustomobject]@{
            ExitCode = 10
            StdoutSha256 = ('8' * 64)
            Envelope = [pscustomobject][ordered]@{
              schema = 'codehangar/cli-response/1'
              ok = $false
              command = 'revocation verify'
              status = 'failed'
              requestId = $null
              clientRequestId = $null
              data = $null
              warnings = @()
              error = [pscustomobject][ordered]@{ code = 'request_refused'; message = 'Synthetic generic refusal.'; retryable = $false }
            }
          }
        }
      }
      $status = 'ok'
      $clientRequestId = $null
      $data = switch ($command) {
        'help' {
          [ordered]@{
            schema = 'codehangar/cli-help/1'
            brokerBinding = [ordered]@{
              schema = 'codehangar/cli-broker-binding/1'
              appIdentifier = 'local.codehangar.qa-cli-selftest'
              mode = 'qa-compile-time'
              credentialBindingSchema = 'codehangar/cli-credential-binding/1'
              credentialAccountPrefix = $fakeState.CredentialAccountPrefix
            }
            commands = @('help', 'status', 'whoami', 'capabilities', 'projects', 'nav', 'markdown read', 'requests', 'cleanup inspect', 'cleanup request-review', 'revocation verify')
            machineContract = [ordered]@{ cleanupExecution = 'unavailable'; arbitraryMethodsOrJson = 'rejected' }
          }
        }
        'status' { [ordered]@{ state = 'ready' } }
        'whoami' {
          [ordered]@{
            agent = [ordered]@{ id = 81; name = 'Synthetic self-test'; scopes = $fakeScopes; projectIds = @($fakeProjectId); enabled = $true }
            policy = [ordered]@{ pauseAllAiChanges = $false; biggerChangesEnabled = $true }
          }
        }
        'projects' {
          [ordered]@{ projects = @([ordered]@{ id = $fakeProjectId; name = 'synthetic-test-project'; path = $fakeFixtureRoot }) }
        }
        'capabilities' {
          [ordered]@{
            cliCommands = [ordered]@{
              vocabulary = 'codehangar/cli-help/1'
              direct = @('status', 'whoami', 'capabilities', 'projects', 'nav', 'markdown read', 'requests', 'cleanup inspect')
              queued = @('cleanup request-review')
              conditional = @()
            }
          }
        }
        'nav' {
          [ordered]@{
            items = @(
              [ordered]@{ id = 7101; projectId = $fakeProjectId; nodeId = 7101; path = 'README.md'; itemKind = 'file' },
              [ordered]@{ id = 7102; projectId = $fakeProjectId; nodeId = 7102; path = 'AGENTS.md'; itemKind = 'file' },
              [ordered]@{ id = 7103; projectId = $fakeProjectId; nodeId = 7103; path = 'CONTEXT.md'; itemKind = 'file' },
              [ordered]@{ id = 7104; projectId = $fakeProjectId; nodeId = 7104; path = '.cache'; itemKind = 'directory' },
              [ordered]@{ id = 7105; projectId = $fakeProjectId; nodeId = 7105; path = 'dist'; itemKind = 'directory' }
            )
            total = 5
            hasMore = $false
          }
        }
        'markdown read' {
          [ordered]@{ state = 'ready'; mode = 'source'; truncated = $false; source = $fakeContextSource }
        }
        'requests' {
          if ($fakeState.RequestReviewCalls -eq 0) {
            [ordered]@{ requests = @() }
          } else {
            [ordered]@{ requests = @([ordered]@{ id = 41; method = 'move_to_holding'; status = $fakeState.RequestStatus; createdAt = '2026-01-01T00:00:00Z'; resolvedAt = $null }) }
          }
        }
        'cleanup inspect' {
          [ordered]@{
            schema = 'codehangar/cleanup-inspection/1'
            queueEligible = $true
            queueBlockers = @()
            modelAdviceAuthority = 'advisory_only'
            inspectionId = ('a' * 64)
          }
        }
        'cleanup request-review' {
          $fakeState.RequestReviewCalls++
          $clientIndex = [Array]::IndexOf($Arguments, '--client-request-id')
          if ($clientIndex -lt 0) { throw 'Synthetic CLI transcript did not receive a client request id.' }
          $clientRequestId = [string]$Arguments[$clientIndex + 1]
          $fakeState.ClientRequestId = $clientRequestId
          $status = 'awaiting_human'
          [ordered]@{
            schema = 'codehangar/cleanup-review-request/1'
            status = 'awaiting_human'
            requestId = '41'
            clientRequestId = $clientRequestId
            replayed = ($fakeState.RequestReviewCalls -gt 1)
            executed = $false
          }
        }
        'revocation verify' {
          [ordered]@{
            schema = 'codehangar/cli-revocation-attestation/1'
            revoked = $(if ($fakeState.MalformedRevocationProofTypes) { 'true' } else { $true })
            requestMatched = $true
            inspectionConsumed = $true
            requestRejected = $true
            executed = $false
            authorityEpochAdvancedExactlyOnce = $true
            liveReadGrants = $(if ($fakeState.MalformedRevocationProofTypes) { '0' } else { 0 })
            revocationAuditRecorded = $true
          }
        }
        default { throw "Unexpected synthetic CLI command: $command" }
      }
      return [pscustomobject]@{
        ExitCode = 0
        StdoutSha256 = ('0' * 64)
        Envelope = [pscustomobject][ordered]@{
          schema = 'codehangar/cli-response/1'
          ok = $true
          command = $command
          status = $status
          requestId = 'synthetic-broker-request'
          clientRequestId = $clientRequestId
          data = [pscustomobject]$data
          warnings = @()
          error = $null
        }
      }
    }.GetNewClosure()
    $bindingMismatchRejected = $false
    try {
      $mismatchEvidence = [System.Collections.Generic.List[object]]::new()
      [void](Invoke-AcceptanceQueueReview -Invoker $fakeInvoker -ProfileName 'qa-cli' `
          -ExpectedBrokerIdentifier 'local.codehangar.desktop' `
          -ExpectedBindingMode 'production-fixed' -ExpectedCredentialAccountPrefix 'automation-cli/v1/' `
          -Fixture $before -Evidence $mismatchEvidence)
    } catch { $bindingMismatchRejected = $true }
    Assert-AcceptanceCondition $bindingMismatchRejected 'A production/QA broker identifier mismatch was not rejected.'

    $credentialMismatchRejected = $false
    try {
      $mismatchEvidence = [System.Collections.Generic.List[object]]::new()
      [void](Invoke-AcceptanceQueueReview -Invoker $fakeInvoker -ProfileName 'qa-cli' `
          -ExpectedBrokerIdentifier 'local.codehangar.qa-cli-selftest' `
          -ExpectedBindingMode 'qa-compile-time' -ExpectedCredentialAccountPrefix 'automation-cli/v1/' `
          -Fixture $before -Evidence $mismatchEvidence)
    } catch { $credentialMismatchRejected = $true }
    Assert-AcceptanceCondition $credentialMismatchRejected 'A QA/production Credential Manager namespace mismatch was not rejected.'

    $fakeEvidence = [System.Collections.Generic.List[object]]::new()
    $fakeRequest = Invoke-AcceptanceQueueReview -Invoker $fakeInvoker -ProfileName 'qa-cli' `
      -ExpectedBrokerIdentifier 'local.codehangar.qa-cli-selftest' `
      -ExpectedBindingMode 'qa-compile-time' `
      -ExpectedCredentialAccountPrefix 'automation-cli/v1/qa/local.codehangar.qa-cli-selftest/' `
      -Fixture $before -Evidence $fakeEvidence
    Assert-AcceptanceCondition ($fakeRequest.Status -ceq 'awaiting_human' -and -not $fakeRequest.Executed -and $fakeRequest.PendingReplayVerified -and -not $fakeRequest.TerminalReplayVerified -and $fakeRequest.RequestCount -eq 1) 'Complete queue workflow self-test failed.'
    Assert-AcceptanceCondition ($fakeState.RequestReviewCalls -eq 2 -and $fakeEvidence.Count -ge 12) 'Complete queue workflow did not exercise its idempotent replay and command evidence.'
    $fakeReceipt = New-AcceptancePassReceipt -CurrentStage 'queue-review' -ProfileName 'qa-cli' `
      -CliFileName 'code-hangar.exe' -CliHash ('1' * 64) `
      -BrokerAppIdentifier 'local.codehangar.qa-cli-selftest' -BrokerBindingMode 'qa-compile-time' `
      -CredentialAccountPrefix 'automation-cli/v1/qa/local.codehangar.qa-cli-selftest/' `
      -CurrentCliMode 'portable' -InstalledResolution ([ordered]@{ checked = $false }) `
      -Fixture $before -Request $fakeRequest -Evidence $fakeEvidence -PriorReceipt $null
    $fakeReceiptJson = $fakeReceipt | ConvertTo-Json -Depth 16 -Compress
    Assert-AcceptanceCondition (-not $fakeReceiptJson.Contains('inspectionId', [System.StringComparison]::OrdinalIgnoreCase)) 'The redacted receipt retained an inspection capability.'
    Assert-AcceptanceCondition (-not $fakeReceiptJson.Contains($fakeFixtureRoot, [System.StringComparison]::OrdinalIgnoreCase)) 'The redacted receipt retained an absolute fixture path.'
    Assert-AcceptanceCondition (-not $fakeReceiptJson.Contains('CODEHANGAR_SYNTHETIC_PREVIEW_OK', [System.StringComparison]::Ordinal)) 'The redacted receipt retained Markdown content.'

    # Preserve leading/trailing JSON whitespace so this proves the returned
    # digest covers the exact parsed bytes rather than a normalized reserialization.
    $priorReceiptPath = Join-Path $testRoot 'prior-receipt.json'
    $priorReceiptJson = " `r`n" + $fakeReceiptJson + "`r`n  "
    $priorReceiptBytes = $script:Utf8NoBom.GetBytes($priorReceiptJson)
    try {
      [System.IO.File]::WriteAllBytes($priorReceiptPath, $priorReceiptBytes)
      $expectedPriorReceiptSha256 = [System.Convert]::ToHexString(
        [System.Security.Cryptography.SHA256]::HashData($priorReceiptBytes)
      ).ToLowerInvariant()
      $readPriorReceipt = & {
        function Get-FileHash { throw 'Read-AcceptancePriorReceipt reopened the receipt path.' }
        Read-AcceptancePriorReceipt -Path $priorReceiptPath -FixtureRoot $fixture `
          -ExpectedStage 'queue-review' -ExpectedProfile 'qa-cli' -ExpectedCliHash ('1' * 64) `
          -ExpectedBrokerIdentifier 'local.codehangar.qa-cli-selftest' `
          -ExpectedBindingMode 'qa-compile-time' `
          -ExpectedCredentialAccountPrefix 'automation-cli/v1/qa/local.codehangar.qa-cli-selftest/' `
          -ExpectedFixtureHash $before.InventorySha256
      }
      Assert-AcceptanceCondition ([string]$readPriorReceipt.Sha256 -ceq $expectedPriorReceiptSha256) 'The prior receipt digest was not computed from the exact parsed bytes.'
      Assert-AcceptanceCondition ([string]$readPriorReceipt.Value.profile -ceq 'qa-cli' -and
        [string]$readPriorReceipt.Value.request.id -ceq [string]$fakeRequest.RequestId -and
        [string]$readPriorReceipt.Value.request.clientRequestId -ceq [string]$fakeRequest.ClientRequestId) 'The prior receipt byte-binding self-test did not parse the expected receipt.'
    } finally {
      [System.Array]::Clear($priorReceiptBytes, 0, $priorReceiptBytes.Length)
    }

    $fakePrior = [pscustomobject]@{
      Sha256 = ('2' * 64)
      Value = [pscustomobject]@{
        request = [pscustomobject]@{
          id = $fakeRequest.RequestId
          clientRequestId = $fakeRequest.ClientRequestId
          requestCount = $fakeRequest.RequestCount
        }
      }
    }
    $fakeState.RequestStatus = 'rejected'
    $rejectedEvidence = [System.Collections.Generic.List[object]]::new()
    $rejectedResult = Invoke-AcceptanceVerifyRejected -Invoker $fakeInvoker -ProfileName 'qa-cli' -Fixture $before -PriorReceipt $fakePrior -Evidence $rejectedEvidence
    Assert-AcceptanceCondition ($rejectedResult.Status -ceq 'rejected' -and -not $rejectedResult.Executed -and -not $rejectedResult.PendingReplayVerified -and -not $rejectedResult.TerminalReplayVerified -and $rejectedEvidence.Count -eq 4) 'Rejected-request verification self-test failed.'
    $fakeState.Revoked = $true
    $authenticationOnlyRejected = $false
    try {
      $invalidRevocationEvidence = [System.Collections.Generic.List[object]]::new()
      [void](Invoke-AcceptanceVerifyRevoked -Invoker $fakeInvoker -ProfileName 'qa-cli' -Fixture $before -PriorReceipt $fakePrior -Evidence $invalidRevocationEvidence)
    } catch { $authenticationOnlyRejected = $true }
    Assert-AcceptanceCondition $authenticationOnlyRejected 'A missing local credential alone was incorrectly accepted as server-side revocation proof.'
    $fakeState.RevocationProofValid = $true
    $fakeState.MalformedRevocationProofTypes = $true
    $malformedTypesRejected = $false
    try {
      $invalidRevocationEvidence = [System.Collections.Generic.List[object]]::new()
      [void](Invoke-AcceptanceVerifyRevoked -Invoker $fakeInvoker -ProfileName 'qa-cli' -Fixture $before -PriorReceipt $fakePrior -Evidence $invalidRevocationEvidence)
    } catch { $malformedTypesRejected = $true }
    Assert-AcceptanceCondition $malformedTypesRejected 'String values were incorrectly coerced into a valid server revocation attestation.'
    $fakeState.MalformedRevocationProofTypes = $false
    $revokedEvidence = [System.Collections.Generic.List[object]]::new()
    $revokedResult = Invoke-AcceptanceVerifyRevoked -Invoker $fakeInvoker -ProfileName 'qa-cli' -Fixture $before -PriorReceipt $fakePrior -Evidence $revokedEvidence
    Assert-AcceptanceCondition ($revokedResult.Status -ceq 'rejected' -and -not $revokedResult.Executed -and -not $revokedResult.PendingReplayVerified -and -not $revokedResult.TerminalReplayVerified -and $revokedEvidence.Count -eq 3) 'Revoked-profile verification self-test failed.'

    $duplicateRejected = $false
    try { [void](ConvertFrom-AcceptanceStrictJson -Json '{"ok":true,"ok":false}' -Label 'Duplicate fixture') } catch { $duplicateRejected = $true }
    Assert-AcceptanceCondition $duplicateRejected 'Strict JSON duplicate-property self-test failed.'

    $sealedReceiptPath = Join-Path $PSScriptRoot ('.cli-must-not-create-' + [guid]::NewGuid().ToString('N') + '.json')
    $sealedReceiptRejected = $false
    try {
      $unexpected = Open-AcceptanceReceiptReservation -Path $sealedReceiptPath -FixtureRoot $fixture
      $unexpected.Stream.Dispose()
    } catch {
      $sealedReceiptRejected = $_.Exception.Message -like '*outside the helper directory and sealed QA pair*'
    }
    Assert-AcceptanceCondition ($sealedReceiptRejected -and -not (Test-Path -LiteralPath $sealedReceiptPath)) 'A receipt path inside the helper/QA-pair root was not rejected before creation.'
    $sealedPriorRejected = $false
    try {
      [void](Read-AcceptancePriorReceipt -Path $sealedReceiptPath -FixtureRoot $fixture `
          -ExpectedStage 'queue-review' -ExpectedProfile 'qa-cli' -ExpectedCliHash ('1' * 64) `
          -ExpectedBrokerIdentifier 'local.codehangar.qa-cli-selftest' `
          -ExpectedBindingMode 'qa-compile-time' `
          -ExpectedCredentialAccountPrefix 'automation-cli/v1/qa/local.codehangar.qa-cli-selftest/' `
          -ExpectedFixtureHash $before.InventorySha256)
    } catch {
      $sealedPriorRejected = $_.Exception.Message -like '*outside the helper directory and sealed QA pair*'
    }
    Assert-AcceptanceCondition $sealedPriorRejected 'A prior receipt path inside the helper/QA-pair root was not rejected before reading.'

    $reservation = Open-AcceptanceReceiptReservation -Path $receiptPath -FixtureRoot $fixture
    try {
      Write-AcceptanceReservedReceipt -Stream $reservation.Stream -Value ([ordered]@{ schema = 'selftest'; ok = $true })
    } finally {
      $reservation.Stream.Dispose()
    }
    $createNewRejected = $false
    try {
      $unexpected = Open-AcceptanceReceiptReservation -Path $receiptPath -FixtureRoot $fixture
      $unexpected.Stream.Dispose()
    } catch { $createNewRejected = $true }
    Assert-AcceptanceCondition $createNewRejected 'Receipt CreateNew self-test failed.'

    [System.IO.File]::AppendAllText((Join-Path $fixture 'CONTEXT.md'), 'changed', $script:Utf8NoBom)
    $fixtureChangeRejected = $false
    try { [void](Get-AcceptanceFixtureInventory -Path $fixture) } catch { $fixtureChangeRejected = $true }
    Assert-AcceptanceCondition $fixtureChangeRejected 'Fixture-byte custody self-test failed.'

    $source = [System.IO.File]::ReadAllText($PSCommandPath)
    foreach ($needle in @(
        "'help'", "'status'", "'whoami'", "'capabilities'", "'projects'", "'nav'",
        "'markdown', 'read'", "'cleanup', 'inspect'", "'cleanup', 'request-review'",
        "'revocation', 'verify'", 'codehangar/cli-revocation-attestation/1',
        "'awaiting_human'", 'executed = $false', '[System.IO.FileMode]::CreateNew',
        'Get-AcceptanceBytesSha256 -Bytes $bytes',
        "Get-Command -Name 'code-hangar' -All", "'verify-rejected'", "'verify-revoked'",
        'codehangar/cli-broker-binding/1', 'ExpectedBrokerIdentifier',
        'Receipt paths must be outside the helper directory and sealed QA pair.'
      )) {
      Assert-AcceptanceCondition ($source.Contains($needle, [System.StringComparison]::Ordinal)) "Helper self-test is missing '$needle'."
    }
    Write-Host 'cli-acceptance self-test: PASS'
  } finally {
    if (Test-Path -LiteralPath $testRoot) {
      $tempRoot = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath()).TrimEnd('\') + '\'
      $candidate = [System.IO.Path]::GetFullPath($testRoot)
      if (-not $candidate.StartsWith($tempRoot, [System.StringComparison]::OrdinalIgnoreCase) -or
          [System.IO.Path]::GetFileName($candidate) -cnotmatch '^\.codehangar-cli-selftest-[0-9a-f]{32}$') {
        throw 'Self-test cleanup refused an unexpected path.'
      }
      Remove-Item -LiteralPath $candidate -Recurse -Force
    }
  }
}

if ($SelfTest) {
  Invoke-CliAcceptanceSelfTest
  return
}

if (-not $IsWindows) { throw 'The Code Hangar CLI acceptance helper is Windows-only.' }
if ($ExpectedCliSha256 -cnotmatch '^[0-9a-fA-F]{64}$') { throw 'ExpectedCliSha256 must be exactly 64 hexadecimal characters.' }
$expectedCliHash = $ExpectedCliSha256.ToLowerInvariant()
if ($ExpectedBrokerIdentifier.Length -gt 128 -or
    $ExpectedBrokerIdentifier -cnotmatch '^local\.codehangar\.(?:desktop|qa-[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?)$' -or
    $ExpectedBrokerIdentifier.Contains('..')) {
  throw 'ExpectedBrokerIdentifier must be local.codehangar.desktop or an isolated local.codehangar.qa-* identifier.'
}
$expectedBindingMode = if ($ExpectedBrokerIdentifier -ceq 'local.codehangar.desktop') { 'production-fixed' } else { 'qa-compile-time' }
$expectedCredentialAccountPrefix = if ($ExpectedBrokerIdentifier -ceq 'local.codehangar.desktop') {
  'automation-cli/v1/'
} else {
  "automation-cli/v1/qa/$ExpectedBrokerIdentifier/"
}
if ($Profile.Length -gt 32) { throw 'Profile must be at most 32 characters.' }
if ($CliMode -ceq 'installed' -and [string]::IsNullOrWhiteSpace($ExpectedInstallDirectory)) {
  throw 'ExpectedInstallDirectory is required in installed mode.'
}
if ($CliMode -ceq 'installed' -and $ExpectedBrokerIdentifier -cne 'local.codehangar.desktop') {
  throw 'Installed mode requires the production local.codehangar.desktop broker binding.'
}
if ($CliMode -ceq 'portable' -and -not [string]::IsNullOrWhiteSpace($ExpectedInstallDirectory)) {
  throw 'ExpectedInstallDirectory is accepted only in installed mode.'
}
if ($Stage -ceq 'queue-review' -and -not [string]::IsNullOrWhiteSpace($PriorReceiptPath)) {
  throw 'PriorReceiptPath is accepted only by a verification stage.'
}
if ($Stage -cne 'queue-review' -and [string]::IsNullOrWhiteSpace($PriorReceiptPath)) {
  throw 'PriorReceiptPath is required by verification stages.'
}

$fixture = Get-AcceptanceFixtureInventory -Path $FixturePath
$cliFull = Resolve-AcceptanceRegularFile -Path $CliPath -Label 'Code Hangar CLI'
$installedResolution = [ordered]@{
  checked = $false
  candidateCount = 0
  firstCommandType = $null
  firstPathMatched = $null
  firstHashMatched = $null
}
if ($CliMode -ceq 'installed') {
  $installDirectory = Assert-AcceptanceNoReparseChain -Path $ExpectedInstallDirectory
  $installItem = Get-Item -LiteralPath $installDirectory -Force
  if (-not $installItem.PSIsContainer) { throw 'ExpectedInstallDirectory must be a directory.' }
  $expectedInstalledCli = Get-AcceptanceCanonicalPath -Path (Join-Path $installDirectory 'code-hangar.exe')
  if (-not $cliFull.Equals($expectedInstalledCli, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw 'CliPath is not the expected installed code-hangar.exe.'
  }
  $commands = @(Get-Command -Name 'code-hangar' -All -ErrorAction Stop)
  if ($commands.Count -eq 0) { throw 'No code-hangar command resolves from PATH.' }
  $first = $commands[0]
  if ($first.CommandType -ne [System.Management.Automation.CommandTypes]::Application -or
      [string]::IsNullOrWhiteSpace([string]$first.Path)) {
    throw 'The first code-hangar command on PATH is not the expected application.'
  }
  $firstPath = Get-AcceptanceCanonicalPath -Path ([string]$first.Path)
  if (-not $firstPath.Equals($expectedInstalledCli, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw 'The first code-hangar command on PATH is not the expected installed CLI.'
  }
  $firstHash = (Get-FileHash -LiteralPath $firstPath -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($firstHash -cne $expectedCliHash) { throw 'The first code-hangar command on PATH has unexpected bytes.' }
  $installedResolution = [ordered]@{
    checked = $true
    candidateCount = $commands.Count
    firstCommandType = 'Application'
    firstPathMatched = $true
    firstHashMatched = $true
  }
}

$cliLock = [System.IO.FileStream]::new(
  $cliFull,
  [System.IO.FileMode]::Open,
  [System.IO.FileAccess]::Read,
  [System.IO.FileShare]::Read
)
$receiptReservation = $null
try {
  $cliHash = Get-AcceptanceStreamSha256 -Stream $cliLock
  if ($cliHash -cne $expectedCliHash) { throw 'CliPath does not match ExpectedCliSha256.' }
  $receiptReservation = Open-AcceptanceReceiptReservation -Path $ReceiptPath -FixtureRoot $fixture.Path
  $prior = $null
  if ($Stage -ceq 'verify-rejected') {
    $prior = Read-AcceptancePriorReceipt -Path $PriorReceiptPath -ExpectedStage 'queue-review' `
      -FixtureRoot $fixture.Path `
      -ExpectedProfile $Profile -ExpectedCliHash $cliHash `
      -ExpectedBrokerIdentifier $ExpectedBrokerIdentifier -ExpectedBindingMode $expectedBindingMode `
      -ExpectedCredentialAccountPrefix $expectedCredentialAccountPrefix `
      -ExpectedFixtureHash $fixture.InventorySha256
  } elseif ($Stage -ceq 'verify-revoked') {
    $prior = Read-AcceptancePriorReceipt -Path $PriorReceiptPath -ExpectedStage 'verify-rejected' `
      -FixtureRoot $fixture.Path `
      -ExpectedProfile $Profile -ExpectedCliHash $cliHash `
      -ExpectedBrokerIdentifier $ExpectedBrokerIdentifier -ExpectedBindingMode $expectedBindingMode `
      -ExpectedCredentialAccountPrefix $expectedCredentialAccountPrefix `
      -ExpectedFixtureHash $fixture.InventorySha256
  }

  $evidence = [System.Collections.Generic.List[object]]::new()
  $invoker = { param([string[]]$Arguments) Invoke-CliProcess -Executable $cliFull -Arguments $Arguments }
  $request = switch ($Stage) {
    'queue-review' { Invoke-AcceptanceQueueReview -Invoker $invoker -ProfileName $Profile `
        -ExpectedBrokerIdentifier $ExpectedBrokerIdentifier -ExpectedBindingMode $expectedBindingMode `
        -ExpectedCredentialAccountPrefix $expectedCredentialAccountPrefix `
        -Fixture $fixture -Evidence $evidence }
    'verify-rejected' { Invoke-AcceptanceVerifyRejected -Invoker $invoker -ProfileName $Profile -Fixture $fixture -PriorReceipt $prior -Evidence $evidence }
    'verify-revoked' { Invoke-AcceptanceVerifyRevoked -Invoker $invoker -ProfileName $Profile -Fixture $fixture -PriorReceipt $prior -Evidence $evidence }
  }
  if ((Get-AcceptanceStreamSha256 -Stream $cliLock) -cne $cliHash) { throw 'The CLI bytes changed during CLI acceptance.' }
  [void](Assert-AcceptanceFixtureUnchanged -Before $fixture -FixtureRoot $fixture.Path)
  $receipt = New-AcceptancePassReceipt `
    -CurrentStage $Stage `
    -ProfileName $Profile `
    -CliFileName ([System.IO.Path]::GetFileName($cliFull)) `
    -CliHash $cliHash `
    -BrokerAppIdentifier $ExpectedBrokerIdentifier `
    -BrokerBindingMode $expectedBindingMode `
    -CredentialAccountPrefix $expectedCredentialAccountPrefix `
    -CurrentCliMode $CliMode `
    -InstalledResolution $installedResolution `
    -Fixture $fixture `
    -Request $request `
    -Evidence $evidence `
    -PriorReceipt $prior
  Write-AcceptanceReservedReceipt -Stream $receiptReservation.Stream -Value $receipt
  $receiptReservation.Stream.Dispose()
  $receiptReservation = $null
  $receiptEvidence = Get-AcceptanceStableFileEvidence -Path $ReceiptPath -Label 'CLI acceptance receipt'
  Write-Host ("CLI acceptance {0}: PASS" -f $Stage)
  Write-Host ("Receipt SHA-256: {0}" -f $receiptEvidence.Sha256)
  Write-Host ([string]$receipt.nextHumanAction)
} catch {
  if ($null -ne $receiptReservation) {
    try {
      Write-AcceptanceReservedReceipt -Stream $receiptReservation.Stream -Value ([ordered]@{
          schema = 'codehangar/cli-acceptance/1'
          status = 'fail'
          stage = $Stage
          createdAtUtc = [DateTimeOffset]::UtcNow.ToString('o')
          profile = $Profile
          error = [ordered]@{
            code = 'acceptance_failed'
            message = 'A fail-closed acceptance check did not pass. Review the console error before retrying with a new ReceiptPath.'
          }
          nextHumanAction = 'Do not approve any cleanup request. If this run reached request-review, inspect the synthetic profile in Code Hangar and reject its pending request before retrying.'
        })
    } catch { }
  }
  throw
} finally {
  if ($null -ne $receiptReservation) { $receiptReservation.Stream.Dispose() }
  $cliLock.Dispose()
}
