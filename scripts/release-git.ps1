Set-StrictMode -Version Latest

function Test-CodeHangarPathInside {
  param(
    [Parameter(Mandatory = $true)][string]$Parent,
    [Parameter(Mandatory = $true)][string]$Child
  )

  $relative = [System.IO.Path]::GetRelativePath(
    [System.IO.Path]::GetFullPath($Parent),
    [System.IO.Path]::GetFullPath($Child)
  )
  return $relative -eq '.' -or (
    $relative -ne '..' -and
    -not $relative.StartsWith("..$([System.IO.Path]::DirectorySeparatorChar)") -and
    -not [System.IO.Path]::IsPathRooted($relative)
  )
}

function Assert-CodeHangarSafeGitEnvironment {
  param(
    [System.Collections.IDictionary]$Environment,
    [string]$Label = 'The release Git boundary'
  )

  if ($null -eq $Environment) {
    $Environment = [System.Environment]::GetEnvironmentVariables()
  }
  $safeValues = @{
    GIT_CONFIG_GLOBAL = if ($IsWindows) { 'NUL' } else { '/dev/null' }
    GIT_CONFIG_NOSYSTEM = '1'
    GIT_NO_LAZY_FETCH = '1'
    GIT_NO_REPLACE_OBJECTS = '1'
    GIT_OPTIONAL_LOCKS = '0'
    GIT_PAGER = 'cat'
    GIT_TERMINAL_PROMPT = '0'
  }
  foreach ($entry in $Environment.GetEnumerator()) {
    $name = [string]$entry.Key
    $value = [string]$entry.Value
    if (-not $name.StartsWith('GIT_', [System.StringComparison]::OrdinalIgnoreCase) -or
        [string]::IsNullOrWhiteSpace($value)) {
      continue
    }
    $canonicalName = $name.ToUpperInvariant()
    if (-not $safeValues.ContainsKey($canonicalName) -or $value -cne $safeValues[$canonicalName]) {
      throw "$Label refuses inherited $name because it can redirect Git repository, object, index, config or executable state."
    }
  }
}

function Assert-CodeHangarPlainExistingPath {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$Leaf
  )

  $full = [System.IO.Path]::GetFullPath($Path)
  if (-not (Test-Path -LiteralPath $full)) { throw "$Label does not exist." }
  $root = [System.IO.Path]::GetPathRoot($full)
  $current = $root
  foreach ($segment in $full.Substring($root.Length).Split(
      @([System.IO.Path]::DirectorySeparatorChar, [System.IO.Path]::AltDirectorySeparatorChar),
      [System.StringSplitOptions]::RemoveEmptyEntries
    )) {
    $current = Join-Path $current $segment
    $item = Get-Item -LiteralPath $current -Force
    if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw "$Label contains a link or reparse point."
    }
  }
  $final = Get-Item -LiteralPath $full -Force
  if ($Leaf -and $final.PSIsContainer) { throw "$Label is not a file." }
  return $final.FullName
}

function Resolve-CodeHangarGitExecutable {
  param([Parameter(Mandatory = $true)][string]$RepoRoot)

  Assert-CodeHangarSafeGitEnvironment -Label 'Git executable resolution'
  $root = [System.IO.Path]::GetFullPath($RepoRoot)
  $command = Get-Command git.exe -CommandType Application -ErrorAction Stop | Select-Object -First 1
  $path = Assert-CodeHangarPlainExistingPath -Path $command.Source -Label 'The Git executable' -Leaf
  if (Test-CodeHangarPathInside -Parent $root -Child $path) {
    throw 'The Git executable resolves inside the repository.'
  }
  if ($IsWindows) {
    $signature = Get-AuthenticodeSignature -LiteralPath $path
    if ($signature.Status -ne [System.Management.Automation.SignatureStatus]::Valid) {
      throw 'The Git executable does not have a valid Authenticode signature.'
    }
  }
  return $path
}

