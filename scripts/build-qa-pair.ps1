[CmdletBinding(DefaultParameterSetName = 'Build')]
param(
  [Parameter(Mandatory = $true, ParameterSetName = 'SelfTest')]
  [switch]$SelfTest,
  [Parameter(Mandatory = $true, ParameterSetName = 'Build')]
  [string]$ValidationReceiptPath,
  [Parameter(Mandatory = $true, ParameterSetName = 'Build')]
  [string]$ExpectedValidationReceiptSha256,
  [Parameter(Mandatory = $true, ParameterSetName = 'Build')]
  [string]$JevLiveReceiptPath,
  [Parameter(Mandatory = $true, ParameterSetName = 'Build')]
  [string]$ExpectedJevLiveReceiptSha256,
  [Parameter(ParameterSetName = 'Build')]
  [string]$Label = ("qa-pair-{0}" -f (Get-Date -Format 'yyyyMMdd-HHmmss')),
  [Parameter(ParameterSetName = 'Build')]
  [string]$LocalIdentifier,
  [Parameter(ParameterSetName = 'Build')]
  [string]$ConnectorIdentifier
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$script:Utf8NoBom = [System.Text.UTF8Encoding]::new($false)
$script:QaNpmUserConfigPath = $null
# Where the live Jev proof ran. Mirrors scripts/run-jev-live-smoke.ps1: each provider has one
# fixed example, endpoint, requested alias and resolved-revision shape.
$script:QaJevLiveProviders = @{
  typesafe = [pscustomobject]@{
    Endpoint = 'https://api.typesafe.ai/v1/systemone'
    RequestedModel = 'jev-latest'
    ResolvedModelPattern = '^jev-[0-9]{1,4}(?:\.[0-9]{1,4})*(?:-[0-9]{8})?$'
    Example = 'jev_typesafe_smoke'
  }
  openrouter = [pscustomobject]@{
    Endpoint = 'https://openrouter.ai/api/alpha/decisions'
    RequestedModel = '~typesafe/jev-latest'
    ResolvedModelPattern = '^(?:typesafe/)?jev-[0-9]{1,4}(?:\.[0-9]{1,4})*(?:-[0-9]{8})?$'
    Example = 'jev_openrouter_smoke'
  }
}

function Get-QaJevLiveProvider {
  param([Parameter(Mandatory = $true)][AllowEmptyString()][string]$Name)
  if ($Name -cnotin @('typesafe', 'openrouter') -or -not $script:QaJevLiveProviders.ContainsKey($Name)) {
    throw 'The Jev live evidence names an unknown provider.'
  }
  return $script:QaJevLiveProviders[$Name]
}

function Initialize-QaProcessBoundaryTypes {
  if ($null -ne ('CodeHangarQaBoundedMemoryStream' -as [type]) -and
      $null -ne ('CodeHangarQaProcessJob' -as [type])) { return }
  Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;

public sealed class CodeHangarQaBoundedMemoryStream : MemoryStream
{
    private readonly long maximumLength;

    public CodeHangarQaBoundedMemoryStream(long maximumLength)
    {
        if (maximumLength <= 0) throw new ArgumentOutOfRangeException(nameof(maximumLength));
        this.maximumLength = maximumLength;
    }

    private void Guard(int count)
    {
        if (count < 0 || Length > maximumLength - count)
            throw new IOException("The QA child exceeded its bounded output limit.");
    }

    public override void Write(byte[] buffer, int offset, int count)
    {
        Guard(count);
        base.Write(buffer, offset, count);
    }

    public override void WriteByte(byte value)
    {
        Guard(1);
        base.WriteByte(value);
    }

    public override Task WriteAsync(byte[] buffer, int offset, int count, CancellationToken cancellationToken)
    {
        Guard(count);
        return base.WriteAsync(buffer, offset, count, cancellationToken);
    }

    public override ValueTask WriteAsync(ReadOnlyMemory<byte> buffer, CancellationToken cancellationToken = default)
    {
        Guard(buffer.Length);
        return base.WriteAsync(buffer, cancellationToken);
    }
}

public sealed class CodeHangarQaProcessJob : IDisposable
{
    private const uint JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x00002000;
    private const int JobObjectExtendedLimitInformation = 9;
    private IntPtr handle;

    [StructLayout(LayoutKind.Sequential)]
    private struct JOBOBJECT_BASIC_LIMIT_INFORMATION
    {
        public long PerProcessUserTimeLimit;
        public long PerJobUserTimeLimit;
        public uint LimitFlags;
        public UIntPtr MinimumWorkingSetSize;
        public UIntPtr MaximumWorkingSetSize;
        public uint ActiveProcessLimit;
        public UIntPtr Affinity;
        public uint PriorityClass;
        public uint SchedulingClass;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct IO_COUNTERS
    {
        public ulong ReadOperationCount;
        public ulong WriteOperationCount;
        public ulong OtherOperationCount;
        public ulong ReadTransferCount;
        public ulong WriteTransferCount;
        public ulong OtherTransferCount;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION
    {
        public JOBOBJECT_BASIC_LIMIT_INFORMATION BasicLimitInformation;
        public IO_COUNTERS IoInfo;
        public UIntPtr ProcessMemoryLimit;
        public UIntPtr JobMemoryLimit;
        public UIntPtr PeakProcessMemoryUsed;
        public UIntPtr PeakJobMemoryUsed;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr CreateJobObject(IntPtr securityAttributes, string name);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetInformationJobObject(
        IntPtr job,
        int informationClass,
        ref JOBOBJECT_EXTENDED_LIMIT_INFORMATION information,
        uint informationLength);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool TerminateJobObject(IntPtr job, uint exitCode);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CloseHandle(IntPtr handle);

    public CodeHangarQaProcessJob()
    {
        handle = CreateJobObject(IntPtr.Zero, null);
        if (handle == IntPtr.Zero)
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not create the QA child job object.");

        var information = new JOBOBJECT_EXTENDED_LIMIT_INFORMATION();
        information.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if (!SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                ref information,
                (uint)Marshal.SizeOf(typeof(JOBOBJECT_EXTENDED_LIMIT_INFORMATION))))
        {
            int error = Marshal.GetLastWin32Error();
            CloseHandle(handle);
            handle = IntPtr.Zero;
            throw new Win32Exception(error, "Could not configure the QA child job object.");
        }
    }

    public void Assign(Process process)
    {
        if (process == null) throw new ArgumentNullException(nameof(process));
        if (handle == IntPtr.Zero) throw new ObjectDisposedException(nameof(CodeHangarQaProcessJob));
        if (!AssignProcessToJobObject(handle, process.Handle))
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not assign the QA child to its kill-on-close job object.");
    }

    public void Terminate()
    {
        if (handle != IntPtr.Zero && !TerminateJobObject(handle, 1))
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not terminate the QA child job object.");
    }

    public void Dispose()
    {
        IntPtr current = Interlocked.Exchange(ref handle, IntPtr.Zero);
        if (current != IntPtr.Zero) CloseHandle(current);
    }
}
'@
}

function Invoke-QaBoundedProcess {
  param(
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][System.Diagnostics.ProcessStartInfo]$StartInfo,
    [Parameter(Mandatory = $true)][int]$TimeoutMilliseconds,
    [Parameter(Mandatory = $true)][int]$MaximumStdoutBytes,
    [Parameter(Mandatory = $true)][int]$MaximumStderrBytes
  )
  if ($TimeoutMilliseconds -lt 1 -or $TimeoutMilliseconds -gt 7200000 -or
      $MaximumStdoutBytes -lt 1 -or $MaximumStdoutBytes -gt 67108864 -or
      $MaximumStderrBytes -lt 1 -or $MaximumStderrBytes -gt 67108864) {
    throw "$Name has invalid subprocess bounds."
  }
  if (-not $StartInfo.RedirectStandardOutput -or -not $StartInfo.RedirectStandardError -or
      $StartInfo.UseShellExecute) {
    throw "$Name requires separate redirected stdout and stderr with shell execution disabled."
  }

  Initialize-QaProcessBoundaryTypes
  $process = [System.Diagnostics.Process]::new()
  $process.StartInfo = $StartInfo
  $stdoutMemory = [CodeHangarQaBoundedMemoryStream]::new($MaximumStdoutBytes)
  $stderrMemory = [CodeHangarQaBoundedMemoryStream]::new($MaximumStderrBytes)
  $copyCancellation = [System.Threading.CancellationTokenSource]::new()
  $stdoutTask = $null
  $stderrTask = $null
  $job = $null
  $started = $false
  $accepted = $false
  [byte[]]$stdoutBytes = $null
  [byte[]]$stderrBytes = $null
  $clock = [System.Diagnostics.Stopwatch]::StartNew()
  try {
    $job = [CodeHangarQaProcessJob]::new()
    if (-not $process.Start()) { throw "$Name could not be started." }
    $started = $true
    $job.Assign($process)
    $stdoutTask = $process.StandardOutput.BaseStream.CopyToAsync($stdoutMemory, 81920, $copyCancellation.Token)
    $stderrTask = $process.StandardError.BaseStream.CopyToAsync($stderrMemory, 81920, $copyCancellation.Token)
    $processExited = $false
    while (-not $processExited -or -not $stdoutTask.IsCompleted -or -not $stderrTask.IsCompleted) {
      if ($stdoutTask.IsFaulted) {
        throw "$Name exceeded its standard output limit of $MaximumStdoutBytes bytes; no output was accepted."
      }
      if ($stderrTask.IsFaulted) {
        throw "$Name exceeded its standard error limit of $MaximumStderrBytes bytes; no output was accepted."
      }
      if ($stdoutTask.IsCanceled -or $stderrTask.IsCanceled) {
        throw "$Name stream capture was cancelled; no output was accepted."
      }
      if ($clock.ElapsedMilliseconds -ge $TimeoutMilliseconds) {
        throw "$Name timed out after $TimeoutMilliseconds milliseconds before the process tree and redirected streams completed; no output was accepted."
      }
      $remaining = $TimeoutMilliseconds - [int]$clock.ElapsedMilliseconds
      $slice = [Math]::Max(1, [Math]::Min(50, $remaining))
      if (-not $processExited) {
        $processExited = $process.WaitForExit($slice)
      } else {
        [System.Threading.Thread]::Sleep($slice)
      }
    }
    if ($stdoutTask.IsFaulted) {
      throw "$Name exceeded its standard output limit of $MaximumStdoutBytes bytes; no output was accepted."
    }
    if ($stderrTask.IsFaulted) {
      throw "$Name exceeded its standard error limit of $MaximumStderrBytes bytes; no output was accepted."
    }
    if ($stdoutTask.IsCanceled -or $stderrTask.IsCanceled) {
      throw "$Name stream capture was cancelled; no output was accepted."
    }
    if ($clock.ElapsedMilliseconds -ge $TimeoutMilliseconds) {
      throw "$Name timed out after $TimeoutMilliseconds milliseconds before the process tree and redirected streams completed; no output was accepted."
    }
    [void]$stdoutTask.GetAwaiter().GetResult()
    [void]$stderrTask.GetAwaiter().GetResult()
    $stdoutBytes = $stdoutMemory.ToArray()
    $stderrBytes = $stderrMemory.ToArray()
    if ($process.ExitCode -ne 0) {
      throw "$Name failed with exit code $($process.ExitCode); no output was accepted."
    }
    $accepted = $true
    return [pscustomobject]@{
      stdout = $stdoutBytes
      stderr = $stderrBytes
      exitCode = [int]$process.ExitCode
      elapsedMilliseconds = [long]$clock.ElapsedMilliseconds
    }
  } finally {
    $clock.Stop()
    if (-not $accepted -and $started) {
      $copyCancellation.Cancel()
      try { $process.Kill($true) } catch { }
      if ($null -ne $job) {
        try { $job.Terminate() } catch { }
        $job.Dispose()
        $job = $null
      }
      try { [void]$process.WaitForExit(5000) } catch { }
      try { $process.StandardOutput.BaseStream.Dispose() } catch { }
      try { $process.StandardError.BaseStream.Dispose() } catch { }
      $pendingCopies = @(@($stdoutTask, $stderrTask) | Where-Object { $null -ne $_ -and -not $_.IsCompleted })
      if ($pendingCopies.Count -ne 0) {
        try { [void][System.Threading.Tasks.Task]::WaitAll([System.Threading.Tasks.Task[]]$pendingCopies, 5000) } catch { }
      }
    }
    if ($null -ne $job) { $job.Dispose() }
    if (-not $accepted -and $null -ne $stdoutBytes) { [System.Array]::Clear($stdoutBytes, 0, $stdoutBytes.Length) }
    if (-not $accepted -and $null -ne $stderrBytes) { [System.Array]::Clear($stderrBytes, 0, $stderrBytes.Length) }
    foreach ($memory in @($stdoutMemory, $stderrMemory)) {
      try {
        $internalBuffer = $memory.GetBuffer()
        [System.Array]::Clear($internalBuffer, 0, $internalBuffer.Length)
      } catch { }
    }
    $copyCancellation.Dispose()
    $stdoutMemory.Dispose()
    $stderrMemory.Dispose()
    $process.Dispose()
  }
}

function Set-QaAllowedChildEnvironment {
  param(
    [Parameter(Mandatory = $true)][System.Diagnostics.ProcessStartInfo]$StartInfo,
    [Parameter(Mandatory = $true)][System.Collections.IDictionary]$AllowedEnvironment,
    [Parameter(Mandatory = $true)][string]$Label
  )

  if ($AllowedEnvironment.Count -eq 0) { throw "$Label requires a nonempty exact child-environment allowlist." }
  $StartInfo.Environment.Clear()
  $canonical = [System.Collections.Generic.List[string]]::new()
  foreach ($entry in @($AllowedEnvironment.GetEnumerator() | Sort-Object { ([string]$_.Key).ToUpperInvariant() })) {
    $name = [string]$entry.Key
    $value = [string]$entry.Value
    if ([string]::IsNullOrWhiteSpace($name) -or $name -match '[\x00-\x1f\x7f=]' -or $value -match '[\x00]') {
      throw "$Label contains an invalid child-environment allowlist entry."
    }
    $StartInfo.Environment[$name] = $value
    $canonical.Add("$($name.ToUpperInvariant())=$value")
  }
  foreach ($policy in ([ordered]@{
      CARGO_NET_OFFLINE = 'true'
      npm_config_offline = 'true'
      npm_config_audit = 'false'
      npm_config_fund = 'false'
    }).GetEnumerator()) {
    if (-not $StartInfo.Environment.ContainsKey([string]$policy.Key) -or
        -not [string]::Equals(
          [string]$StartInfo.Environment[[string]$policy.Key],
          [string]$policy.Value,
          [System.StringComparison]::Ordinal
        )) {
      throw "$Label is missing the exact offline child-environment policy for $([string]$policy.Key)."
    }
  }
  [byte[]]$payload = $script:Utf8NoBom.GetBytes(($canonical -join "`n") + "`n")
  try {
    return [System.Convert]::ToHexString(
      [System.Security.Cryptography.SHA256]::HashData($payload)
    ).ToLowerInvariant()
  } finally {
    [System.Array]::Clear($payload, 0, $payload.Length)
  }
}

function Invoke-QaPairStructuralSelfTest {
  $source = [System.IO.File]::ReadAllText($PSCommandPath)
  $tokens = $null
  $parseErrors = $null
  $ast = [System.Management.Automation.Language.Parser]::ParseInput($source, [ref]$tokens, [ref]$parseErrors)
  if ($parseErrors.Count -ne 0) {
    throw "build-qa-pair.ps1 has $($parseErrors.Count) PowerShell parse error(s)."
  }
  if ($source -notmatch '\[Parameter\(Mandatory = \$true, ParameterSetName = ''Build''\)\]\r?\n\s*\[string\]\$ExpectedValidationReceiptSha256') {
    throw 'The QA-pair build parameter set no longer rejects an omitted expected validation-receipt SHA-256.'
  }
  if ($source -notmatch '\[Parameter\(Mandatory = \$true, ParameterSetName = ''Build''\)\]\r?\n\s*\[string\]\$ExpectedJevLiveReceiptSha256') {
    throw 'The QA-pair build parameter set no longer rejects an omitted expected Jev receipt SHA-256.'
  }
  $selfTestDefinitions = @($ast.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -ceq 'Invoke-QaPairStructuralSelfTest'
      }, $false))
  if ($selfTestDefinitions.Count -ne 1) {
    throw 'The structural self-test function boundary is ambiguous.'
  }
  $selfTestExtent = $selfTestDefinitions[0].Extent
  $implementation = $source.Remove(
    $selfTestExtent.StartOffset,
    $selfTestExtent.EndOffset - $selfTestExtent.StartOffset
  )

  $required = @(
    "Enter-WorktreePackagingLock",
    "Get-CodeHangarCleanSourceCommit",
    "Get-QaTrackedSnapshot",
    "npm_config_offline",
    "'ci', '--offline', '--ignore-scripts', '--no-audit', '--no-fund',",
    "@('build', '--locked', '--offline', '-p', 'code-hangar-mcp')",
    "@('build', '--locked', '--offline', '-p', 'code-hangar-cli', '--features', 'qa-identifier')",
    "CODE_HANGAR_CLI_QA_IDENTIFIER",
    "Get-QaCliBrokerBinding",
    "codehangar/qa-cli-broker-binding/1",
    "codehangar/cli-credential-binding/1",
    "credentialAccountPrefix",
    "bind_automation_cli_credential_namespace",
    "build-cli.log",
    "connectorCli = `$cliBuild",
    "connectorCli = `$cliArtifact",
    "Path = `$cliArtifact.path",
    "-DestinationPath (Join-Path `$connectorOutput 'code-hangar.exe')",
    "codehangar/cli-help/1",
    "'--debug', '--no-bundle', '--no-sign', '--ci'",
    "'--features', 'mutation'",
    "'--features', 'agent_automation'",
    "Copy-QaNewFile",
    "Assert-QaUnsignedArtifact",
    "ExpectedValidationReceiptSha256",
    "ExpectedJevLiveReceiptSha256",
    "Open-QaValidationInputBundle",
    "Assert-QaValidationInputCustodyState",
    "New-CodeHangarReleaseSourceSnapshot",
    "Complete-CodeHangarReleaseSourceDependencies",
    "Initialize-CodeHangarReleaseBuildInputCustody",
    "Set-ExactReleaseArtifactFromCustody",
    "ProducedFilesSchema",
    "Assert-QaValidationEvidenceContent",
    "Assert-QaEvidenceExcludesSensitiveMaterial",
    "Get-QaSensitiveEnvironmentMaterial",
    "Open-QaTrackedSnapshotReadLocks",
    "CreateDirectoryW",
    "PRIVATE KEY-----",
    "[System.IO.FileMode]::CreateNew",
    "Open-ReleaseArtifactReadLock",
    "READY.json",
    "codehangar/qa-validation-receipt/3",
    "companion_bindings",
    "cargoAdvisoryDbTrackedFilesSha256",
    "cargoAuditReportedDbCommit",
    "validationReceipt",
    "JevLiveReceiptPath",
    "Invoke-QaJevReceiptVerification",
    "ExpectedPwshSha256",
    "ExpectedRunnerSha256",
    "Get-AuthenticodeSignature",
    "CodeHangarQaBoundedMemoryStream",
    "CancellationTokenSource",
    "JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE",
    "AssignProcessToJobObject",
    "`$process.Kill(`$true)",
    "before the process tree and redirected streams completed",
    "Assert-QaNoAlternateDataStreams",
    "`$start.Environment.Clear()",
    "-RequireCurrentSource",
    "codehangar/jev-live-smoke-verification/2",
    "codehangar/jev-live-smoke-receipt/4",
    "codehangar/jev-isolated-build/1",
    "jev-live-receipt.json",
    "jev-live-smoke.log",
    "`$jevInputCustody",
    "EvidenceFiles",
    "copiedValidationEvidence",
    "snapshotVerifiedAfterBuild",
    "qaOnly = `$true",
    "installer = `$false",
    "signed = `$false",
    "sourceMapJs",
    "synthetic-test-project",
    "syntheticTestProject",
    "mutationTest = `$false",
    "OWNER-QUICK-TEST.md",
    "owner-cli-acceptance.ps1",
    "codehangar/owner-cli-acceptance/1",
    "codehangar/cli-revocation-attestation/1",
    "`$receiptRoot = Join-Path `$env:LOCALAPPDATA ('CodeHangar\owner-acceptance\__QA_LABEL__-run-' + [guid]::NewGuid().ToString('N'))",
    "-ReceiptPath (Join-Path `$receiptRoot 'owner-cli-queue-review.json')",
    "-PriorReceiptPath (Join-Path `$receiptRoot 'owner-cli-verify-rejected.json')",
    "-ReceiptPath (Join-Path `$receiptRoot 'owner-cli-verify-rejected.json')",
    "-ReceiptPath (Join-Path `$receiptRoot 'owner-cli-verify-revoked.json')",
    "%~dp0"
  )
  foreach ($fragment in $required) {
    if ($implementation.IndexOf($fragment, [System.StringComparison]::Ordinal) -lt 0) {
      throw "Structural self-test could not find required fragment: $fragment"
    }
  }

  if ($implementation -match '(?im)^\s*Remove-Item\b') {
    throw 'The QA-pair script must not delete files or directories.'
  }
  foreach ($forbidden in @(
      '[System.IO.File]::WriteAllText',
      '[System.IO.File]::WriteAllBytes',
      'Set-ExactReleaseArtifact -',
      'codehangar/qa-validation-receipt/1',
      ('Invoke-' + 'WebRequest'),
      ('Invoke-' + 'RestMethod'),
      ('System.Net.' + 'Http'),
      ('Http' + 'Client'),
      ('Web' + 'Client'),
      ('.ReadTo' + 'End('),
      ('.ReadTo' + 'EndAsync('),
      ('$process.WaitFor' + 'Exit()')
    )) {
    if ($implementation.IndexOf($forbidden, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) {
      throw "The QA-pair script retained an overwrite-capable primitive: $forbidden"
    }
  }
  $newDirectoryFunction = @($ast.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -ceq 'New-QaOutputDirectory'
      }, $true))
  if ($newDirectoryFunction.Count -ne 1 -or
      $newDirectoryFunction[0].Extent.Text -notmatch 'CreateDirectoryW' -or
      $newDirectoryFunction[0].Extent.Text -match '(?im)^\s*New-Item\b|\[System\.IO\.Directory\]::CreateDirectory') {
    throw 'New-QaOutputDirectory must use the exclusive native directory create.'
  }
  $newBytesFunction = @($ast.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -ceq 'Write-QaNewBytes'
      }, $true))
  if ($newBytesFunction.Count -ne 1 -or
      $newBytesFunction[0].Extent.Text -notmatch 'FileMode\]::CreateNew' -or
      $newBytesFunction[0].Extent.Text -notmatch 'FileShare\]::None') {
    throw 'Write-QaNewBytes must atomically refuse every existing destination.'
  }
  if ($implementation.IndexOf('if ($SelfTest)', [System.StringComparison]::Ordinal) -gt
      $implementation.IndexOf(". (Join-Path `$PSScriptRoot 'packaging-common.ps1')", [System.StringComparison]::Ordinal)) {
    throw 'The structural self-test must return before loading packaging helpers.'
  }
  $lockIndex = $implementation.IndexOf('Enter-WorktreePackagingLock -RepoRoot', [System.StringComparison]::Ordinal)
  $outputIndex = $implementation.IndexOf('New-QaOutputDirectory -Path $outputRoot', [System.StringComparison]::Ordinal)
  if ($lockIndex -lt 0 -or $outputIndex -lt 0 -or $lockIndex -gt $outputIndex) {
    throw 'The packaging lock must be acquired before the output directory is created.'
  }
  $jevVerifyIndex = $implementation.IndexOf('Invoke-QaJevReceiptVerification', [System.StringComparison]::Ordinal)
  $jevVerifyCallIndex = $implementation.IndexOf('$jevVerification = Invoke-QaJevReceiptVerification', [System.StringComparison]::Ordinal)
  if ($jevVerifyIndex -lt 0 -or $jevVerifyCallIndex -lt 0 -or $jevVerifyCallIndex -gt $outputIndex) {
    throw 'The tracked Jev runner must verify current evidence before any QA output is created.'
  }
  $localCopy = $implementation.IndexOf("-Edition 'Local'", [System.StringComparison]::Ordinal)
  $mcpBuild = $implementation.IndexOf("-Name 'connectorMcp'", [System.StringComparison]::Ordinal)
  $mcpCopy = $implementation.IndexOf("-Edition 'ConnectorMcp'", [System.StringComparison]::Ordinal)
  $cliBuild = $implementation.IndexOf("-Name 'connectorCli'", [System.StringComparison]::Ordinal)
  $cliCopy = $implementation.IndexOf("-Edition 'ConnectorCli'", [System.StringComparison]::Ordinal)
  $connectorBuild = $implementation.IndexOf("-Name 'connector'", [System.StringComparison]::Ordinal)
  if ($localCopy -lt 0 -or $mcpBuild -lt 0 -or $mcpCopy -lt 0 -or
      $cliBuild -lt 0 -or $cliCopy -lt 0 -or $connectorBuild -lt 0 -or
      $localCopy -gt $mcpBuild -or $mcpCopy -gt $cliBuild -or $cliCopy -gt $connectorBuild) {
    throw 'Each debug executable must be copied before the next build can overwrite its target.'
  }
  if ($implementation.IndexOf("Join-Path `$localOutput 'code-hangar.exe'", [System.StringComparison]::Ordinal) -ge 0) {
    throw 'The Connector CLI must never be copied into the Local QA output.'
  }
  $sourceLockIndex = $implementation.IndexOf('$sourceReadLocks = @(Open-QaTrackedSnapshotReadLocks', [System.StringComparison]::Ordinal)
  $npmCiIndex = $implementation.IndexOf("-Name 'npmCi'", [System.StringComparison]::Ordinal)
  $sourceUnlockIndex = $implementation.LastIndexOf('foreach ($lock in @($sourceReadLocks))', [System.StringComparison]::Ordinal)
  if ($sourceLockIndex -lt 0 -or $npmCiIndex -lt $sourceLockIndex -or $sourceUnlockIndex -lt $npmCiIndex) {
    throw 'Tracked source read locks must span every QA build command.'
  }

  $implementationTokens = $null
  $implementationErrors = $null
  $implementationAst = [System.Management.Automation.Language.Parser]::ParseInput(
    $implementation,
    [ref]$implementationTokens,
    [ref]$implementationErrors
  )
  if ($implementationErrors.Count -ne 0) { throw 'The QA-pair implementation-only AST did not parse.' }
  $processCalls = @($implementationAst.FindAll({
        param($node)
        if ($node -isnot [System.Management.Automation.Language.CommandAst]) { return $false }
        $name = $node.GetCommandName()
        return $name -ceq 'Invoke-QaLoggedCommand' -or $name -ceq 'Invoke-QaJevReceiptVerification'
      }, $true))
  if ($processCalls.Count -ne 7) { throw 'The QA-pair release process call-site count changed unexpectedly.' }
  foreach ($call in $processCalls) {
    $parameterNames = @($call.CommandElements | Where-Object {
        $_ -is [System.Management.Automation.Language.CommandParameterAst]
      } | ForEach-Object ParameterName)
    foreach ($requiredParameter in @('TimeoutMilliseconds', 'MaximumStdoutBytes', 'MaximumStderrBytes')) {
      if ($parameterNames -cnotcontains $requiredParameter) {
        throw "$($call.GetCommandName()) release call omits explicit -$requiredParameter."
      }
    }
    if ($call.GetCommandName() -ceq 'Invoke-QaLoggedCommand' -and
        $parameterNames -cnotcontains 'AllowedEnvironment') {
      throw "Every QA build process must receive an exact -AllowedEnvironment (line $($call.Extent.StartLineNumber))."
    }
  }
  $loggedDefinitions = @($ast.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -ceq 'Invoke-QaLoggedCommand'
      }, $false))
  if ($loggedDefinitions.Count -ne 1) { throw 'The QA build-log publication boundary is ambiguous.' }
  $loggedText = $loggedDefinitions[0].Extent.Text
  $loggedExecuteIndex = $loggedText.IndexOf('Invoke-QaBoundedProcess', [System.StringComparison]::Ordinal)
  $loggedStageIndex = $loggedText.IndexOf('Write-QaNewBytes -Path $pendingLogPath', [System.StringComparison]::Ordinal)
  $loggedPublishIndex = $loggedText.IndexOf('[System.IO.File]::Move($pendingLogPath, $fullLogPath, $false)', [System.StringComparison]::Ordinal)
  $loggedFinalCleanupIndex = $loggedText.IndexOf('[System.IO.File]::Delete($fullLogPath)', [System.StringComparison]::Ordinal)
  $loggedPendingCleanupIndex = $loggedText.IndexOf('[System.IO.File]::Delete($pendingLogPath)', [System.StringComparison]::Ordinal)
  if ($loggedExecuteIndex -lt 0 -or $loggedStageIndex -lt $loggedExecuteIndex -or
      $loggedPublishIndex -lt $loggedStageIndex -or
      $loggedFinalCleanupIndex -lt $loggedPublishIndex -or
      $loggedPendingCleanupIndex -lt $loggedPublishIndex) {
    throw 'A QA build log is not staged after child success, atomically published and cleaned on failure.'
  }

  $manifestIndex = $implementation.IndexOf("Write-QaNewJson -Path `$artifactsPath", [System.StringComparison]::Ordinal)
  $readyIndex = $implementation.IndexOf("Write-QaNewBytes -Path `$readyPath", [System.StringComparison]::Ordinal)
  $finalCheckIndex = $implementation.IndexOf('Assert-QaFinalOutput -OutputRoot', [System.StringComparison]::Ordinal)
  $lastFinalCheckIndex = $implementation.LastIndexOf('Assert-QaFinalOutput -OutputRoot', [System.StringComparison]::Ordinal)
  $lastOutputWriteIndex = $implementation.LastIndexOf('Write-QaNew', [System.StringComparison]::Ordinal)
  $finalizedIndex = $implementation.IndexOf('$qaPairFinalized = $true', [System.StringComparison]::Ordinal)
  if ($manifestIndex -lt 0 -or $finalCheckIndex -lt $manifestIndex -or
      $readyIndex -lt $lastFinalCheckIndex -or $lastFinalCheckIndex -lt $finalCheckIndex -or
      $lastOutputWriteIndex -ne $readyIndex -or $finalizedIndex -lt $readyIndex) {
    throw 'Every exact final output check must run after artifacts.json and before READY.json, which is the last completion action.'
  }
  $jevCopyIndex = $implementation.IndexOf('$jevLiveReceiptCopyPath = Join-Path $validationEvidenceOutput', [System.StringComparison]::Ordinal)
  $validationCopyVerificationIndex = $implementation.IndexOf('$copiedValidationReceipt = Read-QaValidationReceipt', [System.StringComparison]::Ordinal)
  $finalJevVerifyIndex = $implementation.IndexOf('$finalJevVerification = Invoke-QaJevReceiptVerification', [System.StringComparison]::Ordinal)
  if ($jevCopyIndex -lt 0 -or $validationCopyVerificationIndex -lt 0 -or $finalJevVerifyIndex -lt 0 -or
      $jevCopyIndex -lt $validationCopyVerificationIndex -or
      $finalJevVerifyIndex -lt $manifestIndex -or $finalJevVerifyIndex -gt $readyIndex) {
    throw 'Jev evidence must be copied after the five validation files and reverified after the manifest before READY.json.'
  }

  $processTempRoot = Join-Path ([System.IO.Path]::GetTempPath()) ('codehangar-qa-pair-process-selftest-' + [guid]::NewGuid().ToString('N'))
  [void][System.IO.Directory]::CreateDirectory($processTempRoot)
  $processFixturePath = Join-Path $processTempRoot 'process-boundary-fixture.ps1'
  $partialFinalPath = Join-Path $processTempRoot 'must-not-exist.log'
  try {
    $processFixture = @'
param([Parameter(Mandatory = $true)][string]$Mode, [string]$PidFile = '')
$utf8 = [Text.UTF8Encoding]::new($false)
switch ($Mode) {
  'dump-environment' {
    $names = @([Environment]::GetEnvironmentVariables('Process').Keys | ForEach-Object { [string]$_ } | Sort-Object)
    [Console]::Out.Write(($names -join "`n") + "`n")
    exit 0
  }
  'stdout-overflow' {
    $bytes = [Text.Encoding]::ASCII.GetBytes('A' * 8192)
    $stream = [Console]::OpenStandardOutput()
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Flush()
    exit 0
  }
  'stderr-overflow' {
    $bytes = [Text.Encoding]::ASCII.GetBytes('B' * 8192)
    $stream = [Console]::OpenStandardError()
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Flush()
    exit 0
  }
  'pipe-parent' {
    Start-Sleep -Milliseconds 250
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = [Environment]::ProcessPath
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    foreach ($argument in @('-NoLogo','-NoProfile','-NonInteractive','-File',$PSCommandPath,'-Mode','pipe-holder')) {
      [void]$start.ArgumentList.Add($argument)
    }
    $child = [Diagnostics.Process]::new()
    $child.StartInfo = $start
    try {
      if (-not $child.Start()) { exit 19 }
      [IO.File]::WriteAllText($PidFile, [string]$child.Id, $utf8)
    } finally {
      $child.Dispose()
    }
    exit 0
  }
  'pipe-holder' {
    $bytes = [Text.Encoding]::ASCII.GetBytes("descendant holds inherited pipes`n")
    $stream = [Console]::OpenStandardOutput()
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Flush()
    Start-Sleep -Seconds 30
    exit 0
  }
  default { exit 23 }
}
'@
    [System.IO.File]::WriteAllText($processFixturePath, $processFixture, $script:Utf8NoBom)
    $pwshPath = [Environment]::ProcessPath
    if ([string]::IsNullOrWhiteSpace($pwshPath) -or -not (Test-Path -LiteralPath $pwshPath -PathType Leaf)) {
      throw 'The QA-pair process self-test could not resolve the current PowerShell executable.'
    }
    $invokeProcessFixture = {
      param([string]$Name, [string]$Mode, [int]$Timeout, [int]$StdoutLimit, [int]$StderrLimit, [string]$PidFile = '')
      $start = [System.Diagnostics.ProcessStartInfo]::new()
      $start.FileName = $pwshPath
      $start.WorkingDirectory = $processTempRoot
      $start.UseShellExecute = $false
      $start.CreateNoWindow = $true
      $start.RedirectStandardOutput = $true
      $start.RedirectStandardError = $true
      foreach ($argument in @('-NoLogo','-NoProfile','-NonInteractive','-File',$processFixturePath,'-Mode',$Mode)) {
        [void]$start.ArgumentList.Add($argument)
      }
      if (-not [string]::IsNullOrEmpty($PidFile)) {
        [void]$start.ArgumentList.Add('-PidFile')
        [void]$start.ArgumentList.Add($PidFile)
      }
      $systemRoot = [System.Environment]::GetEnvironmentVariable('SystemRoot', 'Process')
      $allowedEnvironment = [ordered]@{
        SystemRoot = $systemRoot
        WINDIR = $systemRoot
        COMSPEC = [System.IO.Path]::GetFullPath((Join-Path $systemRoot 'System32\cmd.exe'))
        PATHEXT = '.COM;.EXE;.BAT;.CMD'
        TEMP = $processTempRoot
        TMP = $processTempRoot
        PATH = @($PSHOME, (Join-Path $systemRoot 'System32'), $systemRoot) -join [System.IO.Path]::PathSeparator
        CARGO_NET_OFFLINE = 'true'
        npm_config_offline = 'true'
        npm_config_audit = 'false'
        npm_config_fund = 'false'
        CODEHANGAR_ALLOWED_SENTINEL = 'present'
      }
      [void](Set-QaAllowedChildEnvironment -StartInfo $start -AllowedEnvironment $allowedEnvironment -Label $Name)
      return Invoke-QaBoundedProcess -Name $Name -StartInfo $start `
        -TimeoutMilliseconds $Timeout -MaximumStdoutBytes $StdoutLimit -MaximumStderrBytes $StderrLimit
    }
    $injectedNames = @(
      'CODEHANGAR_QA_SELFTEST_ARBITRARY', 'RUSTC_BOOTSTRAP',
      'CFLAGS_X86_64_PC_WINDOWS_MSVC', 'SOURCE_DATE_EPOCH', 'VCPKG_ROOT'
    )
    $priorInjectedEnvironment = [ordered]@{}
    foreach ($name in $injectedNames) {
      $priorInjectedEnvironment[$name] = [pscustomobject]@{
        Exists = Test-Path -LiteralPath "Env:$name"
        Value = [System.Environment]::GetEnvironmentVariable($name, 'Process')
      }
      [System.Environment]::SetEnvironmentVariable($name, "blocked-$name", 'Process')
    }
    try {
      $environmentResult = & $invokeProcessFixture 'qaPairEnvironmentAllowlist' 'dump-environment' 5000 16384 4096
      try {
        $environmentNames = @(
          ($script:Utf8NoBom.GetString($environmentResult.stdout) -split '\r?\n') |
            Where-Object { -not [string]::IsNullOrWhiteSpace($_) }
        )
        foreach ($name in $injectedNames) {
          if ($environmentNames -ccontains $name) {
            throw "The QA child-environment allowlist inherited forbidden variable $name."
          }
        }
        foreach ($name in @(
            'CODEHANGAR_ALLOWED_SENTINEL', 'CARGO_NET_OFFLINE', 'npm_config_offline',
            'npm_config_audit', 'npm_config_fund'
          )) {
          if ($environmentNames -cnotcontains $name) {
            throw "The QA child-environment allowlist omitted permitted policy variable $name."
          }
        }
      } finally {
        [System.Array]::Clear($environmentResult.stdout, 0, $environmentResult.stdout.Length)
        [System.Array]::Clear($environmentResult.stderr, 0, $environmentResult.stderr.Length)
      }
    } finally {
      foreach ($name in $injectedNames) {
        $prior = $priorInjectedEnvironment[$name]
        [System.Environment]::SetEnvironmentVariable(
          $name,
          $(if ($prior.Exists) { [string]$prior.Value } else { $null }),
          'Process'
        )
      }
    }
    foreach ($failure in @(
        [pscustomobject]@{
          name = 'qaPairStdoutOverflow'; mode = 'stdout-overflow'; timeout = 5000; stdout = 1024; stderr = 1024
          message = 'qaPairStdoutOverflow exceeded its standard output limit of 1024 bytes; no output was accepted.'
        },
        [pscustomobject]@{
          name = 'qaPairStderrOverflow'; mode = 'stderr-overflow'; timeout = 5000; stdout = 1024; stderr = 1024
          message = 'qaPairStderrOverflow exceeded its standard error limit of 1024 bytes; no output was accepted.'
        }
      )) {
      $observedMessage = $null
      try {
        $result = & $invokeProcessFixture $failure.name $failure.mode $failure.timeout $failure.stdout $failure.stderr
        [System.IO.File]::WriteAllBytes($partialFinalPath, $result.stdout)
      } catch {
        $observedMessage = $_.Exception.Message
      }
      if ($observedMessage -cne $failure.message) {
        throw "The $($failure.mode) QA-pair process boundary returned an unexpected error: '$observedMessage'"
      }
      if (Test-Path -LiteralPath $partialFinalPath) {
        throw "The $($failure.mode) QA-pair process boundary published a partial final log."
      }
    }

    $descendantPidPath = Join-Path $processTempRoot 'pipe-descendant.pid'
    $timeoutMessage = $null
    try {
      $result = & $invokeProcessFixture 'qaPairInheritedPipeTimeout' 'pipe-parent' 1200 4096 4096 $descendantPidPath
      [System.IO.File]::WriteAllBytes($partialFinalPath, $result.stdout)
    } catch {
      $timeoutMessage = $_.Exception.Message
    }
    $expectedTimeoutMessage = 'qaPairInheritedPipeTimeout timed out after 1200 milliseconds before the process tree and redirected streams completed; no output was accepted.'
    if ($timeoutMessage -cne $expectedTimeoutMessage) {
      throw "The inherited-pipe QA-pair boundary returned an unexpected error: '$timeoutMessage'"
    }
    if (Test-Path -LiteralPath $partialFinalPath) {
      throw 'The inherited-pipe QA-pair timeout published a partial final log.'
    }
    if (-not (Test-Path -LiteralPath $descendantPidPath -PathType Leaf)) {
      throw 'The inherited-pipe QA-pair boundary did not record its real descendant PID.'
    }
    [int]$descendantPid = [System.IO.File]::ReadAllText($descendantPidPath).Trim()
    $treeKillClock = [System.Diagnostics.Stopwatch]::StartNew()
    while ($null -ne (Get-Process -Id $descendantPid -ErrorAction SilentlyContinue) -and
        $treeKillClock.ElapsedMilliseconds -lt 5000) {
      Start-Sleep -Milliseconds 50
    }
    if ($null -ne (Get-Process -Id $descendantPid -ErrorAction SilentlyContinue)) {
      throw "The kill-on-close Job Object left descendant PID $descendantPid running."
    }
  } finally {
    # A just-killed descendant can hold its working folder for a moment after it is gone:
    # retry the cleanup briefly before failing the self-test.
    $cleanupClock = [System.Diagnostics.Stopwatch]::StartNew()
    while ($true) {
      try {
        foreach ($file in @(Get-ChildItem -LiteralPath $processTempRoot -Force -File -ErrorAction SilentlyContinue)) {
          [System.IO.File]::Delete($file.FullName)
        }
        if (Test-Path -LiteralPath $processTempRoot -PathType Container) {
          [System.IO.Directory]::Delete($processTempRoot, $false)
        }
        break
      } catch [System.IO.IOException] {
        if ($cleanupClock.ElapsedMilliseconds -ge 5000) { throw }
        Start-Sleep -Milliseconds 100
      }
    }
  }

  foreach ($functionName in @(
      'Assert-QaUniqueJsonProperties',
      'Assert-QaJsonPropertySet',
      'ConvertFrom-QaStrictUtf8Bytes',
      'Assert-QaValidationBindingHeader',
      'Assert-QaValidationEvidenceContent',
      'Get-QaValidationJsonString',
      'Get-QaValidationJsonInteger',
      'Assert-QaBuildInputEvidence',
      'Convert-QaValidationCompanionBindings',
      'Assert-QaExpectedValidationReceiptHash',
      'Protect-QaLogText',
      'Assert-QaEvidenceExcludesSensitiveMaterial',
      'ConvertFrom-QaJevLiveBundleBytes',
      'Assert-QaExpectedJevReceiptHash'
    )) {
    $definition = @($ast.FindAll({
          param($node)
          $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
          $node.Name -ceq $functionName
        }, $true))
    if ($definition.Count -ne 1) { throw "Could not isolate $functionName for its in-memory regression test." }
    . ([scriptblock]::Create($definition[0].Extent.Text))
  }
  $fixtureHead = '11' * 20
  $fixtureTree = '22' * 20
  $fixtureBaselineSha = '33' * 32
  $fixtureBinding = [pscustomobject]@{
    sourceHead = $fixtureHead
    sourceTree = $fixtureTree
    sourceBranch = 'fixture/main'
    trackedFilesSha256 = ('44' * 32)
    sourceCommitBlobInventorySha256 = ('45' * 32)
    sourceGitObjectFormat = 'sha1'
    trackedFileCount = 3
    readLockCount = 3
    readLocksHeldThroughout = $true
    sourceSnapshotMode = 'exact-commit-blob-verified-detached-worktree'
    sourceWorktreeRemovedBeforeReceiptPublication = $true
    packageLockSha256 = ('55' * 32)
    cargoLockSha256 = ('66' * 32)
    toolchainContractSha256 = ('77' * 32)
    pwshSha256 = ('88' * 32)
    npmCliSha256 = ('99' * 32)
    cargoAuditExecutableSha256 = ('aa' * 32)
    toolTrustBoundary = 'hash-bound local tools and runtime closures; authorship not authenticated'
    runtimeClosureSha256 = ('a1' * 32)
    runtimeClosureFileCount = [long]17
    npmRuntimeClosureSha256 = ('a2' * 32)
    npmRuntimeFileCount = [long]9
    toolCustodyHeldThroughReceiptPublication = $true
    buildInputContractSha256 = $null
    dependencyTreeSha256 = ('a3' * 32)
    dependencyFileCount = [long]11
    buildInputs = $null
    cargoAdvisoryDbHead = ('ab' * 20)
    cargoAdvisoryDbTree = ('bc' * 20)
    cargoAdvisoryDbTrackedFilesSha256 = ('cd' * 32)
    cargoAdvisoryDbCommitBlobInventorySha256 = ('ce' * 32)
    cargoAdvisoryDbGitObjectFormat = 'sha1'
    cargoAdvisoryDbTrackedFileCount = 4
    cargoAdvisoryDbReadLockCount = 4
    cargoAdvisoryDbReadLocksHeldThroughout = $true
    cargoAdvisoryDbSnapshotMode = 'exact-commit-blob-verified-detached-worktree'
    cargoAdvisoryDbWorktreeRemovedBeforeReceiptPublication = $true
    cargoAuditReportedDbCommit = $null
    webView2InstallerSha256 = ('de' * 32)
    npmAuditNetworkMode = 'package-manager-offline-only'
    cargoAuditNetworkMode = 'package-manager-offline-only'
    networkEnforcement = 'package-manager-offline-only; OS egress not proven'
  }
  $fixtureBuildInputs = [ordered]@{
    schema = 'codehangar/release-build-inputs/3'
    cargo_home_mode = 'isolated-lockfile-materialized'
    cargo_config_state = 'absent-continuously-watched'
    target_mode = 'fresh-random-source-snapshot'
    runtime_closure_file_count = [long]$fixtureBinding.runtimeClosureFileCount
    runtime_closure_sha256 = [string]$fixtureBinding.runtimeClosureSha256
    npm_runtime_file_count = [long]$fixtureBinding.npmRuntimeFileCount
    npm_runtime_sha256 = [string]$fixtureBinding.npmRuntimeClosureSha256
    source_cargo_home_path_sha256 = ('b0' * 32)
    cargo_cache_file_count = [long]3
    cargo_cache_sha256 = ('b1' * 32)
    cargo_index_file_count = [long]4
    cargo_index_sha256 = ('b2' * 32)
    cargo_source_file_count = [long]5
    cargo_source_sha256 = ('b3' * 32)
    dependency_file_count = [long]$fixtureBinding.dependencyFileCount
    dependency_sha256 = [string]$fixtureBinding.dependencyTreeSha256
    npm_config_sha256 = ('b4' * 32)
    rust_sysroot_path_sha256 = ('b5' * 32)
    rust_sysroot_file_count = [long]6
    rust_sysroot_sha256 = ('b6' * 32)
    msvc_root_path_sha256 = ('b7' * 32)
    msvc_file_count = [long]7
    msvc_sha256 = ('b8' * 32)
    windows_sdk_root_path_sha256 = ('b9' * 32)
    windows_sdk_version = '10.0.26100.0'
    windows_sdk_file_count = [long]8
    windows_sdk_sha256 = ('ba' * 32)
    nsis_file_count = [long]2
    nsis_sha256 = ('bb' * 32)
    compiler_sha256 = ('bc' * 32)
    linker_sha256 = ('bd' * 32)
    librarian_sha256 = ('be' * 32)
    resource_compiler_sha256 = ('bf' * 32)
    manifest_tool_sha256 = ('c0' * 32)
    environment_sha256 = ('c1' * 32)
  }
  $fixtureBuildInputs.contract_sha256 = [System.Convert]::ToHexString(
    [System.Security.Cryptography.SHA256]::HashData(
      $script:Utf8NoBom.GetBytes(($fixtureBuildInputs | ConvertTo-Json -Compress))
    )
  ).ToLowerInvariant()
  $fixtureBinding.buildInputContractSha256 = [string]$fixtureBuildInputs.contract_sha256
  $fixtureBinding.buildInputs = [pscustomobject]$fixtureBuildInputs
  $fixtureHeader = (@(
      'Code Hangar canonical QA validation campaign'
      "QA validation source HEAD: $fixtureHead"
      "QA validation source tree: $fixtureTree"
      'QA validation source branch: fixture/main'
      "QA validation tracked source SHA-256: $('44' * 32)"
      "QA validation source commit blob inventory SHA-256: $('45' * 32)"
      'QA validation source Git object format: sha1'
      "QA validation package-lock.json SHA-256: $('55' * 32)"
      "QA validation Cargo.lock SHA-256: $('66' * 32)"
      "QA validation release toolchain SHA-256: $('77' * 32)"
      "QA validation pwsh SHA-256: $('88' * 32)"
      "QA validation npm CLI SHA-256: $('99' * 32)"
      "QA validation cargo-audit SHA-256: $('aa' * 32)"
      "QA validation runtime closure SHA-256: $('a1' * 32)"
      'QA validation runtime closure files: 17'
      "QA validation npm runtime closure SHA-256: $('a2' * 32)"
      'QA validation npm runtime files: 9'
      "QA validation build-input contract SHA-256: $($fixtureBinding.buildInputContractSha256)"
      "QA validation dependency tree SHA-256: $('a3' * 32)"
      'QA validation dependency files: 11'
      "QA validation cargo advisory DB HEAD: $('ab' * 20)"
      "QA validation cargo advisory DB tree: $('bc' * 20)"
      "QA validation cargo advisory DB tracked SHA-256: $('cd' * 32)"
      "QA validation cargo advisory DB commit blob inventory SHA-256: $('ce' * 32)"
      'QA validation cargo advisory DB Git object format: sha1'
      'QA validation cargo advisory DB read locks: 4/4'
      "QA validation WebView2 installer SHA-256: $('de' * 32)"
      'QA validation tracked source read locks: 3/3'
    ) -join "`n") + "`n"
  $bindingFixtureObject = [ordered]@{}
  foreach ($property in $fixtureBinding.PSObject.Properties) { $bindingFixtureObject[$property.Name] = $property.Value }
  $bindingFixtureObject['evidence'] = [ordered]@{}
  foreach ($name in @('localCi', 'connectorBuild', 'npmAuditVulnerabilities', 'cargoAuditVulnerabilities')) {
    $bindingFixtureObject.evidence[$name] = [ordered]@{ bytes = 10; sha256 = ('ef' * 32) }
  }
  $bindingDocument = [System.Text.Json.JsonDocument]::Parse(($bindingFixtureObject | ConvertTo-Json -Depth 8 -Compress))
  try {
    $normalizedBinding = Convert-QaValidationCompanionBindings -Element $bindingDocument.RootElement -Expected $fixtureBinding
    if ([string]$normalizedBinding.sourceHead -cne $fixtureHead -or
        [long]$normalizedBinding.evidence.localCi.bytes -ne 10) {
      throw 'The companion binding regression did not preserve the exact valid binding.'
    }
  } finally {
    $bindingDocument.Dispose()
  }
  $tamperedBindingObject = [ordered]@{}
  foreach ($entry in $bindingFixtureObject.GetEnumerator()) { $tamperedBindingObject[$entry.Key] = $entry.Value }
  $tamperedBindingObject['trackedFilesSha256'] = ('00' * 32)
  $tamperedDocument = [System.Text.Json.JsonDocument]::Parse(($tamperedBindingObject | ConvertTo-Json -Depth 8 -Compress))
  try {
    $tamperedRejected = $false
    try { [void](Convert-QaValidationCompanionBindings -Element $tamperedDocument.RootElement -Expected $fixtureBinding) } catch { $tamperedRejected = $true }
    if (-not $tamperedRejected) { throw 'The companion binding regression accepted a stale tracked-source digest.' }
  } finally {
    $tamperedDocument.Dispose()
  }
  $newValidationHandoffFixture = {
    param([Parameter(Mandatory = $true)][ValidateRange(1, 1000)][int]$ConnectorAssetCount)
    $handoffLocalCi = $fixtureHeader + @"
Local packaging preflight passed. No build or packaging command was run.
Connector packaging preflight passed. No build or packaging command was run.
Perf baseline written to .local/perf-baseline.json with SHA-256 $fixtureBaselineSha for source $fixtureHead / tree $fixtureTree (2 steps, 300 ms total).
Local CI passed.
Connector packaging preflight passed. No build or packaging command was run.
Perf gate passed against baseline SHA-256 $fixtureBaselineSha, source $fixtureHead / tree ${fixtureTree}: no step exceeded both 2x and +5000 ms; total 250 ms vs baseline 300 ms (limit 450 ms).
Local CI passed.
"@
    $companionBytes = [ordered]@{
      localCi = $script:Utf8NoBom.GetBytes($handoffLocalCi)
      connectorBuild = $script:Utf8NoBom.GetBytes(
        $fixtureHeader + "synthetic gate`nConnector frontend capability check passed ($ConnectorAssetCount text assets).`n")
      npmAuditVulnerabilities = $script:Utf8NoBom.GetBytes(
        '{"auditReportVersion":2,"vulnerabilities":{},"metadata":{"vulnerabilities":{"info":0,"low":0,"moderate":0,"high":0,"critical":0,"total":0}}}')
      cargoAuditVulnerabilities = $script:Utf8NoBom.GetBytes(
        '{"database":{"last-commit":null},"vulnerabilities":{"found":false,"count":0,"list":[]}}')
    }
    $boundEvidence = [ordered]@{}
    $receiptEvidence = [ordered]@{}
    $evidenceFileNames = [ordered]@{
      localCi = 'local-ci.log'
      connectorBuild = 'connector-build.log'
      npmAuditVulnerabilities = 'npm-audit.json'
      cargoAuditVulnerabilities = 'cargo-audit.json'
    }
    foreach ($entry in $companionBytes.GetEnumerator()) {
      $sha256 = [System.Convert]::ToHexString(
        [System.Security.Cryptography.SHA256]::HashData([byte[]]$entry.Value)
      ).ToLowerInvariant()
      $boundEvidence[[string]$entry.Key] = [ordered]@{
        bytes = [long]$entry.Value.Length
        sha256 = $sha256
      }
      $receiptEvidence[[string]$entry.Key] = [ordered]@{
        path = [string]$evidenceFileNames[[string]$entry.Key]
        sha256 = $sha256
      }
    }
    $companionBindings = [ordered]@{}
    foreach ($entry in $bindingFixtureObject.GetEnumerator()) {
      if ([string]$entry.Key -ceq 'evidence') { continue }
      $companionBindings[[string]$entry.Key] = $entry.Value
    }
    $companionBindings['evidence'] = $boundEvidence
    $receiptBody = [ordered]@{
      schema = 'codehangar/qa-validation-receipt/3'
      sourceHead = $fixtureHead
      sourceTree = $fixtureTree
      companion_bindings = $companionBindings
      results = [ordered]@{
        localCi = 'passed'; connectorBuild = 'passed'
        npmAuditVulnerabilities = 0; cargoAuditVulnerabilities = 0
      }
      evidence = $receiptEvidence
    }
    [byte[]]$receiptBytes = $script:Utf8NoBom.GetBytes(($receiptBody | ConvertTo-Json -Depth 16 -Compress) + "`n")
    return [pscustomobject]@{
      CompanionBytes = $companionBytes
      ReceiptBytes = $receiptBytes
      ReceiptSha256 = [System.Convert]::ToHexString(
        [System.Security.Cryptography.SHA256]::HashData($receiptBytes)
      ).ToLowerInvariant()
    }
  }
  $validationSetA = & $newValidationHandoffFixture -ConnectorAssetCount 3
  $validationSetB = & $newValidationHandoffFixture -ConnectorAssetCount 4
  if ($validationSetA.ReceiptSha256 -ceq $validationSetB.ReceiptSha256) {
    throw 'The coherent QA validation handoff fixtures A and B unexpectedly have the same receipt hash.'
  }
  [void](Assert-QaExpectedValidationReceiptHash `
      -ActualSha256 $validationSetA.ReceiptSha256 `
      -ExpectedSha256 $validationSetA.ReceiptSha256 `
      -Label 'The coherent synthetic QA validation set A')
  $validationSetBUnderARejected = $false
  try {
    [void](Assert-QaExpectedValidationReceiptHash `
        -ActualSha256 $validationSetB.ReceiptSha256 `
        -ExpectedSha256 $validationSetA.ReceiptSha256 `
        -Label 'The coherent synthetic QA validation set B')
  } catch {
    $validationSetBUnderARejected = $true
  }
  if (-not $validationSetBUnderARejected) {
    throw 'The QA validation root-hash regression accepted coherent set B under set A hash.'
  }
  [void](Assert-QaExpectedValidationReceiptHash `
      -ActualSha256 $validationSetB.ReceiptSha256 `
      -ExpectedSha256 $validationSetB.ReceiptSha256 `
      -Label 'The coherent synthetic QA validation set B')
  $omittedValidationHashRejected = $false
  try {
    [void](Assert-QaExpectedValidationReceiptHash `
        -ActualSha256 $validationSetA.ReceiptSha256 `
        -ExpectedSha256 '' `
        -Label 'The synthetic QA validation handoff without an expected hash')
  } catch {
    $omittedValidationHashRejected = $true
  }
  if (-not $omittedValidationHashRejected) {
    throw 'The QA validation root-hash regression accepted an omitted expected hash.'
  }
  $validLocalCi = $fixtureHeader + @"
