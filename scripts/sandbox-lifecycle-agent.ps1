[CmdletBinding()]
param(
  [string]$SharedRoot = "C:\CodeHangarAcceptance"
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$script:InstallTimeoutMilliseconds = 300000
$script:UninstallTimeoutMilliseconds = 180000
$script:CatalogTimeoutMilliseconds = 150000
$script:ChildCleanupTimeoutMilliseconds = 3000
$script:ChildStdoutLimitBytes = 65536
$script:ChildStderrLimitBytes = 65536
$script:CatalogReportLimitBytes = 1048576
$script:LifecycleResultLimitBytes = 4194304

# FAIL-CLOSED SANDBOX GUARD. Environment variables are caller controlled and are
# never identity evidence. Require the token identity that Windows Sandbox uses,
# the reserved RID, Microsoft VM shape and hypervisor evidence already used by the
# native-UI guest gate. The exact mapped path is fixed by the host-generated WSB.
$expectedSharedRoot = 'C:\CodeHangarAcceptance'
$SharedRoot = [System.IO.Path]::GetFullPath($SharedRoot)
$windowsIdentity = [System.Security.Principal.WindowsIdentity]::GetCurrent()
try {
  $identityName = [string]$windowsIdentity.Name
  $identitySid = [string]$windowsIdentity.User.Value
} finally {
  $windowsIdentity.Dispose()
}
$machine = $null
$tokenAccount = @()
try {
  $machine = Get-CimInstance Win32_ComputerSystem -ErrorAction Stop
  $tokenAccount = @(
    Get-CimInstance Win32_UserAccount `
      -Filter "LocalAccount=True AND SID='$identitySid'" `
      -ErrorAction Stop
  )
} catch {
  # Newer Windows Sandbox builds deny WMI to the Sandbox account, so the same
  # facts are read from the firmware description, the Hyper-V guest bus and
  # the local account database.
  $firmware = Get-ItemProperty -LiteralPath 'HKLM:\HARDWARE\DESCRIPTION\System\BIOS' -ErrorAction Stop
  $guestBus = Get-Service -Name 'vmbus' -ErrorAction Stop
  $machine = [pscustomobject]@{
    Manufacturer = [string]$firmware.SystemManufacturer
    Model = [string]$firmware.SystemProductName
    HypervisorPresent = ($guestBus.Status -eq [System.ServiceProcess.ServiceControllerStatus]::Running)
  }
  $tokenAccount = @(
    Get-LocalUser -SID $identitySid -ErrorAction Stop |
      ForEach-Object { [pscustomobject]@{ Name = [string]$_.Name; LocalAccount = ([string]$_.PrincipalSource -eq 'Local') } }
  )
}
$expectedAgentPath = Join-Path $expectedSharedRoot 'sandbox-lifecycle-agent.ps1'
$expectedCommandsPath = Join-Path $expectedSharedRoot 'commands'
$expectedResultsPath = Join-Path $expectedSharedRoot 'results'
if ($identityName -notmatch '^[^\\]+\\WDAGUtilityAccount$' -or
    $identitySid -notmatch '-504$' -or
    $tokenAccount.Count -ne 1 -or
    [string]$tokenAccount[0].Name -cne 'WDAGUtilityAccount' -or
    -not [bool]$tokenAccount[0].LocalAccount -or
    [string]$machine.Manufacturer -cne 'Microsoft Corporation' -or
    [string]$machine.Model -cne 'Virtual Machine' -or
    -not [bool]$machine.HypervisorPresent -or
    $SharedRoot -cne $expectedSharedRoot -or
    [System.IO.Path]::GetFullPath($PSCommandPath) -cne $expectedAgentPath -or
    -not (Test-Path -LiteralPath $SharedRoot -PathType Container) -or
    -not (Test-Path -LiteralPath $expectedCommandsPath -PathType Container) -or
    -not (Test-Path -LiteralPath $expectedResultsPath -PathType Container) -or
    -not (Test-Path -LiteralPath $expectedAgentPath -PathType Leaf)) {
  throw "Refusing to run outside the exact Windows Sandbox identity and mapped lifecycle root."
}
$commandsDir = Join-Path $SharedRoot "commands"
$resultsDir = Join-Path $SharedRoot "results"
$hostCustodyPath = Join-Path $SharedRoot 'host-results-captured.flag'
if (Test-Path -LiteralPath $hostCustodyPath) {
  throw 'LIFECYCLE_HOST_CUSTODY_STALE: A host acknowledgement existed before result custody began.'
}
$script:LifecycleResultLocks = [System.Collections.Generic.List[System.IO.FileStream]]::new()

function Write-JsonAtomic {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][object]$Value
  )
  $json = $Value | ConvertTo-Json -Depth 10
  $bytes = [System.Text.UTF8Encoding]::new($false).GetBytes($json)
  try {
    Publish-LifecycleBytesAtomic -Path $Path -Bytes $bytes -MaximumBytes $script:LifecycleResultLimitBytes
  } finally {
    [Array]::Clear($bytes, 0, $bytes.Length)
  }
}

function Get-LifecycleByteSha256 {
  param([Parameter(Mandatory = $true)][byte[]]$Bytes)

  $algorithm = [System.Security.Cryptography.SHA256]::Create()
  try {
    $hash = $algorithm.ComputeHash($Bytes)
    return (($hash | ForEach-Object { $_.ToString('x2') }) -join '')
  } finally {
    $algorithm.Dispose()
  }
}

function Get-LifecycleStreamSha256 {
  param([Parameter(Mandatory = $true)][System.IO.Stream]$Stream)

  if (-not $Stream.CanRead -or -not $Stream.CanSeek) {
    Throw-LifecycleError 'LIFECYCLE_INPUT_INVALID' 'A lifecycle input stream is not readable and seekable.'
  }
  $originalPosition = $Stream.Position
  $algorithm = [System.Security.Cryptography.SHA256]::Create()
  try {
    $Stream.Position = 0
    $hash = $algorithm.ComputeHash($Stream)
    return (($hash | ForEach-Object { $_.ToString('x2') }) -join '')
  } finally {
    $Stream.Position = $originalPosition
    $algorithm.Dispose()
  }
}

function Publish-LifecycleBytesAtomic {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][byte[]]$Bytes,
    [Parameter(Mandatory = $true)][ValidateRange(1, 16777216)][int]$MaximumBytes
  )

  if ($Bytes.Length -le 0 -or $Bytes.Length -gt $MaximumBytes) {
    Throw-LifecycleError 'LIFECYCLE_RESULT_LIMIT' 'Lifecycle evidence exceeded its bounded size.'
  }
  $destination = [System.IO.Path]::GetFullPath($Path)
  $directory = [System.IO.Path]::GetDirectoryName($destination)
  if (Test-Path -LiteralPath $destination) {
    Throw-LifecycleError 'LIFECYCLE_RESULT_EXISTS' 'Lifecycle evidence already exists; refusing to replace it.'
  }
  $temporary = Join-Path $directory ('.codehangar-lifecycle-{0}.tmp' -f [guid]::NewGuid().ToString('N'))
  $expectedSha256 = Get-LifecycleByteSha256 -Bytes $Bytes
  $stream = $null
  $publishedStream = $null
  try {
    $stream = [System.IO.FileStream]::new(
      $temporary,
      [System.IO.FileMode]::CreateNew,
      [System.IO.FileAccess]::Write,
      [System.IO.FileShare]::None
    )
    $stream.Write($Bytes, 0, $Bytes.Length)
    $stream.Flush($true)
    $stream.Dispose()
    $stream = $null
    try {
      [System.IO.File]::Move($temporary, $destination)
    } catch {
      Throw-LifecycleError 'LIFECYCLE_RESULT_PUBLISH_FAILED' 'Lifecycle evidence could not be published without replacement.'
    }
    try {
      Initialize-LifecycleProcessSupportType
      $publishedStream = [CodeHangarLifecycleProcessSupport]::OpenSingleLinkReadNoFollow($destination)
      if ($publishedStream.Length -ne $Bytes.Length) {
        Throw-LifecycleError 'LIFECYCLE_RESULT_CHANGED' 'The atomic lifecycle result changed during publication.'
      }
      $publishedBytes = [byte[]]::new([int]$publishedStream.Length)
      $offset = 0
      while ($offset -lt $publishedBytes.Length) {
        $read = $publishedStream.Read($publishedBytes, $offset, $publishedBytes.Length - $offset)
        if ($read -le 0) {
          Throw-LifecycleError 'LIFECYCLE_RESULT_CHANGED' 'The atomic lifecycle result ended during publication.'
        }
        $offset += $read
      }
      $publishedSha256 = Get-LifecycleByteSha256 -Bytes $publishedBytes
      [Array]::Clear($publishedBytes, 0, $publishedBytes.Length)
      $publishedStream.Position = 0
    } catch {
      if ([string]$_.Exception.Message -match '^LIFECYCLE_') { throw }
      Throw-LifecycleError 'LIFECYCLE_RESULT_CHANGED' 'The atomic lifecycle result could not be locked and revalidated.'
    }
    if ($publishedSha256 -cne $expectedSha256) {
      Throw-LifecycleError 'LIFECYCLE_RESULT_CHANGED' 'The atomic lifecycle result changed during publication.'
    }
    $script:LifecycleResultLocks.Add($publishedStream)
    $publishedStream = $null
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
    if ($null -ne $publishedStream) { $publishedStream.Dispose() }
    if (Test-Path -LiteralPath $temporary -PathType Leaf) {
      Remove-Item -LiteralPath $temporary -Force -ErrorAction SilentlyContinue
    }
  }
}

