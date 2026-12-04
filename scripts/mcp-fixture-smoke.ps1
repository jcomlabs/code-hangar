[CmdletBinding(DefaultParameterSetName = 'Run')]
param(
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')][string]$EvidenceDir,
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')][string]$ServerPath,
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')]
  [ValidatePattern('^[0-9A-Fa-f]{64}$')][string]$ExpectedServerSha256,
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')][string]$AcceptanceHarnessPath,
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')]
  [ValidatePattern('^[0-9A-Fa-f]{64}$')][string]$ExpectedAcceptanceHarnessSha256,
  [Parameter(Mandatory = $true, ParameterSetName = 'SelfTest')][switch]$SelfTest
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'packaging-common.ps1')

function Invoke-McpBoundedProcess {
  param(
    [Parameter(Mandatory = $true)][string]$Executable,
    [string[]]$Arguments = @(),
    [Parameter(Mandatory = $true)][string]$WorkingDirectory,
    [string]$StandardInputText = '',
    [hashtable]$AdditionalEnvironment = @{},
    [string[]]$SensitiveValues = @(),
    [ValidateRange(250, 300000)][int]$TimeoutMilliseconds = 20000,
    [ValidateRange(1024, 1048576)][int]$MaximumStdoutBytes = 262144,
    [ValidateRange(1024, 1048576)][int]$MaximumStderrBytes = 65536,
    [int[]]$ExpectedExitCodes = @(0),
    [Parameter(Mandatory = $true)][string]$Label
  )

  $executableFull = Assert-RegularReleaseFile -Path $Executable -Label "$Label executable"
  $workingDirectoryFull = [System.IO.Path]::GetFullPath($WorkingDirectory)
  Assert-FixedLocalPathChain -Path $workingDirectoryFull -Label "$Label working directory" -RequireExisting
  if ([System.Text.Encoding]::UTF8.GetByteCount($StandardInputText) -gt 65536) {
    throw "$Label standard input exceeds its 65536 byte limit."
  }
  if ($ExpectedExitCodes.Count -eq 0 -or @($ExpectedExitCodes | Where-Object { $_ -lt 0 -or $_ -gt 65535 }).Count -ne 0) {
    throw "$Label has an invalid expected exit-code contract."
  }
  $allowedAdditionalNames = [System.Collections.Generic.HashSet[string]]::new(
    [string[]]@('CODEHANGAR_MCP_TOKEN', 'CODEHANGAR_DB_PATH'),
    [System.StringComparer]::Ordinal
  )
  foreach ($name in $AdditionalEnvironment.Keys) {
    if (-not $allowedAdditionalNames.Contains([string]$name)) {
      throw "$Label requested a child environment variable outside the exact MCP allowlist."
    }
    if ($null -eq $AdditionalEnvironment[$name] -or [string]$AdditionalEnvironment[$name] -match "[`r`n`0]") {
      throw "$Label requested an invalid MCP child environment value."
    }
  }
  $start = [System.Diagnostics.ProcessStartInfo]::new()
  $start.FileName = $executableFull
  $start.WorkingDirectory = $workingDirectoryFull
  $start.UseShellExecute = $false
  $start.CreateNoWindow = $true
  $start.RedirectStandardInput = $true
  $start.RedirectStandardOutput = $true
  $start.RedirectStandardError = $true
  $start.StandardInputEncoding = [System.Text.UTF8Encoding]::new($false, $true)
  $start.StandardOutputEncoding = [System.Text.UTF8Encoding]::new($false, $true)
  $start.StandardErrorEncoding = [System.Text.UTF8Encoding]::new($false, $true)
  foreach ($argument in $Arguments) { [void]$start.ArgumentList.Add([string]$argument) }
  $start.Environment.Clear()
  foreach ($pair in (Get-CodeHangarSanitizedChildEnvironment `
      -TrustedPathDirectories @([System.IO.Path]::GetDirectoryName($executableFull))).GetEnumerator()) {
    $start.Environment[[string]$pair.Key] = [string]$pair.Value
  }
  foreach ($name in $AdditionalEnvironment.Keys) {
    $start.Environment[[string]$name] = [string]$AdditionalEnvironment[$name]
  }

  Initialize-CodeHangarBoundedMemoryStreamType
  $stdoutMemory = [CodeHangarPackagingBoundedMemoryStream]::new($MaximumStdoutBytes)
  $stderrMemory = [CodeHangarPackagingBoundedMemoryStream]::new($MaximumStderrBytes)
  $copyCancellation = [System.Threading.CancellationTokenSource]::new()
  $process = [System.Diagnostics.Process]::new()
  $process.StartInfo = $start
  $stdoutTask = $null
  $stderrTask = $null
  $inputTask = $null
  $inputClosed = $false
  $job = [IntPtr]::Zero
  $started = $false
  $accepted = $false
  $clock = [System.Diagnostics.Stopwatch]::StartNew()
  try {
    if ($IsWindows) {
      Initialize-CodeHangarPackagingJobType
      $job = [CodeHangarPackagingJob]::CreateKillOnClose()
    }
    if (-not $process.Start()) { throw "$Label did not start." }
    $started = $true
    if ($IsWindows) {
      try { [CodeHangarPackagingJob]::Assign($job, $process.Handle) }
      catch {
        try { $process.Kill($true) } catch { }
        throw
      }
    }
    $stdoutTask = $process.StandardOutput.BaseStream.CopyToAsync(
      $stdoutMemory, 81920, $copyCancellation.Token
    )
    $stderrTask = $process.StandardError.BaseStream.CopyToAsync(
      $stderrMemory, 81920, $copyCancellation.Token
    )
    if ($StandardInputText.Length -gt 0) {
      # Never perform a synchronous pipe write: a child that stops reading stdin
      # must remain inside the same process-and-drain deadline.
      $inputTask = $process.StandardInput.WriteAsync($StandardInputText)
    } else {
      $inputTask = [System.Threading.Tasks.Task]::CompletedTask
    }

    $processExited = $false
    while (-not $processExited -or -not $stdoutTask.IsCompleted -or -not $stderrTask.IsCompleted -or -not $inputTask.IsCompleted) {
      if ($stdoutTask.IsFaulted -or $stderrTask.IsFaulted) {
        if ($job -ne [IntPtr]::Zero) {
          [CodeHangarPackagingJob]::Close($job)
          $job = [IntPtr]::Zero
        } else {
          try { $process.Kill($true) } catch { }
        }
        throw "$Label exceeded its bounded stdout/stderr allowance."
      }
      if ($stdoutTask.IsCanceled -or $stderrTask.IsCanceled) {
        throw "$Label redirected stream capture was cancelled."
      }
      if ($inputTask.IsFaulted -or $inputTask.IsCanceled) {
        throw "$Label standard-input delivery failed before the bounded child accepted it."
      }
      if ($inputTask.IsCompleted -and -not $inputClosed) {
        [void]$inputTask.GetAwaiter().GetResult()
        $process.StandardInput.Close()
        $inputClosed = $true
      }
      if ($clock.ElapsedMilliseconds -ge $TimeoutMilliseconds) {
        if ($job -ne [IntPtr]::Zero) {
          [CodeHangarPackagingJob]::Close($job)
          $job = [IntPtr]::Zero
        } else {
          try { $process.Kill($true) } catch { }
        }
        throw "$Label exceeded its single process-and-drain deadline."
      }
      $remaining = $TimeoutMilliseconds - [int]$clock.ElapsedMilliseconds
      $slice = [Math]::Max(1, [Math]::Min(50, $remaining))
      if (-not $processExited) {
        $processExited = $process.WaitForExit($slice)
      } else {
        [System.Threading.Thread]::Sleep($slice)
      }
    }
    if ($stdoutTask.IsFaulted -or $stderrTask.IsFaulted) {
      throw "$Label exceeded its bounded stdout/stderr allowance."
    }
    if ($stdoutTask.IsCanceled -or $stderrTask.IsCanceled) {
      throw "$Label redirected stream capture was cancelled."
    }
    if ($clock.ElapsedMilliseconds -ge $TimeoutMilliseconds) {
      throw "$Label exceeded its single process-and-drain deadline."
    }
    [void]$stdoutTask.GetAwaiter().GetResult()
    [void]$stderrTask.GetAwaiter().GetResult()
    [void]$inputTask.GetAwaiter().GetResult()
    if (-not $inputClosed) {
      $process.StandardInput.Close()
      $inputClosed = $true
    }
    $strictUtf8 = [System.Text.UTF8Encoding]::new($false, $true)
    $stdout = $strictUtf8.GetString($stdoutMemory.ToArray())
    $stderr = $strictUtf8.GetString($stderrMemory.ToArray())
    if ($stdout.IndexOf([char]0) -ge 0 -or $stderr.IndexOf([char]0) -ge 0) {
      throw "$Label returned invalid text output."
    }
    foreach ($sensitiveValue in $SensitiveValues) {
      if ([string]::IsNullOrEmpty($sensitiveValue)) { continue }
      if ($stdout.Contains($sensitiveValue, [System.StringComparison]::Ordinal) -or
          $stderr.Contains($sensitiveValue, [System.StringComparison]::Ordinal)) {
        throw "$Label exposed a protected value in redirected output."
      }
    }
    if ($process.ExitCode -notin $ExpectedExitCodes) {
      throw "$Label failed with exit code $($process.ExitCode); redirected output was withheld."
    }
    $accepted = $true
    return [pscustomobject]@{
      ExitCode = $process.ExitCode
      Stdout = $stdout
      Stderr = $stderr
    }
  } finally {
    $clock.Stop()
    if (-not $accepted) { $copyCancellation.Cancel() }
    if ($job -ne [IntPtr]::Zero) { [CodeHangarPackagingJob]::Close($job) }
    if ($started) {
      try { if (-not $process.HasExited) { $process.Kill($true) } } catch { }
      try { $process.StandardInput.Dispose() } catch { }
      try { $process.StandardOutput.BaseStream.Dispose() } catch { }
      try { $process.StandardError.BaseStream.Dispose() } catch { }
      try { [void]$process.WaitForExit(5000) } catch { }
      $pendingCopies = @(@($stdoutTask, $stderrTask) | Where-Object { $null -ne $_ -and -not $_.IsCompleted })
      if ($pendingCopies.Count -ne 0) {
        try { [void][System.Threading.Tasks.Task]::WaitAll([System.Threading.Tasks.Task[]]$pendingCopies, 5000) } catch { }
      }
    }
    $copyCancellation.Dispose()
    $stdoutMemory.Dispose()
    $stderrMemory.Dispose()
    $process.Dispose()
  }
}

function ConvertFrom-McpStrictJsonObject {
  param(
    [Parameter(Mandatory = $true)][string]$Line,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ([System.Text.Encoding]::UTF8.GetByteCount($Line) -gt 1048576 -or
      $Line.IndexOf([char]0) -ge 0) {
    throw "$Label is not bounded canonical JSON text."
  }
  $document = $null
  try {
    $document = [System.Text.Json.JsonDocument]::Parse($Line)
    if ($document.RootElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) {
      throw "$Label must be one JSON object."
    }
    $names = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    foreach ($property in $document.RootElement.EnumerateObject()) {
      if (-not $names.Add($property.Name)) {
        throw "$Label contains a duplicate top-level property."
      }
      Assert-McpJsonElementHasUniqueProperties `
        -Element $property.Value `
        -Label "$Label.$($property.Name)"
    }
  } catch [System.Text.Json.JsonException] {
    throw "$Label is not valid JSON."
  } finally {
    if ($null -ne $document) { $document.Dispose() }
  }
  return $Line | ConvertFrom-Json -DateKind String
}

function Assert-McpJsonElementHasUniqueProperties {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
    [Parameter(Mandatory = $true)][string]$Label
  )
  switch ($Element.ValueKind) {
    ([System.Text.Json.JsonValueKind]::Object) {
      $names = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
      foreach ($property in $Element.EnumerateObject()) {
        if (-not $names.Add($property.Name)) {
          throw "$Label contains a duplicate property."
        }
        Assert-McpJsonElementHasUniqueProperties `
          -Element $property.Value `
          -Label "$Label.$($property.Name)"
      }
      break
    }
    ([System.Text.Json.JsonValueKind]::Array) {
      $index = 0
      foreach ($item in $Element.EnumerateArray()) {
        Assert-McpJsonElementHasUniqueProperties -Element $item -Label "$Label[$index]"
        $index += 1
      }
      break
    }
  }
}

function ConvertFrom-McpJsonRpcTranscript {
  param(
    [Parameter(Mandatory = $true)][string]$Transcript,
    [Parameter(Mandatory = $true)][long]$ExpectedProjectId,
    [Parameter(Mandatory = $true)][string]$ExpectedProjectName,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $lines = @($Transcript -split "\r?\n" | Where-Object { $_.Length -gt 0 })
  if ($lines.Count -ne 4) {
    throw "$Label must contain exactly four JSON-RPC responses."
  }
  $byId = [System.Collections.Generic.Dictionary[long,object]]::new()
  foreach ($line in $lines) {
    $response = ConvertFrom-McpStrictJsonObject -Line $line -Label "$Label response"
    Assert-McpExactPropertySet -Value $response -Expected @('jsonrpc', 'id', 'result') -Label "$Label response"
    if ([string]$response.jsonrpc -cne '2.0' -or
        ($response.id -isnot [int] -and $response.id -isnot [long])) {
      throw "$Label contains an invalid JSON-RPC envelope."
    }
    $id = [long]$response.id
    if ($id -lt 1 -or $id -gt 4 -or -not $byId.TryAdd($id, $response)) {
      throw "$Label contains an unexpected or duplicate response id."
    }
  }
  foreach ($id in 1..4) {
    if (-not $byId.ContainsKey([long]$id)) { throw "$Label is missing response id $id." }
  }

  $initialize = $byId[[long]1].result
  Assert-McpExactPropertySet -Value $initialize `
    -Expected @('protocolVersion', 'capabilities', 'serverInfo', 'instructions') `
    -Label "$Label initialize result"
  Assert-McpExactPropertySet -Value $initialize.capabilities `
    -Expected @('tools', 'resources') `
    -Label "$Label initialize capabilities"
  Assert-McpExactPropertySet -Value $initialize.serverInfo `
    -Expected @('name', 'version') `
    -Label "$Label initialize serverInfo"
  if ([string]$initialize.protocolVersion -cne '2025-03-26' -or
      @($initialize.capabilities.tools.PSObject.Properties).Count -ne 0 -or
      @($initialize.capabilities.resources.PSObject.Properties).Count -ne 0 -or
      [string]$initialize.serverInfo.name -cne 'code-hangar' -or
      [string]::IsNullOrWhiteSpace([string]$initialize.serverInfo.version) -or
      [string]::IsNullOrWhiteSpace([string]$initialize.instructions)) {
    throw "$Label initialize result is not the expected Code Hangar MCP contract."
  }

  Assert-McpExactPropertySet -Value $byId[[long]2].result -Expected @('tools') -Label "$Label tools/list result"
  $tools = @($byId[[long]2].result.tools)
  if ($tools.Count -eq 0) { throw "$Label tools/list returned no scoped tools." }
  $toolNames = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
  foreach ($tool in $tools) {
    Assert-McpExactPropertySet -Value $tool `
      -Expected @('name', 'title', 'description', 'inputSchema', 'annotations') `
      -Label "$Label tool"
    if ([string]$tool.name -cnotmatch '^[a-z][a-z0-9_]{0,63}$' -or
        -not $toolNames.Add([string]$tool.name) -or
        [string]::IsNullOrWhiteSpace([string]$tool.title) -or
        [string]::IsNullOrWhiteSpace([string]$tool.description)) {
      throw "$Label tools/list contains an invalid or duplicate tool."
    }
    $schema = $tool.inputSchema
    $schemaProperties = @($schema.PSObject.Properties | ForEach-Object { [string]$_.Name })
    $allowedSchemaProperties = @('type', 'properties', 'required', 'additionalProperties')
    if (@($schemaProperties | Where-Object { $_ -cnotin $allowedSchemaProperties }).Count -ne 0 -or
        'type' -cnotin $schemaProperties -or 'properties' -cnotin $schemaProperties -or
        'additionalProperties' -cnotin $schemaProperties) {
      throw "$Label $($tool.name) inputSchema has unexpected or missing properties."
    }
    if ([string]$schema.type -cne 'object' -or $schema.additionalProperties -ne $false -or
        $null -eq $schema.properties) {
      throw "$Label tools/list contains an unsafe or incomplete input schema."
    }
    Assert-McpExactPropertySet -Value $tool.annotations -Expected @('readOnlyHint') -Label "$Label $($tool.name) annotations"
    if ($tool.annotations.readOnlyHint -ne $true) {
      throw "$Label $($tool.name) is not advertised as read-only."
    }
  }
  foreach ($requiredTool in @('list_catalog', 'get_project_context')) {
    if (-not $toolNames.Contains($requiredTool)) {
      throw "$Label tools/list omitted $requiredTool."
    }
  }
  $expectedToolNames = @(
    'list_catalog', 'get_project_context', 'list_context_files', 'list_project_nav',
    'explain_folder', 'project_git_status', 'list_adapters', 'list_my_requests'
  )
  if ($toolNames.Count -ne $expectedToolNames.Count -or
      @($expectedToolNames | Where-Object { -not $toolNames.Contains($_) }).Count -ne 0) {
    throw "$Label tools/list exposed an unexpected or missing tool for read_structure."
  }

  $catalogTool = @($tools | Where-Object { [string]$_.name -ceq 'list_catalog' })
  if ($catalogTool.Count -ne 1) { throw "$Label tools/list has an ambiguous list_catalog tool." }
  Assert-McpExactPropertySet -Value $catalogTool[0].inputSchema `
    -Expected @('type', 'properties', 'additionalProperties') `
    -Label "$Label list_catalog inputSchema"
  if (@($catalogTool[0].inputSchema.properties.PSObject.Properties).Count -ne 0) {
    throw "$Label list_catalog inputSchema must accept no properties."
  }

  $contextTool = @($tools | Where-Object { [string]$_.name -ceq 'get_project_context' })
  if ($contextTool.Count -ne 1) { throw "$Label tools/list has an ambiguous get_project_context tool." }
  Assert-McpExactPropertySet -Value $contextTool[0].inputSchema `
    -Expected @('type', 'properties', 'required', 'additionalProperties') `
    -Label "$Label get_project_context inputSchema"
  Assert-McpExactPropertySet -Value $contextTool[0].inputSchema.properties `
    -Expected @('projectId') `
    -Label "$Label get_project_context properties"
  Assert-McpExactPropertySet -Value $contextTool[0].inputSchema.properties.projectId `
    -Expected @('type', 'description') `
    -Label "$Label get_project_context projectId schema"
  if ([string]$contextTool[0].inputSchema.properties.projectId.type -cne 'integer' -or
      [string]::IsNullOrWhiteSpace([string]$contextTool[0].inputSchema.properties.projectId.description) -or
      @($contextTool[0].inputSchema.required).Count -ne 1 -or
      [string]@($contextTool[0].inputSchema.required)[0] -cne 'projectId') {
    throw "$Label get_project_context inputSchema is not exact."
  }

  foreach ($id in 3, 4) {
    $result = $byId[[long]$id].result
    Assert-McpExactPropertySet -Value $result -Expected @('content', 'isError') -Label "$Label tools/call result $id"
    if ($result.isError -ne $false -or @($result.content).Count -ne 1 -or
        [string]$result.content[0].type -cne 'text' -or
        [string]::IsNullOrWhiteSpace([string]$result.content[0].text)) {
      throw "$Label tools/call response $id is not one successful text result."
    }
    Assert-McpExactPropertySet -Value $result.content[0] -Expected @('type', 'text') -Label "$Label tools/call content $id"
  }
  $catalogText = [string]$byId[[long]3].result.content[0].text
  $contextText = [string]$byId[[long]4].result.content[0].text
  $catalog = ConvertFrom-McpStrictJsonObject -Line $catalogText -Label "$Label list_catalog tool text"
  Assert-McpExactPropertySet -Value $catalog -Expected @('projects') -Label "$Label list_catalog tool result"
  $projects = @($catalog.projects)
  if ($projects.Count -ne 1) { throw "$Label list_catalog did not return exactly one scoped project." }
  $catalogProject = $projects[0]
  Assert-McpExactPropertySet -Value $catalogProject `
    -Expected @(
      'id', 'name', 'path', 'source', 'contextCount', 'pinned', 'protectedLevel',
      'scanState', 'scanRootId', 'antigravityName', 'isCurrent', 'app', 'apps'
    ) `
    -Label "$Label list_catalog project"
  if (($catalogProject.id -isnot [int] -and $catalogProject.id -isnot [long]) -or
      [long]$catalogProject.id -ne $ExpectedProjectId -or
      [string]$catalogProject.name -cne $ExpectedProjectName) {
    throw "$Label list_catalog returned the wrong scoped project."
  }

  $context = ConvertFrom-McpStrictJsonObject -Line $contextText -Label "$Label get_project_context tool text"
  Assert-McpExactPropertySet -Value $context `
    -Expected @('project', 'contextFiles', 'bodyContentIncluded') `
    -Label "$Label get_project_context tool result"
  if ($context.bodyContentIncluded -ne $false -or $context.contextFiles -isnot [array]) {
    throw "$Label get_project_context exposed bodies or returned an invalid file list."
  }
  Assert-McpExactPropertySet -Value $context.project `
    -Expected @('id', 'name', 'path', 'source', 'contextCount', 'protectedLevel', 'scanState', 'scanRootId') `
    -Label "$Label get_project_context project"
  if (($context.project.id -isnot [int] -and $context.project.id -isnot [long]) -or
      [long]$context.project.id -ne $ExpectedProjectId -or
      [string]$context.project.name -cne $ExpectedProjectName) {
    throw "$Label get_project_context returned the wrong scoped project."
  }
  foreach ($contextFile in @($context.contextFiles)) {
    Assert-McpExactPropertySet -Value $contextFile `
      -Expected @(
        'navId', 'nodeId', 'projectId', 'path', 'displayName', 'priority', 'contextRank',
        'contextGroup', 'recommendationReason', 'recommended', 'isSensitive', 'protectedLevel'
      ) `
      -Label "$Label get_project_context context file"
    if (($contextFile.projectId -isnot [int] -and $contextFile.projectId -isnot [long]) -or
        [long]$contextFile.projectId -ne $ExpectedProjectId) {
      throw "$Label get_project_context returned a context file for another project."
    }
  }
  return @($byId[[long]1], $byId[[long]2], $byId[[long]3], $byId[[long]4])
}

function Assert-McpEvidenceContainsNoSecrets {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)][AllowEmptyCollection()][string[]]$Secrets,
    [string]$ExcludedBuildTarget
  )
  $rootFull = [System.IO.Path]::GetFullPath($Root).TrimEnd('\')
  $excludedPrefix = $null
  if (-not [string]::IsNullOrWhiteSpace($ExcludedBuildTarget)) {
    $excludedFull = [System.IO.Path]::GetFullPath($ExcludedBuildTarget).TrimEnd('\')
    $expectedExcludedFull = [System.IO.Path]::GetFullPath(
      (Join-Path $rootFull 'mcp-target')
    ).TrimEnd('\')
    if (-not $excludedFull.Equals(
        $expectedExcludedFull,
        [System.StringComparison]::OrdinalIgnoreCase
      )) {
      throw 'The MCP build-target exclusion must be the exact canonical evidence mcp-target.'
    }
    [void](Assert-FixedLocalPathChain `
        -Path $excludedFull `
        -Label 'The excluded MCP Cargo build target' `
        -RequireExisting)
    $excludedPrefix = $excludedFull + '\'
  }
  $nonEmptySecrets = @($Secrets | Where-Object { -not [string]::IsNullOrEmpty($_) })
  foreach ($file in Get-ChildItem -LiteralPath $Root -File -Recurse -Force) {
    $fileFull = [System.IO.Path]::GetFullPath($file.FullName)
    if ($null -ne $excludedPrefix -and
        $fileFull.StartsWith($excludedPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
      continue
    }
    Assert-FixedLocalPathChain -Path $file.FullName -Label 'The MCP final evidence secret scan' -RequireExisting
    if ($IsWindows) {
      $alternateStreams = @(
        Get-CodeHangarReleasePathStreams `
          -Path $file.FullName `
          -Label 'The MCP final evidence secret scan' |
          Where-Object { $_.Stream -cne ':$DATA' }
      )
      if ($alternateStreams.Count -ne 0) {
        $streamNames = @($alternateStreams | ForEach-Object { [string]$_.Stream }) -join ', '
        throw "The MCP final evidence secret scan rejects alternate data streams ($streamNames): $($file.FullName)"
      }
    }
    if ($file.Length -gt 67108864) {
      throw "The MCP final evidence secret scan refuses an oversized artifact: $($file.FullName)"
    }
    $bytes = [System.IO.File]::ReadAllBytes($file.FullName)
    foreach ($secret in $nonEmptySecrets) {
      foreach ($encoding in @(
          [System.Text.Encoding]::UTF8,
          [System.Text.Encoding]::Unicode,
          [System.Text.Encoding]::BigEndianUnicode
        )) {
        $needle = $encoding.GetBytes($secret)
        if ($needle.Length -eq 0 -or $needle.Length -gt $bytes.Length) { continue }
        for ($offset = 0; $offset -le $bytes.Length - $needle.Length; $offset++) {
          $matched = $true
          for ($index = 0; $index -lt $needle.Length; $index++) {
            if ($bytes[$offset + $index] -ne $needle[$index]) { $matched = $false; break }
          }
          if ($matched) {
            throw "A protected MCP acceptance value remained in final evidence: $($file.FullName)"
          }
        }
      }
    }
  }
}

function Initialize-McpSingleLinkInspector {
  if ('CodeHangarMcpSingleLinkInspector' -as [type]) { return }
  if (-not $IsWindows) {
    throw 'The MCP acceptance single-link check is available only on Windows.'
  }
  Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

public static class CodeHangarMcpSingleLinkInspector
{
    private const uint GENERIC_READ = 0x80000000;
    private const uint GENERIC_WRITE = 0x40000000;
    private const uint CREATE_NEW = 1;
    private const uint OPEN_EXISTING = 3;
    private const uint FILE_FLAG_WRITE_THROUGH = 0x80000000;
    private const uint FILE_FLAG_OPEN_NO_RECALL = 0x00100000;
    private const uint FILE_FLAG_OPEN_REPARSE_POINT = 0x00200000;
    private const uint FILE_SHARE_READ = 0x00000001;
    private const uint FILE_SHARE_WRITE = 0x00000002;

    [StructLayout(LayoutKind.Sequential)]
    private struct BY_HANDLE_FILE_INFORMATION
    {
        public uint FileAttributes;
        public System.Runtime.InteropServices.ComTypes.FILETIME CreationTime;
        public System.Runtime.InteropServices.ComTypes.FILETIME LastAccessTime;
        public System.Runtime.InteropServices.ComTypes.FILETIME LastWriteTime;
        public uint VolumeSerialNumber;
        public uint FileSizeHigh;
        public uint FileSizeLow;
        public uint NumberOfLinks;
        public uint FileIndexHigh;
        public uint FileIndexLow;
    }

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetFileInformationByHandle(
        SafeFileHandle handle,
        out BY_HANDLE_FILE_INFORMATION information);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle CreateFileW(
        string fileName,
        uint desiredAccess,
        uint shareMode,
        IntPtr securityAttributes,
        uint creationDisposition,
        uint flagsAndAttributes,
        IntPtr templateFile);

    private static SafeFileHandle OpenNoFollow(string path, uint access, uint shareMode, uint disposition)
    {
        SafeFileHandle handle = CreateFileW(
            path,
            access,
            shareMode,
            IntPtr.Zero,
            disposition,
            FILE_FLAG_WRITE_THROUGH | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            IntPtr.Zero);
        if (handle == null || handle.IsInvalid)
        {
            int error = Marshal.GetLastWin32Error();
            if (handle != null) handle.Dispose();
            throw new Win32Exception(error);
        }
        return handle;
    }

    public static SafeFileHandle CreateNewNoFollow(string path)
    {
        return OpenNoFollow(path, GENERIC_READ | GENERIC_WRITE, 0, CREATE_NEW);
    }

    public static SafeFileHandle OpenExistingNoFollowWrite(string path)
    {
        return OpenNoFollow(path, GENERIC_READ | GENERIC_WRITE, 0, OPEN_EXISTING);
    }

    public static SafeFileHandle OpenExistingNoFollowReadSharedWrite(string path)
    {
        return OpenNoFollow(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, OPEN_EXISTING);
    }

    public static uint GetLinkCount(SafeFileHandle handle)
    {
        if (handle == null || handle.IsInvalid || handle.IsClosed)
            throw new InvalidOperationException("The file handle is not available.");
        BY_HANDLE_FILE_INFORMATION information;
        if (!GetFileInformationByHandle(handle, out information))
            throw new Win32Exception(Marshal.GetLastWin32Error());
        return information.NumberOfLinks;
    }

    public static string GetIdentity(SafeFileHandle handle)
    {
        if (handle == null || handle.IsInvalid || handle.IsClosed)
            throw new InvalidOperationException("The file handle is not available.");
        BY_HANDLE_FILE_INFORMATION information;
        if (!GetFileInformationByHandle(handle, out information))
            throw new Win32Exception(Marshal.GetLastWin32Error());
        ulong index = ((ulong)information.FileIndexHigh << 32) | information.FileIndexLow;
        return information.VolumeSerialNumber.ToString("x8") + ":" + index.ToString("x16");
    }
}
'@
}

function Assert-McpSingleLinkStream {
  param(
    [Parameter(Mandatory = $true)][System.IO.FileStream]$Stream,
    [Parameter(Mandatory = $true)][string]$Label
  )
  Initialize-McpSingleLinkInspector
  if ([CodeHangarMcpSingleLinkInspector]::GetLinkCount($Stream.SafeFileHandle) -ne 1) {
    throw "$Label must be one single-link file."
  }
}

function Open-McpExactSingleLinkCustody {
  param(
    [Parameter(Mandatory = $true)][object[]]$Files,
    [Parameter(Mandatory = $true)][string]$Schema,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $custody = $null
  try {
    $custody = Open-CodeHangarExactFileCustody -Files $Files -Schema $Schema -Label $Label
    [void](Assert-McpExactSingleLinkCustodyState -Custody $custody -Label $Label)
    return $custody
  } catch {
    if ($null -ne $custody) { Close-ReleaseArtifactLocks -Locks $custody.Locks }
    throw
  }
}

function Assert-McpExactSingleLinkCustodyState {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)][string]$Label
  )
  [void](Assert-CodeHangarExactFileCustodyState -Custody $Custody -Label $Label)
  foreach ($entry in $Custody.Entries) {
    Assert-McpSingleLinkStream -Stream $entry.Stream -Label ([string]$entry.Label)
  }
  return $true
}