Local packaging preflight passed. No build or packaging command was run.
Connector packaging preflight passed. No build or packaging command was run.
Perf baseline written to .local/perf-baseline.json with SHA-256 $fixtureBaselineSha for source $fixtureHead / tree $fixtureTree (2 steps, 300 ms total).
Local CI passed.
Connector packaging preflight passed. No build or packaging command was run.
Perf gate passed against baseline SHA-256 $fixtureBaselineSha, source $fixtureHead / tree ${fixtureTree}: no step exceeded both 2x and +5000 ms; total 250 ms vs baseline 300 ms (limit 450 ms).
Local CI passed.
"@
  $validEvidence = @(
    [pscustomobject]@{ Name = 'localCi'; Text = $validLocalCi; Contract = 'local-ci-measure-perfgate-source-bound/3' },
    [pscustomobject]@{ Name = 'connectorBuild'; Text = $fixtureHeader + "synthetic gate`nConnector frontend capability check passed (3 text assets).`n"; Contract = 'connector-capability-source-bound/2' },
    [pscustomobject]@{ Name = 'npmAuditVulnerabilities'; Text = '{"auditReportVersion":2,"vulnerabilities":{},"metadata":{"vulnerabilities":{"info":0,"low":0,"moderate":0,"high":0,"critical":0,"total":0}}}'; Contract = 'npm-audit-zero-raw-json-lock-bound/2' },
    [pscustomobject]@{ Name = 'cargoAuditVulnerabilities'; Text = '{"database":{"last-commit":null},"vulnerabilities":{"found":false,"count":0,"list":[]}}'; Contract = 'cargo-audit-zero-raw-json-lock-db-bound/2' }
  )
  foreach ($fixture in $validEvidence) {
    [byte[]]$bytes = $script:Utf8NoBom.GetBytes($fixture.Text)
    $validation = Assert-QaValidationEvidenceContent `
      -Name $fixture.Name `
      -Bytes $bytes `
      -ExpectedBinding $fixtureBinding
    if ([string]$validation.contract -cne $fixture.Contract) { throw "Validation evidence contract regression failed for $($fixture.Name)." }
  }
  $validNpmBytes = $script:Utf8NoBom.GetBytes($validEvidence[2].Text)
  foreach ($invalidEncoding in @(
      [pscustomobject]@{ Label = 'BOM'; Bytes = [byte[]]([byte[]](0xEF, 0xBB, 0xBF) + $validNpmBytes) },
      [pscustomobject]@{ Label = 'malformed UTF-8'; Bytes = [byte[]](0x7B, 0x22, 0x78, 0x22, 0x3A, 0x22, 0xC3, 0x28, 0x22, 0x7D) },
      [pscustomobject]@{ Label = 'NUL'; Bytes = [byte[]]($validNpmBytes + [byte[]](0x00)) }
    )) {
    $encodingRejected = $false
    try {
      [void](Assert-QaValidationEvidenceContent `
        -Name 'npmAuditVulnerabilities' -Bytes $invalidEncoding.Bytes -ExpectedBinding $fixtureBinding)
    } catch {
      $encodingRejected = $true
    }
    if (-not $encodingRejected) {
      throw "The QA validation evidence regression accepted $($invalidEncoding.Label)."
    }
  }
  $invalidEvidence = @(
    [pscustomobject]@{ Name = 'localCi'; Text = "Local CI passed.`ntrailing failure" },
    [pscustomobject]@{
      Name = 'localCi'
      Text = $validLocalCi.Replace(
        "Perf gate passed against baseline SHA-256 $fixtureBaselineSha",
        "Perf gate passed against baseline SHA-256 $('44' * 32)")
    },
    [pscustomobject]@{ Name = 'connectorBuild'; Text = $fixtureHeader + 'Connector frontend capability check passed (0 text assets).' },
    [pscustomobject]@{ Name = 'npmAuditVulnerabilities'; Text = '{"auditReportVersion":0,"vulnerabilities":{},"metadata":{"vulnerabilities":{"info":0,"low":0,"moderate":0,"high":0,"critical":0,"total":0}}}' },
    [pscustomobject]@{ Name = 'cargoAuditVulnerabilities'; Text = '{"database":{"last-commit":null},"vulnerabilities":{"found":true,"count":1,"list":[{}]}}' },
    [pscustomobject]@{ Name = 'cargoAuditVulnerabilities'; Text = '{"database":{"last-commit":"not-a-git-id"},"vulnerabilities":{"found":false,"count":0,"list":[]}}' }
  )
  foreach ($fixture in $invalidEvidence) {
    $rejected = $false
    try {
      [void](Assert-QaValidationEvidenceContent `
        -Name $fixture.Name `
        -Bytes $script:Utf8NoBom.GetBytes($fixture.Text) `
        -ExpectedBinding $fixtureBinding)
    } catch {
      $rejected = $true
    }
    if (-not $rejected) { throw "Invalid validation evidence was accepted for $($fixture.Name)." }
  }
  foreach ($sensitiveFixture in @(
      [pscustomobject]@{ Text = ('-----BEGIN ' + 'PRIVATE KEY-----'); Material = @() },
      [pscustomobject]@{ Text = 'fixture-value-123'; Material = @([pscustomobject]@{ Name = 'QA_TOKEN'; Value = 'fixture-value-123' }) }
    )) {
    $rejected = $false
    try {
      Assert-QaEvidenceExcludesSensitiveMaterial `
        -Name 'synthetic' `
        -Bytes $script:Utf8NoBom.GetBytes($sensitiveFixture.Text) `
        -SensitiveMaterial $sensitiveFixture.Material
    } catch {
      $rejected = $true
    }
    if (-not $rejected) { throw 'Sensitive validation evidence was accepted by the in-memory regression test.' }
  }

  $jevResult = [ordered]@{
    schema = 'codehangar/jev-live-smoke/2'
    provider = 'openrouter'
    endpoint = 'https://openrouter.ai/api/alpha/decisions'
    requestedModel = '~typesafe/jev-latest'
    resolvedModel = 'typesafe/jev-1.13-20260917'
    choice = 'needs_user_review'
    confidence = 0.59
    elapsedMs = 7
    synthetic = $true
    explicitSend = $true
    mutationCapability = $false
    mutationAttempted = $false
    evidenceFingerprint = ('ad' * 32)
  }
  $jevLogBytes = $script:Utf8NoBom.GetBytes(($jevResult | ConvertTo-Json -Depth 6 -Compress) + "`n")
  $jevLogSha256 = [System.Convert]::ToHexString(
    [System.Security.Cryptography.SHA256]::HashData($jevLogBytes)
  ).ToLowerInvariant()
  $jevBuildBody = [ordered]@{
    schema = 'codehangar/jev-isolated-build/1'
    sourceMode = 'tracked-snapshot-copy'
    sourceSnapshotSha256 = ('44' * 32)
    sourceFileCount = [long]3
    cargoHomeMode = 'isolated-config-home'
    cargoConfigState = 'absent'
    cargoConfigSearchSha256 = ('08' * 32)
    cargoConfigSearchCount = [long]8
    cargoConfigPolicySha256 = ('09' * 32)
    generatedCargoConfigCount = [long]6
    bootstrapCargoSha256 = ('0a' * 32)
    bootstrapRustcSha256 = ('0b' * 32)
    cargoSha256 = ('06' * 32)
    cargoVersionSha256 = ('0c' * 32)
    rustcSha256 = ('07' * 32)
    rustcVersionSha256 = ('0d' * 32)
    sourceCargoHomePathSha256 = ('0e' * 32)
    rustupHomePathSha256 = ('0f' * 32)
    rustupSysrootPathSha256 = ('10' * 32)
    cargoRegistryCachePathSha256 = ('11' * 32)
    cargoRegistryIndexPathSha256 = ('12' * 32)
    cargoInputFileSetSha256 = ('13' * 32)
    cargoInputFileCount = [long]5
    cargoInputReadLockCount = [long]5
    toolchainFileSetSha256 = ('14' * 32)
    toolchainFileCount = [long]7
    toolchainReadLockCount = [long]7
    exactSysrootTools = $true
    cargoInputsLocked = $true
    cargoInputsCopiedToIsolatedHome = $true
    toolchainFilesLocked = $true
    isolatedTarget = $true
    cargoConfigsLocked = $true
    sourceVerifiedAfterBuild = $true
  }
  $jevBuildBody['contractSha256'] = [System.Convert]::ToHexString(
    [System.Security.Cryptography.SHA256]::HashData(
      $script:Utf8NoBom.GetBytes(($jevBuildBody | ConvertTo-Json -Compress))
    )
  ).ToLowerInvariant()
  $jevReceiptFixture = [ordered]@{
    schema = 'codehangar/jev-live-smoke-receipt/4'
    source = [ordered]@{
      head = $fixtureHead
      tree = $fixtureTree
      branch = 'fixture/main'
      trackedFilesSha256 = ('44' * 32)
      trackedFileCount = 3
      readLockCount = 3
      readLocksHeldThroughout = $true
    }
    validationReceipt = [ordered]@{
      path = 'validation-receipt.json'
      bytes = 123
      sha256 = ('ee' * 32)
      schema = 'codehangar/qa-validation-receipt/3'
      expectedSha256 = ('ee' * 32)
      expectedHashMatchedBeforeBuildAndNetwork = $true
      readLockHeldThroughReceiptPublication = $true
    }
    artifacts = [ordered]@{
      script = [ordered]@{ path = 'scripts/run-jev-live-smoke.ps1'; bytes = 10; sha256 = ('01' * 32) }
      example = [ordered]@{ path = 'crates/hangar-ai/examples/jev_openrouter_smoke.rs'; bytes = 11; sha256 = ('02' * 32) }
      executable = [ordered]@{ path = 'target/debug/examples/jev_openrouter_smoke.exe'; bytes = 12; sha256 = ('03' * 32) }
      tools = [ordered]@{
        pwsh = [ordered]@{ name = 'pwsh'; bytes = 13; sha256 = ('04' * 32) }
        git = [ordered]@{ name = 'git.exe'; bytes = 14; sha256 = ('05' * 32) }
        cargo = [ordered]@{ name = 'cargo.exe'; bytes = 15; sha256 = ('06' * 32) }
        rustc = [ordered]@{ name = 'rustc.exe'; bytes = 16; sha256 = ('07' * 32) }
      }
    }
    build = $jevBuildBody
    execution = [ordered]@{
      offlineBuild = $true
      strictChildEnvironment = $true
      timeoutSeconds = 45
      toolTrustBoundary = 'local hash-bound unsigned tools; content continuity only, authorship not authenticated'
    }
    evidence = [ordered]@{
      log = [ordered]@{ path = 'jev-live-smoke.log'; bytes = $jevLogBytes.Length; sha256 = $jevLogSha256 }
      validated = $jevResult
    }
  }
  $jevReceiptBytes = $script:Utf8NoBom.GetBytes(($jevReceiptFixture | ConvertTo-Json -Depth 12 -Compress) + "`n")
  $jevValid = ConvertFrom-QaJevLiveBundleBytes `
    -ReceiptBytes $jevReceiptBytes `
    -LogBytes $jevLogBytes `
    -ExpectedHead $fixtureHead `
    -ExpectedTree $fixtureTree `
    -ExpectedBranch 'fixture/main' `
    -ExpectedTrackedFilesSha256 ('44' * 32) `
    -ExpectedTrackedFileCount 3 `
    -ExpectedValidationBytes 123 `
    -ExpectedValidationSha256 ('ee' * 32)
  if ($jevValid.Result.resolvedModel -cne 'typesafe/jev-1.13-20260917' -or
      $jevValid.LogSha256 -cne $jevLogSha256) {
    throw 'The valid Jev live in-memory fixture did not preserve its exact result and log binding.'
  }
  # Jev at TypeSafe (the direct provider): its own example, executable, endpoint and alias.
  $jevTypeSafeResult = [ordered]@{}
  foreach ($entry in $jevResult.GetEnumerator()) { $jevTypeSafeResult[$entry.Key] = $entry.Value }
  $jevTypeSafeResult.provider = 'typesafe'
  $jevTypeSafeResult.endpoint = 'https://api.typesafe.ai/v1/systemone'
  $jevTypeSafeResult.requestedModel = 'jev-latest'
  $jevTypeSafeResult.resolvedModel = 'jev-1.13.0'
  $newJevTypeSafeBundle = {
    param(
      [Parameter(Mandatory = $true)][System.Collections.IDictionary]$Result,
      [string]$Example = 'jev_typesafe_smoke'
    )
    [byte[]]$log = $script:Utf8NoBom.GetBytes(($Result | ConvertTo-Json -Depth 6 -Compress) + "`n")
    $receipt = ($jevReceiptFixture | ConvertTo-Json -Depth 12 -Compress | ConvertFrom-Json -AsHashtable)
    $receipt.artifacts.example.path = "crates/hangar-ai/examples/$Example.rs"
    $receipt.artifacts.executable.path = "target/debug/examples/$Example.exe"
    $receipt.evidence.log.bytes = [long]$log.Length
    $receipt.evidence.log.sha256 = [System.Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData($log)).ToLowerInvariant()
    $receipt.evidence.validated = $Result
    return [pscustomobject]@{
      Log = $log
      Receipt = $script:Utf8NoBom.GetBytes(($receipt | ConvertTo-Json -Depth 12 -Compress) + "`n")
    }
  }
  $jevTypeSafeBundle = & $newJevTypeSafeBundle -Result $jevTypeSafeResult
  $jevTypeSafeValid = ConvertFrom-QaJevLiveBundleBytes `
    -ReceiptBytes $jevTypeSafeBundle.Receipt -LogBytes $jevTypeSafeBundle.Log `
    -ExpectedHead $fixtureHead -ExpectedTree $fixtureTree -ExpectedBranch 'fixture/main' `
    -ExpectedTrackedFilesSha256 ('44' * 32) -ExpectedTrackedFileCount 3 `
    -ExpectedValidationBytes 123 -ExpectedValidationSha256 ('ee' * 32)
  if ($jevTypeSafeValid.Result.provider -cne 'typesafe' -or $jevTypeSafeValid.Result.resolvedModel -cne 'jev-1.13.0' -or
      $jevTypeSafeValid.Result.endpoint -cne 'https://api.typesafe.ai/v1/systemone') {
    throw 'The valid TypeSafe Jev live in-memory fixture did not preserve its provider binding.'
  }
  $jevTypeSafePrefixed = [ordered]@{}
  foreach ($entry in $jevTypeSafeResult.GetEnumerator()) { $jevTypeSafePrefixed[$entry.Key] = $entry.Value }
  $jevTypeSafePrefixed.resolvedModel = 'typesafe/jev-1.13.0'
  $jevTypeSafeWrongEndpoint = [ordered]@{}
  foreach ($entry in $jevTypeSafeResult.GetEnumerator()) { $jevTypeSafeWrongEndpoint[$entry.Key] = $entry.Value }
  $jevTypeSafeWrongEndpoint.endpoint = 'https://openrouter.ai/api/alpha/decisions'
  $jevUnknownProvider = [ordered]@{}
  foreach ($entry in $jevTypeSafeResult.GetEnumerator()) { $jevUnknownProvider[$entry.Key] = $entry.Value }
  $jevUnknownProvider.provider = 'elsewhere'
  foreach ($providerNegative in @(
      [pscustomobject]@{ Label = 'TypeSafe result bound to the OpenRouter example'; Bundle = (& $newJevTypeSafeBundle -Result $jevTypeSafeResult -Example 'jev_openrouter_smoke') },
      [pscustomobject]@{ Label = 'TypeSafe result naming a prefixed revision'; Bundle = (& $newJevTypeSafeBundle -Result $jevTypeSafePrefixed) },
      [pscustomobject]@{ Label = 'TypeSafe result naming the OpenRouter endpoint'; Bundle = (& $newJevTypeSafeBundle -Result $jevTypeSafeWrongEndpoint) },
      [pscustomobject]@{ Label = 'unknown provider'; Bundle = (& $newJevTypeSafeBundle -Result $jevUnknownProvider) }
    )) {
    $rejected = $false
    try {
      [void](ConvertFrom-QaJevLiveBundleBytes `
        -ReceiptBytes $providerNegative.Bundle.Receipt -LogBytes $providerNegative.Bundle.Log `
        -ExpectedHead $fixtureHead -ExpectedTree $fixtureTree -ExpectedBranch 'fixture/main' `
        -ExpectedTrackedFilesSha256 ('44' * 32) -ExpectedTrackedFileCount 3 `
        -ExpectedValidationBytes 123 -ExpectedValidationSha256 ('ee' * 32))
    } catch { $rejected = $true }
    if (-not $rejected) { throw "The Jev live in-memory regression accepted $($providerNegative.Label)." }
  }
  $jevReceiptASha256 = [System.Convert]::ToHexString(
    [System.Security.Cryptography.SHA256]::HashData($jevReceiptBytes)
  ).ToLowerInvariant()
  [void](Assert-QaExpectedJevReceiptHash `
      -ActualSha256 $jevReceiptASha256 -ExpectedSha256 $jevReceiptASha256 `
      -Label 'The synthetic Jev receipt set A')
  $jevResultB = [ordered]@{}
  foreach ($entry in $jevResult.GetEnumerator()) { $jevResultB[$entry.Key] = $entry.Value }
  $jevResultB.choice = 'yes'
  $jevResultB.confidence = 0.91
  [byte[]]$jevLogBBytes = $script:Utf8NoBom.GetBytes(($jevResultB | ConvertTo-Json -Depth 6 -Compress) + "`n")
  $jevLogBSha256 = [System.Convert]::ToHexString(
    [System.Security.Cryptography.SHA256]::HashData($jevLogBBytes)
  ).ToLowerInvariant()
  $jevReceiptB = ($jevReceiptFixture | ConvertTo-Json -Depth 12 -Compress | ConvertFrom-Json -AsHashtable)
  $jevReceiptB.evidence.log.bytes = [long]$jevLogBBytes.Length
  $jevReceiptB.evidence.log.sha256 = $jevLogBSha256
  $jevReceiptB.evidence.validated = $jevResultB
  [byte[]]$jevReceiptBBytes = $script:Utf8NoBom.GetBytes(($jevReceiptB | ConvertTo-Json -Depth 12 -Compress) + "`n")
  try {
    $jevValidB = ConvertFrom-QaJevLiveBundleBytes `
      -ReceiptBytes $jevReceiptBBytes -LogBytes $jevLogBBytes `
      -ExpectedHead $fixtureHead -ExpectedTree $fixtureTree -ExpectedBranch 'fixture/main' `
      -ExpectedTrackedFilesSha256 ('44' * 32) -ExpectedTrackedFileCount 3 `
      -ExpectedValidationBytes 123 -ExpectedValidationSha256 ('ee' * 32)
    if ($jevValidB.Result.choice -cne 'yes') { throw 'The coherent Jev receipt set B did not validate independently.' }
    $jevReceiptBSha256 = [System.Convert]::ToHexString(
      [System.Security.Cryptography.SHA256]::HashData($jevReceiptBBytes)
    ).ToLowerInvariant()
    $jevBRejected = $false
    try {
      [void](Assert-QaExpectedJevReceiptHash `
          -ActualSha256 $jevReceiptBSha256 -ExpectedSha256 $jevReceiptASha256 `
          -Label 'The coherent synthetic Jev receipt set B')
    } catch { $jevBRejected = $true }
    if (-not $jevBRejected) { throw 'The Jev root-hash regression accepted coherent set B under set A hash.' }
  } finally {
    [System.Array]::Clear($jevLogBBytes, 0, $jevLogBBytes.Length)
    [System.Array]::Clear($jevReceiptBBytes, 0, $jevReceiptBBytes.Length)
  }

  $jevBuildFieldNames = @($jevBuildBody.Keys | Where-Object { $_ -cne 'contractSha256' })
  $newJevBuildFixture = {
    param(
      [System.Collections.IDictionary]$Overrides = ([ordered]@{}),
      [string[]]$Omit = @(),
      [switch]$AddExtra
    )
    $body = [ordered]@{}
    foreach ($name in $jevBuildFieldNames) {
      if ($Omit -ccontains $name) { continue }
      $body[$name] = if ($Overrides.Contains($name)) { $Overrides[$name] } else { $jevBuildBody[$name] }
    }
    $body['contractSha256'] = [System.Convert]::ToHexString(
      [System.Security.Cryptography.SHA256]::HashData(
        $script:Utf8NoBom.GetBytes(($body | ConvertTo-Json -Compress))
      )
    ).ToLowerInvariant()
    if ($Overrides.Contains('contractSha256')) { $body['contractSha256'] = $Overrides['contractSha256'] }
    if ($AddExtra) { $body['unexpectedField'] = 'rejected' }
    return $body
  }
  $newJevReceiptFixture = {
    param(
      [Parameter(Mandatory = $true)][System.Collections.IDictionary]$Build,
      [string]$Schema = 'codehangar/jev-live-smoke-receipt/4'
    )
    return [ordered]@{
      schema = $Schema
      source = $jevReceiptFixture.source
      validationReceipt = $jevReceiptFixture.validationReceipt
      artifacts = $jevReceiptFixture.artifacts
      build = $Build
      execution = $jevReceiptFixture.execution
      evidence = $jevReceiptFixture.evidence
    }
  }
  $convertJevReceiptFixtureToBytes = {
    param([Parameter(Mandatory = $true)][System.Collections.IDictionary]$Receipt)
    return $script:Utf8NoBom.GetBytes(($Receipt | ConvertTo-Json -Depth 12 -Compress) + "`n")
  }
  $missingBuildRoot = [ordered]@{
    schema = $jevReceiptFixture.schema
    source = $jevReceiptFixture.source
    validationReceipt = $jevReceiptFixture.validationReceipt
    artifacts = $jevReceiptFixture.artifacts
    execution = $jevReceiptFixture.execution
    evidence = $jevReceiptFixture.evidence
  }
  $extraRoot = & $newJevReceiptFixture -Build $jevBuildBody
  $extraRoot['unexpectedField'] = 'rejected'
  $contractDigestDrift = & $newJevBuildFixture
  $contractDigestDrift['contractSha256'] = ('00' * 32)
  $buildOrderDrift = [ordered]@{}
  $buildOrderDrift['sourceMode'] = $jevBuildBody.sourceMode
  $buildOrderDrift['schema'] = $jevBuildBody.schema
  foreach ($name in $jevBuildFieldNames | Select-Object -Skip 2) {
    $buildOrderDrift[$name] = $jevBuildBody[$name]
  }
  $buildOrderDrift['contractSha256'] = [System.Convert]::ToHexString(
    [System.Security.Cryptography.SHA256]::HashData(
      $script:Utf8NoBom.GetBytes(($buildOrderDrift | ConvertTo-Json -Compress))
    )
  ).ToLowerInvariant()
  $jevWrongExpectedHash = ($jevReceiptFixture | ConvertTo-Json -Depth 12 -Compress | ConvertFrom-Json -AsHashtable)
  $jevWrongExpectedHash.validationReceipt.expectedSha256 = ('00' * 32)
  $jevFalseValidationPrecheck = ($jevReceiptFixture | ConvertTo-Json -Depth 12 -Compress | ConvertFrom-Json -AsHashtable)
  $jevFalseValidationPrecheck.validationReceipt.expectedHashMatchedBeforeBuildAndNetwork = $false
  $jevFalseValidationLock = ($jevReceiptFixture | ConvertTo-Json -Depth 12 -Compress | ConvertFrom-Json -AsHashtable)
  $jevFalseValidationLock.validationReceipt.readLockHeldThroughReceiptPublication = $false
  foreach ($negative in @(
      [pscustomobject]@{ Label = 'stale source'; Receipt = $jevReceiptBytes; Log = $jevLogBytes; Head = ('ff' * 20); ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'log/result mismatch'; Receipt = $jevReceiptBytes; Log = $script:Utf8NoBom.GetBytes((($jevResult | ConvertTo-Json -Depth 6 -Compress).Replace('needs_user_review', 'yes')) + "`n"); Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'duplicate receipt property'; Receipt = $script:Utf8NoBom.GetBytes((($jevReceiptFixture | ConvertTo-Json -Depth 12 -Compress).Replace('{"schema":', '{"schema":"duplicate","schema":')) + "`n"); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'invalid resolved model'; Receipt = $jevReceiptBytes; Log = $script:Utf8NoBom.GetBytes((($jevResult | ConvertTo-Json -Depth 6 -Compress).Replace('typesafe/jev-1.13-20260917', '~typesafe/jev-latest')) + "`n"); Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'validation receipt drift'; Receipt = $jevReceiptBytes; Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('00' * 32) },
      [pscustomobject]@{ Label = 'validation expected hash drift'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt $jevWrongExpectedHash); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'validation hash precheck false'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt $jevFalseValidationPrecheck); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'validation read lock false'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt $jevFalseValidationLock); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'stale receipt schema /1'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt (& $newJevReceiptFixture -Build $jevBuildBody -Schema ('codehangar/jev-live-smoke-receipt/' + '1'))); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'stale receipt schema /3'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt (& $newJevReceiptFixture -Build $jevBuildBody -Schema ('codehangar/jev-live-smoke-receipt/' + '3'))); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'stale smoke output schema /1'; Receipt = $jevReceiptBytes; Log = $script:Utf8NoBom.GetBytes((($jevResult | ConvertTo-Json -Depth 6 -Compress).Replace('codehangar/jev-live-smoke/2', 'codehangar/jev-live-smoke/1')) + "`n"); Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'missing root build field'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt $missingBuildRoot); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'extra root field'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt $extraRoot); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'missing build field'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt (& $newJevReceiptFixture -Build (& $newJevBuildFixture -Omit @('cargoConfigState')))); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'extra build field'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt (& $newJevReceiptFixture -Build (& $newJevBuildFixture -AddExtra))); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'wrong build number type'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt (& $newJevReceiptFixture -Build (& $newJevBuildFixture -Overrides @{ generatedCargoConfigCount = '6' }))); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'noncanonical build field order'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt (& $newJevReceiptFixture -Build $buildOrderDrift)); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'uppercase build SHA-256'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt (& $newJevReceiptFixture -Build (& $newJevBuildFixture -Overrides @{ cargoConfigPolicySha256 = ('AB' * 32) }))); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'wrong source mode'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt (& $newJevReceiptFixture -Build (& $newJevBuildFixture -Overrides @{ sourceMode = 'working-tree' }))); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'wrong Cargo home mode'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt (& $newJevReceiptFixture -Build (& $newJevBuildFixture -Overrides @{ cargoHomeMode = 'ambient' }))); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'present ambient Cargo config'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt (& $newJevReceiptFixture -Build (& $newJevBuildFixture -Overrides @{ cargoConfigState = 'present' }))); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'wrong generated Cargo config count'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt (& $newJevReceiptFixture -Build (& $newJevBuildFixture -Overrides @{ generatedCargoConfigCount = [long]5 }))); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'source snapshot digest drift'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt (& $newJevReceiptFixture -Build (& $newJevBuildFixture -Overrides @{ sourceSnapshotSha256 = ('ff' * 32) }))); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'source file count drift'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt (& $newJevReceiptFixture -Build (& $newJevBuildFixture -Overrides @{ sourceFileCount = [long]2 }))); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'Cargo input lock count drift'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt (& $newJevReceiptFixture -Build (& $newJevBuildFixture -Overrides @{ cargoInputReadLockCount = [long]4 }))); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'toolchain lock count drift'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt (& $newJevReceiptFixture -Build (& $newJevBuildFixture -Overrides @{ toolchainReadLockCount = [long]6 }))); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'Cargo tool digest drift'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt (& $newJevReceiptFixture -Build (& $newJevBuildFixture -Overrides @{ cargoSha256 = ('aa' * 32) }))); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'rustc tool digest drift'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt (& $newJevReceiptFixture -Build (& $newJevBuildFixture -Overrides @{ rustcSha256 = ('bb' * 32) }))); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'false isolated-build assertion'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt (& $newJevReceiptFixture -Build (& $newJevBuildFixture -Overrides @{ sourceVerifiedAfterBuild = $false }))); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) },
      [pscustomobject]@{ Label = 'build contract digest drift'; Receipt = (& $convertJevReceiptFixtureToBytes -Receipt (& $newJevReceiptFixture -Build $contractDigestDrift)); Log = $jevLogBytes; Head = $fixtureHead; ValidationSha = ('ee' * 32) }
    )) {
    $rejected = $false
    try {
      [void](ConvertFrom-QaJevLiveBundleBytes `
        -ReceiptBytes $negative.Receipt `
        -LogBytes $negative.Log `
        -ExpectedHead $negative.Head `
        -ExpectedTree $fixtureTree `
        -ExpectedBranch 'fixture/main' `
        -ExpectedTrackedFilesSha256 ('44' * 32) `
        -ExpectedTrackedFileCount 3 `
        -ExpectedValidationBytes 123 `
        -ExpectedValidationSha256 $negative.ValidationSha)
    } catch {
      $rejected = $true
    }
    if (-not $rejected) { throw "The Jev live in-memory regression accepted $($negative.Label)." }
  }

  Write-Output "PASS: $($required.Count + 14) structural checks plus validation, Jev evidence, separate stream bounds, inherited-pipe tree kill, exact failure and no-partial-log regressions; no Git, npm, Cargo, Tauri or live-provider command ran."
}

if ($SelfTest) {
  $unexpected = @($PSBoundParameters.Keys | Where-Object { $_ -ne 'SelfTest' })
  if ($unexpected.Count -ne 0) {
    throw '-SelfTest cannot be combined with build parameters.'
  }
  Invoke-QaPairStructuralSelfTest
  return
}

. (Join-Path $PSScriptRoot 'packaging-common.ps1')

function Assert-QaLabel {
  param([Parameter(Mandatory = $true)][string]$Value)
  if ($Value -cnotmatch '^[a-z0-9](?:[a-z0-9.-]{0,62}[a-z0-9])?$' -or
      $Value.Contains('..') -or
      $Value -match '^(?i:con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)') {
    throw "-Label must be 1-64 lowercase letters, digits, dots or hyphens and must not contain '..': '$Value'"
  }
}

function Assert-QaIdentifier {
  param(
    [Parameter(Mandatory = $true)][string]$Value,
    [Parameter(Mandatory = $true)][string]$ParameterName
  )
  if ($Value.Length -gt 128 -or
      $Value -cnotmatch '^local\.codehangar\.qa-[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?$' -or
      $Value.Contains('..')) {
    throw "$ParameterName must use the isolated local.codehangar.qa-* namespace."
  }
}

function Get-QaRelativePath {
  param(
    [Parameter(Mandatory = $true)][string]$Base,
    [Parameter(Mandatory = $true)][string]$Path
  )
  return [System.IO.Path]::GetRelativePath(
    [System.IO.Path]::GetFullPath($Base),
    [System.IO.Path]::GetFullPath($Path)
  ).Replace('\', '/')
}

function Assert-QaNoAlternateDataStreams {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $streams = @(Get-CodeHangarReleasePathStreams -Path $Path -Label $Label)
  $namedStreams = @($streams | Where-Object { $_.Stream -cne ':$DATA' })
  if ($namedStreams.Count -ne 0) {
    throw "$Label has an unexpected alternate data stream: $($namedStreams.Stream -join ', ')."
  }
}

function Write-QaNewText {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Text
  )
  Write-QaNewBytes -Path $Path -Bytes $script:Utf8NoBom.GetBytes($Text)
}

function Write-QaNewBytes {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][byte[]]$Bytes
  )
  $fullPath = [System.IO.Path]::GetFullPath($Path)
  $parent = [System.IO.Path]::GetDirectoryName($fullPath)
  Assert-FixedLocalPathChain -Path $parent -Label 'The QA output parent directory' -RequireExisting
  $expectedSha256 = [System.Convert]::ToHexString(
    [System.Security.Cryptography.SHA256]::HashData($Bytes)
  ).ToLowerInvariant()
  $stream = $null
  try {
    $stream = [System.IO.FileStream]::new(
      $fullPath,
      [System.IO.FileMode]::CreateNew,
      [System.IO.FileAccess]::Write,
      [System.IO.FileShare]::None
    )
    $stream.Write($Bytes, 0, $Bytes.Length)
    $stream.Flush($true)
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
  }
  $written = Get-QaStableFileEvidence -Path $fullPath -Label 'The new QA output file'
  if ($written.Length -ne $Bytes.Length -or $written.Sha256 -cne $expectedSha256) {
    throw "A newly written QA output did not retain its exact bytes: $fullPath"
  }
}

function Write-QaNewJson {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)]$Value,
    [int]$Depth = 12
  )
  Write-QaNewText -Path $Path -Text (($Value | ConvertTo-Json -Depth $Depth) + "`n")
}

function Initialize-QaNativeDirectoryApi {
  if ($null -ne ('CodeHangarQaNativeDirectory' -as [type])) { return }
  Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class CodeHangarQaNativeDirectory
{
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool CreateDirectoryW(string path, IntPtr securityAttributes);
}
'@
}

function New-QaOutputDirectory {
  param([Parameter(Mandatory = $true)][string]$Path)
  $fullPath = [System.IO.Path]::GetFullPath($Path)
  $parent = [System.IO.Path]::GetDirectoryName($fullPath)
  Assert-FixedLocalPathChain -Path $parent -Label 'The QA output parent directory' -RequireExisting
  Initialize-QaNativeDirectoryApi
  if (-not [CodeHangarQaNativeDirectory]::CreateDirectoryW($fullPath, [IntPtr]::Zero)) {
    $errorCode = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
    throw [System.ComponentModel.Win32Exception]::new(
      $errorCode,
      "The QA output directory could not be created exclusively; no existing path will be reused: $fullPath"
    )
  }
  Assert-FixedLocalPathChain -Path $fullPath -Label 'The QA output directory' -RequireExisting
  $item = Get-Item -LiteralPath $fullPath -Force
  if (-not $item.PSIsContainer -or
      (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "The new QA output must be a plain local directory: $fullPath"
  }
  return $fullPath
}

function Get-QaStableFileEvidence {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$IncludeBytes,
    [long]$MaximumBytes = 0
  )
  $fullPath = [System.IO.Path]::GetFullPath($Path)
  Assert-FixedLocalPathChain -Path $fullPath -Label $Label -RequireExisting
  Assert-QaNoAlternateDataStreams -Path $fullPath -Label $Label
  $item = Get-Item -LiteralPath $fullPath -Force
  if ($item.PSIsContainer -or (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "$Label must be a regular, non-reparse file: $fullPath"
  }
  $stream = $null
  try {
    $stream = [System.IO.FileStream]::new(
      $fullPath,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    $length = $stream.Length
    if ($MaximumBytes -gt 0 -and $length -gt $MaximumBytes) {
      throw "$Label exceeds the maximum accepted size of $MaximumBytes bytes."
    }
    if ($length -gt [int]::MaxValue -and $IncludeBytes) {
      throw "$Label is too large to read into a stable byte buffer."
    }
    [byte[]]$bytes = $null
    if ($IncludeBytes) {
      $bytes = [byte[]]::new([int]$length)
      $offset = 0
      while ($offset -lt $bytes.Length) {
        $read = $stream.Read($bytes, $offset, $bytes.Length - $offset)
        if ($read -eq 0) { throw "$Label ended while it was read." }
        $offset += $read
      }
      $sha256 = [System.Convert]::ToHexString(
        [System.Security.Cryptography.SHA256]::HashData($bytes)
      ).ToLowerInvariant()
    } else {
      $sha256 = (Get-LockedStreamSha256 -Stream $stream).ToLowerInvariant()
    }
    if ($stream.Length -ne $length) { throw "$Label changed while it was read." }
    return [pscustomobject]@{
      Path = $fullPath
      Length = [long]$length
      Sha256 = $sha256
      Bytes = $bytes
    }
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
  }
}

function Copy-QaNewFile {
  [CmdletBinding(DefaultParameterSetName = 'Path')]
  param(
    [Parameter(Mandatory = $true, ParameterSetName = 'Path')][string]$SourcePath,
    [Parameter(Mandatory = $true, ParameterSetName = 'Custody')]$SourceCustody,
    [Parameter(Mandatory = $true, ParameterSetName = 'Custody')][string]$CustodyName,
    [Parameter(Mandatory = $true)][string]$DestinationPath,
    [Parameter(Mandatory = $true)][string]$Label,
    [Parameter(Mandatory = $true, ParameterSetName = 'Path')][string]$ExpectedSha256,
    [switch]$RequirePe
  )

  if ($PSCmdlet.ParameterSetName -ceq 'Custody') {
    return Set-ExactReleaseArtifactFromCustody `
      -Custody $SourceCustody `
      -Name $CustodyName `
      -DestinationPath $DestinationPath `
      -Label $Label `
      -RequirePe:$RequirePe
  }
  if ($ExpectedSha256 -cnotmatch '^[0-9a-f]{64}$') { throw "$Label expected SHA-256 is invalid." }
  $sourceFull = Assert-RegularReleaseFile -Path $SourcePath -Label "$Label source" -RequirePe:$RequirePe
  $destinationFull = [System.IO.Path]::GetFullPath($DestinationPath)
  $destinationParent = [System.IO.Path]::GetDirectoryName($destinationFull)
  Assert-FixedLocalPathChain -Path $destinationParent -Label "$Label destination directory" -RequireExisting
  $source = $null
  $destination = $null
  try {
    $source = [System.IO.FileStream]::new(
      $sourceFull,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    $sourceSha256 = (Get-LockedStreamSha256 -Stream $source).ToLowerInvariant()
    if ($sourceSha256 -cne $ExpectedSha256) { throw "$Label source SHA-256 changed before copying." }
    $source.Position = 0
    $destination = [System.IO.FileStream]::new(
      $destinationFull,
      [System.IO.FileMode]::CreateNew,
      [System.IO.FileAccess]::Write,
      [System.IO.FileShare]::None
    )
    $source.CopyTo($destination, 1048576)
    $destination.Flush($true)
  } finally {
    if ($null -ne $destination) { $destination.Dispose() }
    if ($null -ne $source) { $source.Dispose() }
  }
  $copied = Get-QaStableFileEvidence -Path $destinationFull -Label $Label
  if ($copied.Sha256 -cne $ExpectedSha256) { throw "$Label destination changed bytes after copying." }
  if ($RequirePe) { [void](Assert-RegularReleaseFile -Path $destinationFull -Label $Label -RequirePe) }
  return $copied
}

function Get-QaDirectoryInventory {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $fullRoot = [System.IO.Path]::GetFullPath($Path)
  Assert-FixedLocalPathChain -Path $fullRoot -Label $Label -RequireExisting
  Assert-QaNoAlternateDataStreams -Path $fullRoot -Label $Label
  $rootItem = Get-Item -LiteralPath $fullRoot -Force
  if (-not $rootItem.PSIsContainer -or
      (($rootItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "$Label must be a regular, non-reparse directory: $fullRoot"
  }

  $pending = [System.Collections.Generic.Stack[string]]::new()
  $pending.Push($fullRoot)
  $directoryPaths = [System.Collections.Generic.List[string]]::new()
  $fileRecords = [System.Collections.Generic.List[object]]::new()
  while ($pending.Count -ne 0) {
    $directory = $pending.Pop()
    foreach ($child in @(Get-ChildItem -LiteralPath $directory -Force)) {
      Assert-QaNoAlternateDataStreams -Path $child.FullName -Label "$Label entry '$($child.FullName)'"
      if (($child.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw "$Label contains a reparse point: $($child.FullName)"
      }
      $relativePath = Get-QaRelativePath -Base $fullRoot -Path $child.FullName
      if ($relativePath -eq '..' -or $relativePath.StartsWith('../', [System.StringComparison]::Ordinal)) {
        throw "$Label contains an entry outside its root: $($child.FullName)"
      }
      if ($child.PSIsContainer) {
        $directoryPaths.Add($relativePath)
        $pending.Push($child.FullName)
      } else {
        $fileEvidence = Get-QaStableFileEvidence -Path $child.FullName -Label "$Label file '$relativePath'"
        $fileRecords.Add([pscustomobject][ordered]@{
            path = $relativePath
            bytes = $fileEvidence.Length
            sha256 = $fileEvidence.Sha256
          })
      }
    }
  }

  $directories = @($directoryPaths | Sort-Object -CaseSensitive)
  $files = @($fileRecords | Sort-Object -Property path -CaseSensitive)
  [long]$totalBytes = 0
  foreach ($file in $files) { $totalBytes += [long]$file.bytes }
  $digestInput = [ordered]@{
    directories = $directories
    files = $files
  } | ConvertTo-Json -Depth 5 -Compress
  $inventorySha256 = [System.Convert]::ToHexString(
    [System.Security.Cryptography.SHA256]::HashData($script:Utf8NoBom.GetBytes($digestInput))
  ).ToLowerInvariant()

  return [pscustomobject]@{
    Path = $fullRoot
    DirectoryCount = $directories.Count
    Directories = $directories
    FileCount = $files.Count
    TotalBytes = $totalBytes
    InventorySha256 = $inventorySha256
    Files = $files
  }
}

function New-QaSyntheticTestProject {
  param([Parameter(Mandatory = $true)][string]$Path)
  $fullRoot = [System.IO.Path]::GetFullPath($Path)
  [void](New-QaOutputDirectory -Path $fullRoot)
  [void](New-QaOutputDirectory -Path (Join-Path $fullRoot '.cache'))
  [void](New-QaOutputDirectory -Path (Join-Path $fullRoot 'dist'))

  $files = [ordered]@{
    'README.md' = (@(
        '# Code Hangar QA synthetic project',
        '',
        'This folder is a deterministic fixture generated with the QA executable pair.',
        'It exists only for the owner quick test and contains no real user data, credentials or secrets.',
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
        '- Reject the queued request. Do not approve, execute, move, back up, restore or delete anything during the owner quick test.'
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
  foreach ($relativePath in $files.Keys) {
    Write-QaNewText -Path (Join-Path $fullRoot $relativePath) -Text $files[$relativePath]
  }
  return Get-QaDirectoryInventory -Path $fullRoot -Label 'The synthetic QA test project'
}

function Assert-QaUniqueJsonProperties {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ($Element.ValueKind -eq [System.Text.Json.JsonValueKind]::Object) {
    $seen = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    foreach ($property in $Element.EnumerateObject()) {
      if (-not $seen.Add($property.Name)) { throw "$Label contains duplicate JSON property '$($property.Name)'." }
      Assert-QaUniqueJsonProperties -Element $property.Value -Label "$Label.$($property.Name)"
    }
  } elseif ($Element.ValueKind -eq [System.Text.Json.JsonValueKind]::Array) {
    $index = 0
    foreach ($child in $Element.EnumerateArray()) {
      Assert-QaUniqueJsonProperties -Element $child -Label "$Label[$index]"
      $index += 1
    }
  }
}

function Assert-QaJsonPropertySet {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
    [Parameter(Mandatory = $true)][string[]]$Expected,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ($Element.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) { throw "$Label must be a JSON object." }
  $actual = @($Element.EnumerateObject() | ForEach-Object { $_.Name })
  [System.Array]::Sort($actual, [System.StringComparer]::Ordinal)
  $wanted = @($Expected)
  [System.Array]::Sort($wanted, [System.StringComparer]::Ordinal)
  if (($actual -join "`n") -cne ($wanted -join "`n")) {
    throw "$Label must contain exactly: $($wanted -join ', ')."
  }
}

function ConvertFrom-QaJevLiveBundleBytes {
  param(
    [Parameter(Mandatory = $true)][byte[]]$ReceiptBytes,
    [Parameter(Mandatory = $true)][byte[]]$LogBytes,
    [Parameter(Mandatory = $true)][string]$ExpectedHead,
    [Parameter(Mandatory = $true)][string]$ExpectedTree,
    [Parameter(Mandatory = $true)][string]$ExpectedBranch,
    [Parameter(Mandatory = $true)][string]$ExpectedTrackedFilesSha256,
    [Parameter(Mandatory = $true)][long]$ExpectedTrackedFileCount,
    [Parameter(Mandatory = $true)][long]$ExpectedValidationBytes,
    [Parameter(Mandatory = $true)][string]$ExpectedValidationSha256
  )

  if ($ReceiptBytes.Length -lt 2 -or $ReceiptBytes.Length -gt 64KB) {
    throw 'The Jev live receipt must be 2 bytes through 64 KiB.'
  }
  if ($LogBytes.Length -lt 2 -or $LogBytes.Length -gt 16KB) {
    throw 'The Jev live smoke log must be 2 bytes through 16 KiB.'
  }
  foreach ($hash in @($ExpectedTrackedFilesSha256, $ExpectedValidationSha256)) {
    if ($hash -cnotmatch '^[0-9a-f]{64}$') { throw 'A Jev live expected SHA-256 is invalid.' }
  }
  if ($ExpectedHead -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
      $ExpectedTree -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
      $ExpectedTrackedFileCount -le 0 -or $ExpectedValidationBytes -le 0) {
    throw 'The Jev live expected source or validation binding is invalid.'
  }

  $normalizeResult = {
    param(
      [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
      [Parameter(Mandatory = $true)][string]$Label
    )
    Assert-QaJsonPropertySet -Element $Element -Expected @(
      'schema', 'provider', 'endpoint', 'requestedModel', 'resolvedModel', 'choice', 'confidence',
      'elapsedMs', 'synthetic', 'explicitSend', 'mutationCapability', 'mutationAttempted',
      'evidenceFingerprint'
    ) -Label $Label
    $schema = $Element.GetProperty('schema')
    $provider = $Element.GetProperty('provider')
    $endpoint = $Element.GetProperty('endpoint')
    $requestedModel = $Element.GetProperty('requestedModel')
    $resolvedModel = $Element.GetProperty('resolvedModel')
    $choice = $Element.GetProperty('choice')
    $fingerprint = $Element.GetProperty('evidenceFingerprint')
    foreach ($property in @($schema, $provider, $endpoint, $requestedModel, $resolvedModel, $choice, $fingerprint)) {
      if ($property.ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
        throw "$Label contains a non-string identity or result field."
      }
    }
    $providerProfile = Get-QaJevLiveProvider -Name $provider.GetString()
    if ($schema.GetString() -cne 'codehangar/jev-live-smoke/2' -or
        $endpoint.GetString() -cne $providerProfile.Endpoint -or
        $requestedModel.GetString() -cne $providerProfile.RequestedModel -or
        $resolvedModel.GetString() -cnotmatch $providerProfile.ResolvedModelPattern -or
        $choice.GetString() -cnotin @('yes', 'no', 'needs_user_review') -or
        $fingerprint.GetString() -cnotmatch '^[0-9a-f]{64}$') {
      throw "$Label does not contain the exact validated Jev production result contract."
    }
    [double]$confidence = [double]::NaN
    [long]$elapsedMs = 0
    if (-not $Element.GetProperty('confidence').TryGetDouble([ref]$confidence) -or
        [double]::IsNaN($confidence) -or [double]::IsInfinity($confidence) -or
        $confidence -lt 0.0 -or $confidence -gt 1.0 -or
        -not $Element.GetProperty('elapsedMs').TryGetInt64([ref]$elapsedMs) -or $elapsedMs -le 0) {
      throw "$Label contains invalid confidence or elapsed time."
    }
    if ($Element.GetProperty('synthetic').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        $Element.GetProperty('explicitSend').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        $Element.GetProperty('mutationCapability').ValueKind -ne [System.Text.Json.JsonValueKind]::False -or
        $Element.GetProperty('mutationAttempted').ValueKind -ne [System.Text.Json.JsonValueKind]::False) {
      throw "$Label does not preserve the synthetic, explicit-send and no-mutation contract."
    }
    return [pscustomobject][ordered]@{
      schema = $schema.GetString()
      provider = $provider.GetString()
      endpoint = $endpoint.GetString()
      requestedModel = $requestedModel.GetString()
      resolvedModel = $resolvedModel.GetString()
      choice = $choice.GetString()
      confidence = $confidence
      elapsedMs = $elapsedMs
      synthetic = $true
      explicitSend = $true
      mutationCapability = $false
      mutationAttempted = $false
      evidenceFingerprint = $fingerprint.GetString()
    }
  }

  $logText = ConvertFrom-QaStrictUtf8Bytes -Bytes $LogBytes -Label 'The Jev live smoke log'
  if (-not $logText.EndsWith("`n", [System.StringComparison]::Ordinal) -or
      $logText.EndsWith("`n`n", [System.StringComparison]::Ordinal) -or
      $logText.IndexOf("`r", [System.StringComparison]::Ordinal) -ge 0) {
    throw 'The Jev live smoke log must be one compact JSON object followed by one LF.'
  }
  $logJson = $logText.Substring(0, $logText.Length - 1)
  if ($logJson.IndexOfAny([char[]]@(' ', "`t", "`n", "`r")) -ge 0) {
    throw 'The Jev live smoke log must be compact JSON without whitespace.'
  }

  $receiptText = ConvertFrom-QaStrictUtf8Bytes -Bytes $ReceiptBytes -Label 'The Jev live receipt'
  if (-not $receiptText.EndsWith("`n", [System.StringComparison]::Ordinal) -or
      $receiptText.EndsWith("`n`n", [System.StringComparison]::Ordinal) -or
      $receiptText.IndexOf("`r", [System.StringComparison]::Ordinal) -ge 0) {
    throw 'The Jev live receipt must be one compact JSON object followed by one LF.'
  }
  $receiptJson = $receiptText.Substring(0, $receiptText.Length - 1)

  $logDocument = $null
  $receiptDocument = $null
  try {
    $logDocument = [System.Text.Json.JsonDocument]::Parse($logJson)
    $receiptDocument = [System.Text.Json.JsonDocument]::Parse($receiptJson)
    Assert-QaUniqueJsonProperties -Element $logDocument.RootElement -Label 'The Jev live smoke log'
    Assert-QaUniqueJsonProperties -Element $receiptDocument.RootElement -Label 'The Jev live receipt'
    $logResult = & $normalizeResult -Element $logDocument.RootElement -Label 'The Jev live smoke log'

    $root = $receiptDocument.RootElement
    $expectedRootNames = @(
      'schema', 'source', 'validationReceipt', 'artifacts', 'build', 'execution', 'evidence'
    )
    Assert-QaJsonPropertySet -Element $root -Expected $expectedRootNames -Label 'The Jev live receipt'
    $actualRootNames = @($root.EnumerateObject() | ForEach-Object { $_.Name })
    if (($actualRootNames -join "`n") -cne ($expectedRootNames -join "`n")) {
      throw 'The Jev live receipt fields are not in canonical producer order.'
    }
    if ($root.GetProperty('schema').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $root.GetProperty('schema').GetString() -cne 'codehangar/jev-live-smoke-receipt/4') {
      throw 'The Jev live receipt is not current schema /4; older receipts are refused.'
    }
    $logProvider = Get-QaJevLiveProvider -Name ([string]$logResult.provider)

    $source = $root.GetProperty('source')
    Assert-QaJsonPropertySet -Element $source -Expected @(
      'head', 'tree', 'branch', 'trackedFilesSha256', 'trackedFileCount', 'readLockCount',
      'readLocksHeldThroughout'
    ) -Label 'The Jev live receipt source'
    $sourceHead = $source.GetProperty('head')
    $sourceTree = $source.GetProperty('tree')
    $sourceBranch = $source.GetProperty('branch')
    $trackedFilesSha256 = $source.GetProperty('trackedFilesSha256')
    $trackedFileCount = $source.GetProperty('trackedFileCount')
    $sourceReadLockCount = $source.GetProperty('readLockCount')
    [long]$trackedCount = 0
    [long]$readLockCount = 0
    if ($sourceHead.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $sourceTree.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $sourceBranch.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $trackedFilesSha256.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $trackedFileCount.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        $sourceReadLockCount.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        $sourceHead.GetString() -cne $ExpectedHead -or
        $sourceTree.GetString() -cne $ExpectedTree -or
        $sourceBranch.GetString() -cne $ExpectedBranch -or
        $trackedFilesSha256.GetString() -cne $ExpectedTrackedFilesSha256 -or
        $trackedFilesSha256.GetString() -cnotmatch '^[0-9a-f]{64}$' -or
        -not $trackedFileCount.TryGetInt64([ref]$trackedCount) -or
        -not $sourceReadLockCount.TryGetInt64([ref]$readLockCount) -or
        $trackedCount -ne $ExpectedTrackedFileCount -or $readLockCount -ne $ExpectedTrackedFileCount -or
        $source.GetProperty('readLocksHeldThroughout').ValueKind -ne [System.Text.Json.JsonValueKind]::True) {
      throw 'The Jev live receipt does not bind the exact current locked source.'
    }

    $validation = $root.GetProperty('validationReceipt')
    Assert-QaJsonPropertySet -Element $validation -Expected @(
      'path', 'bytes', 'sha256', 'schema', 'expectedSha256',
      'expectedHashMatchedBeforeBuildAndNetwork', 'readLockHeldThroughReceiptPublication'
    ) -Label 'The Jev live validation receipt binding'
    $validationPath = $validation.GetProperty('path')
    $validationByteCount = $validation.GetProperty('bytes')
    $validationSha256 = $validation.GetProperty('sha256')
    $validationSchema = $validation.GetProperty('schema')
    $validationExpectedSha256 = $validation.GetProperty('expectedSha256')
    [long]$validationBytes = 0
    if ($validationPath.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $validationByteCount.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        $validationSha256.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $validationSchema.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $validationExpectedSha256.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $validationPath.GetString() -cne 'validation-receipt.json' -or
        -not $validationByteCount.TryGetInt64([ref]$validationBytes) -or
        $validationBytes -ne $ExpectedValidationBytes -or
        $validationSha256.GetString() -cne $ExpectedValidationSha256 -or
        $validationSha256.GetString() -cnotmatch '^[0-9a-f]{64}$' -or
        $validationExpectedSha256.GetString() -cne $ExpectedValidationSha256 -or
        $validationSchema.GetString() -cne 'codehangar/qa-validation-receipt/3' -or
        $validation.GetProperty('expectedHashMatchedBeforeBuildAndNetwork').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        $validation.GetProperty('readLockHeldThroughReceiptPublication').ValueKind -ne [System.Text.Json.JsonValueKind]::True) {
      throw 'The Jev live receipt does not bind, precheck and continuously hold the exact current QA validation receipt.'
    }

    $artifacts = $root.GetProperty('artifacts')
    Assert-QaJsonPropertySet -Element $artifacts -Expected @('script', 'example', 'executable', 'tools') -Label 'The Jev live receipt artifacts'
    foreach ($spec in @(
        [pscustomobject]@{ Element = $artifacts.GetProperty('script'); Path = 'scripts/run-jev-live-smoke.ps1'; Label = 'runner' },
        [pscustomobject]@{ Element = $artifacts.GetProperty('example'); Path = "crates/hangar-ai/examples/$($logProvider.Example).rs"; Label = 'example' },
        [pscustomobject]@{ Element = $artifacts.GetProperty('executable'); Path = "target/debug/examples/$($logProvider.Example).exe"; Label = 'executable' }
      )) {
      Assert-QaJsonPropertySet -Element $spec.Element -Expected @('path', 'bytes', 'sha256') -Label "The Jev live $($spec.Label) artifact"
      [long]$artifactBytes = 0
      $artifactPath = $spec.Element.GetProperty('path')
      $artifactByteCount = $spec.Element.GetProperty('bytes')
      $artifactSha256 = $spec.Element.GetProperty('sha256')
      if ($artifactPath.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
          $artifactByteCount.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
          $artifactSha256.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
          $artifactPath.GetString() -cne $spec.Path -or
          -not $artifactByteCount.TryGetInt64([ref]$artifactBytes) -or $artifactBytes -le 0 -or
          $artifactSha256.GetString() -cnotmatch '^[0-9a-f]{64}$') {
        throw "The Jev live $($spec.Label) artifact record is invalid."
      }
    }
    $tools = $artifacts.GetProperty('tools')
    Assert-QaJsonPropertySet -Element $tools -Expected @('pwsh', 'git', 'cargo', 'rustc') -Label 'The Jev live receipt tools'
    foreach ($toolName in @('pwsh', 'git', 'cargo', 'rustc')) {
      $tool = $tools.GetProperty($toolName)
      Assert-QaJsonPropertySet -Element $tool -Expected @('name', 'bytes', 'sha256') -Label "The Jev live $toolName tool"
      [long]$toolBytes = 0
      $expectedToolName = if ($toolName -ceq 'pwsh') { 'pwsh' } else { "$toolName.exe" }
      $toolIdentity = $tool.GetProperty('name')
      $toolByteCount = $tool.GetProperty('bytes')
      $toolSha256 = $tool.GetProperty('sha256')
      if ($toolIdentity.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
          $toolByteCount.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
          $toolSha256.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
          $toolIdentity.GetString() -cne $expectedToolName -or
          -not $toolByteCount.TryGetInt64([ref]$toolBytes) -or $toolBytes -le 0 -or
          $toolSha256.GetString() -cnotmatch '^[0-9a-f]{64}$') {
        throw "The Jev live $toolName tool record is invalid."
      }
    }

    $build = $root.GetProperty('build')
    $expectedBuildNames = @(
      'schema',
      'sourceMode',
      'sourceSnapshotSha256',
      'sourceFileCount',
      'cargoHomeMode',
      'cargoConfigState',
      'cargoConfigSearchSha256',
      'cargoConfigSearchCount',
      'cargoConfigPolicySha256',
      'generatedCargoConfigCount',
      'bootstrapCargoSha256',
      'bootstrapRustcSha256',
      'cargoSha256',
      'cargoVersionSha256',
      'rustcSha256',
      'rustcVersionSha256',
      'sourceCargoHomePathSha256',
      'rustupHomePathSha256',
      'rustupSysrootPathSha256',
      'cargoRegistryCachePathSha256',
      'cargoRegistryIndexPathSha256',
      'cargoInputFileSetSha256',
      'cargoInputFileCount',
      'cargoInputReadLockCount',
      'toolchainFileSetSha256',
      'toolchainFileCount',
      'toolchainReadLockCount',
      'exactSysrootTools',
      'cargoInputsLocked',
      'cargoInputsCopiedToIsolatedHome',
      'toolchainFilesLocked',
      'isolatedTarget',
      'cargoConfigsLocked',
      'sourceVerifiedAfterBuild',
      'contractSha256'
    )
    Assert-QaJsonPropertySet -Element $build -Expected $expectedBuildNames -Label 'The Jev live isolated build contract'
    $actualBuildNames = @($build.EnumerateObject() | ForEach-Object { $_.Name })
    if (($actualBuildNames -join "`n") -cne ($expectedBuildNames -join "`n")) {
      throw 'The Jev live isolated build contract fields are not in canonical producer order.'
    }

    $buildStringNames = @(
      'schema',
      'sourceMode',
      'sourceSnapshotSha256',
      'cargoHomeMode',
      'cargoConfigState',
      'cargoConfigSearchSha256',
      'cargoConfigPolicySha256',
      'bootstrapCargoSha256',
      'bootstrapRustcSha256',
      'cargoSha256',
      'cargoVersionSha256',
      'rustcSha256',
      'rustcVersionSha256',
      'sourceCargoHomePathSha256',
      'rustupHomePathSha256',
      'rustupSysrootPathSha256',
      'cargoRegistryCachePathSha256',
      'cargoRegistryIndexPathSha256',
      'cargoInputFileSetSha256',
      'toolchainFileSetSha256',
      'contractSha256'
    )
    foreach ($name in $buildStringNames) {
      if ($build.GetProperty($name).ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
        throw "The Jev live isolated build contract field $name must be a string."
      }
    }
    $buildHashNames = @($buildStringNames | Where-Object { $_.EndsWith('Sha256', [System.StringComparison]::Ordinal) })
    foreach ($name in $buildHashNames) {
      if ($build.GetProperty($name).GetString() -cnotmatch '^[0-9a-f]{64}$') {
        throw "The Jev live isolated build contract field $name must be one lowercase SHA-256."
      }
    }

    $buildNumberNames = @(
      'sourceFileCount',
      'cargoConfigSearchCount',
      'generatedCargoConfigCount',
      'cargoInputFileCount',
      'cargoInputReadLockCount',
      'toolchainFileCount',
      'toolchainReadLockCount'
    )
    $buildNumbers = [ordered]@{}
    foreach ($name in $buildNumberNames) {
      $number = $build.GetProperty($name)
      [long]$value = 0
      if ($number.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
          -not $number.TryGetInt64([ref]$value)) {
        throw "The Jev live isolated build contract field $name must be an Int64 JSON number."
      }
      $buildNumbers[$name] = $value
    }

    $buildBooleanNames = @(
      'exactSysrootTools',
      'cargoInputsLocked',
      'cargoInputsCopiedToIsolatedHome',
      'toolchainFilesLocked',
      'isolatedTarget',
      'cargoConfigsLocked',
      'sourceVerifiedAfterBuild'
    )
    foreach ($name in $buildBooleanNames) {
      if ($build.GetProperty($name).ValueKind -ne [System.Text.Json.JsonValueKind]::True) {
        throw "The Jev live isolated build contract field $name must be true."
      }
    }

    if ($build.GetProperty('schema').GetString() -cne 'codehangar/jev-isolated-build/1' -or
        $build.GetProperty('sourceMode').GetString() -cne 'tracked-snapshot-copy' -or
        $build.GetProperty('cargoHomeMode').GetString() -cne 'isolated-config-home' -or
        $build.GetProperty('cargoConfigState').GetString() -cne 'absent' -or
        $build.GetProperty('sourceSnapshotSha256').GetString() -cne $trackedFilesSha256.GetString() -or
        [long]$buildNumbers.sourceFileCount -ne $trackedCount -or
        [long]$buildNumbers.cargoConfigSearchCount -le 0 -or
        [long]$buildNumbers.generatedCargoConfigCount -ne 6 -or
        [long]$buildNumbers.cargoInputFileCount -le 0 -or
        [long]$buildNumbers.cargoInputFileCount -ne [long]$buildNumbers.cargoInputReadLockCount -or
        [long]$buildNumbers.toolchainFileCount -le 0 -or
        [long]$buildNumbers.toolchainFileCount -ne [long]$buildNumbers.toolchainReadLockCount -or
        $build.GetProperty('cargoSha256').GetString() -cne $tools.GetProperty('cargo').GetProperty('sha256').GetString() -or
        $build.GetProperty('rustcSha256').GetString() -cne $tools.GetProperty('rustc').GetProperty('sha256').GetString()) {
      throw 'The Jev live isolated build contract is inconsistent with the current source or artifact bindings.'
    }

    $contractBody = [ordered]@{}
    foreach ($name in $expectedBuildNames[0..33]) {
      if ($name -cin $buildStringNames) {
        $contractBody[$name] = $build.GetProperty($name).GetString()
      } elseif ($name -cin $buildNumberNames) {
        $contractBody[$name] = [long]$buildNumbers[$name]
      } elseif ($name -cin $buildBooleanNames) {
        $contractBody[$name] = $true
      } else {
        throw "The Jev live isolated build contract field $name has no canonical serializer."
      }
    }
    $contractJson = $contractBody | ConvertTo-Json -Compress
    $calculatedContractSha256 = [System.Convert]::ToHexString(
      [System.Security.Cryptography.SHA256]::HashData($script:Utf8NoBom.GetBytes($contractJson))
    ).ToLowerInvariant()
    if ($build.GetProperty('contractSha256').GetString() -cne $calculatedContractSha256) {
      throw 'The Jev live isolated build contract digest does not match its first 34 ordered fields.'
    }

    $execution = $root.GetProperty('execution')
    Assert-QaJsonPropertySet -Element $execution -Expected @(
      'offlineBuild', 'strictChildEnvironment', 'timeoutSeconds', 'toolTrustBoundary'
    ) -Label 'The Jev live receipt execution'
    [long]$timeoutSeconds = 0
    if ($execution.GetProperty('offlineBuild').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        $execution.GetProperty('strictChildEnvironment').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        -not $execution.GetProperty('timeoutSeconds').TryGetInt64([ref]$timeoutSeconds) -or
        $timeoutSeconds -lt 5 -or $timeoutSeconds -gt 300 -or
        $execution.GetProperty('toolTrustBoundary').GetString() -cne 'local hash-bound unsigned tools; content continuity only, authorship not authenticated') {
      throw 'The Jev live execution record is invalid.'
    }

    $evidence = $root.GetProperty('evidence')
    Assert-QaJsonPropertySet -Element $evidence -Expected @('log', 'validated') -Label 'The Jev live receipt evidence'
    $logRecord = $evidence.GetProperty('log')
    Assert-QaJsonPropertySet -Element $logRecord -Expected @('path', 'bytes', 'sha256') -Label 'The Jev live receipt log record'
    [long]$recordedLogBytes = 0
    $logSha256 = [System.Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData($LogBytes)).ToLowerInvariant()
    if ($logRecord.GetProperty('path').GetString() -cne 'jev-live-smoke.log' -or
        -not $logRecord.GetProperty('bytes').TryGetInt64([ref]$recordedLogBytes) -or
        $recordedLogBytes -ne $LogBytes.Length -or $logRecord.GetProperty('sha256').GetString() -cne $logSha256) {
      throw 'The Jev live receipt does not bind the exact smoke log bytes.'
    }
    $receiptResult = & $normalizeResult -Element $evidence.GetProperty('validated') -Label 'The Jev live receipt result'
    foreach ($name in @(
        'schema', 'provider', 'endpoint', 'requestedModel', 'resolvedModel', 'choice', 'confidence',
        'elapsedMs', 'synthetic', 'explicitSend', 'mutationCapability', 'mutationAttempted',
        'evidenceFingerprint'
      )) {
      if ($receiptResult.$name -cne $logResult.$name) {
        throw "The Jev live receipt result does not match log field $name."
      }
    }

    return [pscustomobject]@{
      ReceiptLength = [long]$ReceiptBytes.Length
      ReceiptSha256 = [System.Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData($ReceiptBytes)).ToLowerInvariant()
      LogLength = [long]$LogBytes.Length
      LogSha256 = $logSha256
      Source = [pscustomobject][ordered]@{
        head = $ExpectedHead
        tree = $ExpectedTree
        branch = $ExpectedBranch
        trackedFilesSha256 = $ExpectedTrackedFilesSha256
        trackedFileCount = $trackedCount
        readLockCount = $readLockCount
        readLocksHeldThroughout = $true
      }
      Result = $receiptResult
    }
  } catch [System.Text.Json.JsonException] {
    throw "The Jev live receipt or smoke log is not strict JSON: $($_.Exception.Message)"
  } finally {
    if ($null -ne $logDocument) { $logDocument.Dispose() }
    if ($null -ne $receiptDocument) { $receiptDocument.Dispose() }
  }
}

function ConvertFrom-QaStrictUtf8Bytes {
  param(
    # A command can print nothing at all.
    [Parameter(Mandatory = $true)][AllowEmptyCollection()][byte[]]$Bytes,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $text = [System.Text.UTF8Encoding]::new($false, $true).GetString($Bytes)
  if ($text.Length -gt 0 -and $text[0] -eq [char]0xFEFF) {
    throw "$Label must be UTF-8 without a byte-order mark."
  }
  if ($text.IndexOf([char]0) -ge 0) { throw "$Label contains a NUL byte." }
  return $text
}

function Assert-QaValidationBindingHeader {
  param(
    [Parameter(Mandatory = $true)][string]$Text,
    [Parameter(Mandatory = $true)]$Binding,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $expectedHeader = (@(
      'Code Hangar canonical QA validation campaign'
      "QA validation source HEAD: $($Binding.sourceHead)"
      "QA validation source tree: $($Binding.sourceTree)"
      "QA validation source branch: $($Binding.sourceBranch)"
      "QA validation tracked source SHA-256: $($Binding.trackedFilesSha256)"
      "QA validation source commit blob inventory SHA-256: $($Binding.sourceCommitBlobInventorySha256)"
      "QA validation source Git object format: $($Binding.sourceGitObjectFormat)"
      "QA validation package-lock.json SHA-256: $($Binding.packageLockSha256)"
      "QA validation Cargo.lock SHA-256: $($Binding.cargoLockSha256)"
      "QA validation release toolchain SHA-256: $($Binding.toolchainContractSha256)"
      "QA validation pwsh SHA-256: $($Binding.pwshSha256)"
      "QA validation npm CLI SHA-256: $($Binding.npmCliSha256)"
      "QA validation cargo-audit SHA-256: $($Binding.cargoAuditExecutableSha256)"
      "QA validation runtime closure SHA-256: $($Binding.runtimeClosureSha256)"
      "QA validation runtime closure files: $($Binding.runtimeClosureFileCount)"
      "QA validation npm runtime closure SHA-256: $($Binding.npmRuntimeClosureSha256)"
      "QA validation npm runtime files: $($Binding.npmRuntimeFileCount)"
      "QA validation build-input contract SHA-256: $($Binding.buildInputContractSha256)"
      "QA validation dependency tree SHA-256: $($Binding.dependencyTreeSha256)"
      "QA validation dependency files: $($Binding.dependencyFileCount)"
      "QA validation cargo advisory DB HEAD: $($Binding.cargoAdvisoryDbHead)"
      "QA validation cargo advisory DB tree: $($Binding.cargoAdvisoryDbTree)"
      "QA validation cargo advisory DB tracked SHA-256: $($Binding.cargoAdvisoryDbTrackedFilesSha256)"
      "QA validation cargo advisory DB commit blob inventory SHA-256: $($Binding.cargoAdvisoryDbCommitBlobInventorySha256)"
      "QA validation cargo advisory DB Git object format: $($Binding.cargoAdvisoryDbGitObjectFormat)"
      "QA validation cargo advisory DB read locks: $($Binding.cargoAdvisoryDbReadLockCount)/$($Binding.cargoAdvisoryDbTrackedFileCount)"
      "QA validation WebView2 installer SHA-256: $($Binding.webView2InstallerSha256)"
      "QA validation tracked source read locks: $($Binding.readLockCount)/$($Binding.trackedFileCount)"
    ) -join "`n") + "`n"
  if (-not $Text.StartsWith($expectedHeader, [System.StringComparison]::Ordinal)) {
    throw "$Label does not start with the exact source, tool, input and lock binding header."
  }
  foreach ($line in $expectedHeader.TrimEnd("`n").Split("`n")) {
    if ([regex]::Matches($Text, "(?m)^$([regex]::Escape($line))`$").Count -ne 1) {
      throw "$Label does not contain exactly one binding line: $line"
    }
  }
}

function Assert-QaValidationEvidenceContent {
  param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('localCi', 'connectorBuild', 'npmAuditVulnerabilities', 'cargoAuditVulnerabilities')]
    [string]$Name,
    [Parameter(Mandatory = $true)][byte[]]$Bytes,
    [Parameter(Mandatory = $true)]$ExpectedBinding
  )

  $label = "The QA validation evidence for $Name"
  if ($Bytes.Length -eq 0) { throw "$label is empty." }
  $text = ConvertFrom-QaStrictUtf8Bytes -Bytes $Bytes -Label $label
  if ($Name -in @('localCi', 'connectorBuild')) {
    $plain = [regex]::Replace($text, "`e\[[0-?]*[ -/]*[@-~]", '')
    $normalized = $plain.Replace("`r`n", "`n").Replace("`r", "`n")
    Assert-QaValidationBindingHeader -Text $normalized -Binding $ExpectedBinding -Label $label
    $terminal = $normalized.TrimEnd()
    if ($Name -eq 'localCi') {
      if ([string]$ExpectedBinding.sourceHead -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
          [string]$ExpectedBinding.sourceTree -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$') {
        throw 'The local-CI evidence validator requires the exact lowercase source HEAD and tree.'
      }
      $localPreflightPattern = '(?m)^Local packaging preflight passed\. No build or packaging command was run\.$'
      $connectorPreflightPattern = '(?m)^Connector packaging preflight passed\. No build or packaging command was run\.$'
      $measurePattern = '(?m)^Perf baseline written to \.local/perf-baseline\.json with SHA-256 (?<sha>[0-9a-f]{64}) for source (?<head>(?:[0-9a-f]{40}|[0-9a-f]{64})) / tree (?<tree>(?:[0-9a-f]{40}|[0-9a-f]{64})) \((?<steps>[1-9][0-9]*) steps, (?<total>[1-9][0-9]*) ms total\)\.$'
      $gatePattern = '(?m)^Perf gate passed against baseline SHA-256 (?<sha>[0-9a-f]{64}), source (?<head>(?:[0-9a-f]{40}|[0-9a-f]{64})) / tree (?<tree>(?:[0-9a-f]{40}|[0-9a-f]{64})): no step exceeded both 2x and \+5000 ms; total [1-9][0-9]* ms vs baseline [1-9][0-9]* ms \(limit [1-9][0-9]* ms\)\.$'
      $passPattern = '(?m)^Local CI passed\.$'
      $localPreflightMatches = [regex]::Matches($normalized, $localPreflightPattern)
      $connectorPreflightMatches = [regex]::Matches($normalized, $connectorPreflightPattern)
      $measureMatches = [regex]::Matches($normalized, $measurePattern)
      $gateMatches = [regex]::Matches($normalized, $gatePattern)
      $passMatches = [regex]::Matches($normalized, $passPattern)
      if ($localPreflightMatches.Count -ne 1 -or $connectorPreflightMatches.Count -ne 2 -or
          $measureMatches.Count -ne 1 -or $gateMatches.Count -ne 1 -or $passMatches.Count -ne 2 -or
          -not $terminal.EndsWith('Local CI passed.', [System.StringComparison]::Ordinal)) {
        throw 'The local-CI evidence must contain exactly one measured pass and one blocking PerfGate pass.'
      }
      $measure = $measureMatches[0]
      $gate = $gateMatches[0]
      if (-not ($localPreflightMatches[0].Index -lt $connectorPreflightMatches[0].Index -and
                $connectorPreflightMatches[0].Index -lt $measure.Index -and
                $measure.Index -lt $passMatches[0].Index -and
                $passMatches[0].Index -lt $gate.Index -and
                $passMatches[0].Index -lt $connectorPreflightMatches[1].Index -and
                $connectorPreflightMatches[1].Index -lt $gate.Index -and
                $gate.Index -lt $passMatches[1].Index) -or
          $measure.Groups['sha'].Value -cne $gate.Groups['sha'].Value -or
          $measure.Groups['head'].Value -cne $gate.Groups['head'].Value -or
          $measure.Groups['tree'].Value -cne $gate.Groups['tree'].Value -or
          $measure.Groups['head'].Value -cne [string]$ExpectedBinding.sourceHead -or
          $measure.Groups['tree'].Value -cne [string]$ExpectedBinding.sourceTree -or
          $gate.Groups['head'].Value -cne [string]$ExpectedBinding.sourceHead -or
          $gate.Groups['tree'].Value -cne [string]$ExpectedBinding.sourceTree -or
          $normalized.Contains('Perf gate FAILED - gross regression vs baseline:', [System.StringComparison]::Ordinal)) {
        throw 'The measured and blocking local-CI passes do not share the receipt source and exact baseline SHA-256.'
      }
      return [pscustomobject]@{ contract = 'local-ci-measure-perfgate-source-bound/3'; advisoryDatabaseCommit = $null }
    }
    if ($Name -eq 'connectorBuild' -and
        $terminal -cnotmatch 'Connector frontend capability check passed \([1-9][0-9]* text assets\)\.$') {
      throw 'The Connector-build evidence does not end with its exact capability-check marker.'
    }
    return [pscustomobject]@{ contract = 'connector-capability-source-bound/2'; advisoryDatabaseCommit = $null }
  }

  $document = $null
  try {
    $document = [System.Text.Json.JsonDocument]::Parse($text)
    $root = $document.RootElement
    Assert-QaUniqueJsonProperties -Element $root -Label $label
    if ($root.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) { throw "$label must be a JSON object." }
    if ($Name -eq 'npmAuditVulnerabilities') {
      $auditVersion = $root.GetProperty('auditReportVersion')
      $rootVulnerabilities = $root.GetProperty('vulnerabilities')
      $counts = $root.GetProperty('metadata').GetProperty('vulnerabilities')
      [long]$auditVersionValue = 0
      if ($auditVersion.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
          -not $auditVersion.TryGetInt64([ref]$auditVersionValue) -or $auditVersionValue -lt 1 -or
          $rootVulnerabilities.ValueKind -ne [System.Text.Json.JsonValueKind]::Object -or
          @($rootVulnerabilities.EnumerateObject()).Count -ne 0) {
        throw 'The npm-audit evidence is not a zero-vulnerability JSON report.'
      }
      Assert-QaJsonPropertySet -Element $counts -Expected @('info', 'low', 'moderate', 'high', 'critical', 'total') -Label 'npm audit vulnerability counts'
      foreach ($severity in @('info', 'low', 'moderate', 'high', 'critical', 'total')) {
        [long]$count = -1
        $value = $counts.GetProperty($severity)
        if ($value.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
            -not $value.TryGetInt64([ref]$count) -or $count -ne 0) {
          throw "The npm-audit evidence reports a nonzero or invalid '$severity' count."
        }
      }
      return [pscustomobject]@{ contract = 'npm-audit-zero-raw-json-lock-bound/2'; advisoryDatabaseCommit = $null }
    }

    $database = $root.GetProperty('database')
    $vulnerabilities = $root.GetProperty('vulnerabilities')
    Assert-QaJsonPropertySet -Element $vulnerabilities -Expected @('found', 'count', 'list') -Label 'cargo audit vulnerabilities'
    [long]$cargoCount = -1
    $found = $vulnerabilities.GetProperty('found')
    $countElement = $vulnerabilities.GetProperty('count')
    $list = $vulnerabilities.GetProperty('list')
    $databaseCommit = $database.GetProperty('last-commit')
    if ($found.ValueKind -ne [System.Text.Json.JsonValueKind]::False -or
        $countElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $countElement.TryGetInt64([ref]$cargoCount) -or $cargoCount -ne 0 -or
        $list.ValueKind -ne [System.Text.Json.JsonValueKind]::Array -or $list.GetArrayLength() -ne 0 -or
        ($databaseCommit.ValueKind -ne [System.Text.Json.JsonValueKind]::Null -and
         ($databaseCommit.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
          $databaseCommit.GetString() -cnotmatch '^[0-9a-f]{40}$'))) {
      throw 'The cargo-audit evidence is not a zero-vulnerability JSON report.'
    }
    return [pscustomobject]@{
      contract = 'cargo-audit-zero-raw-json-lock-db-bound/2'
      advisoryDatabaseCommit = if ($databaseCommit.ValueKind -eq [System.Text.Json.JsonValueKind]::Null) { $null } else { $databaseCommit.GetString() }
    }
  } catch [System.Text.Json.JsonException] {
    throw "$label is not strict JSON: $($_.Exception.Message)"
  } finally {
    if ($null -ne $document) { $document.Dispose() }
  }
}

function Get-QaValidationJsonString {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $value = $Element.GetProperty($Name)
  if ($value.ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
    throw "$Label.$Name must be a JSON string."
  }
  return $value.GetString()
}

function Get-QaValidationJsonInteger {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $value = $Element.GetProperty($Name)
  [long]$number = -1
  if ($value.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
      -not $value.TryGetInt64([ref]$number) -or $number -lt 0) {
    throw "$Label.$Name must be a non-negative JSON integer."
  }
  return $number
}

function Assert-QaBuildInputEvidence {
  param(
    [Parameter(Mandatory = $true)]$Evidence,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $properties = @(
    'schema', 'cargo_home_mode', 'cargo_config_state', 'target_mode',
    'runtime_closure_file_count', 'runtime_closure_sha256', 'npm_runtime_file_count', 'npm_runtime_sha256',
    'source_cargo_home_path_sha256',
    'cargo_cache_file_count', 'cargo_cache_sha256', 'cargo_index_file_count', 'cargo_index_sha256',
    'cargo_source_file_count', 'cargo_source_sha256', 'dependency_file_count', 'dependency_sha256',
    'npm_config_sha256', 'rust_sysroot_path_sha256',
    'rust_sysroot_file_count', 'rust_sysroot_sha256', 'msvc_root_path_sha256', 'msvc_file_count',
    'msvc_sha256', 'windows_sdk_root_path_sha256', 'windows_sdk_version', 'windows_sdk_file_count',
    'windows_sdk_sha256', 'nsis_file_count', 'nsis_sha256', 'compiler_sha256', 'linker_sha256', 'librarian_sha256',
    'resource_compiler_sha256', 'manifest_tool_sha256', 'environment_sha256', 'contract_sha256'
  )
  $actual = @($Evidence.PSObject.Properties.Name)
  $missing = @($properties | Where-Object { $_ -cnotin $actual })
  $unexpected = @($actual | Where-Object { $_ -cnotin $properties })
  if ($actual.Count -ne $properties.Count -or $missing.Count -ne 0 -or $unexpected.Count -ne 0) {
    throw "$Label properties are invalid (missing: $($missing -join ', '); unexpected: $($unexpected -join ', '))."
  }
  if ([string]$Evidence.schema -cne 'codehangar/release-build-inputs/3' -or
      [string]$Evidence.cargo_home_mode -cne 'isolated-lockfile-materialized' -or
      [string]$Evidence.cargo_config_state -cne 'absent-continuously-watched' -or
      [string]$Evidence.target_mode -cne 'fresh-random-source-snapshot' -or
      [string]$Evidence.windows_sdk_version -cnotmatch '^[0-9]+(\.[0-9]+){2,3}$') {
    throw "$Label semantics are unsupported."
  }
  foreach ($name in @(
      'runtime_closure_file_count', 'npm_runtime_file_count',
      'cargo_cache_file_count', 'cargo_index_file_count', 'cargo_source_file_count',
      'dependency_file_count', 'rust_sysroot_file_count', 'msvc_file_count',
      'windows_sdk_file_count', 'nsis_file_count'
    )) {
    if ($Evidence.$name -isnot [byte] -and $Evidence.$name -isnot [sbyte] -and
        $Evidence.$name -isnot [int16] -and $Evidence.$name -isnot [uint16] -and
        $Evidence.$name -isnot [int32] -and $Evidence.$name -isnot [uint32] -and
        $Evidence.$name -isnot [int64] -and $Evidence.$name -isnot [uint64]) {
      throw "$Label $name must be an integer."
    }
    if ([long]$Evidence.$name -le 0) { throw "$Label $name must be positive." }
  }
  foreach ($name in @($properties | Where-Object { $_ -like '*sha256' })) {
    if ($Evidence.$name -isnot [string] -or [string]$Evidence.$name -cnotmatch '^[0-9a-f]{64}$') {
      throw "$Label $name is invalid."
    }
  }
  $body = [ordered]@{}
  foreach ($name in $properties) {
    if ($name -ceq 'contract_sha256') { continue }
    $body[$name] = $Evidence.$name
  }
  [byte[]]$contractBytes = $script:Utf8NoBom.GetBytes(($body | ConvertTo-Json -Compress))
  try {
    $calculated = [System.Convert]::ToHexString(
      [System.Security.Cryptography.SHA256]::HashData($contractBytes)
    ).ToLowerInvariant()
  } finally {
    [System.Array]::Clear($contractBytes, 0, $contractBytes.Length)
  }
  if ($calculated -cne [string]$Evidence.contract_sha256) {
    throw "$Label contract hash is invalid."
  }
  return $true
}

function Convert-QaValidationCompanionBindings {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
    [Parameter(Mandatory = $true)]$Expected
  )
  $label = 'The QA validation receipt companion_bindings'
  $fieldNames = @(
    'sourceHead', 'sourceTree', 'sourceBranch', 'trackedFilesSha256',
    'sourceCommitBlobInventorySha256', 'sourceGitObjectFormat', 'trackedFileCount',
    'readLockCount', 'readLocksHeldThroughout', 'sourceSnapshotMode',
    'sourceWorktreeRemovedBeforeReceiptPublication', 'packageLockSha256', 'cargoLockSha256',
    'toolchainContractSha256', 'pwshSha256', 'npmCliSha256', 'cargoAuditExecutableSha256',
    'toolTrustBoundary', 'runtimeClosureSha256', 'runtimeClosureFileCount',
    'npmRuntimeClosureSha256', 'npmRuntimeFileCount',
    'toolCustodyHeldThroughReceiptPublication', 'buildInputContractSha256',
    'dependencyTreeSha256', 'dependencyFileCount', 'buildInputs',
    'cargoAdvisoryDbHead', 'cargoAdvisoryDbTree',
    'cargoAdvisoryDbTrackedFilesSha256', 'cargoAdvisoryDbCommitBlobInventorySha256',
    'cargoAdvisoryDbGitObjectFormat', 'cargoAdvisoryDbTrackedFileCount',
    'cargoAdvisoryDbReadLockCount', 'cargoAdvisoryDbReadLocksHeldThroughout',
    'cargoAdvisoryDbSnapshotMode', 'cargoAdvisoryDbWorktreeRemovedBeforeReceiptPublication',
    'cargoAuditReportedDbCommit', 'webView2InstallerSha256', 'npmAuditNetworkMode',
    'cargoAuditNetworkMode', 'networkEnforcement', 'evidence'
  )
  Assert-QaJsonPropertySet -Element $Element -Expected $fieldNames -Label $label

  $normalized = [ordered]@{}
  $stringNames = @(
    'sourceHead', 'sourceTree', 'sourceBranch', 'trackedFilesSha256', 'packageLockSha256',
    'cargoLockSha256', 'toolchainContractSha256', 'pwshSha256', 'npmCliSha256',
    'cargoAuditExecutableSha256', 'cargoAdvisoryDbHead', 'cargoAdvisoryDbTree',
    'cargoAdvisoryDbTrackedFilesSha256', 'webView2InstallerSha256'
  )
  foreach ($name in $stringNames) {
    $value = Get-QaValidationJsonString -Element $Element -Name $name -Label $label
    $expectedValue = [string]$Expected.PSObject.Properties[$name].Value
    if ($value -cne $expectedValue) { throw "$label.$name does not match the current validated source or input." }
    $normalized[$name] = $value
  }
  foreach ($name in @(
      'trackedFilesSha256', 'packageLockSha256', 'cargoLockSha256', 'toolchainContractSha256',
      'pwshSha256', 'npmCliSha256', 'cargoAuditExecutableSha256',
      'cargoAdvisoryDbTrackedFilesSha256', 'webView2InstallerSha256'
    )) {
    if ([string]$normalized[$name] -cnotmatch '^[0-9a-f]{64}$') { throw "$label.$name is not a lowercase SHA-256." }
  }
  foreach ($name in @('sourceHead', 'sourceTree')) {
    if ([string]$normalized[$name] -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$') { throw "$label.$name is not a lowercase Git object id." }
  }
  foreach ($name in @('cargoAdvisoryDbHead', 'cargoAdvisoryDbTree')) {
    if ([string]$normalized[$name] -cnotmatch '^[0-9a-f]{40}$') { throw "$label.$name is not a lowercase advisory database Git object id." }
  }

  foreach ($name in @(
      'sourceCommitBlobInventorySha256', 'runtimeClosureSha256', 'npmRuntimeClosureSha256',
      'buildInputContractSha256',
      'dependencyTreeSha256', 'cargoAdvisoryDbCommitBlobInventorySha256'
    )) {
    $value = Get-QaValidationJsonString -Element $Element -Name $name -Label $label
    if ($value -cnotmatch '^[0-9a-f]{64}$') { throw "$label.$name is not a lowercase SHA-256." }
    $normalized[$name] = $value
  }
  foreach ($name in @('sourceCommitBlobInventorySha256', 'cargoAdvisoryDbCommitBlobInventorySha256')) {
    $expectedProperty = $Expected.PSObject.Properties[$name]
    if ($null -eq $expectedProperty -or [string]$normalized[$name] -cne [string]$expectedProperty.Value) {
      throw "$label.$name does not match the current Git commit blob inventory."
    }
  }
  foreach ($name in @(
      'sourceGitObjectFormat', 'sourceSnapshotMode', 'toolTrustBoundary',
      'cargoAdvisoryDbGitObjectFormat', 'cargoAdvisoryDbSnapshotMode',
      'npmAuditNetworkMode', 'cargoAuditNetworkMode', 'networkEnforcement'
    )) {
    $normalized[$name] = Get-QaValidationJsonString -Element $Element -Name $name -Label $label
  }
  $expectedSourceFormat = if ([string]$normalized.sourceHead -cmatch '^[0-9a-f]{40}$') { 'sha1' } else { 'sha256' }
  if ([string]$normalized.sourceGitObjectFormat -cne $expectedSourceFormat -or
      [string]$normalized.sourceGitObjectFormat -cne [string]$Expected.sourceGitObjectFormat -or
      [string]$normalized.cargoAdvisoryDbGitObjectFormat -cne 'sha1' -or
      [string]$normalized.cargoAdvisoryDbGitObjectFormat -cne [string]$Expected.cargoAdvisoryDbGitObjectFormat -or
      [string]$normalized.sourceSnapshotMode -cne 'exact-commit-blob-verified-detached-worktree' -or
      [string]$normalized.cargoAdvisoryDbSnapshotMode -cne 'exact-commit-blob-verified-detached-worktree' -or
      [string]$normalized.toolTrustBoundary -cne 'hash-bound local tools and runtime closures; authorship not authenticated' -or
      [string]$normalized.npmAuditNetworkMode -cne 'package-manager-offline-only' -or
      [string]$normalized.cargoAuditNetworkMode -cne 'package-manager-offline-only' -or
      [string]$normalized.networkEnforcement -cne 'package-manager-offline-only; OS egress not proven') {
    throw "$label does not preserve the exact snapshot, trust and network boundary."
  }

  foreach ($name in @('trackedFileCount', 'readLockCount', 'cargoAdvisoryDbTrackedFileCount', 'cargoAdvisoryDbReadLockCount')) {
    $value = Get-QaValidationJsonInteger -Element $Element -Name $name -Label $label
    $expectedValue = [long]$Expected.PSObject.Properties[$name].Value
    if ($value -le 0 -or $value -ne $expectedValue) { throw "$label.$name does not match the current validated file set." }
    $normalized[$name] = $value
  }
  foreach ($name in @('runtimeClosureFileCount', 'npmRuntimeFileCount', 'dependencyFileCount')) {
    $value = Get-QaValidationJsonInteger -Element $Element -Name $name -Label $label
    if ($value -le 0) { throw "$label.$name must be positive." }
    $normalized[$name] = $value
  }
  if ([long]$normalized.readLockCount -ne [long]$normalized.trackedFileCount -or
      [long]$normalized.cargoAdvisoryDbReadLockCount -ne [long]$normalized.cargoAdvisoryDbTrackedFileCount) {
    throw "$label records an incomplete read-lock set."
  }
  foreach ($name in @(
      'readLocksHeldThroughout', 'sourceWorktreeRemovedBeforeReceiptPublication',
      'toolCustodyHeldThroughReceiptPublication', 'cargoAdvisoryDbReadLocksHeldThroughout',
      'cargoAdvisoryDbWorktreeRemovedBeforeReceiptPublication'
    )) {
    $value = $Element.GetProperty($name)
    if ($value.ValueKind -ne [System.Text.Json.JsonValueKind]::True) { throw "$label.$name must be literal true." }
    $normalized[$name] = $true
  }

  $buildInputs = $Element.GetProperty('buildInputs').GetRawText() | ConvertFrom-Json -DateKind String
  [void](Assert-QaBuildInputEvidence -Evidence $buildInputs -Label "$label.buildInputs")
  if ([string]$buildInputs.contract_sha256 -cne [string]$normalized.buildInputContractSha256 -or
      [string]$buildInputs.runtime_closure_sha256 -cne [string]$normalized.runtimeClosureSha256 -or
      [long]$buildInputs.runtime_closure_file_count -ne [long]$normalized.runtimeClosureFileCount -or
      [string]$buildInputs.npm_runtime_sha256 -cne [string]$normalized.npmRuntimeClosureSha256 -or
      [long]$buildInputs.npm_runtime_file_count -ne [long]$normalized.npmRuntimeFileCount -or
      [string]$buildInputs.dependency_sha256 -cne [string]$normalized.dependencyTreeSha256 -or
      [long]$buildInputs.dependency_file_count -ne [long]$normalized.dependencyFileCount) {
    throw "$label.buildInputs does not match the bound build-input and dependency-tree identity."
  }
  $normalized['buildInputs'] = $buildInputs

  $reportedCommitElement = $Element.GetProperty('cargoAuditReportedDbCommit')
  if ($reportedCommitElement.ValueKind -eq [System.Text.Json.JsonValueKind]::Null) {
    $reportedCommit = $null
  } elseif ($reportedCommitElement.ValueKind -eq [System.Text.Json.JsonValueKind]::String -and
            $reportedCommitElement.GetString() -cmatch '^[0-9a-f]{40}$' -and
            $reportedCommitElement.GetString() -ceq [string]$normalized.cargoAdvisoryDbHead) {
    $reportedCommit = $reportedCommitElement.GetString()
  } else {
    throw "$label.cargoAuditReportedDbCommit must be null or the exact advisory database HEAD."
  }
  $normalized['cargoAuditReportedDbCommit'] = $reportedCommit

  $evidenceElement = $Element.GetProperty('evidence')
  $evidenceNames = @('localCi', 'connectorBuild', 'npmAuditVulnerabilities', 'cargoAuditVulnerabilities')
  Assert-QaJsonPropertySet -Element $evidenceElement -Expected $evidenceNames -Label "$label.evidence"
  $normalizedEvidence = [ordered]@{}
  foreach ($name in $evidenceNames) {
    $record = $evidenceElement.GetProperty($name)
    Assert-QaJsonPropertySet -Element $record -Expected @('bytes', 'sha256') -Label "$label.evidence.$name"
    $bytes = Get-QaValidationJsonInteger -Element $record -Name 'bytes' -Label "$label.evidence.$name"
    $sha256 = Get-QaValidationJsonString -Element $record -Name 'sha256' -Label "$label.evidence.$name"
    if ($bytes -le 0 -or $sha256 -cnotmatch '^[0-9a-f]{64}$') {
      throw "$label.evidence.$name does not contain a positive byte count and lowercase SHA-256."
    }
    $normalizedEvidence[$name] = [ordered]@{ bytes = $bytes; sha256 = $sha256 }
  }
  $normalized['evidence'] = $normalizedEvidence
  return [pscustomobject]$normalized
}

function Get-QaCurrentValidationBinding {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)]$Toolchain,
    [Parameter(Mandatory = $true)][string]$Head,
    [Parameter(Mandatory = $true)][string]$Tree,
    [Parameter(Mandatory = $true)][string]$Branch,
    [Parameter(Mandatory = $true)]$Snapshot,
    [Parameter(Mandatory = $true)][string]$PackageLockSha256,
    [Parameter(Mandatory = $true)][string]$CargoLockSha256
  )
  $pwsh = Resolve-CodeHangarReleaseExecutable -Name 'pwsh' -RepoRoot $RepoRoot -RequireAuthenticode
  $npmCli = Join-Path ([System.IO.Path]::GetDirectoryName($Toolchain.Node)) 'node_modules\npm\bin\npm-cli.js'
  $cargoAudit = Join-Path $RepoRoot '.local\tools\cargo-audit\bin\cargo-audit.exe'
  foreach ($spec in @(
      [pscustomobject]@{ Path = $npmCli; Label = 'The receipt-bound npm CLI' },
      [pscustomobject]@{ Path = $cargoAudit; Label = 'The receipt-bound cargo-audit executable' }
    )) {
    Assert-FixedLocalPathChain -Path $spec.Path -Label $spec.Label -RequireExisting
    $item = Get-Item -LiteralPath $spec.Path -Force
    if ($item.PSIsContainer -or (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) -or $item.Length -le 0) {
      throw "$($spec.Label) must be one nonempty regular file."
    }
  }

  $webViewManifestPath = Join-Path $RepoRoot 'scripts\release-inputs\webview2-x64.json'
  $webViewManifestEvidence = Get-QaStableFileEvidence -Path $webViewManifestPath -Label 'The pinned WebView2 manifest' -IncludeBytes
  $manifestDocument = $null
  try {
    $manifestText = ConvertFrom-QaStrictUtf8Bytes -Bytes $webViewManifestEvidence.Bytes -Label 'The pinned WebView2 manifest'
    $manifestDocument = [System.Text.Json.JsonDocument]::Parse($manifestText)
    $manifestRoot = $manifestDocument.RootElement
    Assert-QaUniqueJsonProperties -Element $manifestRoot -Label 'The pinned WebView2 manifest'
    Assert-QaJsonPropertySet -Element $manifestRoot -Expected @(
      'schemaVersion', 'filename', 'length', 'sha256', 'fileVersion', 'peMachine',
      'signerSubject', 'signerThumbprint', 'signerIssuer', 'timestampThumbprint'
    ) -Label 'The pinned WebView2 manifest'
    [long]$schemaVersion = -1
    if (-not $manifestRoot.GetProperty('schemaVersion').TryGetInt64([ref]$schemaVersion) -or $schemaVersion -ne 1) {
      throw 'The pinned WebView2 manifest has an unsupported schema.'
    }
    $webViewSha256 = (Get-QaValidationJsonString -Element $manifestRoot -Name 'sha256' -Label 'The pinned WebView2 manifest').ToLowerInvariant()
    if ($webViewSha256 -cnotmatch '^[0-9a-f]{64}$') { throw 'The pinned WebView2 manifest SHA-256 is invalid.' }
  } finally {
    if ($null -ne $manifestDocument) { $manifestDocument.Dispose() }
    if ($null -ne $webViewManifestEvidence.Bytes) { [System.Array]::Clear($webViewManifestEvidence.Bytes, 0, $webViewManifestEvidence.Bytes.Length) }
  }

  $advisoryRoot = Join-Path $Toolchain.CargoHome 'advisory-db'
  Assert-FixedLocalPathChain -Path $advisoryRoot -Label 'The cargo-audit advisory database' -RequireExisting
  $advisoryItem = Get-Item -LiteralPath $advisoryRoot -Force
  if (-not $advisoryItem.PSIsContainer -or (($advisoryItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw 'The cargo-audit advisory database must be a plain local directory.'
  }
  [void](Get-CodeHangarGitContext -RepoRoot $advisoryRoot -GitExecutable $Toolchain.Git)
  $advisoryHead = Invoke-QaGitText -RepoRoot $advisoryRoot -GitExecutable $Toolchain.Git -Arguments @('rev-parse', '--verify', 'HEAD') -Label 'Advisory database HEAD query'
  $advisoryTree = Invoke-QaGitText -RepoRoot $advisoryRoot -GitExecutable $Toolchain.Git -Arguments @('show', '-s', '--format=%T', 'HEAD') -Label 'Advisory database tree query'
  $advisoryStatus = Invoke-CodeHangarGit -RepoRoot $advisoryRoot -GitExecutable $Toolchain.Git -Arguments @('status', '--porcelain=v1', '--untracked-files=all')
  if ($advisoryHead -cnotmatch '^[0-9a-f]{40}$' -or $advisoryTree -cnotmatch '^[0-9a-f]{40}$' -or
      $advisoryStatus.ExitCode -ne 0 -or -not [string]::IsNullOrWhiteSpace($advisoryStatus.Stdout)) {
    throw 'The cargo-audit advisory database must be one clean local Git checkout.'
  }
  $advisorySnapshot = Get-QaTrackedSnapshot -RepoRoot $advisoryRoot -GitExecutable $Toolchain.Git
  $sourceCommitInventory = Get-CodeHangarReleaseCommitBlobInventory `
    -SourceRepoRoot $RepoRoot `
    -SourceCommit $Head `
    -GitExecutable $Toolchain.Git `
    -Label 'The current QA validation source commit'
  $advisoryCommitInventory = Get-CodeHangarReleaseCommitBlobInventory `
    -SourceRepoRoot $advisoryRoot `
    -SourceCommit $advisoryHead `
    -GitExecutable $Toolchain.Git `
    -Label 'The current QA validation advisory database commit'

  return [pscustomobject]@{
    sourceHead = $Head
    sourceTree = $Tree
    sourceBranch = $Branch
    trackedFilesSha256 = [string]$Snapshot.TrackedFilesSha256
    sourceCommitBlobInventorySha256 = [string]$sourceCommitInventory.Sha256
    sourceGitObjectFormat = [string]$sourceCommitInventory.ObjectFormat
    trackedFileCount = [long]$Snapshot.Count
    readLockCount = [long]$Snapshot.Count
    readLocksHeldThroughout = $true
    packageLockSha256 = $PackageLockSha256
    cargoLockSha256 = $CargoLockSha256
    toolchainContractSha256 = [string]$Toolchain.Evidence.contract_sha256
    pwshSha256 = (Get-FileHash -LiteralPath $pwsh -Algorithm SHA256).Hash.ToLowerInvariant()
    npmCliSha256 = (Get-FileHash -LiteralPath $npmCli -Algorithm SHA256).Hash.ToLowerInvariant()
    cargoAuditExecutableSha256 = (Get-FileHash -LiteralPath $cargoAudit -Algorithm SHA256).Hash.ToLowerInvariant()
    toolTrustBoundary = 'hash-bound local tools and runtime closures; authorship not authenticated'
    cargoAdvisoryDbHead = $advisoryHead
    cargoAdvisoryDbTree = $advisoryTree
    cargoAdvisoryDbTrackedFilesSha256 = [string]$advisorySnapshot.TrackedFilesSha256
    cargoAdvisoryDbCommitBlobInventorySha256 = [string]$advisoryCommitInventory.Sha256
    cargoAdvisoryDbGitObjectFormat = [string]$advisoryCommitInventory.ObjectFormat
    cargoAdvisoryDbTrackedFileCount = [long]$advisorySnapshot.Count
    cargoAdvisoryDbReadLockCount = [long]$advisorySnapshot.Count
    cargoAdvisoryDbReadLocksHeldThroughout = $true
    cargoAuditReportedDbCommit = $null
    webView2InstallerSha256 = $webViewSha256
    npmAuditNetworkMode = 'package-manager-offline-only'
    cargoAuditNetworkMode = 'package-manager-offline-only'
  }
}

function Read-QaValidationReceipt {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)]$ExpectedBinding
  )
  $fullPath = if ([System.IO.Path]::IsPathFullyQualified($Path)) {
    [System.IO.Path]::GetFullPath($Path)
  } else {
    [System.IO.Path]::GetFullPath((Join-Path ([string](Get-Location)) $Path))
  }
  $evidence = Get-QaStableFileEvidence -Path $fullPath -Label 'The QA validation receipt' -IncludeBytes
  if ($evidence.Length -lt 2 -or $evidence.Length -gt 64KB) {
    throw 'The QA validation receipt must be a small JSON file (2 bytes through 64 KiB).'
  }
  $json = ConvertFrom-QaStrictUtf8Bytes -Bytes $evidence.Bytes -Label 'The QA validation receipt'
  $document = $null
  try {
    $document = [System.Text.Json.JsonDocument]::Parse($json)
    $root = $document.RootElement
    Assert-QaUniqueJsonProperties -Element $root -Label 'The QA validation receipt'
    Assert-QaJsonPropertySet -Element $root -Expected @('schema', 'sourceHead', 'sourceTree', 'companion_bindings', 'results', 'evidence') -Label 'The QA validation receipt'
    $results = $root.GetProperty('results')
    $evidenceObject = $root.GetProperty('evidence')
    $bindingElement = $root.GetProperty('companion_bindings')
    $resultNames = @('localCi', 'connectorBuild', 'npmAuditVulnerabilities', 'cargoAuditVulnerabilities')
    Assert-QaJsonPropertySet `
      -Element $results `
      -Expected $resultNames `
      -Label 'The QA validation receipt results'
    Assert-QaJsonPropertySet `
      -Element $evidenceObject `
      -Expected $resultNames `
      -Label 'The QA validation receipt evidence'

    $schema = $root.GetProperty('schema')
    $sourceHead = $root.GetProperty('sourceHead')
    $sourceTree = $root.GetProperty('sourceTree')
    $localCi = $results.GetProperty('localCi')
    $connectorBuild = $results.GetProperty('connectorBuild')
    $npmAudit = $results.GetProperty('npmAuditVulnerabilities')
    $cargoAudit = $results.GetProperty('cargoAuditVulnerabilities')
    if ($schema.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $schema.GetString() -cne 'codehangar/qa-validation-receipt/3') {
      throw 'The QA validation receipt has an unsupported schema.'
    }
    if ($sourceHead.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $sourceHead.GetString() -cne [string]$ExpectedBinding.sourceHead -or
        $sourceTree.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $sourceTree.GetString() -cne [string]$ExpectedBinding.sourceTree) {
      throw 'The QA validation receipt does not bind to the current source HEAD and tree.'
    }
    $validatedBindings = Convert-QaValidationCompanionBindings -Element $bindingElement -Expected $ExpectedBinding
    if ([string]$validatedBindings.sourceHead -cne $sourceHead.GetString() -or
        [string]$validatedBindings.sourceTree -cne $sourceTree.GetString()) {
      throw 'The QA validation receipt root source and companion bindings disagree.'
    }
    if ($localCi.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $localCi.GetString() -cne 'passed' -or
        $connectorBuild.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $connectorBuild.GetString() -cne 'passed') {
      throw 'The QA validation receipt must prove localCi=passed and connectorBuild=passed.'
    }
    [long]$npmAuditValue = -1
    [long]$cargoAuditValue = -1
    if ($npmAudit.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $npmAudit.TryGetInt64([ref]$npmAuditValue) -or $npmAuditValue -ne 0 -or
        $cargoAudit.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $cargoAudit.TryGetInt64([ref]$cargoAuditValue) -or $cargoAuditValue -ne 0) {
      throw 'The QA validation receipt must contain numeric zero vulnerability counts for npm and Cargo audits.'
    }

    $receiptDirectory = [System.IO.Path]::GetDirectoryName($fullPath)
    $seenEvidenceNames = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    $validatedEvidence = [ordered]@{}
    $evidenceFiles = [ordered]@{}
    foreach ($resultName in $resultNames) {
      $entry = $evidenceObject.GetProperty($resultName)
      Assert-QaJsonPropertySet `
        -Element $entry `
        -Expected @('path', 'sha256') `
        -Label "The QA validation receipt evidence.$resultName"
      $pathValue = $entry.GetProperty('path')
      $shaValue = $entry.GetProperty('sha256')
      if ($pathValue.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
          $shaValue.ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
        throw "The QA validation receipt evidence.$resultName path and sha256 must be strings."
      }
      $relativePath = $pathValue.GetString()
      $expectedSha256 = $shaValue.GetString()
      if ($relativePath -cnotmatch '^[A-Za-z0-9](?:[A-Za-z0-9._-]{0,126}[A-Za-z0-9])?$' -or
          $relativePath.Contains('..') -or
          $relativePath -ieq 'validation-receipt.json' -or
          $relativePath -match '^(?i:con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)' -or
          -not $seenEvidenceNames.Add($relativePath)) {
        throw "The QA validation receipt evidence.$resultName path must be a unique safe filename beside the receipt."
      }
      if ($expectedSha256 -cnotmatch '^[0-9A-Fa-f]{64}$') {
        throw "The QA validation receipt evidence.$resultName sha256 is invalid."
      }
      $expectedSha256 = $expectedSha256.ToLowerInvariant()
      # companion_bindings.evidence is an ordered dictionary: read it by key.
      $boundRecord = $validatedBindings.evidence[$resultName]
      if ($null -eq $boundRecord -or $expectedSha256 -cne [string]$boundRecord.sha256) {
        throw "The QA validation receipt evidence.$resultName disagrees with companion_bindings.evidence."
      }
      $evidencePath = [System.IO.Path]::GetFullPath((Join-Path $receiptDirectory $relativePath))
      $fileEvidence = Get-QaStableFileEvidence `
        -Path $evidencePath `
        -Label "The QA validation evidence for $resultName" `
        -IncludeBytes `
        -MaximumBytes 64MB
      if ($fileEvidence.Length -le 0) { throw "The QA validation evidence for $resultName is empty." }
      if ($fileEvidence.Sha256 -cne $expectedSha256 -or $fileEvidence.Length -ne [long]$boundRecord.bytes) {
        throw "The QA validation evidence for $resultName does not match its receipt SHA-256."
      }
      $contentValidation = Assert-QaValidationEvidenceContent `
        -Name $resultName `
        -Bytes $fileEvidence.Bytes `
        -ExpectedBinding $validatedBindings
      if ($resultName -eq 'cargoAuditVulnerabilities') {
        $rawCommit = $contentValidation.advisoryDatabaseCommit
        $boundCommit = $validatedBindings.cargoAuditReportedDbCommit
        if (($null -eq $rawCommit) -ne ($null -eq $boundCommit) -or
            ($null -ne $rawCommit -and [string]$rawCommit -cne [string]$boundCommit)) {
          throw 'The raw cargo-audit database commit disagrees with companion_bindings.'
        }
      }
      $contentContract = [string]$contentValidation.contract
      $validatedEvidence[$resultName] = [ordered]@{
        path = $relativePath
        sha256 = $expectedSha256
        contentContract = $contentContract
      }
      $evidenceFiles[$resultName] = [pscustomobject]@{
        SourcePath = $fileEvidence.Path
        FileName = $relativePath
        Length = $fileEvidence.Length
        Sha256 = $fileEvidence.Sha256
        Bytes = $fileEvidence.Bytes
        ContentContract = $contentContract
      }
    }
    $validated = [ordered]@{
      schema = $schema.GetString()
      sourceHead = $sourceHead.GetString()
      sourceTree = $sourceTree.GetString()
      companion_bindings = $validatedBindings
      results = [ordered]@{
        localCi = $localCi.GetString()
        connectorBuild = $connectorBuild.GetString()
        npmAuditVulnerabilities = $npmAuditValue
        cargoAuditVulnerabilities = $cargoAuditValue
      }
      evidence = $validatedEvidence
    }
  } catch [System.Text.Json.JsonException] {
    throw "The QA validation receipt is not strict JSON: $($_.Exception.Message)"
  } finally {
    if ($null -ne $document) { $document.Dispose() }
  }
  return [pscustomobject]@{
    SourcePath = $evidence.Path
    Length = $evidence.Length
    Bytes = $evidence.Bytes
    Sha256 = $evidence.Sha256
    Validated = [pscustomobject]$validated
    EvidenceFiles = [pscustomobject]$evidenceFiles
  }
}

function Clear-QaValidationReceiptBuffers {
  param($Receipt)
  if ($null -eq $Receipt) { return }
  $receiptBytesProperty = $Receipt.PSObject.Properties['Bytes']
  if ($null -ne $receiptBytesProperty -and $null -ne $receiptBytesProperty.Value) {
    [byte[]]$receiptBytes = $receiptBytesProperty.Value
    [System.Array]::Clear($receiptBytes, 0, $receiptBytes.Length)
  }
  $evidenceFilesProperty = $Receipt.PSObject.Properties['EvidenceFiles']
  if ($null -ne $evidenceFilesProperty -and $null -ne $evidenceFilesProperty.Value) {
    foreach ($property in @($evidenceFilesProperty.Value.PSObject.Properties)) {
      $bytesProperty = $property.Value.PSObject.Properties['Bytes']
      if ($null -ne $bytesProperty -and $null -ne $bytesProperty.Value) {
        [byte[]]$bytes = $bytesProperty.Value
        [System.Array]::Clear($bytes, 0, $bytes.Length)
      }
    }
  }
}

function Get-QaExactFileCustodyEvidence {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)][string]$Label
  )
  [void](Assert-CodeHangarExactFileCustodyState -Custody $Custody -Label $Label)
  $members = [ordered]@{}
  foreach ($entry in @($Custody.Entries | Sort-Object -Property Name -CaseSensitive)) {
    $members[[string]$entry.Name] = [pscustomobject][ordered]@{
      bytes = [long]$entry.Length
      sha256 = [string]$entry.Sha256
    }
  }
  return [pscustomobject][ordered]@{
    schema = [string]$Custody.Schema
    contractSha256 = [string]$Custody.ContractSha256
    members = [pscustomobject]$members
  }
}