function Initialize-CodeHangarGitProcessBoundaryTypes {
  if ($null -ne ('CodeHangarGitBoundedMemoryStream' -as [type]) -and
      $null -ne ('CodeHangarGitProcessJob' -as [type])) { return }

  Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;

public sealed class CodeHangarGitBoundedMemoryStream : MemoryStream
{
    private readonly long maximumLength;

    public CodeHangarGitBoundedMemoryStream(long maximumLength)
    {
        if (maximumLength <= 0) throw new ArgumentOutOfRangeException(nameof(maximumLength));
        this.maximumLength = maximumLength;
    }

    private void Guard(int count)
    {
        if (count < 0 || Length > maximumLength - count)
            throw new IOException("The release Git child exceeded its bounded output limit.");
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

public sealed class CodeHangarGitProcessJob : IDisposable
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

    public CodeHangarGitProcessJob()
    {
        handle = CreateJobObject(IntPtr.Zero, null);
        if (handle == IntPtr.Zero)
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not create the release Git child job object.");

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
            throw new Win32Exception(error, "Could not configure the release Git child job object.");
        }
    }

    public void Assign(Process process)
    {
        if (process == null) throw new ArgumentNullException(nameof(process));
        if (handle == IntPtr.Zero) throw new ObjectDisposedException(nameof(CodeHangarGitProcessJob));
        if (!AssignProcessToJobObject(handle, process.Handle))
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not assign the release Git child to its kill-on-close job object.");
    }

    public void Terminate()
    {
        if (handle != IntPtr.Zero && !TerminateJobObject(handle, 1))
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not terminate the release Git child job object.");
    }

    public void Dispose()
    {
        IntPtr current = Interlocked.Exchange(ref handle, IntPtr.Zero);
        if (current != IntPtr.Zero) CloseHandle(current);
    }
}
'@
}

