[CmdletBinding()]
param([switch]$SelfTest)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if (-not $SelfTest) {
  throw 'This script is a synthetic self-test only. Invoke it with -SelfTest.'
}

. (Join-Path $PSScriptRoot 'release-git.ps1')

function Assert-ReleaseGitSelfTest {
  param(
    [Parameter(Mandatory = $true)][bool]$Condition,
    [Parameter(Mandatory = $true)][string]$Message
  )
  if (-not $Condition) { throw "release-git self-test failed: $Message" }
}

$tempParent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd([IO.Path]::DirectorySeparatorChar)
$root = Join-Path $tempParent "codehangar-release-git-selftest-$([guid]::NewGuid().ToString('N'))"
$tools = Join-Path $root 'tools'
$fakeSource = Join-Path $tools 'fake-git.cs'
$fakeGit = Join-Path $tools 'fake-git.exe'
$sentinel = Join-Path $root 'descendant-survived.txt'
$oldNodeOptions = [Environment]::GetEnvironmentVariable('NODE_OPTIONS', 'Process')
$oldSecret = [Environment]::GetEnvironmentVariable('CODEHANGAR_RELEASE_GIT_SELFTEST_SECRET', 'Process')

try {
  [void][IO.Directory]::CreateDirectory($tools)
  $repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
  [IO.File]::WriteAllText($fakeSource, @'
using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Text;
using System.Threading;

public static class CodeHangarFakeGitProgram
{
    public static int Main(string[] args)
    {
        if (args.Length >= 2 && args[0] == "--child")
        {
            Thread.Sleep(1500);
            using (var stream = new FileStream(args[1], FileMode.CreateNew, FileAccess.Write, FileShare.None))
            {
                byte[] bytes = Encoding.UTF8.GetBytes("descendant escaped job custody");
                stream.Write(bytes, 0, bytes.Length);
                stream.Flush(true);
            }
            Console.Out.Write("late descendant output");
            return 0;
        }
        if (args.Contains("selftest-environment"))
        {
            Console.Out.WriteLine("NODE_OPTIONS=" + (Environment.GetEnvironmentVariable("NODE_OPTIONS") ?? ""));
            Console.Out.WriteLine("SECRET=" + (Environment.GetEnvironmentVariable("CODEHANGAR_RELEASE_GIT_SELFTEST_SECRET") ?? ""));
            Console.Out.WriteLine("COMSPEC=" + (Environment.GetEnvironmentVariable("COMSPEC") ?? ""));
            Console.Out.WriteLine("PATH=" + (Environment.GetEnvironmentVariable("PATH") ?? ""));
            Console.Out.WriteLine("GIT_CONFIG_NOSYSTEM=" + (Environment.GetEnvironmentVariable("GIT_CONFIG_NOSYSTEM") ?? ""));
            Console.Out.WriteLine("GIT_CONFIG_GLOBAL=" + (Environment.GetEnvironmentVariable("GIT_CONFIG_GLOBAL") ?? ""));
            Console.Error.Write("separate-stderr");
            return 7;
        }
        if (args.Contains("selftest-overflow"))
        {
            Console.Out.Write(new string('x', 8192));
            return 0;
        }
        int descendantIndex = Array.IndexOf(args, "selftest-descendant");
        if (descendantIndex >= 0 && descendantIndex + 1 < args.Length)
        {
            string executable = Assembly.GetExecutingAssembly().Location;
            var start = new ProcessStartInfo(executable, "--child \"" + args[descendantIndex + 1].Replace("\"", "\\\"") + "\"");
            start.UseShellExecute = false;
            start.CreateNoWindow = true;
            Process.Start(start);
            return 0;
        }
        Console.Out.Write(String.Join("\n", args));
        return 0;
    }
}
'@, [Text.UTF8Encoding]::new($false))
  $csc = Join-Path $env:SystemRoot 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
  if (-not (Test-Path -LiteralPath $csc -PathType Leaf)) {
    $csc = Join-Path $env:SystemRoot 'Microsoft.NET\Framework\v4.0.30319\csc.exe'
  }
  & $csc /nologo /target:exe "/out:$fakeGit" $fakeSource
  if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $fakeGit -PathType Leaf)) {
    throw 'Could not compile the synthetic release-git boundary fixture.'
  }

  [Environment]::SetEnvironmentVariable('NODE_OPTIONS', '--require=poisoned.js', 'Process')
  [Environment]::SetEnvironmentVariable('CODEHANGAR_RELEASE_GIT_SELFTEST_SECRET', 'must-not-cross-boundary', 'Process')
  $environmentResult = Invoke-CodeHangarGit `
    -RepoRoot $repo `
    -GitExecutable $fakeGit `
    -Arguments @('selftest-environment') `
    -TimeoutMilliseconds 5000 `
    -MaximumStdoutBytes 4096 `
    -MaximumStderrBytes 4096
  Assert-ReleaseGitSelfTest ($environmentResult.ExitCode -eq 7) 'nonzero Git exit codes did not preserve the return contract'
  Assert-ReleaseGitSelfTest ($environmentResult.Stdout -match '(?m)^NODE_OPTIONS=\r?$') 'NODE_OPTIONS crossed the allowlisted child boundary'
  Assert-ReleaseGitSelfTest ($environmentResult.Stdout -match '(?m)^SECRET=\r?$') 'an arbitrary ambient secret crossed the allowlisted child boundary'
  Assert-ReleaseGitSelfTest ($environmentResult.Stdout -match '(?mi)^COMSPEC=.+\\System32\\cmd\.exe\r?$') 'COMSPEC was not rebound to System32 cmd.exe'
  Assert-ReleaseGitSelfTest ($environmentResult.Stdout -cmatch '(?m)^GIT_CONFIG_NOSYSTEM=1\r?$') 'GIT_CONFIG_NOSYSTEM was not rebound to the exact safe value'
  $expectedGitGlobal = if ($IsWindows) { 'NUL' } else { '/dev/null' }
  $expectedGitGlobalPattern = [Regex]::Escape($expectedGitGlobal)
  Assert-ReleaseGitSelfTest ($environmentResult.Stdout -cmatch "(?m)^GIT_CONFIG_GLOBAL=$expectedGitGlobalPattern\r?$") 'GIT_CONFIG_GLOBAL was not rebound to the exact null-device value'
  Assert-ReleaseGitSelfTest ($environmentResult.Stdout -notmatch 'poisoned') 'the child PATH or output retained poisoned ambient content'
  Assert-ReleaseGitSelfTest ($environmentResult.Stderr -ceq 'separate-stderr') 'stderr was not captured separately from stdout'

  foreach ($case in @(
      @{ Arguments = @('config', '--get', 'core.hooksPath'); ReadsPolicy = $true },
      @{ Arguments = @('rev-parse', '--path-format=absolute', '--git-path', 'hooks/pre-push'); ReadsPolicy = $true },
      @{ Arguments = @('config', '--get', 'core.hooksPath', 'extra'); ReadsPolicy = $false },
      @{ Arguments = @('config', '--get', 'Core.hooksPath'); ReadsPolicy = $false },
      @{ Arguments = @('config', 'core.hooksPath', 'unexpected'); ReadsPolicy = $false },
      @{ Arguments = @('rev-parse', '--path-format=absolute', '--git-path', 'hooks/post-checkout'); ReadsPolicy = $false },
      @{ Arguments = @('status', '--porcelain=v1'); ReadsPolicy = $false }
    )) {
    $queryResult = Invoke-CodeHangarGit -RepoRoot $repo -GitExecutable $fakeGit -Arguments $case.Arguments
    $hasHookOverride = $queryResult.Stdout.Contains("core.hooksPath=$expectedGitGlobal")
    Assert-ReleaseGitSelfTest ($hasHookOverride -eq (-not $case.ReadsPolicy)) 'hook override was absent outside the exact read queries or hid the real hook policy'
  }

  $overflowRejected = $false
  try {
    [void](Invoke-CodeHangarGit `
        -RepoRoot $repo `
        -GitExecutable $fakeGit `
        -Arguments @('selftest-overflow') `
        -TimeoutMilliseconds 5000 `
        -MaximumStdoutBytes 1024 `
        -MaximumStderrBytes 1024)
  } catch {
    $overflowRejected = $true
  }
  Assert-ReleaseGitSelfTest $overflowRejected 'oversized Git stdout was accepted'

  $deadlineRejected = $false
  $clock = [Diagnostics.Stopwatch]::StartNew()
  try {
    [void](Invoke-CodeHangarGit `
        -RepoRoot $repo `
        -GitExecutable $fakeGit `
        -Arguments @('selftest-descendant', $sentinel) `
        -TimeoutMilliseconds 250 `
        -MaximumStdoutBytes 1024 `
        -MaximumStderrBytes 1024)
  } catch {
    $deadlineRejected = $_.Exception.Message -match 'single 250 millisecond process-and-drain deadline'
  } finally {
    $clock.Stop()
  }
  Assert-ReleaseGitSelfTest $deadlineRejected 'a descendant-held output pipe escaped the one deadline'
  Assert-ReleaseGitSelfTest ($clock.ElapsedMilliseconds -lt 6000) 'deadline cleanup was itself unbounded'
  [Threading.Thread]::Sleep(2000)
  Assert-ReleaseGitSelfTest (-not (Test-Path -LiteralPath $sentinel)) 'the timed-out Git descendant survived kill-on-close job cleanup'

  'PASS: release Git separate-stream bounds, one deadline, descendant cleanup, return contract and exact allowlisted environment.'
} finally {
  [Environment]::SetEnvironmentVariable('NODE_OPTIONS', $oldNodeOptions, 'Process')
  [Environment]::SetEnvironmentVariable('CODEHANGAR_RELEASE_GIT_SELFTEST_SECRET', $oldSecret, 'Process')
  if (Test-Path -LiteralPath $root) {
    $resolved = [IO.Path]::GetFullPath($root)
    $expectedPrefix = Join-Path $tempParent 'codehangar-release-git-selftest-'
    if (-not $resolved.StartsWith($expectedPrefix, [StringComparison]::Ordinal)) {
      throw 'Refusing to remove an unexpected release-git self-test path.'
    }
    Remove-Item -LiteralPath $resolved -Recurse -Force
  }
}