function Assert-QaValidationInputCustodyState {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)]$Receipt,
    [Parameter(Mandatory = $true)][string]$ExpectedReceiptSha256,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $expected = $ExpectedReceiptSha256.ToLowerInvariant()
  if ($expected -cnotmatch '^[0-9a-f]{64}$') {
    throw "$Label expected receipt SHA-256 is invalid."
  }
  [void](Assert-CodeHangarExactFileCustodyState -Custody $Custody -Label $Label)
  if ([string]$Custody.Schema -cne 'codehangar/qa-validation-input-custody/1') {
    throw "$Label has an unsupported schema."
  }
  $expectedMembers = [ordered]@{
    validation_receipt = [pscustomobject]@{
      Path = [string]$Receipt.SourcePath; Length = [long]$Receipt.Length; Sha256 = [string]$Receipt.Sha256
    }
    local_ci = $Receipt.EvidenceFiles.localCi
    connector_build = $Receipt.EvidenceFiles.connectorBuild
    npm_audit_vulnerabilities = $Receipt.EvidenceFiles.npmAuditVulnerabilities
    cargo_audit_vulnerabilities = $Receipt.EvidenceFiles.cargoAuditVulnerabilities
  }
  if ([string]$Receipt.Sha256 -cne $expected -or @($Custody.Entries).Count -ne $expectedMembers.Count) {
    throw "$Label does not bind the out-of-band expected receipt SHA-256 and five exact inputs."
  }
  foreach ($pair in $expectedMembers.GetEnumerator()) {
    $matches = @($Custody.Entries | Where-Object { [string]$_.Name -ceq [string]$pair.Key })
    $record = $pair.Value
    $recordPath = if ($pair.Key -ceq 'validation_receipt') { [string]$record.Path } else { [string]$record.SourcePath }
    if ($matches.Count -ne 1 -or
        -not ([System.IO.Path]::GetFullPath([string]$matches[0].Path)).Equals(
          [System.IO.Path]::GetFullPath($recordPath),
          [System.StringComparison]::OrdinalIgnoreCase
        ) -or
        [long]$matches[0].Length -ne [long]$record.Length -or
        [string]$matches[0].Sha256 -cne [string]$record.Sha256) {
      throw "$Label member '$($pair.Key)' no longer matches the validated receipt bundle."
    }
  }
  return $true
}

