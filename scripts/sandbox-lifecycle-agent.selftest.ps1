[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$agentPath = Join-Path $PSScriptRoot 'sandbox-lifecycle-agent.ps1'
$tokens = $null
$parseErrors = $null
$agentAst = [System.Management.Automation.Language.Parser]::ParseFile(
  $agentPath,
  [ref]$tokens,
  [ref]$parseErrors
)
if ($parseErrors.Count -ne 0) {
  throw 'sandbox-lifecycle-agent.ps1 does not parse.'
}

$requiredFunctions = @(
  'Write-JsonAtomic',
  'Get-LifecycleByteSha256',
  'Get-LifecycleStreamSha256',
  'Publish-LifecycleBytesAtomic',
  'Throw-LifecycleError',
  'Get-LifecycleSafeError',
  'Initialize-LifecycleProcessSupportType',
  'Get-LifecycleChildEnvironment',
  'Start-LifecycleCandidateProcess',
  'Close-LifecycleCandidateJobForFailure',
  'Invoke-LifecycleChildProcess'
)
$definitions = @{}
foreach ($definition in @($agentAst.FindAll({
      param($node)
      $node -is [System.Management.Automation.Language.FunctionDefinitionAst]
    }, $true))) {
  $definitions[$definition.Name] = $definition
}
foreach ($name in $requiredFunctions) {
  if (-not $definitions.ContainsKey($name)) {
    throw "Required lifecycle function is missing: $name"
  }
  . ([scriptblock]::Create($definitions[$name].Extent.Text))
}

$script:ChildCleanupTimeoutMilliseconds = 2000
$script:LifecycleResultLimitBytes = 4194304
$script:LifecycleCandidateJob = [IntPtr]::Zero
$script:LifecycleCandidateRoot = $null
$script:LifecycleCandidateLaunch = $null
$script:LifecycleCandidateExecutable = $null
$script:LifecycleResultLocks = [System.Collections.Generic.List[System.IO.FileStream]]::new()
$guardExecutor = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
$temporaryRoot = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath()).TrimEnd('\')
$selfTestPrefix = $temporaryRoot + '\.codehangar-lifecycle-agent-selftest-'
$testRoot = Join-Path $temporaryRoot ('.codehangar-lifecycle-agent-selftest-{0}' -f [guid]::NewGuid().ToString('N'))
[void][System.IO.Directory]::CreateDirectory($testRoot)
$fixtureExecutable = Join-Path $testRoot 'codehangar-lifecycle-selftest-fixture.exe'

# Only one deadline in this file is under test: the short one that proves a child
# which overruns is killed with its descendants. Every other deadline is incidental,
# there to stop a hang, and must be generous enough that the test measures the
# boundary's behaviour and not how fast the machine is. A cold two-core build
# machine takes tens of seconds to start a shell the developer's machine starts at
# once, and a tight incidental deadline then reports the wrong failure.
function Invoke-SyntheticFixture {
  param(
    [Parameter(Mandatory = $true)][AllowEmptyCollection()][string[]]$ArgumentList,
    [int]$TimeoutMilliseconds = 120000,
    [int]$MaximumStdoutBytes = 4096,
    [int]$MaximumStderrBytes = 4096
  )
  return Invoke-LifecycleChildProcess `
    -Executable $fixtureExecutable `
    -ArgumentList $ArgumentList `
    -WorkingDirectory $testRoot `
    -TimeoutMilliseconds $TimeoutMilliseconds `
    -MaximumStdoutBytes $MaximumStdoutBytes `
    -MaximumStderrBytes $MaximumStderrBytes `
    -Label 'synthetic child'
}

function Assert-FailureCode {
  param(
    [Parameter(Mandatory = $true)][scriptblock]$Action,
    [Parameter(Mandatory = $true)][string]$Code
  )
  try {
    & $Action | Out-Null
  } catch {
    if ([string]$_.Exception.Message -notmatch ('^' + [regex]::Escape($Code) + ':')) {
      throw "Expected $Code, received a different bounded-child failure."
    }
    return
  }
  throw "Expected $Code, but the operation passed."
}

try {
  # Use a purpose-built local fixture instead of recursively launching pwsh.
  # It contains no networking APIs, always creates its descendant without a
  # window, and makes the process-tree tests independent of app-execution aliases.
  $fixtureSource = @'
using System;
using System.Diagnostics;
using System.IO;
using System.Text;
using System.Threading;

public static class CodeHangarLifecycleSelfTestFixture
{
    public static int Main(string[] args)
    {
        if (args.Length < 1) return 90;
        switch (args[0])
        {
            case "marker":
                File.WriteAllText(args[1], "ran", Encoding.ASCII);
                return 0;
            case "environment":
                Console.Out.Write(String.IsNullOrEmpty(Environment.GetEnvironmentVariable(args[1])) ? "absent" : "present");
                return 0;
            case "arguments":
                using (var output = new BinaryWriter(Console.OpenStandardOutput(), new UTF8Encoding(false), true))
                {
                    for (int index = 1; index < args.Length; index++)
                    {
                        byte[] bytes = Encoding.UTF8.GetBytes(args[index]);
                        output.Write(bytes.Length);
                        output.Write(bytes);
                    }
                }
                return 0;
            case "stdout":
                WriteRepeated(Console.OpenStandardOutput(), Int32.Parse(args[1]), (byte)'x');
                return 0;
            case "stderr":
                WriteRepeated(Console.OpenStandardError(), Int32.Parse(args[1]), (byte)'y');
                return 0;
            case "spawn":
                var start = new ProcessStartInfo(Process.GetCurrentProcess().MainModule.FileName);
                start.Arguments = "sleep " + args[2];
                start.UseShellExecute = false;
                start.CreateNoWindow = true;
                start.WindowStyle = ProcessWindowStyle.Hidden;
                using (Process child = Process.Start(start))
                    File.WriteAllText(args[1], child.Id.ToString(), Encoding.ASCII);
                return 0;
            case "sleep":
                Thread.Sleep(Int32.Parse(args[1]));
                return 0;
            default:
                return 91;
        }
    }

    private static void WriteRepeated(Stream target, int count, byte value)
    {
        byte[] buffer = new byte[Math.Min(count, 4096)];
        for (int index = 0; index < buffer.Length; index++) buffer[index] = value;
        while (count > 0)
        {
            int write = Math.Min(count, buffer.Length);
            target.Write(buffer, 0, write);
            count -= write;
        }
    }
}
'@
  if ($fixtureSource -match '(?i)System\.Net|HttpClient|WebClient|Socket|Dns') {
    throw 'The lifecycle process fixture contains a networking API.'
  }
  if ($PSVersionTable.PSEdition -ceq 'Desktop') {
    Add-Type `
      -Language CSharp `
      -OutputType ConsoleApplication `
      -OutputAssembly $fixtureExecutable `
      -TypeDefinition $fixtureSource
  } else {
    # PowerShell 7's Add-Type no longer emits executable assemblies. Compile the
    # same frozen source with the in-box Windows PowerShell compiler, launched
    # through the already loaded suspended/Job-bound/no-window process helper.
    # No shell string contains the C# source or any private data.
    # The compiler's budget below is there to stop a hang, not to measure speed.
    # A cold two-core build machine needs far longer than a developer's machine to
    # load the compiler and emit this fixture, so keep it generous; the deadlines
    # the test actually asserts on are the short ones further down.
    $fixtureSourcePath = Join-Path $testRoot 'fixture.cs'
    $fixtureCompilerPath = Join-Path $testRoot 'compile-fixture.ps1'
    [System.IO.File]::WriteAllText(
      $fixtureSourcePath,
      $fixtureSource,
      [System.Text.UTF8Encoding]::new($false)
    )
    $fixtureCompiler = @'
[CmdletBinding()]
param(
  [Parameter(Mandatory = $true)][string]$Source,
  [Parameter(Mandatory = $true)][string]$Output
)
$ErrorActionPreference = 'Stop'
$text = [System.IO.File]::ReadAllText($Source, [System.Text.UTF8Encoding]::new($false, $true))
Add-Type -Language CSharp -OutputType ConsoleApplication -OutputAssembly $Output -TypeDefinition $text
'@
    [System.IO.File]::WriteAllText(
      $fixtureCompilerPath,
      $fixtureCompiler,
      [System.Text.UTF8Encoding]::new($false)
    )
    [void](Invoke-LifecycleChildProcess `
      -Executable $guardExecutor `
      -ArgumentList @(
        '-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
        '-File', $fixtureCompilerPath,
        '-Source', $fixtureSourcePath,
        '-Output', $fixtureExecutable
      ) `
      -WorkingDirectory $testRoot `
      -TimeoutMilliseconds 300000 `
      -MaximumStdoutBytes 4096 `
      -MaximumStderrBytes 4096 `
      -Label 'fixture compiler')
  }
  if (-not (Test-Path -LiteralPath $fixtureExecutable -PathType Leaf)) {
    throw 'The local lifecycle process fixture was not compiled.'
  }

  # Native creation must leave the primary thread suspended until the caller has
  # successfully assigned the process to the kill-on-close Job.
  Initialize-LifecycleProcessSupportType
  $suspendedMarker = Join-Path $testRoot 'suspended.marker'
  $suspendedLaunch = $null
  $suspendedJob = [IntPtr]::Zero
  try {
    $suspendedJob = [CodeHangarLifecycleProcessSupport]::CreateKillOnCloseJob()
    $suspendedLaunch = [CodeHangarLifecycleProcessSupport]::StartSuspended(
      $fixtureExecutable,
      [string[]]@('marker', $suspendedMarker),
      $testRoot,
      (Get-LifecycleChildEnvironment),
      $false,
      $true
    )
    Start-Sleep -Milliseconds 300
    if (Test-Path -LiteralPath $suspendedMarker) {
      throw 'The native lifecycle child executed before Job assignment and resume.'
    }
    [CodeHangarLifecycleProcessSupport]::AssignToJob($suspendedJob, $suspendedLaunch.ProcessHandle)
    $suspendedLaunch.Resume()
    if (-not $suspendedLaunch.Process.WaitForExit(10000) -or
        -not (Test-Path -LiteralPath $suspendedMarker -PathType Leaf)) {
      throw 'The assigned lifecycle child did not execute after resume.'
    }
  } finally {
    if ($suspendedJob -ne [IntPtr]::Zero) {
      [CodeHangarLifecycleProcessSupport]::CloseJob($suspendedJob)
    }
    if ($null -ne $suspendedLaunch) {
      try { $suspendedLaunch.Terminate() } catch { }
      $suspendedLaunch.Dispose()
    }
  }

  # An ambient value that looks like a credential must not cross the child
  # boundary. Only the allowlisted Windows/runtime environment is rebuilt.
  $env:CODEHANGAR_AGENT_SELFTEST_SECRET = 'must-not-cross'
  try {
    $environmentResult = Invoke-SyntheticFixture `
      -ArgumentList @('environment', 'CODEHANGAR_AGENT_SELFTEST_SECRET')
  } finally {
    Remove-Item Env:\CODEHANGAR_AGENT_SELFTEST_SECRET -ErrorAction SilentlyContinue
  }
  $environmentText = [System.Text.Encoding]::UTF8.GetString($environmentResult.StdoutBytes)
  if ($environmentText -cne 'absent') {
    throw 'The lifecycle child inherited an ambient non-allowlisted value.'
  }

  $syntheticSecret = 'synthetic-secret-must-not-escape'
  $syntheticPath = 'C:\private-fixture\sample-name.txt'
  try {
    throw "$syntheticSecret at $syntheticPath"
  } catch {
    $safeFailure = Get-LifecycleSafeError -ErrorRecord $_ -Action 'catalog'
  }
  if ($safeFailure.Contains($syntheticSecret) -or $safeFailure.Contains($syntheticPath)) {
    throw 'Lifecycle result sanitization exported raw exception material.'
  }

  # Prove argv boundaries, including spaces, quotes, a trailing slash and an
  # empty argument. This also exercises the Windows PowerShell 5.1 compatibility
  # path when the self-test is run with powershell.exe.
  $expectedArguments = @('plain', 'space value', 'quote"value', 'trailing\', '')
  $argumentResult = Invoke-LifecycleChildProcess `
    -Executable $fixtureExecutable `
    -ArgumentList (@('arguments') + $expectedArguments) `
    -WorkingDirectory $testRoot `
    -TimeoutMilliseconds 120000 `
    -MaximumStdoutBytes 4096 `
    -MaximumStderrBytes 4096 `
    -Label 'argument probe'
  $argumentStream = [System.IO.MemoryStream]::new($argumentResult.StdoutBytes, $false)
  $argumentReader = [System.IO.BinaryReader]::new(
    $argumentStream,
    [System.Text.UTF8Encoding]::new($false, $true),
    $false
  )
  $actualArguments = [System.Collections.Generic.List[string]]::new()
  try {
    while ($argumentStream.Position -lt $argumentStream.Length) {
      $length = $argumentReader.ReadInt32()
      if ($length -lt 0 -or $length -gt 4096 -or $length -gt ($argumentStream.Length - $argumentStream.Position)) {
        throw 'The lifecycle argument fixture returned malformed length-prefixed output.'
      }
      $actualArguments.Add([System.Text.UTF8Encoding]::new($false, $true).GetString($argumentReader.ReadBytes($length)))
    }
  } finally {
    $argumentReader.Dispose()
  }
  if ($actualArguments.Count -ne $expectedArguments.Count) {
    throw 'The lifecycle child argument list changed cardinality.'
  }
  for ($index = 0; $index -lt $expectedArguments.Count; $index++) {
    if ([string]$actualArguments[$index] -cne $expectedArguments[$index]) {
      throw "The lifecycle child argument list changed element $index."
    }
  }

  Assert-FailureCode -Code 'LIFECYCLE_STDOUT_LIMIT' -Action {
    Invoke-SyntheticFixture `
      -ArgumentList @('stdout', '8192') `
      -MaximumStdoutBytes 1024 `
      -MaximumStderrBytes 1024
  }
  Assert-FailureCode -Code 'LIFECYCLE_STDERR_LIMIT' -Action {
    Invoke-SyntheticFixture `
      -ArgumentList @('stderr', '8192') `
      -MaximumStdoutBytes 1024 `
      -MaximumStderrBytes 1024
  }

  # A descendant inherits the Job. The timeout closes that Job before any pipe
  # wait, and the descendant PID must disappear as well as the root.
  $descendantPidPath = Join-Path $testRoot 'descendant.pid'
  Assert-FailureCode -Code 'LIFECYCLE_CHILD_TIMEOUT' -Action {
    Invoke-SyntheticFixture `
      -ArgumentList @('spawn', $descendantPidPath, '30000') `
      -TimeoutMilliseconds 2000 `
      -MaximumStdoutBytes 1024 `
      -MaximumStderrBytes 1024
  }
  if (-not (Test-Path -LiteralPath $descendantPidPath -PathType Leaf)) {
    throw 'The timeout fixture did not record its descendant PID.'
  }
  $descendantPid = [int]([System.IO.File]::ReadAllText($descendantPidPath))
  # Waiting longer only tolerates a slow machine; the process must still be gone.
  $pidDeadline = [DateTime]::UtcNow.AddSeconds(30)
  do {
    $descendant = Get-Process -Id $descendantPid -ErrorAction SilentlyContinue
    if ($null -eq $descendant) { break }
    Start-Sleep -Milliseconds 50
  } while ([DateTime]::UtcNow -lt $pidDeadline)
  if ($null -ne (Get-Process -Id $descendantPid -ErrorAction SilentlyContinue)) {
    throw 'The timeout left a descendant process alive outside the kill-on-close Job.'
  }

  # A UI candidate returns control while its process tree remains alive. Its
  # persistent Job must retain a differently named descendant until the later
  # close phase, and closing the Job must remove the complete tree.
  $persistentPidPath = Join-Path $testRoot 'persistent-descendant.pid'
  $persistentRoot = Start-LifecycleCandidateProcess `
    -Executable $fixtureExecutable `
    -WorkingDirectory $testRoot `
    -ArgumentList @('spawn', $persistentPidPath, '30000') `
    -CreateNoWindow
  if (-not $persistentRoot.WaitForExit(5000)) {
    Close-LifecycleCandidateJobForFailure
    throw 'The persistent candidate fixture root did not exit.'
  }
  if (-not (Test-Path -LiteralPath $persistentPidPath -PathType Leaf) -or
      [CodeHangarLifecycleProcessSupport]::GetActiveProcessCount($script:LifecycleCandidateJob) -lt 1) {
    Close-LifecycleCandidateJobForFailure
    throw 'The persistent candidate Job did not retain its descendant.'
  }
  $persistentPid = [int]([System.IO.File]::ReadAllText($persistentPidPath))
  Close-LifecycleCandidateJobForFailure
  # Waiting longer only tolerates a slow machine; the process must still be gone.
  $persistentDeadline = [DateTime]::UtcNow.AddSeconds(30)
  while ($null -ne (Get-Process -Id $persistentPid -ErrorAction SilentlyContinue) -and
         [DateTime]::UtcNow -lt $persistentDeadline) {
    Start-Sleep -Milliseconds 50
  }
  if ($null -ne (Get-Process -Id $persistentPid -ErrorAction SilentlyContinue)) {
    throw 'The persistent candidate Job left a differently named descendant alive.'
  }

  # Result publication must create once, flush, move atomically, and refuse a
  # second writer without changing the accepted bytes or leaving a temporary.
  $atomicPath = Join-Path $testRoot 'atomic-result.json'
  Write-JsonAtomic -Path $atomicPath -Value ([pscustomobject]@{ generation = 1 })
  Assert-FailureCode -Code 'LIFECYCLE_RESULT_EXISTS' -Action {
    Write-JsonAtomic -Path $atomicPath -Value ([pscustomobject]@{ generation = 2 })
  }
  $atomicValue = [System.IO.File]::ReadAllText($atomicPath) | ConvertFrom-Json
  if ([int]$atomicValue.generation -ne 1) {
    throw 'Atomic result publication replaced an existing result.'
  }
  $resultWriteRejected = $false
  try {
    $unexpectedWriter = [System.IO.FileStream]::new(
      $atomicPath,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Write,
      [System.IO.FileShare]::Read
    )
    $unexpectedWriter.Dispose()
  } catch [System.IO.IOException] {
    $resultWriteRejected = $true
  }
  if (-not $resultWriteRejected) {
    throw 'Published lifecycle result custody allowed a concurrent writer.'
  }
  $resultDeleteRejected = $false
  try {
    [System.IO.File]::Delete($atomicPath)
  } catch [System.IO.IOException] {
    $resultDeleteRejected = $true
  }
  if (-not $resultDeleteRejected -or -not (Test-Path -LiteralPath $atomicPath -PathType Leaf)) {
    throw 'Published lifecycle result custody allowed delete/replacement.'
  }
  # Windows can add a new hardlink to a file that is already open without
  # FILE_SHARE_DELETE. The held read handle must still block writes/deletes
  # through every name, and the host's single-link re-open must reject the
  # changed link count before it accepts the result.
  $atomicAlias = Join-Path $testRoot 'atomic-result-alias.json'
  New-Item -ItemType HardLink -Path $atomicAlias -Target $atomicPath -ErrorAction Stop | Out-Null
  $aliasWriteRejected = $false
  try {
    $unexpectedAliasWriter = [System.IO.FileStream]::new(
      $atomicAlias,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Write,
      [System.IO.FileShare]::Read
    )
    $unexpectedAliasWriter.Dispose()
  } catch [System.IO.IOException] {
    $aliasWriteRejected = $true
  }
  $aliasReadRejected = $false
  try {
    $unexpectedAliasReader = [CodeHangarLifecycleProcessSupport]::OpenSingleLinkReadNoFollow($atomicAlias)
    $unexpectedAliasReader.Dispose()
  } catch {
    $aliasReadRejected = $true
  }
  # Deleting only the added alias is permitted by NTFS even while the original
  # handle is held. That cannot alter or remove the accepted original link.
  [System.IO.File]::Delete($atomicAlias)
  $atomicAfterAlias = [System.IO.File]::ReadAllText($atomicPath) | ConvertFrom-Json
  if (-not $aliasWriteRejected -or -not $aliasReadRejected -or
      -not (Test-Path -LiteralPath $atomicPath -PathType Leaf) -or
      [int]$atomicAfterAlias.generation -ne 1) {
    throw "Published lifecycle result custody did not contain a new hardlink alias (write=$aliasWriteRejected, singleLink=$aliasReadRejected)."
  }

  $hardlinkSource = Join-Path $testRoot 'hardlink-source.json'
  $hardlinkAlias = Join-Path $testRoot 'hardlink-alias.json'
  [System.IO.File]::WriteAllText($hardlinkSource, '{}', [System.Text.UTF8Encoding]::new($false))
  New-Item -ItemType HardLink -Path $hardlinkAlias -Target $hardlinkSource -ErrorAction Stop | Out-Null
  $hardlinkInputRejected = $false
  try {
    $unexpectedHardlink = [CodeHangarLifecycleProcessSupport]::OpenSingleLinkReadNoFollow($hardlinkAlias)
    $unexpectedHardlink.Dispose()
  } catch {
    $hardlinkInputRejected = $true
  }
  if (-not $hardlinkInputRejected) {
    throw 'Lifecycle input custody accepted a multiply linked file.'
  }

  $boundedPath = Join-Path $testRoot 'oversized-result.json'
  $savedResultLimit = $script:LifecycleResultLimitBytes
  $script:LifecycleResultLimitBytes = 32
  try {
    Assert-FailureCode -Code 'LIFECYCLE_RESULT_LIMIT' -Action {
      Write-JsonAtomic -Path $boundedPath -Value ([pscustomobject]@{ value = 'x' * 128 })
    }
  } finally {
    $script:LifecycleResultLimitBytes = $savedResultLimit
  }
  if (Test-Path -LiteralPath $boundedPath) {
    throw 'An oversized lifecycle result was published.'
  }
  if (@(Get-ChildItem -LiteralPath $testRoot -Filter '.codehangar-lifecycle-*.tmp' -File).Count -ne 0) {
    throw 'Atomic result publication left a temporary file.'
  }

  # Caller-controlled environment strings must not impersonate Windows Sandbox.
  # Seed both historical markers inside the child and require rejection before
  # the operational script creates its shared layout.
  $guardRoot = Join-Path $testRoot 'guard-root'
  $guardAgent = $agentPath.Replace("'", "''")
  $guardPath = $guardRoot.Replace("'", "''")
  $guardProbe = "`$env:USERNAME='WDAGUtilityAccount';`$env:CODEHANGAR_SANDBOX_AGENT='1';& '$guardAgent' -SharedRoot '$guardPath'"
  $guardEncoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($guardProbe))
  Assert-FailureCode -Code 'LIFECYCLE_CHILD_EXIT' -Action {
    Invoke-LifecycleChildProcess `
      -Executable $guardExecutor `
      -ArgumentList @('-NoLogo', '-NoProfile', '-NonInteractive', '-EncodedCommand', $guardEncoded) `
      -WorkingDirectory $testRoot `
      -TimeoutMilliseconds 120000 `
      -MaximumStdoutBytes 4096 `
      -MaximumStderrBytes 4096 `
      -Label 'sandbox guard probe'
  }
  if (Test-Path -LiteralPath $guardRoot) {
    throw 'The fail-closed Sandbox guard allowed lifecycle layout creation.'
  }

  $selfTokens = $null
  $selfParseErrors = $null
  $selfAst = [System.Management.Automation.Language.Parser]::ParseFile(
    $PSCommandPath,
    [ref]$selfTokens,
    [ref]$selfParseErrors
  )
  $selfProcessCommands = @($selfAst.FindAll({
        param($node)
        if ($node -isnot [System.Management.Automation.Language.CommandAst]) { return $false }
        $name = $node.GetCommandName()
        return $name -and $name.Equals('Start-Process', [System.StringComparison]::OrdinalIgnoreCase)
      }, $true))
  $legacySleeps = @($selfAst.FindAll({
        param($node)
        if ($node -isnot [System.Management.Automation.Language.CommandAst]) { return $false }
        $name = $node.GetCommandName()
        return $name -and
          $name.Equals('Start-Sleep', [System.StringComparison]::OrdinalIgnoreCase) -and
          $node.Extent.Text -match '(?i)-Seconds\s+30(?:\D|$)'
      }, $true))
  if ($selfParseErrors.Count -ne 0 -or $selfProcessCommands.Count -ne 0 -or $legacySleeps.Count -ne 0) {
    throw 'The lifecycle self-test retained a shell-spawned or visible descendant fixture.'
  }
  $selfTestSource = [System.IO.File]::ReadAllText($PSCommandPath)
  if (-not $selfTestSource.Contains('-CreateNoWindow') -or
      -not $selfTestSource.Contains('start.CreateNoWindow = true')) {
    throw 'The lifecycle self-test lost its no-window process contract.'
  }

  $source = [System.IO.File]::ReadAllText($agentPath)
  foreach ($forbidden in @('ReadToEndAsync', 'error = $_.Exception.Message')) {
    if ($source.Contains($forbidden)) {
      throw "The lifecycle agent retained forbidden process/evidence pattern: $forbidden"
    }
  }
  if ($source -match '\$env:CODEHANGAR_SANDBOX_AGENT|\$env:USERNAME\s*-') {
    throw 'The lifecycle agent retained a caller-controlled Sandbox identity authorization path.'
  }
  $agentWaitProcessCommands = @($agentAst.FindAll({
        param($node)
        if ($node -isnot [System.Management.Automation.Language.CommandAst]) { return $false }
        $name = $node.GetCommandName()
        return $name -and
          $name.Equals('Start-Process', [System.StringComparison]::OrdinalIgnoreCase) -and
          $node.CommandElements.Extent.Text -contains '-Wait'
      }, $true))
  if ($agentWaitProcessCommands.Count -ne 0) {
    throw 'The lifecycle agent retained an unbounded Start-Process -Wait call.'
  }
  foreach ($required in @(
      'CreateKillOnCloseJob',
      'CREATE_SUSPENDED',
      'CREATE_NO_WINDOW',
      'StartSuspended',
      'ResumeThread',
      'GetActiveProcessCount',
      'BuildEnvironmentBlock',
      'ReadBoundedAsync',
      '[System.IO.FileMode]::CreateNew',
      'FILE_FLAG_OPEN_REPARSE_POINT',
      'Flush($true)',
      '[System.Security.Principal.WindowsIdentity]::GetCurrent()',
      'Get-CimInstance Win32_ComputerSystem',
      'Get-CimInstance Win32_UserAccount',
      '$CreateNoWindow.IsPresent',
      "`$identitySid -notmatch '-504`$'"
    )) {
    if (-not $source.Contains($required)) {
      throw "The lifecycle agent lost a required hardening contract: $required"
    }
  }

  Write-Host 'Sandbox lifecycle agent process-boundary self-test passed.' -ForegroundColor Green
} finally {
  foreach ($resultLock in $script:LifecycleResultLocks) {
    try { $resultLock.Dispose() } catch { }
  }
  $script:LifecycleResultLocks.Clear()
  if (-not $testRoot.StartsWith($selfTestPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw 'Refusing to clean an unexpected lifecycle-agent self-test path.'
  }
  if (Test-Path -LiteralPath $testRoot -PathType Container) {
    Remove-Item -LiteralPath $testRoot -Recurse -Force
  }
}