function Open-McpRuntimeCustody {
  param(
    [Parameter(Mandatory = $true)][object[]]$Files,
    [Parameter(Mandatory = $true)][string]$Schema,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $custody = $null
  try {
    $custody = Open-CodeHangarExactFileCustody -Files $Files -Schema $Schema -Label $Label
    foreach ($entry in $custody.Entries) {
      Initialize-McpSingleLinkInspector
      $links = [CodeHangarMcpSingleLinkInspector]::GetLinkCount($entry.Stream.SafeFileHandle)
      if ($links -lt 1) { throw "$($entry.Label) has no stable filesystem link." }
      Add-Member -InputObject $entry -NotePropertyName InitialLinkCount -NotePropertyValue ([long]$links)
    }
    [void](Assert-McpRuntimeCustodyState -Custody $custody -Label $Label)
    return $custody
  } catch {
    if ($null -ne $custody) { Close-ReleaseArtifactLocks -Locks $custody.Locks }
    throw
  }
}

function Assert-McpRuntimeCustodyState {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)][string]$Label
  )
  [void](Assert-CodeHangarExactFileCustodyState -Custody $Custody -Label $Label)
  foreach ($entry in $Custody.Entries) {
    $links = [CodeHangarMcpSingleLinkInspector]::GetLinkCount($entry.Stream.SafeFileHandle)
    if ($links -ne [long]$entry.InitialLinkCount -or $links -lt 1) {
      throw "$($entry.Label) link identity changed while under runtime custody."
    }
  }
  return $true
}