function Assert-QaExpectedValidationReceiptHash {
  param(
    [Parameter(Mandatory = $true)][string]$ActualSha256,
    [Parameter(Mandatory = $true)][AllowEmptyString()][string]$ExpectedSha256,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $expected = $ExpectedSha256.ToLowerInvariant()
  if ($ActualSha256 -cnotmatch '^[0-9a-f]{64}$' -or $expected -cnotmatch '^[0-9a-f]{64}$') {
    throw "$Label requires exact lowercase actual and expected SHA-256 values."
  }
  if ($ActualSha256 -cne $expected) {
    throw "$Label does not match the out-of-band expected SHA-256."
  }
  return $true
}

function Open-QaValidationInputBundle {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)]$ExpectedBinding,
    [Parameter(Mandatory = $true)][string]$ExpectedReceiptSha256
  )
  $expected = $ExpectedReceiptSha256.ToLowerInvariant()
  if ($expected -cnotmatch '^[0-9a-f]{64}$') {
    throw '-ExpectedValidationReceiptSha256 must be exactly 64 hexadecimal characters.'
  }
  $fullPath = if ([System.IO.Path]::IsPathFullyQualified($Path)) {
    [System.IO.Path]::GetFullPath($Path)
  } else {
    [System.IO.Path]::GetFullPath((Join-Path ([string](Get-Location)) $Path))
  }
  $receiptCustody = $null
  $bundleCustody = $null
  $candidate = $null
  $validated = $null
  $success = $false
  try {
    # The out-of-band digest is checked against a continuously locked receipt
    # before any receipt-controlled companion path is trusted.
    $receiptCustody = Open-CodeHangarExactFileCustody `
      -Schema 'codehangar/qa-validation-receipt-input/1' `
      -Label 'The expected QA validation receipt input' `
      -Files @([pscustomobject]@{
          Name = 'validation_receipt'; Path = $fullPath; Label = 'The expected QA validation receipt'
        })
    [void](Assert-QaExpectedValidationReceiptHash `
        -ActualSha256 ([string]$receiptCustody.Entries[0].Sha256) `
        -ExpectedSha256 $expected `
        -Label 'The QA validation receipt')
    $candidate = Read-QaValidationReceipt -Path $fullPath -ExpectedBinding $ExpectedBinding
    if ([string]$candidate.Sha256 -cne $expected) {
      throw 'The parsed QA validation receipt disagrees with the continuously locked expected bytes.'
    }
    $bundleCustody = Open-CodeHangarExactFileCustody `
      -Schema 'codehangar/qa-validation-input-custody/1' `
      -Label 'The exact QA validation receipt and companion inputs' `
      -Files @(
        [pscustomobject]@{ Name = 'validation_receipt'; Path = $candidate.SourcePath; Label = 'The QA validation receipt' },
        [pscustomobject]@{ Name = 'local_ci'; Path = $candidate.EvidenceFiles.localCi.SourcePath; Label = 'The local CI validation evidence' },
        [pscustomobject]@{ Name = 'connector_build'; Path = $candidate.EvidenceFiles.connectorBuild.SourcePath; Label = 'The Connector validation evidence' },
        [pscustomobject]@{ Name = 'npm_audit_vulnerabilities'; Path = $candidate.EvidenceFiles.npmAuditVulnerabilities.SourcePath; Label = 'The npm audit validation evidence' },
        [pscustomobject]@{ Name = 'cargo_audit_vulnerabilities'; Path = $candidate.EvidenceFiles.cargoAuditVulnerabilities.SourcePath; Label = 'The Cargo audit validation evidence' }
      )
    $validated = Read-QaValidationReceipt -Path $fullPath -ExpectedBinding $ExpectedBinding
    [void](Assert-QaValidationInputCustodyState -Custody $bundleCustody -Receipt $validated `
        -ExpectedReceiptSha256 $expected -Label 'The exact QA validation input bundle')
    $success = $true
    return [pscustomobject]@{ Receipt = $validated; Custody = $bundleCustody }
  } finally {
    Close-CodeHangarExactFileCustody -Custody $receiptCustody
    Clear-QaValidationReceiptBuffers -Receipt $candidate
    if (-not $success) {
      Clear-QaValidationReceiptBuffers -Receipt $validated
      Close-CodeHangarExactFileCustody -Custody $bundleCustody
    }
  }
}