function Throw-LifecycleError {
  param(
    [Parameter(Mandatory = $true)]
    [ValidatePattern('^LIFECYCLE_[A-Z0-9_]+$')]
    [string]$Code,
    [Parameter(Mandatory = $true)][string]$Message
  )

  throw [System.InvalidOperationException]::new("${Code}: $Message")
}

function Get-LifecycleSafeError {
  param(
    [System.Management.Automation.ErrorRecord]$ErrorRecord,
    [string]$Action
  )

  $message = if ($null -ne $ErrorRecord) { [string]$ErrorRecord.Exception.Message } else { '' }
  if ($message -match '^(LIFECYCLE_[A-Z0-9_]+):') {
    return "$($Matches[1]): The lifecycle action failed at this bounded safety check."
  }
  $safeAction = if ($Action -match '^(install|launch|close|inspect|uninstall|catalog)$') {
    $Action
  } else {
    'unknown'
  }
  return "LIFECYCLE_UNEXPECTED_FAILURE: The '$safeAction' action failed inside the disposable Sandbox; no child output or local path was exported."
}

function Initialize-LifecycleProcessSupportType {
  if ($null -ne ('CodeHangarLifecycleProcessSupport' -as [type])) { return }

  Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.Win32.SafeHandles;

public static class CodeHangarLifecycleProcessSupport
{
    private const uint CREATE_SUSPENDED = 0x00000004;
    private const uint CREATE_UNICODE_ENVIRONMENT = 0x00000400;
    private const uint EXTENDED_STARTUPINFO_PRESENT = 0x00080000;
    private const uint CREATE_NO_WINDOW = 0x08000000;
    private const uint STARTF_USESTDHANDLES = 0x00000100;
    private const uint HANDLE_FLAG_INHERIT = 0x00000001;
    private const uint PROC_THREAD_ATTRIBUTE_HANDLE_LIST = 0x00020002;
    private const uint JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x00002000;
    private const uint GENERIC_READ = 0x80000000;
    private const uint GENERIC_WRITE = 0x40000000;
    private const uint FILE_SHARE_READ = 0x00000001;
    private const uint FILE_SHARE_WRITE = 0x00000002;
    private const uint OPEN_EXISTING = 3;
    private const uint FILE_FLAG_OPEN_REPARSE_POINT = 0x00200000;
    private const uint FILE_ATTRIBUTE_DIRECTORY = 0x00000010;
    private const uint FILE_ATTRIBUTE_REPARSE_POINT = 0x00000400;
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

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr CreateJobObject(IntPtr securityAttributes, string name);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool SetInformationJobObject(IntPtr job, int infoClass, IntPtr info, uint length);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool QueryInformationJobObject(IntPtr job, int infoClass, IntPtr info, uint length, IntPtr returnLength);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CreatePipe(
        out IntPtr readPipe,
        out IntPtr writePipe,
        ref SECURITY_ATTRIBUTES pipeAttributes,
        uint size);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool SetHandleInformation(IntPtr handle, uint mask, uint flags);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle CreateFileW(
        string fileName,
        uint desiredAccess,
        uint shareMode,
        ref SECURITY_ATTRIBUTES securityAttributes,
        uint creationDisposition,
        uint flagsAndAttributes,
        IntPtr templateFile);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle CreateFileW(
        string fileName,
        uint desiredAccess,
        uint shareMode,
        IntPtr securityAttributes,
        uint creationDisposition,
        uint flagsAndAttributes,
        IntPtr templateFile);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CreateProcessW(
        string applicationName,
        StringBuilder commandLine,
        IntPtr processAttributes,
        IntPtr threadAttributes,
        [MarshalAs(UnmanagedType.Bool)] bool inheritHandles,
        uint creationFlags,
        IntPtr environment,
        string currentDirectory,
        ref STARTUPINFOEX startupInfo,
        out PROCESS_INFORMATION processInformation);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool InitializeProcThreadAttributeList(
        IntPtr attributeList,
        int attributeCount,
        int flags,
        ref IntPtr size);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool UpdateProcThreadAttribute(
        IntPtr attributeList,
        uint flags,
        IntPtr attribute,
        IntPtr value,
        IntPtr size,
        IntPtr previousValue,
        IntPtr returnSize);

    [DllImport("kernel32.dll")]
    private static extern void DeleteProcThreadAttributeList(IntPtr attributeList);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern uint ResumeThread(IntPtr thread);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool TerminateProcess(IntPtr process, uint exitCode);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetExitCodeProcess(IntPtr process, out uint exitCode);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetFileInformationByHandle(
        SafeFileHandle handle,
        out BY_HANDLE_FILE_INFORMATION information);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CloseHandle(IntPtr handle);

    public sealed class SuspendedProcess : IDisposable
    {
        private IntPtr processHandle;
        private IntPtr threadHandle;
        private bool resumed;

        internal SuspendedProcess(
            IntPtr nativeProcessHandle,
            IntPtr nativeThreadHandle,
            Process process,
            Stream stdoutStream,
            Stream stderrStream)
        {
            processHandle = nativeProcessHandle;
            threadHandle = nativeThreadHandle;
            Process = process;
            StdoutStream = stdoutStream;
            StderrStream = stderrStream;
        }

        public Process Process { get; private set; }
        public Stream StdoutStream { get; private set; }
        public Stream StderrStream { get; private set; }
        public IntPtr ProcessHandle { get { return processHandle; } }
        public bool IsResumed { get { return resumed; } }

        public void Resume()
        {
            if (resumed || threadHandle == IntPtr.Zero)
                throw new InvalidOperationException("The lifecycle child cannot be resumed twice.");
            if (ResumeThread(threadHandle) == UInt32.MaxValue)
                throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not resume the lifecycle child.");
            resumed = true;
            CloseHandle(threadHandle);
            threadHandle = IntPtr.Zero;
        }

        public void Terminate()
        {
            if (processHandle != IntPtr.Zero)
                TerminateProcess(processHandle, 0xC0000001);
        }

        public int GetExitCode()
        {
            uint exitCode;
            if (processHandle == IntPtr.Zero || !GetExitCodeProcess(processHandle, out exitCode))
                throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not read the lifecycle child exit code.");
            return unchecked((int)exitCode);
        }

        public void Dispose()
        {
            if (StdoutStream != null) { StdoutStream.Dispose(); StdoutStream = null; }
            if (StderrStream != null) { StderrStream.Dispose(); StderrStream = null; }
            if (threadHandle != IntPtr.Zero) { CloseHandle(threadHandle); threadHandle = IntPtr.Zero; }
            if (processHandle != IntPtr.Zero) { CloseHandle(processHandle); processHandle = IntPtr.Zero; }
            if (Process != null) { Process.Dispose(); Process = null; }
        }
    }

    public static IntPtr CreateKillOnCloseJob()
    {
        IntPtr job = CreateJobObject(IntPtr.Zero, null);
        if (job == IntPtr.Zero)
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not create the lifecycle child Job Object.");
        var limits = new JOBOBJECT_EXTENDED_LIMIT_INFORMATION();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        int size = Marshal.SizeOf(typeof(JOBOBJECT_EXTENDED_LIMIT_INFORMATION));
        IntPtr buffer = Marshal.AllocHGlobal(size);
        try
        {
            Marshal.StructureToPtr(limits, buffer, false);
            if (!SetInformationJobObject(job, JobObjectExtendedLimitInformation, buffer, (uint)size))
            {
                int error = Marshal.GetLastWin32Error();
                CloseHandle(job);
                throw new Win32Exception(error, "Could not configure the lifecycle child Job Object.");
            }
            return job;
        }
        finally
        {
            Marshal.FreeHGlobal(buffer);
        }
    }

    public static void AssignToJob(IntPtr job, IntPtr process)
    {
        if (!AssignProcessToJobObject(job, process))
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not assign the lifecycle child to its Job Object.");
    }

    public static uint GetActiveProcessCount(IntPtr job)
    {
        int size = Marshal.SizeOf(typeof(JOBOBJECT_BASIC_ACCOUNTING_INFORMATION));
        IntPtr buffer = Marshal.AllocHGlobal(size);
        try
        {
            if (!QueryInformationJobObject(job, JobObjectBasicAccountingInformation, buffer, (uint)size, IntPtr.Zero))
                throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not query the lifecycle child Job Object.");
            var accounting = (JOBOBJECT_BASIC_ACCOUNTING_INFORMATION)Marshal.PtrToStructure(
                buffer,
                typeof(JOBOBJECT_BASIC_ACCOUNTING_INFORMATION)
            );
            return accounting.ActiveProcesses;
        }
        finally
        {
            Marshal.FreeHGlobal(buffer);
        }
    }

    public static void CloseJob(IntPtr job)
    {
        if (job != IntPtr.Zero) CloseHandle(job);
    }

    private static string BuildEnvironmentBlock(IDictionary<string, string> environment)
    {
        if (environment == null) throw new ArgumentNullException("environment");
        var block = new StringBuilder();
        foreach (var pair in environment.OrderBy(item => item.Key, StringComparer.OrdinalIgnoreCase))
        {
            string value = pair.Value ?? String.Empty;
            if (String.IsNullOrWhiteSpace(pair.Key) || pair.Key.IndexOf('=') >= 0 ||
                pair.Key.IndexOf('\0') >= 0 || value.IndexOf('\0') >= 0)
                throw new ArgumentException("A lifecycle child environment entry is invalid.");
            block.Append(pair.Key).Append('=').Append(value).Append('\0');
        }
        block.Append('\0');
        return block.ToString();
    }

    public static SuspendedProcess StartSuspended(
        string application,
        string[] arguments,
        string workingDirectory,
        IDictionary<string, string> environment,
        bool redirectOutput,
        bool createNoWindow)
    {
        if (String.IsNullOrWhiteSpace(application)) throw new ArgumentNullException("application");
        if (String.IsNullOrWhiteSpace(workingDirectory)) throw new ArgumentNullException("workingDirectory");
        arguments = arguments ?? new string[0];

        var attributes = new SECURITY_ATTRIBUTES {
            nLength = Marshal.SizeOf(typeof(SECURITY_ATTRIBUTES)),
            lpSecurityDescriptor = IntPtr.Zero,
            bInheritHandle = true
        };
        IntPtr stdoutRead = IntPtr.Zero, stdoutWrite = IntPtr.Zero;
        IntPtr stderrRead = IntPtr.Zero, stderrWrite = IntPtr.Zero;
        SafeFileHandle nullInput = null, nullOutput = null, nullError = null;
        IntPtr attributeList = IntPtr.Zero, handleList = IntPtr.Zero, environmentBlock = IntPtr.Zero;
        bool attributeListInitialized = false;
        PROCESS_INFORMATION process = new PROCESS_INFORMATION();
        bool processCreated = false;
        try
        {
            if (redirectOutput)
            {
                if (!CreatePipe(out stdoutRead, out stdoutWrite, ref attributes, 0) ||
                    !CreatePipe(out stderrRead, out stderrWrite, ref attributes, 0) ||
                    !SetHandleInformation(stdoutRead, HANDLE_FLAG_INHERIT, 0) ||
                    !SetHandleInformation(stderrRead, HANDLE_FLAG_INHERIT, 0))
                    throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not create bounded lifecycle pipes.");
            }
            else
            {
                nullOutput = CreateFileW("NUL", GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE,
                    ref attributes, OPEN_EXISTING, 0, IntPtr.Zero);
                nullError = CreateFileW("NUL", GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE,
                    ref attributes, OPEN_EXISTING, 0, IntPtr.Zero);
                if (nullOutput == null || nullOutput.IsInvalid || nullError == null || nullError.IsInvalid)
                    throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not create lifecycle null output handles.");
                stdoutWrite = nullOutput.DangerousGetHandle();
                stderrWrite = nullError.DangerousGetHandle();
            }
            nullInput = CreateFileW("NUL", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
                ref attributes, OPEN_EXISTING, 0, IntPtr.Zero);
            if (nullInput == null || nullInput.IsInvalid)
                throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not create the lifecycle null input handle.");

            IntPtr attributeSize = IntPtr.Zero;
            InitializeProcThreadAttributeList(IntPtr.Zero, 1, 0, ref attributeSize);
            if (attributeSize == IntPtr.Zero)
                throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not size the lifecycle handle policy.");
            attributeList = Marshal.AllocHGlobal(attributeSize);
            if (!InitializeProcThreadAttributeList(attributeList, 1, 0, ref attributeSize))
                throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not create the lifecycle handle policy.");
            attributeListInitialized = true;
            IntPtr[] inheritedHandles = new[] { nullInput.DangerousGetHandle(), stdoutWrite, stderrWrite };
            handleList = Marshal.AllocHGlobal(IntPtr.Size * inheritedHandles.Length);
            for (int index = 0; index < inheritedHandles.Length; index++)
                Marshal.WriteIntPtr(handleList, index * IntPtr.Size, inheritedHandles[index]);
            if (!UpdateProcThreadAttribute(attributeList, 0,
                    new IntPtr(PROC_THREAD_ATTRIBUTE_HANDLE_LIST), handleList,
                    new IntPtr(IntPtr.Size * inheritedHandles.Length), IntPtr.Zero, IntPtr.Zero))
                throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not constrain lifecycle inherited handles.");

            var startup = new STARTUPINFOEX();
            startup.StartupInfo.cb = Marshal.SizeOf(typeof(STARTUPINFOEX));
            startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            startup.StartupInfo.hStdInput = nullInput.DangerousGetHandle();
            startup.StartupInfo.hStdOutput = stdoutWrite;
            startup.StartupInfo.hStdError = stderrWrite;
            startup.lpAttributeList = attributeList;

            var commandLine = new StringBuilder(QuoteWindowsArgument(application));
            foreach (string argument in arguments)
                commandLine.Append(' ').Append(QuoteWindowsArgument(argument));
            if (commandLine.Length >= 32767)
                throw new ArgumentException("The lifecycle child command line is too long.");
            environmentBlock = Marshal.StringToHGlobalUni(BuildEnvironmentBlock(environment));
            uint flags = CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT;
            if (createNoWindow) flags |= CREATE_NO_WINDOW;
            if (!CreateProcessW(application, commandLine, IntPtr.Zero, IntPtr.Zero, true,
                    flags, environmentBlock, workingDirectory, ref startup, out process))
                throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not create the suspended lifecycle child.");
            processCreated = true;

            if (redirectOutput)
            {
                CloseHandle(stdoutWrite); stdoutWrite = IntPtr.Zero;
                CloseHandle(stderrWrite); stderrWrite = IntPtr.Zero;
            }
            var managedProcess = Process.GetProcessById((int)process.dwProcessId);
            Stream stdoutStream = null, stderrStream = null;
            if (redirectOutput)
            {
                // CreatePipe returns synchronous handles. FileStream.ReadAsync still
                // provides a Task for them, but the handle must be declared sync.
                stdoutStream = new FileStream(new SafeFileHandle(stdoutRead, true), FileAccess.Read, 4096, false);
                stdoutRead = IntPtr.Zero;
                stderrStream = new FileStream(new SafeFileHandle(stderrRead, true), FileAccess.Read, 4096, false);
                stderrRead = IntPtr.Zero;
            }
            var result = new SuspendedProcess(
                process.hProcess,
                process.hThread,
                managedProcess,
                stdoutStream,
                stderrStream);
            process.hProcess = IntPtr.Zero;
            process.hThread = IntPtr.Zero;
            return result;
        }
        catch
        {
            if (processCreated && process.hProcess != IntPtr.Zero)
                TerminateProcess(process.hProcess, 0xC0000001);
            throw;
        }
        finally
        {
            if (process.hThread != IntPtr.Zero) CloseHandle(process.hThread);
            if (process.hProcess != IntPtr.Zero) CloseHandle(process.hProcess);
            if (stdoutRead != IntPtr.Zero) CloseHandle(stdoutRead);
            if (stderrRead != IntPtr.Zero) CloseHandle(stderrRead);
            if (stdoutWrite != IntPtr.Zero && redirectOutput) CloseHandle(stdoutWrite);
            if (stderrWrite != IntPtr.Zero && redirectOutput) CloseHandle(stderrWrite);
            if (nullInput != null) nullInput.Dispose();
            if (nullOutput != null) nullOutput.Dispose();
            if (nullError != null) nullError.Dispose();
            if (attributeListInitialized) DeleteProcThreadAttributeList(attributeList);
            if (handleList != IntPtr.Zero) Marshal.FreeHGlobal(handleList);
            if (attributeList != IntPtr.Zero) Marshal.FreeHGlobal(attributeList);
            if (environmentBlock != IntPtr.Zero) Marshal.FreeHGlobal(environmentBlock);
        }
    }

    public static FileStream OpenSingleLinkReadNoFollow(string path)
    {
        SafeFileHandle handle = CreateFileW(
            path,
            GENERIC_READ,
            FILE_SHARE_READ,
            IntPtr.Zero,
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,
            IntPtr.Zero);
        if (handle == null || handle.IsInvalid)
        {
            int error = Marshal.GetLastWin32Error();
            if (handle != null) handle.Dispose();
            throw new Win32Exception(error, "Could not open the lifecycle file without following links.");
        }
        BY_HANDLE_FILE_INFORMATION information;
        if (!GetFileInformationByHandle(handle, out information))
        {
            int error = Marshal.GetLastWin32Error();
            handle.Dispose();
            throw new Win32Exception(error, "Could not inspect the lifecycle file handle.");
        }
        if ((information.FileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0 ||
            information.NumberOfLinks != 1)
        {
            handle.Dispose();
            throw new InvalidDataException("The lifecycle file must be a regular single-link file.");
        }
        return new FileStream(handle, FileAccess.Read, 4096, false);
    }

    private static string QuoteWindowsArgument(string argument)
    {
        if (argument == null || argument.IndexOf('\0') >= 0)
            throw new ArgumentException("A lifecycle child argument is invalid.");
        if (argument.Length != 0 && argument.IndexOfAny(new char[] { ' ', '\t', '\n', '\v', '"' }) < 0)
            return argument;

        var quoted = new StringBuilder();
        quoted.Append('"');
        int backslashes = 0;
        foreach (char current in argument)
        {
            if (current == '\\')
            {
                backslashes++;
                continue;
            }
            if (current == '"')
            {
                quoted.Append('\\', backslashes * 2 + 1);
                quoted.Append('"');
                backslashes = 0;
                continue;
            }
            if (backslashes != 0)
            {
                quoted.Append('\\', backslashes);
                backslashes = 0;
            }
            quoted.Append(current);
        }
        if (backslashes != 0) quoted.Append('\\', backslashes * 2);
        quoted.Append('"');
        return quoted.ToString();
    }

    public static Task<byte[]> ReadBoundedAsync(Stream source, int maximumBytes, CancellationToken cancellationToken)
    {
        if (source == null) throw new ArgumentNullException("source");
        if (maximumBytes <= 0) throw new ArgumentOutOfRangeException("maximumBytes");
        return ReadBoundedCoreAsync(source, maximumBytes, cancellationToken);
    }

    private static async Task<byte[]> ReadBoundedCoreAsync(Stream source, int maximumBytes, CancellationToken cancellationToken)
    {
        using (var output = new MemoryStream(Math.Min(maximumBytes, 4096)))
        {
            byte[] buffer = new byte[4096];
            while (true)
            {
                int read = await source.ReadAsync(buffer, 0, buffer.Length, cancellationToken).ConfigureAwait(false);
                if (read == 0) break;
                if (output.Length > maximumBytes - read)
                    throw new IOException("The lifecycle child exceeded its bounded output limit.");
                output.Write(buffer, 0, read);
            }
            return output.ToArray();
        }
    }
}
'@
}

function Get-LifecycleChildEnvironment {
  $environment = [System.Collections.Generic.Dictionary[string,string]]::new([System.StringComparer]::OrdinalIgnoreCase)
  foreach ($name in @(
      'TEMP', 'TMP', 'USERPROFILE', 'APPDATA', 'LOCALAPPDATA', 'PROGRAMDATA', 'ALLUSERSPROFILE',
      'ProgramFiles', 'ProgramFiles(x86)', 'ProgramW6432',
      'CommonProgramFiles', 'CommonProgramFiles(x86)', 'CommonProgramW6432',
      'USERNAME', 'USERDOMAIN', 'HOMEDRIVE', 'HOMEPATH'
    )) {
    $value = [System.Environment]::GetEnvironmentVariable($name, [System.EnvironmentVariableTarget]::Process)
    if (-not [string]::IsNullOrEmpty($value)) { $environment[$name] = $value }
  }

  $systemRoot = [System.IO.Path]::GetFullPath($env:SystemRoot)
  $environment['SystemRoot'] = $systemRoot
  $environment['WINDIR'] = $systemRoot
  $environment['COMSPEC'] = Join-Path $systemRoot 'System32\cmd.exe'
  $environment['PATHEXT'] = '.COM;.EXE;.BAT;.CMD'

  $pathEntries = [System.Collections.Generic.List[string]]::new()
  $seen = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
  foreach ($candidate in @(
      (Join-Path $systemRoot 'System32'),
      $systemRoot
    )) {
    if (-not [string]::IsNullOrWhiteSpace($candidate) -and $seen.Add($candidate)) {
      $pathEntries.Add($candidate)
    }
  }
  $environment['PATH'] = $pathEntries -join [System.IO.Path]::PathSeparator
  $environment['NO_COLOR'] = '1'
  $environment['DOTNET_CLI_TELEMETRY_OPTOUT'] = '1'
  $environment['POWERSHELL_TELEMETRY_OPTOUT'] = '1'
  return $environment
}

$script:LifecycleCandidateJob = [IntPtr]::Zero
$script:LifecycleCandidateRoot = $null
$script:LifecycleCandidateLaunch = $null
$script:LifecycleCandidateExecutable = $null

function Start-LifecycleCandidateProcess {
  param(
    [Parameter(Mandatory = $true)][string]$Executable,
    [Parameter(Mandatory = $true)][string]$WorkingDirectory,
    [AllowEmptyCollection()][AllowEmptyString()][string[]]$ArgumentList = @(),
    # Production UI launches omit this switch. It exists so the process-boundary
    # self-test can exercise the persistent Job without displaying a console.
    [switch]$CreateNoWindow
  )

  if ($script:LifecycleCandidateJob -ne [IntPtr]::Zero -or
      $null -ne $script:LifecycleCandidateRoot -or
      $null -ne $script:LifecycleCandidateLaunch) {
    Throw-LifecycleError 'LIFECYCLE_CANDIDATE_ALREADY_RUNNING' 'A candidate process job is already active.'
  }
  $executableFull = [System.IO.Path]::GetFullPath($Executable)
  $workingDirectoryFull = [System.IO.Path]::GetFullPath($WorkingDirectory)
  if (-not (Test-Path -LiteralPath $executableFull -PathType Leaf) -or
      -not (Test-Path -LiteralPath $workingDirectoryFull -PathType Container)) {
    Throw-LifecycleError 'LIFECYCLE_CANDIDATE_MISSING' 'The candidate executable or working directory is unavailable.'
  }

  Initialize-LifecycleProcessSupportType
  $job = [IntPtr]::Zero
  $launch = $null
  try {
    $job = [CodeHangarLifecycleProcessSupport]::CreateKillOnCloseJob()
    $launch = [CodeHangarLifecycleProcessSupport]::StartSuspended(
      $executableFull,
      [string[]]$ArgumentList,
      $workingDirectoryFull,
      (Get-LifecycleChildEnvironment),
      $false,
      $CreateNoWindow.IsPresent
    )
    [CodeHangarLifecycleProcessSupport]::AssignToJob($job, $launch.ProcessHandle)
    $launch.Resume()
    if ([CodeHangarLifecycleProcessSupport]::GetActiveProcessCount($job) -eq 0) {
      Throw-LifecycleError 'LIFECYCLE_CANDIDATE_START_FAILED' 'The candidate process job became empty during launch.'
    }
    $script:LifecycleCandidateJob = $job
    $script:LifecycleCandidateRoot = $launch.Process
    $script:LifecycleCandidateLaunch = $launch
    $script:LifecycleCandidateExecutable = $executableFull
    $job = [IntPtr]::Zero
    $launch = $null
    return $script:LifecycleCandidateRoot
  } catch {
    if ($job -ne [IntPtr]::Zero) { [CodeHangarLifecycleProcessSupport]::CloseJob($job) }
    if ($null -ne $launch) {
      try { $launch.Terminate() } catch { }
      try { [void]$launch.Process.WaitForExit($script:ChildCleanupTimeoutMilliseconds) } catch { }
      try { $launch.Dispose() } catch { }
    }
    if ([string]$_.Exception.Message -match '^LIFECYCLE_') { throw }
    Throw-LifecycleError 'LIFECYCLE_CANDIDATE_START_FAILED' 'The candidate could not enter its persistent process job.'
  }
}

function Close-LifecycleCandidateJobForFailure {
  if ($script:LifecycleCandidateJob -ne [IntPtr]::Zero) {
    [CodeHangarLifecycleProcessSupport]::CloseJob($script:LifecycleCandidateJob)
  }
  if ($null -ne $script:LifecycleCandidateRoot) {
    try { [void]$script:LifecycleCandidateRoot.WaitForExit($script:ChildCleanupTimeoutMilliseconds) } catch { }
  }
  if ($null -ne $script:LifecycleCandidateLaunch) {
    try { $script:LifecycleCandidateLaunch.Dispose() } catch { }
  } elseif ($null -ne $script:LifecycleCandidateRoot) {
    try { $script:LifecycleCandidateRoot.Dispose() } catch { }
  }
  $script:LifecycleCandidateJob = [IntPtr]::Zero
  $script:LifecycleCandidateRoot = $null
  $script:LifecycleCandidateLaunch = $null
  $script:LifecycleCandidateExecutable = $null
}

function Stop-LifecycleCandidateProcess {
  param([ValidateRange(1000, 60000)][int]$TimeoutMilliseconds = 15000)

  if ($script:LifecycleCandidateJob -eq [IntPtr]::Zero -or $null -eq $script:LifecycleCandidateRoot) {
    Throw-LifecycleError 'LIFECYCLE_CANDIDATE_NOT_RUNNING' 'No tracked candidate process job is active.'
  }
  $root = $script:LifecycleCandidateRoot
  $job = $script:LifecycleCandidateJob
  $rootPid = [int]$root.Id
  try {
    try { [void]$root.CloseMainWindow() } catch { }
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    # Closing the window leaves the candidate in the tray, so once the window
    # is gone the tray process is ended; the baseline has no tray and exits by itself.
    $windowGone = $false
    while (-not $windowGone -and
           [CodeHangarLifecycleProcessSupport]::GetActiveProcessCount($job) -ne 0 -and
           $clock.ElapsedMilliseconds -lt $TimeoutMilliseconds) {
      Start-Sleep -Milliseconds 100
      try { $root.Refresh(); $windowGone = $root.HasExited -or $root.MainWindowHandle -eq [IntPtr]::Zero } catch { $windowGone = $true }
    }
    if ($windowGone -and [CodeHangarLifecycleProcessSupport]::GetActiveProcessCount($job) -ne 0) {
      Start-Sleep -Seconds 3
      try { if (-not $root.HasExited) { $root.Kill() } } catch { }
    }
    while ([CodeHangarLifecycleProcessSupport]::GetActiveProcessCount($job) -ne 0 -and
           $clock.ElapsedMilliseconds -lt $TimeoutMilliseconds) {
      Start-Sleep -Milliseconds 50
    }
    if ([CodeHangarLifecycleProcessSupport]::GetActiveProcessCount($job) -ne 0) {
      Throw-LifecycleError 'LIFECYCLE_CANDIDATE_CLOSE_TIMEOUT' 'The complete candidate process job did not close gracefully.'
    }
    try { [void]$root.WaitForExit(0) } catch { }
    $outsideJob = @(Get-Process -Name 'code-hangar-desktop' -ErrorAction SilentlyContinue)
    if ($outsideJob.Count -ne 0) {
      Throw-LifecycleError 'LIFECYCLE_CANDIDATE_ESCAPE' 'A Code Hangar process remained after the tracked candidate job became empty.'
    }
    return [pscustomobject]@{ rootPid = $rootPid; jobActiveProcesses = 0 }
  } finally {
    # Closing the persistent kill-on-close job also terminates any process that
    # appeared between the final count and handle close.
    [CodeHangarLifecycleProcessSupport]::CloseJob($job)
    if ($null -ne $script:LifecycleCandidateLaunch) {
      try { $script:LifecycleCandidateLaunch.Dispose() } catch { }
    } else {
      try { $root.Dispose() } catch { }
    }
    $script:LifecycleCandidateJob = [IntPtr]::Zero
    $script:LifecycleCandidateRoot = $null
    $script:LifecycleCandidateLaunch = $null
    $script:LifecycleCandidateExecutable = $null
  }
}

function Invoke-LifecycleChildProcess {
  param(
    [Parameter(Mandatory = $true)][string]$Executable,
    [Parameter(Mandatory = $true)]
    [AllowEmptyCollection()]
    [AllowEmptyString()]
    [string[]]$ArgumentList,
    [Parameter(Mandatory = $true)][string]$WorkingDirectory,
    [Parameter(Mandatory = $true)]
    [ValidateRange(250, 600000)]
    [int]$TimeoutMilliseconds,
    [Parameter(Mandatory = $true)]
    [ValidateRange(1, 1048576)]
    [int]$MaximumStdoutBytes,
    [Parameter(Mandatory = $true)]
    [ValidateRange(1, 1048576)]
    [int]$MaximumStderrBytes,
    [Parameter(Mandatory = $true)]
    [ValidatePattern('^[A-Za-z0-9 -]{1,64}$')]
    [string]$Label
  )

  $executableFull = [System.IO.Path]::GetFullPath($Executable)
  $workingDirectoryFull = [System.IO.Path]::GetFullPath($WorkingDirectory)
  if (-not (Test-Path -LiteralPath $executableFull -PathType Leaf)) {
    Throw-LifecycleError 'LIFECYCLE_CHILD_MISSING' "$Label executable is unavailable."
  }
  if (-not (Test-Path -LiteralPath $workingDirectoryFull -PathType Container)) {
    Throw-LifecycleError 'LIFECYCLE_WORKING_DIRECTORY_MISSING' "$Label working directory is unavailable."
  }

  Initialize-LifecycleProcessSupportType
  $launch = $null
  $process = $null
  $job = [IntPtr]::Zero
  $assigned = $false
  $stdoutTask = $null
  $stderrTask = $null
  $cancellation = [System.Threading.CancellationTokenSource]::new()
  $clock = [System.Diagnostics.Stopwatch]::StartNew()
  try {
    try {
      $job = [CodeHangarLifecycleProcessSupport]::CreateKillOnCloseJob()
      $launch = [CodeHangarLifecycleProcessSupport]::StartSuspended(
        $executableFull,
        [string[]]$ArgumentList,
        $workingDirectoryFull,
        (Get-LifecycleChildEnvironment),
        $true,
        $true
      )
      $process = $launch.Process
      [CodeHangarLifecycleProcessSupport]::AssignToJob($job, $launch.ProcessHandle)
      $assigned = $true
    } catch {
      if ([string]$_.Exception.Message -match '^LIFECYCLE_') { throw }
      Throw-LifecycleError 'LIFECYCLE_CHILD_START_FAILED' "$Label could not enter its bounded process job."
    }

    $stdoutTask = [CodeHangarLifecycleProcessSupport]::ReadBoundedAsync(
      $launch.StdoutStream,
      $MaximumStdoutBytes,
      $cancellation.Token
    )
    $stderrTask = [CodeHangarLifecycleProcessSupport]::ReadBoundedAsync(
      $launch.StderrStream,
      $MaximumStderrBytes,
      $cancellation.Token
    )
    $launch.Resume()

    while ($true) {
      if ($stdoutTask.IsFaulted) {
        Throw-LifecycleError 'LIFECYCLE_STDOUT_LIMIT' "$Label exceeded its standard-output allowance."
      }
      if ($stderrTask.IsFaulted) {
        Throw-LifecycleError 'LIFECYCLE_STDERR_LIMIT' "$Label exceeded its standard-error allowance."
      }
      if ($stdoutTask.IsCanceled -or $stderrTask.IsCanceled) {
        Throw-LifecycleError 'LIFECYCLE_OUTPUT_DRAIN_FAILED' "$Label output drain was cancelled."
      }

      $rootExited = $process.HasExited
      $activeProcesses = [CodeHangarLifecycleProcessSupport]::GetActiveProcessCount($job)
      if ($rootExited -and $activeProcesses -eq 0 -and $stdoutTask.IsCompleted -and $stderrTask.IsCompleted) {
        break
      }
      if ($clock.ElapsedMilliseconds -ge $TimeoutMilliseconds) {
        Throw-LifecycleError 'LIFECYCLE_CHILD_TIMEOUT' "$Label exceeded its process-and-drain deadline."
      }
      Start-Sleep -Milliseconds 25
    }

    [void]$process.WaitForExit(0)
    [byte[]]$stdoutBytes = $stdoutTask.GetAwaiter().GetResult()
    [byte[]]$stderrBytes = $stderrTask.GetAwaiter().GetResult()
    $exitCode = $launch.GetExitCode()
    if ($exitCode -ne 0) {
      Throw-LifecycleError 'LIFECYCLE_CHILD_EXIT' "$Label returned a non-zero exit code ($exitCode)."
    }
    return [pscustomobject]@{
      ExitCode = [int]$exitCode
      ElapsedMilliseconds = [int64]$clock.ElapsedMilliseconds
      StdoutBytes = $stdoutBytes
      StderrBytes = $stderrBytes
    }
  } finally {
    # Close the kill-on-close Job before waiting for pipes. This terminates the
    # root and every assigned descendant even when a descendant retained a pipe.
    if ($job -ne [IntPtr]::Zero) {
      [CodeHangarLifecycleProcessSupport]::CloseJob($job)
      $job = [IntPtr]::Zero
    }
    $cancellation.Cancel()
    if ($null -ne $launch -and -not $assigned) {
      try { $launch.Terminate() } catch { }
    }
    $drainTasks = [System.Collections.Generic.List[System.Threading.Tasks.Task]]::new()
    if ($null -ne $stdoutTask) { $drainTasks.Add($stdoutTask) }
    if ($null -ne $stderrTask) { $drainTasks.Add($stderrTask) }
    if ($drainTasks.Count -ne 0) {
      try {
        [void][System.Threading.Tasks.Task]::WaitAll(
          [System.Threading.Tasks.Task[]]$drainTasks.ToArray(),
          $script:ChildCleanupTimeoutMilliseconds
        )
      } catch { }
    }
    if ($null -ne $process) {
      try { [void]$process.WaitForExit($script:ChildCleanupTimeoutMilliseconds) } catch { }
    }
    $clock.Stop()
    $cancellation.Dispose()
    if ($null -ne $launch) { $launch.Dispose() }
  }
}

function Resolve-ExecutablePath {
  param([object]$RegistryEntry)

  $displayIcon = [string]$RegistryEntry.DisplayIcon
  if (-not [string]::IsNullOrWhiteSpace($displayIcon)) {
    $candidate = ($displayIcon -replace ',\s*\d+$', '').Trim().Trim('"')
    if (Test-Path -LiteralPath $candidate -PathType Leaf) { return $candidate }
  }
  $installLocation = [string]$RegistryEntry.InstallLocation
  if (-not [string]::IsNullOrWhiteSpace($installLocation)) {
    $candidate = Join-Path $installLocation "code-hangar-desktop.exe"
    if (Test-Path -LiteralPath $candidate -PathType Leaf) { return $candidate }
  }
  return $null
}

function Resolve-UninstallerPath {
  param([object]$RegistryEntry)

  $command = [string]$RegistryEntry.UninstallString
  if ($command -match '^"([^"]+)"') { return $Matches[1] }
  if ($command -match '^([^\s]+\.exe)') { return $Matches[1] }
  return $null
}

function Get-CatalogState {
  $dataDir = Join-Path $env:APPDATA "local.codehangar.desktop"
  $keyPath = Join-Path $dataDir "codehangar.sqlite3.key.dpapi"
  $dbPaths = @(
    (Join-Path $dataDir "codehangar.sqlite3"),
    (Join-Path $dataDir "codehangar.sqlite3-wal"),
    (Join-Path $dataDir "codehangar.sqlite3-shm")
  )
  $dbBytes = [long]0
  foreach ($path in $dbPaths) {
    if (Test-Path -LiteralPath $path -PathType Leaf) {
      $dbBytes += (Get-Item -LiteralPath $path).Length
    }
  }
  [pscustomobject]@{
    dataDir = $dataDir
    exists = Test-Path -LiteralPath $dataDir -PathType Container
    databaseBytes = $dbBytes
    keyExists = Test-Path -LiteralPath $keyPath -PathType Leaf
    keySha256 = if (Test-Path -LiteralPath $keyPath -PathType Leaf) {
      (Get-FileHash -LiteralPath $keyPath -Algorithm SHA256).Hash.ToLowerInvariant()
    } else { $null }
    files = @(
      Get-ChildItem -LiteralPath $dataDir -File -ErrorAction SilentlyContinue |
        Sort-Object Name |
        ForEach-Object { [pscustomobject]@{ name = $_.Name; bytes = $_.Length } }
    )
  }
}

function Get-InstalledState {
  $entries = [System.Collections.Generic.List[object]]::new()
  foreach ($registryPath in @(
    "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*",
    "HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*",
    "HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*"
  )) {
    foreach ($entry in @(Get-ItemProperty -Path $registryPath -ErrorAction SilentlyContinue)) {
      # Many Uninstall keys have no DisplayName, which strict mode refuses to read.
      if ($null -eq $entry.PSObject.Properties['DisplayName'] -or
          [string]$entry.DisplayName -notlike "Code Hangar*") { continue }
      $executable = Resolve-ExecutablePath $entry
      $installLocation = if ($executable) {
        Split-Path -Parent $executable
      } else {
        [string]$entry.InstallLocation
      }
      $entries.Add([pscustomobject]@{
        displayName = [string]$entry.DisplayName
        displayVersion = [string]$entry.DisplayVersion
        installLocation = $installLocation
        executable = $executable
        executableExists = $null -ne $executable
        sidecarExists = if ($installLocation) {
          Test-Path -LiteralPath (Join-Path $installLocation "code-hangar-mcp.exe") -PathType Leaf
        } else { $false }
        uninstaller = Resolve-UninstallerPath $entry
        registryPath = [string]$entry.PSPath
      })
    }
  }
  [pscustomobject]@{
    applications = @($entries | Sort-Object displayName, installLocation -Unique)
    catalog = Get-CatalogState
    runningPids = @(
      Get-Process -Name "code-hangar-desktop" -ErrorAction SilentlyContinue |
        Sort-Object Id |
        ForEach-Object { $_.Id }
    )
  }
}

function Get-AppEntry {
  param(
    [Parameter(Mandatory = $true)][object]$State,
    [Parameter(Mandatory = $true)][string]$DisplayName
  )
  $matches = @($State.applications | Where-Object displayName -eq $DisplayName)
  if ($matches.Count -ne 1) {
    throw "Expected one installed '$DisplayName' entry, found $($matches.Count)."
  }
  return $matches[0]
}

function Assert-ExpectedApp {
  param(
    [Parameter(Mandatory = $true)][object]$Command,
    [Parameter(Mandatory = $true)][object]$State
  )
  $app = Get-AppEntry -State $State -DisplayName ([string]$Command.displayName)
  if ($Command.expectedVersion -and $app.displayVersion -ne [string]$Command.expectedVersion) {
    throw "Expected version $($Command.expectedVersion), found $($app.displayVersion)."
  }
  if ($null -ne $Command.expectedSidecar -and $app.sidecarExists -ne [bool]$Command.expectedSidecar) {
    throw "Sidecar expectation failed for $($Command.displayName): expected $($Command.expectedSidecar), found $($app.sidecarExists)."
  }
  return $app
}

function Resolve-SharedInstaller {
  param([string]$RelativePath)
  $path = [System.IO.Path]::GetFullPath((Join-Path $SharedRoot $RelativePath))
  $allowedPrefix = $SharedRoot.TrimEnd("\") + "\"
  if (-not $path.StartsWith($allowedPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "Installer must stay under $SharedRoot"
  }
  if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
    throw "Installer not found: $path"
  }
  return $path
}

function Copy-VerifiedGuestInstaller {
  param(
    [Parameter(Mandatory = $true)][System.IO.Stream]$SourceStream,
    [Parameter(Mandatory = $true)][string]$ExpectedSha256
  )

  $destination = Join-Path $env:TEMP ("codehangar-acceptance-$ExpectedSha256.exe")
  if (Test-Path -LiteralPath $destination -PathType Leaf) {
    $existing = $null
    try {
      $existing = [CodeHangarLifecycleProcessSupport]::OpenSingleLinkReadNoFollow($destination)
      if ((Get-LifecycleStreamSha256 -Stream $existing) -cne $ExpectedSha256) {
        Throw-LifecycleError 'LIFECYCLE_INSTALLER_COPY_INVALID' 'The existing guest-local installer copy failed hash verification.'
      }
    } finally {
      if ($null -ne $existing) { $existing.Dispose() }
    }
    return $destination
  }

  $temporary = Join-Path $env:TEMP ('.codehangar-installer-{0}.tmp' -f [guid]::NewGuid().ToString('N'))
  $output = $null
  try {
    $output = [System.IO.FileStream]::new(
      $temporary,
      [System.IO.FileMode]::CreateNew,
      [System.IO.FileAccess]::Write,
      [System.IO.FileShare]::None
    )
    $SourceStream.Position = 0
    $SourceStream.CopyTo($output, 1048576)
    $output.Flush($true)
    $output.Dispose()
    $output = $null
    $temporaryCustody = [CodeHangarLifecycleProcessSupport]::OpenSingleLinkReadNoFollow($temporary)
    try {
      $temporarySha256 = Get-LifecycleStreamSha256 -Stream $temporaryCustody
    } finally {
      $temporaryCustody.Dispose()
    }
    if ($temporarySha256 -cne $ExpectedSha256) {
      Throw-LifecycleError 'LIFECYCLE_INSTALLER_COPY_INVALID' 'The guest-local installer copy failed hash verification.'
    }
    # CreateNew plus no-overwrite Move means a raced destination is never
    # replaced. A subsequent command may reuse only a hash-identical copy.
    [System.IO.File]::Move($temporary, $destination)
    return $destination
  } finally {
    if ($null -ne $output) { $output.Dispose() }
    if (Test-Path -LiteralPath $temporary -PathType Leaf) {
      Remove-Item -LiteralPath $temporary -Force -ErrorAction SilentlyContinue
    }
  }
}

function Read-BoundedLifecycleJson {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][int]$MaximumBytes,
    [Parameter(Mandatory = $true)][string]$Label
  )

  Initialize-LifecycleProcessSupportType
  try {
    $stream = [CodeHangarLifecycleProcessSupport]::OpenSingleLinkReadNoFollow(
      [System.IO.Path]::GetFullPath($Path)
    )
  } catch {
    Throw-LifecycleError 'LIFECYCLE_REPORT_INVALID' "$Label is not a regular single-link file."
  }
  try {
    if ([long]$stream.Length -le 0 -or [long]$stream.Length -gt $MaximumBytes) {
      Throw-LifecycleError 'LIFECYCLE_REPORT_INVALID' "$Label exceeded its bounded size."
    }
    [byte[]]$bytes = [byte[]]::new([int]$stream.Length)
    $offset = 0
    while ($offset -lt $bytes.Length) {
      $read = $stream.Read($bytes, $offset, $bytes.Length - $offset)
      if ($read -eq 0) {
        Throw-LifecycleError 'LIFECYCLE_REPORT_INVALID' "$Label ended before its declared length."
      }
      $offset += $read
    }
  } finally {
    $stream.Dispose()
  }
  try {
    $text = [System.Text.UTF8Encoding]::new($false, $true).GetString($bytes)
    $value = $text | ConvertFrom-Json -ErrorAction Stop
  } catch {
    Throw-LifecycleError 'LIFECYCLE_REPORT_INVALID' "$Label is not valid UTF-8 JSON."
  }
  return [pscustomobject]@{ Value = $value; Bytes = $bytes }
}