function Resolve-McpEvidenceBoundRuntimePaths {
  param(
    [Parameter(Mandatory = $true)][string]$EvidenceDirectory,
    [Parameter(Mandatory = $true)][string]$RequestedServerPath,
    [Parameter(Mandatory = $true)][string]$RequestedAcceptanceHarnessPath
  )

  $evidenceFull = [System.IO.Path]::GetFullPath($EvidenceDirectory)
  $targetFull = [System.IO.Path]::GetFullPath((Join-Path $evidenceFull 'mcp-target'))
  $expectedServer = [System.IO.Path]::GetFullPath(
    (Join-Path $targetFull 'release\code-hangar-mcp.exe')
  )
  $expectedHarness = [System.IO.Path]::GetFullPath(
    (Join-Path $targetFull 'release\examples\acceptance_fixture.exe')
  )
  $requestedServer = [System.IO.Path]::GetFullPath($RequestedServerPath)
  $requestedHarness = [System.IO.Path]::GetFullPath($RequestedAcceptanceHarnessPath)
  if (-not $requestedServer.Equals($expectedServer, [System.StringComparison]::OrdinalIgnoreCase) -or
      -not $requestedHarness.Equals($expectedHarness, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw 'The MCP runtime artifacts must be the exact binaries in this evidence directory fresh Cargo target.'
  }
  return [pscustomobject]@{
    Target = $targetFull
    Server = $expectedServer
    AcceptanceHarness = $expectedHarness
  }
}

function Assert-McpCallerBoundRuntimeCustody {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)][string]$ExpectedServerSha256,
    [Parameter(Mandatory = $true)][string]$ExpectedAcceptanceHarnessSha256
  )

  if ($ExpectedServerSha256 -cnotmatch '^[0-9A-Fa-f]{64}$' -or
      $ExpectedAcceptanceHarnessSha256 -cnotmatch '^[0-9A-Fa-f]{64}$') {
    throw 'The MCP caller-bound artifact hashes must be exact SHA-256 values.'
  }
  $entries = @($Custody.Entries)
  $serverEntries = @($entries | Where-Object Name -ceq 'production_sidecar')
  $harnessEntries = @($entries | Where-Object Name -ceq 'acceptance_harness')
  if ($entries.Count -ne 2 -or $serverEntries.Count -ne 1 -or $harnessEntries.Count -ne 1) {
    throw 'The MCP caller-bound runtime custody must contain exactly the sidecar and acceptance harness.'
  }
  if ([string]$serverEntries[0].Sha256 -cne $ExpectedServerSha256.ToLowerInvariant()) {
    throw 'The MCP production sidecar SHA-256 does not match the caller-bound artifact.'
  }
  if ([string]$harnessEntries[0].Sha256 -cne $ExpectedAcceptanceHarnessSha256.ToLowerInvariant()) {
    throw 'The MCP acceptance harness SHA-256 does not match the caller-bound artifact.'
  }
  return $true
}

function Open-McpMutableDatabaseCustody {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $fullPath = Assert-RegularReleaseFile -Path $Path -Label $Label
  $stream = $null
  try {
    Initialize-McpSingleLinkInspector
    $stream = [System.IO.FileStream]::new(
      [CodeHangarMcpSingleLinkInspector]::OpenExistingNoFollowReadSharedWrite($fullPath),
      [System.IO.FileAccess]::Read
    )
    Assert-McpSingleLinkStream -Stream $stream -Label $Label
    $custody = [pscustomobject]@{
      Path = $fullPath
      Label = $Label
      Identity = [CodeHangarMcpSingleLinkInspector]::GetIdentity($stream.SafeFileHandle)
      Stream = $stream
      Locks = [System.Collections.Generic.List[System.IDisposable]]::new()
    }
    $custody.Locks.Add($stream)
    $stream = $null
    [void](Assert-McpMutableDatabaseCustodyState -Custody $custody)
    return $custody
  } catch {
    if ($null -ne $stream) { $stream.Dispose() }
    throw
  }
}

function Assert-McpMutableDatabaseCustodyState {
  param([Parameter(Mandatory = $true)]$Custody)
  if ($null -eq $Custody.Stream -or -not $Custody.Stream.CanRead -or
      [string]$Custody.Identity -cnotmatch '^[0-9a-f]{8}:[0-9a-f]{16}$') {
    throw "$($Custody.Label) lost its mutable database custody handle."
  }
  Assert-FixedLocalPathChain -Path ([string]$Custody.Path) -Label ([string]$Custody.Label) -RequireExisting
  Assert-McpSingleLinkStream -Stream $Custody.Stream -Label ([string]$Custody.Label)
  $heldIdentity = [CodeHangarMcpSingleLinkInspector]::GetIdentity($Custody.Stream.SafeFileHandle)
  if ($heldIdentity -cne [string]$Custody.Identity) {
    throw "$($Custody.Label) changed identity through its held handle."
  }
  $pathStream = $null
  try {
    $pathStream = [System.IO.FileStream]::new(
      [CodeHangarMcpSingleLinkInspector]::OpenExistingNoFollowReadSharedWrite([string]$Custody.Path),
      [System.IO.FileAccess]::Read
    )
    Assert-McpSingleLinkStream -Stream $pathStream -Label ([string]$Custody.Label)
    if ([CodeHangarMcpSingleLinkInspector]::GetIdentity($pathStream.SafeFileHandle) -cne [string]$Custody.Identity) {
      throw "$($Custody.Label) path no longer names the held database object."
    }
  } finally {
    if ($null -ne $pathStream) { $pathStream.Dispose() }
  }
  return $true
}

function Assert-McpContinuousFixtureCustody {
  param(
    [Parameter(Mandatory = $true)]$BinaryCustody,
    [Parameter(Mandatory = $true)]$FixtureCustody,
    [Parameter(Mandatory = $true)]$ConfigCustody,
    [Parameter(Mandatory = $true)]$DatabaseCustody,
    [Parameter(Mandatory = $true)]$KeyCustody
  )
  [void](Assert-McpRuntimeCustodyState -Custody $BinaryCustody -Label 'The MCP production sidecar and acceptance harness')
  [void](Assert-McpExactSingleLinkCustodyState -Custody $FixtureCustody -Label 'The MCP fixture file')
  [void](Assert-McpExactSingleLinkCustodyState -Custody $ConfigCustody -Label 'The isolated MCP client configurations')
  [void](Assert-McpMutableDatabaseCustodyState -Custody $DatabaseCustody)
  [void](Assert-McpExactSingleLinkCustodyState -Custody $KeyCustody -Label 'The synthetic MCP database key')
  return $true
}

function Remove-McpSecretFileSecurely {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $fullPath = [System.IO.Path]::GetFullPath($Path)
  if (-not (Test-Path -LiteralPath $fullPath -PathType Leaf)) { return }
  [void](Assert-FixedLocalPathChain -Path $fullPath -Label $Label -RequireExisting)
  $stream = $null
  try {
    Initialize-McpSingleLinkInspector
    $stream = [System.IO.FileStream]::new(
      [CodeHangarMcpSingleLinkInspector]::OpenExistingNoFollowWrite($fullPath),
      [System.IO.FileAccess]::ReadWrite
    )
    Assert-McpSingleLinkStream -Stream $stream -Label $Label
    $remaining = [long]$stream.Length
    $zeroes = [byte[]]::new(8192)
    $stream.Position = 0
    while ($remaining -gt 0) {
      $count = [int][Math]::Min([long]$zeroes.Length, $remaining)
      $stream.Write($zeroes, 0, $count)
      $remaining -= $count
    }
    $stream.Flush($true)
    $stream.SetLength(0)
    $stream.Flush($true)
    Assert-McpSingleLinkStream -Stream $stream -Label $Label
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
  }
  Remove-Item -LiteralPath $fullPath -Force -ErrorAction Stop
  if (Test-Path -LiteralPath $fullPath) { throw "$Label could not be removed." }
}

function Write-McpCreateNewJson {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)]$Value,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $fullPath = [System.IO.Path]::GetFullPath($Path)
  $parent = [System.IO.Path]::GetDirectoryName($fullPath)
  [void](Assert-FixedLocalPathChain -Path $parent -Label "$Label parent" -RequireExisting)
  if (Test-Path -LiteralPath $fullPath) { throw "$Label refuses to overwrite: $fullPath" }
  $bytes = [System.Text.UTF8Encoding]::new($false).GetBytes((($Value | ConvertTo-Json -Depth 12) + "`n"))
  if ($bytes.Length -le 0 -or $bytes.Length -gt 1048576) { throw "$Label has an invalid output size." }
  $stream = $null
  try {
    Initialize-McpSingleLinkInspector
    $stream = [System.IO.FileStream]::new(
      [CodeHangarMcpSingleLinkInspector]::CreateNewNoFollow($fullPath),
      [System.IO.FileAccess]::ReadWrite
    )
    Assert-McpSingleLinkStream -Stream $stream -Label $Label
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Flush($true)
    if ($stream.Length -ne $bytes.Length) { throw "$Label did not persist its exact bytes." }
    Assert-McpSingleLinkStream -Stream $stream -Label $Label
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
  }
}