function Invoke-QaGitText {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$GitExecutable,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $result = Invoke-CodeHangarGit -RepoRoot $RepoRoot -GitExecutable $GitExecutable -Arguments $Arguments
  if ($result.ExitCode -ne 0) {
    throw "$Label failed with exit code $($result.ExitCode): $($result.Stderr.Trim())"
  }
  return $result.Stdout.Trim()
}

function Get-QaTrackedSnapshot {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$GitExecutable
  )
  $listing = Invoke-CodeHangarGit `
    -RepoRoot $RepoRoot `
    -GitExecutable $GitExecutable `
    -Arguments @('ls-files', '--cached', '-z')
  if ($listing.ExitCode -ne 0) { throw "git ls-files failed: $($listing.Stderr.Trim())" }
  $paths = @($listing.Stdout.Split([char]0, [System.StringSplitOptions]::RemoveEmptyEntries))
  if ($paths.Count -eq 0) { throw 'The clean source snapshot contains no tracked files.' }
  [System.Array]::Sort($paths, [System.StringComparer]::Ordinal)

  $files = [System.Collections.Generic.List[object]]::new()
  foreach ($relativePath in $paths) {
    if ([System.IO.Path]::IsPathRooted($relativePath) -or
        $relativePath.Contains('\') -or
        $relativePath.Contains(':') -or
        $relativePath -eq '..' -or
        $relativePath.StartsWith('../', [System.StringComparison]::Ordinal)) {
      throw "Tracked source has an unsafe path: '$relativePath'"
    }
    $fullPath = [System.IO.Path]::GetFullPath((Join-Path $RepoRoot $relativePath.Replace('/', '\')))
    if (-not (Test-CodeHangarPathInside -Parent $RepoRoot -Child $fullPath)) {
      throw "Tracked source resolved outside the worktree: '$relativePath'"
    }
    $evidence = Get-QaStableFileEvidence -Path $fullPath -Label "Tracked source $relativePath"
    $files.Add([ordered]@{
        path = $relativePath
        bytes = $evidence.Length
        sha256 = $evidence.Sha256
      })
  }
  $canonical = @($files) | ConvertTo-Json -Depth 4 -Compress
  return [pscustomobject]@{
    Files = @($files)
    Count = $files.Count
    TrackedFilesSha256 = (Get-StringSha256 -Value $canonical).ToLowerInvariant()
  }
}

function Open-QaTrackedSnapshotReadLocks {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)]$Snapshot
  )

  $locks = [System.Collections.Generic.List[System.IDisposable]]::new()
  try {
    foreach ($record in @($Snapshot.Files)) {
      $relativePath = [string]$record.path
      $fullPath = [System.IO.Path]::GetFullPath((Join-Path $RepoRoot $relativePath.Replace('/', '\')))
      if (-not (Test-CodeHangarPathInside -Parent $RepoRoot -Child $fullPath)) {
        throw "Tracked source lock escaped the worktree: '$relativePath'"
      }
      Assert-FixedLocalPathChain -Path $fullPath -Label "Tracked source lock $relativePath" -RequireExisting
      $item = Get-Item -LiteralPath $fullPath -Force
      if ($item.PSIsContainer -or (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
        throw "Tracked source lock requires a regular, non-reparse file: '$relativePath'"
      }
      $stream = [System.IO.FileStream]::new(
        $fullPath,
        [System.IO.FileMode]::Open,
        [System.IO.FileAccess]::Read,
        [System.IO.FileShare]::Read
      )
      try {
        $length = $stream.Length
        $sha256 = (Get-LockedStreamSha256 -Stream $stream).ToLowerInvariant()
        if ($length -ne [long]$record.bytes -or $sha256 -cne [string]$record.sha256) {
          throw "Tracked source changed before its build-duration lock was acquired: '$relativePath'"
        }
        $locks.Add($stream)
        $stream = $null
      } finally {
        if ($null -ne $stream) { $stream.Dispose() }
      }
    }
    return @($locks)
  } catch {
    foreach ($lock in $locks) { $lock.Dispose() }
    throw
  }
}

function Get-QaSensitiveEnvironmentMaterial {
  param([Parameter(Mandatory = $true)]$Environment)
  $materials = [System.Collections.Generic.List[object]]::new()
  foreach ($name in @($Environment.Keys)) {
    $nameText = [string]$name
    if ($nameText -notmatch '(?i)(^|[_:])(TOKEN|SECRET|PASSWORD|PASSWD|API_?KEY|PRIVATE_?KEY|ACCESS_?KEY|CREDENTIALS?|AUTH(?:ORIZATION|TOKEN)?|PAT)([_:]|$)') {
      continue
    }
    $value = [string]$Environment[$name]
    if ([string]::IsNullOrWhiteSpace($value)) { continue }
    $materials.Add([pscustomobject]@{ Name = $nameText; Value = $value })
  }
  return @($materials)
}

function New-QaPolicyChildEnvironment {
  param(
    [Parameter(Mandatory = $true)][string[]]$ExecutablePaths,
    [Parameter(Mandatory = $true)][string]$TemporaryDirectory,
    [Parameter(Mandatory = $true)][string]$LocalAppDataDirectory,
    [System.Collections.IDictionary]$AdditionalEnvironment
  )

  $systemRoot = [System.Environment]::GetEnvironmentVariable('SystemRoot', 'Process')
  if ([string]::IsNullOrWhiteSpace($systemRoot)) { throw 'The explicit child-environment policy could not resolve SystemRoot.' }
  $systemRoot = [System.IO.Path]::GetFullPath($systemRoot).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  $temporaryDirectory = [System.IO.Path]::GetFullPath($TemporaryDirectory)
  $localAppDataDirectory = [System.IO.Path]::GetFullPath($LocalAppDataDirectory)
  foreach ($directory in @($systemRoot, $temporaryDirectory, $localAppDataDirectory)) {
    if (-not (Test-Path -LiteralPath $directory -PathType Container)) {
      throw "The explicit child-environment directory does not exist: $directory"
    }
    $item = Get-Item -LiteralPath $directory -Force
    if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw "The explicit child-environment directory must not be a reparse point: $directory"
    }
  }

  $pathEntries = [System.Collections.Generic.List[string]]::new()
  $seen = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
  foreach ($candidate in @(
      $ExecutablePaths | ForEach-Object { [System.IO.Path]::GetDirectoryName([System.IO.Path]::GetFullPath($_)) }
    ) + @((Join-Path $systemRoot 'System32'), $systemRoot)) {
    if ([string]::IsNullOrWhiteSpace([string]$candidate)) { continue }
    $full = [System.IO.Path]::GetFullPath([string]$candidate).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
    if (-not (Test-Path -LiteralPath $full -PathType Container)) {
      throw "The explicit child PATH directory does not exist: $full"
    }
    if ($seen.Add($full)) { $pathEntries.Add($full) }
  }

  $environment = [System.Collections.Generic.Dictionary[string,string]]::new([System.StringComparer]::OrdinalIgnoreCase)
  foreach ($entry in ([ordered]@{
      SystemRoot = $systemRoot
      WINDIR = $systemRoot
      TEMP = $temporaryDirectory
      TMP = $temporaryDirectory
      COMSPEC = [System.IO.Path]::GetFullPath((Join-Path $systemRoot 'System32\cmd.exe'))
      PATHEXT = '.COM;.EXE;.BAT;.CMD'
      LOCALAPPDATA = $localAppDataDirectory
      PATH = $pathEntries -join [System.IO.Path]::PathSeparator
      CARGO_NET_OFFLINE = 'true'
      npm_config_offline = 'true'
      npm_config_audit = 'false'
      npm_config_fund = 'false'
      NO_COLOR = '1'
      DOTNET_CLI_TELEMETRY_OPTOUT = '1'
      POWERSHELL_TELEMETRY_OPTOUT = '1'
    }).GetEnumerator()) {
    $environment[[string]$entry.Key] = [string]$entry.Value
  }
  if ($null -ne $AdditionalEnvironment) {
    foreach ($entry in $AdditionalEnvironment.GetEnumerator()) {
      $name = [string]$entry.Key
      $value = [string]$entry.Value
      if ($environment.ContainsKey($name) -and
          -not [string]::Equals([string]$environment[$name], $value, [System.StringComparison]::Ordinal)) {
        throw "The explicit child-environment addition conflicts with policy key $name."
      }
      $environment[$name] = $value
    }
  }
  return $environment
}

function Protect-QaLogText {
  param(
    [AllowEmptyString()][string]$Text,
    [AllowEmptyCollection()][object[]]$SensitiveMaterial
  )
  $protected = [string]$Text
  if ($protected -match '(?i)-----BEGIN (?:RSA |EC |OPENSSH |ENCRYPTED )?PRIVATE KEY-----') {
    throw 'Refusing to retain process or validation evidence containing private-key PEM material.'
  }
  $redactions = 0
  foreach ($material in @($SensitiveMaterial | Sort-Object { $_.Value.Length } -Descending)) {
    if ($material.Value.Length -ge 6 -and
        $protected.IndexOf($material.Value, [System.StringComparison]::Ordinal) -ge 0) {
      $protected = $protected.Replace($material.Value, '[REDACTED]')
      $redactions += 1
    }
  }
  return [pscustomobject]@{ Text = $protected; Redactions = $redactions }
}

function Assert-QaEvidenceExcludesSensitiveMaterial {
  param(
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][byte[]]$Bytes,
    [AllowEmptyCollection()][object[]]$SensitiveMaterial
  )

  $text = ConvertFrom-QaStrictUtf8Bytes -Bytes $Bytes -Label "The QA validation evidence for $Name"
  $protected = Protect-QaLogText -Text $text -SensitiveMaterial $SensitiveMaterial
  if ($protected.Redactions -ne 0) {
    throw "The QA validation evidence for $Name contains inherited sensitive environment material and cannot be copied."
  }
}

function Read-QaJevLiveBundle {
  param(
    [Parameter(Mandatory = $true)][string]$ReceiptPath,
    [Parameter(Mandatory = $true)][string]$LogPath,
    [Parameter(Mandatory = $true)][string]$ExpectedHead,
    [Parameter(Mandatory = $true)][string]$ExpectedTree,
    [Parameter(Mandatory = $true)][string]$ExpectedBranch,
    [Parameter(Mandatory = $true)]$ExpectedSnapshot,
    [Parameter(Mandatory = $true)]$ExpectedValidationReceipt,
    [string]$ExpectedReceiptSha256 = '',
    [string]$ExpectedLogSha256 = ''
  )
  $receipt = $null
  $log = $null
  try {
    $receipt = Get-QaStableFileEvidence -Path $ReceiptPath -Label 'The Jev live receipt' -IncludeBytes -MaximumBytes 64KB
    $log = Get-QaStableFileEvidence -Path $LogPath -Label 'The Jev live smoke log' -IncludeBytes -MaximumBytes 16KB
    if (-not [string]::IsNullOrEmpty($ExpectedReceiptSha256) -and $receipt.Sha256 -cne $ExpectedReceiptSha256) {
      throw 'The Jev live receipt changed exact bytes.'
    }
    if (-not [string]::IsNullOrEmpty($ExpectedLogSha256) -and $log.Sha256 -cne $ExpectedLogSha256) {
      throw 'The Jev live smoke log changed exact bytes.'
    }
    $validated = ConvertFrom-QaJevLiveBundleBytes `
      -ReceiptBytes $receipt.Bytes `
      -LogBytes $log.Bytes `
      -ExpectedHead $ExpectedHead `
      -ExpectedTree $ExpectedTree `
      -ExpectedBranch $ExpectedBranch `
      -ExpectedTrackedFilesSha256 ([string]$ExpectedSnapshot.TrackedFilesSha256) `
      -ExpectedTrackedFileCount ([long]$ExpectedSnapshot.Count) `
      -ExpectedValidationBytes ([long]$ExpectedValidationReceipt.Length) `
      -ExpectedValidationSha256 ([string]$ExpectedValidationReceipt.Sha256)
    if ($validated.ReceiptLength -ne $receipt.Length -or $validated.ReceiptSha256 -cne $receipt.Sha256 -or
        $validated.LogLength -ne $log.Length -or $validated.LogSha256 -cne $log.Sha256) {
      throw 'The Jev live evidence changed while it was validated.'
    }
    return [pscustomobject]@{
      ReceiptPath = $receipt.Path
      ReceiptLength = $receipt.Length
      ReceiptSha256 = $receipt.Sha256
      ReceiptBytes = $receipt.Bytes
      LogPath = $log.Path
      LogLength = $log.Length
      LogSha256 = $log.Sha256
      LogBytes = $log.Bytes
      Source = $validated.Source
      Result = $validated.Result
    }
  } catch {
    if ($null -ne $receipt -and $null -ne $receipt.Bytes) {
      [System.Array]::Clear($receipt.Bytes, 0, $receipt.Bytes.Length)
    }
    if ($null -ne $log -and $null -ne $log.Bytes) {
      [System.Array]::Clear($log.Bytes, 0, $log.Bytes.Length)
    }
    throw
  }
}