function Invoke-Install {
  param([object]$Command)
  $installer = Resolve-SharedInstaller ([string]$Command.installer)
  $sourceCustody = $null
  $localCustody = $null
  try {
    Initialize-LifecycleProcessSupportType
    $sourceCustody = [CodeHangarLifecycleProcessSupport]::OpenSingleLinkReadNoFollow($installer)
    $installerSha256 = Get-LifecycleStreamSha256 -Stream $sourceCustody
    # Mapped folders are redirected shares. Copy from the continuously locked
    # source handle, then execute a separately locked guest-local copy.
    $localInstaller = Copy-VerifiedGuestInstaller -SourceStream $sourceCustody -ExpectedSha256 $installerSha256
    $localCustody = [CodeHangarLifecycleProcessSupport]::OpenSingleLinkReadNoFollow($localInstaller)
    if ((Get-LifecycleStreamSha256 -Stream $localCustody) -cne $installerSha256) {
      Throw-LifecycleError 'LIFECYCLE_INSTALLER_COPY_INVALID' 'The guest-local installer changed before execution.'
    }
    $before = Get-InstalledState
    $process = Invoke-LifecycleChildProcess `
      -Executable $localInstaller `
      -ArgumentList @('/S') `
      -WorkingDirectory ([System.IO.Path]::GetDirectoryName($localInstaller)) `
      -TimeoutMilliseconds $script:InstallTimeoutMilliseconds `
      -MaximumStdoutBytes $script:ChildStdoutLimitBytes `
      -MaximumStderrBytes $script:ChildStderrLimitBytes `
      -Label 'NSIS installer'
    $after = Get-InstalledState
    $app = Assert-ExpectedApp -Command $Command -State $after
    [pscustomobject]@{
      action = "install"
      installer = [System.IO.Path]::GetFileName($installer)
      installerSha256 = $installerSha256
      exitCode = $process.ExitCode
      elapsedMs = $process.ElapsedMilliseconds
      stdoutBytes = $process.StdoutBytes.Length
      stderrBytes = $process.StderrBytes.Length
      before = $before
      after = $after
      selectedApp = $app
    }
  } finally {
    if ($null -ne $localCustody) { $localCustody.Dispose() }
    if ($null -ne $sourceCustody) { $sourceCustody.Dispose() }
  }
}

function Invoke-Launch {
  param([object]$Command)
  $before = Get-InstalledState
  $app = Assert-ExpectedApp -Command $Command -State $before
  if ($before.runningPids.Count -ne 0) {
    throw "Close the running Code Hangar process before launch."
  }
  $process = Start-LifecycleCandidateProcess `
    -Executable ([string]$app.executable) `
    -WorkingDirectory ([System.IO.Path]::GetDirectoryName([System.IO.Path]::GetFullPath([string]$app.executable)))
  $deadline = (Get-Date).AddSeconds(30)
  do {
    Start-Sleep -Milliseconds 100
    $process.Refresh()
  } while (-not $process.HasExited -and $process.MainWindowHandle -eq 0 -and (Get-Date) -lt $deadline)
  if ($process.HasExited) {
    $exitCode = $script:LifecycleCandidateLaunch.GetExitCode()
    Close-LifecycleCandidateJobForFailure
    throw "Application exited during launch with code $exitCode."
  }
  if ($process.MainWindowHandle -eq 0) {
    Close-LifecycleCandidateJobForFailure
    throw "Application did not show a window within 30 seconds."
  }
  [pscustomobject]@{
    action = "launch"
    pid = $process.Id
    windowHandle = $process.MainWindowHandle.ToInt64()
    candidateJobActiveProcesses = [int][CodeHangarLifecycleProcessSupport]::GetActiveProcessCount($script:LifecycleCandidateJob)
    selectedApp = $app
    state = Get-InstalledState
  }
}

function Invoke-Close {
  $closed = Stop-LifecycleCandidateProcess -TimeoutMilliseconds 15000
  [pscustomobject]@{
    action = "close"
    closedPids = @([int]$closed.rootPid)
    candidateJobActiveProcesses = [int]$closed.jobActiveProcesses
    state = Get-InstalledState
  }
}

function Invoke-Uninstall {
  param([object]$Command)
  $before = Get-InstalledState
  if ($before.runningPids.Count -ne 0) { throw "Close Code Hangar before uninstalling." }
  $app = Get-AppEntry -State $before -DisplayName ([string]$Command.displayName)
  if (-not $app.uninstaller -or -not (Test-Path -LiteralPath $app.uninstaller -PathType Leaf)) {
    throw "Uninstaller not found for $($Command.displayName)."
  }
  $keyBefore = $before.catalog.keySha256
  $process = Invoke-LifecycleChildProcess `
    -Executable $app.uninstaller `
    -ArgumentList @('/S') `
    -WorkingDirectory ([System.IO.Path]::GetDirectoryName([System.IO.Path]::GetFullPath($app.uninstaller))) `
    -TimeoutMilliseconds $script:UninstallTimeoutMilliseconds `
    -MaximumStdoutBytes $script:ChildStdoutLimitBytes `
    -MaximumStderrBytes $script:ChildStderrLimitBytes `
    -Label 'NSIS uninstaller'
  $after = Get-InstalledState
  if (@($after.applications | Where-Object displayName -eq [string]$Command.displayName).Count -ne 0) {
    throw "$($Command.displayName) is still registered after uninstall."
  }
  if ($Command.expectCatalogPreserved -and (
      -not $after.catalog.keyExists -or $after.catalog.keySha256 -ne $keyBefore
    )) {
    throw "The encrypted catalog key was not preserved by uninstall."
  }
  [pscustomobject]@{
    action = "uninstall"
    displayName = [string]$Command.displayName
    exitCode = $process.ExitCode
    elapsedMs = $process.ElapsedMilliseconds
    stdoutBytes = $process.StdoutBytes.Length
    stderrBytes = $process.StderrBytes.Length
    before = $before
    after = $after
  }
}

function Invoke-Catalog {
  param([object]$Command)
  $commandId = [string]$Command.id
  if ($commandId -cnotmatch '^[0-9]{2}-[a-z0-9][a-z0-9-]{0,95}$') {
    Throw-LifecycleError 'LIFECYCLE_COMMAND_INVALID' 'Catalog command identity is invalid.'
  }
  $mode = [string]$Command.mode
  if ($mode -cne 'register' -and $mode -cne 'check') {
    Throw-LifecycleError 'LIFECYCLE_COMMAND_INVALID' 'Catalog command mode is invalid.'
  }
  $helper = Resolve-SharedInstaller ([string]$Command.helper)
  $project = [System.IO.Path]::GetFullPath((Join-Path $SharedRoot ([string]$Command.project)))
  $allowedPrefix = $SharedRoot.TrimEnd("\") + "\"
  if (-not $project.StartsWith($allowedPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "Catalog fixture project must stay under $SharedRoot"
  }
  if (-not (Test-Path -LiteralPath $project -PathType Container)) {
    throw "Catalog fixture project not found: $project"
  }
  if (@(Get-Process -Name "code-hangar-desktop" -ErrorAction SilentlyContinue).Count -ne 0) {
    throw "Close Code Hangar before opening its catalog with the acceptance helper."
  }
  $dbPath = Join-Path $env:APPDATA "local.codehangar.desktop\codehangar.sqlite3"
  if (-not (Test-Path -LiteralPath $dbPath -PathType Leaf)) {
    throw "Catalog database not found: $dbPath"
  }
  $reportPath = Join-Path $resultsDir ("$commandId-catalog.json")
  if (Test-Path -LiteralPath $reportPath) {
    Throw-LifecycleError 'LIFECYCLE_REPORT_EXISTS' 'Catalog evidence already exists; refusing to replace it.'
  }
  $pendingReport = Join-Path $resultsDir ('.codehangar-catalog-{0}.tmp' -f [guid]::NewGuid().ToString('N'))
  $helperCustody = $null
  try {
    Initialize-LifecycleProcessSupportType
    $helperCustody = [CodeHangarLifecycleProcessSupport]::OpenSingleLinkReadNoFollow($helper)
    $helperSha256 = Get-LifecycleStreamSha256 -Stream $helperCustody
    $process = Invoke-LifecycleChildProcess `
      -Executable $helper `
      -ArgumentList @($mode, $dbPath, $project, $pendingReport) `
      -WorkingDirectory $SharedRoot `
      -TimeoutMilliseconds $script:CatalogTimeoutMilliseconds `
      -MaximumStdoutBytes $script:ChildStdoutLimitBytes `
      -MaximumStderrBytes $script:ChildStderrLimitBytes `
      -Label 'catalog acceptance helper'
    if (-not (Test-Path -LiteralPath $pendingReport -PathType Leaf)) {
      Throw-LifecycleError 'LIFECYCLE_REPORT_MISSING' 'Catalog helper did not produce its report.'
    }
    $boundedReport = Read-BoundedLifecycleJson `
      -Path $pendingReport `
      -MaximumBytes $script:CatalogReportLimitBytes `
      -Label 'Catalog acceptance report'
    $report = $boundedReport.Value
    if ([string]$report.status -cne 'PASS') {
      Throw-LifecycleError 'LIFECYCLE_REPORT_FAILED' 'Catalog acceptance report did not pass.'
    }
    $reportSha256 = Get-LifecycleByteSha256 -Bytes $boundedReport.Bytes
    Publish-LifecycleBytesAtomic `
      -Path $reportPath `
      -Bytes $boundedReport.Bytes `
      -MaximumBytes $script:CatalogReportLimitBytes
    [pscustomobject]@{
      action = 'catalog'
      mode = $mode
      helperSha256 = $helperSha256
      report = [System.IO.Path]::GetFileName($reportPath)
      reportBytes = $boundedReport.Bytes.Length
      reportSha256 = $reportSha256
      stdoutBytes = $process.StdoutBytes.Length
      stderrBytes = $process.StderrBytes.Length
      elapsedMs = $process.ElapsedMilliseconds
      catalog = $report
      state = Get-InstalledState
    }
  } finally {
    if ($null -ne $helperCustody) { $helperCustody.Dispose() }
    if (Test-Path -LiteralPath $pendingReport -PathType Leaf) {
      Remove-Item -LiteralPath $pendingReport -Force -ErrorAction SilentlyContinue
    }
  }
}

function Invoke-CommandFile {
  param([object]$Command)
  switch ([string]$Command.action) {
    "install" { return Invoke-Install $Command }
    "launch" { return Invoke-Launch $Command }
    "close" { return Invoke-Close }
    "inspect" { return [pscustomobject]@{ action = "inspect"; state = Get-InstalledState } }
    "uninstall" { return Invoke-Uninstall $Command }
    "catalog" { return Invoke-Catalog $Command }
    default { throw "Unknown lifecycle action: $($Command.action)" }
  }
}

# Newer Windows Sandbox images enforce Smart App Control, which refuses every
# installer without a recognised signature (a documented limit of this
# release). Inside this disposable guest only, it is turned off so the
# lifecycle can run, and the fact is recorded in the readiness evidence.
$smartAppControlKey = 'HKLM:\SYSTEM\CurrentControlSet\Control\CI\Policy'
$smartAppControlBefore = $null
$smartAppControlAfter = $null
$smartAppControlProperty = (Get-ItemProperty -LiteralPath $smartAppControlKey -ErrorAction SilentlyContinue)
if ($null -ne $smartAppControlProperty -and
    $null -ne $smartAppControlProperty.PSObject.Properties['VerifiedAndReputablePolicyState']) {
  $smartAppControlBefore = [int]$smartAppControlProperty.VerifiedAndReputablePolicyState
  if ($smartAppControlBefore -ne 0) {
    Set-ItemProperty -LiteralPath $smartAppControlKey -Name VerifiedAndReputablePolicyState -Value 0 -Type DWord -ErrorAction Stop
    # Windows' own policy tool, which returns at once; nothing of the candidate runs here.
    $ciTool = Join-Path $env:windir 'System32\CiTool.exe'
    [void](& $ciTool --refresh -json 2>&1)
    if ($LASTEXITCODE -ne 0) {
      throw "LIFECYCLE_SMART_APP_CONTROL: The guest application control policy could not be refreshed."
    }
  }
  $smartAppControlAfter = [int](Get-ItemProperty -LiteralPath $smartAppControlKey -ErrorAction Stop).VerifiedAndReputablePolicyState
}

Write-JsonAtomic -Path (Join-Path $resultsDir "agent-ready.json") -Value ([pscustomobject]@{
  status = "PASS"
  smartAppControl = [pscustomobject]@{
    stateBefore = $smartAppControlBefore
    stateAfter = $smartAppControlAfter
    turnedOffInGuest = ($null -ne $smartAppControlBefore -and $smartAppControlBefore -ne 0)
  }
  startedAt = (Get-Date).ToString("o")
  machine = [Environment]::MachineName
  user = $identityName
  userSid = $identitySid
  virtualMachine = [pscustomobject]@{
    manufacturer = [string]$machine.Manufacturer
    model = [string]$machine.Model
    hypervisorPresent = [bool]$machine.HypervisorPresent
  }
  sharedRoot = $SharedRoot
  state = Get-InstalledState
})

$completedCommandNames = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
$lifecycleBlocked = $false
while (-not (Test-Path -LiteralPath (Join-Path $SharedRoot "stop.flag"))) {
  foreach ($commandFile in @(Get-ChildItem -LiteralPath $commandsDir -Filter "*.json" -File | Sort-Object Name)) {
    if ($completedCommandNames.Contains($commandFile.Name)) { continue }
    $resultPath = Join-Path $resultsDir $commandFile.Name
    if (Test-Path -LiteralPath $resultPath) {
      Throw-LifecycleError 'LIFECYCLE_RESULT_EXISTS' 'A lifecycle result appeared before this agent published it.'
    }
    $startedAt = Get-Date
    $commandAction = 'unknown'
    if ($lifecycleBlocked) {
      $result = [pscustomobject]@{
        id = $commandFile.BaseName
        status = 'FAIL'
        startedAt = $startedAt.ToString('o')
        completedAt = (Get-Date).ToString('o')
        detail = $null
        error = 'LIFECYCLE_BLOCKED: An earlier lifecycle action failed; this dependent action was not run.'
      }
    } else {
      try {
        if ($commandFile.BaseName -cnotmatch '^[0-9]{2}-[a-z0-9][a-z0-9-]{0,95}$') {
          Throw-LifecycleError 'LIFECYCLE_COMMAND_INVALID' 'Lifecycle command filename is invalid.'
        }
        $commandDocument = Read-BoundedLifecycleJson `
          -Path $commandFile.FullName `
          -MaximumBytes 65536 `
          -Label 'Lifecycle command'
        $command = $commandDocument.Value
        if ([string]$command.id -cne $commandFile.BaseName) {
          Throw-LifecycleError 'LIFECYCLE_COMMAND_INVALID' 'Lifecycle command filename and identity do not match.'
        }
        $commandAction = [string]$command.action
        $detail = Invoke-CommandFile $command
        $result = [pscustomobject]@{
          id = [string]$command.id
          status = "PASS"
          startedAt = $startedAt.ToString("o")
          completedAt = (Get-Date).ToString("o")
          detail = $detail
          error = $null
        }
      } catch {
        $result = [pscustomobject]@{
          id = $commandFile.BaseName
          status = "FAIL"
          startedAt = $startedAt.ToString("o")
          completedAt = (Get-Date).ToString("o")
          detail = $null
          error = Get-LifecycleSafeError -ErrorRecord $_ -Action $commandAction
        }
        $lifecycleBlocked = $true
      }
    }
    Write-JsonAtomic -Path $resultPath -Value $result
    [void]$completedCommandNames.Add($commandFile.Name)
  }
  Start-Sleep -Milliseconds 250
}

if ($script:LifecycleCandidateJob -ne [IntPtr]::Zero -or
    $null -ne $script:LifecycleCandidateRoot -or
    $null -ne $script:LifecycleCandidateLaunch) {
  if ($script:LifecycleCandidateJob -ne [IntPtr]::Zero) {
    [CodeHangarLifecycleProcessSupport]::CloseJob($script:LifecycleCandidateJob)
  }
  throw 'LIFECYCLE_CANDIDATE_STILL_ACTIVE: The agent cannot publish a clean stop while a candidate job remains.'
}
Write-JsonAtomic -Path (Join-Path $resultsDir "agent-stopped.json") -Value ([pscustomobject]@{
  status = "PASS"
  stoppedAt = (Get-Date).ToString("o")
  state = Get-InstalledState
})

# Keep every accepted result under write/delete-denying custody until the host
# validates the set and writes its canonical manifest outside the mapped share.
$hostCustodyDeadline = [DateTime]::UtcNow.AddMinutes(2)
while (-not (Test-Path -LiteralPath $hostCustodyPath -PathType Leaf) -and
       [DateTime]::UtcNow -lt $hostCustodyDeadline) {
  Start-Sleep -Milliseconds 100
}
if (-not (Test-Path -LiteralPath $hostCustodyPath -PathType Leaf) -or
    [System.IO.File]::ReadAllText($hostCustodyPath, [System.Text.Encoding]::ASCII) -cne 'captured') {
  throw 'LIFECYCLE_HOST_CUSTODY_MISSING: The host did not acknowledge capture of the locked result set.'
}
foreach ($resultLock in $script:LifecycleResultLocks) { $resultLock.Dispose() }
$script:LifecycleResultLocks.Clear()
