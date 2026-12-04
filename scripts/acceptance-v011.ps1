[CmdletBinding()]
param(
  [ValidateSet("Baseline", "RealData", "DataStress", "WslOff", "RuntimePerf", "McpHarness", "Gate3", "LocalProvider")]
  [string[]]$Lane = @("Baseline"),
  [string]$EvidenceDir,
  [string]$WebView2InstallerPath,
  [string]$RealAntigravityWwsDb,
  [string]$RealSessionCwd
)

$ErrorActionPreference = "Stop"

# Every ignored hangar-discovery test is classified explicitly below. RealData must never sweep
# all ignored tests: that silently pulled a 200,000-file synthetic stress fixture into a lane that
# is supposed to touch only the configured real app data, and any future ignored test would have
# joined it without review. The pure acceptance-evidence selftest compares these lists with the
# ignored tests in the Rust source and fails on additions, omissions or overlap.
$realDiscoveryTestNames = @(
  "tests::real_codex_trusted_folders_without_markers_pass_filter"
  "tests::local_discovery_smoke_prints_candidates"
  "tests::real_opencode_store_discovers_and_renders_one_session_without_logging_content"
  "tests::discovery_completeness_breakdown"
  "tests::real_antigravity_wws_tail_mentions_latest_topic"
  "tests::real_antigravity_exampleproj_folder_is_in_current_set"
  "tests::real_antigravity_proto_maps_conversations_to_single_projects"
  "tests::real_exampleproj_conversation_links_registered_root"
  "tests::real_project_app_states_have_multi_app_membership"
  "tests::real_codex_inventory_coverage"
  "tests::real_session_inventory_timing"
  "tests::real_discovery_stage_timings"
  "tests::real_scan_folder_memo_before_after"
  "tests::real_session_inventory_shape_breakdown"
  "tests::real_claude_desktop_and_transcript_reconciliation"
  "tests::configured_session_cwd_discovery"
  "tests::real_claude_sessions_are_listed"
  "tests::real_hermes_state_transcript_is_readable"
  "tests::real_cursor_ide_chats_report_count"
  "tests::real_cursor_ide_chat_transcript_length"
  "tests::real_antigravity_ide_unique_conversation_count"
)

# RealData must use the machine's configured discovery sources. These three ambient overrides can
# otherwise turn the smoke test green with a synthetic root or selectively filtered source. They
# are documented here for the source-classification regression; the child environment is rebuilt
# from an exact allowlist, so none can enter a lane and the caller environment is never mutated.
$realDataClearedOverrideNames = @(
  "CODEHANGAR_DISCOVERY_INCLUDE_TECHNICAL"
  "CODEHANGAR_DISCOVERY_SMOKE_ROOT"
  "CODEHANGAR_DISCOVERY_SOURCE_KIND"
)
$realDataExplicitInputNames = @(
  "CODEHANGAR_TEST_ANTIGRAVITY_WWS_DB"
  "CODE_HANGAR_TEST_SESSION_CWD"
)
$dataStressDiscoveryTestNames = @(
  "tests::synthetic_folder_search_memo_and_time"
)
$realApiTestNames = @(
  "tests::real_hermes_session_preview_opens_through_the_public_api"
  "tests::real_cursor_ide_chat_preview_opens_through_the_public_api"
  "tests::real_enrich_current_state_marks_active_project"
)
if ($realDiscoveryTestNames.Count -ne 21 -or
    $dataStressDiscoveryTestNames.Count -ne 1 -or
    $realApiTestNames.Count -ne 3) {
  throw 'The classified discovery/API acceptance test counts changed without review.'
}

. (Join-Path $PSScriptRoot 'acceptance-test-evidence.ps1')
. (Join-Path $PSScriptRoot 'packaging-common.ps1')