function Assert-QaExpectedJevReceiptHash {
  param(
    [Parameter(Mandatory = $true)][string]$ActualSha256,
    [Parameter(Mandatory = $true)][string]$ExpectedSha256,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $expected = $ExpectedSha256.ToLowerInvariant()
  if ($expected -cnotmatch '^[0-9a-f]{64}$') { throw "$Label expected SHA-256 is invalid." }
  if ($ActualSha256 -cnotmatch '^[0-9a-f]{64}$' -or $ActualSha256 -cne $expected) {
    throw "$Label does not match -ExpectedJevLiveReceiptSha256."
  }
  return $true
}

function Invoke-QaJevReceiptVerification {
  param(
    [Parameter(Mandatory = $true)][string]$PwshPath,
    [Parameter(Mandatory = $true)][string]$ExpectedPwshSha256,
    [Parameter(Mandatory = $true)][string]$RunnerPath,
    [Parameter(Mandatory = $true)][string]$ExpectedRunnerSha256,
    [Parameter(Mandatory = $true)][string]$ReceiptPath,
    [Parameter(Mandatory = $true)][string]$ExpectedReceiptSha256,
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][int]$TimeoutMilliseconds,
    [Parameter(Mandatory = $true)][int]$MaximumStdoutBytes,
    [Parameter(Mandatory = $true)][int]$MaximumStderrBytes
  )
  if ($TimeoutMilliseconds -lt 1000 -or $TimeoutMilliseconds -gt 600000 -or
      $MaximumStdoutBytes -lt 1024 -or $MaximumStdoutBytes -gt 65536 -or
      $MaximumStderrBytes -lt 1024 -or $MaximumStderrBytes -gt 65536) {
    throw 'The Jev verification process bounds are invalid.'
  }
  if ($ExpectedPwshSha256 -cnotmatch '^[0-9a-f]{64}$' -or
      $ExpectedRunnerSha256 -cnotmatch '^[0-9a-f]{64}$' -or
      $ExpectedReceiptSha256 -cnotmatch '^[0-9a-f]{64}$') {
    throw 'The Jev verification executable bindings must be lowercase SHA-256 values.'
  }
  $pwsh = Assert-RegularReleaseFile -Path $PwshPath -Label 'The trusted Jev verification PowerShell' -RequirePe
  $runner = Assert-RegularReleaseFile -Path $RunnerPath -Label 'The tracked Jev live runner'
  $receipt = Assert-RegularReleaseFile -Path $ReceiptPath -Label 'The Jev live receipt input'
  Assert-QaNoAlternateDataStreams -Path $pwsh -Label 'The trusted Jev verification PowerShell'
  Assert-QaNoAlternateDataStreams -Path $runner -Label 'The tracked Jev live runner'
  Assert-QaNoAlternateDataStreams -Path $receipt -Label 'The Jev live receipt input'
  Assert-FixedLocalPathChain -Path $RepoRoot -Label 'The Jev verification worktree' -RequireExisting

  $pwshLock = $null
  $runnerLock = $null
  try {
    $pwshLock = [System.IO.FileStream]::new(
      $pwsh,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    $runnerLock = [System.IO.FileStream]::new(
      $runner,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    $lockedPwshSha256 = (Get-LockedStreamSha256 -Stream $pwshLock).ToLowerInvariant()
    $lockedRunnerSha256 = (Get-LockedStreamSha256 -Stream $runnerLock).ToLowerInvariant()
    if ($lockedPwshSha256 -cne $ExpectedPwshSha256 -or
        $lockedRunnerSha256 -cne $ExpectedRunnerSha256) {
      throw 'The locked Jev verification PowerShell or runner disagrees with its source binding.'
    }
    if ((Get-AuthenticodeSignature -LiteralPath $pwsh).Status -ne
        [System.Management.Automation.SignatureStatus]::Valid) {
      throw 'The locked Jev verification PowerShell no longer has a valid Authenticode signature.'
    }

  $arguments = @(
    '-NoLogo', '-NoProfile', '-NonInteractive', '-File', $runner,
    '-Verify', '-ReceiptPath', $receipt, '-RequireCurrentSource'
  )
  $start = [System.Diagnostics.ProcessStartInfo]::new()
  $start.FileName = $pwsh
  $start.WorkingDirectory = [System.IO.Path]::GetFullPath($RepoRoot)
  $start.UseShellExecute = $false
  $start.CreateNoWindow = $true
  $start.RedirectStandardOutput = $true
  $start.RedirectStandardError = $true
  foreach ($argument in $arguments) { [void]$start.ArgumentList.Add($argument) }
  $start.Environment.Clear()
  foreach ($name in @(
      'SystemRoot', 'WINDIR', 'TEMP', 'TMP', 'USERPROFILE', 'HOMEDRIVE', 'HOMEPATH',
      'APPDATA', 'LOCALAPPDATA', 'ProgramData', 'COMSPEC', 'PATH', 'PATHEXT'
    )) {
    $value = [System.Environment]::GetEnvironmentVariable($name, 'Process')
    if (-not [string]::IsNullOrEmpty($value)) { $start.Environment[$name] = $value }
  }
  $start.Environment['NO_COLOR'] = '1'
  $start.Environment['GIT_TERMINAL_PROMPT'] = '0'
  $start.Environment['CARGO_NET_OFFLINE'] = 'true'
  $start.Environment['npm_config_offline'] = 'true'
  $start.Environment['npm_config_audit'] = 'false'
  $start.Environment['npm_config_fund'] = 'false'
  $start.Environment['DOTNET_CLI_TELEMETRY_OPTOUT'] = '1'
  $start.Environment['POWERSHELL_TELEMETRY_OPTOUT'] = '1'

    $result = $null
    try {
    $result = Invoke-QaBoundedProcess -Name 'The Jev receipt verification process' -StartInfo $start `
      -TimeoutMilliseconds $TimeoutMilliseconds -MaximumStdoutBytes $MaximumStdoutBytes `
      -MaximumStderrBytes $MaximumStderrBytes
    if ($result.stderr.Length -ne 0) { throw 'The Jev receipt verification process wrote unexpected standard error.' }
    $outputText = ConvertFrom-QaStrictUtf8Bytes -Bytes $result.stdout -Label 'The Jev receipt verification output'
    if ($outputText.EndsWith("`r`n", [System.StringComparison]::Ordinal)) {
      $json = $outputText.Substring(0, $outputText.Length - 2)
    } elseif ($outputText.EndsWith("`n", [System.StringComparison]::Ordinal)) {
      $json = $outputText.Substring(0, $outputText.Length - 1)
    } else {
      throw 'The Jev receipt verification output must end with exactly one line terminator.'
    }
    if ([string]::IsNullOrWhiteSpace($json) -or
        $json.IndexOfAny([char[]]@(' ', "`t", "`r", "`n")) -ge 0) {
      throw 'The Jev receipt verification output must be exactly one JSON line.'
    }
    $document = $null
    try {
      $document = [System.Text.Json.JsonDocument]::Parse($json)
      $root = $document.RootElement
      Assert-QaUniqueJsonProperties -Element $root -Label 'The Jev receipt verification output'
      $verificationNames = @(
        'schema', 'status', 'provider', 'endpoint', 'requestedModel', 'sourceHead', 'sourceTree',
        'receiptSha256', 'logSha256', 'resolvedModel', 'choice'
      )
      Assert-QaJsonPropertySet -Element $root -Expected $verificationNames -Label 'The Jev receipt verification output'
      foreach ($name in $verificationNames) {
        if ($root.GetProperty($name).ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
          throw "The Jev receipt verification output.$name must be a string."
        }
      }
      $verifiedProvider = Get-QaJevLiveProvider -Name $root.GetProperty('provider').GetString()
      if ($root.GetProperty('schema').GetString() -cne 'codehangar/jev-live-smoke-verification/2' -or
          $root.GetProperty('status').GetString() -cne 'verified' -or
          $root.GetProperty('endpoint').GetString() -cne $verifiedProvider.Endpoint -or
          $root.GetProperty('requestedModel').GetString() -cne $verifiedProvider.RequestedModel -or
          $root.GetProperty('sourceHead').GetString() -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
          $root.GetProperty('sourceTree').GetString() -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
          $root.GetProperty('receiptSha256').GetString() -cne $ExpectedReceiptSha256 -or
          $root.GetProperty('logSha256').GetString() -cnotmatch '^[0-9a-f]{64}$' -or
          $root.GetProperty('resolvedModel').GetString() -cnotmatch $verifiedProvider.ResolvedModelPattern -or
          $root.GetProperty('choice').GetString() -cnotin @('yes', 'no', 'needs_user_review')) {
        throw 'The Jev receipt verification process did not return a valid success binding.'
      }
      return [pscustomobject][ordered]@{
        schema = $root.GetProperty('schema').GetString()
        status = $root.GetProperty('status').GetString()
        provider = $root.GetProperty('provider').GetString()
        endpoint = $root.GetProperty('endpoint').GetString()
        requestedModel = $root.GetProperty('requestedModel').GetString()
        sourceHead = $root.GetProperty('sourceHead').GetString()
        sourceTree = $root.GetProperty('sourceTree').GetString()
        receiptSha256 = $root.GetProperty('receiptSha256').GetString()
        logSha256 = $root.GetProperty('logSha256').GetString()
        resolvedModel = $root.GetProperty('resolvedModel').GetString()
        choice = $root.GetProperty('choice').GetString()
        elapsedMilliseconds = $result.elapsedMilliseconds
        trustedPwshSha256 = $lockedPwshSha256
        runnerSha256 = $lockedRunnerSha256
        sanitizedEnvironment = $true
        timeoutMilliseconds = $TimeoutMilliseconds
        maximumStdoutBytes = $MaximumStdoutBytes
        maximumStderrBytes = $MaximumStderrBytes
      }
    } finally {
      if ($null -ne $document) { $document.Dispose() }
    }
    } finally {
      if ($null -ne $result) {
        if ($null -ne $result.stderr) { [System.Array]::Clear($result.stderr, 0, $result.stderr.Length) }
        if ($null -ne $result.stdout) { [System.Array]::Clear($result.stdout, 0, $result.stdout.Length) }
      }
    }
  } finally {
    if ($null -ne $runnerLock) { $runnerLock.Dispose() }
    if ($null -ne $pwshLock) { $pwshLock.Dispose() }
  }
}

function Invoke-QaLoggedCommand {
  param(
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][string]$FilePath,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$WorkingDirectory,
    [Parameter(Mandatory = $true)][string]$LogPath,
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$OutputRoot,
    [Parameter(Mandatory = $true)][int]$TimeoutMilliseconds,
    [Parameter(Mandatory = $true)][int]$MaximumStdoutBytes,
    [Parameter(Mandatory = $true)][int]$MaximumStderrBytes,
    [Parameter(Mandatory = $true)][System.Collections.IDictionary]$AllowedEnvironment,
    [object[]]$ProducedFiles = @(),
    [string]$ProducedFilesSchema
  )
  Assert-FixedLocalPathChain -Path $FilePath -Label "$Name executable" -RequireExisting
  Assert-FixedLocalPathChain -Path $WorkingDirectory -Label "$Name working directory" -RequireExisting

  $start = [System.Diagnostics.ProcessStartInfo]::new()
  $start.FileName = [System.IO.Path]::GetFullPath($FilePath)
  $start.WorkingDirectory = [System.IO.Path]::GetFullPath($WorkingDirectory)
  $start.UseShellExecute = $false
  $start.CreateNoWindow = $true
  $start.RedirectStandardOutput = $true
  $start.RedirectStandardError = $true
  foreach ($argument in $Arguments) { [void]$start.ArgumentList.Add($argument) }
  $sensitiveMaterial = @(
    Get-QaSensitiveEnvironmentMaterial -Environment ([System.Environment]::GetEnvironmentVariables('Process'))
  )
  foreach ($argument in $Arguments) {
    foreach ($material in $sensitiveMaterial) {
      if ($material.Value.Length -ge 6 -and
          $argument.IndexOf($material.Value, [System.StringComparison]::Ordinal) -ge 0) {
        throw "$Name refuses to pass inherited sensitive environment material as a command argument."
      }
    }
  }
  $childEnvironmentSha256 = Set-QaAllowedChildEnvironment `
    -StartInfo $start -AllowedEnvironment $AllowedEnvironment -Label $Name

  $result = $null
  $producedCustody = $null
  $custodyTransferred = $false
  [byte[]]$logBytes = $null
  $fullLogPath = [System.IO.Path]::GetFullPath($LogPath)
  $pendingLogPath = "$fullLogPath.pending-$([guid]::NewGuid().ToString('N'))"
  $logMoved = $false
  try {
    $result = Invoke-QaBoundedProcess -Name $Name -StartInfo $start `
      -TimeoutMilliseconds $TimeoutMilliseconds -MaximumStdoutBytes $MaximumStdoutBytes `
      -MaximumStderrBytes $MaximumStderrBytes
    if ($ProducedFiles.Count -ne 0) {
      if ($ProducedFilesSchema -cnotmatch '^codehangar/[a-z0-9-]+/[0-9]+$') {
        throw "$Name produced-file custody schema is invalid."
      }
      # Acquire the exact output handles immediately after the bounded process
      # tree has exited, before log decoding/publication or any later build can
      # reuse the Cargo target names.
      $producedCustody = Open-CodeHangarExactFileCustody `
        -Files $ProducedFiles `
        -Schema $ProducedFilesSchema `
        -Label "$Name exact produced files"
    } elseif (-not [string]::IsNullOrWhiteSpace($ProducedFilesSchema)) {
      throw "$Name supplied a produced-file schema without any produced files."
    }
    $stdout = ConvertFrom-QaStrictUtf8Bytes -Bytes $result.stdout -Label "$Name standard output"
    $stderr = ConvertFrom-QaStrictUtf8Bytes -Bytes $result.stderr -Label "$Name standard error"
    $displayExecutable = if (Test-CodeHangarPathInside -Parent $RepoRoot -Child $FilePath) {
      Get-QaRelativePath -Base $RepoRoot -Path $FilePath
    } else {
      [System.IO.Path]::GetFullPath($FilePath).Replace('\', '/')
    }
    $displayArguments = @($Arguments | ForEach-Object {
        if ($_ -cmatch '^[A-Za-z0-9_./:=+-]+$') { $_ } else { '"' + $_.Replace('"', '\"') + '"' }
      })
    $command = (@($displayExecutable) + $displayArguments) -join ' '
    $protectedStdout = Protect-QaLogText -Text $stdout -SensitiveMaterial $sensitiveMaterial
    $protectedStderr = Protect-QaLogText -Text $stderr -SensitiveMaterial $sensitiveMaterial
    $logBody = @(
      "name: $Name"
      "workingDirectory: $(Get-QaRelativePath -Base $RepoRoot -Path $WorkingDirectory)"
      "command: $command"
      'exitCode: 0'
      "elapsedMilliseconds: $($result.elapsedMilliseconds)"
      ''
      '--- stdout ---'
      $protectedStdout.Text
      '--- stderr ---'
      $protectedStderr.Text
    ) -join "`r`n"
    $logBytes = $script:Utf8NoBom.GetBytes($logBody)
    if (Test-Path -LiteralPath $fullLogPath) { throw "$Name final log path already exists." }
    Write-QaNewBytes -Path $pendingLogPath -Bytes $logBytes
    if (Test-Path -LiteralPath $fullLogPath) { throw "$Name final log path already exists." }
    [System.IO.File]::Move($pendingLogPath, $fullLogPath, $false)
    $logMoved = $true
    $logEvidence = Get-QaStableFileEvidence -Path $fullLogPath -Label "$Name final build log"
    $expectedLogSha256 = [System.Convert]::ToHexString(
      [System.Security.Cryptography.SHA256]::HashData($logBytes)
    ).ToLowerInvariant()
    if ($logEvidence.Length -ne $logBytes.Length -or $logEvidence.Sha256 -cne $expectedLogSha256) {
      throw "$Name final build log changed during its no-overwrite finalization."
    }
    $record = [pscustomobject][ordered]@{
      result = 'passed'
      workingDirectory = Get-QaRelativePath -Base $RepoRoot -Path $WorkingDirectory
      command = $command
      executable = $displayExecutable
      arguments = @($Arguments)
      log = Get-QaRelativePath -Base $OutputRoot -Path $LogPath
      logSha256 = $logEvidence.Sha256
      exitCode = 0
      elapsedMilliseconds = $result.elapsedMilliseconds
      childEnvironmentPolicy = 'clear-then-exact-allowlist/1'
      childEnvironmentSha256 = $childEnvironmentSha256
      sensitiveEnvironmentVariablesRemoved = $sensitiveMaterial.Count
      secretRedactionsApplied = $protectedStdout.Redactions + $protectedStderr.Redactions
    }
    if ($null -ne $producedCustody) {
      $custodyTransferred = $true
      return [pscustomobject]@{ Record = $record; Custody = $producedCustody }
    }
    return $record
  } catch {
    if ($logMoved -and (Test-Path -LiteralPath $fullLogPath -PathType Leaf)) {
      [System.IO.File]::Delete($fullLogPath)
    }
    if (Test-Path -LiteralPath $pendingLogPath -PathType Leaf) {
      [System.IO.File]::Delete($pendingLogPath)
    }
    throw
  } finally {
    if (-not $custodyTransferred -and $null -ne $producedCustody) {
      Close-CodeHangarExactFileCustody -Custody $producedCustody
    }
    if ($null -ne $logBytes) { [System.Array]::Clear($logBytes, 0, $logBytes.Length) }
    if ($null -ne $result) {
      if ($null -ne $result.stdout) { [System.Array]::Clear($result.stdout, 0, $result.stdout.Length) }
      if ($null -ne $result.stderr) { [System.Array]::Clear($result.stderr, 0, $result.stderr.Length) }
    }
  }
}