function Get-CodeHangarGitChildEnvironment {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$GitExecutable,
    [switch]$IncludeUserConfig
  )

  $environment = [System.Collections.Generic.Dictionary[string,string]]::new([StringComparer]::OrdinalIgnoreCase)
  foreach ($name in @('SystemRoot', 'WINDIR', 'TEMP', 'TMP')) {
    $value = [Environment]::GetEnvironmentVariable($name, 'Process')
    if ([string]::IsNullOrWhiteSpace($value)) { continue }
    $full = Assert-CodeHangarPlainExistingPath -Path $value -Label "The release Git child $name directory"
    if (-not (Get-Item -LiteralPath $full -Force).PSIsContainer) {
      throw "The release Git child $name value must be a directory."
    }
    if (Test-CodeHangarPathInside -Parent $RepoRoot -Child $full) {
      throw "The release Git child $name directory resolves inside the repository."
    }
    $environment[$name] = $full
  }

  if (-not $environment.ContainsKey('SystemRoot')) {
    throw 'The release Git child requires an explicit SystemRoot.'
  }
  if (-not $environment.ContainsKey('WINDIR')) { $environment['WINDIR'] = $environment['SystemRoot'] }
  if (-not $environment.ContainsKey('TEMP') -or -not $environment.ContainsKey('TMP')) {
    throw 'The release Git child requires explicit TEMP and TMP directories.'
  }

  $system32 = Assert-CodeHangarPlainExistingPath `
    -Path (Join-Path $environment['SystemRoot'] 'System32') `
    -Label 'The release Git child System32 directory'
  if (-not (Get-Item -LiteralPath $system32 -Force).PSIsContainer) {
    throw 'The release Git child System32 path must be a directory.'
  }
  $commandProcessor = Assert-CodeHangarPlainExistingPath `
    -Path (Join-Path $system32 'cmd.exe') `
    -Label 'The release Git child command processor' `
    -Leaf
  $gitDirectory = [IO.Path]::GetDirectoryName($GitExecutable)
  $environment['COMSPEC'] = $commandProcessor
  $environment['PATHEXT'] = '.COM;.EXE;.BAT;.CMD'
  $environment['PATH'] = @($gitDirectory, $system32) -join [IO.Path]::PathSeparator
  $environment['LC_ALL'] = 'C.UTF-8'
  $environment['NO_COLOR'] = '1'
  $environment['GIT_NO_LAZY_FETCH'] = '1'
  $environment['GIT_NO_REPLACE_OBJECTS'] = '1'
  $environment['GIT_OPTIONAL_LOCKS'] = '0'
  $environment['GIT_PAGER'] = 'cat'
  $environment['GIT_TERMINAL_PROMPT'] = '0'

  if ($IncludeUserConfig) {
    foreach ($name in @('HOME', 'USERPROFILE', 'XDG_CONFIG_HOME')) {
      $value = [Environment]::GetEnvironmentVariable($name, 'Process')
      if (-not [string]::IsNullOrWhiteSpace($value)) { $environment[$name] = $value }
    }
  } else {
    $environment['GIT_CONFIG_NOSYSTEM'] = '1'
    $environment['GIT_CONFIG_GLOBAL'] = if ($IsWindows) { 'NUL' } else { '/dev/null' }
  }
  return $environment
}

function Invoke-CodeHangarGit {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [string]$GitExecutable,
    [switch]$IncludeUserConfig,
    [ValidateRange(1, 600000)][int]$TimeoutMilliseconds = 120000,
    [ValidateRange(1, 67108864)][int]$MaximumStdoutBytes = 16777216,
    [ValidateRange(1, 16777216)][int]$MaximumStderrBytes = 4194304
  )

  Assert-CodeHangarSafeGitEnvironment
  $root = [System.IO.Path]::GetFullPath($RepoRoot)
  $gitMarker = Join-Path $root '.git'
  if (-not (Test-Path -LiteralPath $gitMarker)) { throw 'The release worktree has no .git directory or gitfile.' }
  $gitMarker = Assert-CodeHangarPlainExistingPath -Path $gitMarker -Label 'The release worktree Git metadata marker'
  if ([string]::IsNullOrWhiteSpace($GitExecutable)) {
    $GitExecutable = Resolve-CodeHangarGitExecutable -RepoRoot $root
  }
  $gitPath = Assert-CodeHangarPlainExistingPath -Path $GitExecutable -Label 'The Git executable' -Leaf
  if (Test-CodeHangarPathInside -Parent $root -Child $gitPath) {
    throw 'The Git executable resolves inside the repository.'
  }

  $start = [System.Diagnostics.ProcessStartInfo]::new()
  $start.FileName = $gitPath
  $start.WorkingDirectory = $root
  $start.UseShellExecute = $false
  $start.CreateNoWindow = $true
  $start.RedirectStandardOutput = $true
  $start.RedirectStandardError = $true
  $start.StandardOutputEncoding = [Text.UTF8Encoding]::new($false, $true)
  $start.StandardErrorEncoding = [Text.UTF8Encoding]::new($false, $true)
  $nullDevice = if ($IsWindows) { 'NUL' } else { '/dev/null' }
  # These two exact read-only queries must observe the configured hook policy,
  # not this process boundary's override. Neither Git command can run a hook.
  # Every other argument shape retains the hook-disabling override.
  $readsHookPolicy = (
    $Arguments.Count -eq 3 -and $Arguments[0] -ceq 'config' -and
    $Arguments[1] -ceq '--get' -and $Arguments[2] -ceq 'core.hooksPath'
  ) -or (
    $Arguments.Count -eq 4 -and $Arguments[0] -ceq 'rev-parse' -and
    $Arguments[1] -ceq '--path-format=absolute' -and
    $Arguments[2] -ceq '--git-path' -and $Arguments[3] -ceq 'hooks/pre-push'
  )
  $hookArguments = if ($readsHookPolicy) { @() } else { @('-c', "core.hooksPath=$nullDevice") }
  foreach ($argument in @(
      '--no-pager',
      '--no-replace-objects',
      "--git-dir=$gitMarker",
      "--work-tree=$root",
      '-c', 'core.fsmonitor=false',
      '-c', 'core.untrackedCache=false',
      '-c', 'submodule.recurse=false'
    ) + $hookArguments + $Arguments) {
    [void]$start.ArgumentList.Add([string]$argument)
  }

  $start.Environment.Clear()
  $childEnvironment = Get-CodeHangarGitChildEnvironment `
    -RepoRoot $root `
    -GitExecutable $gitPath `
    -IncludeUserConfig:$IncludeUserConfig
  foreach ($entry in $childEnvironment.GetEnumerator()) {
    $start.Environment[[string]$entry.Key] = [string]$entry.Value
  }

  Initialize-CodeHangarGitProcessBoundaryTypes
  $process = [System.Diagnostics.Process]::new()
  $process.StartInfo = $start
  $stdoutMemory = [CodeHangarGitBoundedMemoryStream]::new($MaximumStdoutBytes)
  $stderrMemory = [CodeHangarGitBoundedMemoryStream]::new($MaximumStderrBytes)
  $copyCancellation = [Threading.CancellationTokenSource]::new()
  $stdoutTask = $null
  $stderrTask = $null
  $job = $null
  $started = $false
  $accepted = $false
  $clock = [Diagnostics.Stopwatch]::StartNew()
  try {
    if ($IsWindows) { $job = [CodeHangarGitProcessJob]::new() }
    if (-not $process.Start()) { throw 'Git could not be started.' }
    $started = $true
    if ($null -ne $job) { $job.Assign($process) }
    $stdoutTask = $process.StandardOutput.BaseStream.CopyToAsync($stdoutMemory, 81920, $copyCancellation.Token)
    $stderrTask = $process.StandardError.BaseStream.CopyToAsync($stderrMemory, 81920, $copyCancellation.Token)

    $processExited = $false
    while (-not $processExited -or -not $stdoutTask.IsCompleted -or -not $stderrTask.IsCompleted) {
      if ($stdoutTask.IsFaulted) {
        throw "Git standard output capture failed or exceeded $MaximumStdoutBytes bytes; no result was accepted."
      }
      if ($stderrTask.IsFaulted) {
        throw "Git standard error capture failed or exceeded $MaximumStderrBytes bytes; no result was accepted."
      }
      if ($stdoutTask.IsCanceled -or $stderrTask.IsCanceled) {
        throw 'Git stream capture was cancelled; no result was accepted.'
      }
      if ($clock.ElapsedMilliseconds -ge $TimeoutMilliseconds) {
        throw "Git exceeded its single $TimeoutMilliseconds millisecond process-and-drain deadline; no result was accepted."
      }
      $remaining = $TimeoutMilliseconds - [int]$clock.ElapsedMilliseconds
      $slice = [Math]::Max(1, [Math]::Min(50, $remaining))
      if (-not $processExited) {
        $processExited = $process.WaitForExit($slice)
      } else {
        [Threading.Thread]::Sleep($slice)
      }
    }
    if ($stdoutTask.IsFaulted -or $stderrTask.IsFaulted) {
      throw 'Git redirected stream capture failed; no result was accepted.'
    }
    if ($stdoutTask.IsCanceled -or $stderrTask.IsCanceled) {
      throw 'Git redirected stream capture was cancelled; no result was accepted.'
    }
    if ($clock.ElapsedMilliseconds -ge $TimeoutMilliseconds) {
      throw "Git exceeded its single $TimeoutMilliseconds millisecond process-and-drain deadline; no result was accepted."
    }
    [void]$stdoutTask.GetAwaiter().GetResult()
    [void]$stderrTask.GetAwaiter().GetResult()
    $stdoutBytes = $stdoutMemory.ToArray()
    $stderrBytes = $stderrMemory.ToArray()
    $encoding = [Text.UTF8Encoding]::new($false, $true)
    $stdout = $encoding.GetString($stdoutBytes)
    $stderr = $encoding.GetString($stderrBytes)
    $accepted = $true
    return [pscustomobject]@{
      ExitCode = [int]$process.ExitCode
      Stdout = [string]$stdout
      Stderr = [string]$stderr
      Executable = $gitPath
    }
  } finally {
    $clock.Stop()
    if (-not $accepted -and $started) {
      $copyCancellation.Cancel()
      if ($null -ne $job) {
        try { $job.Terminate() } catch { }
      }
      try { $process.Kill($true) } catch { }
      try { [void]$process.WaitForExit(5000) } catch { }
      try { $process.StandardOutput.BaseStream.Dispose() } catch { }
      try { $process.StandardError.BaseStream.Dispose() } catch { }
      $pendingCopies = @(@($stdoutTask, $stderrTask) | Where-Object { $null -ne $_ -and -not $_.IsCompleted })
      if ($pendingCopies.Count -ne 0) {
        try { [void][Threading.Tasks.Task]::WaitAll([Threading.Tasks.Task[]]$pendingCopies, 5000) } catch { }
      }
    }
    if ($null -ne $job) { $job.Dispose() }
    foreach ($memory in @($stdoutMemory, $stderrMemory)) {
      try {
        $internalBuffer = $memory.GetBuffer()
        [Array]::Clear($internalBuffer, 0, $internalBuffer.Length)
      } catch { }
      $memory.Dispose()
    }
    $copyCancellation.Dispose()
    $process.Dispose()
  }
}