function Invoke-McpFixtureSmokeSelfTest {
  $pwshCommand = Get-Command 'pwsh.exe' -CommandType Application -ErrorAction Stop | Select-Object -First 1
  $pwsh = [System.IO.Path]::GetFullPath($pwshCommand.Source)
  [void](Assert-RegularReleaseFile -Path $pwsh -Label 'The MCP fixture self-test PowerShell')
  $selfTestRoot = Join-Path $repoRoot ".local\acceptance\mcp-fixture-smoke-selftest-$([guid]::NewGuid().ToString('N'))"
  New-Item -ItemType Directory -Path $selfTestRoot -Force | Out-Null
  try {
    $env:CODEHANGAR_MCP_AMBIENT_SENTINEL = 'must-not-cross'
    $environmentProbe = Invoke-McpBoundedProcess `
      -Executable $pwsh `
      -Arguments @('-NoProfile', '-Command', '[Console]::Out.Write($env:CODEHANGAR_MCP_TOKEN + "|" + $env:CODEHANGAR_MCP_AMBIENT_SENTINEL)') `
      -WorkingDirectory $selfTestRoot `
      -AdditionalEnvironment @{ CODEHANGAR_MCP_TOKEN = 'intended-token' } `
      -SensitiveValues @('another-protected-value') `
      -TimeoutMilliseconds 10000 `
      -MaximumStdoutBytes 4096 `
      -MaximumStderrBytes 4096 `
      -Label 'MCP fixture environment self-test'
    if ($environmentProbe.Stdout -cne 'intended-token|') {
      throw 'The MCP fixture process did not enforce its exact child environment.'
    }

    $overflowRejected = $false
    $overflowMessage = ''
    try {
      [void](Invoke-McpBoundedProcess `
        -Executable $pwsh `
        -Arguments @('-NoProfile', '-Command', '[Console]::Out.Write("x" * 8192)') `
        -WorkingDirectory $selfTestRoot `
        -TimeoutMilliseconds 10000 `
        -MaximumStdoutBytes 1024 `
        -MaximumStderrBytes 1024 `
        -Label 'MCP fixture overflow self-test')
    } catch {
      $overflowMessage = $_.Exception.Message
      $overflowRejected = $overflowMessage -like '*bounded stdout/stderr allowance*'
    }
    if (-not $overflowRejected) {
      throw "The MCP fixture process did not reject stdout overflow with the expected failure: $overflowMessage"
    }

    $secretRejected = $false
    try {
      [void](Invoke-McpBoundedProcess `
        -Executable $pwsh `
        -Arguments @('-NoProfile', '-Command', '[Console]::Out.Write($env:CODEHANGAR_MCP_TOKEN)') `
        -WorkingDirectory $selfTestRoot `
        -AdditionalEnvironment @{ CODEHANGAR_MCP_TOKEN = 'protected-token' } `
        -SensitiveValues @('protected-token') `
        -TimeoutMilliseconds 10000 `
        -MaximumStdoutBytes 4096 `
        -MaximumStderrBytes 4096 `
        -Label 'MCP fixture secret self-test')
    } catch {
      $secretRejected = $_.Exception.Message -like '*exposed a protected value*'
    }
    if (-not $secretRejected) { throw 'The MCP fixture process did not reject protected output.' }

    $marker = Join-Path $selfTestRoot 'descendant-marker.txt'
    $descendantScript = Join-Path $selfTestRoot 'descendant.ps1'
    $parentScript = Join-Path $selfTestRoot 'parent.ps1'
    [System.IO.File]::WriteAllText(
      $descendantScript,
      "Start-Sleep -Milliseconds 2500`n[System.IO.File]::WriteAllText('$($marker.Replace("'", "''"))','escaped')`n",
      [System.Text.UTF8Encoding]::new($false)
    )
    [System.IO.File]::WriteAllText(
      $parentScript,
      "Start-Process -FilePath '$($pwsh.Replace("'", "''"))' -ArgumentList @('-NoProfile','-File','$($descendantScript.Replace("'", "''"))') -NoNewWindow`n",
      [System.Text.UTF8Encoding]::new($false)
    )
    $timeoutRejected = $false
    try {
      [void](Invoke-McpBoundedProcess `
        -Executable $pwsh `
        -Arguments @('-NoProfile', '-File', $parentScript) `
        -WorkingDirectory $selfTestRoot `
        -TimeoutMilliseconds 750 `
        -MaximumStdoutBytes 4096 `
        -MaximumStderrBytes 4096 `
        -Label 'MCP fixture descendant self-test')
    } catch {
      $timeoutRejected = $_.Exception.Message -like '*single process-and-drain deadline*'
    }
    Start-Sleep -Milliseconds 3000
    if (-not $timeoutRejected -or (Test-Path -LiteralPath $marker)) {
      throw 'The MCP fixture process did not terminate its inherited-pipe descendant within one deadline.'
    }

    $blockedInputRejected = $false
    try {
      [void](Invoke-McpBoundedProcess `
        -Executable $pwsh `
        -Arguments @('-NoProfile', '-Command', 'Start-Sleep -Seconds 30') `
        -WorkingDirectory $selfTestRoot `
        -StandardInputText ('i' * 65536) `
        -TimeoutMilliseconds 750 `
        -MaximumStdoutBytes 4096 `
        -MaximumStderrBytes 4096 `
        -Label 'MCP fixture blocked-stdin self-test')
    } catch {
      $blockedInputRejected = $_.Exception.Message -like '*single process-and-drain deadline*'
    }
    if (-not $blockedInputRejected) {
      throw 'The MCP fixture process allowed blocked stdin to escape the one deadline.'
    }

    $validTools = [System.Collections.Generic.List[object]]::new()
    $validTools.Add([ordered]@{ name = 'list_catalog'; title = 'List projects'; description = 'fixture'; inputSchema = [ordered]@{ type = 'object'; properties = [ordered]@{}; additionalProperties = $false }; annotations = [ordered]@{ readOnlyHint = $true } })
    $validTools.Add([ordered]@{ name = 'get_project_context'; title = 'Get context'; description = 'fixture'; inputSchema = [ordered]@{ type = 'object'; properties = [ordered]@{ projectId = [ordered]@{ type = 'integer'; description = 'The Code Hangar project id.' } }; required = @('projectId'); additionalProperties = $false }; annotations = [ordered]@{ readOnlyHint = $true } })
    foreach ($toolName in @('list_context_files', 'list_project_nav', 'explain_folder', 'project_git_status', 'list_adapters', 'list_my_requests')) {
      $validTools.Add([ordered]@{ name = $toolName; title = $toolName; description = 'fixture'; inputSchema = [ordered]@{ type = 'object'; properties = [ordered]@{}; additionalProperties = $false }; annotations = [ordered]@{ readOnlyHint = $true } })
    }
    $catalogPayload = '{"projects":[{"id":7,"name":"Example Git project","path":"C:\\Fixture","source":"fixture","contextCount":1,"pinned":false,"protectedLevel":null,"scanState":"ready","scanRootId":null,"antigravityName":null,"isCurrent":false,"app":null,"apps":[]}]}'
    $contextPayload = '{"project":{"id":7,"name":"Example Git project","path":"C:\\Fixture","source":"fixture","contextCount":1,"protectedLevel":null,"scanState":"ready","scanRootId":null},"contextFiles":[{"navId":1,"nodeId":2,"projectId":7,"path":"C:\\Fixture\\README.md","displayName":"README.md","priority":1,"contextRank":1,"contextGroup":"primary","recommendationReason":"fixture","recommended":true,"isSensitive":false,"protectedLevel":null}],"bodyContentIncluded":false}'
    $validTranscript = @(
      ([ordered]@{ jsonrpc = '2.0'; id = 1; result = [ordered]@{
            protocolVersion = '2025-03-26'; capabilities = [ordered]@{ tools = [ordered]@{}; resources = [ordered]@{} }
            serverInfo = [ordered]@{ name = 'code-hangar'; version = '0.1.3' }; instructions = 'fixture'
          } } | ConvertTo-Json -Depth 10 -Compress),
      ([ordered]@{ jsonrpc = '2.0'; id = 2; result = [ordered]@{ tools = @($validTools) } } | ConvertTo-Json -Depth 10 -Compress),
      ([ordered]@{ jsonrpc = '2.0'; id = 3; result = [ordered]@{ content = @([ordered]@{ type = 'text'; text = $catalogPayload }); isError = $false } } | ConvertTo-Json -Depth 10 -Compress),
      ([ordered]@{ jsonrpc = '2.0'; id = 4; result = [ordered]@{ content = @([ordered]@{ type = 'text'; text = $contextPayload }); isError = $false } } | ConvertTo-Json -Depth 10 -Compress)
    ) -join "`n"
    $parsedTranscript = @(ConvertFrom-McpJsonRpcTranscript `
        -Transcript ($validTranscript + "`n") `
        -ExpectedProjectId 7 `
        -ExpectedProjectName 'Example Git project' `
        -Label 'MCP parser self-test')
    if ($parsedTranscript.Count -ne 4) { throw 'The MCP strict parser lost a valid response.' }
    $validLines = @($validTranscript -split "`n")
    foreach ($adversarialTranscript in @(
        (@($validLines[0], $validLines[1], $validLines[2], $validLines[2]) -join "`n"),
        ($validTranscript + "`n" + $validLines[0]),
        ($validTranscript.Replace('"jsonrpc":"2.0"', '"jsonrpc":"1.0"')),
        ('{"jsonrpc":"2.0","jsonrpc":"2.0","id":1,"result":{}}' + "`n" + ($validLines[1..3] -join "`n")),
        ($validTranscript.Replace('"serverInfo":{"name":"code-hangar"', '"serverInfo":{"name":"code-hangar","name":"code-hangar"')),
        ($validTranscript.Replace('"readOnlyHint":true', '"readOnlyHint":false')),
        ($validTranscript.Replace('"name":"list_my_requests"', '"name":"read_file_body"')),
        ($validTranscript.Replace('"type":"integer","description":"The Code Hangar project id."', '"type":"number","description":"The Code Hangar project id."')),
        ($validTranscript.Replace('\"apps\":[]', '\"apps\":[],\"body\":\"secret\"')),
        ($validTranscript.Replace('\"displayName\":\"README.md\"', '\"displayName\":\"README.md\",\"body\":\"secret\"')),
        ($validTranscript.Replace('\"bodyContentIncluded\":false', '\"bodyContentIncluded\":true'))
      )) {
      $parserRejected = $false
      try {
        [void](ConvertFrom-McpJsonRpcTranscript `
            -Transcript $adversarialTranscript `
            -ExpectedProjectId 7 `
            -ExpectedProjectName 'Example Git project' `
            -Label 'MCP adversarial parser self-test')
      } catch { $parserRejected = $true }
      if (-not $parserRejected) { throw 'The MCP strict parser accepted an adversarial transcript.' }
    }

    $junctionTarget = Join-Path $selfTestRoot 'junction-target'
    $junctionPath = Join-Path $selfTestRoot 'junction-path'
    New-Item -ItemType Directory -Path $junctionTarget | Out-Null
    New-Item -ItemType Junction -Path $junctionPath -Target $junctionTarget | Out-Null
    $junctionRejected = $false
    try { Assert-FixedLocalPathChain -Path $junctionPath -Label 'The MCP junction self-test' -RequireExisting }
    catch { $junctionRejected = $true }
    if (-not $junctionRejected) { throw 'The MCP fixture path gate accepted a junction.' }

    $hardLinkSource = Join-Path $selfTestRoot 'hardlink-source.json'
    $hardLinkAlias = Join-Path $selfTestRoot 'hardlink-alias.json'
    [System.IO.File]::WriteAllText($hardLinkSource, '{}', [System.Text.UTF8Encoding]::new($false))
    New-Item -ItemType HardLink -Path $hardLinkAlias -Target $hardLinkSource | Out-Null
    $hardLinkRejected = $false
    try {
      $hardLinkCustody = Open-McpExactSingleLinkCustody `
        -Files @([pscustomobject]@{ Name = 'hardlink'; Label = 'The MCP hard-link self-test'; Path = $hardLinkSource }) `
        -Schema 'codehangar/mcp-hardlink-selftest/1' `
        -Label 'The MCP hard-link self-test'
      Close-ReleaseArtifactLocks -Locks $hardLinkCustody.Locks
    } catch { $hardLinkRejected = $true }
    if (-not $hardLinkRejected) { throw 'The MCP fixture custody gate accepted a hard-linked file.' }

    $mutableDbPath = Join-Path $selfTestRoot 'mutable-custody.sqlite3'
    $mutableDbAlias = Join-Path $selfTestRoot 'mutable-custody-alias.sqlite3'
    [System.IO.File]::WriteAllBytes($mutableDbPath, [byte[]](1, 2, 3, 4))
    $mutableDbCustody = Open-McpMutableDatabaseCustody `
      -Path $mutableDbPath `
      -Label 'The MCP mutable database custody self-test'
    $mutableLinkMutationRejected = $false
    try {
      try {
        New-Item -ItemType HardLink -Path $mutableDbAlias -Target $mutableDbPath -ErrorAction Stop | Out-Null
        [void](Assert-McpMutableDatabaseCustodyState -Custody $mutableDbCustody)
      } catch {
        $mutableLinkMutationRejected = $true
      }
    } finally {
      Close-ReleaseArtifactLocks -Locks $mutableDbCustody.Locks
    }
    if (-not $mutableLinkMutationRejected) {
      throw 'The MCP mutable database custody missed a hard-link count change.'
    }
    Remove-Item -LiteralPath $mutableDbAlias, $mutableDbPath -Force -ErrorAction SilentlyContinue

    $secureCreateNewPath = Join-Path $selfTestRoot 'secure-create-new.json'
    Write-McpCreateNewJson `
      -Path $secureCreateNewPath `
      -Value ([ordered]@{ schema = 'codehangar/mcp-create-new-selftest/1'; status = 'PASS' }) `
      -Label 'The MCP secure CreateNew self-test'
    $secureCreateNewCustody = Open-McpExactSingleLinkCustody `
      -Files @([pscustomobject]@{ Name = 'secure'; Label = 'The MCP secure CreateNew self-test'; Path = $secureCreateNewPath }) `
      -Schema 'codehangar/mcp-create-new-selftest/1' `
      -Label 'The MCP secure CreateNew self-test'
    Close-ReleaseArtifactLocks -Locks $secureCreateNewCustody.Locks
    $overwriteRejected = $false
    try {
      Write-McpCreateNewJson `
        -Path $secureCreateNewPath `
        -Value ([ordered]@{ status = 'FORGED' }) `
        -Label 'The MCP secure CreateNew overwrite self-test'
    } catch { $overwriteRejected = $true }
    if (-not $overwriteRejected) { throw 'The MCP secure CreateNew primitive overwrote an existing file.' }

    $utf16Secret = 'secret-' + [guid]::NewGuid().ToString('N')
    $utf16SecretPath = Join-Path $selfTestRoot 'utf16-secret.bin'
    [System.IO.File]::WriteAllBytes($utf16SecretPath, [System.Text.Encoding]::Unicode.GetBytes($utf16Secret))
    $utf16SecretRejected = $false
    try { Assert-McpEvidenceContainsNoSecrets -Root $selfTestRoot -Secrets @($utf16Secret) }
    catch { $utf16SecretRejected = $true }
    if (-not $utf16SecretRejected) { throw 'The MCP evidence scan missed a UTF-16 secret.' }
    Remove-Item -LiteralPath $utf16SecretPath -Force -ErrorAction Stop

    $adsPath = Join-Path $selfTestRoot 'alternate-stream.txt'
    [System.IO.File]::WriteAllText($adsPath, 'ordinary', [System.Text.UTF8Encoding]::new($false))
    Set-Content -LiteralPath $adsPath -Stream 'hidden-secret' -Value 'secret-in-ads' -NoNewline -ErrorAction Stop
    $adsRejected = $false
    try { Assert-McpEvidenceContainsNoSecrets -Root $selfTestRoot -Secrets @() }
    catch { $adsRejected = $_.Exception.Message -like '*alternate data streams*' }
    if (-not $adsRejected) { throw 'The MCP evidence scan accepted an alternate data stream.' }
    Remove-Item -LiteralPath $adsPath -Force -ErrorAction Stop

    $scanScopeRoot = Join-Path $selfTestRoot 'secret-scan-scope'
    $scanTargetExamples = Join-Path $scanScopeRoot 'mcp-target\release\examples'
    $scanAdjacentRoot = Join-Path $scanScopeRoot 'adjacent-evidence'
    $scanSubstitutedTarget = Join-Path $scanScopeRoot 'substituted-target'
    New-Item -ItemType Directory `
      -Path $scanTargetExamples, $scanAdjacentRoot, $scanSubstitutedTarget `
      -Force `
      -ErrorAction Stop | Out-Null
    $scanSecret = 'scope-secret-' + [guid]::NewGuid().ToString('N')
    $scanTarget = Join-Path $scanScopeRoot 'mcp-target'
    $scanServer = Join-Path $scanScopeRoot 'mcp-target\release\code-hangar-mcp.exe'
    $scanHarness = Join-Path $scanTargetExamples 'acceptance_fixture.exe'
    $scanAdjacentFile = Join-Path $scanAdjacentRoot 'must-be-scanned.txt'
    foreach ($path in @($scanServer, $scanHarness, $scanAdjacentFile)) {
      [System.IO.File]::WriteAllText($path, $scanSecret, [System.Text.UTF8Encoding]::new($false))
    }
    $adjacentSecretRejected = $false
    try {
      Assert-McpEvidenceContainsNoSecrets `
        -Root $scanScopeRoot `
        -Secrets @($scanSecret) `
        -ExcludedBuildTarget $scanTarget
    } catch {
      $adjacentSecretRejected = $_.Exception.Message.Contains(
        $scanAdjacentFile,
        [System.StringComparison]::OrdinalIgnoreCase
      )
    }
    if (-not $adjacentSecretRejected) {
      throw 'The MCP evidence scan did not inspect an adjacent lifecycle-evidence directory.'
    }
    Remove-Item -LiteralPath $scanAdjacentFile -Force -ErrorAction Stop
    Assert-McpEvidenceContainsNoSecrets `
      -Root $scanScopeRoot `
      -Secrets @($scanSecret) `
      -ExcludedBuildTarget $scanTarget

    $substitutedExclusionRejected = $false
    try {
      Assert-McpEvidenceContainsNoSecrets `
        -Root $scanScopeRoot `
        -Secrets @() `
        -ExcludedBuildTarget $scanSubstitutedTarget
    } catch {
      $substitutedExclusionRejected = $_.Exception.Message -like '*exact canonical evidence mcp-target*'
    }
    if (-not $substitutedExclusionRejected) {
      throw 'The MCP evidence scan accepted a substituted build-target exclusion.'
    }

    $contractRoot = Join-Path $selfTestRoot 'fixture-contract'
    $contractHome = Join-Path $contractRoot 'home'
    New-Item -ItemType Directory -Path (Join-Path $contractHome '.cursor'), (Join-Path $contractHome '.codex') -Force | Out-Null
    $contractDb = Join-Path $contractRoot 'codehangar.sqlite3'
    $contractFixturePath = Join-Path $contractRoot 'fixture.json'
    $claudeConfig = Join-Path $contractHome '.claude.json'
    $cursorConfig = Join-Path $contractHome '.cursor\mcp.json'
    $codexConfig = Join-Path $contractHome '.codex\config.toml'
    foreach ($path in @($contractDb, $claudeConfig, $cursorConfig, $codexConfig)) {
      [System.IO.File]::WriteAllText($path, 'fixture', [System.Text.UTF8Encoding]::new($false))
    }
    $fixtureContract = [ordered]@{
      schemaVersion = 4
      root = $contractRoot
      home = $contractHome
      dbPath = $contractDb
      serverPath = $pwsh
      acceptanceHarnessPath = $pwsh
      serverBlake3 = ('a' * 64)
      acceptanceHarnessBlake3 = ('b' * 64)
      sentinel = 'CODEHANGAR_SENTINEL_123456'
      activityFloor = 0
      project = [ordered]@{ id = 7; name = 'Example Git project' }
      marker = [ordered]@{ agentId = 4; agentName = ('CodeHangar MCP acceptance ' + ('c' * 32)); capability = 'fixture-capability'; nonce = 'fixture-nonce'; bindingBlake3 = ('d' * 64); clientsBlake3 = ('e' * 64) }
      clients = [ordered]@{
        claude = [ordered]@{ agentId = 1; agentName = 'Claude'; token = 'fixture-token-claude'; configPath = $claudeConfig }
        cursor = [ordered]@{ agentId = 2; agentName = 'Cursor'; token = 'fixture-token-cursor'; configPath = $cursorConfig }
        codex = [ordered]@{ agentId = 3; agentName = 'ChatGPT'; token = 'fixture-token-codex'; configPath = $codexConfig }
      }
    }
    [System.IO.File]::WriteAllText(
      $contractFixturePath,
      (($fixtureContract | ConvertTo-Json -Depth 6) + "`n"),
      [System.Text.UTF8Encoding]::new($false)
    )
    $contractCustody = Open-McpExactSingleLinkCustody `
      -Files @([pscustomobject]@{ Name = 'fixture'; Label = 'The self-test MCP fixture'; Path = $contractFixturePath }) `
      -Schema 'codehangar/mcp-fixture-custody/1' `
      -Label 'The self-test MCP fixture'
    try {
      $parsedContract = Read-McpLockedFixtureJson -Custody $contractCustody
      Assert-McpFixtureContract `
        -Fixture $parsedContract `
        -ExpectedRoot $contractRoot `
        -ExpectedServer $pwsh `
        -ExpectedHarness $pwsh
      $originalServerPath = [string]$parsedContract.serverPath
      $parsedContract.serverPath = $contractDb
      $serverSubstitutionRejected = $false
      try {
        Assert-McpFixtureContract `
          -Fixture $parsedContract `
          -ExpectedRoot $contractRoot `
          -ExpectedServer $pwsh `
          -ExpectedHarness $pwsh
      } catch {
        $serverSubstitutionRejected = $_.Exception.Message -like '*exact requested fixture, sidecar and acceptance harness paths*'
      }
      if (-not $serverSubstitutionRejected) {
        throw 'The MCP fixture consumer did not reject a substituted sidecar path.'
      }
      $parsedContract.serverPath = $originalServerPath
      $parsedContract.acceptanceHarnessPath = $contractDb
      $harnessSubstitutionRejected = $false
      try {
        Assert-McpFixtureContract `
          -Fixture $parsedContract `
          -ExpectedRoot $contractRoot `
          -ExpectedServer $pwsh `
          -ExpectedHarness $pwsh
      } catch {
        $harnessSubstitutionRejected = $_.Exception.Message -like '*exact requested fixture, sidecar and acceptance harness paths*'
      }
      if (-not $harnessSubstitutionRejected) {
        throw 'The MCP fixture consumer did not reject a substituted acceptance harness path.'
      }
    } finally {
      Close-ReleaseArtifactLocks -Locks $contractCustody.Locks
    }

    $runtimeTarget = Join-Path $selfTestRoot 'mcp-target'
    $runtimeRelease = Join-Path $runtimeTarget 'release'
    $runtimeExamples = Join-Path $runtimeRelease 'examples'
    New-Item -ItemType Directory -Path $runtimeExamples -Force -ErrorAction Stop | Out-Null
    $runtimeServer = Join-Path $runtimeRelease 'code-hangar-mcp.exe'
    $runtimeHarness = Join-Path $runtimeExamples 'acceptance_fixture.exe'
    [System.IO.File]::WriteAllText(
      $runtimeServer,
      'synthetic-production-sidecar',
      [System.Text.UTF8Encoding]::new($false)
    )
    [System.IO.File]::WriteAllText(
      $runtimeHarness,
      'synthetic-acceptance-harness',
      [System.Text.UTF8Encoding]::new($false)
    )
    $runtimePaths = Resolve-McpEvidenceBoundRuntimePaths `
      -EvidenceDirectory $selfTestRoot `
      -RequestedServerPath $runtimeServer `
      -RequestedAcceptanceHarnessPath $runtimeHarness
    $wrongRuntimePathRejected = $false
    try {
      [void](Resolve-McpEvidenceBoundRuntimePaths `
          -EvidenceDirectory $selfTestRoot `
          -RequestedServerPath $runtimeHarness `
          -RequestedAcceptanceHarnessPath $runtimeHarness)
    } catch {
      $wrongRuntimePathRejected = $_.Exception.Message -like '*exact binaries in this evidence directory*'
    }
    if (-not $wrongRuntimePathRejected) {
      throw 'The MCP fixture consumer accepted a runtime artifact outside its exact evidence-bound slot.'
    }

    $expectedServerSha256 = (Get-FileHash -LiteralPath $runtimeServer -Algorithm SHA256).Hash.ToLowerInvariant()
    $expectedHarnessSha256 = (Get-FileHash -LiteralPath $runtimeHarness -Algorithm SHA256).Hash.ToLowerInvariant()
    $parentServerStream = $null
    $parentHarnessStream = $null
    $runtimeCustody = $null
    try {
      $parentServerStream = [System.IO.FileStream]::new(
        $runtimePaths.Server,
        [System.IO.FileMode]::Open,
        [System.IO.FileAccess]::Read,
        [System.IO.FileShare]::Read
      )
      $parentHarnessStream = [System.IO.FileStream]::new(
        $runtimePaths.AcceptanceHarness,
        [System.IO.FileMode]::Open,
        [System.IO.FileAccess]::Read,
        [System.IO.FileShare]::Read
      )
      $runtimeCustody = Open-McpRuntimeCustody `
        -Files @(
          [pscustomobject]@{ Name = 'production_sidecar'; Label = 'The self-test MCP sidecar'; Path = $runtimePaths.Server },
          [pscustomobject]@{ Name = 'acceptance_harness'; Label = 'The self-test MCP harness'; Path = $runtimePaths.AcceptanceHarness }
        ) `
        -Schema 'codehangar/mcp-runtime-custody/1' `
        -Label 'The self-test MCP runtime artifacts'
      [void](Assert-McpCallerBoundRuntimeCustody `
          -Custody $runtimeCustody `
          -ExpectedServerSha256 $expectedServerSha256 `
          -ExpectedAcceptanceHarnessSha256 $expectedHarnessSha256)

      foreach ($artifactPath in @($runtimePaths.Server, $runtimePaths.AcceptanceHarness)) {
        $writeRejected = $false
        try {
          $writer = [System.IO.File]::Open(
            $artifactPath,
            [System.IO.FileMode]::Open,
            [System.IO.FileAccess]::Write,
            [System.IO.FileShare]::ReadWrite -bor [System.IO.FileShare]::Delete
          )
          $writer.Dispose()
        } catch {
          $writeRejected = $true
        }
        $deleteRejected = $false
        try {
          [System.IO.File]::Delete($artifactPath)
        } catch {
          $deleteRejected = $true
        }
        if (-not $writeRejected -or -not $deleteRejected -or
            -not (Test-Path -LiteralPath $artifactPath -PathType Leaf)) {
          throw 'Overlapping parent and child MCP custody allowed runtime artifact replacement.'
        }
      }

      $mismatchedHashRejected = $false
      try {
        [void](Assert-McpCallerBoundRuntimeCustody `
            -Custody $runtimeCustody `
            -ExpectedServerSha256 ('0' * 64) `
            -ExpectedAcceptanceHarnessSha256 $expectedHarnessSha256)
      } catch {
        $mismatchedHashRejected = $_.Exception.Message -like '*sidecar SHA-256 does not match*'
      }
      if (-not $mismatchedHashRejected) {
        throw 'The MCP fixture consumer accepted a sidecar outside the caller-bound hash.'
      }
    } finally {
      if ($null -ne $runtimeCustody) { Close-ReleaseArtifactLocks -Locks $runtimeCustody.Locks }
      if ($null -ne $parentHarnessStream) { $parentHarnessStream.Dispose() }
      if ($null -ne $parentServerStream) { $parentServerStream.Dispose() }
    }
    [System.IO.File]::WriteAllText(
      $runtimeServer,
      'custody-released',
      [System.Text.UTF8Encoding]::new($false)
    )
    Write-Host 'PASS: MCP fixture contract/custody, caller-bound runtime paths/hashes, exact build-target scan scope, mutable DB identity, ADS/secret scan, process bounds, blocked stdin, exact child environment, protected output, strict JSON-RPC parsing, junction/hard-link refusal and descendant cleanup.' -ForegroundColor Green
  } finally {
    Remove-Item Env:\CODEHANGAR_MCP_AMBIENT_SENTINEL -ErrorAction SilentlyContinue
    if (Test-Path -LiteralPath $selfTestRoot) {
      Remove-Item -LiteralPath $selfTestRoot -Recurse -Force -ErrorAction Stop
    }
  }
}

function Assert-McpExactPropertySet {
  param(
    [Parameter(Mandatory = $true)][object]$Value,
    [Parameter(Mandatory = $true)][string[]]$Expected,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $actual = @($Value.PSObject.Properties | ForEach-Object { [string]$_.Name })
  $actualSorted = @($actual)
  $expectedSorted = @($Expected)
  [System.Array]::Sort($actualSorted, [System.StringComparer]::Ordinal)
  [System.Array]::Sort($expectedSorted, [System.StringComparer]::Ordinal)
  if (($actualSorted -join "`n") -cne ($expectedSorted -join "`n")) {
    throw "$Label has unexpected or missing properties."
  }
}

function Read-McpLockedFixtureJson {
  param([Parameter(Mandatory = $true)]$Custody)
  [void](Assert-CodeHangarExactFileCustodyState -Custody $Custody -Label 'The MCP fixture file')
  $entry = @($Custody.Entries | Where-Object Name -ceq 'fixture')
  if ($entry.Count -ne 1 -or [long]$entry[0].Length -le 0 -or [long]$entry[0].Length -gt 1048576) {
    throw 'The locked MCP fixture file has an invalid size.'
  }
  $stream = $entry[0].Stream
  $stream.Position = 0
  $bytes = [byte[]]::new([int]$entry[0].Length)
  $offset = 0
  while ($offset -lt $bytes.Length) {
    $read = $stream.Read($bytes, $offset, $bytes.Length - $offset)
    if ($read -le 0) { throw 'The locked MCP fixture file ended before its bound length.' }
    $offset += $read
  }
  $stream.Position = 0
  $text = [System.Text.UTF8Encoding]::new($false, $true).GetString($bytes)
  if ($text.Length -eq 0 -or $text[0] -eq [char]0xfeff -or $text.IndexOf([char]0) -ge 0) {
    throw 'The locked MCP fixture file is not canonical UTF-8 JSON.'
  }
  return ConvertFrom-McpStrictJsonObject -Line $text -Label 'The locked MCP fixture file'
}

function Assert-McpFixtureCleanupBoundary {
  param(
    [Parameter(Mandatory = $true)][object]$Fixture,
    [Parameter(Mandatory = $true)][string]$ExpectedRoot,
    [Parameter(Mandatory = $true)][string]$ExpectedServer,
    [Parameter(Mandatory = $true)][string]$ExpectedHarness
  )
  Assert-McpExactPropertySet -Value $Fixture `
    -Expected @(
      'schemaVersion', 'root', 'home', 'dbPath', 'serverPath',
      'acceptanceHarnessPath', 'serverBlake3', 'acceptanceHarnessBlake3',
      'sentinel', 'activityFloor', 'project', 'marker', 'clients'
    ) `
    -Label 'The MCP fixture root'
  $root = [System.IO.Path]::GetFullPath([string]$Fixture.root)
  $fixtureHomePath = [System.IO.Path]::GetFullPath([string]$Fixture.home)
  $dbPath = [System.IO.Path]::GetFullPath([string]$Fixture.dbPath)
  $serverPath = [System.IO.Path]::GetFullPath([string]$Fixture.serverPath)
  $acceptanceHarnessPath = [System.IO.Path]::GetFullPath([string]$Fixture.acceptanceHarnessPath)
  $expectedRootFull = [System.IO.Path]::GetFullPath($ExpectedRoot)
  $expectedServerFull = [System.IO.Path]::GetFullPath($ExpectedServer)
  $expectedHarnessFull = [System.IO.Path]::GetFullPath($ExpectedHarness)
  if (-not $root.Equals($expectedRootFull, [System.StringComparison]::OrdinalIgnoreCase) -or
      -not $fixtureHomePath.Equals((Join-Path $expectedRootFull 'home'), [System.StringComparison]::OrdinalIgnoreCase) -or
      -not $dbPath.Equals((Join-Path $expectedRootFull 'codehangar.sqlite3'), [System.StringComparison]::OrdinalIgnoreCase) -or
      -not $serverPath.Equals($expectedServerFull, [System.StringComparison]::OrdinalIgnoreCase) -or
      -not $acceptanceHarnessPath.Equals($expectedHarnessFull, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw 'The MCP fixture paths do not match the exact requested fixture, sidecar and acceptance harness paths.'
  }
  $expectedClients = [ordered]@{
    claude = Join-Path $fixtureHomePath '.claude.json'
    cursor = Join-Path $fixtureHomePath '.cursor\mcp.json'
    codex = Join-Path $fixtureHomePath '.codex\config.toml'
  }
  Assert-McpExactPropertySet -Value $Fixture.clients -Expected @($expectedClients.Keys) -Label 'The MCP fixture clients'
  foreach ($hostId in $expectedClients.Keys) {
    $client = $Fixture.clients.PSObject.Properties[$hostId].Value
    Assert-McpExactPropertySet -Value $client `
      -Expected @('agentId', 'agentName', 'token', 'configPath') `
      -Label "The $hostId MCP fixture client"
    $configPath = [System.IO.Path]::GetFullPath([string]$client.configPath)
    if (-not $configPath.Equals([string]$expectedClients[$hostId], [System.StringComparison]::OrdinalIgnoreCase)) {
      throw "The $hostId MCP fixture config path is not the exact isolated path."
    }
  }
  return [pscustomobject]@{
    Root = $root
    FixtureHomePath = $fixtureHomePath
    DatabasePath = $dbPath
    ServerPath = $serverPath
    AcceptanceHarnessPath = $acceptanceHarnessPath
    ExpectedClients = $expectedClients
  }
}

function Assert-McpFixtureContract {
  param(
    [Parameter(Mandatory = $true)][object]$Fixture,
    [Parameter(Mandatory = $true)][string]$ExpectedRoot,
    [Parameter(Mandatory = $true)][string]$ExpectedServer,
    [Parameter(Mandatory = $true)][string]$ExpectedHarness
  )
  $boundary = Assert-McpFixtureCleanupBoundary `
    -Fixture $Fixture `
    -ExpectedRoot $ExpectedRoot `
    -ExpectedServer $ExpectedServer `
    -ExpectedHarness $ExpectedHarness
  if (($Fixture.schemaVersion -isnot [int] -and $Fixture.schemaVersion -isnot [long]) -or
      [long]$Fixture.schemaVersion -ne 4) {
    throw 'The MCP fixture schemaVersion must be the integer 4.'
  }
  foreach ($entry in @(
      @{ Path = $boundary.Root; Label = 'The MCP fixture root'; Kind = 'Container' },
      @{ Path = $boundary.FixtureHomePath; Label = 'The MCP fixture home'; Kind = 'Container' },
      @{ Path = $boundary.DatabasePath; Label = 'The MCP fixture database'; Kind = 'Leaf' },
      @{ Path = $boundary.ServerPath; Label = 'The MCP fixture sidecar'; Kind = 'Leaf' },
      @{ Path = $boundary.AcceptanceHarnessPath; Label = 'The MCP acceptance harness'; Kind = 'Leaf' }
    )) {
    Assert-FixedLocalPathChain -Path $entry.Path -Label $entry.Label -RequireExisting
    if (-not (Test-Path -LiteralPath $entry.Path -PathType $entry.Kind)) {
      throw "$($entry.Label) has the wrong filesystem type."
    }
  }
  if ([string]$Fixture.sentinel -cnotmatch '^CODEHANGAR_SENTINEL_[0-9]{1,24}$') {
    throw 'The MCP fixture sentinel is invalid.'
  }
  if (($Fixture.activityFloor -isnot [int] -and $Fixture.activityFloor -isnot [long]) -or
      [long]$Fixture.activityFloor -lt 0) {
    throw 'The MCP fixture activity floor is invalid.'
  }
  foreach ($hashProperty in @('serverBlake3', 'acceptanceHarnessBlake3')) {
    if ([string]$Fixture.$hashProperty -cnotmatch '^[0-9a-f]{64}$') {
      throw "The MCP fixture $hashProperty is invalid."
    }
  }
  Assert-McpExactPropertySet -Value $Fixture.project -Expected @('id', 'name') -Label 'The MCP fixture project'
  if (($Fixture.project.id -isnot [int] -and $Fixture.project.id -isnot [long]) -or
      [long]$Fixture.project.id -le 0 -or
      [string]::IsNullOrWhiteSpace([string]$Fixture.project.name) -or
      ([string]$Fixture.project.name).Length -gt 256 -or
      [string]$Fixture.project.name -match '[\x00-\x1f\x7f]') {
    throw 'The MCP fixture project identity is invalid.'
  }
  Assert-McpExactPropertySet -Value $Fixture.marker `
    -Expected @('agentId', 'agentName', 'capability', 'nonce', 'bindingBlake3', 'clientsBlake3') `
    -Label 'The MCP fixture marker'
  if (($Fixture.marker.agentId -isnot [int] -and $Fixture.marker.agentId -isnot [long]) -or
      [long]$Fixture.marker.agentId -le 0 -or
      [string]$Fixture.marker.agentName -cnotmatch '^CodeHangar MCP acceptance [0-9a-f]{32}$' -or
      [string]::IsNullOrWhiteSpace([string]$Fixture.marker.capability) -or
      ([string]$Fixture.marker.capability).Length -gt 4096 -or
      [string]$Fixture.marker.capability -match '[\x00-\x20\x7f]' -or
      [string]::IsNullOrWhiteSpace([string]$Fixture.marker.nonce) -or
      ([string]$Fixture.marker.nonce).Length -gt 4096 -or
      [string]$Fixture.marker.nonce -match '[\x00-\x20\x7f]' -or
      [string]$Fixture.marker.bindingBlake3 -cnotmatch '^[0-9a-f]{64}$' -or
      [string]$Fixture.marker.clientsBlake3 -cnotmatch '^[0-9a-f]{64}$') {
    throw 'The MCP fixture marker/capability contract is invalid.'
  }
  $seenAgentIds = [System.Collections.Generic.HashSet[long]]::new()
  $seenSecrets = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
  if (-not $seenAgentIds.Add([long]$Fixture.marker.agentId) -or
      -not $seenSecrets.Add([string]$Fixture.marker.capability) -or
      -not $seenSecrets.Add([string]$Fixture.marker.nonce)) {
    throw 'The MCP fixture marker identities and secrets must be distinct.'
  }

  foreach ($hostId in $boundary.ExpectedClients.Keys) {
    $client = $Fixture.clients.PSObject.Properties[$hostId].Value
    $configPath = [System.IO.Path]::GetFullPath([string]$client.configPath)
    Assert-FixedLocalPathChain -Path $configPath -Label "The $hostId MCP fixture config" -RequireExisting
    if (-not (Test-Path -LiteralPath $configPath -PathType Leaf)) {
      throw "The $hostId MCP fixture config is not a regular file."
    }
    $token = [string]$client.token
    $expectedAgentName = switch ($hostId) {
      'claude' { 'Claude' }
      'cursor' { 'Cursor' }
      'codex' { 'ChatGPT' }
      default { throw "Unexpected MCP fixture host: $hostId" }
    }
    if (($client.agentId -isnot [int] -and $client.agentId -isnot [long]) -or
        [long]$client.agentId -le 0 -or
        [string]$client.agentName -cne $expectedAgentName -or
        [string]::IsNullOrWhiteSpace($token) -or $token.Length -gt 4096 -or
        $token -match '[\x00-\x20\x7f]') {
      throw "The $hostId MCP fixture client identity is invalid."
    }
    if (-not $seenAgentIds.Add([long]$client.agentId) -or -not $seenSecrets.Add($token)) {
      throw 'The MCP fixture agent identities and secrets must all be distinct.'
    }
  }
}

if ($PSCmdlet.ParameterSetName -ceq 'SelfTest') {
  Invoke-McpFixtureSmokeSelfTest
  return
}
$env:CARGO_NET_OFFLINE = 'true'
$env:npm_config_offline = 'true'
$fixtureToolchain = Get-CodeHangarReleaseToolchain -RepoRoot $repoRoot
$gitExecutable = $fixtureToolchain.Git
[void](Get-CodeHangarGitContext -RepoRoot $repoRoot -GitExecutable $gitExecutable)
$acceptanceRoot = [System.IO.Path]::GetFullPath((Join-Path $repoRoot ".local\acceptance"))
$EvidenceDir = [System.IO.Path]::GetFullPath($EvidenceDir)
$allowedPrefix = $acceptanceRoot.TrimEnd("\") + "\"
if (-not $EvidenceDir.StartsWith($allowedPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
  throw "EvidenceDir must stay under $acceptanceRoot"
}
New-Item -ItemType Directory -Path $EvidenceDir -Force | Out-Null
[void](Assert-FixedLocalPathChain -Path $EvidenceDir -Label 'The MCP fixture evidence directory' -RequireExisting)

$runtimePaths = Resolve-McpEvidenceBoundRuntimePaths `
  -EvidenceDirectory $EvidenceDir `
  -RequestedServerPath $ServerPath `
  -RequestedAcceptanceHarnessPath $AcceptanceHarnessPath
[void](Assert-FixedLocalPathChain `
    -Path $runtimePaths.Target `
    -Label 'The fresh evidence-bound MCP Cargo target' `
    -RequireExisting)
$server = Assert-RegularReleaseFile `
  -Path $runtimePaths.Server `
  -Label 'The connected-app sidecar' `
  -RequirePe
$acceptanceHarness = Assert-RegularReleaseFile `
  -Path $runtimePaths.AcceptanceHarness `
  -Label 'The MCP acceptance harness' `
  -RequirePe
$fixtureRoot = Join-Path $EvidenceDir "mcp-fixture"
$fixturePath = Join-Path $fixtureRoot "fixture.json"
$reportPath = Join-Path $EvidenceDir "mcp-fixture-smoke.json"
if (Test-Path -LiteralPath $fixtureRoot) {
  throw "The MCP fixture root must be absent so it can be created exactly once: $fixtureRoot"
}
if (Test-Path -LiteralPath $reportPath) {
  throw "Refusing to overwrite existing MCP fixture evidence: $reportPath"
}

$failure = $null
$disconnectFailure = $null
$fixture = $null
$fixtureCustody = $null
$configCustody = $null
$databaseCustody = $null
$keyCustody = $null
$registeredConfigCustodyContractSha256 = $null
$restoredConfigCustodyContractSha256 = $null
$auditCustody = $null
$disconnectCustody = $null
$fixtureCleanupAuthorized = $false
$fixtureTokens = @()
$productionNegative = $null
$forgedDisconnectRejected = $false
$replayRejected = $false
$tokensAbsentFromEvidence = $false
$callerBoundRuntimeHashesValidated = $false
$clientResults = [System.Collections.Generic.List[object]]::new()
$binaryCustodyArguments = @{
  Files = @(
    [pscustomobject]@{
      Name = 'production_sidecar'
      Label = 'The registered production MCP sidecar'
      Path = $server
    },
    [pscustomobject]@{
      Name = 'acceptance_harness'
      Label = 'The synthetic MCP acceptance transport harness'
      Path = $acceptanceHarness
    }
  )
  Schema = 'codehangar/mcp-runtime-custody/1'
  Label = 'The MCP production sidecar and acceptance harness'
}
$binaryCustody = Open-McpRuntimeCustody @binaryCustodyArguments
try {
  [void](Assert-McpRuntimeCustodyState -Custody $binaryCustody -Label $binaryCustodyArguments.Label)
  [void](Assert-McpCallerBoundRuntimeCustody `
      -Custody $binaryCustody `
      -ExpectedServerSha256 $ExpectedServerSha256 `
      -ExpectedAcceptanceHarnessSha256 $ExpectedAcceptanceHarnessSha256)
  $callerBoundRuntimeHashesValidated = $true
  $prepareArguments = @{
    Executable = $acceptanceHarness
    Arguments = @('prepare', $fixtureRoot, $server)
    WorkingDirectory = $repoRoot
    TimeoutMilliseconds = 30000
    MaximumStdoutBytes = 65536
    MaximumStderrBytes = 65536
    Label = 'MCP fixture preparation'
  }
  [void](Invoke-McpBoundedProcess @prepareArguments)
  $fixtureCustodyArguments = @{
    Files = @(
      [pscustomobject]@{
        Name = 'fixture'
        Label = 'The MCP acceptance fixture'
        Path = $fixturePath
      }
    )
    Schema = 'codehangar/mcp-fixture-custody/1'
    Label = 'The MCP fixture file'
  }
  $fixtureCustody = Open-McpExactSingleLinkCustody @fixtureCustodyArguments
  $fixture = Read-McpLockedFixtureJson -Custody $fixtureCustody
  [void](Assert-McpFixtureCleanupBoundary -Fixture $fixture -ExpectedRoot $fixtureRoot -ExpectedServer $server -ExpectedHarness $acceptanceHarness)
  $fixtureCleanupAuthorized = $true
  $fixtureTokens = @(
    @($fixture.clients.PSObject.Properties | ForEach-Object { [string]$_.Value.token }) +
    @([string]$fixture.marker.capability, [string]$fixture.marker.nonce)
  )
  Assert-McpFixtureContract -Fixture $fixture -ExpectedRoot $fixtureRoot -ExpectedServer $server -ExpectedHarness $acceptanceHarness

  $configCustodyArguments = @{
    Files = @($fixture.clients.PSObject.Properties | ForEach-Object {
        [pscustomobject]@{
          Name = "config_$($_.Name)"
          Label = "The isolated $($_.Name) MCP client configuration"
          Path = [string]$_.Value.configPath
        }
      })
    Schema = 'codehangar/mcp-config-custody/1'
    Label = 'The isolated MCP client configurations'
  }
  $configCustody = Open-McpExactSingleLinkCustody @configCustodyArguments
  $registeredConfigCustodyContractSha256 = [string]$configCustody.ContractSha256
  $databaseCustody = Open-McpMutableDatabaseCustody `
    -Path ([string]$fixture.dbPath) `
    -Label 'The synthetic MCP database'
  $databaseKeyPath = ([string]$fixture.dbPath) + '.key.dpapi'
  $keyCustodyArguments = @{
    Files = @([pscustomobject]@{
        Name = 'database_key'
        Label = 'The synthetic MCP database key'
        Path = $databaseKeyPath
      })
    Schema = 'codehangar/mcp-database-key-custody/1'
    Label = 'The synthetic MCP database key'
  }
  $keyCustody = Open-McpExactSingleLinkCustody @keyCustodyArguments

  [void](Assert-McpContinuousFixtureCustody `
      -BinaryCustody $binaryCustody `
      -FixtureCustody $fixtureCustody `
      -ConfigCustody $configCustody `
      -DatabaseCustody $databaseCustody `
      -KeyCustody $keyCustody)
  $firstClient = @($fixture.clients.PSObject.Properties)[0].Value
  $productionProbeArguments = @{
    Executable = $server
    WorkingDirectory = $repoRoot
    AdditionalEnvironment = @{
      CODEHANGAR_MCP_TOKEN = [string]$firstClient.token
      CODEHANGAR_DB_PATH = [string]$fixture.dbPath
    }
    SensitiveValues = $fixtureTokens
    TimeoutMilliseconds = 10000
    MaximumStdoutBytes = 4096
    MaximumStderrBytes = 4096
    ExpectedExitCodes = @(1)
    Label = 'Production MCP sidecar synthetic-catalog rejection'
  }
  $productionProbe = Invoke-McpBoundedProcess @productionProbeArguments
  [void](Assert-McpContinuousFixtureCustody -BinaryCustody $binaryCustody -FixtureCustody $fixtureCustody -ConfigCustody $configCustody -DatabaseCustody $databaseCustody -KeyCustody $keyCustody)
  $productionProbeError = $productionProbe.Stderr.TrimEnd([char[]]@([char]13, [char]10))
  if ($productionProbe.Stdout.Length -ne 0 -or
      $productionProbeError -cne 'code-hangar-mcp: failed to start or stopped; raw details were not logged.') {
    throw 'The production MCP sidecar did not reject the synthetic catalog through its fixed safe failure contract.'
  }
  $productionNegative = [pscustomobject]@{
    status = 'PASS'
    exitCode = 1
    syntheticCatalogDbPinRejected = $true
    stdoutEmpty = $true
    fixedDiagnosticOnly = $true
  }

  foreach ($clientProperty in $fixture.clients.PSObject.Properties) {
    [void](Assert-McpContinuousFixtureCustody -BinaryCustody $binaryCustody -FixtureCustody $fixtureCustody -ConfigCustody $configCustody -DatabaseCustody $databaseCustody -KeyCustody $keyCustody)
    $hostId = $clientProperty.Name
    $requestLines = [System.Collections.Generic.List[string]]::new()
    $requestLines.Add('{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}')
    $requestLines.Add('{"jsonrpc":"2.0","method":"notifications/initialized"}')
    $requestLines.Add('{"jsonrpc":"2.0","id":2,"method":"tools/list"}')
    $requestLines.Add('{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_catalog","arguments":{}}}')
    $contextRequest = [ordered]@{
      jsonrpc = '2.0'
      id = 4
      method = 'tools/call'
      params = [ordered]@{
        name = 'get_project_context'
        arguments = [ordered]@{ projectId = [int64]$fixture.project.id }
      }
    } | ConvertTo-Json -Depth 5 -Compress
    $requestLines.Add($contextRequest)
    $transportArguments = @{
      Executable = [string]$fixture.acceptanceHarnessPath
      Arguments = @('serve', $fixturePath, $hostId)
      WorkingDirectory = [string]$fixture.root
      StandardInputText = (($requestLines -join [char]10) + [char]10)
      SensitiveValues = $fixtureTokens
      TimeoutMilliseconds = 20000
      MaximumStdoutBytes = 262144
      MaximumStderrBytes = 65536
      Label = "$hostId MCP acceptance transport"
    }
    $processResult = Invoke-McpBoundedProcess @transportArguments
    [void](Assert-McpContinuousFixtureCustody -BinaryCustody $binaryCustody -FixtureCustody $fixtureCustody -ConfigCustody $configCustody -DatabaseCustody $databaseCustody -KeyCustody $keyCustody)
    $parserArguments = @{
      Transcript = $processResult.Stdout
      ExpectedProjectId = [long]$fixture.project.id
      ExpectedProjectName = [string]$fixture.project.name
      Label = "$hostId MCP acceptance transcript"
    }
    $responses = @(ConvertFrom-McpJsonRpcTranscript @parserArguments)
    $clientResults.Add([pscustomobject]@{
      host = $hostId
      registeredProductionSidecar = [System.IO.Path]::GetRelativePath($repoRoot, $server)
      exercisedAcceptanceTransport = [System.IO.Path]::GetRelativePath($repoRoot, $acceptanceHarness)
      transportHarnessExitCode = $processResult.ExitCode
      responseCount = $responses.Count
      initializeNegotiated = $true
      toolsListSchemaValidated = $true
      listCatalogAllowed = $true
      projectContextAllowed = $true
    })
  }

  [void](Assert-McpContinuousFixtureCustody -BinaryCustody $binaryCustody -FixtureCustody $fixtureCustody -ConfigCustody $configCustody -DatabaseCustody $databaseCustody -KeyCustody $keyCustody)
  $auditArguments = @{
    Executable = $acceptanceHarness
    Arguments = @('audit', $fixturePath)
    WorkingDirectory = $repoRoot
    SensitiveValues = $fixtureTokens
    TimeoutMilliseconds = 30000
    MaximumStdoutBytes = 65536
    MaximumStderrBytes = 65536
    Label = 'MCP fixture audit'
  }
  [void](Invoke-McpBoundedProcess @auditArguments)
  [void](Assert-McpContinuousFixtureCustody -BinaryCustody $binaryCustody -FixtureCustody $fixtureCustody -ConfigCustody $configCustody -DatabaseCustody $databaseCustody -KeyCustody $keyCustody)
  foreach ($clientProperty in $fixture.clients.PSObject.Properties) {
    [void](Assert-McpContinuousFixtureCustody -BinaryCustody $binaryCustody -FixtureCustody $fixtureCustody -ConfigCustody $configCustody -DatabaseCustody $databaseCustody -KeyCustody $keyCustody)
    $hostAuditArguments = @{
      Executable = $acceptanceHarness
      Arguments = @(
        'audit-host', $fixturePath, $clientProperty.Name,
        'list_catalog', 'project_context'
      )
      WorkingDirectory = $repoRoot
      SensitiveValues = $fixtureTokens
      TimeoutMilliseconds = 30000
      MaximumStdoutBytes = 65536
      MaximumStderrBytes = 65536
      Label = "$($clientProperty.Name) MCP method audit"
    }
    [void](Invoke-McpBoundedProcess @hostAuditArguments)
    [void](Assert-McpContinuousFixtureCustody -BinaryCustody $binaryCustody -FixtureCustody $fixtureCustody -ConfigCustody $configCustody -DatabaseCustody $databaseCustody -KeyCustody $keyCustody)
  }
  $auditCustodyArguments = @{
    Files = @(
      [pscustomobject]@{ Name = 'audit'; Label = 'The MCP aggregate audit'; Path = (Join-Path $fixtureRoot 'mcp-audit.json') },
      [pscustomobject]@{ Name = 'audit_claude'; Label = 'The Claude MCP audit'; Path = (Join-Path $fixtureRoot 'mcp-audit-claude.json') },
      [pscustomobject]@{ Name = 'audit_cursor'; Label = 'The Cursor MCP audit'; Path = (Join-Path $fixtureRoot 'mcp-audit-cursor.json') },
      [pscustomobject]@{ Name = 'audit_codex'; Label = 'The ChatGPT MCP audit'; Path = (Join-Path $fixtureRoot 'mcp-audit-codex.json') }
    )
    Schema = 'codehangar/mcp-audit-custody/1'
    Label = 'The MCP audit evidence'
  }
  $auditCustody = Open-McpExactSingleLinkCustody @auditCustodyArguments
} catch {
  $failure = $_
} finally {
  if (Test-Path -LiteralPath $fixturePath) {
    if (-not $fixtureCleanupAuthorized -or $null -eq $fixtureCustody) {
      $disconnectFailure = [pscustomobject]@{
        Exception = [System.InvalidOperationException]::new(
          'MCP fixture cleanup was not run because the generated fixture contract was not trusted.'
        )
      }
    } else {
      $forgedRoot = Join-Path $fixtureRoot 'forged-relocation'
      $forgedPath = Join-Path $forgedRoot 'fixture.json'
      try {
        [void](Assert-McpContinuousFixtureCustody -BinaryCustody $binaryCustody -FixtureCustody $fixtureCustody -ConfigCustody $configCustody -DatabaseCustody $databaseCustody -KeyCustody $keyCustody)
        if (Test-Path -LiteralPath $forgedRoot) {
          throw 'The forged-disconnect test root unexpectedly already exists.'
        }
        [void][System.IO.Directory]::CreateDirectory($forgedRoot)
        [void](Assert-FixedLocalPathChain -Path $forgedRoot -Label 'The forged MCP fixture root' -RequireExisting)
        $fixtureEntry = @($fixtureCustody.Entries | Where-Object Name -ceq 'fixture')[0]
        $fixtureEntry.Stream.Position = 0
        $forgedStream = $null
        try {
          Initialize-McpSingleLinkInspector
          $forgedStream = [System.IO.FileStream]::new(
            [CodeHangarMcpSingleLinkInspector]::CreateNewNoFollow($forgedPath),
            [System.IO.FileAccess]::ReadWrite
          )
          Assert-McpSingleLinkStream -Stream $forgedStream -Label 'The forged MCP fixture'
          $fixtureEntry.Stream.CopyTo($forgedStream)
          $forgedStream.Flush($true)
          if ($forgedStream.Length -ne [long]$fixtureEntry.Length) {
            throw 'The forged MCP fixture copy has the wrong length.'
          }
          Assert-McpSingleLinkStream -Stream $forgedStream -Label 'The forged MCP fixture'
        } finally {
          if ($null -ne $forgedStream) { $forgedStream.Dispose() }
          $fixtureEntry.Stream.Position = 0
        }
        $forgedArguments = @{
          Executable = $acceptanceHarness
          Arguments = @('disconnect', $forgedPath)
          WorkingDirectory = $repoRoot
          SensitiveValues = $fixtureTokens
          TimeoutMilliseconds = 10000
          MaximumStdoutBytes = 4096
          MaximumStderrBytes = 65536
          ExpectedExitCodes = @(1)
          Label = 'Relocated forged MCP disconnect'
        }
        [void](Invoke-McpBoundedProcess @forgedArguments)
        $forgedDisconnectRejected = $true
        [void](Assert-McpContinuousFixtureCustody -BinaryCustody $binaryCustody -FixtureCustody $fixtureCustody -ConfigCustody $configCustody -DatabaseCustody $databaseCustody -KeyCustody $keyCustody)
      } catch {
        if ($null -eq $failure) { $failure = $_ }
      } finally {
        try {
          Remove-McpSecretFileSecurely -Path $forgedPath -Label 'The forged MCP fixture'
          if (Test-Path -LiteralPath $forgedRoot -PathType Container) {
            [System.IO.Directory]::Delete($forgedRoot, $false)
          }
        } catch {
          if ($null -eq $disconnectFailure) { $disconnectFailure = $_ }
        }
      }

      try {
        [void](Assert-McpContinuousFixtureCustody -BinaryCustody $binaryCustody -FixtureCustody $fixtureCustody -ConfigCustody $configCustody -DatabaseCustody $databaseCustody -KeyCustody $keyCustody)
        Close-ReleaseArtifactLocks -Locks $configCustody.Locks
        $configCustody = $null
        Close-ReleaseArtifactLocks -Locks $fixtureCustody.Locks
        $fixtureCustody = $null
        $disconnectArguments = @{
          Executable = $acceptanceHarness
          Arguments = @('disconnect', $fixturePath)
          WorkingDirectory = $repoRoot
          SensitiveValues = $fixtureTokens
          TimeoutMilliseconds = 30000
          MaximumStdoutBytes = 65536
          MaximumStderrBytes = 65536
          Label = 'MCP fixture disconnect'
        }
        [void](Invoke-McpBoundedProcess @disconnectArguments)
        [void](Assert-McpRuntimeCustodyState -Custody $binaryCustody -Label $binaryCustodyArguments.Label)
        [void](Assert-McpMutableDatabaseCustodyState -Custody $databaseCustody)
        [void](Assert-McpExactSingleLinkCustodyState -Custody $keyCustody -Label $keyCustodyArguments.Label)
        if (Test-Path -LiteralPath $fixturePath) {
          throw 'The secret-bearing MCP fixture remained after disconnect.'
        }
        $configCustody = Open-McpExactSingleLinkCustody @configCustodyArguments
        $restoredConfigCustodyContractSha256 = [string]$configCustody.ContractSha256
        [void](Assert-McpExactSingleLinkCustodyState -Custody $configCustody -Label $configCustodyArguments.Label)
        $replayArguments = @{
          Executable = $acceptanceHarness
          Arguments = @('audit', $fixturePath)
          WorkingDirectory = $repoRoot
          SensitiveValues = $fixtureTokens
          TimeoutMilliseconds = 10000
          MaximumStdoutBytes = 4096
          MaximumStderrBytes = 65536
          ExpectedExitCodes = @(1)
          Label = 'Consumed MCP fixture replay'
        }
        [void](Invoke-McpBoundedProcess @replayArguments)
        [void](Assert-McpRuntimeCustodyState -Custody $binaryCustody -Label $binaryCustodyArguments.Label)
        [void](Assert-McpMutableDatabaseCustodyState -Custody $databaseCustody)
        [void](Assert-McpExactSingleLinkCustodyState -Custody $keyCustody -Label $keyCustodyArguments.Label)
        [void](Assert-McpExactSingleLinkCustodyState -Custody $configCustody -Label $configCustodyArguments.Label)
        $replayRejected = $true
        $disconnectCustodyArguments = @{
          Files = @(
            [pscustomobject]@{
              Name = 'disconnect'
              Label = 'The MCP disconnect evidence'
              Path = (Join-Path $fixtureRoot 'mcp-disconnect.json')
            }
          )
          Schema = 'codehangar/mcp-disconnect-custody/1'
          Label = 'The MCP disconnect evidence'
        }
        $disconnectCustody = Open-McpExactSingleLinkCustody @disconnectCustodyArguments
      } catch {
        if ($null -eq $disconnectFailure) { $disconnectFailure = $_ }
      }
    }
  }
  if ($null -ne $fixtureCustody) {
    Close-ReleaseArtifactLocks -Locks $fixtureCustody.Locks
    $fixtureCustody = $null
  }
}

if ($null -eq $disconnectFailure -and -not (Test-Path -LiteralPath $fixturePath)) {
  try {
    Assert-McpEvidenceContainsNoSecrets `
      -Root $EvidenceDir `
      -Secrets $fixtureTokens `
      -ExcludedBuildTarget $runtimePaths.Target
    $tokensAbsentFromEvidence = $true
  } catch {
    if ($null -eq $failure) { $failure = $_ }
  }
}

$gitHead = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $gitExecutable -Arguments @('rev-parse', '--verify', 'HEAD')
if ($gitHead.ExitCode -ne 0 -or $gitHead.Stdout.Trim() -notmatch '^[0-9a-fA-F]{40,64}$') {
  throw 'MCP fixture evidence could not bind itself to the intended Git worktree.'
}
$serverEvidence = @($binaryCustody.Entries | Where-Object Name -ceq 'production_sidecar')[0]
$harnessEvidence = @($binaryCustody.Entries | Where-Object Name -ceq 'acceptance_harness')[0]
$lifecyclePass = (
  $null -eq $failure -and
  $null -eq $disconnectFailure -and
  $null -ne $productionNegative -and
  $productionNegative.status -ceq 'PASS' -and
  $callerBoundRuntimeHashesValidated -and
  $forgedDisconnectRejected -and
  $replayRejected -and
  $tokensAbsentFromEvidence -and
  $null -ne $auditCustody -and
  $null -ne $disconnectCustody -and
  $null -ne $configCustody -and
  $null -ne $databaseCustody -and
  $null -ne $keyCustody
)
if (-not $lifecyclePass -and $null -eq $failure -and $null -eq $disconnectFailure) {
  $failure = [pscustomobject]@{
    Exception = [System.InvalidOperationException]::new(
      'The MCP fixture lifecycle did not satisfy every mandatory security proof.'
    )
  }
}
$report = [pscustomobject]@{
  schemaVersion = 4
  status = if ($lifecyclePass) { 'PASS' } else { 'FAIL' }
  gitCommit = $gitHead.Stdout.Trim().ToLowerInvariant()
  toolchainContractSha256 = [string]$fixtureToolchain.Evidence.contract_sha256
  productionSidecar = [pscustomobject]@{
    role = 'registeredProductionSidecar'
    path = [System.IO.Path]::GetRelativePath($repoRoot, $server)
    sha256 = [string]$serverEvidence.Sha256
    registeredInIsolatedClientConfigs = ($null -ne $fixture)
    usedAsSyntheticTransport = $false
    syntheticCatalogNegative = $productionNegative
  }
  acceptanceTransportHarness = [pscustomobject]@{
    role = 'acceptanceOnlySyntheticTransport'
    path = [System.IO.Path]::GetRelativePath($repoRoot, $acceptanceHarness)
    sha256 = [string]$harnessEvidence.Sha256
    registeredInIsolatedClientConfigs = $false
    usedAsSyntheticTransport = $true
  }
  clients = @($clientResults)
  auditEvidence = if ($null -ne $auditCustody) {
    @($auditCustody.Entries | ForEach-Object {
        [pscustomobject]@{
          name = [string]$_.Name
          path = [System.IO.Path]::GetRelativePath($repoRoot, [string]$_.Path)
          sha256 = [string]$_.Sha256
        }
      })
  } else { @() }
  disconnectEvidence = if ($null -ne $disconnectCustody) {
    [pscustomobject]@{
      path = [System.IO.Path]::GetRelativePath($repoRoot, [string]$disconnectCustody.Entries[0].Path)
      sha256 = [string]$disconnectCustody.Entries[0].Sha256
    }
  } else { $null }
  securityChecks = [pscustomobject]@{
    fixtureRootCreatedFromAbsent = ($null -ne $fixture)
    fixedLocalNonReparseValidated = ($null -ne $fixture)
    freshCargoTarget = [System.IO.Path]::GetRelativePath($repoRoot, $runtimePaths.Target)
    callerBoundRuntimeHashesValidated = $callerBoundRuntimeHashesValidated
    finalEvidenceSecretScanScope = 'evidence-excluding-prebuilt-cargo-target'
    exactConfigsValidatedBeforeDisconnect = ($null -eq $disconnectFailure -and $null -ne $disconnectCustody)
    continuousRuntimeCustodyContractSha256 = [string]$binaryCustody.ContractSha256
    registeredConfigCustodyContractSha256 = $registeredConfigCustodyContractSha256
    restoredConfigCustodyContractSha256 = $restoredConfigCustodyContractSha256
    continuousDatabaseIdentity = if ($null -ne $databaseCustody) { [string]$databaseCustody.Identity } else { $null }
    continuousDatabaseKeyCustodyContractSha256 = if ($null -ne $keyCustody) { [string]$keyCustody.ContractSha256 } else { $null }
    relocatedForgedDisconnectRejected = $forgedDisconnectRejected
    consumedFixtureReplayRejected = $replayRejected
    tokensAbsentFromFinalEvidence = $tokensAbsentFromEvidence
    expectedJsonRpcResponsesPerHost = 4
    validatedHosts = $clientResults.Count
  }
  failure = if ($null -ne $failure) { $failure.Exception.Message } else { $null }
  disconnectFailure = if ($null -ne $disconnectFailure) { $disconnectFailure.Exception.Message } else { $null }
}
$reportCustody = $null
try {
  $reportText = $report | ConvertTo-Json -Depth 12
  foreach ($secret in $fixtureTokens) {
    if (-not [string]::IsNullOrEmpty($secret) -and
        $reportText.Contains($secret, [System.StringComparison]::Ordinal)) {
      throw 'The MCP lifecycle report attempted to serialize protected fixture material.'
    }
  }
  Write-McpCreateNewJson -Path $reportPath -Value $report -Label 'The MCP fixture lifecycle report'
  $reportCustodyArguments = @{
    Files = @(
      [pscustomobject]@{
        Name = 'report'
        Label = 'The MCP fixture lifecycle report'
        Path = $reportPath
      }
    )
    Schema = 'codehangar/mcp-report-custody/1'
    Label = 'The MCP fixture lifecycle report'
  }
  $reportCustody = Open-McpExactSingleLinkCustody @reportCustodyArguments
  Assert-McpEvidenceContainsNoSecrets `
    -Root $EvidenceDir `
    -Secrets $fixtureTokens `
    -ExcludedBuildTarget $runtimePaths.Target
} finally {
  foreach ($custody in @($reportCustody, $disconnectCustody, $auditCustody, $configCustody, $keyCustody, $databaseCustody, $binaryCustody)) {
    if ($null -ne $custody) { Close-ReleaseArtifactLocks -Locks $custody.Locks }
  }
}

if ($null -ne $disconnectFailure) {
  throw "MCP fixture cleanup failed: $($disconnectFailure.Exception.Message). Evidence: $reportPath"
}
if ($null -ne $failure) {
  throw "MCP fixture smoke failed: $($failure.Exception.Message). Evidence: $reportPath"
}

Write-Host "MCP fixture lifecycle passed. Evidence: $reportPath" -ForegroundColor Green