function Get-QaCliBrokerBinding {
  param(
    [Parameter(Mandatory = $true)][string]$CliPath,
    [Parameter(Mandatory = $true)][string]$ExpectedCliSha256,
    [Parameter(Mandatory = $true)][string]$ExpectedIdentifier,
    [Parameter(Mandatory = $true)][System.Collections.IDictionary]$AllowedEnvironment
  )

  if ($ExpectedCliSha256 -cnotmatch '^[0-9a-f]{64}$') {
    throw 'The Connector CLI binding verifier requires a lowercase SHA-256.'
  }
  Assert-QaIdentifier -Value $ExpectedIdentifier -ParameterName 'The expected Connector CLI broker identifier'
  $expectedCredentialAccountPrefix = "automation-cli/v1/qa/$ExpectedIdentifier/"
  if (@($AllowedEnvironment.Keys | Where-Object { [string]$_ -ieq 'CODE_HANGAR_CLI_QA_IDENTIFIER' }).Count -gt 0) {
    throw 'The copied Connector CLI binding must be verified without a runtime identifier environment value.'
  }
  $cli = Assert-RegularReleaseFile -Path $CliPath -Label 'The copied Connector CLI binding executable' -RequirePe
  Assert-QaNoAlternateDataStreams -Path $cli -Label 'The copied Connector CLI binding executable'

  $lock = $null
  $result = $null
  $document = $null
  try {
    $lock = [System.IO.FileStream]::new(
      $cli,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    $lockedHash = (Get-LockedStreamSha256 -Stream $lock).ToLowerInvariant()
    if ($lockedHash -cne $ExpectedCliSha256) {
      throw 'The copied Connector CLI bytes do not match the artifact hash before binding verification.'
    }

    $start = [System.Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $cli
    $start.WorkingDirectory = [System.IO.Path]::GetDirectoryName($cli)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    [void]$start.ArgumentList.Add('help')
    $environmentSha256 = Set-QaAllowedChildEnvironment `
      -StartInfo $start -AllowedEnvironment $AllowedEnvironment -Label 'Connector CLI broker binding verification'
    $result = Invoke-QaBoundedProcess `
      -Name 'Connector CLI broker binding verification' `
      -StartInfo $start `
      -TimeoutMilliseconds 15000 `
      -MaximumStdoutBytes 1048576 `
      -MaximumStderrBytes 16384
    if ($result.stderr.Length -ne 0) {
      throw 'The copied Connector CLI wrote unexpected standard error while reporting its broker binding.'
    }
    $text = ConvertFrom-QaStrictUtf8Bytes -Bytes $result.stdout -Label 'The copied Connector CLI help response'
    if ($text.EndsWith("`r`n", [System.StringComparison]::Ordinal)) {
      $json = $text.Substring(0, $text.Length - 2)
    } elseif ($text.EndsWith("`n", [System.StringComparison]::Ordinal)) {
      $json = $text.Substring(0, $text.Length - 1)
    } else {
      throw 'The copied Connector CLI help response must end with exactly one line terminator.'
    }
    if ([string]::IsNullOrWhiteSpace($json) -or $json.IndexOfAny([char[]]@("`r", "`n")) -ge 0) {
      throw 'The copied Connector CLI help response must be exactly one JSON line.'
    }

    $document = [System.Text.Json.JsonDocument]::Parse($json)
    $root = $document.RootElement
    Assert-QaUniqueJsonProperties -Element $root -Label 'The copied Connector CLI help response'
    Assert-QaJsonPropertySet -Element $root -Expected @(
      'schema', 'ok', 'command', 'status', 'requestId', 'clientRequestId', 'data', 'warnings', 'error'
    ) -Label 'The copied Connector CLI help response'
    if ($root.GetProperty('schema').GetString() -cne 'codehangar/cli-response/1' -or
        -not $root.GetProperty('ok').GetBoolean() -or
        $root.GetProperty('command').GetString() -cne 'help' -or
        $root.GetProperty('status').GetString() -cne 'ok' -or
        $root.GetProperty('requestId').ValueKind -ne [System.Text.Json.JsonValueKind]::Null -or
        $root.GetProperty('clientRequestId').ValueKind -ne [System.Text.Json.JsonValueKind]::Null -or
        $root.GetProperty('warnings').ValueKind -ne [System.Text.Json.JsonValueKind]::Array -or
        $root.GetProperty('warnings').GetArrayLength() -ne 0 -or
        $root.GetProperty('error').ValueKind -ne [System.Text.Json.JsonValueKind]::Null) {
      throw 'The copied Connector CLI did not return its exact successful help envelope.'
    }
    $data = $root.GetProperty('data')
    if ($data.ValueKind -ne [System.Text.Json.JsonValueKind]::Object -or
        $data.GetProperty('schema').GetString() -cne 'codehangar/cli-help/1') {
      throw 'The copied Connector CLI help schema is invalid.'
    }
    $binding = $data.GetProperty('brokerBinding')
    Assert-QaJsonPropertySet -Element $binding -Expected @(
      'schema', 'appIdentifier', 'mode', 'credentialBindingSchema', 'credentialAccountPrefix'
    ) `
      -Label 'The copied Connector CLI broker binding'
    if ($binding.GetProperty('schema').GetString() -cne 'codehangar/cli-broker-binding/1' -or
        $binding.GetProperty('appIdentifier').GetString() -cne $ExpectedIdentifier -or
        $binding.GetProperty('mode').GetString() -cne 'qa-compile-time' -or
        $binding.GetProperty('credentialBindingSchema').GetString() -cne 'codehangar/cli-credential-binding/1' -or
        $binding.GetProperty('credentialAccountPrefix').GetString() -cne $expectedCredentialAccountPrefix) {
      throw 'The copied Connector CLI is not compile-time bound to the exact isolated Connector QA identifier and Credential Manager namespace.'
    }
    if ((Get-LockedStreamSha256 -Stream $lock).ToLowerInvariant() -cne $lockedHash) {
      throw 'The copied Connector CLI bytes changed during binding verification.'
    }

    $body = [ordered]@{
      schema = 'codehangar/qa-cli-broker-binding/1'
      cliSha256 = $lockedHash
      helpSchema = 'codehangar/cli-help/1'
      bindingSchema = 'codehangar/cli-broker-binding/1'
      appIdentifier = $ExpectedIdentifier
      mode = 'qa-compile-time'
      credentialBindingSchema = 'codehangar/cli-credential-binding/1'
      credentialAccountPrefix = $expectedCredentialAccountPrefix
      runtimeIdentifierEnvironmentPresent = $false
      childEnvironmentSha256 = $environmentSha256
      validatedFromCopiedExecutable = $true
    }
    $receipt = [ordered]@{}
    foreach ($entry in $body.GetEnumerator()) { $receipt[$entry.Key] = $entry.Value }
    $receipt['contractSha256'] = Get-StringSha256 -Value ($body | ConvertTo-Json -Depth 5 -Compress)
    return [pscustomobject]$receipt
  } catch [System.Text.Json.JsonException] {
    throw "The copied Connector CLI help response is not strict JSON: $($_.Exception.Message)"
  } finally {
    if ($null -ne $document) { $document.Dispose() }
    if ($null -ne $result) {
      if ($null -ne $result.stdout) { [System.Array]::Clear($result.stdout, 0, $result.stdout.Length) }
      if ($null -ne $result.stderr) { [System.Array]::Clear($result.stderr, 0, $result.stderr.Length) }
    }
    if ($null -ne $lock) { $lock.Dispose() }
  }
}

function Assert-QaCliCredentialBindingSources {
  param([Parameter(Mandatory = $true)][string]$RepoRoot)

  $contracts = @(
    [pscustomobject]@{
      Path = 'crates\hangar-credentials\src\automation_cli.rs'
      Fragments = @(
        'PRODUCTION_ACCOUNT_PREFIX: &str = "automation-cli/v1/"',
        'format!("{PRODUCTION_ACCOUNT_PREFIX}qa/{app_identifier}/")'
      )
    },
    [pscustomobject]@{
      Path = 'crates\hangar-api\src\lib.rs'
      Fragments = @(
        'automation_cli_credential_binding:',
        'bind_automation_cli_credential_namespace',
        'automation_cli_credential_account(state, &profile)?'
      )
    },
    [pscustomobject]@{
      Path = 'apps\desktop\src-tauri\src\main.rs'
      Fragments = @('bind_automation_cli_credential_namespace(', 'app.config().identifier.as_str()')
    },
    [pscustomobject]@{
      Path = 'apps\cli\src\args.rs'
      Fragments = @('credentialBindingSchema', 'credentialAccountPrefix')
    }
  )
  foreach ($contract in $contracts) {
    $path = Join-Path $RepoRoot $contract.Path
    [void](Assert-RegularReleaseFile -Path $path -Label "The CLI credential binding source $($contract.Path)")
    $source = [System.IO.File]::ReadAllText($path)
    foreach ($fragment in $contract.Fragments) {
      if (-not $source.Contains([string]$fragment, [System.StringComparison]::Ordinal)) {
        throw "The CLI credential binding source $($contract.Path) is missing its fail-closed contract."
      }
    }
  }
  $desktopSourcePath = Join-Path $RepoRoot 'apps\desktop\src-tauri\src\main.rs'
  $desktopSource = [System.IO.File]::ReadAllText($desktopSourcePath)
  $bindIndex = $desktopSource.IndexOf(
    'hangar_api::bind_automation_cli_credential_namespace(',
    [System.StringComparison]::Ordinal
  )
  $startIndex = $desktopSource.IndexOf(
    'hangar_api::start_desktop_local_automation(',
    [System.StringComparison]::Ordinal
  )
  if ($bindIndex -lt 0 -or $startIndex -lt 0 -or $bindIndex -ge $startIndex) {
    throw 'The desktop must bind its immutable CLI credential namespace before starting local automation.'
  }
}

function Assert-QaUnsignedArtifact {
  param(
    [Parameter(Mandatory = $true)][ValidateSet('Local', 'ConnectorMcp', 'ConnectorCli', 'Connector')][string]$Edition,
    [Parameter(Mandatory = $true)]$SourceCustody,
    [Parameter(Mandatory = $true)][string]$CustodyName,
    [Parameter(Mandatory = $true)][string]$DestinationPath,
    [Parameter(Mandatory = $true)][string]$OutputRoot,
    [string[]]$Features = @()
  )
  $copied = Copy-QaNewFile `
    -SourceCustody $SourceCustody `
    -CustodyName $CustodyName `
    -DestinationPath $DestinationPath `
    -Label "$Edition QA executable" `
    -RequirePe
  $signature = Get-AuthenticodeSignature -LiteralPath $copied.Path
  if ($signature.Status -ne [System.Management.Automation.SignatureStatus]::NotSigned -or
      $null -ne $signature.SignerCertificate -or
      $null -ne $signature.TimeStamperCertificate) {
    throw "$Edition QA executable must be unsigned, but Authenticode reported '$($signature.Status)'."
  }
  $result = [ordered]@{
    path = Get-QaRelativePath -Base $OutputRoot -Path $copied.Path
    bytes = $copied.Length
    sha256 = $copied.Sha256
    authenticodeStatus = [string]$signature.Status
    signerCertificate = $null
    timeStamperCertificate = $null
  }
  if ($Features.Count -ne 0) { $result.features = @($Features) }
  return [pscustomobject]$result
}

function Assert-QaFinalOutput {
  param(
    [Parameter(Mandatory = $true)][string]$OutputRoot,
    [Parameter(Mandatory = $true)][object[]]$ExpectedFiles
  )

  Assert-FixedLocalPathChain -Path $OutputRoot -Label 'The final QA output' -RequireExisting
  $expected = [System.Collections.Generic.Dictionary[string, object]]::new([System.StringComparer]::OrdinalIgnoreCase)
  $expectedDirectories = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
  foreach ($entry in $ExpectedFiles) {
    $relative = ([string]$entry.Path).Replace('\', '/')
    if ([string]::IsNullOrWhiteSpace($relative) -or
        [System.IO.Path]::IsPathRooted($relative) -or
        $relative -eq '..' -or $relative.StartsWith('../', [System.StringComparison]::Ordinal) -or
        -not $expected.TryAdd($relative, $entry)) {
      throw "The final QA output expectation has an unsafe or duplicate path: '$relative'"
    }
    if ([string]$entry.Sha256 -cnotmatch '^[0-9a-f]{64}$' -or [long]$entry.Bytes -le 0) {
      throw "The final QA output expectation is invalid for '$relative'."
    }
    $parent = [System.IO.Path]::GetDirectoryName($relative.Replace('/', '\'))
    while (-not [string]::IsNullOrWhiteSpace($parent)) {
      [void]$expectedDirectories.Add($parent.Replace('\', '/'))
      $parent = [System.IO.Path]::GetDirectoryName($parent)
    }
  }

  $locks = [System.Collections.Generic.List[System.IDisposable]]::new()
  try {
    foreach ($relative in $expected.Keys) {
      $fullPath = [System.IO.Path]::GetFullPath((Join-Path $OutputRoot $relative.Replace('/', '\')))
      if (-not (Test-CodeHangarPathInside -Parent $OutputRoot -Child $fullPath)) {
        throw "The final QA output path escaped its root: '$relative'"
      }
      $locks.Add((Open-ReleaseArtifactReadLock -Path $fullPath -Label "Final QA output '$relative'"))
    }

    $inventory = Get-QaDirectoryInventory -Path $OutputRoot -Label 'The final QA output payload'
    $actualPaths = @($inventory.Files | ForEach-Object path)
    $expectedPaths = @($expected.Keys)
    [System.Array]::Sort($actualPaths, [System.StringComparer]::OrdinalIgnoreCase)
    [System.Array]::Sort($expectedPaths, [System.StringComparer]::OrdinalIgnoreCase)
    if (($actualPaths -join "`n") -cne ($expectedPaths -join "`n")) {
      throw 'The final QA output contains a missing or unexpected file.'
    }
    $actualDirectories = @($inventory.Directories)
    $wantedDirectories = @($expectedDirectories)
    [System.Array]::Sort($actualDirectories, [System.StringComparer]::OrdinalIgnoreCase)
    [System.Array]::Sort($wantedDirectories, [System.StringComparer]::OrdinalIgnoreCase)
    if (($actualDirectories -join "`n") -cne ($wantedDirectories -join "`n")) {
      throw 'The final QA output contains a missing or unexpected directory.'
    }
    foreach ($file in $inventory.Files) {
      $entry = $expected[$file.path]
      if ([long]$file.bytes -ne [long]$entry.Bytes -or [string]$file.sha256 -cne [string]$entry.Sha256) {
        throw "The final QA output changed bytes for '$($file.path)'."
      }
    }
    return [pscustomobject]@{ Inventory = $inventory; Locks = $locks }
  } catch {
    foreach ($lock in $locks) { $lock.Dispose() }
    throw
  }
}

Assert-QaLabel -Value $Label
if ([string]::IsNullOrWhiteSpace($LocalIdentifier)) {
  $LocalIdentifier = "local.codehangar.qa-local-$Label"
}
if ([string]::IsNullOrWhiteSpace($ConnectorIdentifier)) {
  $ConnectorIdentifier = "local.codehangar.qa-connector-$Label"
}
Assert-QaIdentifier -Value $LocalIdentifier -ParameterName '-LocalIdentifier'
Assert-QaIdentifier -Value $ConnectorIdentifier -ParameterName '-ConnectorIdentifier'
if ($LocalIdentifier -ceq $ConnectorIdentifier) { throw 'The Local and Connector QA identifiers must be different.' }
$ExpectedValidationReceiptSha256 = $ExpectedValidationReceiptSha256.ToLowerInvariant()
if ($ExpectedValidationReceiptSha256 -cnotmatch '^[0-9a-f]{64}$') {
  throw '-ExpectedValidationReceiptSha256 must be exactly 64 hexadecimal characters.'
}
$ExpectedJevLiveReceiptSha256 = $ExpectedJevLiveReceiptSha256.ToLowerInvariant()
if ($ExpectedJevLiveReceiptSha256 -cnotmatch '^[0-9a-f]{64}$') {
  throw '-ExpectedJevLiveReceiptSha256 must be exactly 64 hexadecimal characters.'
}

$repoRoot = [System.IO.Path]::GetFullPath((Split-Path -Parent $PSScriptRoot))
$desktopRoot = Join-Path $repoRoot 'apps\desktop'
$validationReceiptInputPath = if ([System.IO.Path]::IsPathFullyQualified($ValidationReceiptPath)) {
  [System.IO.Path]::GetFullPath($ValidationReceiptPath)
} else {
  [System.IO.Path]::GetFullPath((Join-Path $repoRoot $ValidationReceiptPath))
}
$jevLiveReceiptInputPath = if ([System.IO.Path]::IsPathFullyQualified($JevLiveReceiptPath)) {
  [System.IO.Path]::GetFullPath($JevLiveReceiptPath)
} else {
  [System.IO.Path]::GetFullPath((Join-Path $repoRoot $JevLiveReceiptPath))
}
if ([System.IO.Path]::GetFileName($jevLiveReceiptInputPath) -cne 'jev-live-receipt.json') {
  throw '-JevLiveReceiptPath must name the canonical jev-live-receipt.json file.'
}
$jevLiveLogInputPath = Join-Path ([System.IO.Path]::GetDirectoryName($jevLiveReceiptInputPath)) 'jev-live-smoke.log'
$jevRunnerPath = Join-Path $repoRoot 'scripts\run-jev-live-smoke.ps1'
$acceptanceRoot = Join-Path $repoRoot '.local\acceptance'
$outputRoot = Join-Path $acceptanceRoot $Label
$lockFile = Join-Path $repoRoot 'Cargo.lock'
$npmLockFile = Join-Path $repoRoot 'package-lock.json'
$packagingLock = $null
$toolchainCustody = $null
$releaseSourceSnapshot = $null
$buildInputCustody = $null
$buildConfigCustody = $null
$validationInputCustody = $null
$validationReceipt = $null
$copiedValidationReceipt = $null
$finalizationReceipt = $null
$readyCustody = $null
$readyEvidence = $null
$artifactReadLocks = [System.Collections.Generic.List[System.IDisposable]]::new()
$sourceReadLocks = @()
$jevInputCustody = $null
$jevLiveBundle = $null
$copiedJevLiveBundle = $null
$finalCopiedJevLiveBundle = $null
$qaPairFinalized = $false
$qaEnvironmentNames = @(
  'CARGO_HOME', 'RUSTUP_HOME', 'RUSTUP_TOOLCHAIN', 'RUSTC', 'RUSTC_WRAPPER',
  'RUSTC_WORKSPACE_WRAPPER', 'RUSTFLAGS', 'RUSTDOCFLAGS', 'CARGO_ENCODED_RUSTFLAGS',
  'CARGO_TARGET_DIR', 'CARGO_NET_OFFLINE', 'CARGO_INCREMENTAL', 'CARGO_TERM_COLOR',
  'CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER', 'CC', 'CXX', 'AR',
  'CC_X86_64_PC_WINDOWS_MSVC', 'CXX_X86_64_PC_WINDOWS_MSVC', 'AR_X86_64_PC_WINDOWS_MSVC',
  'RC', 'INCLUDE', 'LIB', 'LIBPATH', 'VCINSTALLDIR', 'VCToolsInstallDir',
  'WindowsSdkDir', 'WindowsSDKVersion', 'UniversalCRTSdkDir', 'UCRTVersion', 'PATH',
  'LOCALAPPDATA', 'TEMP', 'TMP',
  'npm_config_cache', 'npm_config_offline', 'npm_config_audit', 'npm_config_fund',
  'npm_config_userconfig', 'npm_config_globalconfig'
)
$qaPriorEnvironment = @{}
foreach ($name in $qaEnvironmentNames) {
  $qaPriorEnvironment[$name] = [pscustomobject]@{
    Exists = Test-Path -LiteralPath "Env:\$name"
    Value = [System.Environment]::GetEnvironmentVariable($name, 'Process')
  }
}

Assert-FixedLocalPathChain -Path $repoRoot -Label 'The QA-pair worktree' -RequireExisting

try {
  $packagingLock = Enter-WorktreePackagingLock -RepoRoot $repoRoot
  $toolchainCustody = Open-CodeHangarReleaseToolchainCustody -RepoRoot $repoRoot
  $toolchain = Get-CodeHangarReleaseToolchain -RepoRoot $repoRoot
  [void](Assert-CodeHangarReleaseToolchainCustodyState -Custody $toolchainCustody `
      -Toolchain $toolchain -Label 'The QA-pair validation toolchain before source capture')
  $rustTarget = Get-CodeHangarHostTargetTriple -RustcPath $toolchain.Rustc
  $head = Get-CodeHangarCleanSourceCommit -RepoRoot $repoRoot -Label 'QA-pair source'
  $branch = Invoke-QaGitText -RepoRoot $repoRoot -GitExecutable $toolchain.Git -Arguments @('branch', '--show-current') -Label 'Git branch query'
  if ([string]::IsNullOrWhiteSpace($branch)) { $branch = '(detached)' }
  $tree = Invoke-QaGitText -RepoRoot $repoRoot -GitExecutable $toolchain.Git -Arguments @('rev-parse', 'HEAD^{tree}') -Label 'Git tree query'
  if ($tree -cnotmatch '^[0-9a-fA-F]{40,64}$') { throw "Git returned an invalid source tree: '$tree'" }
  $tree = $tree.ToLowerInvariant()
  $initialSnapshot = Get-QaTrackedSnapshot -RepoRoot $repoRoot -GitExecutable $toolchain.Git
  $jevRunnerSnapshotRecords = @($initialSnapshot.Files | Where-Object { $_.path -ceq 'scripts/run-jev-live-smoke.ps1' })
  if ($jevRunnerSnapshotRecords.Count -ne 1) {
    throw 'The Jev live runner must be exactly one tracked source file.'
  }
  $jevRunnerSnapshotRecord = $jevRunnerSnapshotRecords[0]
  $ownerCliHelperSnapshotRecords = @($initialSnapshot.Files | Where-Object { $_.path -ceq 'scripts/owner-cli-acceptance.ps1' })
  if ($ownerCliHelperSnapshotRecords.Count -ne 1) {
    throw 'The owner CLI acceptance helper must be exactly one tracked source file.'
  }
  $ownerCliHelperSnapshotRecord = $ownerCliHelperSnapshotRecords[0]
  $sourceReadLocks = @(Open-QaTrackedSnapshotReadLocks -RepoRoot $repoRoot -Snapshot $initialSnapshot)
  if ($sourceReadLocks.Count -ne $initialSnapshot.Count) {
    throw 'The tracked source read-lock set is incomplete.'
  }
  Assert-QaCliCredentialBindingSources -RepoRoot $repoRoot
  $cargoLockSha256 = (Get-FileHash -LiteralPath $lockFile -Algorithm SHA256).Hash.ToLowerInvariant()
  $npmLockSha256 = (Get-FileHash -LiteralPath $npmLockFile -Algorithm SHA256).Hash.ToLowerInvariant()
  $validationExpectedBinding = Get-QaCurrentValidationBinding `
    -RepoRoot $repoRoot `
    -Toolchain $toolchain `
    -Head $head `
    -Tree $tree `
    -Branch $branch `
    -Snapshot $initialSnapshot `
    -PackageLockSha256 $npmLockSha256 `
    -CargoLockSha256 $cargoLockSha256
  $validationBundle = Open-QaValidationInputBundle `
    -Path $validationReceiptInputPath `
    -ExpectedBinding $validationExpectedBinding `
    -ExpectedReceiptSha256 $ExpectedValidationReceiptSha256
  $validationReceipt = $validationBundle.Receipt
  $validationInputCustody = $validationBundle.Custody
  $inheritedSensitiveMaterial = @(
    Get-QaSensitiveEnvironmentMaterial -Environment ([System.Environment]::GetEnvironmentVariables())
  )
  Assert-QaEvidenceExcludesSensitiveMaterial `
    -Name 'validationReceipt' `
    -Bytes $validationReceipt.Bytes `
    -SensitiveMaterial $inheritedSensitiveMaterial
  foreach ($evidenceName in @('localCi', 'connectorBuild', 'npmAuditVulnerabilities', 'cargoAuditVulnerabilities')) {
    $inputEvidence = $validationReceipt.EvidenceFiles.PSObject.Properties[$evidenceName].Value
    Assert-QaEvidenceExcludesSensitiveMaterial `
      -Name $evidenceName `
      -Bytes $inputEvidence.Bytes `
      -SensitiveMaterial $inheritedSensitiveMaterial
  }
  $jevInputCustody = Open-CodeHangarExactFileCustody `
    -Schema 'codehangar/jev-live-input-custody/1' `
    -Label 'The exact Jev live input bundle' `
    -Files @(
      [pscustomobject]@{ Name = 'jev_receipt'; Path = $jevLiveReceiptInputPath; Label = 'The canonical Jev live receipt input' },
      [pscustomobject]@{ Name = 'jev_log'; Path = $jevLiveLogInputPath; Label = 'The canonical Jev live smoke log input' }
    )
  $jevInputEvidence = Get-QaExactFileCustodyEvidence `
    -Custody $jevInputCustody -Label 'The exact Jev live input bundle before verification'
  [void](Assert-QaExpectedJevReceiptHash `
      -ActualSha256 ([string]$jevInputEvidence.members.jev_receipt.sha256) `
      -ExpectedSha256 $ExpectedJevLiveReceiptSha256 `
      -Label 'The canonical Jev live receipt input')

  # This is a separate process on purpose: only the tracked runner owns the
  # complete current-source/tool/artifact verification contract for live Jev
  # evidence. It runs before any output path is created.
  $trustedPwsh = Resolve-CodeHangarReleaseExecutable -Name 'pwsh' -RepoRoot $repoRoot -RequireAuthenticode
  if ((Get-FileHash -LiteralPath $trustedPwsh -Algorithm SHA256).Hash.ToLowerInvariant() -cne
      [string]$validationExpectedBinding.pwshSha256) {
    throw 'The explicitly resolved Jev verification PowerShell disagrees with the validation receipt binding.'
  }
  $jevVerification = Invoke-QaJevReceiptVerification `
    -PwshPath $trustedPwsh `
    -ExpectedPwshSha256 ([string]$validationExpectedBinding.pwshSha256) `
    -RunnerPath $jevRunnerPath `
    -ExpectedRunnerSha256 ([string]$jevRunnerSnapshotRecord.sha256) `
    -ReceiptPath $jevLiveReceiptInputPath `
    -ExpectedReceiptSha256 $ExpectedJevLiveReceiptSha256 `
    -RepoRoot $repoRoot `
    -TimeoutMilliseconds 180000 `
    -MaximumStdoutBytes 16384 `
    -MaximumStderrBytes 16384
  if ($jevVerification.sourceHead -cne $head -or $jevVerification.sourceTree -cne $tree) {
    throw 'The tracked Jev verifier did not bind the current QA-pair source HEAD and tree.'
  }
  if ($jevVerification.runnerSha256 -cne [string]$jevRunnerSnapshotRecord.sha256) {
    throw 'The executed Jev verifier does not match the tracked source snapshot bytes.'
  }
  $jevLiveBundle = Read-QaJevLiveBundle `
    -ReceiptPath $jevLiveReceiptInputPath `
    -LogPath $jevLiveLogInputPath `
    -ExpectedHead $head `
    -ExpectedTree $tree `
    -ExpectedBranch $branch `
    -ExpectedSnapshot $initialSnapshot `
    -ExpectedValidationReceipt $validationReceipt `
    -ExpectedReceiptSha256 $ExpectedJevLiveReceiptSha256 `
    -ExpectedLogSha256 $jevVerification.logSha256
  if ($jevLiveBundle.Result.resolvedModel -cne $jevVerification.resolvedModel -or
      $jevLiveBundle.Result.provider -cne $jevVerification.provider -or
      $jevLiveBundle.Result.endpoint -cne $jevVerification.endpoint -or
      $jevLiveBundle.Result.requestedModel -cne $jevVerification.requestedModel -or
      $jevLiveBundle.Result.choice -cne $jevVerification.choice) {
    throw 'The Jev live receipt result disagrees with the tracked verifier output.'
  }
  [void](Assert-CodeHangarExactFileCustodyState `
      -Custody $jevInputCustody -Label 'The exact Jev live input bundle after semantic verification')

  $releaseSourceSnapshot = New-CodeHangarReleaseSourceSnapshot `
    -SourceRepoRoot $repoRoot `
    -SourceCommit $head `
    -GitExecutable $toolchainCustody.Git
  $buildRepoRoot = [string]$releaseSourceSnapshot.RepoRoot
  $buildDesktopRoot = Join-Path $buildRepoRoot 'apps\desktop'
  $targetRoot = Initialize-CodeHangarOfflinePackagingEnvironment -RepoRoot $buildRepoRoot
  $env:npm_config_audit = 'false'
  $env:npm_config_fund = 'false'
  $npmMaterializationConfiguration = Initialize-CodeHangarReleaseNpmConfiguration `
    -Snapshot $releaseSourceSnapshot
  $dependencyToolchain = Get-CodeHangarReleaseToolchain -RepoRoot $buildRepoRoot
  [void](Assert-CodeHangarReleaseToolchainCustodyState -Custody $toolchainCustody `
      -Toolchain $dependencyToolchain -Label 'The QA-pair toolchain before dependency materialization')

  if (-not (Test-Path -LiteralPath $acceptanceRoot)) {
    [void][System.IO.Directory]::CreateDirectory($acceptanceRoot)
  }
  Assert-FixedLocalPathChain -Path $acceptanceRoot -Label 'The QA acceptance root' -RequireExisting
  [void](New-QaOutputDirectory -Path $outputRoot)
  $localOutput = Join-Path $outputRoot 'local'
  $connectorOutput = Join-Path $outputRoot 'connector'
  [void](New-QaOutputDirectory -Path $localOutput)
  [void](New-QaOutputDirectory -Path $connectorOutput)
  $ownerCliHelperPath = Join-Path $outputRoot 'owner-cli-acceptance.ps1'
  $ownerCliHelperEvidence = Copy-QaNewFile `
    -SourcePath (Join-Path $buildRepoRoot 'scripts\owner-cli-acceptance.ps1') `
    -DestinationPath $ownerCliHelperPath `
    -Label 'Owner CLI acceptance helper' `
    -ExpectedSha256 ([string]$ownerCliHelperSnapshotRecord.sha256)
  $syntheticTestProjectPath = Join-Path $outputRoot 'synthetic-test-project'
  $syntheticTestProject = New-QaSyntheticTestProject -Path $syntheticTestProjectPath

  $snapshotPath = Join-Path $outputRoot 'source-snapshot.json'
  Write-QaNewJson -Path $snapshotPath -Depth 8 -Value ([ordered]@{
      schema = 'codehangar/qa-source-snapshot/1'
      createdAtUtc = [DateTimeOffset]::UtcNow.ToString('o')
      branch = $branch
      head = $head
      tree = $tree
      trackedFileCount = $initialSnapshot.Count
      trackedFilesSha256 = $initialSnapshot.TrackedFilesSha256
      files = @($initialSnapshot.Files)
    })
  $sourceSnapshotSha256 = (Get-FileHash -LiteralPath $snapshotPath -Algorithm SHA256).Hash.ToLowerInvariant()
  $validationEvidenceOutput = Join-Path $outputRoot 'validation-evidence'
  [void](New-QaOutputDirectory -Path $validationEvidenceOutput)
  $validationReceiptCopyPath = Join-Path $validationEvidenceOutput 'validation-receipt.json'
  [void](Copy-QaNewFile -SourceCustody $validationInputCustody -CustodyName 'validation_receipt' `
      -DestinationPath $validationReceiptCopyPath -Label 'Copied QA validation receipt')
  $copiedValidationEvidence = [ordered]@{}
  $validationCustodyNames = [ordered]@{
    localCi = 'local_ci'
    connectorBuild = 'connector_build'
    npmAuditVulnerabilities = 'npm_audit_vulnerabilities'
    cargoAuditVulnerabilities = 'cargo_audit_vulnerabilities'
  }
  foreach ($evidenceName in $validationCustodyNames.Keys) {
    $inputEvidence = $validationReceipt.EvidenceFiles.PSObject.Properties[$evidenceName].Value
    $destination = Join-Path $validationEvidenceOutput $inputEvidence.FileName
    [void](Copy-QaNewFile -SourceCustody $validationInputCustody `
        -CustodyName ([string]$validationCustodyNames[$evidenceName]) `
        -DestinationPath $destination -Label "Copied QA validation evidence for $evidenceName")
    $copiedEvidence = Get-QaStableFileEvidence -Path $destination -Label "Copied QA validation evidence for $evidenceName"
    if ($copiedEvidence.Sha256 -cne $inputEvidence.Sha256 -or
        $copiedEvidence.Length -ne $inputEvidence.Length) {
      throw "The copied QA validation evidence for $evidenceName changed bytes."
    }
    $copiedValidationEvidence[$evidenceName] = [ordered]@{
      sourceFileName = $inputEvidence.FileName
      path = Get-QaRelativePath -Base $outputRoot -Path $copiedEvidence.Path
      bytes = $copiedEvidence.Length
      sha256 = $copiedEvidence.Sha256
      contentContract = $inputEvidence.ContentContract
    }
  }
  # The toolchain read at the start, before the build snapshot took over CARGO_TARGET_DIR.
  $copiedValidationReceipt = Read-QaValidationReceipt `
    -Path $validationReceiptCopyPath `
    -ExpectedBinding (Get-QaCurrentValidationBinding `
      -RepoRoot $repoRoot `
      -Toolchain $toolchain `
      -Head $head `
      -Tree $tree `
      -Branch $branch `
      -Snapshot (Get-QaTrackedSnapshot -RepoRoot $repoRoot -GitExecutable $toolchain.Git) `
      -PackageLockSha256 ((Get-FileHash -LiteralPath $npmLockFile -Algorithm SHA256).Hash.ToLowerInvariant()) `
      -CargoLockSha256 ((Get-FileHash -LiteralPath $lockFile -Algorithm SHA256).Hash.ToLowerInvariant()))
  if ($copiedValidationReceipt.Sha256 -cne $validationReceipt.Sha256) {
    throw 'The copied QA validation receipt changed bytes.'
  }
  $jevLiveReceiptCopyPath = Join-Path $validationEvidenceOutput 'jev-live-receipt.json'
  $jevLiveLogCopyPath = Join-Path $validationEvidenceOutput 'jev-live-smoke.log'
  Write-QaNewBytes -Path $jevLiveReceiptCopyPath -Bytes $jevLiveBundle.ReceiptBytes
  Write-QaNewBytes -Path $jevLiveLogCopyPath -Bytes $jevLiveBundle.LogBytes
  $copiedJevLiveBundle = Read-QaJevLiveBundle `
    -ReceiptPath $jevLiveReceiptCopyPath `
    -LogPath $jevLiveLogCopyPath `
    -ExpectedHead $head `
    -ExpectedTree $tree `
    -ExpectedBranch $branch `
    -ExpectedSnapshot $initialSnapshot `
    -ExpectedValidationReceipt $copiedValidationReceipt `
    -ExpectedReceiptSha256 $jevLiveBundle.ReceiptSha256 `
    -ExpectedLogSha256 $jevLiveBundle.LogSha256
  foreach ($buffer in @(
      $jevLiveBundle.ReceiptBytes,
      $jevLiveBundle.LogBytes,
      $copiedJevLiveBundle.ReceiptBytes,
      $copiedJevLiveBundle.LogBytes
    )) {
    if ($null -ne $buffer) { [System.Array]::Clear($buffer, 0, $buffer.Length) }
  }

  $localConfigPath = Join-Path $outputRoot 'qa-local.conf.json'
  $connectorConfigPath = Join-Path $outputRoot 'qa-connector.conf.json'
  Write-QaNewJson -Path $localConfigPath -Value ([ordered]@{
      productName = "Code Hangar Local QA ($Label)"
      identifier = $LocalIdentifier
      app = [ordered]@{ windows = @() }
      bundle = [ordered]@{ active = $false; externalBin = @() }
    })
  Write-QaNewJson -Path $connectorConfigPath -Value ([ordered]@{
      productName = "Code Hangar AI Connector QA ($Label)"
      identifier = $ConnectorIdentifier
      app = [ordered]@{ windows = @() }
      bundle = [ordered]@{ active = $false; externalBin = @() }
    })
  $localConfigSha256 = (Get-FileHash -LiteralPath $localConfigPath -Algorithm SHA256).Hash.ToLowerInvariant()
  $connectorConfigSha256 = (Get-FileHash -LiteralPath $connectorConfigPath -Algorithm SHA256).Hash.ToLowerInvariant()
  $npmUserConfigPath = Join-Path $outputRoot 'empty-npmrc'
  Write-QaNewText -Path $npmUserConfigPath -Text "# Intentionally empty: QA builds are offline and must not inherit user or global npm credentials.`n"
  $npmUserConfigSha256 = (Get-FileHash -LiteralPath $npmUserConfigPath -Algorithm SHA256).Hash.ToLowerInvariant()
  $script:QaNpmUserConfigPath = [string]$npmMaterializationConfiguration.UserConfig
  $localConfigArgument = Get-QaRelativePath -Base $buildDesktopRoot -Path $localConfigPath
  $connectorConfigArgument = Get-QaRelativePath -Base $buildDesktopRoot -Path $connectorConfigPath

  $npmCli = [string]$toolchainCustody.NpmCli
  Assert-RegularReleaseFile -Path $npmCli -Label 'The npm CLI entry point' | Out-Null
  if (Test-CodeHangarPathInside -Parent $repoRoot -Child $npmCli) { throw 'The npm CLI must resolve outside the worktree.' }
  $npmCliSha256 = (Get-FileHash -LiteralPath $npmCli -Algorithm SHA256).Hash.ToLowerInvariant()
  $npmChildEnvironment = New-QaPolicyChildEnvironment `
    -ExecutablePaths @($dependencyToolchain.Node) `
    -TemporaryDirectory ([string]$npmMaterializationConfiguration.Cache) `
    -LocalAppDataDirectory ([string]$npmMaterializationConfiguration.Root) `
    -AdditionalEnvironment ([ordered]@{
        npm_config_userconfig = [string]$npmMaterializationConfiguration.UserConfig
        npm_config_globalconfig = [string]$npmMaterializationConfiguration.GlobalConfig
        npm_config_cache = [string]$npmMaterializationConfiguration.Cache
      })
  $buildConfigCustody = Open-CodeHangarExactFileCustody `
    -Schema 'codehangar/qa-pair-generated-build-inputs/1' `
    -Label 'The exact generated QA-pair build inputs' `
    -Files @(
      [pscustomobject]@{ Name = 'local_tauri_config'; Path = $localConfigPath; Label = 'The exact Local QA Tauri config' },
      [pscustomobject]@{ Name = 'connector_tauri_config'; Path = $connectorConfigPath; Label = 'The exact Connector QA Tauri config' },
      [pscustomobject]@{ Name = 'npm_config_evidence'; Path = $npmUserConfigPath; Label = 'The recorded empty QA npm config' },
      [pscustomobject]@{ Name = 'npm_user_config'; Path = $npmMaterializationConfiguration.UserConfig; Label = 'The exact isolated npm user config' },
      [pscustomobject]@{ Name = 'npm_global_config'; Path = $npmMaterializationConfiguration.GlobalConfig; Label = 'The exact isolated npm global config' }
    )
  $npmBuild = Invoke-QaLoggedCommand `
    -Name 'npmCi' `
    -FilePath $dependencyToolchain.Node `
    -Arguments (@($npmCli) + @(
        'ci', '--offline', '--ignore-scripts', '--no-audit', '--no-fund',
        '--cache', ([string]$npmMaterializationConfiguration.Cache),
        '--userconfig', ([string]$npmMaterializationConfiguration.UserConfig),
        '--globalconfig', ([string]$npmMaterializationConfiguration.GlobalConfig)
      )) `
    -WorkingDirectory $buildRepoRoot `
    -LogPath (Join-Path $outputRoot 'npm-ci.log') `
    -RepoRoot $buildRepoRoot `
    -OutputRoot $outputRoot `
    -TimeoutMilliseconds 1200000 `
    -MaximumStdoutBytes 16777216 `
    -MaximumStderrBytes 16777216 `
    -AllowedEnvironment $npmChildEnvironment

  [void](Complete-CodeHangarReleaseSourceDependencies -Snapshot $releaseSourceSnapshot)
  [void](Assert-CodeHangarReleaseSourceSnapshotState -Snapshot $releaseSourceSnapshot `
      -Label 'The dependency-locked QA-pair source')
  $buildInputCustody = Initialize-CodeHangarReleaseBuildInputCustody `
    -Snapshot $releaseSourceSnapshot `
    -Toolchain $dependencyToolchain `
    -ToolchainCustody $toolchainCustody
  $buildChildEnvironment = $buildInputCustody.BoundEnvironment
  if (@($buildChildEnvironment.Keys | Where-Object { [string]$_ -ieq 'CODE_HANGAR_CLI_QA_IDENTIFIER' }).Count -gt 0) {
    throw 'The common QA build environment must not contain a Connector CLI identifier override.'
  }
  $cliBuildEnvironment = [System.Collections.Generic.Dictionary[string,string]]::new(
    [System.StringComparer]::OrdinalIgnoreCase
  )
  foreach ($entry in $buildChildEnvironment.GetEnumerator()) {
    $cliBuildEnvironment.Add([string]$entry.Key, [string]$entry.Value)
  }
  $cliBuildEnvironment.Add('CODE_HANGAR_CLI_QA_IDENTIFIER', $ConnectorIdentifier)
  $buildToolchain = Get-CodeHangarReleaseToolchain -RepoRoot $buildRepoRoot
  [void](Assert-CodeHangarReleaseToolchainCustodyState -Custody $toolchainCustody `
      -Toolchain $buildToolchain -Label 'The QA-pair toolchain after build-input isolation')
  [void](Assert-CodeHangarReleaseBuildInputCustodyState -Custody $buildInputCustody `
      -Label 'The QA-pair build inputs before artifact production')
  [void](Assert-CodeHangarExactFileCustodyState -Custody $buildConfigCustody `
      -Label 'The generated QA-pair build inputs before artifact production')

  $tauriCli = Join-Path $buildRepoRoot 'node_modules\@tauri-apps\cli\tauri.js'
  Assert-RegularReleaseFile -Path $tauriCli -Label 'The locked Tauri CLI entry point' | Out-Null
  $tauriCliSha256 = (Get-FileHash -LiteralPath $tauriCli -Algorithm SHA256).Hash.ToLowerInvariant()
  $packageLock = Get-Content -LiteralPath (Join-Path $buildRepoRoot 'package-lock.json') -Raw | ConvertFrom-Json -AsHashtable
  $sourceMapLock = $packageLock['packages']['node_modules/source-map-js']
  if ($null -eq $sourceMapLock -or [string]$sourceMapLock['version'] -cnotmatch '^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$') {
    throw 'package-lock.json does not contain an exact node_modules/source-map-js version.'
  }
  $sourceMapPackagePath = Join-Path $buildRepoRoot 'node_modules\source-map-js\package.json'
  Assert-RegularReleaseFile -Path $sourceMapPackagePath -Label 'The installed source-map-js package manifest' | Out-Null
  $sourceMapPackageSha256 = (Get-FileHash -LiteralPath $sourceMapPackagePath -Algorithm SHA256).Hash.ToLowerInvariant()
  $sourceMapInstalled = Get-Content -LiteralPath $sourceMapPackagePath -Raw | ConvertFrom-Json
  if ([string]$sourceMapInstalled.version -cne [string]$sourceMapLock['version']) {
    throw "source-map-js lock/install mismatch: $($sourceMapLock['version']) != $($sourceMapInstalled.version)"
  }

  $localBuildRun = Invoke-QaLoggedCommand `
    -Name 'local' `
    -FilePath $buildToolchain.Node `
    -Arguments @(
      $tauriCli, 'build', '--debug', '--no-bundle', '--no-sign', '--ci',
      '--features', 'mutation', '--config', $localConfigArgument,
      '--', '--locked', '--offline'
    ) `
    -WorkingDirectory $buildDesktopRoot `
    -LogPath (Join-Path $outputRoot 'build-local.log') `
    -RepoRoot $buildRepoRoot `
    -OutputRoot $outputRoot `
    -TimeoutMilliseconds 2700000 `
    -MaximumStdoutBytes 33554432 `
    -MaximumStderrBytes 33554432 `
    -AllowedEnvironment $buildChildEnvironment `
    -ProducedFilesSchema 'codehangar/qa-pair-local-target/1' `
    -ProducedFiles @([pscustomobject]@{
        Name = 'local_desktop'; Path = (Join-Path $targetRoot 'debug\code-hangar-desktop.exe'); Label = 'The exact built Local QA desktop'
      })
  $localBuild = $localBuildRun.Record
  try {
    $localArtifact = Assert-QaUnsignedArtifact `
      -Edition 'Local' -SourceCustody $localBuildRun.Custody -CustodyName 'local_desktop' `
      -DestinationPath (Join-Path $localOutput 'code-hangar-desktop.exe') `
      -OutputRoot $outputRoot -Features @('mutation')
  } finally {
    Close-CodeHangarExactFileCustody -Custody $localBuildRun.Custody
  }
  $artifactReadLocks.Add((Open-ReleaseArtifactReadLock `
      -Path (Join-Path $localOutput 'code-hangar-desktop.exe') -Label 'The exact Local QA output'))

  $mcpBuildRun = Invoke-QaLoggedCommand `
    -Name 'connectorMcp' `
    -FilePath $buildToolchain.Cargo `
    -Arguments @('build', '--locked', '--offline', '-p', 'code-hangar-mcp') `
    -WorkingDirectory $buildRepoRoot `
    -LogPath (Join-Path $outputRoot 'build-mcp.log') `
    -RepoRoot $buildRepoRoot `
    -OutputRoot $outputRoot `
    -TimeoutMilliseconds 2700000 `
    -MaximumStdoutBytes 33554432 `
    -MaximumStderrBytes 33554432 `
    -AllowedEnvironment $buildChildEnvironment `
    -ProducedFilesSchema 'codehangar/qa-pair-mcp-target/1' `
    -ProducedFiles @([pscustomobject]@{
        Name = 'connector_mcp'; Path = (Join-Path $targetRoot 'debug\code-hangar-mcp.exe'); Label = 'The exact built Connector MCP QA executable'
      })
  $mcpBuild = $mcpBuildRun.Record
  try {
    $mcpArtifact = Assert-QaUnsignedArtifact `
      -Edition 'ConnectorMcp' -SourceCustody $mcpBuildRun.Custody -CustodyName 'connector_mcp' `
      -DestinationPath (Join-Path $connectorOutput 'code-hangar-mcp.exe') `
      -OutputRoot $outputRoot
  } finally {
    Close-CodeHangarExactFileCustody -Custody $mcpBuildRun.Custody
  }
  $artifactReadLocks.Add((Open-ReleaseArtifactReadLock `
      -Path (Join-Path $connectorOutput 'code-hangar-mcp.exe') -Label 'The exact Connector MCP QA output'))

  $cliBuildRun = Invoke-QaLoggedCommand `
    -Name 'connectorCli' `
    -FilePath $buildToolchain.Cargo `
    -Arguments @('build', '--locked', '--offline', '-p', 'code-hangar-cli', '--features', 'qa-identifier') `
    -WorkingDirectory $buildRepoRoot `
    -LogPath (Join-Path $outputRoot 'build-cli.log') `
    -RepoRoot $buildRepoRoot `
    -OutputRoot $outputRoot `
    -TimeoutMilliseconds 2700000 `
    -MaximumStdoutBytes 33554432 `
    -MaximumStderrBytes 33554432 `
    -AllowedEnvironment $cliBuildEnvironment `
    -ProducedFilesSchema 'codehangar/qa-pair-cli-target/1' `
    -ProducedFiles @([pscustomobject]@{
        Name = 'connector_cli'; Path = (Join-Path $targetRoot 'debug\code-hangar.exe'); Label = 'The exact built Connector CLI QA executable'
      })
  $cliBuild = $cliBuildRun.Record
  $cliBuild | Add-Member -NotePropertyName compileTimeBrokerIdentifier -NotePropertyValue $ConnectorIdentifier
  $cliBuild | Add-Member -NotePropertyName compileTimeBindingFeature -NotePropertyValue 'qa-identifier'
  try {
    $cliArtifact = Assert-QaUnsignedArtifact `
      -Edition 'ConnectorCli' -SourceCustody $cliBuildRun.Custody -CustodyName 'connector_cli' `
      -DestinationPath (Join-Path $connectorOutput 'code-hangar.exe') `
      -OutputRoot $outputRoot
  } finally {
    Close-CodeHangarExactFileCustody -Custody $cliBuildRun.Custody
  }
  $artifactReadLocks.Add((Open-ReleaseArtifactReadLock `
      -Path (Join-Path $connectorOutput 'code-hangar.exe') -Label 'The exact Connector CLI QA output'))
  $cliBinding = Get-QaCliBrokerBinding `
    -CliPath (Join-Path $connectorOutput 'code-hangar.exe') `
    -ExpectedCliSha256 ([string]$cliArtifact.sha256) `
    -ExpectedIdentifier $ConnectorIdentifier `
    -AllowedEnvironment $buildChildEnvironment
  $cliArtifact | Add-Member -NotePropertyName brokerBinding -NotePropertyValue $cliBinding

  $connectorBuildRun = Invoke-QaLoggedCommand `
    -Name 'connector' `
    -FilePath $buildToolchain.Node `
    -Arguments @(
      $tauriCli, 'build', '--debug', '--no-bundle', '--no-sign', '--ci',
      '--features', 'agent_automation',
      '--config', 'src-tauri/tauri.connector.conf.json',
      '--config', $connectorConfigArgument,
      '--', '--locked', '--offline'
    ) `
    -WorkingDirectory $buildDesktopRoot `
    -LogPath (Join-Path $outputRoot 'build-connector.log') `
    -RepoRoot $buildRepoRoot `
    -OutputRoot $outputRoot `
    -TimeoutMilliseconds 2700000 `
    -MaximumStdoutBytes 33554432 `
    -MaximumStderrBytes 33554432 `
    -AllowedEnvironment $buildChildEnvironment `
    -ProducedFilesSchema 'codehangar/qa-pair-connector-target/1' `
    -ProducedFiles @([pscustomobject]@{
        Name = 'connector_desktop'; Path = (Join-Path $targetRoot 'debug\code-hangar-desktop.exe'); Label = 'The exact built Connector QA desktop'
      })
  $connectorBuild = $connectorBuildRun.Record
  try {
    $connectorArtifact = Assert-QaUnsignedArtifact `
      -Edition 'Connector' -SourceCustody $connectorBuildRun.Custody -CustodyName 'connector_desktop' `
      -DestinationPath (Join-Path $connectorOutput 'code-hangar-desktop.exe') `
      -OutputRoot $outputRoot -Features @('agent_automation')
  } finally {
    Close-CodeHangarExactFileCustody -Custody $connectorBuildRun.Custody
  }
  $artifactReadLocks.Add((Open-ReleaseArtifactReadLock `
      -Path (Join-Path $connectorOutput 'code-hangar-desktop.exe') -Label 'The exact Connector QA output'))
  if ($connectorArtifact.sha256 -ceq $localArtifact.sha256) {
    throw 'The Local and Connector desktop artifacts are byte-identical; edition separation was not proved.'
  }
  [void](Assert-CodeHangarReleaseSourceSnapshotState -Snapshot $releaseSourceSnapshot `
      -Label 'The QA-pair source after all builds')
  [void](Assert-CodeHangarReleaseBuildInputCustodyState -Custody $buildInputCustody `
      -Label 'The QA-pair build inputs after all builds')
  [void](Assert-CodeHangarExactFileCustodyState -Custody $buildConfigCustody `
      -Label 'The generated QA-pair build inputs after all builds')
  [void](Assert-QaValidationInputCustodyState -Custody $validationInputCustody `
      -Receipt $validationReceipt -ExpectedReceiptSha256 $ExpectedValidationReceiptSha256 `
      -Label 'The original QA validation input bundle after all builds')
  $exactToolchainEvidence = Get-QaExactFileCustodyEvidence `
    -Custody $toolchainCustody.ExactFiles -Label 'The exact QA-pair toolchain evidence'
  $generatedInputEvidence = Get-QaExactFileCustodyEvidence `
    -Custody $buildConfigCustody -Label 'The exact generated QA-pair build-input evidence'
  $buildCustodyBody = [ordered]@{
    schema = 'codehangar/qa-pair-build-custody/3'
    source = [ordered]@{
      commit = $head
      schema = 'codehangar/release-source-snapshot/1'
      fileCount = [long]$releaseSourceSnapshot.SourceTree.Count
      treeSha256 = [string]$releaseSourceSnapshot.SourceTree.Sha256
    }
    dependencies = [ordered]@{
      schema = 'codehangar/release-node-modules-snapshot/1'
      fileCount = [long]$releaseSourceSnapshot.DependencyTree.Count
      treeSha256 = [string]$releaseSourceSnapshot.DependencyTree.Sha256
    }
    exactToolchainContractSha256 = [string]$toolchainCustody.ExactFiles.ContractSha256
    exactToolchain = $exactToolchainEvidence
    validationToolchainContractSha256 = [string]$toolchain.Evidence.contract_sha256
    buildToolchainContractSha256 = [string]$buildToolchain.Evidence.contract_sha256
    buildToolchain = $buildToolchain.Evidence
    generatedInputContractSha256 = [string]$buildConfigCustody.ContractSha256
    generatedInputs = $generatedInputEvidence
    validationInputContractSha256 = [string]$validationInputCustody.ContractSha256
    buildInputs = $buildInputCustody.Evidence
  }
  $buildCustodyEvidence = [ordered]@{}
  foreach ($entry in $buildCustodyBody.GetEnumerator()) { $buildCustodyEvidence[$entry.Key] = $entry.Value }
  $buildCustodyEvidence['contractSha256'] = Get-StringSha256 -Value (
    $buildCustodyBody | ConvertTo-Json -Depth 20 -Compress
  )

  $localLauncherPath = Join-Path $localOutput 'Launch-Code-Hangar-Local-QA.cmd'
  $connectorLauncherPath = Join-Path $connectorOutput 'Launch-Code-Hangar-AI-Connector-QA.cmd'
  $launcher = "@echo off`r`nsetlocal`r`ncd /d `"%~dp0`"`r`nstart `"`" `".\code-hangar-desktop.exe`"`r`n"
  Write-QaNewText -Path $localLauncherPath -Text $launcher
  Write-QaNewText -Path $connectorLauncherPath -Text $launcher

  $ownerQuickTestPath = Join-Path $outputRoot 'OWNER-QUICK-TEST.md'
  $ownerQuickTest = @'
# Teste rápido do par QA: __QA_LABEL__

Este par é apenas para QA. Não inclui instalador, não está assinado e não substitui a aplicação instalada.

Use exclusivamente a pasta `synthetic-test-project/` incluída ao lado deste guia. O seu inventário e hashes estão em `artifacts.json`; não precisa de escolher projetos ou dados reais.

## Local

1. Abra `local/Launch-Code-Hangar-Local-QA.cmd`.
2. Confirme que a aplicação abre e que a edição Local não mostra capacidades Connector.
3. Abra **Add projects…** e escolha **Search a folder or drive**.
4. Selecione a pasta `synthetic-test-project/` que está neste output e adicione o projeto sugerido ao Code Hangar.
5. Abra o projeto na barra lateral e entre em **Project docs**. Confirme que aparecem `README.md`, `AGENTS.md` e `CONTEXT.md`.
6. Abra `CONTEXT.md`, alterne entre **Rendered** e **Source** e confirme a marca `CODEHANGAR_SYNTHETIC_PREVIEW_OK`.
7. Use **Quick open** (`Ctrl+P`) para encontrar `README.md` ou `CONTEXT.md`.

## Connector

1. Feche completamente a janela Local.
2. Confirme no Explorador que `connector/code-hangar-mcp.exe` e `connector/code-hangar.exe` estão ao lado de `connector/code-hangar-desktop.exe`; a pasta Local não deve conter nenhum destes dois executáveis Connector.
3. Numa consola aberta dentro de `connector/`, execute `.\code-hangar.exe help`. Confirme que recebe exatamente um documento JSON com `schema` igual a `codehangar/cli-response/1`, `data.schema` igual a `codehangar/cli-help/1` e a lista de comandos, sem texto adicional.
4. Abra `connector/Launch-Code-Hangar-AI-Connector-QA.cmd`.
5. Com a janela Connector aberta, execute `.\code-hangar.exe status` na mesma consola. Confirme `ok: true`, `status: "ok"` e `command: "status"` no único documento JSON devolvido.
6. Confirme que a aplicação abre. Se o projeto sintético não estiver listado nesta identidade isolada, repita os passos **Add projects…** → **Search a folder or drive** e selecione `synthetic-test-project/`.
7. Volte a abrir `CONTEXT.md` e confirme a mesma marca em **Rendered** e **Source**.

## Perfil CLI, leitura e pedido seguro

1. Espere que a leitura inicial do projeto sintético termine. Abra **Settings → AI assistance → Connected AI apps → Use Code Hangar from the command line**.
2. Use o perfil `qa-cli`, selecione apenas o projeto sintético e apenas **See project files and folders**, **See file links and cleanup findings**, **Read file contents**, **Run a cleanup check** e **Make changes and ask to delete**.
3. Escolha **Pair CLI profile**. No diálogo nativo do Windows, confirme o perfil, estas cinco permissões e o único projeto.
4. Ative **Let AI apps make changes** e deixe **Pause all AI changes** desligado. Isto só permite colocar um pedido na aplicação; a CLI não o pode aprovar nem executar.
5. Abra uma consola PowerShell nova na raiz deste par QA. O helper incluído valida o hash exato da CLI, o identifier isolado do Connector embebido na CLI, a fixture sintética, `help`, `status`, identidade/escopos, `capabilities`, projetos, navegação, leitura Markdown, inspeção, pedido de revisão e replay idempotente. Não lê o token, não aprova/rejeita pedidos e não executa limpeza:

```powershell
$qa = Get-Content -LiteralPath .\artifacts.json -Raw | ConvertFrom-Json
$cliHash = [string]$qa.artifacts.connectorCli.sha256
$brokerIdentifier = [string]$qa.artifacts.connectorCli.brokerBinding.appIdentifier
$credentialPrefix = [string]$qa.artifacts.connectorCli.brokerBinding.credentialAccountPrefix
if ($brokerIdentifier -cne [string]$qa.identities.connector) { throw 'O manifest liga a CLI a outro Connector.' }
if ($credentialPrefix -cne "automation-cli/v1/qa/$brokerIdentifier/") { throw 'O manifest liga a CLI a outro namespace de credencial.' }
$receiptRoot = Join-Path $env:LOCALAPPDATA ('CodeHangar\owner-acceptance\__QA_LABEL__-run-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $receiptRoot -ErrorAction Stop | Out-Null

pwsh -NoProfile -File .\owner-cli-acceptance.ps1 `
  -CliPath .\connector\code-hangar.exe `
  -ExpectedCliSha256 $cliHash `
  -ExpectedBrokerIdentifier $brokerIdentifier `
  -FixturePath .\synthetic-test-project `
  -Profile qa-cli `
  -ReceiptPath (Join-Path $receiptRoot 'owner-cli-queue-review.json')
```

O resultado obrigatório é **PASS** e um recibo `codehangar/owner-cli-acceptance/1`. O helper descobre os IDs no JSON real, pede a revisão de mover o ficheiro `README.md` (as pastas `.cache` e `dist` ficam como um item só e nunca entram na fila), exige `queueEligible: true`, `modelAdviceAuthority: "advisory_only"`, `status: "awaiting_human"` e `executed: false`, confirma que o replay não cria outro pedido e compara o inventário/hash da fixture antes e depois. O recibo prende schema, identifier, modo do broker e namespace público da conta no Credential Manager ao mesmo SHA-256 da CLI; não contém argumentos, resultados brutos, paths, corpo Markdown, capacidade de inspeção ou credenciais. O namespace QA é `automation-cli/v1/qa/<identifier-do-par>/`; nunca usa a conta de produção `automation-cli/v1/qa-cli`.

6. Na aplicação, abra **Requests waiting for your approval**, confirme que é o único pedido sintético e escolha **Reject**. Não escolha **Approve**. Depois execute, com um novo `ReceiptPath`:

```powershell
pwsh -NoProfile -File .\owner-cli-acceptance.ps1 `
  -CliPath .\connector\code-hangar.exe `
  -ExpectedCliSha256 $cliHash `
  -ExpectedBrokerIdentifier $brokerIdentifier `
  -FixturePath .\synthetic-test-project `
  -Profile qa-cli `
  -Stage verify-rejected `
  -PriorReceiptPath (Join-Path $receiptRoot 'owner-cli-queue-review.json') `
  -ReceiptPath (Join-Path $receiptRoot 'owner-cli-verify-rejected.json')
```

7. Depois do segundo **PASS**, desligue **Let AI apps make changes** e só então remova o acesso do perfil `qa-cli`. Com o Connector ainda aberto, execute:

```powershell
pwsh -NoProfile -File .\owner-cli-acceptance.ps1 `
  -CliPath .\connector\code-hangar.exe `
  -ExpectedCliSha256 $cliHash `
  -ExpectedBrokerIdentifier $brokerIdentifier `
  -FixturePath .\synthetic-test-project `
  -Profile qa-cli `
  -Stage verify-revoked `
  -PriorReceiptPath (Join-Path $receiptRoot 'owner-cli-verify-rejected.json') `
  -ReceiptPath (Join-Path $receiptRoot 'owner-cli-verify-revoked.json')
```

Faça este terceiro passo antes de usar **Forget** no perfil. O terceiro **PASS** exige `status` funcional e usa primeiro `revocation verify` com o `request.id` e o `clientRequestId` aleatório de 96 bits dos recibos anteriores. O broker tem de provar o pedido e a inspeção exatos, rejeitados e não executados, incluindo a auditoria atómica da rejeição humana desse pedido; uma expiração automática não conta. O perfil tem de continuar desativado, sem novo emparelhamento ativo ou em curso com o mesmo nome, com a época de autoridade avançada exatamente uma vez, zero autorizações de leitura ativas e a auditoria de revogação posterior à rejeição. A resposta `codehangar/cli-revocation-attestation/1` não revela dados do perfil e qualquer discrepância recebe a mesma recusa. Só depois, numa verificação separada, `whoami` tem de devolver exatamente `authentication_required`, confirmando que a credencial local já não existe. Uma credencial local ausente ou inválida, por si só, nunca prova a revogação no broker. Cada `ReceiptPath` usa criação exclusiva e nunca substitui um recibo existente; se precisar de repetir um estágio, escolha outro nome. O diretório `$receiptRoot` fica fora do par QA, para que estes recibos não alterem o inventário selado por `READY.json`.

## Limite deste teste

Não execute **Review & clean**, não aprove o pedido e não execute backup, move, delete, restore ou qualquer outro teste de mutação. Os ficheiros em `.cache/` e `dist/` simulam lixo regenerável. `cleanup inspect` é apenas uma verificação; `cleanup request-review` cria apenas a row `awaiting_human`, que este guia manda rejeitar. A prova D4, a segunda opinião real com link hold e a escala Windows a 125%/150% têm guias ou registos separados.

Os comandos `help` e `status` usados pelo helper não precisam de credencial. O token do perfil fica no Windows Credential Manager e nunca é lido pelo helper nem mostrado no guia, na consola ou nos recibos. Não introduza chaves, contas, credenciais, ficheiros pessoais ou projetos reais.

## Registo

Os hashes, identidades isoladas, comandos, logs, toolchain e estado Authenticode estão em `artifacts.json`. Uma abertura manual bem-sucedida continua a ser prova do proprietário; o script não a declara automaticamente.
'@
  $ownerQuickTest = $ownerQuickTest.Replace('__QA_LABEL__', $Label)
  Write-QaNewText -Path $ownerQuickTestPath -Text ($ownerQuickTest.Trim() + "`n")

  $finalHead = Get-CodeHangarCleanSourceCommit -RepoRoot $repoRoot -Label 'QA-pair source after build'
  $finalBranch = Invoke-QaGitText -RepoRoot $repoRoot -GitExecutable $toolchain.Git -Arguments @('branch', '--show-current') -Label 'Final Git branch query'
  if ([string]::IsNullOrWhiteSpace($finalBranch)) { $finalBranch = '(detached)' }
  $finalTree = (Invoke-QaGitText -RepoRoot $repoRoot -GitExecutable $toolchain.Git -Arguments @('rev-parse', 'HEAD^{tree}') -Label 'Final Git tree query').ToLowerInvariant()
  $finalSnapshot = Get-QaTrackedSnapshot -RepoRoot $repoRoot -GitExecutable $toolchain.Git
  if ($finalHead -cne $head -or $finalBranch -cne $branch -or $finalTree -cne $tree -or
      $finalSnapshot.Count -ne $initialSnapshot.Count -or
      $finalSnapshot.TrackedFilesSha256 -cne $initialSnapshot.TrackedFilesSha256) {
    throw 'Tracked source changed during the QA-pair build; the partial output is not provenance-valid.'
  }
  $finalCargoLockSha256 = (Get-FileHash -LiteralPath $lockFile -Algorithm SHA256).Hash.ToLowerInvariant()
  $finalNpmLockSha256 = (Get-FileHash -LiteralPath $npmLockFile -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($finalCargoLockSha256 -cne $cargoLockSha256 -or $finalNpmLockSha256 -cne $npmLockSha256) {
    throw 'A dependency lock file changed during the QA-pair build.'
  }
  $finalSyntheticTestProject = Get-QaDirectoryInventory `
    -Path $syntheticTestProjectPath `
    -Label 'The synthetic QA test project after build'
  if ($finalSyntheticTestProject.DirectoryCount -ne $syntheticTestProject.DirectoryCount -or
      $finalSyntheticTestProject.FileCount -ne $syntheticTestProject.FileCount -or
      $finalSyntheticTestProject.TotalBytes -ne $syntheticTestProject.TotalBytes -or
      $finalSyntheticTestProject.InventorySha256 -cne $syntheticTestProject.InventorySha256) {
    throw 'The synthetic QA test project changed during the build.'
  }
  # The same start-of-run toolchain: CARGO_TARGET_DIR now points into the build snapshot.
  $finalValidationReceipt = Read-QaValidationReceipt `
    -Path $validationReceiptCopyPath `
    -ExpectedBinding (Get-QaCurrentValidationBinding `
      -RepoRoot $repoRoot `
      -Toolchain $toolchain `
      -Head $head `
      -Tree $tree `
      -Branch $branch `
      -Snapshot $finalSnapshot `
      -PackageLockSha256 $finalNpmLockSha256 `
      -CargoLockSha256 $finalCargoLockSha256)
  if ($finalValidationReceipt.Sha256 -cne $validationReceipt.Sha256) {
    throw 'The validated receipt copy changed during the QA-pair build.'
  }
  foreach ($immutable in @(
      [pscustomobject]@{ Path = $snapshotPath; Sha256 = $sourceSnapshotSha256; Label = 'Source snapshot' },
      [pscustomobject]@{ Path = $localConfigPath; Sha256 = $localConfigSha256; Label = 'Local QA config' },
      [pscustomobject]@{ Path = $connectorConfigPath; Sha256 = $connectorConfigSha256; Label = 'Connector QA config' },
      [pscustomobject]@{ Path = (Join-Path $outputRoot $npmBuild.log); Sha256 = $npmBuild.logSha256; Label = 'npm ci log' },
      [pscustomobject]@{ Path = (Join-Path $outputRoot $localBuild.log); Sha256 = $localBuild.logSha256; Label = 'Local build log' },
      [pscustomobject]@{ Path = (Join-Path $outputRoot $mcpBuild.log); Sha256 = $mcpBuild.logSha256; Label = 'MCP build log' },
      [pscustomobject]@{ Path = (Join-Path $outputRoot $cliBuild.log); Sha256 = $cliBuild.logSha256; Label = 'CLI build log' },
      [pscustomobject]@{ Path = (Join-Path $outputRoot $connectorBuild.log); Sha256 = $connectorBuild.logSha256; Label = 'Connector build log' },
      [pscustomobject]@{ Path = (Join-Path $localOutput 'code-hangar-desktop.exe'); Sha256 = $localArtifact.sha256; Label = 'Local QA executable' },
      [pscustomobject]@{ Path = (Join-Path $connectorOutput 'code-hangar-mcp.exe'); Sha256 = $mcpArtifact.sha256; Label = 'Connector MCP QA executable' },
      [pscustomobject]@{ Path = (Join-Path $connectorOutput 'code-hangar.exe'); Sha256 = $cliArtifact.sha256; Label = 'Connector CLI QA executable' },
      [pscustomobject]@{ Path = (Join-Path $connectorOutput 'code-hangar-desktop.exe'); Sha256 = $connectorArtifact.sha256; Label = 'Connector QA executable' },
      [pscustomobject]@{ Path = $ownerCliHelperPath; Sha256 = $ownerCliHelperEvidence.Sha256; Label = 'Owner CLI acceptance helper' }
    )) {
    $current = Get-QaStableFileEvidence -Path $immutable.Path -Label $immutable.Label
    if ($current.Sha256 -cne $immutable.Sha256) {
      throw "$($immutable.Label) changed after it was recorded."
    }
  }
  [void](Assert-CodeHangarReleaseToolchainCustodyState -Custody $toolchainCustody `
      -Toolchain $toolchain -Label 'The QA-pair validation toolchain after all builds')
  [void](Assert-CodeHangarReleaseSourceSnapshotState -Snapshot $releaseSourceSnapshot `
      -Label 'The QA-pair isolated source after all builds')
  [void](Assert-CodeHangarReleaseBuildInputCustodyState -Custody $buildInputCustody `
      -Label 'The QA-pair build inputs after all builds')
  [void](Assert-CodeHangarExactFileCustodyState -Custody $buildConfigCustody `
      -Label 'The generated QA-pair build inputs after all builds')
  [void](Assert-QaValidationInputCustodyState -Custody $validationInputCustody `
      -Receipt $validationReceipt -ExpectedReceiptSha256 $ExpectedValidationReceiptSha256 `
      -Label 'The original QA validation input bundle after all builds')

  $cargoVersion = Invoke-CodeHangarReleaseToolText -FilePath $buildToolchain.Cargo -Arguments @('--version', '--verbose') -Label 'cargo version query'
  $rustcVersion = Invoke-CodeHangarReleaseToolText -FilePath $buildToolchain.Rustc -Arguments @('-Vv') -Label 'rustc version query'
  $npmVersion = Invoke-CodeHangarReleaseToolText -FilePath $buildToolchain.Node -Arguments @($npmCli, '--version') -Label 'npm version query'
  $tauriVersion = Invoke-CodeHangarReleaseToolText -FilePath $buildToolchain.Node -Arguments @($tauriCli, '--version') -Label 'Tauri CLI version query'
  $tauriCliReceiptPath = Get-QaRelativePath -Base $buildRepoRoot -Path $tauriCli

  $localLauncherEvidence = Get-QaStableFileEvidence -Path $localLauncherPath -Label 'Local QA launcher'
  $connectorLauncherEvidence = Get-QaStableFileEvidence -Path $connectorLauncherPath -Label 'Connector QA launcher'
  $ownerQuickTestEvidence = Get-QaStableFileEvidence -Path $ownerQuickTestPath -Label 'Owner quick-test guide'
  $npmUserConfigEvidence = Get-QaStableFileEvidence -Path $npmUserConfigPath -Label 'Empty npm credential-isolation config'
  $artifactsPath = Join-Path $outputRoot 'artifacts.json'
  Write-QaNewJson -Path $artifactsPath -Depth 16 -Value ([ordered]@{
      schema = 'codehangar/qa-pair/2'
      schemaVersion = 2
      label = $Label
      builtAtUtc = [DateTimeOffset]::UtcNow.ToString('o')
      qaOnly = $true
      installer = $false
      signed = $false
      source = [ordered]@{
        branch = $branch
        head = $head
        tree = $tree
        cleanBeforeBuild = $true
        cleanAfterBuild = $true
        trackedFileCount = $initialSnapshot.Count
        trackedFilesSha256 = $initialSnapshot.TrackedFilesSha256
        sourceSnapshot = 'source-snapshot.json'
        sourceSnapshotSha256 = $sourceSnapshotSha256
        snapshotVerifiedAfterBuild = $true
        sourceReadLockedDuringBuild = $true
        sourceReadLockCount = $sourceReadLocks.Count
      }
      identities = [ordered]@{
        local = $LocalIdentifier
        connector = $ConnectorIdentifier
      }
      inputs = [ordered]@{
        validationReceipt = [ordered]@{
          path = Get-QaRelativePath -Base $outputRoot -Path $validationReceiptCopyPath
          sourceFileName = [System.IO.Path]::GetFileName($validationReceipt.SourcePath)
          bytes = $validationReceipt.Bytes.Length
          sha256 = $validationReceipt.Sha256
          stableCopyVerified = $true
          cryptographicAuthentication = $false
          trustBoundary = 'unsigned local evidence; content and hashes validated, authorship not authenticated'
          inheritedSensitiveValueScan = $true
          validated = $validationReceipt.Validated
          copiedEvidence = $copiedValidationEvidence
        }
        buildCustody = $buildCustodyEvidence
        jevLiveReceipt = [ordered]@{
          path = Get-QaRelativePath -Base $outputRoot -Path $jevLiveReceiptCopyPath
          bytes = $copiedJevLiveBundle.ReceiptLength
          sha256 = $copiedJevLiveBundle.ReceiptSha256
          expectedRootSha256 = $ExpectedJevLiveReceiptSha256
          log = [ordered]@{
            path = Get-QaRelativePath -Base $outputRoot -Path $jevLiveLogCopyPath
            bytes = $copiedJevLiveBundle.LogLength
            sha256 = $copiedJevLiveBundle.LogSha256
          }
          source = $copiedJevLiveBundle.Source
          result = $copiedJevLiveBundle.Result
          resolvedModel = $copiedJevLiveBundle.Result.resolvedModel
          validationReceiptSha256 = $copiedValidationReceipt.Sha256
          sameCurrentHeadAndTreeAsValidationReceipt = $true
          verifiedBeforeOutputCreation = [ordered]@{
            schema = $jevVerification.schema
            status = $jevVerification.status
            provider = $jevVerification.provider
            endpoint = $jevVerification.endpoint
            requestedModel = $jevVerification.requestedModel
            sourceHead = $jevVerification.sourceHead
            sourceTree = $jevVerification.sourceTree
            receiptSha256 = $jevVerification.receiptSha256
            logSha256 = $jevVerification.logSha256
            resolvedModel = $jevVerification.resolvedModel
            choice = $jevVerification.choice
            elapsedMilliseconds = $jevVerification.elapsedMilliseconds
            trustedPwshSha256 = $jevVerification.trustedPwshSha256
            runnerSha256 = $jevVerification.runnerSha256
            sanitizedEnvironment = $jevVerification.sanitizedEnvironment
            timeoutMilliseconds = $jevVerification.timeoutMilliseconds
            maximumStdoutBytes = $jevVerification.maximumStdoutBytes
            maximumStderrBytes = $jevVerification.maximumStderrBytes
          }
          stableCopyVerified = $true
          cryptographicAuthentication = $false
          trustBoundary = 'unsigned local evidence; content and hashes validated, authorship not authenticated'
        }
        localConfig = [ordered]@{
          path = Get-QaRelativePath -Base $outputRoot -Path $localConfigPath
          sha256 = $localConfigSha256
        }
        connectorConfig = [ordered]@{
          path = Get-QaRelativePath -Base $outputRoot -Path $connectorConfigPath
          sha256 = $connectorConfigSha256
        }
        npmCredentialIsolation = [ordered]@{
          path = Get-QaRelativePath -Base $outputRoot -Path $npmUserConfigPath
          sha256 = $npmUserConfigSha256
          userAndGlobalConfigOverridden = $true
          inheritedSensitiveVariablesRemoved = $true
        }
        locks = [ordered]@{
          cargo = [ordered]@{ path = 'Cargo.lock'; sha256 = $cargoLockSha256; verifiedAfterBuild = $true }
          npm = [ordered]@{ path = 'package-lock.json'; sha256 = $npmLockSha256; verifiedAfterBuild = $true }
        }
        sourceMapJs = [ordered]@{
          lockedVersion = [string]$sourceMapLock['version']
          installedVersion = [string]$sourceMapInstalled.version
          installedManifestSha256 = $sourceMapPackageSha256
        }
      }
      builds = [ordered]@{
        npmCi = $npmBuild
        local = $localBuild
        connectorMcp = $mcpBuild
        connectorCli = $cliBuild
        connector = $connectorBuild
      }
      artifacts = [ordered]@{
        localDesktop = $localArtifact
        connectorDesktop = $connectorArtifact
        connectorMcp = $mcpArtifact
        connectorCli = $cliArtifact
      }
      toolchain = [ordered]@{
        contract = $toolchain.Evidence
        contractVerifiedAfterBuild = $true
        cargo = [ordered]@{ path = $toolchain.Cargo.Replace('\', '/'); version = $cargoVersion }
        rustc = [ordered]@{ path = $toolchain.Rustc.Replace('\', '/'); version = $rustcVersion }
        rustTarget = $rustTarget
        node = [ordered]@{ path = $toolchain.Node.Replace('\', '/'); version = $toolchain.Evidence.node_version }
        git = [ordered]@{
          path = $toolchain.Git.Replace('\', '/')
          sha256 = $toolchain.Evidence.git_sha256
          version = $toolchain.Evidence.git_version
        }
        npm = [ordered]@{
          entryPoint = $npmCli.Replace('\', '/')
          entryPointSha256 = $npmCliSha256
          version = $npmVersion
        }
        tauriCli = [ordered]@{
          entryPoint = $tauriCliReceiptPath
          entryPointSha256 = $tauriCliSha256
          version = $tauriVersion
        }
      }
      launchers = [ordered]@{
        local = [ordered]@{
          path = Get-QaRelativePath -Base $outputRoot -Path $localLauncherPath
          sha256 = $localLauncherEvidence.Sha256
        }
        connector = [ordered]@{
          path = Get-QaRelativePath -Base $outputRoot -Path $connectorLauncherPath
          sha256 = $connectorLauncherEvidence.Sha256
        }
      }
      syntheticTestProject = [ordered]@{
        path = Get-QaRelativePath -Base $outputRoot -Path $syntheticTestProjectPath
        purpose = 'owner quick preview with synthetic data'
        syntheticDataOnly = $true
        mutationTest = $false
        directoryCount = $syntheticTestProject.DirectoryCount
        directories = @($syntheticTestProject.Directories)
        fileCount = $syntheticTestProject.FileCount
        totalBytes = $syntheticTestProject.TotalBytes
        inventorySha256 = $syntheticTestProject.InventorySha256
        files = @($syntheticTestProject.Files)
        verifiedAfterBuild = $true
      }
      ownerQuickTest = [ordered]@{
        path = 'OWNER-QUICK-TEST.md'
        sha256 = $ownerQuickTestEvidence.Sha256
        performed = $false
      }
      ownerCliAcceptance = [ordered]@{
        path = 'owner-cli-acceptance.ps1'
        sha256 = $ownerCliHelperEvidence.Sha256
        receiptSchema = 'codehangar/owner-cli-acceptance/1'
        syntheticFixtureOnly = $true
        approvesOrExecutesCleanup = $false
        performed = $false
      }
      finalization = [ordered]@{
        readyMarker = 'READY.json'
        exactFileSetRequired = $true
        payloadReadLockedDuringFinalVerification = $true
      }
    })

  $fileExpectations = [System.Collections.Generic.List[object]]::new()
  foreach ($record in @(
      [pscustomobject]@{ Path = 'source-snapshot.json'; Absolute = $snapshotPath; Sha256 = $sourceSnapshotSha256; Label = 'Source snapshot' },
      [pscustomobject]@{ Path = 'validation-evidence/validation-receipt.json'; Absolute = $validationReceiptCopyPath; Sha256 = $validationReceipt.Sha256; Label = 'Validation receipt copy' },
      [pscustomobject]@{ Path = 'validation-evidence/jev-live-receipt.json'; Absolute = $jevLiveReceiptCopyPath; Sha256 = $copiedJevLiveBundle.ReceiptSha256; Label = 'Jev live receipt copy' },
      [pscustomobject]@{ Path = 'validation-evidence/jev-live-smoke.log'; Absolute = $jevLiveLogCopyPath; Sha256 = $copiedJevLiveBundle.LogSha256; Label = 'Jev live smoke log copy' },
      [pscustomobject]@{ Path = 'qa-local.conf.json'; Absolute = $localConfigPath; Sha256 = $localConfigSha256; Label = 'Local QA config' },
      [pscustomobject]@{ Path = 'qa-connector.conf.json'; Absolute = $connectorConfigPath; Sha256 = $connectorConfigSha256; Label = 'Connector QA config' },
      [pscustomobject]@{ Path = 'empty-npmrc'; Absolute = $npmUserConfigPath; Sha256 = $npmUserConfigSha256; Label = 'Empty npm config' },
      [pscustomobject]@{ Path = $npmBuild.log; Absolute = (Join-Path $outputRoot $npmBuild.log); Sha256 = $npmBuild.logSha256; Label = 'npm ci log' },
      [pscustomobject]@{ Path = $localBuild.log; Absolute = (Join-Path $outputRoot $localBuild.log); Sha256 = $localBuild.logSha256; Label = 'Local build log' },
      [pscustomobject]@{ Path = $mcpBuild.log; Absolute = (Join-Path $outputRoot $mcpBuild.log); Sha256 = $mcpBuild.logSha256; Label = 'MCP build log' },
      [pscustomobject]@{ Path = $cliBuild.log; Absolute = (Join-Path $outputRoot $cliBuild.log); Sha256 = $cliBuild.logSha256; Label = 'CLI build log' },
      [pscustomobject]@{ Path = $connectorBuild.log; Absolute = (Join-Path $outputRoot $connectorBuild.log); Sha256 = $connectorBuild.logSha256; Label = 'Connector build log' },
      [pscustomobject]@{ Path = $localArtifact.path; Absolute = (Join-Path $outputRoot $localArtifact.path); Sha256 = $localArtifact.sha256; Label = 'Local QA executable' },
      [pscustomobject]@{ Path = $mcpArtifact.path; Absolute = (Join-Path $outputRoot $mcpArtifact.path); Sha256 = $mcpArtifact.sha256; Label = 'Connector MCP QA executable' },
      [pscustomobject]@{ Path = $cliArtifact.path; Absolute = (Join-Path $outputRoot $cliArtifact.path); Sha256 = $cliArtifact.sha256; Label = 'Connector CLI QA executable' },
      [pscustomobject]@{ Path = $connectorArtifact.path; Absolute = (Join-Path $outputRoot $connectorArtifact.path); Sha256 = $connectorArtifact.sha256; Label = 'Connector QA executable' },
      [pscustomobject]@{ Path = (Get-QaRelativePath -Base $outputRoot -Path $localLauncherPath); Absolute = $localLauncherPath; Sha256 = $localLauncherEvidence.Sha256; Label = 'Local QA launcher' },
      [pscustomobject]@{ Path = (Get-QaRelativePath -Base $outputRoot -Path $connectorLauncherPath); Absolute = $connectorLauncherPath; Sha256 = $connectorLauncherEvidence.Sha256; Label = 'Connector QA launcher' },
      [pscustomobject]@{ Path = 'OWNER-QUICK-TEST.md'; Absolute = $ownerQuickTestPath; Sha256 = $ownerQuickTestEvidence.Sha256; Label = 'Owner quick-test guide' },
      [pscustomobject]@{ Path = 'owner-cli-acceptance.ps1'; Absolute = $ownerCliHelperPath; Sha256 = $ownerCliHelperEvidence.Sha256; Label = 'Owner CLI acceptance helper' },
      [pscustomobject]@{ Path = 'artifacts.json'; Absolute = $artifactsPath; Sha256 = $null; Label = 'QA artifacts manifest' }
    )) {
    $current = Get-QaStableFileEvidence -Path $record.Absolute -Label $record.Label
    if ($null -ne $record.Sha256 -and $current.Sha256 -cne $record.Sha256) {
      throw "$($record.Label) changed before finalization."
    }
    $fileExpectations.Add([pscustomobject]@{ Path = $record.Path; Bytes = $current.Length; Sha256 = $current.Sha256 })
  }
  foreach ($evidenceName in @('localCi', 'connectorBuild', 'npmAuditVulnerabilities', 'cargoAuditVulnerabilities')) {
    $copied = $copiedValidationEvidence[$evidenceName]
    $fileExpectations.Add([pscustomobject]@{ Path = $copied.path; Bytes = $copied.bytes; Sha256 = $copied.sha256 })
  }
  foreach ($file in $syntheticTestProject.Files) {
    $fileExpectations.Add([pscustomobject]@{
        Path = "synthetic-test-project/$($file.path)"
        Bytes = $file.bytes
        Sha256 = $file.sha256
      })
  }

  $payloadFinalization = $null
  $preReadyFinalization = $null
  try {
    $payloadFinalization = Assert-QaFinalOutput -OutputRoot $outputRoot -ExpectedFiles @($fileExpectations)

    $postManifestHead = Get-CodeHangarCleanSourceCommit -RepoRoot $repoRoot -Label 'QA-pair source at finalization'
    $postManifestBranch = Invoke-QaGitText -RepoRoot $repoRoot -GitExecutable $toolchain.Git -Arguments @('branch', '--show-current') -Label 'Finalization Git branch query'
    if ([string]::IsNullOrWhiteSpace($postManifestBranch)) { $postManifestBranch = '(detached)' }
    $postManifestTree = (Invoke-QaGitText -RepoRoot $repoRoot -GitExecutable $toolchain.Git -Arguments @('rev-parse', 'HEAD^{tree}') -Label 'Finalization Git tree query').ToLowerInvariant()
    if ($postManifestHead -cne $head -or $postManifestBranch -cne $branch -or $postManifestTree -cne $tree) {
      throw 'Source commit, tree or branch changed before QA-pair finalization.'
    }
    [void](Assert-CodeHangarReleaseToolchainCustodyState -Custody $toolchainCustody `
        -Toolchain $toolchain -Label 'The QA-pair validation toolchain before finalization')
    [void](Assert-CodeHangarReleaseSourceSnapshotState -Snapshot $releaseSourceSnapshot `
        -Label 'The QA-pair isolated source before finalization')
    [void](Assert-CodeHangarReleaseBuildInputCustodyState -Custody $buildInputCustody `
        -Label 'The QA-pair build inputs before finalization')
    [void](Assert-CodeHangarExactFileCustodyState -Custody $buildConfigCustody `
        -Label 'The generated QA-pair build inputs before finalization')
    [void](Assert-QaValidationInputCustodyState -Custody $validationInputCustody `
        -Receipt $validationReceipt -ExpectedReceiptSha256 $ExpectedValidationReceiptSha256 `
        -Label 'The original QA validation input bundle before finalization')
    $finalizationSnapshot = Get-QaTrackedSnapshot -RepoRoot $repoRoot -GitExecutable $toolchain.Git
    $finalizationReceipt = Read-QaValidationReceipt `
      -Path $validationReceiptCopyPath `
      -ExpectedBinding (Get-QaCurrentValidationBinding `
        -RepoRoot $repoRoot `
        -Toolchain $toolchain `
        -Head $postManifestHead `
        -Tree $postManifestTree `
        -Branch $postManifestBranch `
        -Snapshot $finalizationSnapshot `
        -PackageLockSha256 ((Get-FileHash -LiteralPath $npmLockFile -Algorithm SHA256).Hash.ToLowerInvariant()) `
        -CargoLockSha256 ((Get-FileHash -LiteralPath $lockFile -Algorithm SHA256).Hash.ToLowerInvariant()))
    if ($finalizationReceipt.Sha256 -cne $validationReceipt.Sha256) {
      throw 'The validation receipt or its current source/tool/advisory binding changed before QA-pair finalization.'
    }
    $finalTrustedPwsh = Resolve-CodeHangarReleaseExecutable -Name 'pwsh' -RepoRoot $repoRoot -RequireAuthenticode
    $finalJevVerification = Invoke-QaJevReceiptVerification `
      -PwshPath $finalTrustedPwsh `
      -ExpectedPwshSha256 ([string]$validationExpectedBinding.pwshSha256) `
      -RunnerPath $jevRunnerPath `
      -ExpectedRunnerSha256 ([string]$jevRunnerSnapshotRecord.sha256) `
      -ReceiptPath $jevLiveReceiptInputPath `
      -ExpectedReceiptSha256 $ExpectedJevLiveReceiptSha256 `
      -RepoRoot $repoRoot `
      -TimeoutMilliseconds 180000 `
      -MaximumStdoutBytes 16384 `
      -MaximumStderrBytes 16384
    [void](Assert-CodeHangarExactFileCustodyState `
        -Custody $jevInputCustody -Label 'The exact Jev live input bundle before READY publication')
    foreach ($name in @(
        'schema', 'status', 'provider', 'endpoint', 'requestedModel', 'sourceHead', 'sourceTree',
        'receiptSha256', 'logSha256', 'resolvedModel', 'choice', 'trustedPwshSha256', 'runnerSha256'
      )) {
      if ($finalJevVerification.$name -cne $jevVerification.$name) {
        throw "The canonical Jev live verification changed field $name before QA-pair finalization."
      }
    }
    $finalCopiedJevLiveBundle = Read-QaJevLiveBundle `
      -ReceiptPath $jevLiveReceiptCopyPath `
      -LogPath $jevLiveLogCopyPath `
      -ExpectedHead $postManifestHead `
      -ExpectedTree $postManifestTree `
      -ExpectedBranch $postManifestBranch `
      -ExpectedSnapshot $finalizationSnapshot `
      -ExpectedValidationReceipt $finalizationReceipt `
      -ExpectedReceiptSha256 $copiedJevLiveBundle.ReceiptSha256 `
      -ExpectedLogSha256 $copiedJevLiveBundle.LogSha256
    try {
      if ($finalCopiedJevLiveBundle.ReceiptLength -ne $copiedJevLiveBundle.ReceiptLength -or
          $finalCopiedJevLiveBundle.LogLength -ne $copiedJevLiveBundle.LogLength -or
          $finalCopiedJevLiveBundle.Result.resolvedModel -cne $copiedJevLiveBundle.Result.resolvedModel -or
          $finalCopiedJevLiveBundle.Result.provider -cne $copiedJevLiveBundle.Result.provider -or
          $finalCopiedJevLiveBundle.Result.choice -cne $copiedJevLiveBundle.Result.choice) {
        throw 'The copied Jev live evidence or validated result changed before QA-pair finalization.'
      }
    } finally {
      foreach ($buffer in @($finalCopiedJevLiveBundle.ReceiptBytes, $finalCopiedJevLiveBundle.LogBytes)) {
        if ($null -ne $buffer) { [System.Array]::Clear($buffer, 0, $buffer.Length) }
      }
    }

    # Recheck the exact payload after the final source/toolchain probes. READY is
    # then created atomically as the final completion action, so no later
    # payload/source/toolchain check can leave a stale completion marker behind.
    $preReadyFinalization = Assert-QaFinalOutput -OutputRoot $outputRoot -ExpectedFiles @($fileExpectations)
    $artifactsEvidence = Get-QaStableFileEvidence -Path $artifactsPath -Label 'QA artifacts manifest'
    [void](Assert-QaValidationInputCustodyState -Custody $validationInputCustody `
        -Receipt $validationReceipt -ExpectedReceiptSha256 $ExpectedValidationReceiptSha256 `
        -Label 'The original QA validation input bundle at READY publication')
    [void](Assert-CodeHangarReleaseBuildInputCustodyState -Custody $buildInputCustody `
        -Label 'The QA-pair build inputs at READY publication')
    $readyPath = Join-Path $outputRoot 'READY.json'
    $readyValue = [ordered]@{
        schema = 'codehangar/qa-pair-ready/1'
        label = $Label
        sourceHead = $head
        sourceTree = $tree
        artifactsSha256 = $artifactsEvidence.Sha256
        payloadFileCount = $preReadyFinalization.Inventory.FileCount
        payloadInventorySha256 = $preReadyFinalization.Inventory.InventorySha256
      }
    [byte[]]$readyBytes = $script:Utf8NoBom.GetBytes(($readyValue | ConvertTo-Json -Depth 6) + "`n")
    try {
      $expectedReadySha256 = [System.Convert]::ToHexString(
        [System.Security.Cryptography.SHA256]::HashData($readyBytes)
      ).ToLowerInvariant()
      Write-QaNewBytes -Path $readyPath -Bytes $readyBytes
      $readyCustody = Open-CodeHangarExactFileCustody `
        -Schema 'codehangar/qa-pair-ready-custody/1' `
        -Label 'The authoritative QA-pair READY marker' `
        -Files @([pscustomobject]@{
            Name = 'ready'; Path = $readyPath; Label = 'The authoritative QA-pair READY marker'
          })
      $readyEntry = @($readyCustody.Entries | Where-Object { [string]$_.Name -ceq 'ready' })
      if ($readyEntry.Count -ne 1 -or
          [long]$readyEntry[0].Length -ne [long]$readyBytes.Length -or
          [string]$readyEntry[0].Sha256 -cne $expectedReadySha256) {
        throw 'READY.json does not match the exact bytes prepared for final publication.'
      }
      $readyEvidence = [pscustomobject]@{
        Length = [long]$readyEntry[0].Length
        Sha256 = [string]$readyEntry[0].Sha256
      }
    } finally {
      [System.Array]::Clear($readyBytes, 0, $readyBytes.Length)
    }
    $qaPairFinalized = $true
  } finally {
    if ($null -ne $preReadyFinalization) {
      foreach ($lock in $preReadyFinalization.Locks) { $lock.Dispose() }
    }
    if ($null -ne $payloadFinalization) {
      foreach ($lock in $payloadFinalization.Locks) { $lock.Dispose() }
    }
  }
} finally {
  foreach ($bundle in @($jevLiveBundle, $copiedJevLiveBundle, $finalCopiedJevLiveBundle)) {
    if ($null -eq $bundle) { continue }
    foreach ($buffer in @($bundle.ReceiptBytes, $bundle.LogBytes)) {
      if ($null -ne $buffer) { [System.Array]::Clear($buffer, 0, $buffer.Length) }
    }
  }
  try {
    Close-CodeHangarExactFileCustody -Custody $readyCustody
    foreach ($lock in $artifactReadLocks) { $lock.Dispose() }
    Close-CodeHangarExactFileCustody -Custody $jevInputCustody
    foreach ($lock in @($sourceReadLocks)) { $lock.Dispose() }
  } finally {
    try {
      Close-CodeHangarExactFileCustody -Custody $buildConfigCustody
      Close-CodeHangarReleaseBuildInputCustody -Custody $buildInputCustody
      if ($null -ne $releaseSourceSnapshot) {
        Remove-CodeHangarReleaseSourceSnapshot -Snapshot $releaseSourceSnapshot
      }
    } finally {
      try {
        Close-CodeHangarExactFileCustody -Custody $validationInputCustody
        foreach ($receipt in @($validationReceipt, $copiedValidationReceipt, $finalizationReceipt)) {
          Clear-QaValidationReceiptBuffers -Receipt $receipt
        }
        Close-CodeHangarReleaseToolchainCustody -Custody $toolchainCustody
        if ($null -ne $packagingLock) { $packagingLock.Dispose() }
      } finally {
        foreach ($name in $qaEnvironmentNames) {
          $prior = $qaPriorEnvironment[$name]
          if ($prior.Exists) {
            [System.Environment]::SetEnvironmentVariable($name, [string]$prior.Value, 'Process')
          } else {
            [System.Environment]::SetEnvironmentVariable($name, $null, 'Process')
          }
        }
        $script:QaNpmUserConfigPath = $null
      }
    }
  }
}
if ($qaPairFinalized) {
  Write-Output "QA-only Local/Connector pair created and finalized at: $outputRoot"
  Write-Output "READY.json bytes: $($readyEvidence.Length)"
  Write-Output "READY.json SHA-256: $($readyEvidence.Sha256)"
}