function Get-AcceptanceCleanSourceState {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$GitExecutable,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $head = Invoke-CodeHangarGit -RepoRoot $RepoRoot -GitExecutable $GitExecutable -Arguments @('rev-parse', '--verify', 'HEAD')
  $tree = Invoke-CodeHangarGit -RepoRoot $RepoRoot -GitExecutable $GitExecutable -Arguments @('rev-parse', '--verify', 'HEAD^{tree}')
  $branch = Invoke-CodeHangarGit -RepoRoot $RepoRoot -GitExecutable $GitExecutable -Arguments @('branch', '--show-current')
  $status = Invoke-CodeHangarGit -RepoRoot $RepoRoot -GitExecutable $GitExecutable -Arguments @('status', '--porcelain=v1', '--untracked-files=all')
  $porcelain = if ([string]::IsNullOrEmpty($status.Stdout)) {
    @()
  } else {
    @($status.Stdout -split '\r?\n' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
  }
  $commitValue = Assert-CodeHangarCleanSourceState `
    -Head $head.Stdout `
    -HeadExitCode $head.ExitCode `
    -Porcelain $porcelain `
    -StatusExitCode $status.ExitCode `
    -Label $Label
  $treeValue = ([string]$tree.Stdout).Trim()
  $branchValue = ([string]$branch.Stdout).Trim()
  if ($tree.ExitCode -ne 0 -or $treeValue -cnotmatch '^[0-9a-fA-F]{40}([0-9a-fA-F]{24})?$') {
    throw "${Label}: Code Hangar couldn't read the committed source tree."
  }
  if ($branch.ExitCode -ne 0 -or $branchValue.Length -gt 1024 -or
      $branchValue.IndexOf([char]0) -ge 0 -or $branchValue -match '[\r\n]') {
    throw "${Label}: Code Hangar couldn't bind the source branch."
  }
  return [pscustomobject]@{
    Commit = $commitValue
    Tree = $treeValue.ToLowerInvariant()
    Branch = $branchValue
    SourceClean = $true
  }
}

function Assert-AcceptanceJsonPropertySet {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
    [Parameter(Mandatory = $true)][string[]]$Expected,
    [Parameter(Mandatory = $true)][string]$Label
  )

  if ($Element.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) {
    throw "$Label must be a JSON object."
  }
  [string[]]$actual = @($Element.EnumerateObject() | ForEach-Object { $_.Name })
  [string[]]$wanted = @($Expected)
  [Array]::Sort($actual, [StringComparer]::Ordinal)
  [Array]::Sort($wanted, [StringComparer]::Ordinal)
  if (($actual -join "`n") -cne ($wanted -join "`n")) {
    throw "$Label must contain exactly: $($wanted -join ', ')."
  }
}

function Assert-AcceptanceUniqueJsonProperties {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
    [Parameter(Mandatory = $true)][string]$Label
  )

  if ($Element.ValueKind -eq [System.Text.Json.JsonValueKind]::Object) {
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($property in $Element.EnumerateObject()) {
      if (-not $seen.Add($property.Name)) {
        throw "$Label contains duplicate JSON property '$($property.Name)'."
      }
      Assert-AcceptanceUniqueJsonProperties -Element $property.Value -Label "$Label.$($property.Name)"
    }
  } elseif ($Element.ValueKind -eq [System.Text.Json.JsonValueKind]::Array) {
    $index = 0
    foreach ($child in $Element.EnumerateArray()) {
      Assert-AcceptanceUniqueJsonProperties -Element $child -Label "$Label[$index]"
      $index += 1
    }
  }
}

function ConvertFrom-AcceptanceStrictUtf8Bytes {
  param(
    [Parameter(Mandatory = $true)][AllowEmptyCollection()][byte[]]$Bytes,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $text = [Text.UTF8Encoding]::new($false, $true).GetString($Bytes)
  if ($text.Length -gt 0 -and $text[0] -eq [char]0xFEFF) {
    throw "$Label must be UTF-8 without a byte-order mark."
  }
  if ($text.IndexOf([char]0) -ge 0) { throw "$Label contains a NUL byte." }
  return $text
}

function Get-AcceptanceUtf8Sha256 {
  param([Parameter(Mandatory = $true)][AllowEmptyString()][string]$Text)

  [byte[]]$bytes = [Text.UTF8Encoding]::new($false, $true).GetBytes($Text)
  $sha = [Security.Cryptography.SHA256]::Create()
  try {
    return [Convert]::ToHexString($sha.ComputeHash($bytes)).ToLowerInvariant()
  } finally {
    $sha.Dispose()
    if ($bytes.Length -gt 0) { [Array]::Clear($bytes, 0, $bytes.Length) }
  }
}

function Get-AcceptanceLockedFileEvidence {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label,
    [ValidateRange(1, 1073741824)][long]$MaximumBytes = 67108864,
    [switch]$IncludeBytes,
    [switch]$AllowEmpty
  )

  $fullPath = [IO.Path]::GetFullPath($Path)
  Assert-FixedLocalPathChain -Path $fullPath -Label $Label -RequireExisting
  $item = Get-Item -LiteralPath $fullPath -Force -ErrorAction Stop
  if ($item.PSIsContainer -or (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "$Label must be one regular, non-reparse file."
  }
  $stream = [IO.FileStream]::new(
    $fullPath,
    [IO.FileMode]::Open,
    [IO.FileAccess]::Read,
    [IO.FileShare]::Read
  )
  try {
    $length = [long]$stream.Length
    if ((-not $AllowEmpty -and $length -eq 0) -or $length -gt $MaximumBytes) {
      throw "$Label has an invalid byte length."
    }
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
      $sha256 = [Convert]::ToHexString($sha.ComputeHash($stream)).ToLowerInvariant()
    } finally {
      $sha.Dispose()
    }
    [byte[]]$bytes = $null
    if ($IncludeBytes) {
      if ($length -gt [int]::MaxValue) { throw "$Label is too large to read as one receipt." }
      $bytes = [byte[]]::new([int]$length)
      $stream.Position = 0
      $offset = 0
      while ($offset -lt $bytes.Length) {
        $read = $stream.Read($bytes, $offset, $bytes.Length - $offset)
        if ($read -le 0) { throw "$Label ended before its declared byte length." }
        $offset += $read
      }
    }
    return [pscustomobject]@{
      Path = $fullPath
      Length = $length
      Sha256 = $sha256
      Bytes = $bytes
    }
  } finally {
    $stream.Dispose()
  }
}

function Open-AcceptanceArtifactCustody {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label,
    [ValidateRange(1, 1073741824)][long]$MaximumBytes = 1073741824
  )

  $fullPath = [IO.Path]::GetFullPath($Path)
  Assert-FixedLocalPathChain -Path $fullPath -Label $Label -RequireExisting
  $item = Get-Item -LiteralPath $fullPath -Force -ErrorAction Stop
  if ($item.PSIsContainer -or (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "$Label must be one regular, non-reparse file."
  }

  $stream = [IO.FileStream]::new(
    $fullPath,
    [IO.FileMode]::Open,
    [IO.FileAccess]::Read,
    [IO.FileShare]::Read
  )
  try {
    $length = [long]$stream.Length
    if ($length -le 0 -or $length -gt $MaximumBytes) {
      throw "$Label has an invalid byte length."
    }
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
      $sha256 = [Convert]::ToHexString($sha.ComputeHash($stream)).ToLowerInvariant()
    } finally {
      $sha.Dispose()
    }
    $stream.Position = 0
    return [pscustomobject]@{
      Path = $fullPath
      Length = $length
      Sha256 = $sha256
      Stream = $stream
    }
  } catch {
    $stream.Dispose()
    throw
  }
}

function Initialize-AcceptanceNativeProcessBoundary {
  if ($null -ne ('CodeHangarAcceptanceNativeBoundary' -as [type])) { return }

  Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading.Tasks;
using Microsoft.Win32.SafeHandles;

public sealed class CodeHangarAcceptanceNativeResult
{
    public int ExitCode { get; set; }
    public byte[] StdoutBytes { get; set; }
    public byte[] StderrBytes { get; set; }
    public long ElapsedMilliseconds { get; set; }
    public uint ActiveProcessesAtCompletion { get; set; }
    public string FailureCode { get; set; }
}

public static class CodeHangarAcceptanceNativeBoundary
{
    private const uint CREATE_SUSPENDED = 0x00000004;
    private const uint CREATE_NO_WINDOW = 0x08000000;
    private const uint CREATE_UNICODE_ENVIRONMENT = 0x00000400;
    private const uint EXTENDED_STARTUPINFO_PRESENT = 0x00080000;
    private const uint STARTF_USESTDHANDLES = 0x00000100;
    private const uint HANDLE_FLAG_INHERIT = 0x00000001;
    private const uint PROC_THREAD_ATTRIBUTE_HANDLE_LIST = 0x00020002;
    private const uint JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x00002000;
    private const uint GENERIC_READ = 0x80000000;
    private const uint FILE_SHARE_READ = 0x00000001;
    private const uint FILE_SHARE_WRITE = 0x00000002;
    private const uint OPEN_EXISTING = 3;
    private const uint WAIT_OBJECT_0 = 0;
    private const uint WAIT_TIMEOUT = 258;
    private const uint STILL_ACTIVE = 259;
    private const int JobObjectBasicAccountingInformation = 1;
    private const int JobObjectExtendedLimitInformation = 9;

    [StructLayout(LayoutKind.Sequential)]
    private struct SECURITY_ATTRIBUTES
    {
        public int nLength;
        public IntPtr lpSecurityDescriptor;
        [MarshalAs(UnmanagedType.Bool)] public bool bInheritHandle;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct STARTUPINFO
    {
        public int cb;
        public string lpReserved;
        public string lpDesktop;
        public string lpTitle;
        public uint dwX;
        public uint dwY;
        public uint dwXSize;
        public uint dwYSize;
        public uint dwXCountChars;
        public uint dwYCountChars;
        public uint dwFillAttribute;
        public uint dwFlags;
        public ushort wShowWindow;
        public ushort cbReserved2;
        public IntPtr lpReserved2;
        public IntPtr hStdInput;
        public IntPtr hStdOutput;
        public IntPtr hStdError;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct STARTUPINFOEX
    {
        public STARTUPINFO StartupInfo;
        public IntPtr lpAttributeList;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PROCESS_INFORMATION
    {
        public IntPtr hProcess;
        public IntPtr hThread;
        public uint dwProcessId;
        public uint dwThreadId;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct JOBOBJECT_BASIC_ACCOUNTING_INFORMATION
    {
        public long TotalUserTime;
        public long TotalKernelTime;
        public long ThisPeriodTotalUserTime;
        public long ThisPeriodTotalKernelTime;
        public uint TotalPageFaultCount;
        public uint TotalProcesses;
        public uint ActiveProcesses;
        public uint TotalTerminatedProcesses;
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
    private struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION
    {
        public JOBOBJECT_BASIC_LIMIT_INFORMATION BasicLimitInformation;
        public IO_COUNTERS IoInfo;
        public UIntPtr ProcessMemoryLimit;
        public UIntPtr JobMemoryLimit;
        public UIntPtr PeakProcessMemoryUsed;
        public UIntPtr PeakJobMemoryUsed;
    }

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr CreateJobObject(IntPtr attributes, string name);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetInformationJobObject(
        IntPtr job, int informationClass,
        ref JOBOBJECT_EXTENDED_LIMIT_INFORMATION information, uint informationLength);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool QueryInformationJobObject(
        IntPtr job, int informationClass, IntPtr information,
        uint informationLength, IntPtr returnLength);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool TerminateJobObject(IntPtr job, uint exitCode);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CreatePipe(
        out IntPtr readPipe, out IntPtr writePipe,
        ref SECURITY_ATTRIBUTES pipeAttributes, uint size);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetHandleInformation(IntPtr handle, uint mask, uint flags);

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern IntPtr CreateFile(
        string fileName, uint desiredAccess, uint shareMode,
        ref SECURITY_ATTRIBUTES securityAttributes, uint creationDisposition,
        uint flagsAndAttributes, IntPtr templateFile);

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CreateProcess(
        string applicationName, StringBuilder commandLine,
        IntPtr processAttributes, IntPtr threadAttributes,
        [MarshalAs(UnmanagedType.Bool)] bool inheritHandles,
        uint creationFlags, IntPtr environment, string currentDirectory,
        ref STARTUPINFOEX startupInfo, out PROCESS_INFORMATION processInformation);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool InitializeProcThreadAttributeList(
        IntPtr attributeList, int attributeCount, int flags, ref IntPtr size);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool UpdateProcThreadAttribute(
        IntPtr attributeList, uint flags, IntPtr attribute,
        IntPtr value, IntPtr size, IntPtr previousValue, IntPtr returnSize);

    [DllImport("kernel32.dll")]
    private static extern void DeleteProcThreadAttributeList(IntPtr attributeList);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern uint ResumeThread(IntPtr thread);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool TerminateProcess(IntPtr process, uint exitCode);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetExitCodeProcess(IntPtr process, out uint exitCode);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr OpenProcess(uint access, bool inherit, uint processId);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool IsProcessInJob(IntPtr process, IntPtr job, out bool belongsToJob);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool QueryFullProcessImageName(IntPtr process, uint flags, StringBuilder image, ref uint length);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern uint WaitForSingleObject(IntPtr handle, uint milliseconds);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CloseHandle(IntPtr handle);

    private static string QuoteArgument(string value)
    {
        if (value == null) value = String.Empty;
        if (value.Length > 0 && value.IndexOfAny(new[] { ' ', '\t', '\n', '\v', '"' }) < 0)
            return value;
        var result = new StringBuilder();
        result.Append('"');
        int slashes = 0;
        foreach (char c in value)
        {
            if (c == '\\') { slashes++; continue; }
            if (c == '"')
            {
                result.Append('\\', slashes * 2 + 1);
                result.Append('"');
                slashes = 0;
                continue;
            }
            result.Append('\\', slashes);
            slashes = 0;
            result.Append(c);
        }
        result.Append('\\', slashes * 2);
        result.Append('"');
        return result.ToString();
    }

    private static string BuildEnvironmentBlock(IDictionary<string, string> environment)
    {
        var ordered = environment.OrderBy(pair => pair.Key, StringComparer.OrdinalIgnoreCase);
        var block = new StringBuilder();
        foreach (var pair in ordered)
        {
            if (String.IsNullOrWhiteSpace(pair.Key) || pair.Key.IndexOf('=') >= 0 ||
                pair.Key.IndexOf('\0') >= 0 || (pair.Value ?? String.Empty).IndexOf('\0') >= 0)
                throw new InvalidOperationException("invalid-environment");
            block.Append(pair.Key).Append('=').Append(pair.Value ?? String.Empty).Append('\0');
        }
        block.Append('\0');
        return block.ToString();
    }

    private static byte[] ReadBounded(IntPtr handle, int maximumBytes)
    {
        using (var safe = new SafeFileHandle(handle, true))
        using (var input = new FileStream(safe, FileAccess.Read, 8192, false))
        using (var output = new MemoryStream())
        {
            var buffer = new byte[8192];
            while (true)
            {
                int count = input.Read(buffer, 0, buffer.Length);
                if (count == 0) break;
                if (output.Length + count > maximumBytes)
                    throw new InvalidOperationException("output-limit");
                output.Write(buffer, 0, count);
            }
            return output.ToArray();
        }
    }

    private static uint ActiveProcessCount(IntPtr job)
    {
        int size = Marshal.SizeOf(typeof(JOBOBJECT_BASIC_ACCOUNTING_INFORMATION));
        IntPtr buffer = Marshal.AllocHGlobal(size);
        try
        {
            if (!QueryInformationJobObject(job, JobObjectBasicAccountingInformation,
                                           buffer, (uint)size, IntPtr.Zero))
                throw new InvalidOperationException("job-query-failed");
            return ((JOBOBJECT_BASIC_ACCOUNTING_INFORMATION)Marshal.PtrToStructure(
                buffer, typeof(JOBOBJECT_BASIC_ACCOUNTING_INFORMATION))).ActiveProcesses;
        }
        finally { Marshal.FreeHGlobal(buffer); }
    }

    private static bool WaitForZeroProcesses(IntPtr job, int milliseconds)
    {
        var clock = Stopwatch.StartNew();
        while (clock.ElapsedMilliseconds < milliseconds)
        {
            try { if (ActiveProcessCount(job) == 0) return true; }
            catch { return false; }
            System.Threading.Thread.Sleep(10);
        }
        try { return ActiveProcessCount(job) == 0; }
        catch { return false; }
    }

    private static void CloseOwnedCompilerTelemetryHelper(IntPtr job, string exactHelperPath)
    {
        // Cargo waits for compilation. MSVC's non-output telemetry helper can remain afterwards.
        // Only this exact image in this exact job is eligible; every other descendant retains the normal failure boundary.
        if (String.IsNullOrEmpty(exactHelperPath)) return;
        const int bytes = 65536;
        IntPtr list = Marshal.AllocHGlobal(bytes);
        try
        {
            if (!QueryInformationJobObject(job, 3, list, (uint)bytes, IntPtr.Zero)) return;
            int count = Marshal.ReadInt32(list, 4);
            if (count < 0 || count > (bytes - 8) / IntPtr.Size) return;
            for (int i = 0; i < count; i++)
            {
                long pid = IntPtr.Size == 8 ? Marshal.ReadInt64(list, 8 + i * IntPtr.Size) : Marshal.ReadInt32(list, 8 + i * IntPtr.Size);
                if (pid <= 0 || pid > UInt32.MaxValue) continue;
                // Query-limited + terminate + synchronize; never obtain a handle to an unrelated process by PID alone.
                IntPtr member = OpenProcess(0x1000 | 0x0001 | 0x00100000, false, (uint)pid);
                if (member == IntPtr.Zero) continue;
                try
                {
                    bool owned;
                    uint exit;
                    if (!IsProcessInJob(member, job, out owned) || !owned ||
                        !GetExitCodeProcess(member, out exit) || exit != STILL_ACTIVE) continue;
                    uint length = 32768;
                    var image = new StringBuilder((int)length);
                    if (!QueryFullProcessImageName(member, 0, image, ref length) ||
                        !String.Equals(image.ToString(), exactHelperPath, StringComparison.OrdinalIgnoreCase)) continue;
                    // The held process handle prevents a reused PID from changing the termination target.
                    if (TerminateProcess(member, 0)) WaitForSingleObject(member, 5000);
                }
                finally { CloseHandle(member); }
            }
        }
        finally { Marshal.FreeHGlobal(list); }
    }

    public static CodeHangarAcceptanceNativeResult Run(
        string application, string[] arguments, string workingDirectory,
        IDictionary<string, string> environment, int timeoutMilliseconds,
        int maximumStdoutBytes, int maximumStderrBytes, string compilerTelemetryHelperPath = null)
    {
        var result = new CodeHangarAcceptanceNativeResult {
            ExitCode = -1,
            StdoutBytes = new byte[0],
            StderrBytes = new byte[0],
            FailureCode = null,
            ActiveProcessesAtCompletion = UInt32.MaxValue
        };
        var clock = Stopwatch.StartNew();
        IntPtr job = IntPtr.Zero;
        IntPtr stdoutRead = IntPtr.Zero, stdoutWrite = IntPtr.Zero;
        IntPtr stderrRead = IntPtr.Zero, stderrWrite = IntPtr.Zero;
        IntPtr nullInput = IntPtr.Zero;
        IntPtr attributeList = IntPtr.Zero, handleList = IntPtr.Zero;
        IntPtr environmentBlock = IntPtr.Zero;
        PROCESS_INFORMATION process = new PROCESS_INFORMATION();
        bool processCreated = false, processAssigned = false, attributeListInitialized = false;
        Task<byte[]> stdoutTask = null, stderrTask = null;
        try
        {
            job = CreateJobObject(IntPtr.Zero, null);
            if (job == IntPtr.Zero) { result.FailureCode = "job-create-failed"; return result; }
            var limits = new JOBOBJECT_EXTENDED_LIMIT_INFORMATION();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if (!SetInformationJobObject(job, JobObjectExtendedLimitInformation, ref limits,
                                         (uint)Marshal.SizeOf(typeof(JOBOBJECT_EXTENDED_LIMIT_INFORMATION))))
            { result.FailureCode = "job-policy-failed"; return result; }

            var attributes = new SECURITY_ATTRIBUTES {
                nLength = Marshal.SizeOf(typeof(SECURITY_ATTRIBUTES)),
                bInheritHandle = true,
                lpSecurityDescriptor = IntPtr.Zero
            };
            if (!CreatePipe(out stdoutRead, out stdoutWrite, ref attributes, 0) ||
                !CreatePipe(out stderrRead, out stderrWrite, ref attributes, 0) ||
                !SetHandleInformation(stdoutRead, HANDLE_FLAG_INHERIT, 0) ||
                !SetHandleInformation(stderrRead, HANDLE_FLAG_INHERIT, 0))
            { result.FailureCode = "capture-create-failed"; return result; }
            nullInput = CreateFile("NUL", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
                                   ref attributes, OPEN_EXISTING, 0, IntPtr.Zero);
            if (nullInput == new IntPtr(-1)) { nullInput = IntPtr.Zero; result.FailureCode = "stdin-create-failed"; return result; }

            IntPtr attributeSize = IntPtr.Zero;
            InitializeProcThreadAttributeList(IntPtr.Zero, 1, 0, ref attributeSize);
            if (attributeSize == IntPtr.Zero) { result.FailureCode = "handle-policy-size-failed"; return result; }
            attributeList = Marshal.AllocHGlobal(attributeSize);
            if (!InitializeProcThreadAttributeList(attributeList, 1, 0, ref attributeSize))
            { result.FailureCode = "handle-policy-create-failed"; return result; }
            attributeListInitialized = true;
            IntPtr[] inheritedHandles = new[] { nullInput, stdoutWrite, stderrWrite };
            handleList = Marshal.AllocHGlobal(IntPtr.Size * inheritedHandles.Length);
            for (int i = 0; i < inheritedHandles.Length; i++)
                Marshal.WriteIntPtr(handleList, i * IntPtr.Size, inheritedHandles[i]);
            if (!UpdateProcThreadAttribute(attributeList, 0,
                    new IntPtr(PROC_THREAD_ATTRIBUTE_HANDLE_LIST), handleList,
                    new IntPtr(IntPtr.Size * inheritedHandles.Length), IntPtr.Zero, IntPtr.Zero))
            { result.FailureCode = "handle-policy-update-failed"; return result; }

            var startup = new STARTUPINFOEX();
            startup.StartupInfo.cb = Marshal.SizeOf(typeof(STARTUPINFOEX));
            startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            startup.StartupInfo.hStdInput = nullInput;
            startup.StartupInfo.hStdOutput = stdoutWrite;
            startup.StartupInfo.hStdError = stderrWrite;
            startup.lpAttributeList = attributeList;

            var commandLine = new StringBuilder(QuoteArgument(application));
            foreach (string argument in arguments ?? new string[0])
                commandLine.Append(' ').Append(QuoteArgument(argument));
            if (commandLine.Length >= 32767) { result.FailureCode = "command-line-too-long"; return result; }
            environmentBlock = Marshal.StringToHGlobalUni(BuildEnvironmentBlock(environment));
            uint flags = CREATE_SUSPENDED | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT |
                         EXTENDED_STARTUPINFO_PRESENT;
            if (!CreateProcess(application, commandLine, IntPtr.Zero, IntPtr.Zero, true,
                               flags, environmentBlock, workingDirectory, ref startup, out process))
            { result.FailureCode = "process-create-failed"; return result; }
            processCreated = true;

            CloseHandle(stdoutWrite); stdoutWrite = IntPtr.Zero;
            CloseHandle(stderrWrite); stderrWrite = IntPtr.Zero;
            CloseHandle(nullInput); nullInput = IntPtr.Zero;

            if (!AssignProcessToJobObject(job, process.hProcess))
            { result.FailureCode = "job-assignment-failed"; return result; }
            processAssigned = true;
            IntPtr stdoutReaderHandle = stdoutRead;
            stdoutRead = IntPtr.Zero;
            IntPtr stderrReaderHandle = stderrRead;
            stderrRead = IntPtr.Zero;
            stdoutTask = Task.Run(() => ReadBounded(stdoutReaderHandle, maximumStdoutBytes));
            stderrTask = Task.Run(() => ReadBounded(stderrReaderHandle, maximumStderrBytes));
            if (ResumeThread(process.hThread) == UInt32.MaxValue)
            { result.FailureCode = "process-resume-failed"; return result; }

            bool mainExited = false;
            bool compilerHelperCleanupAttempted = false;
            uint mainExitCode = STILL_ACTIVE;
            while (true)
            {
                if ((stdoutTask != null && stdoutTask.IsFaulted) ||
                    (stderrTask != null && stderrTask.IsFaulted))
                { result.FailureCode = "output-limit-or-capture-failed"; break; }
                uint wait = WaitForSingleObject(process.hProcess, 0);
                if (wait == WAIT_OBJECT_0)
                {
                    mainExited = true;
                    if (!GetExitCodeProcess(process.hProcess, out mainExitCode))
                    { result.FailureCode = "exit-code-failed"; break; }
                }
                else if (wait != WAIT_TIMEOUT)
                { result.FailureCode = "process-wait-failed"; break; }

                uint active;
                try { active = ActiveProcessCount(job); }
                catch { result.FailureCode = "job-query-failed"; break; }
                if (mainExited && active > 0 && !compilerHelperCleanupAttempted &&
                    !String.IsNullOrEmpty(compilerTelemetryHelperPath))
                {
                    compilerHelperCleanupAttempted = true;
                    CloseOwnedCompilerTelemetryHelper(job, compilerTelemetryHelperPath);
                    try { active = ActiveProcessCount(job); }
                    catch { result.FailureCode = "job-query-failed"; break; }
                }
                if (mainExited && active == 0)
                {
                    result.ActiveProcessesAtCompletion = 0;
                    result.ExitCode = unchecked((int)mainExitCode);
                    break;
                }
                if (clock.ElapsedMilliseconds >= timeoutMilliseconds)
                { result.FailureCode = mainExited ? "descendants-remained-active" : "timeout"; break; }
                System.Threading.Thread.Sleep(10);
            }

            if (result.FailureCode == null)
            {
                if (!Task.WaitAll(new Task[] { stdoutTask, stderrTask }, 30000))
                    result.FailureCode = "capture-did-not-finish";
                else if (stdoutTask.IsFaulted || stderrTask.IsFaulted)
                    result.FailureCode = "output-limit-or-capture-failed";
                else
                {
                    result.StdoutBytes = stdoutTask.Result;
                    result.StderrBytes = stderrTask.Result;
                }
            }
        }
        catch
        {
            result.FailureCode = result.FailureCode ?? "boundary-internal-failed";
        }
        finally
        {
            if (result.FailureCode != null && processCreated)
            {
                if (processAssigned && job != IntPtr.Zero)
                    TerminateJobObject(job, 0xC0000001);
                else
                    TerminateProcess(process.hProcess, 0xC0000001);
            }
            if (job != IntPtr.Zero)
            {
                if (!WaitForZeroProcesses(job, 30000))
                {
                    TerminateJobObject(job, 0xC0000001);
                    if (!WaitForZeroProcesses(job, 30000))
                        result.FailureCode = "cleanup-failed";
                }
                try { result.ActiveProcessesAtCompletion = ActiveProcessCount(job); }
                catch { if (result.FailureCode == null) result.FailureCode = "job-query-failed"; }
            }
            if (process.hThread != IntPtr.Zero) CloseHandle(process.hThread);
            if (process.hProcess != IntPtr.Zero) CloseHandle(process.hProcess);
            if (stdoutWrite != IntPtr.Zero) CloseHandle(stdoutWrite);
            if (stderrWrite != IntPtr.Zero) CloseHandle(stderrWrite);
            if (stdoutRead != IntPtr.Zero) CloseHandle(stdoutRead);
            if (stderrRead != IntPtr.Zero) CloseHandle(stderrRead);
            if (nullInput != IntPtr.Zero) CloseHandle(nullInput);
            if (attributeListInitialized) DeleteProcThreadAttributeList(attributeList);
            if (handleList != IntPtr.Zero) Marshal.FreeHGlobal(handleList);
            if (attributeList != IntPtr.Zero) Marshal.FreeHGlobal(attributeList);
            if (environmentBlock != IntPtr.Zero) Marshal.FreeHGlobal(environmentBlock);
            if (job != IntPtr.Zero) CloseHandle(job);
            clock.Stop();
            result.ElapsedMilliseconds = clock.ElapsedMilliseconds;
        }
        return result;
    }
}
'@
}

function Protect-AcceptanceEvidenceText {
  param(
    [Parameter(Mandatory = $true)][AllowEmptyString()][string]$Text,
    [string[]]$SensitiveValues = @()
  )

  $protected = $Text
  $caseInsensitive = [Text.RegularExpressions.RegexOptions]::IgnoreCase -bor
    [Text.RegularExpressions.RegexOptions]::CultureInvariant
  $sensitiveVariants = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
  foreach ($candidate in @($SensitiveValues | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })) {
    $value = [string]$candidate
    [void]$sensitiveVariants.Add($value)
    [void]$sensitiveVariants.Add($value.Replace('\', '\\'))
    [void]$sensitiveVariants.Add($value.Replace('\', '/'))
    [void]$sensitiveVariants.Add($value.Replace('/', '\/'))
    [void]$sensitiveVariants.Add($value.Replace("'", "''"))
    [void]$sensitiveVariants.Add($value.Replace('"', '\"'))
    try {
      $jsonValue = [Text.Json.JsonSerializer]::Serialize($value)
      [void]$sensitiveVariants.Add($jsonValue)
      if ($jsonValue.Length -ge 2 -and $jsonValue[0] -eq '"' -and $jsonValue[$jsonValue.Length - 1] -eq '"') {
        [void]$sensitiveVariants.Add($jsonValue.Substring(1, $jsonValue.Length - 2))
      }
    } catch {
      # The raw and deterministic slash/quote variants above remain mandatory.
    }
    try { [void]$sensitiveVariants.Add([Uri]::EscapeDataString($value)) } catch {}
    try { [void]$sensitiveVariants.Add([Net.WebUtility]::UrlEncode($value)) } catch {}
  }
  foreach ($value in @($sensitiveVariants | Sort-Object Length -Descending)) {
    $protected = [regex]::Replace(
      $protected,
      [regex]::Escape($value),
      '<redacted>',
      $caseInsensitive
    )
  }
  # The child environment is allowlisted, but tools can still echo a value read from a local
  # fixture or config. These conservatively redact common credential-shaped assignments and headers
  # before text reaches a log, a result object or manifest failureReason.
  $protected = [regex]::Replace(
    $protected,
    '(?im)(\b(?:authorization|proxy-authorization)\s*:\s*(?:bearer|basic)\s+)[^\s\r\n]+',
    '$1<redacted>'
  )
  $protected = [regex]::Replace(
    $protected,
    '(?i)([a-z][a-z0-9+.-]*://)[^/\s?#"''<> ,;]+@',
    '$1<redacted>@'
  )
  # Treat any assignment whose name contains a conventional credential segment as
  # sensitive. Redact the complete remainder of that line so scalars, numbers,
  # booleans, nulls, arrays and objects cannot create type-specific bypasses.
  $credentialNamePattern =
    '_?(?:[A-Za-z0-9]+[_-])*(?:api[_-]?key|secret[_-]?access[_-]?key|access[_-]?key(?:[_-]?id)?|access[_-]?token|auth[_-]?token|session[_-]?token|refresh[_-]?token|client[_-]?secret|private[_-]?key|signing[_-]?key|account[_-]?key|webhook[_-]?(?:secret|token)|connection[_-]?string|sas[_-]?token|token|secret|credential|password|passwd|passphrase|pwd|proxy)(?:[_-][A-Za-z0-9]+)*'
  $credentialAssignmentPrefixPattern =
    '(?<![A-Za-z0-9_])(?:["'']?)' + $credentialNamePattern +
    '(?![A-Za-z0-9_])(?:["'']?)[ \t]*[:=][ \t]*'
  # A credential-labelled multiline composite cannot be safely tokenized inside an
  # arbitrary mixed transcript. Drop the remaining transcript rather than retain a
  # nested value on a later line.
  $protected = [regex]::Replace(
    $protected,
    '(?ims)(' + $credentialAssignmentPrefixPattern + ')(?=[\[{]).*\z',
    '$1<redacted>'
  )
  $credentialAssignmentPattern =
    '(?im)(' + $credentialAssignmentPrefixPattern + ')(?<value>[^\r\n]*)'
  $redactCredentialAssignment = [Text.RegularExpressions.MatchEvaluator]{
    param([Text.RegularExpressions.Match]$match)
    $prefix = $match.Groups[1].Value
    if ($prefix -match '["'']\s*:\s*$') {
      # Keep only terminal JSON/YAML delimiters. This deliberately drops any later
      # same-line fields rather than risk retaining a value hidden in a composite.
      $suffixMatch = [regex]::Match($match.Groups['value'].Value, '\s*(?:,|[\]}]+)\s*$')
      $suffix = if ($suffixMatch.Success) { $suffixMatch.Value } else { '' }
      return $prefix + '"<redacted>"' + $suffix
    }
    return $prefix + '<redacted>'
  }
  $protected = [regex]::Replace(
    $protected,
    $credentialAssignmentPattern,
    $redactCredentialAssignment
  )
  $protected = [regex]::Replace(
    $protected,
    '(?<![A-Za-z0-9])(?:sk-[A-Za-z0-9_-]{16,}|gh[opusr]_[A-Za-z0-9]{16,}|glpat-[A-Za-z0-9_-]{16,}|hf_[A-Za-z0-9]{16,}|npm_[A-Za-z0-9_-]{16,}|xox[baprs]-[A-Za-z0-9-]{16,}|(?:AKIA|ASIA)[A-Z0-9]{16})(?![A-Za-z0-9])',
    '<redacted-token>'
  )
  return $protected
}

function Write-AcceptanceEvidenceLog {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][AllowEmptyString()][string]$Text
  )

  [byte[]]$bytes = [Text.UTF8Encoding]::new($false).GetBytes($Text)
  $stream = [IO.File]::Open(
    [IO.Path]::GetFullPath($Path),
    [IO.FileMode]::CreateNew,
    [IO.FileAccess]::Write,
    [IO.FileShare]::None
  )
  try {
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Flush($true)
  } finally {
    $stream.Dispose()
    if ($bytes.Length -gt 0) { [Array]::Clear($bytes, 0, $bytes.Length) }
  }
}

function New-AcceptanceChildEnvironment {
  param(
    [Parameter(Mandatory = $true)][string]$PrivateTempPath,
    [Parameter(Mandatory = $true)][string[]]$TrustedPathDirectories,
    [Parameter(Mandatory = $true)][hashtable]$BaseValues,
    [hashtable]$ExplicitLaneValues = @{}
  )

  $allowedLaneNames = [Collections.Generic.HashSet[string]]::new(
    [StringComparer]::OrdinalIgnoreCase
  )
  foreach ($name in @(
      'CODEHANGAR_REAL_DATA_REQUIRED',
      'CODEHANGAR_TEST_ANTIGRAVITY_WWS_DB',
      'CODE_HANGAR_TEST_SESSION_CWD',
      'CODEHANGAR_TEST_ACTIVE_PROJECT_PATH'
    )) { [void]$allowedLaneNames.Add($name) }
  foreach ($name in $ExplicitLaneValues.Keys) {
    if (-not $allowedLaneNames.Contains([string]$name)) {
      throw "The acceptance lane attempted to inject an unreviewed environment variable."
    }
  }

  $environment = [Collections.Generic.Dictionary[string,string]]::new(
    [StringComparer]::OrdinalIgnoreCase
  )
  foreach ($pair in $BaseValues.GetEnumerator()) {
    $environment[[string]$pair.Key] = [string]$pair.Value
  }
  $environment['TEMP'] = [IO.Path]::GetFullPath($PrivateTempPath)
  $environment['TMP'] = [IO.Path]::GetFullPath($PrivateTempPath)
  $environment['npm_config_cache'] = [IO.Path]::GetFullPath((Join-Path $PrivateTempPath 'npm-cache'))
  $environment['npm_config_userconfig'] = [IO.Path]::GetFullPath((Join-Path $PrivateTempPath 'npm-user.ini'))
  $environment['npm_config_globalconfig'] = [IO.Path]::GetFullPath((Join-Path $PrivateTempPath 'npm-global.ini'))

  $pathEntries = [Collections.Generic.List[string]]::new()
  $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
  foreach ($candidate in $TrustedPathDirectories) {
    $full = [IO.Path]::GetFullPath($candidate).TrimEnd([IO.Path]::DirectorySeparatorChar)
    Assert-FixedLocalPathChain -Path $full -Label 'An acceptance child PATH directory' -RequireExisting
    if (-not (Get-Item -LiteralPath $full -Force).PSIsContainer) {
      throw 'An acceptance child PATH entry is not a directory.'
    }
    if ($seen.Add($full)) { $pathEntries.Add($full) }
  }
  if ($pathEntries.Count -eq 0) { throw 'The acceptance child PATH allowlist is empty.' }
  $environment['PATH'] = $pathEntries -join [IO.Path]::PathSeparator
  foreach ($pair in $ExplicitLaneValues.GetEnumerator()) {
    $environment[[string]$pair.Key] = [string]$pair.Value
  }
  return $environment
}

function Invoke-AcceptanceBoundedProcess {
  param(
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][string]$FilePath,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$WorkingDirectory,
    [Parameter(Mandatory = $true)][string]$CaptureDirectory,
    [Parameter(Mandatory = $true)][ValidateRange(1, 21600000)][int]$TimeoutMilliseconds,
    [Parameter(Mandatory = $true)][ValidateRange(1, 67108864)][int]$MaximumStdoutBytes,
    [Parameter(Mandatory = $true)][ValidateRange(1, 67108864)][int]$MaximumStderrBytes,
    [Parameter(Mandatory = $true)][string[]]$TrustedPathDirectories,
    [Parameter(Mandatory = $true)][hashtable]$BaseEnvironment,
    [string]$NativeCompilerHelperPath,
    [hashtable]$ExplicitLaneEnvironment = @{},
    [string[]]$SensitiveValues = @()
  )

  $resolvedExecutable = [IO.Path]::GetFullPath($FilePath)
  $resolvedWorkingDirectory = [IO.Path]::GetFullPath($WorkingDirectory)
  $resolvedCaptureDirectory = [IO.Path]::GetFullPath($CaptureDirectory)
  Assert-FixedLocalPathChain -Path $resolvedExecutable -Label "$Name executable" -RequireExisting
  Assert-FixedLocalPathChain -Path $resolvedWorkingDirectory -Label "$Name working directory" -RequireExisting
  Assert-FixedLocalPathChain -Path $resolvedCaptureDirectory -Label "$Name capture directory" -RequireExisting

  $tempParent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\')
  Assert-FixedLocalPathChain -Path $tempParent -Label 'The acceptance private-temp parent' -RequireExisting
  # A short random ID: the Baseline child snapshots the source under this directory, and the
  # vendored OpenSSL build (Perl @INC) and MSVC/MASM outputs inside that tree must stay under
  # MAX_PATH. A fresh directory is required, never an existing one.
  $privateTemp = Join-Path $tempParent ('ch-ac-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
  if (Test-Path -LiteralPath $privateTemp) { throw 'The acceptance private-temp directory already exists.' }
  [void][IO.Directory]::CreateDirectory($privateTemp)
  Assert-FixedLocalPathChain -Path $privateTemp -Label 'The acceptance private-temp directory' -RequireExisting
  if (((Get-Item -LiteralPath $privateTemp -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
    throw 'The acceptance private-temp directory must not be a reparse point.'
  }
  [void][IO.Directory]::CreateDirectory((Join-Path $privateTemp 'npm-cache'))
  [IO.File]::WriteAllBytes((Join-Path $privateTemp 'npm-user.ini'), [byte[]]::new(0))
  [IO.File]::WriteAllBytes((Join-Path $privateTemp 'npm-global.ini'), [byte[]]::new(0))

  $nativeResult = $null
  try {
    if (-not [string]::IsNullOrWhiteSpace($NativeCompilerHelperPath)) {
      if (-not $BaseEnvironment.ContainsKey('VCToolsInstallDir') -or
          -not [IO.Path]::IsPathFullyQualified($NativeCompilerHelperPath)) {
        throw 'Native compiler helper cleanup requires the selected native build profile.'
      }
      $selectedHelper = [IO.Path]::GetFullPath((Join-Path $BaseEnvironment['VCToolsInstallDir'] 'bin\Hostx64\x64\vctip.exe'))
      if (-not [IO.Path]::GetFullPath($NativeCompilerHelperPath).Equals($selectedHelper, [StringComparison]::OrdinalIgnoreCase) -or
          (Test-CodeHangarPathInside -Parent $resolvedWorkingDirectory -Child $selectedHelper)) {
        throw 'Native compiler helper cleanup is restricted to the exact selected MSVC vctip.exe outside the worktree.'
      }
      Assert-FixedLocalPathChain -Path $selectedHelper -Label 'The selected native compiler telemetry helper' -RequireExisting
      $NativeCompilerHelperPath = $selectedHelper
    }
    $childEnvironment = New-AcceptanceChildEnvironment `
      -PrivateTempPath $privateTemp `
      -TrustedPathDirectories $TrustedPathDirectories `
      -BaseValues $BaseEnvironment `
      -ExplicitLaneValues $ExplicitLaneEnvironment
    Initialize-AcceptanceNativeProcessBoundary
    $nativeResult = [CodeHangarAcceptanceNativeBoundary]::Run(
      $resolvedExecutable,
      [string[]]$Arguments,
      $resolvedWorkingDirectory,
      $childEnvironment,
      $TimeoutMilliseconds,
      $MaximumStdoutBytes,
      $MaximumStderrBytes,
      $NativeCompilerHelperPath
    )
    if ($null -eq $nativeResult -or
        -not [string]::IsNullOrWhiteSpace([string]$nativeResult.FailureCode) -or
        $nativeResult.ActiveProcessesAtCompletion -ne 0) {
      $code = if ($null -eq $nativeResult -or [string]::IsNullOrWhiteSpace([string]$nativeResult.FailureCode)) {
        'active-processes-remained'
      } else {
        [string]$nativeResult.FailureCode
      }
      if ($code -cnotmatch '^[a-z0-9-]{1,64}$') { $code = 'boundary-rejected' }
      throw "Acceptance process boundary rejected '$Name' ($code)."
    }
    [byte[]]$stdoutBytes = $nativeResult.StdoutBytes
    [byte[]]$stderrBytes = $nativeResult.StderrBytes
    try {
      $stdout = ConvertFrom-AcceptanceStrictUtf8Bytes -Bytes $stdoutBytes -Label "$Name stdout capture"
      $stderr = ConvertFrom-AcceptanceStrictUtf8Bytes -Bytes $stderrBytes -Label "$Name stderr capture"
      return [pscustomobject]@{
        ExitCode = [int]$nativeResult.ExitCode
        Stdout = Protect-AcceptanceEvidenceText -Text $stdout -SensitiveValues $SensitiveValues
        Stderr = Protect-AcceptanceEvidenceText -Text $stderr -SensitiveValues $SensitiveValues
        ElapsedMilliseconds = [long]$nativeResult.ElapsedMilliseconds
        ActiveProcessesAtCompletion = [uint32]$nativeResult.ActiveProcessesAtCompletion
      }
    } finally {
      if ($stdoutBytes.Length -gt 0) { [Array]::Clear($stdoutBytes, 0, $stdoutBytes.Length) }
      if ($stderrBytes.Length -gt 0) { [Array]::Clear($stderrBytes, 0, $stderrBytes.Length) }
    }
  } finally {
    if (Test-Path -LiteralPath $privateTemp) {
      $tempItem = Get-Item -LiteralPath $privateTemp -Force
      if (-not $tempItem.PSIsContainer -or
          (($tempItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) -or
          -not ([IO.Path]::GetDirectoryName($privateTemp)).Equals($tempParent, [StringComparison]::OrdinalIgnoreCase) -or
          -not ([IO.Path]::GetFileName($privateTemp)).StartsWith('ch-ac-', [StringComparison]::Ordinal)) {
        throw 'Acceptance private-temp cleanup refused an unexpected path.'
      }
      # Do not let a child-created junction or symlink turn recursive cleanup into a traversal
      # outside the private directory. Walk plain directories only, then remove the verified tree.
      $pendingDirectories = [Collections.Generic.Stack[string]]::new()
      $pendingDirectories.Push($privateTemp)
      while ($pendingDirectories.Count -gt 0) {
        $pendingDirectory = $pendingDirectories.Pop()
        foreach ($entry in @(Get-ChildItem -LiteralPath $pendingDirectory -Force -ErrorAction Stop)) {
          if (($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw 'Acceptance private-temp cleanup refused a child-created reparse point.'
          }
          if ($entry.PSIsContainer) {
            $pendingDirectories.Push([IO.Path]::GetFullPath($entry.FullName))
          }
        }
      }
      Remove-Item -LiteralPath $privateTemp -Recurse -Force -ErrorAction Stop
    }
  }
}

function Get-AcceptanceNativeBuildSelection {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$PwshPath,
    [Parameter(Mandatory = $true)]$Toolchain
  )

  $systemRoot = [IO.Path]::GetFullPath([Environment]::GetEnvironmentVariable('SystemRoot', 'Process'))
  $programFilesX86 = [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFilesX86)
  $vswhere = Assert-RegularReleaseFile `
    -Path (Join-Path $programFilesX86 'Microsoft Visual Studio\Installer\vswhere.exe') `
    -Label 'The acceptance Visual Studio instance resolver'
  $bootstrapPaths = @(
    [IO.Path]::GetDirectoryName($vswhere)
    [IO.Path]::GetDirectoryName([string]$Toolchain.Cargo)
    [IO.Path]::GetDirectoryName([string]$Toolchain.Node)
    [IO.Path]::GetDirectoryName([string]$Toolchain.Git)
    [IO.Path]::GetDirectoryName($PwshPath)
    (Join-Path $systemRoot 'System32')
    $systemRoot
  )
  $bootstrapEnvironment = @{
    SystemRoot = $systemRoot
    WINDIR = $systemRoot
    SystemDrive = [IO.Path]::GetPathRoot($systemRoot).TrimEnd('\')
    COMSPEC = [IO.Path]::GetFullPath((Join-Path $systemRoot 'System32\cmd.exe'))
    PATHEXT = '.COM;.EXE;.BAT;.CMD'
    ProgramData = [Environment]::GetFolderPath([Environment+SpecialFolder]::CommonApplicationData)
    ProgramFiles = [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFiles)
    'ProgramFiles(x86)' = $programFilesX86
    NO_COLOR = '1'
  }
  $vswhereResult = Invoke-AcceptanceBoundedProcess `
    -Name 'Visual Studio instance selection' `
    -FilePath $vswhere `
    -Arguments @(
      '-latest','-products','*','-requires',
      'Microsoft.VisualStudio.Component.VC.Tools.x86.x64',
      '-property','installationPath'
    ) `
    -WorkingDirectory ([IO.Path]::GetDirectoryName($vswhere)) `
    -CaptureDirectory $RepoRoot `
    -TimeoutMilliseconds 30000 `
    -MaximumStdoutBytes 16384 `
    -MaximumStderrBytes 16384 `
    -TrustedPathDirectories $bootstrapPaths `
    -BaseEnvironment $bootstrapEnvironment
  if ($vswhereResult.ExitCode -ne 0 -or -not [string]::IsNullOrWhiteSpace($vswhereResult.Stderr)) {
    throw 'The acceptance Visual Studio instance resolver failed.'
  }
  $installationLines = @(
    $vswhereResult.Stdout -split '\r?\n' |
      ForEach-Object { ([string]$_).Trim() } |
      Where-Object { -not [string]::IsNullOrWhiteSpace($_) }
  )
  if ($installationLines.Count -ne 1) {
    throw 'Acceptance requires exactly one latest Visual C++ Build Tools installation.'
  }
  $vsRoot = [IO.Path]::GetFullPath($installationLines[0]).TrimEnd([IO.Path]::DirectorySeparatorChar)
  [void](Assert-FixedLocalPathChain -Path $vsRoot -Label 'The acceptance Visual Studio root' -RequireExisting)
  $vcVersionPath = Join-Path $vsRoot 'VC\Auxiliary\Build\Microsoft.VCToolsVersion.default.txt'
  $vcVersion = ([IO.File]::ReadAllText(
      (Assert-RegularReleaseFile -Path $vcVersionPath -Label 'The acceptance MSVC version marker')
    )).Trim()
  if ($vcVersion -cnotmatch '^[0-9]+\.[0-9]+\.[0-9]+$') {
    throw 'The acceptance MSVC version marker is invalid.'
  }
  $vcToolsRoot = [IO.Path]::GetFullPath((Join-Path $vsRoot "VC\Tools\MSVC\$vcVersion")).TrimEnd('\')
  $vcBin = Join-Path $vcToolsRoot 'bin\Hostx64\x64'
  $vcInclude = Join-Path $vcToolsRoot 'include'
  $vcLib = Join-Path $vcToolsRoot 'lib\x64'

  $sdkRegistry = Get-ItemProperty `
    -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows Kits\Installed Roots' `
    -ErrorAction Stop
  $sdkRoot = [IO.Path]::GetFullPath([string]$sdkRegistry.KitsRoot10).TrimEnd('\')
  [void](Assert-FixedLocalPathChain -Path $sdkRoot -Label 'The acceptance Windows SDK root' -RequireExisting)
  $sdkVersions = [Collections.Generic.List[version]]::new()
  foreach ($directory in @(Get-ChildItem -LiteralPath (Join-Path $sdkRoot 'Lib') -Directory -Force)) {
    $parsed = $null
    if ([version]::TryParse($directory.Name, [ref]$parsed)) { $sdkVersions.Add($parsed) }
  }
  $sdkVersion = $null
  foreach ($candidate in @($sdkVersions | Sort-Object -Descending)) {
    $candidateText = $candidate.ToString()
    $required = @(
      (Join-Path $sdkRoot "bin\$candidateText\x64"),
      (Join-Path $sdkRoot "Include\$candidateText\ucrt"),
      (Join-Path $sdkRoot "Include\$candidateText\shared"),
      (Join-Path $sdkRoot "Include\$candidateText\um"),
      (Join-Path $sdkRoot "Lib\$candidateText\ucrt\x64"),
      (Join-Path $sdkRoot "Lib\$candidateText\um\x64")
    )
    if (@($required | Where-Object { -not (Test-Path -LiteralPath $_ -PathType Container) }).Count -eq 0) {
      $sdkVersion = $candidateText
      break
    }
  }
  if ([string]::IsNullOrWhiteSpace($sdkVersion)) {
    throw 'Acceptance could not select one complete x64 Windows SDK.'
  }
  $sdkBin = Join-Path $sdkRoot "bin\$sdkVersion\x64"
  $sdkIncludeRoots = [Collections.Generic.List[string]]::new()
  foreach ($name in @('ucrt','shared','um','winrt','cppwinrt')) {
    $candidate = Join-Path $sdkRoot "Include\$sdkVersion\$name"
    if (Test-Path -LiteralPath $candidate -PathType Container) { $sdkIncludeRoots.Add($candidate) }
  }
  $sdkLibRoots = @(
    (Join-Path $sdkRoot "Lib\$sdkVersion\ucrt\x64"),
    (Join-Path $sdkRoot "Lib\$sdkVersion\um\x64")
  )
  foreach ($path in @($vcBin,$vcInclude,$vcLib,$sdkBin) + @($sdkIncludeRoots) + @($sdkLibRoots)) {
    [void](Assert-FixedLocalPathChain -Path $path -Label 'An acceptance native build root' -RequireExisting)
  }
  $tools = [ordered]@{
    Compiler = Assert-RegularReleaseFile -Path (Join-Path $vcBin 'cl.exe') -Label 'The acceptance MSVC compiler'
    Linker = Assert-RegularReleaseFile -Path (Join-Path $vcBin 'link.exe') -Label 'The acceptance MSVC linker'
    Librarian = Assert-RegularReleaseFile -Path (Join-Path $vcBin 'lib.exe') -Label 'The acceptance MSVC librarian'
    ResourceCompiler = Assert-RegularReleaseFile -Path (Join-Path $sdkBin 'rc.exe') -Label 'The acceptance SDK resource compiler'
    ManifestTool = Assert-RegularReleaseFile -Path (Join-Path $sdkBin 'mt.exe') -Label 'The acceptance SDK manifest tool'
  }
  return [pscustomobject]@{
    VsRoot = $vsRoot
    VcToolsRoot = $vcToolsRoot
    VcBin = $vcBin
    VcInclude = $vcInclude
    VcLib = $vcLib
    SdkRoot = $sdkRoot
    SdkVersion = $sdkVersion
    SdkBin = $sdkBin
    SdkIncludeRoots = @($sdkIncludeRoots)
    SdkLibRoots = @($sdkLibRoots)
    Tools = [pscustomobject]$tools
  }
}

function Assert-AcceptanceBaselineQaEvidence {
  param(
    [Parameter(Mandatory = $true)][string]$RunOutput,
    [Parameter(Mandatory = $true)][string]$EvidenceDirectory,
    [Parameter(Mandatory = $true)][string]$ExpectedSourceHead,
    [Parameter(Mandatory = $true)][string]$ExpectedSourceTree,
    [Parameter(Mandatory = $true)][string]$ExpectedSourceBranch,
    [Parameter(Mandatory = $true)][string]$ExpectedWebView2Sha256
  )

  if ($ExpectedSourceHead -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
      $ExpectedSourceTree -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
      [string]::IsNullOrWhiteSpace($ExpectedSourceBranch) -or
      $ExpectedSourceBranch.Length -gt 256 -or $ExpectedSourceBranch -match '[\x00-\x1f\x7f]' -or
      $ExpectedWebView2Sha256 -cnotmatch '^[0-9a-f]{64}$') {
    throw 'The Baseline QA expectation contains an invalid source, branch or WebView2 binding.'
  }

  $resolvedEvidenceDirectory = [IO.Path]::GetFullPath($EvidenceDirectory)
  Assert-FixedLocalPathChain `
    -Path $resolvedEvidenceDirectory `
    -Label 'The Baseline QA final evidence directory' `
    -RequireExisting
  if ([string]::IsNullOrWhiteSpace($RunOutput) -or $RunOutput.Length -gt 1048576 -or
      $RunOutput.IndexOf([char]0) -ge 0) {
    throw 'The Baseline QA run result must be one bounded, non-empty JSON document.'
  }
  $runDocument = $null
  try {
    $runDocument = [Text.Json.JsonDocument]::Parse($RunOutput)
    $runRoot = $runDocument.RootElement
    $runLabel = 'The Baseline QA final run result'
    Assert-AcceptanceUniqueJsonProperties -Element $runRoot -Label $runLabel
    Assert-AcceptanceJsonPropertySet -Element $runRoot -Expected @(
      'schema', 'evidenceDirectory', 'receipt', 'receiptSha256', 'sourceHead', 'sourceTree',
      'sourceBranch', 'trackedFileCount', 'trackedFilesSha256'
    ) -Label $runLabel
    $runEvidenceDirectory = $runRoot.GetProperty('evidenceDirectory')
    $runReceipt = $runRoot.GetProperty('receipt')
    $runReceiptSha256 = $runRoot.GetProperty('receiptSha256')
    $runSourceHead = $runRoot.GetProperty('sourceHead')
    $runSourceTree = $runRoot.GetProperty('sourceTree')
    $runSourceBranch = $runRoot.GetProperty('sourceBranch')
    $runTrackedFilesSha256 = $runRoot.GetProperty('trackedFilesSha256')
    [long]$runTrackedFileCount = 0
    if ($runRoot.GetProperty('schema').ValueKind -ne [Text.Json.JsonValueKind]::String -or
        $runRoot.GetProperty('schema').GetString() -cne 'codehangar/qa-validation-run/2' -or
        $runEvidenceDirectory.ValueKind -ne [Text.Json.JsonValueKind]::String -or
        $runEvidenceDirectory.GetString() -cne $resolvedEvidenceDirectory -or
        $runReceipt.ValueKind -ne [Text.Json.JsonValueKind]::String -or
        $runReceipt.GetString() -cne (Join-Path $resolvedEvidenceDirectory 'validation-receipt.json') -or
        $runReceiptSha256.ValueKind -ne [Text.Json.JsonValueKind]::String -or
        $runReceiptSha256.GetString() -cnotmatch '^[0-9a-f]{64}$' -or
        $runSourceHead.ValueKind -ne [Text.Json.JsonValueKind]::String -or
        $runSourceHead.GetString() -cne $ExpectedSourceHead -or
        $runSourceTree.ValueKind -ne [Text.Json.JsonValueKind]::String -or
        $runSourceTree.GetString() -cne $ExpectedSourceTree -or
        $runSourceBranch.ValueKind -ne [Text.Json.JsonValueKind]::String -or
        $runSourceBranch.GetString() -cne $ExpectedSourceBranch -or
        $runTrackedFilesSha256.ValueKind -ne [Text.Json.JsonValueKind]::String -or
        $runTrackedFilesSha256.GetString() -cnotmatch '^[0-9a-f]{64}$' -or
        -not $runRoot.GetProperty('trackedFileCount').TryGetInt64([ref]$runTrackedFileCount) -or
        $runTrackedFileCount -le 0) {
      throw "$runLabel does not bind the final receipt to the expected exact source."
    }

    $directoryItem = Get-Item -LiteralPath $resolvedEvidenceDirectory -Force -ErrorAction Stop
    if (-not $directoryItem.PSIsContainer -or
        (($directoryItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0)) {
      throw 'The Baseline QA evidence directory must be one final plain directory.'
    }

    $expectedFiles = @(
      'cargo-audit.json'
      'connector-build.log'
      'local-ci.log'
      'npm-audit.json'
      'validation-receipt.json'
    )
    $children = @(Get-ChildItem -LiteralPath $resolvedEvidenceDirectory -Force -ErrorAction Stop)
    if (@($children | Where-Object {
          $_.PSIsContainer -or (($_.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0)
        }).Count -ne 0) {
      throw 'The Baseline QA evidence directory contains a directory or reparse entry.'
    }
    [string[]]$actualFiles = @($children | ForEach-Object { $_.Name })
    [string[]]$wantedFiles = @($expectedFiles)
    [Array]::Sort($actualFiles, [StringComparer]::Ordinal)
    [Array]::Sort($wantedFiles, [StringComparer]::Ordinal)
    if (($actualFiles -join "`n") -cne ($wantedFiles -join "`n")) {
      throw 'The Baseline QA evidence directory must contain exactly four final evidence files and the final receipt.'
    }

    $receiptPath = Join-Path $resolvedEvidenceDirectory 'validation-receipt.json'
    $receiptEvidence = Get-AcceptanceLockedFileEvidence `
      -Path $receiptPath -Label 'The Baseline QA validation receipt' -MaximumBytes 1048576 -IncludeBytes
    $receiptText = ConvertFrom-AcceptanceStrictUtf8Bytes `
      -Bytes $receiptEvidence.Bytes -Label 'The Baseline QA validation receipt'
    $receiptDocument = $null
    try {
      $receiptDocument = [Text.Json.JsonDocument]::Parse($receiptText)
      $root = $receiptDocument.RootElement
      $label = 'The Baseline QA validation receipt'
      Assert-AcceptanceUniqueJsonProperties -Element $root -Label $label
      Assert-AcceptanceJsonPropertySet -Element $root `
        -Expected @('schema', 'sourceHead', 'sourceTree', 'companion_bindings', 'results', 'evidence') `
        -Label $label

      $schema = $root.GetProperty('schema')
      $sourceHead = $root.GetProperty('sourceHead')
      $sourceTree = $root.GetProperty('sourceTree')
      if ($schema.ValueKind -ne [Text.Json.JsonValueKind]::String -or
          $schema.GetString() -cne 'codehangar/qa-validation-receipt/3' -or
          $sourceHead.ValueKind -ne [Text.Json.JsonValueKind]::String -or
          $sourceHead.GetString() -cne $ExpectedSourceHead -or
          $sourceTree.ValueKind -ne [Text.Json.JsonValueKind]::String -or
          $sourceTree.GetString() -cne $ExpectedSourceTree) {
        throw "$label does not bind schema /3 to the expected source commit and tree."
      }
      if ($receiptEvidence.Sha256 -cne $runReceiptSha256.GetString()) {
        throw "$label hash does not match the canonical runner's final run result."
      }

      $names = @('localCi', 'connectorBuild', 'npmAuditVulnerabilities', 'cargoAuditVulnerabilities')
      $results = $root.GetProperty('results')
      $evidence = $root.GetProperty('evidence')
      $bindings = $root.GetProperty('companion_bindings')
      Assert-AcceptanceJsonPropertySet -Element $results -Expected $names -Label "$label results"
      Assert-AcceptanceJsonPropertySet -Element $evidence -Expected $names -Label "$label evidence"
      Assert-AcceptanceJsonPropertySet -Element $bindings -Expected @(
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
      ) -Label "$label companion_bindings"

      $bindingHead = $bindings.GetProperty('sourceHead')
      $bindingTree = $bindings.GetProperty('sourceTree')
      $bindingBranch = $bindings.GetProperty('sourceBranch')
      if ($bindingHead.ValueKind -ne [Text.Json.JsonValueKind]::String -or
          $bindingHead.GetString() -cne $ExpectedSourceHead -or
          $bindingTree.ValueKind -ne [Text.Json.JsonValueKind]::String -or
          $bindingTree.GetString() -cne $ExpectedSourceTree -or
          $bindingBranch.ValueKind -ne [Text.Json.JsonValueKind]::String -or
          $bindingBranch.GetString() -cne $ExpectedSourceBranch) {
        throw "$label companion bindings do not identify the expected source commit, tree and branch."
      }

      foreach ($hashName in @(
          'trackedFilesSha256', 'sourceCommitBlobInventorySha256', 'packageLockSha256',
          'cargoLockSha256', 'toolchainContractSha256', 'pwshSha256', 'npmCliSha256',
          'cargoAuditExecutableSha256', 'runtimeClosureSha256', 'npmRuntimeClosureSha256',
          'buildInputContractSha256', 'dependencyTreeSha256',
          'cargoAdvisoryDbTrackedFilesSha256', 'cargoAdvisoryDbCommitBlobInventorySha256',
          'webView2InstallerSha256'
        )) {
        $hash = $bindings.GetProperty($hashName)
        if ($hash.ValueKind -ne [Text.Json.JsonValueKind]::String -or
            $hash.GetString() -cnotmatch '^[0-9a-f]{64}$') {
          throw "$label companion_bindings.$hashName is not one exact SHA-256 value."
        }
      }
      if ($bindings.GetProperty('webView2InstallerSha256').GetString() -cne $ExpectedWebView2Sha256) {
        throw "$label does not bind the exact trusted WebView2 installer."
      }
      foreach ($gitName in @('cargoAdvisoryDbHead', 'cargoAdvisoryDbTree')) {
        $gitValue = $bindings.GetProperty($gitName)
        if ($gitValue.ValueKind -ne [Text.Json.JsonValueKind]::String -or
            $gitValue.GetString() -cnotmatch '^[0-9a-f]{40}$') {
          throw "$label companion_bindings.$gitName is not one exact Git object ID."
        }
      }
      $toolTrustBoundary = $bindings.GetProperty('toolTrustBoundary')
      $networkEnforcement = $bindings.GetProperty('networkEnforcement')
      $reportedAdvisoryCommit = $bindings.GetProperty('cargoAuditReportedDbCommit')
      $expectedObjectFormat = if ($ExpectedSourceHead.Length -eq 40) { 'sha1' } else { 'sha256' }
      if ($bindings.GetProperty('sourceGitObjectFormat').GetString() -cne $expectedObjectFormat -or
          $bindings.GetProperty('cargoAdvisoryDbGitObjectFormat').GetString() -cne 'sha1' -or
          $bindings.GetProperty('sourceSnapshotMode').GetString() -cne 'exact-commit-blob-verified-detached-worktree' -or
          $bindings.GetProperty('cargoAdvisoryDbSnapshotMode').GetString() -cne 'exact-commit-blob-verified-detached-worktree' -or
          $bindings.GetProperty('sourceWorktreeRemovedBeforeReceiptPublication').ValueKind -ne [Text.Json.JsonValueKind]::True -or
          $bindings.GetProperty('cargoAdvisoryDbWorktreeRemovedBeforeReceiptPublication').ValueKind -ne [Text.Json.JsonValueKind]::True -or
          $bindings.GetProperty('readLocksHeldThroughout').ValueKind -ne [Text.Json.JsonValueKind]::True -or
          $bindings.GetProperty('cargoAdvisoryDbReadLocksHeldThroughout').ValueKind -ne [Text.Json.JsonValueKind]::True -or
          $bindings.GetProperty('toolCustodyHeldThroughReceiptPublication').ValueKind -ne [Text.Json.JsonValueKind]::True -or
          $bindings.GetProperty('npmAuditNetworkMode').GetString() -cne 'package-manager-offline-only' -or
          $bindings.GetProperty('cargoAuditNetworkMode').GetString() -cne 'package-manager-offline-only' -or
          $toolTrustBoundary.ValueKind -ne [Text.Json.JsonValueKind]::String -or
          $toolTrustBoundary.GetString() -cne 'hash-bound local tools and runtime closures; authorship not authenticated' -or
          $networkEnforcement.ValueKind -ne [Text.Json.JsonValueKind]::String -or
          $networkEnforcement.GetString() -cne 'package-manager-offline-only; OS egress not proven' -or
          ($reportedAdvisoryCommit.ValueKind -ne [Text.Json.JsonValueKind]::Null -and
           ($reportedAdvisoryCommit.ValueKind -ne [Text.Json.JsonValueKind]::String -or
            $reportedAdvisoryCommit.GetString() -cne $bindings.GetProperty('cargoAdvisoryDbHead').GetString()))) {
        throw "$label does not prove the final exact-commit custody contract."
      }

      [long]$trackedFileCount = 0
      [long]$readLockCount = 0
      [long]$advisoryTrackedFileCount = 0
      [long]$advisoryReadLockCount = 0
      if (-not $bindings.GetProperty('trackedFileCount').TryGetInt64([ref]$trackedFileCount) -or
          -not $bindings.GetProperty('readLockCount').TryGetInt64([ref]$readLockCount) -or
          $trackedFileCount -le 0 -or $readLockCount -ne $trackedFileCount -or
          -not $bindings.GetProperty('cargoAdvisoryDbTrackedFileCount').TryGetInt64([ref]$advisoryTrackedFileCount) -or
          -not $bindings.GetProperty('cargoAdvisoryDbReadLockCount').TryGetInt64([ref]$advisoryReadLockCount) -or
          $advisoryTrackedFileCount -le 0 -or $advisoryReadLockCount -ne $advisoryTrackedFileCount) {
        throw "$label does not prove complete positive source and advisory read-lock counts."
      }
      if ($trackedFileCount -ne $runTrackedFileCount -or
          $bindings.GetProperty('trackedFilesSha256').GetString() -cne $runTrackedFilesSha256.GetString()) {
        throw "$label source inventory does not match the canonical runner's final run result."
      }

      $buildInputNames = @(
        'schema', 'cargo_home_mode', 'cargo_config_state', 'target_mode',
        'runtime_closure_file_count', 'runtime_closure_sha256',
        'npm_runtime_file_count', 'npm_runtime_sha256',
        'source_cargo_home_path_sha256',
        'cargo_cache_file_count', 'cargo_cache_sha256',
        'cargo_index_file_count', 'cargo_index_sha256',
        'cargo_source_file_count', 'cargo_source_sha256',
        'dependency_file_count', 'dependency_sha256', 'npm_config_sha256',
        'rust_sysroot_path_sha256', 'rust_sysroot_file_count', 'rust_sysroot_sha256',
        'msvc_root_path_sha256', 'msvc_file_count', 'msvc_sha256',
        'windows_sdk_root_path_sha256', 'windows_sdk_version',
        'windows_sdk_file_count', 'windows_sdk_sha256',
        'nsis_file_count', 'nsis_sha256', 'compiler_sha256', 'linker_sha256',
        'librarian_sha256', 'resource_compiler_sha256', 'manifest_tool_sha256',
        'environment_sha256', 'contract_sha256'
      )
      $buildInputs = $bindings.GetProperty('buildInputs')
      Assert-AcceptanceJsonPropertySet `
        -Element $buildInputs -Expected $buildInputNames -Label "$label companion_bindings.buildInputs"
      if ($buildInputs.GetProperty('schema').ValueKind -ne [Text.Json.JsonValueKind]::String -or
          $buildInputs.GetProperty('schema').GetString() -cne 'codehangar/release-build-inputs/3' -or
          $buildInputs.GetProperty('cargo_home_mode').GetString() -cne 'isolated-lockfile-materialized' -or
          $buildInputs.GetProperty('cargo_config_state').GetString() -cne 'absent-continuously-watched' -or
          $buildInputs.GetProperty('target_mode').GetString() -cne 'fresh-random-source-snapshot' -or
          $buildInputs.GetProperty('windows_sdk_version').GetString() -cnotmatch '^[0-9]+(?:\.[0-9]+){2,3}$') {
        throw "$label companion_bindings.buildInputs has unsupported /3 semantics."
      }

      $buildInputCounts = @{}
      foreach ($countName in @(
          'runtime_closure_file_count', 'npm_runtime_file_count',
          'cargo_cache_file_count', 'cargo_index_file_count', 'cargo_source_file_count',
          'dependency_file_count', 'rust_sysroot_file_count', 'msvc_file_count',
          'windows_sdk_file_count', 'nsis_file_count'
        )) {
        [long]$countValue = 0
        $countElement = $buildInputs.GetProperty($countName)
        if ($countElement.ValueKind -ne [Text.Json.JsonValueKind]::Number -or
            -not $countElement.TryGetInt64([ref]$countValue) -or $countValue -le 0) {
          throw "$label companion_bindings.buildInputs.$countName must be one positive integer."
        }
        $buildInputCounts[$countName] = $countValue
      }
      foreach ($hashName in @($buildInputNames | Where-Object { $_ -like '*sha256' })) {
        $hashElement = $buildInputs.GetProperty($hashName)
        if ($hashElement.ValueKind -ne [Text.Json.JsonValueKind]::String -or
            $hashElement.GetString() -cnotmatch '^[0-9a-f]{64}$') {
          throw "$label companion_bindings.buildInputs.$hashName must be one exact SHA-256 value."
        }
      }

      [long]$runtimeClosureFileCount = 0
      [long]$npmRuntimeFileCount = 0
      [long]$dependencyFileCount = 0
      if (-not $bindings.GetProperty('runtimeClosureFileCount').TryGetInt64([ref]$runtimeClosureFileCount) -or
          -not $bindings.GetProperty('npmRuntimeFileCount').TryGetInt64([ref]$npmRuntimeFileCount) -or
          -not $bindings.GetProperty('dependencyFileCount').TryGetInt64([ref]$dependencyFileCount) -or
          $runtimeClosureFileCount -le 0 -or $npmRuntimeFileCount -le 0 -or $dependencyFileCount -le 0 -or
          $buildInputCounts.runtime_closure_file_count -ne $runtimeClosureFileCount -or
          $buildInputs.GetProperty('runtime_closure_sha256').GetString() -cne $bindings.GetProperty('runtimeClosureSha256').GetString() -or
          $buildInputCounts.npm_runtime_file_count -ne $npmRuntimeFileCount -or
          $buildInputs.GetProperty('npm_runtime_sha256').GetString() -cne $bindings.GetProperty('npmRuntimeClosureSha256').GetString() -or
          $buildInputCounts.dependency_file_count -ne $dependencyFileCount -or
          $buildInputs.GetProperty('dependency_sha256').GetString() -cne $bindings.GetProperty('dependencyTreeSha256').GetString() -or
          $buildInputs.GetProperty('contract_sha256').GetString() -cne $bindings.GetProperty('buildInputContractSha256').GetString()) {
        throw "$label build-input /3 runtime, npm, dependency or contract relation is inconsistent."
      }

      $contractParts = @($buildInputNames | Where-Object { $_ -cne 'contract_sha256' } | ForEach-Object {
        '"' + $_ + '":' + $buildInputs.GetProperty($_).GetRawText()
      })
      $calculatedBuildInputContract = Get-AcceptanceUtf8Sha256 `
        -Text ('{' + ($contractParts -join ',') + '}')
      if ($calculatedBuildInputContract -cne $buildInputs.GetProperty('contract_sha256').GetString()) {
        throw "$label companion_bindings.buildInputs contract hash is invalid."
      }

      if ($results.GetProperty('localCi').GetString() -cne 'passed' -or
          $results.GetProperty('connectorBuild').GetString() -cne 'passed') {
        throw "$label contains a partial or pending QA result."
      }
      [long]$npmVulnerabilities = -1
      [long]$cargoVulnerabilities = -1
      if (-not $results.GetProperty('npmAuditVulnerabilities').TryGetInt64([ref]$npmVulnerabilities) -or
          -not $results.GetProperty('cargoAuditVulnerabilities').TryGetInt64([ref]$cargoVulnerabilities) -or
          $npmVulnerabilities -ne 0 -or $cargoVulnerabilities -ne 0) {
        throw "$label does not prove zero package-manager audit vulnerabilities."
      }

      $evidencePaths = [ordered]@{
        localCi = 'local-ci.log'
        connectorBuild = 'connector-build.log'
        npmAuditVulnerabilities = 'npm-audit.json'
        cargoAuditVulnerabilities = 'cargo-audit.json'
      }
      $boundEvidence = $bindings.GetProperty('evidence')
      Assert-AcceptanceJsonPropertySet -Element $boundEvidence -Expected $names -Label "$label companion_bindings.evidence"
      foreach ($name in $names) {
        $record = $evidence.GetProperty($name)
        $boundRecord = $boundEvidence.GetProperty($name)
        Assert-AcceptanceJsonPropertySet -Element $record -Expected @('path', 'sha256') -Label "$label evidence.$name"
        Assert-AcceptanceJsonPropertySet -Element $boundRecord -Expected @('bytes', 'sha256') -Label "$label companion_bindings.evidence.$name"
        if ($record.GetProperty('path').GetString() -cne [string]$evidencePaths[$name]) {
          throw "$label evidence.$name has an unexpected path."
        }
        $recordSha = $record.GetProperty('sha256').GetString()
        $boundSha = $boundRecord.GetProperty('sha256').GetString()
        [long]$boundBytes = 0
        if ($recordSha -cnotmatch '^[0-9a-f]{64}$' -or $boundSha -cne $recordSha -or
            -not $boundRecord.GetProperty('bytes').TryGetInt64([ref]$boundBytes) -or $boundBytes -le 0) {
          throw "$label evidence.$name does not contain one complete hash and byte binding."
        }
        $fileEvidence = Get-AcceptanceLockedFileEvidence `
          -Path (Join-Path $resolvedEvidenceDirectory ([string]$evidencePaths[$name])) `
          -Label "$label evidence.$name" -MaximumBytes 67108864
        if ($fileEvidence.Sha256 -cne $recordSha -or $fileEvidence.Length -ne $boundBytes) {
          throw "$label evidence.$name does not match the final evidence file."
        }
      }

      return [pscustomobject]@{
        schema = 'codehangar/acceptance-baseline-proof/1'
        runSchema = $runRoot.GetProperty('schema').GetString()
        receiptSchema = $schema.GetString()
        receiptSha256 = $receiptEvidence.Sha256
        sourceHead = $sourceHead.GetString()
        sourceTree = $sourceTree.GetString()
        sourceBranch = $bindingBranch.GetString()
        trackedFileCount = $trackedFileCount
        trackedFilesSha256 = $bindings.GetProperty('trackedFilesSha256').GetString()
        evidenceDirectory = $resolvedEvidenceDirectory
        receipt = $receiptPath
      }
    } finally {
      if ($null -ne $receiptDocument) { $receiptDocument.Dispose() }
      if ($null -ne $receiptEvidence.Bytes) {
        [Array]::Clear($receiptEvidence.Bytes, 0, $receiptEvidence.Bytes.Length)
      }
    }
  } finally {
    if ($null -ne $runDocument) { $runDocument.Dispose() }
  }
}

$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot
$acceptanceToolchain = Get-CodeHangarReleaseToolchain -RepoRoot $repoRoot
$cargo = $acceptanceToolchain.Cargo
$node = $acceptanceToolchain.Node
$gitExecutable = $acceptanceToolchain.Git
$pwsh = Resolve-CodeHangarReleaseExecutable -Name 'pwsh' -RepoRoot $repoRoot -RequireAuthenticode
$npmCli = Join-Path ([System.IO.Path]::GetDirectoryName($node)) 'node_modules\npm\bin\npm-cli.js'
Assert-FixedLocalPathChain -Path $npmCli -Label 'The acceptance npm CLI entry point' -RequireExisting
if (Test-CodeHangarPathInside -Parent $repoRoot -Child $npmCli) {
  throw 'The acceptance npm CLI entry point resolves inside the worktree.'
}
$rustSelection = Get-CodeHangarRustSysrootSelection -Toolchain $acceptanceToolchain
$nativeSelection = Get-AcceptanceNativeBuildSelection `
  -RepoRoot $repoRoot `
  -PwshPath $pwsh `
  -Toolchain $acceptanceToolchain
$systemRoot = [IO.Path]::GetFullPath([Environment]::GetEnvironmentVariable('SystemRoot', 'Process'))
$acceptanceTrustedPathDirectories = @(
  [IO.Path]::GetDirectoryName([string]$acceptanceToolchain.Cargo)
  (Join-Path $rustSelection.Sysroot 'bin')
  $nativeSelection.VcBin
  $nativeSelection.SdkBin
  [IO.Path]::GetDirectoryName([string]$acceptanceToolchain.Node)
  [IO.Path]::GetDirectoryName([string]$acceptanceToolchain.Git)
  [IO.Path]::GetDirectoryName([string]$acceptanceToolchain.Perl)
  [IO.Path]::GetDirectoryName([string]$pwsh)
  (Join-Path $systemRoot 'System32')
  $systemRoot
  (Join-Path $systemRoot 'System32\WindowsPowerShell\v1.0')
)
$includeRoots = @($nativeSelection.VcInclude) + @($nativeSelection.SdkIncludeRoots)
$libRoots = @($nativeSelection.VcLib) + @($nativeSelection.SdkLibRoots)
# Every acceptance child starts from this exact neutral map. New-AcceptanceChildEnvironment adds
# only its private TEMP/TMP/npm paths, the reviewed PATH directories and an explicitly allowlisted
# lane input. CreateProcess receives the resulting dictionary as its complete Unicode environment,
# so no proxy, credential, provider, npm, Cargo or Rust flag is inherited from the caller. The user
# directories below are deliberate read-only discovery inputs.
$acceptanceBaseEnvironment = @{
  SystemRoot = $systemRoot
  WINDIR = $systemRoot
  SystemDrive = [IO.Path]::GetPathRoot($systemRoot).TrimEnd('\')
  COMSPEC = [IO.Path]::GetFullPath((Join-Path $systemRoot 'System32\cmd.exe'))
  PATHEXT = '.COM;.EXE;.BAT;.CMD'
  USERPROFILE = [Environment]::GetFolderPath([Environment+SpecialFolder]::UserProfile)
  LOCALAPPDATA = [Environment]::GetFolderPath([Environment+SpecialFolder]::LocalApplicationData)
  APPDATA = [Environment]::GetFolderPath([Environment+SpecialFolder]::ApplicationData)
  ProgramData = [Environment]::GetFolderPath([Environment+SpecialFolder]::CommonApplicationData)
  ProgramFiles = [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFiles)
  'ProgramFiles(x86)' = [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFilesX86)
  CARGO_HOME = [IO.Path]::GetFullPath([string]$acceptanceToolchain.CargoHome)
  RUSTUP_HOME = [IO.Path]::GetFullPath([string]$acceptanceToolchain.RustupHome)
  CARGO_NET_OFFLINE = 'true'
  CARGO_INCREMENTAL = '0'
  CARGO_TERM_COLOR = 'never'
  npm_config_offline = 'true'
  npm_config_audit = 'false'
  npm_config_fund = 'false'
  npm_config_update_notifier = 'false'
  GIT_NO_LAZY_FETCH = '1'
  GIT_NO_REPLACE_OBJECTS = '1'
  GIT_OPTIONAL_LOCKS = '0'
  GIT_PAGER = 'cat'
  GIT_TERMINAL_PROMPT = '0'
  GIT_CONFIG_NOSYSTEM = '1'
  GIT_CONFIG_GLOBAL = 'NUL'
  NO_COLOR = '1'
  DOTNET_CLI_TELEMETRY_OPTOUT = '1'
  POWERSHELL_TELEMETRY_OPTOUT = '1'
}
# Direct Cargo steps explicitly opt into this second map. PowerShell and Node wrappers receive only
# the neutral map so their own packaging/build guards cannot be bypassed by preselected native flags.
$acceptanceNativeBuildEnvironment = @{
  RUSTUP_TOOLCHAIN = [string]$rustSelection.ToolchainName
  RUSTC = [string]$rustSelection.Rustc
  # blake3 selects MSVC assembly only for empty/cl/cl.exe; the target-specific CC below remains absolute.
  CC = ''
  CXX = [string]$nativeSelection.Tools.Compiler
  AR = [string]$nativeSelection.Tools.Librarian
  RC = [string]$nativeSelection.Tools.ResourceCompiler
  INCLUDE = $includeRoots -join [IO.Path]::PathSeparator
  LIB = $libRoots -join [IO.Path]::PathSeparator
  LIBPATH = $libRoots -join [IO.Path]::PathSeparator
  VCINSTALLDIR = ([IO.Path]::GetFullPath((Join-Path $nativeSelection.VsRoot 'VC')) + '\')
  VCToolsInstallDir = ([IO.Path]::GetFullPath($nativeSelection.VcToolsRoot) + '\')
  WindowsSdkDir = ([IO.Path]::GetFullPath($nativeSelection.SdkRoot) + '\')
  WindowsSDKVersion = ([string]$nativeSelection.SdkVersion + '\')
  UniversalCRTSdkDir = ([IO.Path]::GetFullPath($nativeSelection.SdkRoot) + '\')
  UCRTVersion = [string]$nativeSelection.SdkVersion
}
$targetSuffix = 'X86_64_PC_WINDOWS_MSVC'
$acceptanceNativeBuildEnvironment["CC_$targetSuffix"] = [string]$nativeSelection.Tools.Compiler
$acceptanceNativeBuildEnvironment["CXX_$targetSuffix"] = [string]$nativeSelection.Tools.Compiler
$acceptanceNativeBuildEnvironment["AR_$targetSuffix"] = [string]$nativeSelection.Tools.Librarian
$acceptanceNativeBuildEnvironment["CARGO_TARGET_${targetSuffix}_LINKER"] = [string]$nativeSelection.Tools.Linker
$acceptanceNativeCompilerHelperPath = Join-Path $nativeSelection.VcBin 'vctip.exe'
[void](Get-CodeHangarGitContext -RepoRoot $repoRoot -GitExecutable $gitExecutable)
$sourceStateBefore = Get-AcceptanceCleanSourceState `
  -RepoRoot $repoRoot `
  -GitExecutable $gitExecutable `
  -Label 'Acceptance preflight'

$resolvedWebView2InstallerPath = $null
if ($Lane -contains 'Baseline') {
  $qaValidationScript = Assert-RegularReleaseFile `
    -Path (Join-Path $PSScriptRoot 'run-qa-validation.ps1') `
    -Label 'The canonical exact-commit QA validation runner'
  if ([string]::IsNullOrWhiteSpace($WebView2InstallerPath) -or
      -not [IO.Path]::IsPathFullyQualified($WebView2InstallerPath)) {
    throw 'Baseline requires -WebView2InstallerPath with the absolute path of the pinned offline WebView2 installer.'
  }
  $resolvedWebView2InstallerPath = [IO.Path]::GetFullPath($WebView2InstallerPath)
  Assert-FixedLocalPathChain `
    -Path $resolvedWebView2InstallerPath `
    -Label 'The explicit Baseline WebView2 installer' `
    -RequireExisting
  $webView2InstallerItem = Get-Item -LiteralPath $resolvedWebView2InstallerPath -Force
  if ($webView2InstallerItem.PSIsContainer) {
    throw 'WebView2InstallerPath must name one existing pinned offline installer file.'
  }
}

$resolvedRealAntigravityWwsDb = $null
$resolvedRealSessionCwd = $null
if ($Lane -contains 'RealData') {
  if ([string]::IsNullOrWhiteSpace($RealAntigravityWwsDb) -or
      -not [IO.Path]::IsPathFullyQualified($RealAntigravityWwsDb)) {
    throw 'RealData requires -RealAntigravityWwsDb with the absolute path of the real WWS conversation database.'
  }
  if ([string]::IsNullOrWhiteSpace($RealSessionCwd) -or
      -not [IO.Path]::IsPathFullyQualified($RealSessionCwd)) {
    throw 'RealData requires -RealSessionCwd with the absolute path of an existing real session working directory.'
  }
  $resolvedRealAntigravityWwsDb = [IO.Path]::GetFullPath($RealAntigravityWwsDb)
  $resolvedRealSessionCwd = [IO.Path]::GetFullPath($RealSessionCwd)
  Assert-FixedLocalPathChain `
    -Path $resolvedRealAntigravityWwsDb `
    -Label 'The explicit RealData WWS conversation database' `
    -RequireExisting
  Assert-FixedLocalPathChain `
    -Path $resolvedRealSessionCwd `
    -Label 'The explicit RealData session cwd' `
    -RequireExisting
  $realDbItem = Get-Item -LiteralPath $resolvedRealAntigravityWwsDb -Force
  $realSessionItem = Get-Item -LiteralPath $resolvedRealSessionCwd -Force
  if ($realDbItem.PSIsContainer) {
    throw 'RealAntigravityWwsDb must name one existing real conversation database file.'
  }
  if (-not $realSessionItem.PSIsContainer) {
    throw 'RealSessionCwd must name one existing real session working directory.'
  }
}

$acceptanceRoot = [System.IO.Path]::GetFullPath((Join-Path $repoRoot ".local\acceptance"))
if ([string]::IsNullOrWhiteSpace($EvidenceDir)) {
  $stamp = Get-Date -Format "yyyyMMdd-HHmmss"
  $EvidenceDir = Join-Path $acceptanceRoot "v0.1.1\$stamp"
}
$EvidenceDir = [System.IO.Path]::GetFullPath($EvidenceDir)
$allowedPrefix = $acceptanceRoot.TrimEnd("\") + "\"
if (-not $EvidenceDir.StartsWith($allowedPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
  throw "EvidenceDir must stay under $acceptanceRoot"
}
Assert-FixedLocalPathChain -Path $EvidenceDir -Label 'The acceptance evidence directory'
if (Test-Path -LiteralPath $EvidenceDir) {
  throw "EvidenceDir must be a new path and is never reused: $EvidenceDir"
}
New-Item -ItemType Directory -Path $EvidenceDir -ErrorAction Stop | Out-Null
Assert-FixedLocalPathChain -Path $EvidenceDir -Label 'The acceptance evidence directory' -RequireExisting
$evidenceItem = Get-Item -LiteralPath $EvidenceDir
if (-not $evidenceItem.PSIsContainer -or
    (($evidenceItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
  throw 'EvidenceDir must be a newly created plain local directory.'
}
$baselineQaEvidenceDir = $null
if ($Lane -contains 'Baseline') {
  $baselineQaEvidenceDir = [IO.Path]::GetFullPath(
    (Join-Path $EvidenceDir 'baseline-exact-commit-qa')
  )
  Assert-FixedLocalPathChain `
    -Path $baselineQaEvidenceDir `
    -Label 'The fresh Baseline exact-commit QA evidence directory'
}

$startedAt = Get-Date
$results = [System.Collections.Generic.List[object]]::new()

function Invoke-AcceptanceStep {
  param(
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][string]$DisplayCommand,
    [Parameter(Mandatory = $true)][string]$FilePath,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [switch]$NativeBuildEnvironment,
    [hashtable]$ExplicitLaneEnvironment = @{},
    [string[]]$SensitiveValues = @(),
    [switch]$PrivateOutputSummary,
    [ValidateRange(0, 2147483647)][int]$ExpectedPassedTests = 0,
    [ValidateRange(1, 21600000)][int]$TimeoutMilliseconds = 7200000,
    [ValidateRange(1, 67108864)][int]$MaximumStdoutBytes = 16777216,
    [ValidateRange(1, 67108864)][int]$MaximumStderrBytes = 16777216
  )

  $slug = ($Name.ToLowerInvariant() -replace "[^a-z0-9]+", "-").Trim("-")
  $logPath = Join-Path $EvidenceDir "$slug.log"
  $stepStart = Get-Date
  $status = "PASS"
  $exitCode = 0
  $testEvidence = $null
  $failureReason = $null
  $processResult = $null
  $withholdPrivateOutput = $PrivateOutputSummary -or (
    $null -ne $ExplicitLaneEnvironment -and
    $ExplicitLaneEnvironment.ContainsKey('CODEHANGAR_REAL_DATA_REQUIRED') -and
    ([string]$ExplicitLaneEnvironment['CODEHANGAR_REAL_DATA_REQUIRED']).Equals('1', [StringComparison]::Ordinal)
  )

  try {
    $stepEnvironment = @{}
    foreach ($pair in $acceptanceBaseEnvironment.GetEnumerator()) {
      $stepEnvironment[[string]$pair.Key] = [string]$pair.Value
    }
    if ($NativeBuildEnvironment) {
      foreach ($pair in $acceptanceNativeBuildEnvironment.GetEnumerator()) {
        $stepEnvironment[[string]$pair.Key] = [string]$pair.Value
      }
    }
    $processResult = Invoke-AcceptanceBoundedProcess `
      -Name $Name `
      -FilePath $FilePath `
      -Arguments $Arguments `
      -WorkingDirectory $repoRoot `
      -CaptureDirectory $EvidenceDir `
      -TimeoutMilliseconds $TimeoutMilliseconds `
      -MaximumStdoutBytes $MaximumStdoutBytes `
      -MaximumStderrBytes $MaximumStderrBytes `
      -TrustedPathDirectories $acceptanceTrustedPathDirectories `
      -BaseEnvironment $stepEnvironment `
      -NativeCompilerHelperPath $(if ($NativeBuildEnvironment) { $acceptanceNativeCompilerHelperPath } else { $null }) `
      -ExplicitLaneEnvironment $ExplicitLaneEnvironment `
      -SensitiveValues $SensitiveValues
    $exitCode = [int]$processResult.ExitCode
    if (-not $withholdPrivateOutput) {
      $combinedOutput = @(
        "`$ $DisplayCommand"
        '[stdout]'
        [string]$processResult.Stdout
        '[stderr]'
        [string]$processResult.Stderr
      ) -join [Environment]::NewLine
      Write-AcceptanceEvidenceLog `
        -Path $logPath `
        -Text ($combinedOutput + [Environment]::NewLine)
    }
    if ($exitCode -ne 0) {
      $failureReason = "native-exit:$exitCode"
      throw [InvalidOperationException]::new('acceptance-native-exit')
    }
    if ($DisplayCommand -match '(?i)\bcargo(?:\.exe)?\s+test(?:\s|$)' -or $ExpectedPassedTests -gt 0) {
      $failureReason = 'test-evidence-rejected'
      $testEvidence = Assert-CargoTestEvidence `
        -StandardOutput ([string]$processResult.Stdout) -StandardError ([string]$processResult.Stderr) `
        -ExpectedPassedTests $ExpectedPassedTests
      $failureReason = $null
    }
    if ($withholdPrivateOutput) {
      $privateSummary = [Collections.Generic.List[string]]::new()
      $privateSummary.Add('$ <private-output-withheld>')
      $privateSummary.Add('[private-output-withheld]')
      $privateSummary.Add('status=PASS')
      $privateSummary.Add("nativeExit=$exitCode")
      if ($null -eq $testEvidence) {
        $privateSummary.Add('testEvidence=not-requested')
      } else {
        $privateSummary.Add('testFormat=rust-libtest')
        $privateSummary.Add("completeSuites=$([long]$testEvidence.completeSuites)")
        $privateSummary.Add("passed=$([long]$testEvidence.passed)")
        $privateSummary.Add("ignored=$([long]$testEvidence.ignored)")
        $privateSummary.Add("measured=$([long]$testEvidence.measured)")
        $expectedCount = if ($null -eq $testEvidence.expectedPassed) {
          'unspecified'
        } else {
          [string][int]$testEvidence.expectedPassed
        }
        $privateSummary.Add("expectedPassed=$expectedCount")
      }
      Write-AcceptanceEvidenceLog `
        -Path $logPath `
        -Text (($privateSummary -join [Environment]::NewLine) + [Environment]::NewLine)
      $processResult = [pscustomobject]@{
        ExitCode = $exitCode
        Stdout = ''
        Stderr = ''
        ElapsedMilliseconds = [long]$processResult.ElapsedMilliseconds
        ActiveProcessesAtCompletion = [uint32]$processResult.ActiveProcessesAtCompletion
      }
    }
  } catch {
    $status = "FAIL"
    if ([string]::IsNullOrWhiteSpace($failureReason)) { $failureReason = 'process-boundary-rejected' }
    if ($exitCode -eq 0) { $exitCode = 1 }
    if ($withholdPrivateOutput -and -not (Test-Path -LiteralPath $logPath)) {
      $privateFailureSummary = @(
        '$ <private-output-withheld>'
        '[private-output-withheld]'
        'status=FAIL'
        "nativeExit=$exitCode"
        "failureReason=$failureReason"
      ) -join [Environment]::NewLine
      Write-AcceptanceEvidenceLog `
        -Path $logPath `
        -Text ($privateFailureSummary + [Environment]::NewLine)
    } elseif (-not (Test-Path -LiteralPath $logPath)) {
      Write-AcceptanceEvidenceLog `
        -Path $logPath `
        -Text ("`$ $DisplayCommand" + [Environment]::NewLine + '[process-boundary-rejected]' + [Environment]::NewLine)
    }
  }

  $elapsedMs = [int]((Get-Date) - $stepStart).TotalMilliseconds
  $results.Add([pscustomobject]@{
    name       = $Name
    status     = $status
    exitCode   = $exitCode
    elapsedMs  = $elapsedMs
    command    = $DisplayCommand
    log        = [System.IO.Path]::GetRelativePath($repoRoot, $logPath)
    testEvidence = $testEvidence
    failureReason = $failureReason
  })

  if ($status -eq "FAIL") {
    throw "$Name failed; see $logPath"
  }
  return $processResult
}

$failure = $null
try {
  if ($Lane -contains "Baseline") {
    if (Test-Path -LiteralPath $baselineQaEvidenceDir) {
      throw 'The Baseline exact-commit QA evidence directory must still be absent immediately before the canonical runner starts.'
    }
    $baselineRun = Invoke-AcceptanceStep `
      -Name "Exact-commit QA validation" `
      -DisplayCommand "pwsh scripts/run-qa-validation.ps1 -EvidenceDir <fresh-baseline-child> -WebView2InstallerPath <explicit-pinned-webview2-installer>" `
      -FilePath $pwsh `
      -Arguments @(
        '-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
        '-File', $qaValidationScript,
        '-EvidenceDir', $baselineQaEvidenceDir,
        '-WebView2InstallerPath', $resolvedWebView2InstallerPath
      ) `
      -SensitiveValues @($resolvedWebView2InstallerPath) `
      -TimeoutMilliseconds 19800000 `
      -MaximumStdoutBytes 1048576 `
      -MaximumStderrBytes 1048576
    if (-not [string]::IsNullOrWhiteSpace($baselineRun.Stderr)) {
      throw 'The canonical exact-commit QA validation runner wrote unexpected stderr.'
    }
    $webView2Evidence = Get-AcceptanceLockedFileEvidence `
      -Path $resolvedWebView2InstallerPath `
      -Label 'The explicit Baseline WebView2 installer after QA validation' `
      -MaximumBytes 1073741824
    $baselineProof = Assert-AcceptanceBaselineQaEvidence `
      -RunOutput $baselineRun.Stdout `
      -EvidenceDirectory $baselineQaEvidenceDir `
      -ExpectedSourceHead $sourceStateBefore.Commit `
      -ExpectedSourceTree $sourceStateBefore.Tree `
      -ExpectedSourceBranch $sourceStateBefore.Branch `
      -ExpectedWebView2Sha256 $webView2Evidence.Sha256
    $baselineProof | ConvertTo-Json -Compress
  }

  if ($Lane -contains "RealData") {
    # CODEHANGAR_REAL_DATA_REQUIRED=1 turns a missing real-data precondition into a failure
    # instead of a silent pass. The two path inputs were validated above and are injected only
    # into the exact WWS/session-cwd tests that require them.
    foreach ($realDiscoveryTestName in $realDiscoveryTestNames) {
        $realDiscoveryLabel = $realDiscoveryTestName.Split('::')[-1]
        $realDiscoveryInputDisplay = if ($realDiscoveryTestName -eq 'tests::real_antigravity_wws_tail_mentions_latest_topic') {
          ' CODEHANGAR_TEST_ANTIGRAVITY_WWS_DB=<explicit-real-db>'
        } elseif ($realDiscoveryTestName -eq 'tests::configured_session_cwd_discovery') {
          ' CODE_HANGAR_TEST_SESSION_CWD=<explicit-real-session-cwd>'
        } else {
          ''
        }
        $explicitValues = @{ CODEHANGAR_REAL_DATA_REQUIRED = '1' }
        $sensitiveValues = @()
        if ($realDiscoveryTestName -eq 'tests::real_antigravity_wws_tail_mentions_latest_topic') {
          $explicitValues['CODEHANGAR_TEST_ANTIGRAVITY_WWS_DB'] = $resolvedRealAntigravityWwsDb
          $sensitiveValues += $resolvedRealAntigravityWwsDb
        } elseif ($realDiscoveryTestName -eq 'tests::configured_session_cwd_discovery') {
          $explicitValues['CODE_HANGAR_TEST_SESSION_CWD'] = $resolvedRealSessionCwd
          $sensitiveValues += $resolvedRealSessionCwd
        }
        Invoke-AcceptanceStep `
          -Name "Real discovery adapter - $realDiscoveryLabel" `
          -ExpectedPassedTests 1 `
          -DisplayCommand "CODEHANGAR_REAL_DATA_REQUIRED=1${realDiscoveryInputDisplay} cargo test -p hangar-discovery $realDiscoveryTestName -- --ignored --exact --nocapture --test-threads=1" `
          -FilePath $cargo `
          -NativeBuildEnvironment `
          -PrivateOutputSummary `
          -Arguments @('test','--locked','--offline','-p','hangar-discovery',$realDiscoveryTestName,'--','--ignored','--exact','--nocapture','--test-threads=1') `
          -ExplicitLaneEnvironment $explicitValues `
          -SensitiveValues $sensitiveValues | Out-Null
      }
      foreach ($realApiTestName in $realApiTestNames) {
        $realApiLabel = $realApiTestName.Split('::')[-1]
        Invoke-AcceptanceStep `
          -Name "Real session preview adapter - $realApiLabel" `
          -ExpectedPassedTests 1 `
          -DisplayCommand "CODEHANGAR_REAL_DATA_REQUIRED=1 CODEHANGAR_TEST_ACTIVE_PROJECT_PATH=<repo> cargo test -p hangar-api --no-default-features --features core $realApiTestName -- --ignored --exact --nocapture --test-threads=1" `
          -FilePath $cargo `
          -NativeBuildEnvironment `
          -PrivateOutputSummary `
          -Arguments @('test','--locked','--offline','-p','hangar-api','--no-default-features','--features','core',$realApiTestName,'--','--ignored','--exact','--nocapture','--test-threads=1') `
          -ExplicitLaneEnvironment @{
            CODEHANGAR_REAL_DATA_REQUIRED = '1'
            CODEHANGAR_TEST_ACTIVE_PROJECT_PATH = $repoRoot
          } `
          -SensitiveValues @($repoRoot) | Out-Null
      }
  }

  if ($Lane -contains "DataStress") {
    foreach ($dataStressDiscoveryTestName in $dataStressDiscoveryTestNames) {
      Invoke-AcceptanceStep -Name "Synthetic discovery - 200k folder search" -ExpectedPassedTests 1 -DisplayCommand "cargo test -p hangar-discovery $dataStressDiscoveryTestName -- --ignored --exact --nocapture --test-threads=1" -FilePath $cargo -NativeBuildEnvironment -Arguments @('test','--locked','--offline','-p','hangar-discovery',$dataStressDiscoveryTestName,'--','--ignored','--exact','--nocapture','--test-threads=1') | Out-Null
    }
    Invoke-AcceptanceStep -Name "Large adversarial inventory" -DisplayCommand "cargo test -p hangar-fs --test adversarial_inventory -- --ignored --nocapture --test-threads=1" -FilePath $cargo -NativeBuildEnvironment -Arguments @('test','--locked','--offline','-p','hangar-fs','--test','adversarial_inventory','--','--ignored','--nocapture','--test-threads=1') | Out-Null
    Invoke-AcceptanceStep -Name "Huge progressive session" -ExpectedPassedTests 1 -DisplayCommand "cargo test -p hangar-api --no-default-features --features core tests::huge_generated_session_progressively_loads_and_opens_fully -- --ignored --exact --nocapture --test-threads=1" -FilePath $cargo -NativeBuildEnvironment -Arguments @('test','--locked','--offline','-p','hangar-api','--no-default-features','--features','core','tests::huge_generated_session_progressively_loads_and_opens_fully','--','--ignored','--exact','--nocapture','--test-threads=1') | Out-Null
    Invoke-AcceptanceStep -Name "Bounded transcript paging" -DisplayCommand "npm --workspace apps/desktop run test -- --run src/__tests__/session-transcript.test.ts" -FilePath $node -Arguments @($npmCli,'--workspace','apps/desktop','run','test','--','--run','src/__tests__/session-transcript.test.ts') | Out-Null
    Invoke-AcceptanceStep -Name "Mutation adversarial battery" -DisplayCommand "cargo test -p hangar-mutation --all-features --test adversarial_battery -- --nocapture --test-threads=1" -FilePath $cargo -NativeBuildEnvironment -Arguments @('test','--locked','--offline','-p','hangar-mutation','--all-features','--test','adversarial_battery','--','--nocapture','--test-threads=1') | Out-Null
  }

  if ($Lane -contains "WslOff") {
    # Required mode: the test fails unless a WSL distro is registered and none is running.
    Invoke-AcceptanceStep -Name "WSL opt-out lifecycle" -ExpectedPassedTests 1 -DisplayCommand "CODEHANGAR_REAL_DATA_REQUIRED=1 cargo test -p hangar-api --no-default-features --features core tests::real_wsl_opt_out_does_not_start_a_stopped_distro -- --ignored --exact --nocapture --test-threads=1" -FilePath $cargo -NativeBuildEnvironment -PrivateOutputSummary -Arguments @('test','--locked','--offline','-p','hangar-api','--no-default-features','--features','core','tests::real_wsl_opt_out_does_not_start_a_stopped_distro','--','--ignored','--exact','--nocapture','--test-threads=1') -ExplicitLaneEnvironment @{ CODEHANGAR_REAL_DATA_REQUIRED = '1' } | Out-Null
  }

  if ($Lane -contains "RuntimePerf") {
    $runtimeTargetDir = [IO.Path]::GetFullPath((Join-Path $EvidenceDir 'runtime-target'))
    $runtimeFrontendDist = [IO.Path]::GetFullPath((Join-Path $repoRoot 'apps\desktop\dist'))
    Assert-FixedLocalPathChain -Path $runtimeTargetDir -Label 'The fresh RuntimePerf Cargo target'
    if (Test-Path -LiteralPath $runtimeTargetDir) {
      throw 'The fresh RuntimePerf Cargo target unexpectedly already exists.'
    }
    New-Item -ItemType Directory -Path $runtimeTargetDir -ErrorAction Stop | Out-Null
    Assert-FixedLocalPathChain -Path $runtimeTargetDir -Label 'The fresh RuntimePerf Cargo target' -RequireExisting
    Invoke-AcceptanceStep -Name "Build isolated runtime frontend" -DisplayCommand "npm --workspace apps/desktop run build" -FilePath $node -Arguments @($npmCli,'--workspace','apps/desktop','run','build') | Out-Null
    $runtimeFrontendCustody = $null
    $runtimeCustody = $null
    try {
      $runtimeFrontendCustody = Open-CodeHangarImmutableBuildTreeCustody `
        -Roots @([pscustomobject]@{ Prefix = 'frontend'; Root = $runtimeFrontendDist }) `
        -Schema 'codehangar/runtimeperf-frontend/1' `
        -Label 'The RuntimePerf Local frontend input'
      [void](Assert-CodeHangarImmutableBuildTreeCustodyState `
          -Custody $runtimeFrontendCustody `
          -Label 'The RuntimePerf Local frontend input before desktop compilation')
      # Direct Cargo builds need Tauri's production protocol explicitly; the
      # Tauri CLI normally adds it. Release optimization alone still uses devUrl.
      Invoke-AcceptanceStep -Name "Build isolated runtime desktop" -DisplayCommand "cargo build --locked --offline --release -p code-hangar-desktop --no-default-features --features core,tauri/custom-protocol --target-dir <fresh-runtime-target>" -FilePath $cargo -NativeBuildEnvironment -Arguments @('build','--locked','--offline','--release','-p','code-hangar-desktop','--no-default-features','--features','core,tauri/custom-protocol','--target-dir',$runtimeTargetDir) -SensitiveValues @($runtimeTargetDir) | Out-Null
      Invoke-CodeHangarFrontendEditionCheck `
        -RepoRoot $repoRoot `
        -Edition Local `
        -FailureLabel 'RuntimePerf post-compile Local frontend isolation check' `
        -NodePath $node
      [void](Assert-CodeHangarImmutableBuildTreeCustodyState `
          -Custody $runtimeFrontendCustody `
          -Label 'The RuntimePerf Local frontend input after desktop compilation')
      $runtimeExecutable = Join-Path $runtimeTargetDir 'release\code-hangar-desktop.exe'
      $runtimeCustody = Open-AcceptanceArtifactCustody `
        -Path $runtimeExecutable `
        -Label 'The fresh RuntimePerf release executable'
      Invoke-AcceptanceStep -Name "Responsive start and process-tree memory" -DisplayCommand "pwsh scripts/measure-runtime.ps1 -EvidenceDir <evidence> -Executable <custodied-runtime-executable> -ExpectedExecutableSha256 <sha256> -ExpectedFrontendDistCustodySha256 <sha256>" -FilePath $pwsh -Arguments @('-NoLogo','-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-File',(Join-Path $PSScriptRoot 'measure-runtime.ps1'),'-EvidenceDir',$EvidenceDir,'-Executable',$runtimeExecutable,'-ExpectedExecutableSha256',$runtimeCustody.Sha256,'-ExpectedFrontendDistCustodySha256',$runtimeFrontendCustody.ContractSha256) -SensitiveValues @($EvidenceDir,$runtimeTargetDir,$runtimeExecutable) | Out-Null
      [void](Assert-CodeHangarImmutableBuildTreeCustodyState `
          -Custody $runtimeFrontendCustody `
          -Label 'The RuntimePerf Local frontend input after measurement')
    } finally {
      if ($null -ne $runtimeCustody) { $runtimeCustody.Stream.Dispose() }
      Close-CodeHangarImmutableBuildTreeCustody -Custody $runtimeFrontendCustody
    }
    Invoke-AcceptanceStep -Name "File-backed database compaction" -ExpectedPassedTests 1 -DisplayCommand "cargo test -p hangar-db tests::file_backed_compaction_reclaims_space_and_is_repeatable -- --ignored --exact --nocapture --test-threads=1" -FilePath $cargo -NativeBuildEnvironment -Arguments @('test','--locked','--offline','-p','hangar-db','tests::file_backed_compaction_reclaims_space_and_is_repeatable','--','--ignored','--exact','--nocapture','--test-threads=1') | Out-Null
  }

  if ($Lane -contains "McpHarness") {
    $mcpTargetDir = [IO.Path]::GetFullPath((Join-Path $EvidenceDir 'mcp-target'))
    Assert-FixedLocalPathChain -Path $mcpTargetDir -Label 'The fresh McpHarness Cargo target'
    if (Test-Path -LiteralPath $mcpTargetDir) {
      throw 'The fresh McpHarness Cargo target unexpectedly already exists.'
    }
    New-Item -ItemType Directory -Path $mcpTargetDir -ErrorAction Stop | Out-Null
    Assert-FixedLocalPathChain -Path $mcpTargetDir -Label 'The fresh McpHarness Cargo target' -RequireExisting
    Invoke-AcceptanceStep -Name "Build connected-app sidecar and acceptance harness" -DisplayCommand "cargo build --locked --offline --release -p code-hangar-mcp --bin code-hangar-mcp --example acceptance_fixture --target-dir <fresh-mcp-target>" -FilePath $cargo -NativeBuildEnvironment -Arguments @('build','--locked','--offline','--release','-p','code-hangar-mcp','--bin','code-hangar-mcp','--example','acceptance_fixture','--target-dir',$mcpTargetDir) -SensitiveValues @($mcpTargetDir) | Out-Null
    $mcpServerPath = Join-Path $mcpTargetDir 'release\code-hangar-mcp.exe'
    $mcpAcceptanceHarnessPath = Join-Path $mcpTargetDir 'release\examples\acceptance_fixture.exe'
    $mcpServerCustody = $null
    $mcpAcceptanceHarnessCustody = $null
    try {
      $mcpServerCustody = Open-AcceptanceArtifactCustody `
        -Path $mcpServerPath `
        -Label 'The fresh McpHarness production sidecar'
      $mcpAcceptanceHarnessCustody = Open-AcceptanceArtifactCustody `
        -Path $mcpAcceptanceHarnessPath `
        -Label 'The fresh McpHarness acceptance transport'
      Invoke-AcceptanceStep -Name "MCP sentinel lifecycle harness" -DisplayCommand "pwsh scripts/mcp-fixture-smoke.ps1 -EvidenceDir <evidence> -ServerPath <custodied-sidecar> -ExpectedServerSha256 <sha256> -AcceptanceHarnessPath <custodied-harness> -ExpectedAcceptanceHarnessSha256 <sha256>" -FilePath $pwsh -Arguments @('-NoLogo','-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-File',(Join-Path $PSScriptRoot 'mcp-fixture-smoke.ps1'),'-EvidenceDir',$EvidenceDir,'-ServerPath',$mcpServerPath,'-ExpectedServerSha256',$mcpServerCustody.Sha256,'-AcceptanceHarnessPath',$mcpAcceptanceHarnessPath,'-ExpectedAcceptanceHarnessSha256',$mcpAcceptanceHarnessCustody.Sha256) -SensitiveValues @($EvidenceDir,$mcpTargetDir,$mcpServerPath,$mcpAcceptanceHarnessPath) | Out-Null
    } finally {
      if ($null -ne $mcpAcceptanceHarnessCustody) { $mcpAcceptanceHarnessCustody.Stream.Dispose() }
      if ($null -ne $mcpServerCustody) { $mcpServerCustody.Stream.Dispose() }
    }
  }

  if ($Lane -contains "Gate3") {
    Invoke-AcceptanceStep -Name "Gate 3 fixture-transport real-file journey" -ExpectedPassedTests 1 -DisplayCommand "cargo test --locked --offline -p hangar-mutation --no-default-features --features mutation final_remove::tests::gate3_final_remove_journey_on_real_files -- --ignored --exact --nocapture --test-threads=1" -FilePath $cargo -NativeBuildEnvironment -Arguments @('test','--locked','--offline','-p','hangar-mutation','--no-default-features','--features','mutation','final_remove::tests::gate3_final_remove_journey_on_real_files','--','--ignored','--exact','--nocapture','--test-threads=1') | Out-Null
  }

  if ($Lane -contains "LocalProvider") {
    Invoke-AcceptanceStep -Name "Live local provider" -DisplayCommand "cargo test -p hangar-ai live_ollama_localhost_connects -- --ignored --nocapture --test-threads=1" -FilePath $cargo -NativeBuildEnvironment -Arguments @('test','--locked','--offline','-p','hangar-ai','live_ollama_localhost_connects','--','--ignored','--nocapture','--test-threads=1') | Out-Null
  }
} catch {
  $failure = $_
} finally {
  $provenanceFailure = $null
  $manifestFailure = $null
  $sourceClean = $false
  try {
    $sourceStateAfter = Get-AcceptanceCleanSourceState `
      -RepoRoot $repoRoot `
      -GitExecutable $gitExecutable `
      -Label 'Acceptance final provenance'
    if ($sourceStateAfter.Commit -cne $sourceStateBefore.Commit -or
        $sourceStateAfter.Tree -cne $sourceStateBefore.Tree -or
        $sourceStateAfter.Branch -cne $sourceStateBefore.Branch) {
      throw 'Acceptance source commit, tree or branch changed while the lanes were running.'
    }
    $sourceClean = $sourceStateAfter.SourceClean -eq $true
  } catch {
    $provenanceFailure = $_
  }

  $manifestStatus = if ($null -eq $failure -and $null -eq $provenanceFailure) { 'PASS' } else { 'FAIL' }
  $failureReason = if ($null -ne $failure) {
    'acceptance-lane-failed'
  } elseif ($null -ne $provenanceFailure) {
    'source-provenance-validation-failed'
  } else {
    $null
  }
  $manifest = [pscustomobject]@{
    schemaVersion = 2
    startedAt     = $startedAt.ToString("o")
    completedAt   = (Get-Date).ToString("o")
    machine       = [Environment]::MachineName
    gitCommit     = $sourceStateBefore.Commit
    gitTree       = $sourceStateBefore.Tree
    gitBranch     = $sourceStateBefore.Branch
    sourceClean   = $sourceClean
    lanes         = @($Lane)
    status        = $manifestStatus
    failureReason = $failureReason
    provenanceFailureReason = if ($null -eq $provenanceFailure) { $null } else { 'source-provenance-validation-failed' }
    results       = @($results)
  }
  try {
    $manifestPath = Join-Path $EvidenceDir 'manifest.json'
    $manifestBytes = [System.Text.UTF8Encoding]::new($false).GetBytes(
      (($manifest | ConvertTo-Json -Depth 6) + [System.Environment]::NewLine)
    )
    $manifestStream = [System.IO.File]::Open(
      $manifestPath,
      [System.IO.FileMode]::CreateNew,
      [System.IO.FileAccess]::Write,
      [System.IO.FileShare]::None
    )
    try {
      $manifestStream.Write($manifestBytes, 0, $manifestBytes.Length)
      $manifestStream.Flush($true)
    } finally {
      $manifestStream.Dispose()
    }
  } catch {
    $manifestFailure = $_
  }
}

if ($null -ne $failure) {
  if ($null -ne $provenanceFailure) {
    Write-Warning 'Acceptance provenance validation also failed; inspect the manifest status.'
  }
  if ($null -ne $manifestFailure) {
    Write-Warning 'Acceptance manifest creation also failed.'
  }
  throw 'Acceptance lane failed; inspect its bounded step log and manifest.'
}
if ($null -ne $provenanceFailure) {
  if ($null -ne $manifestFailure) {
    Write-Warning 'Acceptance manifest creation also failed.'
  }
  throw 'Acceptance source provenance validation failed; inspect the manifest.'
}
if ($null -ne $manifestFailure) {
  throw 'Acceptance manifest creation failed.'
}

Write-Host ""
Write-Host "Acceptance lanes passed. Evidence: $EvidenceDir" -ForegroundColor Green