function Get-CodeHangarGitContext {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [string]$GitExecutable,
    [switch]$IncludeUserConfig
  )

  $root = [System.IO.Path]::GetFullPath($RepoRoot).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  if ([string]::IsNullOrWhiteSpace($GitExecutable)) {
    $GitExecutable = Resolve-CodeHangarGitExecutable -RepoRoot $root
  }
  $top = Invoke-CodeHangarGit -RepoRoot $root -GitExecutable $GitExecutable -IncludeUserConfig:$IncludeUserConfig -Arguments @('rev-parse', '--path-format=absolute', '--show-toplevel')
  $common = Invoke-CodeHangarGit -RepoRoot $root -GitExecutable $GitExecutable -IncludeUserConfig:$IncludeUserConfig -Arguments @('rev-parse', '--path-format=absolute', '--git-common-dir')
  $inside = Invoke-CodeHangarGit -RepoRoot $root -GitExecutable $GitExecutable -IncludeUserConfig:$IncludeUserConfig -Arguments @('rev-parse', '--is-inside-work-tree')
  if ($top.ExitCode -ne 0 -or $common.ExitCode -ne 0 -or $inside.ExitCode -ne 0) {
    throw 'The intended Git worktree/common-dir context could not be proved.'
  }
  $reportedRoot = [System.IO.Path]::GetFullPath($top.Stdout.Trim()).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  if (-not $reportedRoot.Equals($root, [System.StringComparison]::OrdinalIgnoreCase) -or
      $inside.Stdout.Trim() -cne 'true') {
    throw 'Git resolved a different worktree than the requested repository root.'
  }
  $commonPath = Assert-CodeHangarPlainExistingPath -Path $common.Stdout.Trim() -Label 'The Git common directory'
  foreach ($unexpected in @(
      (Join-Path $commonPath 'objects\info\alternates'),
      (Join-Path $commonPath 'info\grafts'),
      (Join-Path $commonPath 'shallow')
    )) {
    if (Test-Path -LiteralPath $unexpected) {
      throw 'The release Git context contains alternates, grafts or shallow history.'
    }
  }
  $replaceRefs = Invoke-CodeHangarGit -RepoRoot $root -GitExecutable $GitExecutable -IncludeUserConfig:$IncludeUserConfig -Arguments @('for-each-ref', '--format=%(refname)', 'refs/replace')
  if ($replaceRefs.ExitCode -ne 0 -or -not [string]::IsNullOrWhiteSpace($replaceRefs.Stdout)) {
    throw 'The release Git context contains or could not exclude replacement refs.'
  }
  return [pscustomobject]@{
    RepoRoot = $root
    CommonDirectory = $commonPath
    GitExecutable = $GitExecutable
  }
}
