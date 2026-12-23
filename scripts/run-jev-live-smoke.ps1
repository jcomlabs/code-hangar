[CmdletBinding(DefaultParameterSetName = 'Run')]
param(
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')]
  [string]$GateDirectory,
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')]
  [string]$ExpectedValidationReceiptSha256,
  [Parameter(ParameterSetName = 'Run')]
  [switch]$AcknowledgeSyntheticLiveCall,
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')]
  [ValidateRange(5, 300)]
  [int]$TimeoutSeconds,
  [Parameter(Mandatory = $true, ParameterSetName = 'Run')]
  [ValidateSet('TypeSafe', 'OpenRouter')]
  [string]$Provider,
  [Parameter(Mandatory = $true, ParameterSetName = 'Verify')]
  [switch]$Verify,
  [Parameter(Mandatory = $true, ParameterSetName = 'Verify')]
  [string]$ReceiptPath,
  [Parameter(ParameterSetName = 'Verify')]
  [switch]$RequireCurrentSource,
  [Parameter(Mandatory = $true, ParameterSetName = 'SelfTest')]
  [switch]$SelfTest
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$script:JevUtf8 = [Text.UTF8Encoding]::new($false, $true)
$script:JevLogName = 'jev-live-smoke.log'
$script:JevReceiptName = 'jev-live-receipt.json'
$script:JevValidationReceiptName = 'validation-receipt.json'
# Where Jev runs. Each provider has one fixed example (its own production entry, endpoint,
# model alias and credential slot) so a receipt can only prove the path it names. The Run
# action requires -Provider: the app's saved choice lives in the encrypted catalog and is not
# read here. Verify takes the provider from the receipt and re-derives everything else.
$script:JevProviderProfiles = [ordered]@{
  TypeSafe = [pscustomobject]@{
    name = 'TypeSafe'
    provider = 'typesafe'
    endpoint = 'https://api.typesafe.ai/v1/systemone'
    requestedModel = 'jev-latest'
    resolvedModelPattern = '^jev-[0-9]{1,4}(?:\.[0-9]{1,4})*(?:-[0-9]{8})?$'
    example = 'jev_typesafe_smoke'
    entry = 'AskedEntry::JevTypeSafe'
  }
  OpenRouter = [pscustomobject]@{
    name = 'OpenRouter'
    provider = 'openrouter'
    endpoint = 'https://openrouter.ai/api/alpha/decisions'
    requestedModel = '~typesafe/jev-latest'
    resolvedModelPattern = '^(?:typesafe/)?jev-[0-9]{1,4}(?:\.[0-9]{1,4})*(?:-[0-9]{8})?$'
    example = 'jev_openrouter_smoke'
    entry = 'AskedEntry::JevOpenRouter'
  }
}
$script:JevLiveOutputSchema = 'codehangar/jev-live-smoke/2'
$script:JevLiveFieldNames = @(
  'schema', 'provider', 'endpoint', 'requestedModel', 'resolvedModel', 'choice', 'confidence',
  'elapsedMs', 'synthetic', 'explicitSend', 'mutationCapability', 'mutationAttempted',
  'evidenceFingerprint'
)
$script:JevToolTrust = 'local hash-bound unsigned tools; content continuity only, authorship not authenticated'
$script:JevReceiptSchema = 'codehangar/jev-live-smoke-receipt/4'
$script:JevBuildSchema = 'codehangar/jev-isolated-build/1'
$script:JevBuildPolicy = [ordered]@{
  source = 'exact tracked-file snapshot copied from held read locks'
  workingDirectory = 'new isolated directory outside the source snapshot'
  cargoHome = 'new isolated directory with generated locked configuration'
  cargoInputs = 'Cargo.lock checksum-bound crate archives and sparse index copied under read locks; offline only'
  target = 'new isolated target directory'
  rustc = 'exact hash-bound executable'
  rustcWrapper = 'disabled by explicit child environment'
  cargoConfigs = 'generated exact files held under read locks'
}
$script:JevSensitiveMaterial = @()

function Get-JevSha256Bytes {
  param([Parameter(Mandatory = $true)][byte[]]$Bytes)
  return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Bytes)).ToLowerInvariant()
}

function Get-JevSha256String {
  param([Parameter(Mandatory = $true)][string]$Value)
  return Get-JevSha256Bytes -Bytes $script:JevUtf8.GetBytes($Value)
}

function Assert-JevHash {
  param(
    [Parameter(Mandatory = $true)][string]$Value,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ($Value -cnotmatch '^[0-9a-f]{64}$') { throw "$Label must be one lowercase SHA-256." }
}

function Get-JevJsonObjectContractSha256 {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
    [Parameter(Mandatory = $true)][string[]]$OrderedProperties,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ($Element.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) {
    throw "$Label must be a JSON object."
  }
  $builder = [Text.StringBuilder]::new()
  [void]$builder.Append('{')
  for ($index = 0; $index -lt $OrderedProperties.Count; $index += 1) {
    if ($index -gt 0) { [void]$builder.Append(',') }
    $name = $OrderedProperties[$index]
    [void]$builder.Append([char]0x22)
    [void]$builder.Append($name)
    [void]$builder.Append([char]0x22)
    [void]$builder.Append(':')
    [void]$builder.Append($Element.GetProperty($name).GetRawText())
  }
  [void]$builder.Append('}')
  return Get-JevSha256String -Value $builder.ToString()
}

function Assert-JevJsonPropertySet {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
    [Parameter(Mandatory = $true)][string[]]$Expected,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ($Element.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) {
    throw "$Label must be a JSON object."
  }
  $actual = @($Element.EnumerateObject() | ForEach-Object { $_.Name })
  $wanted = @($Expected)
  [Array]::Sort($actual, [StringComparer]::Ordinal)
  [Array]::Sort($wanted, [StringComparer]::Ordinal)
  if (($actual -join "`n") -cne ($wanted -join "`n")) {
    throw "$Label must contain exactly: $($wanted -join ', ')."
  }
}

function Assert-JevUniqueJsonProperties {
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
      Assert-JevUniqueJsonProperties -Element $property.Value -Label "$Label.$($property.Name)"
    }
  } elseif ($Element.ValueKind -eq [System.Text.Json.JsonValueKind]::Array) {
    $index = 0
    foreach ($child in $Element.EnumerateArray()) {
      Assert-JevUniqueJsonProperties -Element $child -Label "$Label[$index]"
      $index += 1
    }
  }
}

function ConvertFrom-JevStrictUtf8 {
  param(
    [Parameter(Mandatory = $true)][byte[]]$Bytes,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$AllowNul
  )
  if ($Bytes.Length -ge 3 -and $Bytes[0] -eq 0xEF -and $Bytes[1] -eq 0xBB -and $Bytes[2] -eq 0xBF) {
    throw "$Label must be UTF-8 without a byte-order mark."
  }
  try {
    $text = $script:JevUtf8.GetString($Bytes)
  } catch [Text.DecoderFallbackException] {
    throw "$Label is not strict UTF-8."
  }
  if (-not $AllowNul -and $text.IndexOf([char]0) -ge 0) { throw "$Label contains a NUL byte." }
  return $text
}

function Open-JevJsonDocument {
  param(
    [Parameter(Mandatory = $true)][byte[]]$Bytes,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $text = ConvertFrom-JevStrictUtf8 -Bytes $Bytes -Label $Label
  try {
    return [System.Text.Json.JsonDocument]::Parse([string]$text)
  } catch [System.Text.Json.JsonException] {
    throw "$Label must be exactly one strict JSON value."
  }
}

function Test-JevPathInside {
  param(
    [Parameter(Mandatory = $true)][string]$Parent,
    [Parameter(Mandatory = $true)][string]$Child
  )
  $parentFull = [IO.Path]::GetFullPath($Parent).TrimEnd('\')
  $childFull = [IO.Path]::GetFullPath($Child)
  return $childFull.StartsWith($parentFull + '\', [StringComparison]::OrdinalIgnoreCase)
}

function Assert-JevNoAlternateDataStreams {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $fullPath = [IO.Path]::GetFullPath($Path)
  if ($fullPath.StartsWith('\\', [StringComparison]::Ordinal)) {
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
  $named = @($streams | Where-Object { $_.Stream -cne ':$DATA' })
  if ($named.Count -ne 0) {
    throw "$Label has an unexpected alternate data stream: $($named.Stream -join ', ')."
  }
}

function Assert-JevRegularFile {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $fullPath = [IO.Path]::GetFullPath($Path)
  if (-not (Test-Path -LiteralPath $fullPath -PathType Leaf)) { throw "$Label does not exist." }
  $item = Get-Item -LiteralPath $fullPath -Force
  if ($item.PSIsContainer -or (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "$Label must be one regular, non-reparse file."
  }
  Assert-JevNoAlternateDataStreams -Path $fullPath -Label $Label
  return $fullPath
}

function Assert-JevDirectoryChain {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$StopAt,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $fullPath = [IO.Path]::GetFullPath($Path).TrimEnd('\')
  $stop = [IO.Path]::GetFullPath($StopAt).TrimEnd('\')
  if ($fullPath -cne $stop -and -not (Test-JevPathInside -Parent $stop -Child $fullPath)) {
    throw "$Label is outside its required root."
  }
  $cursor = $fullPath
  while ($true) {
    if (-not (Test-Path -LiteralPath $cursor -PathType Container)) { throw "$Label does not exist." }
    $item = Get-Item -LiteralPath $cursor -Force
    if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw "$Label contains a reparse-point directory."
    }
    Assert-JevNoAlternateDataStreams -Path $cursor -Label $Label
    if ($cursor -ceq $stop) { break }
    $parent = [IO.Path]::GetDirectoryName($cursor)
    if ([string]::IsNullOrEmpty($parent) -or $parent -ceq $cursor) { throw "$Label escaped its required root." }
    $cursor = $parent.TrimEnd('\')
  }
  $drive = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($fullPath))
  if ($drive.DriveType -ne [IO.DriveType]::Fixed) { throw "$Label must be on a fixed local drive." }
  return $fullPath
}

function Read-JevStableFile {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$IncludeBytes,
    [long]$MaximumBytes = 0
  )
  $fullPath = Assert-JevRegularFile -Path $Path -Label $Label
  $stream = $null
  try {
    $stream = [IO.FileStream]::new($fullPath, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    $length = [long]$stream.Length
    if ($length -le 0) { throw "$Label is empty." }
    if ($MaximumBytes -gt 0 -and $length -gt $MaximumBytes) { throw "$Label exceeds $MaximumBytes bytes." }
    if ($IncludeBytes -and $length -gt [int]::MaxValue) { throw "$Label is too large to buffer." }
    [byte[]]$bytes = $null
    if ($IncludeBytes) {
      $bytes = [byte[]]::new([int]$length)
      $offset = 0
      while ($offset -lt $bytes.Length) {
        $read = $stream.Read($bytes, $offset, $bytes.Length - $offset)
        if ($read -le 0) { throw "$Label ended while it was read." }
        $offset += $read
      }
      $sha256 = Get-JevSha256Bytes -Bytes $bytes
    } else {
      $sha256 = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)).ToLowerInvariant()
    }
    if ($stream.Length -ne $length) { throw "$Label changed while it was read." }
    return [pscustomobject]@{ path = $fullPath; bytes = $bytes; length = $length; sha256 = $sha256 }
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
  }
}

function Get-JevSensitiveMaterial {
  $items = [Collections.Generic.List[object]]::new()
  foreach ($entry in Get-ChildItem Env:) {
    $name = [string]$entry.Name
    $value = [string]$entry.Value
    if ($value.Length -ge 6 -and
        $name -match '(?i)(TOKEN|SECRET|PASSWORD|PASSWD|API_?KEY|PRIVATE_?KEY|ACCESS_?KEY|CREDENTIAL|AUTH|PAT|PROXY)') {
      $items.Add([pscustomobject]@{ name = $name; value = $value })
    }
  }
  return @($items)
}

function Assert-JevNoSensitiveOutput {
  param(
    [Parameter(Mandatory = $true)][byte[]]$Bytes,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $text = ConvertFrom-JevStrictUtf8 -Bytes $Bytes -Label $Label
  if ($text -match '(?i)-----BEGIN (?:RSA |EC |OPENSSH |ENCRYPTED )?PRIVATE KEY-----' -or
      $text -match '(?i)\bBearer\s+[A-Za-z0-9._~+\-/=]{8,}' -or
      $text -match '(?i)\bsk-[A-Za-z0-9_-]{16,}' -or
      $text -match '(?i)\b(?:api[_-]?key|access[_-]?token|refresh[_-]?token|password)\b\s*[:=]') {
    throw "$Label contains secret-like material."
  }
  foreach ($material in $script:JevSensitiveMaterial) {
    if ($text.IndexOf([string]$material.value, [StringComparison]::Ordinal) -ge 0) {
      throw "$Label contains inherited sensitive environment material."
    }
  }
}

function Get-JevStrictEnvironment {
  param(
    [hashtable]$ExtraEnvironment = @{},
    [hashtable]$BoundBuildEnvironment = @{}
  )
  $result = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::OrdinalIgnoreCase)
  foreach ($name in @(
      'SystemRoot', 'WINDIR', 'TEMP', 'TMP', 'USERPROFILE', 'HOMEDRIVE', 'HOMEPATH',
      'APPDATA', 'LOCALAPPDATA', 'ProgramData', 'COMSPEC', 'PATH', 'PATHEXT'
    )) {
    $value = [Environment]::GetEnvironmentVariable($name, 'Process')
    if (-not [string]::IsNullOrEmpty($value)) { $result[$name] = $value }
  }
  $result['NO_COLOR'] = '1'
  $result['GIT_TERMINAL_PROMPT'] = '0'
  foreach ($pair in $ExtraEnvironment.GetEnumerator()) {
    if ([string]$pair.Key -cnotmatch '^CODEHANGAR_JEV_SELFTEST_[A-Z0-9_]+$') {
      throw 'Only a bounded self-test environment variable may be added to a child.'
    }
    $result[[string]$pair.Key] = [string]$pair.Value
  }
  $allowedBuildNames = [Collections.Generic.HashSet[string]]::new(
    [string[]]@(
      'CARGO_HOME', 'RUSTUP_HOME', 'CARGO_TARGET_DIR', 'CARGO_NET_OFFLINE',
      'CARGO_TERM_COLOR', 'CARGO_INCREMENTAL', 'RUSTC', 'RUSTC_WRAPPER',
      'RUSTC_WORKSPACE_WRAPPER', 'RUSTFLAGS', 'RUSTDOCFLAGS',
      'CARGO_ENCODED_RUSTFLAGS'
    ),
    [StringComparer]::OrdinalIgnoreCase
  )
  foreach ($pair in $BoundBuildEnvironment.GetEnumerator()) {
    $name = [string]$pair.Key
    if (-not $allowedBuildNames.Contains($name)) {
      throw "The Jev build child environment contains an unapproved variable: $name."
    }
    # Empty wrapper/flags values are intentional: Cargo documents an empty
    # RUSTC_WRAPPER as the way to override and disable a configured wrapper.
    $result[$name] = [string]$pair.Value
  }
  return $result
}

function Initialize-JevProcessBoundaryTypes {
  if ($null -ne ('CodeHangarJevBoundedMemoryStream' -as [type])) { return }
  Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;

public sealed class CodeHangarJevBoundedMemoryStream : MemoryStream
{
    private readonly long maximumLength;

    public CodeHangarJevBoundedMemoryStream(long maximumLength)
    {
        if (maximumLength <= 0) throw new ArgumentOutOfRangeException(nameof(maximumLength));
        this.maximumLength = maximumLength;
    }

    private void Guard(int count)
    {
        if (count < 0 || Length > maximumLength - count)
            throw new IOException("The Jev child exceeded its bounded output limit.");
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

public sealed class CodeHangarJevProcessJob : IDisposable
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

    public CodeHangarJevProcessJob()
    {
        handle = CreateJobObject(IntPtr.Zero, null);
        if (handle == IntPtr.Zero)
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not create the Jev child job object.");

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
            throw new Win32Exception(error, "Could not configure the Jev child job object.");
        }
    }

    public void Assign(Process process)
    {
        if (process == null) throw new ArgumentNullException(nameof(process));
        if (handle == IntPtr.Zero) throw new ObjectDisposedException(nameof(CodeHangarJevProcessJob));
        if (!AssignProcessToJobObject(handle, process.Handle))
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not assign the Jev child to its kill-on-close job object.");
    }

    public void Terminate()
    {
        if (handle != IntPtr.Zero && !TerminateJobObject(handle, 1))
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not terminate the Jev child job object.");
    }

    public void Dispose()
    {
        IntPtr current = Interlocked.Exchange(ref handle, IntPtr.Zero);
        if (current != IntPtr.Zero) CloseHandle(current);
    }
}
'@
}

function Initialize-JevFileCustodyType {
  if ($null -ne ('CodeHangarJevFileCustody' -as [type])) { return }
  Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.IO;
using System.Security.Cryptography;

public sealed class CodeHangarJevHashedFile
{
    public string Path { get; set; }
    public string Identity { get; set; }
    public long Bytes { get; set; }
    public string Sha256 { get; set; }
}

public sealed class CodeHangarJevLockedFile : IDisposable
{
    public string Path { get; set; }
    public string Identity { get; set; }
    public string Label { get; set; }
    public long Bytes { get; set; }
    public string Sha256 { get; set; }
    public FileStream Stream { get; set; }

    public void Dispose()
    {
        if (Stream != null) { Stream.Dispose(); Stream = null; }
    }
}

public static class CodeHangarJevFileCustody
{
    private static string Hash(FileStream stream)
    {
        stream.Position = 0;
        return Convert.ToHexString(SHA256.HashData(stream)).ToLowerInvariant();
    }

    private static void GuardFile(string path)
    {
        FileAttributes attributes = File.GetAttributes(path);
        if ((attributes & FileAttributes.Directory) != 0 || (attributes & FileAttributes.ReparsePoint) != 0)
            throw new IOException("A bound Jev input is not a regular non-reparse file: " + path);
    }

    public static CodeHangarJevHashedFile[] HashFiles(string[] paths, string[] identities)
    {
        if (paths == null || identities == null || paths.Length == 0 || paths.Length != identities.Length)
            throw new ArgumentException("The Jev file set is invalid.");
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var result = new CodeHangarJevHashedFile[paths.Length];
        for (int i = 0; i < paths.Length; i++)
        {
            string path = System.IO.Path.GetFullPath(paths[i]);
            if (String.IsNullOrWhiteSpace(identities[i]) || !seen.Add(path))
                throw new IOException("The Jev file set contains an invalid or duplicate path.");
            GuardFile(path);
            using (var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read))
            {
                long length = stream.Length;
                string sha = Hash(stream);
                if (stream.Length != length) throw new IOException("A bound Jev input changed while it was read: " + path);
                result[i] = new CodeHangarJevHashedFile { Path = path, Identity = identities[i], Bytes = length, Sha256 = sha };
            }
        }
        return result;
    }

    public static CodeHangarJevLockedFile[] LockFiles(string[] paths, string[] identities, long[] lengths, string[] hashes, string label)
    {
        if (paths == null || identities == null || lengths == null || hashes == null ||
            paths.Length == 0 || paths.Length != identities.Length || paths.Length != lengths.Length || paths.Length != hashes.Length)
            throw new ArgumentException("The Jev lock set is invalid.");
        var result = new CodeHangarJevLockedFile[paths.Length];
        try
        {
            for (int i = 0; i < paths.Length; i++)
            {
                string path = System.IO.Path.GetFullPath(paths[i]);
                GuardFile(path);
                var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
                long length = stream.Length;
                string sha = Hash(stream);
                if (length != lengths[i] || !String.Equals(sha, hashes[i], StringComparison.Ordinal))
                {
                    stream.Dispose();
                    throw new IOException("A bound Jev input changed before its read lock was acquired: " + identities[i]);
                }
                result[i] = new CodeHangarJevLockedFile {
                    Path = path, Identity = identities[i], Label = label + " " + identities[i],
                    Bytes = length, Sha256 = sha, Stream = stream
                };
            }
            return result;
        }
        catch
        {
            DisposeLocks(result);
            throw;
        }
    }

    public static void AssertLocks(CodeHangarJevLockedFile[] locks)
    {
        if (locks == null || locks.Length == 0) throw new IOException("The Jev lock set is empty.");
        foreach (var item in locks)
        {
            if (item == null || item.Stream == null || !item.Stream.CanRead || item.Stream.Length != item.Bytes ||
                !String.Equals(Hash(item.Stream), item.Sha256, StringComparison.Ordinal))
                throw new IOException("A bound Jev input changed while locked.");
        }
    }

    public static void DisposeLocks(CodeHangarJevLockedFile[] locks)
    {
        if (locks == null) return;
        foreach (var item in locks) if (item != null) item.Dispose();
    }
}
'@
}

function Invoke-JevProcess {
  param(
    [Parameter(Mandatory = $true)][string]$Executable,
    # The live example runs with no arguments at all.
    [Parameter(Mandatory = $true)][AllowEmptyCollection()][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$WorkingDirectory,
    [Parameter(Mandatory = $true)][int]$TimeoutMilliseconds,
    [Parameter(Mandatory = $true)][int]$MaximumStdoutBytes,
    [Parameter(Mandatory = $true)][int]$MaximumStderrBytes,
    [switch]$AllowStandardError,
    [hashtable]$ExtraEnvironment = @{},
    [hashtable]$BoundBuildEnvironment = @{}
  )
  if ($TimeoutMilliseconds -lt 1 -or $TimeoutMilliseconds -gt 7200000 -or
      $MaximumStdoutBytes -lt 1 -or $MaximumStdoutBytes -gt 67108864 -or
      $MaximumStderrBytes -lt 1 -or $MaximumStderrBytes -gt 67108864) {
    throw 'The Jev child process bounds are invalid.'
  }
  $exe = Assert-JevRegularFile -Path $Executable -Label 'Child executable'
  $psi = [Diagnostics.ProcessStartInfo]::new()
  $psi.FileName = $exe
  $psi.WorkingDirectory = [IO.Path]::GetFullPath($WorkingDirectory)
  $psi.UseShellExecute = $false
  $psi.CreateNoWindow = $true
  $psi.RedirectStandardOutput = $true
  $psi.RedirectStandardError = $true
  foreach ($argument in $Arguments) { [void]$psi.ArgumentList.Add($argument) }
  $psi.Environment.Clear()
  foreach ($pair in (Get-JevStrictEnvironment -ExtraEnvironment $ExtraEnvironment `
      -BoundBuildEnvironment $BoundBuildEnvironment).GetEnumerator()) {
    $psi.Environment[[string]$pair.Key] = [string]$pair.Value
  }

  $process = [Diagnostics.Process]::new()
  $process.StartInfo = $psi
  Initialize-JevProcessBoundaryTypes
  $stdoutMemory = [CodeHangarJevBoundedMemoryStream]::new($MaximumStdoutBytes)
  $stderrMemory = [CodeHangarJevBoundedMemoryStream]::new($MaximumStderrBytes)
  $stdoutTask = $null
  $stderrTask = $null
  $copyCancellation = [Threading.CancellationTokenSource]::new()
  $job = $null
  $started = $false
  [byte[]]$stdoutBytes = $null
  [byte[]]$stderrBytes = $null
  $clock = [Diagnostics.Stopwatch]::StartNew()
  $accepted = $false
  try {
    $job = [CodeHangarJevProcessJob]::new()
    if (-not $process.Start()) { throw 'The bounded child process did not start.' }
    $started = $true
    $job.Assign($process)
    $stdoutTask = $process.StandardOutput.BaseStream.CopyToAsync($stdoutMemory, 81920, $copyCancellation.Token)
    $stderrTask = $process.StandardError.BaseStream.CopyToAsync($stderrMemory, 81920, $copyCancellation.Token)
    $processExited = $false
    while (-not $processExited -or -not $stdoutTask.IsCompleted -or -not $stderrTask.IsCompleted) {
      if ($stdoutTask.IsFaulted) {
        throw "The bounded child process exceeded its standard output limit of $MaximumStdoutBytes bytes; no output was accepted."
      }
      if ($stderrTask.IsFaulted) {
        throw "The bounded child process exceeded its standard error limit of $MaximumStderrBytes bytes; no output was accepted."
      }
      if ($stdoutTask.IsCanceled -or $stderrTask.IsCanceled) {
        throw 'The bounded child process stream capture was cancelled; no output was accepted.'
      }
      if ($clock.ElapsedMilliseconds -ge $TimeoutMilliseconds) {
        throw "The bounded child process timed out after $TimeoutMilliseconds milliseconds before the process tree and redirected streams completed; no output was accepted."
      }
      $remaining = $TimeoutMilliseconds - [int]$clock.ElapsedMilliseconds
      $slice = [Math]::Max(1, [Math]::Min(50, $remaining))
      if (-not $processExited) {
        $processExited = $process.WaitForExit($slice)
      } else {
        [Threading.Thread]::Sleep($slice)
      }
    }
    if ($stdoutTask.IsFaulted) {
      throw "The bounded child process exceeded its standard output limit of $MaximumStdoutBytes bytes; no output was accepted."
    }
    if ($stderrTask.IsFaulted) {
      throw "The bounded child process exceeded its standard error limit of $MaximumStderrBytes bytes; no output was accepted."
    }
    if ($stdoutTask.IsCanceled -or $stderrTask.IsCanceled) {
      throw 'The bounded child process stream capture was cancelled; no output was accepted.'
    }
    if ($clock.ElapsedMilliseconds -ge $TimeoutMilliseconds) {
      throw "The bounded child process timed out after $TimeoutMilliseconds milliseconds before the process tree and redirected streams completed; no output was accepted."
    }
    [void]$stdoutTask.GetAwaiter().GetResult()
    [void]$stderrTask.GetAwaiter().GetResult()
    $stdoutBytes = $stdoutMemory.ToArray()
    $stderrBytes = $stderrMemory.ToArray()
    if ($stdoutBytes.Length -gt $MaximumStdoutBytes -or $stderrBytes.Length -gt $MaximumStderrBytes) {
      throw 'The bounded child process exceeded its output limit; no output was accepted.'
    }
    if ($process.ExitCode -ne 0) {
      throw "The bounded child process failed with exit code $($process.ExitCode); its output was not persisted."
    }
    if (-not $AllowStandardError -and $stderrBytes.Length -ne 0) {
      throw 'The bounded child process wrote unexpected standard error; no output was accepted.'
    }
    $accepted = $true
    return [pscustomobject]@{ stdout = $stdoutBytes; exitCode = $process.ExitCode }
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
        try { [void][Threading.Tasks.Task]::WaitAll([Threading.Tasks.Task[]]$pendingCopies, 5000) } catch { }
      }
    }
    if ($null -ne $job) { $job.Dispose() }
    if ($null -ne $stderrBytes) { [Array]::Clear($stderrBytes, 0, $stderrBytes.Length) }
    if (-not $accepted -and $null -ne $stdoutBytes) { [Array]::Clear($stdoutBytes, 0, $stdoutBytes.Length) }
    foreach ($memory in @($stdoutMemory, $stderrMemory)) {
      try {
        $internalBuffer = $memory.GetBuffer()
        [Array]::Clear($internalBuffer, 0, $internalBuffer.Length)
      } catch { }
    }
    $copyCancellation.Dispose()
    $stdoutMemory.Dispose()
    $stderrMemory.Dispose()
    $process.Dispose()
  }
}

function Resolve-JevTool {
  param(
    [Parameter(Mandatory = $true)][string]$Name,
    [string]$ExplicitPath = ''
  )
  if ([string]::IsNullOrEmpty($ExplicitPath)) {
    $command = Get-Command -Name $Name -CommandType Application -ErrorAction Stop | Select-Object -First 1
    $path = [string]$command.Source
  } else {
    $path = $ExplicitPath
  }
  $fullPath = Assert-JevRegularFile -Path $path -Label "$Name executable"
  $evidence = Read-JevStableFile -Path $fullPath -Label "$Name executable"
  return [pscustomobject]@{ name = $Name; path = $fullPath; bytes = $evidence.length; sha256 = $evidence.sha256 }
}

function Get-JevPathIdentitySha256 {
  param([Parameter(Mandatory = $true)][string]$Path)
  $canonical = [IO.Path]::GetFullPath($Path).TrimEnd('\').ToLowerInvariant()
  return Get-JevSha256String -Value $canonical
}

function Assert-JevFixedLocalDirectory {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $fullPath = [IO.Path]::GetFullPath($Path).TrimEnd('\')
  if (-not (Test-Path -LiteralPath $fullPath -PathType Container)) { throw "$Label does not exist." }
  $drive = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($fullPath))
  if ($drive.DriveType -ne [IO.DriveType]::Fixed) { throw "$Label must be on a fixed local drive." }
  $cursor = $fullPath
  while (-not [string]::IsNullOrEmpty($cursor)) {
    $item = Get-Item -LiteralPath $cursor -Force
    if (-not $item.PSIsContainer -or (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0)) {
      throw "$Label contains a non-directory or reparse-point component."
    }
    Assert-JevNoAlternateDataStreams -Path $cursor -Label $Label
    $parent = [IO.Path]::GetDirectoryName($cursor)
    if ([string]::IsNullOrEmpty($parent) -or
        [string]::Equals($parent.TrimEnd('\'), $cursor, [StringComparison]::OrdinalIgnoreCase)) { break }
    $cursor = $parent.TrimEnd('\')
  }
  return $fullPath
}

function ConvertTo-JevTomlBasicString {
  param([Parameter(Mandatory = $true)][string]$Value)
  return '"' + $Value.Replace('\', '\\').Replace('"', '\"') + '"'
}

function Get-JevCargoConfigCandidates {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$CargoHome
  )
  $candidates = [Collections.Generic.List[string]]::new()
  $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
  foreach ($name in @('config', 'config.toml')) {
    $candidate = [IO.Path]::GetFullPath((Join-Path $CargoHome $name))
    if ($seen.Add($candidate)) { $candidates.Add($candidate) }
  }
  $cursor = [IO.Path]::GetFullPath($RepoRoot).TrimEnd('\')
  while (-not [string]::IsNullOrEmpty($cursor)) {
    foreach ($name in @('.cargo\config', '.cargo\config.toml')) {
      $candidate = [IO.Path]::GetFullPath((Join-Path $cursor $name))
      if ($seen.Add($candidate)) { $candidates.Add($candidate) }
    }
    $parent = [IO.Path]::GetDirectoryName($cursor)
    if ([string]::IsNullOrEmpty($parent) -or
        [string]::Equals($parent.TrimEnd('\'), $cursor, [StringComparison]::OrdinalIgnoreCase)) { break }
    $cursor = $parent.TrimEnd('\')
  }
  return @($candidates)
}

function Assert-JevNoAmbientCargoConfiguration {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$CargoHome
  )
  $candidates = @(Get-JevCargoConfigCandidates -RepoRoot $RepoRoot -CargoHome $CargoHome)
  foreach ($candidate in $candidates) {
    if (Test-Path -LiteralPath $candidate) {
      throw "The Jev live build refuses ambient Cargo configuration: $candidate"
    }
  }
  $canonical = @($candidates | ForEach-Object {
      [IO.Path]::GetFullPath($_).ToLowerInvariant()
    }) -join "`n"
  return [pscustomobject]@{
    state = 'absent'
    searchSha256 = Get-JevSha256String -Value $canonical
    count = $candidates.Count
  }
}

function Invoke-JevBoundToolText {
  param(
    [Parameter(Mandatory = $true)]$Tool,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$WorkingDirectory,
    [Parameter(Mandatory = $true)][hashtable]$Environment,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $result = Invoke-JevProcess -Executable $Tool.path -Arguments $Arguments `
    -WorkingDirectory $WorkingDirectory -TimeoutMilliseconds 30000 `
    -MaximumStdoutBytes 65536 -MaximumStderrBytes 65536 -AllowStandardError `
    -BoundBuildEnvironment $Environment
  try {
    return (ConvertFrom-JevStrictUtf8 -Bytes $result.stdout -Label $Label).Trim()
  } finally {
    if ($result.stdout.Length -gt 0) { [Array]::Clear($result.stdout, 0, $result.stdout.Length) }
  }
}

function Get-JevCargoRegistryPackages {
  param([Parameter(Mandatory = $true)][string]$CargoLockPath)
  $lockFile = Read-JevStableFile -Path $CargoLockPath -Label 'Locked Cargo.lock' -IncludeBytes -MaximumBytes 8388608
  try {
    $text = ConvertFrom-JevStrictUtf8 -Bytes $lockFile.bytes -Label 'Locked Cargo.lock'
    $sections = [regex]::Split($text, '(?m)^\[\[package\]\]\s*$')
    $packages = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
    $packageNames = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
    foreach ($section in $sections) {
      $source = [regex]::Match($section, '(?m)^source = "([^"]+)"\s*$')
      if (-not $source.Success) { continue }
      if ($source.Groups[1].Value -cne 'registry+https://github.com/rust-lang/crates.io-index') {
        throw "Cargo.lock contains an unsupported non-local dependency source: $($source.Groups[1].Value)"
      }
      $name = [regex]::Match($section, '(?m)^name = "([A-Za-z0-9_-]+)"\s*$')
      $version = [regex]::Match($section, '(?m)^version = "([0-9A-Za-z.+-]+)"\s*$')
      $checksum = [regex]::Match($section, '(?m)^checksum = "([0-9a-f]{64})"\s*$')
      if (-not $name.Success -or -not $version.Success -or -not $checksum.Success) {
        throw 'Cargo.lock contains a registry package identity that cannot be bound safely.'
      }
      $id = $name.Groups[1].Value + '-' + $version.Groups[1].Value
      if ($packages.ContainsKey($id) -and $packages[$id] -cne $checksum.Groups[1].Value) {
        throw "Cargo.lock assigns conflicting checksums to registry package '$id'."
      }
      $packages[$id] = $checksum.Groups[1].Value
      $packageNames[$id] = $name.Groups[1].Value
    }
    if ($packages.Count -le 0) { throw 'Cargo.lock contains no crates.io packages to bind.' }
    $ids = @($packages.Keys)
    [Array]::Sort($ids, [StringComparer]::Ordinal)
    return @($ids | ForEach-Object { [pscustomobject]@{ id = $_; name = $packageNames[$_]; checksum = $packages[$_] } })
  } finally {
    if ($null -ne $lockFile.bytes) { [Array]::Clear($lockFile.bytes, 0, $lockFile.bytes.Length) }
  }
}

function Get-JevSparseIndexRelativePath {
  param([Parameter(Mandatory = $true)][string]$CrateName)
  $name = $CrateName.ToLowerInvariant()
  if ($name -cnotmatch '^[a-z0-9_-]+$') { throw "Cargo.lock contains an unsafe crates.io name: '$CrateName'." }
  switch ($name.Length) {
    1 { return "1/$name" }
    2 { return "2/$name" }
    3 { return "3/$($name.Substring(0,1))/$name" }
    default { return "$($name.Substring(0,2))/$($name.Substring(2,2))/$name" }
  }
}

function Get-JevBoundFileSet {
  param(
    [Parameter(Mandatory = $true)][object[]]$Definitions,
    [Parameter(Mandatory = $true)][string]$Label
  )
  Initialize-JevFileCustodyType
  $paths = [Collections.Generic.List[string]]::new()
  $identities = [Collections.Generic.List[string]]::new()
  foreach ($definition in $Definitions) {
    $path = [IO.Path]::GetFullPath([string]$definition.path)
    $identity = [string]$definition.identity
    $paths.Add($path)
    $identities.Add($identity)
  }
  $records = [CodeHangarJevFileCustody]::HashFiles([string[]]$paths.ToArray(), [string[]]$identities.ToArray())
  if ($records.Count -le 0) { throw "$Label is empty." }
  $canonical = @($records | ForEach-Object {
      [ordered]@{ identity = [string]$_.identity; bytes = [long]$_.bytes; sha256 = [string]$_.sha256 }
    }) | ConvertTo-Json -Depth 4 -Compress
  return [pscustomobject]@{
    records = @($records)
    count = [long]$records.Count
    sha256 = Get-JevSha256String -Value $canonical
  }
}

function Get-JevCargoInputFileSet {
  param(
    [Parameter(Mandatory = $true)][string]$CargoLockPath,
    [Parameter(Mandatory = $true)][string]$SourceCargoHome
  )
  $definitions = [Collections.Generic.List[object]]::new()
  $cacheParent = Assert-JevFixedLocalDirectory -Path (Join-Path $SourceCargoHome 'registry\cache') -Label 'Cargo registry archive root'
  $indexParent = Assert-JevFixedLocalDirectory -Path (Join-Path $SourceCargoHome 'registry\index') -Label 'Cargo registry index root'
  $cacheRoots = @(Get-ChildItem -LiteralPath $cacheParent -Directory -Force)
  $indexRoots = @(Get-ChildItem -LiteralPath $indexParent -Directory -Force)
  if ($cacheRoots.Count -ne 1 -or $indexRoots.Count -ne 1 -or $cacheRoots[0].Name -cne $indexRoots[0].Name) {
    throw 'The Jev live build requires one matching local crates.io archive cache and sparse index.'
  }
  $cacheRoot = Assert-JevFixedLocalDirectory -Path $cacheRoots[0].FullName -Label 'Cargo registry archive cache'
  $indexRoot = Assert-JevFixedLocalDirectory -Path $indexRoots[0].FullName -Label 'Cargo sparse registry index'
  $packages = @(Get-JevCargoRegistryPackages -CargoLockPath $CargoLockPath)
  foreach ($package in $packages) {
    $relative = "registry/cache/$($cacheRoots[0].Name)/$($package.id).crate"
    $definitions.Add([pscustomobject]@{ path = (Join-Path $cacheRoot ($package.id + '.crate')); identity = $relative })
  }
  $definitions.Add([pscustomobject]@{
      path = (Join-Path $indexRoot 'config.json')
      identity = "registry/index/$($indexRoots[0].Name)/config.json"
    })
  $indexEntries = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  foreach ($package in $packages) { [void]$indexEntries.Add((Get-JevSparseIndexRelativePath -CrateName ([string]$package.name))) }
  $sortedIndexEntries = @($indexEntries)
  [Array]::Sort($sortedIndexEntries, [StringComparer]::Ordinal)
  foreach ($relative in $sortedIndexEntries) {
    $path = [IO.Path]::GetFullPath((Join-Path (Join-Path $indexRoot '.cache') $relative.Replace('/', '\')))
    [void](Assert-JevDirectoryChain -Path ([IO.Path]::GetDirectoryName($path)) -StopAt $indexRoot -Label 'Cargo sparse index entry directory')
    $definitions.Add([pscustomobject]@{
        path = $path
        identity = "registry/index/$($indexRoots[0].Name)/.cache/$relative"
      })
  }
  $fileSet = Get-JevBoundFileSet -Definitions @($definitions) -Label 'Cargo offline input set'
  $byIdentity = @{}
  foreach ($record in @($fileSet.records)) { $byIdentity[[string]$record.identity] = $record }
  foreach ($package in $packages) {
    $identity = "registry/cache/$($cacheRoots[0].Name)/$($package.id).crate"
    if (-not $byIdentity.ContainsKey($identity) -or $byIdentity[$identity].sha256 -cne [string]$package.checksum) {
      throw "The cached crate archive does not match Cargo.lock: $($package.id)."
    }
  }
  return [pscustomobject]@{
    records = $fileSet.records
    count = $fileSet.count
    sha256 = $fileSet.sha256
    cacheRoot = $cacheRoot
    indexRoot = $indexRoot
  }
}

function Get-JevToolchainFileSet {
  param(
    [Parameter(Mandatory = $true)][string]$Sysroot,
    [Parameter(Mandatory = $true)][string]$RustcVersion
  )
  $hostMatch = [regex]::Match($RustcVersion, '(?m)^host: ([A-Za-z0-9_.-]+)$')
  if (-not $hostMatch.Success) { throw 'rustc did not report one safe host triple.' }
  $definitions = [Collections.Generic.List[object]]::new()
  foreach ($path in @((Join-Path $Sysroot 'bin\cargo.exe'), (Join-Path $Sysroot 'bin\rustc.exe'))) {
    $definitions.Add([pscustomobject]@{ path = $path; identity = [IO.Path]::GetRelativePath($Sysroot, $path).Replace('\', '/') })
  }
  foreach ($file in @(Get-ChildItem -LiteralPath (Join-Path $Sysroot 'bin') -File -Force -ErrorAction Stop |
      Where-Object { $_.Name -like 'rustc_driver-*.dll' -or $_.Name -like 'std-*.dll' } | Sort-Object Name)) {
    $definitions.Add([pscustomobject]@{ path = $file.FullName; identity = [IO.Path]::GetRelativePath($Sysroot, $file.FullName).Replace('\', '/') })
  }
  $hostLib = Join-Path $Sysroot ('lib\rustlib\' + $hostMatch.Groups[1].Value + '\lib')
  $hostLib = Assert-JevFixedLocalDirectory -Path $hostLib -Label 'Jev rustc host library directory'
  foreach ($file in @(Get-ChildItem -LiteralPath $hostLib -File -Force -ErrorAction Stop | Sort-Object Name)) {
    $definitions.Add([pscustomobject]@{ path = $file.FullName; identity = [IO.Path]::GetRelativePath($Sysroot, $file.FullName).Replace('\', '/') })
  }
  return Get-JevBoundFileSet -Definitions @($definitions) -Label 'Rust toolchain file set'
}

function Open-JevBoundFileSetLocks {
  param(
    [Parameter(Mandatory = $true)]$FileSet,
    [Parameter(Mandatory = $true)][string]$Label
  )
  Initialize-JevFileCustodyType
  $records = @($FileSet.records)
  $paths = [string[]]@($records | ForEach-Object { [string]$_.path })
  $identities = [string[]]@($records | ForEach-Object { [string]$_.identity })
  $lengths = [long[]]@($records | ForEach-Object { [long]$_.bytes })
  $hashes = [string[]]@($records | ForEach-Object { [string]$_.sha256 })
  $locks = [CodeHangarJevFileCustody]::LockFiles($paths, $identities, $lengths, $hashes, $Label)
  if ($locks.Count -ne [long]$FileSet.count) {
    [CodeHangarJevFileCustody]::DisposeLocks($locks)
    throw "$Label lock set is incomplete."
  }
  return @($locks)
}

function Get-JevBuildContract {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)]$Tools,
    [Parameter(Mandatory = $true)]$Snapshot
  )
  $cargoBin = [IO.Path]::GetDirectoryName([string]$Tools.cargo.path).TrimEnd('\')
  $cargoHome = [IO.Path]::GetDirectoryName($cargoBin).TrimEnd('\')
  if (-not [string]::IsNullOrWhiteSpace($env:CARGO_HOME) -and
      -not [string]::Equals([IO.Path]::GetFullPath($env:CARGO_HOME).TrimEnd('\'), $cargoHome, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'CARGO_HOME does not own the resolved Cargo executable.'
  }
  $rustcBin = [IO.Path]::GetDirectoryName([string]$Tools.rustc.path).TrimEnd('\')
  if (-not [string]::Equals($rustcBin, $cargoBin, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Cargo and rustc must resolve from the same validated tool directory.'
  }
  $cargoHome = Assert-JevFixedLocalDirectory -Path $cargoHome -Label 'Jev source CARGO_HOME'
  $rustupHome = if (-not [string]::IsNullOrWhiteSpace($env:RUSTUP_HOME)) {
    [IO.Path]::GetFullPath($env:RUSTUP_HOME)
  } else {
    Join-Path ([IO.Path]::GetDirectoryName($cargoHome)) '.rustup'
  }
  $rustupHome = Assert-JevFixedLocalDirectory -Path $rustupHome -Label 'Jev RUSTUP_HOME'
  $configState = Assert-JevNoAmbientCargoConfiguration -RepoRoot $RepoRoot -CargoHome $cargoHome
  $bootstrapEnvironment = @{
    CARGO_HOME = $cargoHome
    RUSTUP_HOME = $rustupHome
    CARGO_NET_OFFLINE = 'true'
    CARGO_TERM_COLOR = 'never'
    CARGO_INCREMENTAL = '0'
    RUSTC = [string]$Tools.rustc.path
    RUSTC_WRAPPER = ''
    RUSTC_WORKSPACE_WRAPPER = ''
    RUSTFLAGS = ''
    RUSTDOCFLAGS = ''
    CARGO_ENCODED_RUSTFLAGS = ''
  }
  $sysroot = Invoke-JevBoundToolText -Tool $Tools.rustc -Arguments @('--print', 'sysroot') `
    -WorkingDirectory $RepoRoot -Environment $bootstrapEnvironment -Label 'rustc sysroot'
  $sysroot = Assert-JevFixedLocalDirectory -Path $sysroot -Label 'Jev rustc sysroot'
  if ($sysroot -cne $rustupHome -and -not (Test-JevPathInside -Parent $rustupHome -Child $sysroot)) {
    throw 'The resolved rustc sysroot is outside the bound RUSTUP_HOME.'
  }
  $cargoTool = Resolve-JevTool -Name 'cargo.exe' -ExplicitPath (Join-Path $sysroot 'bin\cargo.exe')
  $rustcTool = Resolve-JevTool -Name 'rustc.exe' -ExplicitPath (Join-Path $sysroot 'bin\rustc.exe')
  $boundEnvironment = @{}
  foreach ($pair in $bootstrapEnvironment.GetEnumerator()) { $boundEnvironment[[string]$pair.Key] = [string]$pair.Value }
  $boundEnvironment.RUSTC = [string]$rustcTool.path
  $cargoVersion = Invoke-JevBoundToolText -Tool $cargoTool -Arguments @('--version', '--verbose') `
    -WorkingDirectory $RepoRoot -Environment $boundEnvironment -Label 'Cargo verbose version'
  $rustcVersion = Invoke-JevBoundToolText -Tool $rustcTool -Arguments @('-Vv') `
    -WorkingDirectory $RepoRoot -Environment $boundEnvironment -Label 'rustc verbose version'
  $cargoInputFileSet = Get-JevCargoInputFileSet -CargoLockPath (Join-Path $RepoRoot 'Cargo.lock') `
    -SourceCargoHome $cargoHome
  $toolchainFileSet = Get-JevToolchainFileSet -Sysroot $sysroot -RustcVersion $rustcVersion
  $policySha256 = Get-JevSha256String -Value ($script:JevBuildPolicy | ConvertTo-Json -Compress)
  $body = [ordered]@{
    schema = $script:JevBuildSchema
    sourceMode = 'tracked-snapshot-copy'
    sourceSnapshotSha256 = [string]$Snapshot.trackedFilesSha256
    sourceFileCount = [long]$Snapshot.count
    cargoHomeMode = 'isolated-config-home'
    cargoConfigState = [string]$configState.state
    cargoConfigSearchSha256 = [string]$configState.searchSha256
    cargoConfigSearchCount = [long]$configState.count
    cargoConfigPolicySha256 = $policySha256
    generatedCargoConfigCount = [long]6
    bootstrapCargoSha256 = [string]$Tools.cargo.sha256
    bootstrapRustcSha256 = [string]$Tools.rustc.sha256
    cargoSha256 = [string]$cargoTool.sha256
    cargoVersionSha256 = Get-JevSha256String -Value $cargoVersion
    rustcSha256 = [string]$rustcTool.sha256
    rustcVersionSha256 = Get-JevSha256String -Value $rustcVersion
    sourceCargoHomePathSha256 = Get-JevPathIdentitySha256 -Path $cargoHome
    rustupHomePathSha256 = Get-JevPathIdentitySha256 -Path $rustupHome
    rustupSysrootPathSha256 = Get-JevPathIdentitySha256 -Path $sysroot
    cargoRegistryCachePathSha256 = Get-JevPathIdentitySha256 -Path $cargoInputFileSet.cacheRoot
    cargoRegistryIndexPathSha256 = Get-JevPathIdentitySha256 -Path $cargoInputFileSet.indexRoot
    cargoInputFileSetSha256 = [string]$cargoInputFileSet.sha256
    cargoInputFileCount = [long]$cargoInputFileSet.count
    cargoInputReadLockCount = [long]$cargoInputFileSet.count
    toolchainFileSetSha256 = [string]$toolchainFileSet.sha256
    toolchainFileCount = [long]$toolchainFileSet.count
    toolchainReadLockCount = [long]$toolchainFileSet.count
    exactSysrootTools = $true
    cargoInputsLocked = $true
    cargoInputsCopiedToIsolatedHome = $true
    toolchainFilesLocked = $true
    isolatedTarget = $true
    cargoConfigsLocked = $true
    sourceVerifiedAfterBuild = $true
  }
  $body.contractSha256 = Get-JevSha256String -Value ($body | ConvertTo-Json -Compress)
  return [pscustomobject]@{
    evidence = [pscustomobject]$body
    cargoHome = $cargoHome
    rustupHome = $rustupHome
    sysroot = $sysroot
    cargoTool = $cargoTool
    rustcTool = $rustcTool
    boundEnvironment = $boundEnvironment
    configState = $configState
    cargoInputFileSet = $cargoInputFileSet
    toolchainFileSet = $toolchainFileSet
  }
}

function Invoke-JevToolBytes {
  param(
    [Parameter(Mandatory = $true)]$Tool,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$WorkingDirectory,
    [Parameter(Mandatory = $true)][int]$TimeoutMilliseconds,
    [Parameter(Mandatory = $true)][int]$MaximumStdoutBytes,
    [Parameter(Mandatory = $true)][int]$MaximumStderrBytes
  )
  $result = Invoke-JevProcess -Executable $Tool.path -Arguments $Arguments -WorkingDirectory $WorkingDirectory `
    -TimeoutMilliseconds $TimeoutMilliseconds -MaximumStdoutBytes $MaximumStdoutBytes `
    -MaximumStderrBytes $MaximumStderrBytes -AllowStandardError
  return ,$result.stdout
}

function Invoke-JevToolText {
  param(
    [Parameter(Mandatory = $true)]$Tool,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$WorkingDirectory,
    [Parameter(Mandatory = $true)][string]$Label,
    [Parameter(Mandatory = $true)][int]$TimeoutMilliseconds,
    [Parameter(Mandatory = $true)][int]$MaximumStdoutBytes,
    [Parameter(Mandatory = $true)][int]$MaximumStderrBytes
  )
  [byte[]]$bytes = Invoke-JevToolBytes -Tool $Tool -Arguments $Arguments -WorkingDirectory $WorkingDirectory `
    -TimeoutMilliseconds $TimeoutMilliseconds -MaximumStdoutBytes $MaximumStdoutBytes `
    -MaximumStderrBytes $MaximumStderrBytes
  return (ConvertFrom-JevStrictUtf8 -Bytes $bytes -Label $Label).Trim()
}

function Get-JevSourceState {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)]$GitTool,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $head = Invoke-JevToolText -Tool $GitTool -Arguments @('rev-parse', '--verify', 'HEAD') -WorkingDirectory $RepoRoot -Label "$Label HEAD" `
    -TimeoutMilliseconds 30000 -MaximumStdoutBytes 65536 -MaximumStderrBytes 65536
  $tree = Invoke-JevToolText -Tool $GitTool -Arguments @('show', '-s', '--format=%T', 'HEAD') -WorkingDirectory $RepoRoot -Label "$Label tree" `
    -TimeoutMilliseconds 30000 -MaximumStdoutBytes 65536 -MaximumStderrBytes 65536
  $branch = Invoke-JevToolText -Tool $GitTool -Arguments @('symbolic-ref', '--quiet', '--short', 'HEAD') -WorkingDirectory $RepoRoot -Label "$Label branch" `
    -TimeoutMilliseconds 30000 -MaximumStdoutBytes 65536 -MaximumStderrBytes 65536
  [byte[]]$status = Invoke-JevToolBytes -Tool $GitTool -Arguments @('status', '--porcelain=v1', '-z', '--untracked-files=all') -WorkingDirectory $RepoRoot `
    -TimeoutMilliseconds 60000 -MaximumStdoutBytes 33554432 -MaximumStderrBytes 1048576
  if ($head -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
      $tree -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
      [string]::IsNullOrWhiteSpace($branch) -or $branch.Length -gt 256 -or
      $branch -match '[\x00-\x1f\x7f]' -or $status.Length -ne 0) {
    throw "$Label requires one clean, attached Git HEAD/tree/branch with no tracked or untracked changes."
  }
  return [pscustomobject]@{ head = $head; tree = $tree; branch = $branch }
}

function Get-JevTrackedSnapshot {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)]$GitTool
  )
  [byte[]]$listingBytes = Invoke-JevToolBytes -Tool $GitTool -Arguments @('ls-files', '--cached', '-z') -WorkingDirectory $RepoRoot `
    -TimeoutMilliseconds 60000 -MaximumStdoutBytes 33554432 -MaximumStderrBytes 1048576
  $listing = ConvertFrom-JevStrictUtf8 -Bytes $listingBytes -Label 'Tracked source listing' -AllowNul
  $paths = @($listing.Split([char]0, [StringSplitOptions]::RemoveEmptyEntries))
  if ($paths.Count -le 0) { throw 'The tracked source snapshot is empty.' }
  [Array]::Sort($paths, [StringComparer]::Ordinal)
  $files = [Collections.Generic.List[object]]::new()
  $validatedDirectories = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
  foreach ($relativePath in $paths) {
    if ([IO.Path]::IsPathRooted($relativePath) -or $relativePath.Contains('\') -or
        $relativePath.Contains(':') -or $relativePath -match '[\x00-\x1f\x7f]' -or
        $relativePath -eq '..' -or $relativePath.StartsWith('../', [StringComparison]::Ordinal)) {
      throw "Tracked source has an unsafe path: '$relativePath'."
    }
    $fullPath = [IO.Path]::GetFullPath((Join-Path $RepoRoot $relativePath.Replace('/', '\')))
    if (-not (Test-JevPathInside -Parent $RepoRoot -Child $fullPath)) { throw 'Tracked source escaped the repository.' }
    $parent = [IO.Path]::GetDirectoryName($fullPath)
    if ($validatedDirectories.Add($parent)) {
      [void](Assert-JevDirectoryChain -Path $parent -StopAt $RepoRoot -Label 'Tracked source directory')
    }
    $evidence = Read-JevStableFile -Path $fullPath -Label "Tracked source $relativePath"
    $files.Add([pscustomobject]@{ path = $relativePath; bytes = $evidence.length; sha256 = $evidence.sha256 })
  }
  $canonical = @($files) | ConvertTo-Json -Depth 4 -Compress
  return [pscustomobject]@{
    files = @($files)
    count = $files.Count
    trackedFilesSha256 = (Get-JevSha256String -Value $canonical)
  }
}

function Open-JevTrackedReadLocks {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)]$Snapshot
  )
  $locks = [Collections.Generic.List[object]]::new()
  $validatedDirectories = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
  try {
    foreach ($record in @($Snapshot.files)) {
      $path = [IO.Path]::GetFullPath((Join-Path $RepoRoot ([string]$record.path).Replace('/', '\')))
      $parent = [IO.Path]::GetDirectoryName($path)
      if ($validatedDirectories.Add($parent)) {
        [void](Assert-JevDirectoryChain -Path $parent -StopAt $RepoRoot -Label 'Tracked source lock directory')
      }
      $stream = [IO.FileStream]::new($path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
      try {
        $length = [long]$stream.Length
        $sha = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)).ToLowerInvariant()
        if ($length -ne [long]$record.bytes -or $sha -cne [string]$record.sha256) {
          throw "Tracked source changed before its read lock was acquired: '$($record.path)'."
        }
        $locks.Add([pscustomobject]@{ path = $record.path; stream = $stream; bytes = $length; sha256 = $sha })
        $stream = $null
      } finally {
        if ($null -ne $stream) { $stream.Dispose() }
      }
    }
    if ($locks.Count -ne $Snapshot.count) { throw 'The tracked source read-lock set is incomplete.' }
    return @($locks)
  } catch {
    foreach ($lock in $locks) { $lock.stream.Dispose() }
    throw
  }
}

function Assert-JevTrackedReadLocks {
  param(
    [Parameter(Mandatory = $true)]$Snapshot,
    [Parameter(Mandatory = $true)][object[]]$Locks,
    [switch]$Rehash
  )
  if ($Locks.Count -ne $Snapshot.count -or $Locks.Count -le 0) { throw 'The tracked source read-lock set is incomplete.' }
  if ($Rehash) {
    for ($index = 0; $index -lt $Locks.Count; $index++) {
      $lock = $Locks[$index]
      $record = $Snapshot.files[$index]
      if ([string]$lock.path -cne [string]$record.path -or $lock.stream.Length -ne [long]$record.bytes) {
        throw 'A tracked source read lock no longer matches the snapshot.'
      }
      $lock.stream.Position = 0
      $sha = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($lock.stream)).ToLowerInvariant()
      if ($sha -cne [string]$record.sha256) { throw "Tracked source changed while locked: '$($record.path)'." }
    }
  }
}

function Close-JevTrackedReadLocks {
  param([object[]]$Locks)
  foreach ($lock in @($Locks)) {
    if ($null -ne $lock -and $null -ne $lock.stream) { $lock.stream.Dispose() }
  }
}

function Copy-JevLockedSnapshot {
  param(
    [Parameter(Mandatory = $true)]$Snapshot,
    [Parameter(Mandatory = $true)][object[]]$Locks,
    [Parameter(Mandatory = $true)][string]$Destination
  )
  Assert-JevTrackedReadLocks -Snapshot $Snapshot -Locks $Locks -Rehash
  $destinationRoot = [IO.Path]::GetFullPath($Destination).TrimEnd('\')
  [void][IO.Directory]::CreateDirectory($destinationRoot)
  for ($index = 0; $index -lt $Snapshot.files.Count; $index++) {
    $record = $Snapshot.files[$index]
    $lock = $Locks[$index]
    $relative = [string]$record.path
    $targetPath = [IO.Path]::GetFullPath((Join-Path $destinationRoot $relative.Replace('/', '\')))
    if (-not (Test-JevPathInside -Parent $destinationRoot -Child $targetPath)) {
      throw 'A tracked source path escaped the isolated snapshot.'
    }
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($targetPath))
    $output = $null
    try {
      $output = [IO.FileStream]::new($targetPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
      $lock.stream.Position = 0
      $lock.stream.CopyTo($output)
      $output.Flush($true)
    } finally {
      if ($null -ne $output) { $output.Dispose() }
    }
    $copied = Read-JevStableFile -Path $targetPath -Label "Isolated source $relative"
    if ($copied.length -ne [long]$record.bytes -or $copied.sha256 -cne [string]$record.sha256) {
      throw "The isolated source copy does not match the locked snapshot: '$relative'."
    }
  }
}

function Assert-JevExactSnapshotTree {
  param(
    [Parameter(Mandatory = $true)]$Snapshot,
    [Parameter(Mandatory = $true)][string]$Root
  )
  $snapshotRoot = Assert-JevFixedLocalDirectory -Path $Root -Label 'Isolated Jev source root'
  foreach ($directory in @(Get-ChildItem -LiteralPath $snapshotRoot -Directory -Recurse -Force -ErrorAction Stop)) {
    if (($directory.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw 'The isolated Jev source contains a reparse-point directory.'
    }
  }
  $actual = @(Get-ChildItem -LiteralPath $snapshotRoot -File -Recurse -Force -ErrorAction Stop | ForEach-Object {
      if (($_.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw 'The isolated Jev source contains a reparse-point file.'
      }
      [IO.Path]::GetRelativePath($snapshotRoot, $_.FullName).Replace('\', '/')
    })
  $expected = @($Snapshot.files | ForEach-Object { [string]$_.path })
  [Array]::Sort($actual, [StringComparer]::Ordinal)
  [Array]::Sort($expected, [StringComparer]::Ordinal)
  if (($actual -join "`n") -cne ($expected -join "`n")) {
    throw 'The isolated Jev source inventory differs from the tracked snapshot.'
  }
}

function Open-JevExactReadLock {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$ExpectedSha256,
    [Parameter(Mandatory = $true)][long]$ExpectedBytes,
    [Parameter(Mandatory = $true)][string]$Label
  )
  $fullPath = Assert-JevRegularFile -Path $Path -Label $Label
  $stream = $null
  try {
    $stream = [IO.FileStream]::new($fullPath, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    $length = [long]$stream.Length
    $sha = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)).ToLowerInvariant()
    if ($length -ne $ExpectedBytes -or $sha -cne $ExpectedSha256) {
      throw "$Label changed before its read lock was acquired."
    }
    $result = [pscustomobject]@{ path = $fullPath; stream = $stream; bytes = $length; sha256 = $sha; label = $Label }
    $stream = $null
    return $result
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
  }
}

function Assert-JevExactReadLock {
  param([Parameter(Mandatory = $true)]$Lock)
  if ($null -eq $Lock.stream -or -not $Lock.stream.CanRead -or $Lock.stream.Length -ne [long]$Lock.bytes) {
    throw "$($Lock.label) read lock is no longer valid."
  }
  $Lock.stream.Position = 0
  $sha = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Lock.stream)).ToLowerInvariant()
  if ($sha -cne [string]$Lock.sha256) { throw "$($Lock.label) changed while locked." }
}

function Close-JevReadLocks {
  param([object[]]$Locks)
  foreach ($lock in @($Locks)) {
    if ($null -ne $lock -and $null -ne $lock.stream) { $lock.stream.Dispose() }
  }
}

function Open-JevValidationReceiptRootLock {
  param(
    [Parameter(Mandatory = $true)][string]$GateDirectory,
    [string]$ExpectedSha256
  )
  if (-not [string]::IsNullOrEmpty($ExpectedSha256)) {
    Assert-JevHash -Value $ExpectedSha256 -Label 'Expected QA validation receipt SHA-256'
  }
  $path = Join-Path $GateDirectory $script:JevValidationReceiptName
  $file = Read-JevStableFile -Path $path -Label 'QA validation receipt external root' -IncludeBytes -MaximumBytes 65536
  try {
    if (-not [string]::IsNullOrEmpty($ExpectedSha256) -and $file.sha256 -cne $ExpectedSha256) {
      throw 'The QA validation receipt does not match -ExpectedValidationReceiptSha256; no build or live request was started.'
    }
    return Open-JevExactReadLock -Path $path -ExpectedSha256 $file.sha256 `
      -ExpectedBytes $file.length -Label 'QA validation receipt external root'
  } finally {
    if ($null -ne $file.bytes) { [Array]::Clear($file.bytes, 0, $file.bytes.Length) }
  }
}

function Assert-JevGeneratedCargoConfigChain {
  param([Parameter(Mandatory = $true)]$Workspace)
  foreach ($lock in @($Workspace.configLocks)) { Assert-JevExactReadLock -Lock $lock }
  $expected = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
  foreach ($lock in @($Workspace.configLocks)) { [void]$expected.Add([string]$lock.path) }
  $candidates = @(Get-JevCargoConfigCandidates -RepoRoot $Workspace.workRoot -CargoHome $Workspace.cargoHome)
  foreach ($candidate in $candidates) {
    $full = [IO.Path]::GetFullPath($candidate)
    if (Test-Path -LiteralPath $full) {
      if (-not $expected.Contains($full)) {
        throw "The isolated Jev build found an unbound Cargo configuration: $full"
      }
    } elseif ($expected.Contains($full)) {
      throw 'A generated Cargo configuration disappeared while locked.'
    }
  }
}

function Copy-JevLockedFileSet {
  param(
    [Parameter(Mandatory = $true)]$FileSet,
    [Parameter(Mandatory = $true)][object[]]$Locks,
    [Parameter(Mandatory = $true)][string]$DestinationRoot
  )
  if ($Locks.Count -ne [long]$FileSet.count) { throw 'The Cargo input read-lock set is incomplete.' }
  $root = [IO.Path]::GetFullPath($DestinationRoot).TrimEnd('\')
  for ($index = 0; $index -lt $Locks.Count; $index++) {
    $record = $FileSet.records[$index]
    $lock = $Locks[$index]
    if ([string]$lock.identity -cne [string]$record.identity -or
        [string]$lock.sha256 -cne [string]$record.sha256 -or
        [long]$lock.bytes -ne [long]$record.bytes) {
      throw 'A Cargo input read lock does not match its bound record.'
    }
    $target = [IO.Path]::GetFullPath((Join-Path $root ([string]$record.identity).Replace('/', '\')))
    if (-not (Test-JevPathInside -Parent $root -Child $target)) { throw 'A Cargo input escaped the isolated CARGO_HOME.' }
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($target))
    $output = $null
    try {
      $output = [IO.FileStream]::new($target, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
      $lock.stream.Position = 0
      $lock.stream.CopyTo($output)
      $output.Flush($true)
    } finally {
      if ($null -ne $output) { $output.Dispose() }
    }
  }
}

function Get-JevCopiedFileSet {
  param(
    [Parameter(Mandatory = $true)]$FileSet,
    [Parameter(Mandatory = $true)][string]$DestinationRoot
  )
  $root = [IO.Path]::GetFullPath($DestinationRoot).TrimEnd('\')
  $records = @($FileSet.records | ForEach-Object {
      [pscustomobject]@{
        path = [IO.Path]::GetFullPath((Join-Path $root ([string]$_.identity).Replace('/', '\')))
        identity = [string]$_.identity
        bytes = [long]$_.bytes
        sha256 = [string]$_.sha256
      }
    })
  return [pscustomobject]@{ records = $records; count = [long]$records.Count; sha256 = [string]$FileSet.sha256 }
}

function New-JevBuildWorkspace {
  param(
    [Parameter(Mandatory = $true)]$Snapshot,
    [Parameter(Mandatory = $true)][object[]]$SourceLocks,
    [Parameter(Mandatory = $true)][object[]]$CargoInputLocks,
    [Parameter(Mandatory = $true)]$BuildContract
  )
  $tempParent = Assert-JevFixedLocalDirectory -Path ([IO.Path]::GetTempPath()) -Label 'System temporary directory'
  $tempRoot = Join-Path $tempParent ('codehangar-jev-build-' + [guid]::NewGuid().ToString('N'))
  $sourceRoot = Join-Path $tempRoot 'source'
  $workRoot = Join-Path $tempRoot 'work'
  $cargoHome = Join-Path $tempRoot 'cargo-home'
  $targetRoot = Join-Path $tempRoot 'target'
  $configLocks = @()
  $snapshotLocks = @()
  $isolatedCargoInputLocks = @()
  try {
    foreach ($directory in @($tempRoot, $sourceRoot, $workRoot, $cargoHome, $targetRoot, (Join-Path $tempRoot '.cargo'), (Join-Path $workRoot '.cargo'))) {
      [void][IO.Directory]::CreateDirectory($directory)
    }
    [void](Assert-JevDirectoryChain -Path $tempRoot -StopAt $tempParent -Label 'Isolated Jev build root')
    Copy-JevLockedSnapshot -Snapshot $Snapshot -Locks $SourceLocks -Destination $sourceRoot
    Assert-JevExactSnapshotTree -Snapshot $Snapshot -Root $sourceRoot
    $snapshotLocks = @(Open-JevTrackedReadLocks -RepoRoot $sourceRoot -Snapshot $Snapshot)
    Copy-JevLockedFileSet -FileSet $BuildContract.cargoInputFileSet -Locks $CargoInputLocks -DestinationRoot $cargoHome
    $isolatedCargoInputSet = Get-JevCopiedFileSet -FileSet $BuildContract.cargoInputFileSet -DestinationRoot $cargoHome
    $isolatedCargoInputLocks = @(Open-JevBoundFileSetLocks -FileSet $isolatedCargoInputSet -Label 'Isolated Cargo input')

    $cargoHomeConfig = @(
      '[net]',
      'offline = true',
      '',
      '[build]',
      ('target-dir = ' + (ConvertTo-JevTomlBasicString -Value $targetRoot)),
      ('rustc = ' + (ConvertTo-JevTomlBasicString -Value ([string]$BuildContract.rustcTool.path))),
      'incremental = false',
      ''
    ) -join "`n"
    $localConfig = @(
      '[net]',
      'offline = true',
      '',
      '[build]',
      ('target-dir = ' + (ConvertTo-JevTomlBasicString -Value $targetRoot)),
      ('rustc = ' + (ConvertTo-JevTomlBasicString -Value ([string]$BuildContract.rustcTool.path))),
      'incremental = false',
      ''
    ) -join "`n"
    $configDefinitions = @(
      [pscustomobject]@{ path = (Join-Path $cargoHome 'config'); text = $cargoHomeConfig },
      [pscustomobject]@{ path = (Join-Path $cargoHome 'config.toml'); text = $cargoHomeConfig },
      [pscustomobject]@{ path = (Join-Path $tempRoot '.cargo\config'); text = $localConfig },
      [pscustomobject]@{ path = (Join-Path $tempRoot '.cargo\config.toml'); text = $localConfig },
      [pscustomobject]@{ path = (Join-Path $workRoot '.cargo\config'); text = $localConfig },
      [pscustomobject]@{ path = (Join-Path $workRoot '.cargo\config.toml'); text = $localConfig }
    )
    foreach ($definition in $configDefinitions) {
      [byte[]]$bytes = $script:JevUtf8.GetBytes([string]$definition.text)
      Write-JevNewBytes -Path ([string]$definition.path) -Bytes $bytes
      $configLocks += Open-JevExactReadLock -Path ([string]$definition.path) `
        -ExpectedSha256 (Get-JevSha256Bytes -Bytes $bytes) -ExpectedBytes $bytes.Length -Label 'Generated Cargo configuration'
    }
    if ($configLocks.Count -ne [long]$BuildContract.evidence.generatedCargoConfigCount) {
      throw 'The generated Cargo configuration lock set is incomplete.'
    }
    $environment = @{}
    foreach ($pair in $BuildContract.boundEnvironment.GetEnumerator()) { $environment[[string]$pair.Key] = [string]$pair.Value }
    $environment.CARGO_HOME = $cargoHome
    $environment.CARGO_TARGET_DIR = $targetRoot
    $workspace = [pscustomobject]@{
      tempRoot = $tempRoot
      sourceRoot = $sourceRoot
      workRoot = $workRoot
      cargoHome = $cargoHome
      targetRoot = $targetRoot
      snapshotLocks = @($snapshotLocks)
      cargoInputLocks = @($isolatedCargoInputLocks)
      configLocks = @($configLocks)
      environment = $environment
      buildContract = $BuildContract
    }
    Assert-JevGeneratedCargoConfigChain -Workspace $workspace
    return $workspace
  } catch {
    Close-JevReadLocks -Locks @($configLocks)
    Close-JevReadLocks -Locks @($isolatedCargoInputLocks)
    Close-JevTrackedReadLocks -Locks @($snapshotLocks)
    if (Test-Path -LiteralPath $tempRoot -PathType Container) { [IO.Directory]::Delete($tempRoot, $true) }
    throw
  }
}

function Assert-JevBuildWorkspace {
  param(
    [Parameter(Mandatory = $true)]$Workspace,
    [Parameter(Mandatory = $true)]$Snapshot
  )
  Assert-JevExactSnapshotTree -Snapshot $Snapshot -Root $Workspace.sourceRoot
  Assert-JevTrackedReadLocks -Snapshot $Snapshot -Locks $Workspace.snapshotLocks -Rehash
  if (@($Workspace.cargoInputLocks).Count -ne [long]$Workspace.buildContract.evidence.cargoInputReadLockCount) {
    throw 'The isolated Cargo input read-lock set is incomplete.'
  }
  [CodeHangarJevFileCustody]::AssertLocks([CodeHangarJevLockedFile[]]@($Workspace.cargoInputLocks))
  Assert-JevGeneratedCargoConfigChain -Workspace $Workspace
}

function Close-JevBuildWorkspace {
  param($Workspace)
  if ($null -eq $Workspace) { return }
  Close-JevReadLocks -Locks @($Workspace.configLocks)
  Close-JevReadLocks -Locks @($Workspace.cargoInputLocks)
  Close-JevTrackedReadLocks -Locks @($Workspace.snapshotLocks)
  $root = [IO.Path]::GetFullPath([string]$Workspace.tempRoot).TrimEnd('\')
  $tempParent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\')
  if (-not (Test-JevPathInside -Parent $tempParent -Child $root) -or
      [IO.Path]::GetFileName($root) -cnotmatch '^codehangar-jev-build-[0-9a-f]{32}$') {
    throw 'Refusing to clean an invalid Jev build workspace path.'
  }
  if (Test-Path -LiteralPath $root -PathType Container) { [IO.Directory]::Delete($root, $true) }
}

function Assert-JevFileRecordElement {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
    [Parameter(Mandatory = $true)]$Expected,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$WithName
  )
  $properties = if ($WithName) { @('name', 'bytes', 'sha256') } else { @('path', 'bytes', 'sha256') }
  Assert-JevJsonPropertySet -Element $Element -Expected $properties -Label $Label
  $identityName = if ($WithName) { 'name' } else { 'path' }
  $identity = $Element.GetProperty($identityName)
  $bytesElement = $Element.GetProperty('bytes')
  $shaElement = $Element.GetProperty('sha256')
  [long]$byteCount = 0
  if ($identity.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $identity.GetString() -cne [string]$Expected.$identityName -or
      $bytesElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
      -not $bytesElement.TryGetInt64([ref]$byteCount) -or $byteCount -ne [long]$Expected.bytes -or $byteCount -le 0 -or
      $shaElement.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
      $shaElement.GetString() -cne [string]$Expected.sha256) {
    throw "$Label does not match the current file identity."
  }
  Assert-JevHash -Value $shaElement.GetString() -Label "$Label SHA-256"
}

function Assert-JevQaValidationReceipt {
  param(
    [Parameter(Mandatory = $true)][string]$GateDirectory,
    [Parameter(Mandatory = $true)]$Source,
    [Parameter(Mandatory = $true)]$Snapshot
  )
  $path = Join-Path $GateDirectory $script:JevValidationReceiptName
  $file = Read-JevStableFile -Path $path -Label 'QA validation receipt' -IncludeBytes -MaximumBytes 65536
  $document = $null
  try {
    $document = Open-JevJsonDocument -Bytes $file.bytes -Label 'QA validation receipt'
    $root = $document.RootElement
    Assert-JevUniqueJsonProperties -Element $root -Label 'QA validation receipt'
    Assert-JevJsonPropertySet -Element $root -Expected @('schema', 'sourceHead', 'sourceTree', 'companion_bindings', 'results', 'evidence') -Label 'QA validation receipt'
    if ($root.GetProperty('schema').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $root.GetProperty('schema').GetString() -cne 'codehangar/qa-validation-receipt/3' -or
        $root.GetProperty('sourceHead').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $root.GetProperty('sourceHead').GetString() -cne [string]$Source.head -or
        $root.GetProperty('sourceTree').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $root.GetProperty('sourceTree').GetString() -cne [string]$Source.tree) {
      throw 'The QA validation receipt is not current schema /3 for this source.'
    }
    $bindings = $root.GetProperty('companion_bindings')
    Assert-JevJsonPropertySet -Element $bindings -Expected @(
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
    ) -Label 'QA validation receipt companion_bindings'
    [long]$trackedCount = 0
    [long]$lockCount = 0
    if ($bindings.GetProperty('sourceHead').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $bindings.GetProperty('sourceHead').GetString() -cne [string]$Source.head -or
        $bindings.GetProperty('sourceTree').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $bindings.GetProperty('sourceTree').GetString() -cne [string]$Source.tree -or
        $bindings.GetProperty('sourceBranch').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $bindings.GetProperty('sourceBranch').GetString() -cne [string]$Source.branch -or
        $bindings.GetProperty('trackedFilesSha256').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $bindings.GetProperty('trackedFilesSha256').GetString() -cne [string]$Snapshot.trackedFilesSha256 -or
        $bindings.GetProperty('trackedFileCount').ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $bindings.GetProperty('trackedFileCount').TryGetInt64([ref]$trackedCount) -or
        $bindings.GetProperty('readLockCount').ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $bindings.GetProperty('readLockCount').TryGetInt64([ref]$lockCount) -or
        $trackedCount -ne [long]$Snapshot.count -or $lockCount -ne $trackedCount -or
        $bindings.GetProperty('readLocksHeldThroughout').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        $bindings.GetProperty('sourceWorktreeRemovedBeforeReceiptPublication').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        $bindings.GetProperty('toolCustodyHeldThroughReceiptPublication').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        $bindings.GetProperty('sourceSnapshotMode').GetString() -cne 'exact-commit-blob-verified-detached-worktree' -or
        $bindings.GetProperty('sourceGitObjectFormat').GetString() -notin @('sha1', 'sha256') -or
        $bindings.GetProperty('toolTrustBoundary').GetString() -cne 'hash-bound local tools and runtime closures; authorship not authenticated' -or
        $bindings.GetProperty('npmAuditNetworkMode').GetString() -cne 'package-manager-offline-only' -or
        $bindings.GetProperty('cargoAuditNetworkMode').GetString() -cne 'package-manager-offline-only' -or
        $bindings.GetProperty('networkEnforcement').GetString() -cne 'package-manager-offline-only; OS egress not proven') {
      throw 'The QA validation receipt source, custody or network bindings do not match the current clean source.'
    }
    foreach ($hashName in @(
        'trackedFilesSha256', 'sourceCommitBlobInventorySha256', 'packageLockSha256',
        'cargoLockSha256', 'toolchainContractSha256', 'pwshSha256', 'npmCliSha256',
        'cargoAuditExecutableSha256', 'runtimeClosureSha256', 'npmRuntimeClosureSha256',
        'buildInputContractSha256', 'dependencyTreeSha256',
        'cargoAdvisoryDbTrackedFilesSha256', 'cargoAdvisoryDbCommitBlobInventorySha256',
        'webView2InstallerSha256'
      )) {
      $hashElement = $bindings.GetProperty($hashName)
      if ($hashElement.ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
        throw "QA validation $hashName must be a string."
      }
      Assert-JevHash -Value $hashElement.GetString() -Label "QA validation $hashName"
    }
    if ($bindings.GetProperty('cargoAdvisoryDbHead').GetString() -cnotmatch '^[0-9a-f]{40}$' -or
        $bindings.GetProperty('cargoAdvisoryDbTree').GetString() -cnotmatch '^[0-9a-f]{40}$' -or
        $bindings.GetProperty('cargoAdvisoryDbGitObjectFormat').GetString() -cne 'sha1' -or
        $bindings.GetProperty('cargoAdvisoryDbSnapshotMode').GetString() -cne 'exact-commit-blob-verified-detached-worktree' -or
        $bindings.GetProperty('cargoAdvisoryDbReadLocksHeldThroughout').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        $bindings.GetProperty('cargoAdvisoryDbWorktreeRemovedBeforeReceiptPublication').ValueKind -ne [System.Text.Json.JsonValueKind]::True) {
      throw 'The QA validation receipt has invalid exact advisory-database bindings.'
    }
    [long]$advisoryCount = 0
    [long]$advisoryLocks = 0
    if ($bindings.GetProperty('cargoAdvisoryDbTrackedFileCount').ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $bindings.GetProperty('cargoAdvisoryDbTrackedFileCount').TryGetInt64([ref]$advisoryCount) -or
        $bindings.GetProperty('cargoAdvisoryDbReadLockCount').ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $bindings.GetProperty('cargoAdvisoryDbReadLockCount').TryGetInt64([ref]$advisoryLocks) -or
        $advisoryCount -le 0 -or $advisoryLocks -ne $advisoryCount) {
      throw 'The QA validation receipt advisory read-lock count is invalid.'
    }
    foreach ($countName in @('runtimeClosureFileCount', 'npmRuntimeFileCount', 'dependencyFileCount')) {
      [long]$countValue = 0
      $countElement = $bindings.GetProperty($countName)
      if ($countElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
          -not $countElement.TryGetInt64([ref]$countValue) -or $countValue -le 0) {
        throw "QA validation $countName must be positive."
      }
    }

    $buildInputs = $bindings.GetProperty('buildInputs')
    $buildInputProperties = @(
      'schema', 'cargo_home_mode', 'cargo_config_state', 'target_mode',
      'runtime_closure_file_count', 'runtime_closure_sha256',
      'npm_runtime_file_count', 'npm_runtime_sha256',
      'source_cargo_home_path_sha256', 'cargo_cache_file_count', 'cargo_cache_sha256',
      'cargo_index_file_count', 'cargo_index_sha256', 'cargo_source_file_count',
      'cargo_source_sha256', 'dependency_file_count', 'dependency_sha256', 'npm_config_sha256',
      'rust_sysroot_path_sha256', 'rust_sysroot_file_count', 'rust_sysroot_sha256',
      'msvc_root_path_sha256', 'msvc_file_count', 'msvc_sha256',
      'windows_sdk_root_path_sha256', 'windows_sdk_version', 'windows_sdk_file_count',
      'windows_sdk_sha256', 'nsis_file_count', 'nsis_sha256', 'compiler_sha256',
      'linker_sha256', 'librarian_sha256', 'resource_compiler_sha256',
      'manifest_tool_sha256', 'environment_sha256', 'contract_sha256'
    )
    Assert-JevJsonPropertySet -Element $buildInputs -Expected $buildInputProperties -Label 'QA validation buildInputs'
    if ($buildInputs.GetProperty('schema').GetString() -cne 'codehangar/release-build-inputs/3' -or
        $buildInputs.GetProperty('cargo_home_mode').GetString() -cne 'isolated-lockfile-materialized' -or
        $buildInputs.GetProperty('cargo_config_state').GetString() -cne 'absent-continuously-watched' -or
        $buildInputs.GetProperty('target_mode').GetString() -cne 'fresh-random-source-snapshot' -or
        $buildInputs.GetProperty('windows_sdk_version').GetString() -cnotmatch '^[0-9]+(?:\.[0-9]+){2,3}$') {
      throw 'The QA validation buildInputs /3 semantics are unsupported.'
    }
    foreach ($countName in @(
        'runtime_closure_file_count', 'npm_runtime_file_count', 'cargo_cache_file_count',
        'cargo_index_file_count', 'cargo_source_file_count', 'dependency_file_count',
        'rust_sysroot_file_count', 'msvc_file_count', 'windows_sdk_file_count', 'nsis_file_count'
      )) {
      [long]$countValue = 0
      $countElement = $buildInputs.GetProperty($countName)
      if ($countElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
          -not $countElement.TryGetInt64([ref]$countValue) -or $countValue -le 0) {
        throw "QA validation buildInputs.$countName must be positive."
      }
    }
    foreach ($hashName in @($buildInputProperties | Where-Object { $_ -like '*sha256' })) {
      $hashElement = $buildInputs.GetProperty($hashName)
      if ($hashElement.ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
        throw "QA validation buildInputs.$hashName must be a string."
      }
      Assert-JevHash -Value $hashElement.GetString() -Label "QA validation buildInputs.$hashName"
    }
    if ($buildInputs.GetProperty('runtime_closure_file_count').GetInt64() -ne $bindings.GetProperty('runtimeClosureFileCount').GetInt64() -or
        $buildInputs.GetProperty('runtime_closure_sha256').GetString() -cne $bindings.GetProperty('runtimeClosureSha256').GetString() -or
        $buildInputs.GetProperty('npm_runtime_file_count').GetInt64() -ne $bindings.GetProperty('npmRuntimeFileCount').GetInt64() -or
        $buildInputs.GetProperty('npm_runtime_sha256').GetString() -cne $bindings.GetProperty('npmRuntimeClosureSha256').GetString() -or
        $buildInputs.GetProperty('dependency_file_count').GetInt64() -ne $bindings.GetProperty('dependencyFileCount').GetInt64() -or
        $buildInputs.GetProperty('dependency_sha256').GetString() -cne $bindings.GetProperty('dependencyTreeSha256').GetString() -or
        $buildInputs.GetProperty('contract_sha256').GetString() -cne $bindings.GetProperty('buildInputContractSha256').GetString()) {
      throw 'The QA validation buildInputs /3 contract is inconsistent with its companion bindings.'
    }
    $contractProperties = @($buildInputProperties | Where-Object { $_ -cne 'contract_sha256' })
    if ((Get-JevJsonObjectContractSha256 -Element $buildInputs -OrderedProperties $contractProperties -Label 'QA validation buildInputs') -cne
        $buildInputs.GetProperty('contract_sha256').GetString()) {
      throw 'The QA validation buildInputs /3 contract hash is invalid.'
    }
    $reportedDbCommit = $bindings.GetProperty('cargoAuditReportedDbCommit')
    if ($reportedDbCommit.ValueKind -ne [System.Text.Json.JsonValueKind]::Null -and
        ($reportedDbCommit.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
         $reportedDbCommit.GetString() -cne $bindings.GetProperty('cargoAdvisoryDbHead').GetString())) {
      throw 'The QA validation receipt reports a different advisory database commit.'
    }

    $names = @('localCi', 'connectorBuild', 'npmAuditVulnerabilities', 'cargoAuditVulnerabilities')
    $expectedPaths = @{
      localCi = 'local-ci.log'; connectorBuild = 'connector-build.log'
      npmAuditVulnerabilities = 'npm-audit.json'; cargoAuditVulnerabilities = 'cargo-audit.json'
    }
    $results = $root.GetProperty('results')
    $evidence = $root.GetProperty('evidence')
    $boundEvidence = $bindings.GetProperty('evidence')
    Assert-JevJsonPropertySet -Element $results -Expected $names -Label 'QA validation results'
    Assert-JevJsonPropertySet -Element $evidence -Expected $names -Label 'QA validation evidence'
    Assert-JevJsonPropertySet -Element $boundEvidence -Expected $names -Label 'QA validation bound evidence'
    if ($results.GetProperty('localCi').GetString() -cne 'passed' -or
        $results.GetProperty('connectorBuild').GetString() -cne 'passed') {
      throw 'The QA validation receipt does not report both build lanes passed.'
    }
    foreach ($audit in @('npmAuditVulnerabilities', 'cargoAuditVulnerabilities')) {
      [long]$value = -1
      if (-not $results.GetProperty($audit).TryGetInt64([ref]$value) -or $value -ne 0) {
        throw 'The QA validation receipt does not report zero vulnerabilities.'
      }
    }
    foreach ($name in $names) {
      $record = $evidence.GetProperty($name)
      $bound = $boundEvidence.GetProperty($name)
      Assert-JevJsonPropertySet -Element $record -Expected @('path', 'sha256') -Label "QA validation evidence.$name"
      Assert-JevJsonPropertySet -Element $bound -Expected @('bytes', 'sha256') -Label "QA validation bound evidence.$name"
      [long]$boundBytes = 0
      if ($record.GetProperty('path').GetString() -cne [string]$expectedPaths[$name] -or
          $record.GetProperty('sha256').GetString() -cne $bound.GetProperty('sha256').GetString() -or
          -not $bound.GetProperty('bytes').TryGetInt64([ref]$boundBytes) -or $boundBytes -le 0) {
        throw "QA validation evidence $name is inconsistent."
      }
      $companion = Read-JevStableFile -Path (Join-Path $GateDirectory ([string]$expectedPaths[$name])) -Label "QA validation evidence $name" -MaximumBytes 67108864
      if ($companion.length -ne $boundBytes -or $companion.sha256 -cne $record.GetProperty('sha256').GetString()) {
        throw "QA validation evidence $name has drifted."
      }
    }
    return [pscustomobject]@{
      path = $script:JevValidationReceiptName
      bytes = $file.length
      sha256 = $file.sha256
      schema = 'codehangar/qa-validation-receipt/3'
    }
  } finally {
    if ($null -ne $document) { $document.Dispose() }
    if ($null -ne $file.bytes) { [Array]::Clear($file.bytes, 0, $file.bytes.Length) }
  }
}

function Get-JevProviderProfile {
  param([Parameter(Mandatory = $true)][string]$WireName)
  foreach ($candidate in $script:JevProviderProfiles.Values) {
    if ($candidate.provider -ceq $WireName) { return $candidate }
  }
  throw 'The Jev live evidence names an unknown provider.'
}

function Get-JevExamplePaths {
  param([Parameter(Mandatory = $true)]$ProviderProfile)
  $example = [string]$ProviderProfile.example
  return [pscustomobject]@{
    sourceRecorded = "crates/hangar-ai/examples/$example.rs"
    sourceLocal = "crates\hangar-ai\examples\$example.rs"
    executableRecorded = "target/debug/examples/$example.exe"
    executableLocal = "target\debug\examples\$example.exe"
    executableName = "$example.exe"
  }
}

function Assert-JevResolvedModel {
  param(
    [Parameter(Mandatory = $true)][string]$Model,
    [Parameter(Mandatory = $true)]$ProviderProfile
  )
  if ($Model.Length -gt 128 -or $Model -cnotmatch [string]$ProviderProfile.resolvedModelPattern) {
    throw 'The live result does not name a validated resolved Jev revision.'
  }
}

function Get-JevReceiptProviderProfile {
  param([Parameter(Mandatory = $true)][string]$Path)
  # Only selects which provider profile the full validation re-derives; every field it reads
  # is checked again, against that profile, by Assert-JevReceiptBundle.
  $file = Read-JevStableFile -Path $Path -Label 'Jev live receipt' -IncludeBytes -MaximumBytes 65536
  $document = $null
  try {
    $document = Open-JevJsonDocument -Bytes $file.bytes -Label 'Jev live receipt'
    $root = $document.RootElement
    Assert-JevUniqueJsonProperties -Element $root -Label 'Jev live receipt'
    $child = {
      param($Element, [string]$Name)
      if ($null -eq $Element -or $Element.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) { return $null }
      $found = @($Element.EnumerateObject() | Where-Object { $_.Name -ceq $Name })
      if ($found.Count -ne 1) { return $null }
      return $found[0].Value
    }
    $schema = & $child $root 'schema'
    if ($null -eq $schema -or $schema.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $schema.GetString() -cne $script:JevReceiptSchema) {
      throw "The Jev live receipt is not current schema $($script:JevReceiptSchema); older receipts are refused."
    }
    $providerElement = & $child (& $child (& $child $root 'evidence') 'validated') 'provider'
    if ($null -eq $providerElement -or $providerElement.ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
      throw 'The Jev live receipt does not name its provider.'
    }
    return Get-JevProviderProfile -WireName $providerElement.GetString()
  } finally {
    if ($null -ne $document) { $document.Dispose() }
    if ($null -ne $file.bytes) { [Array]::Clear($file.bytes, 0, $file.bytes.Length) }
  }
}

function Assert-JevLiveOutput {
  param(
    [Parameter(Mandatory = $true)][byte[]]$Bytes,
    [Parameter(Mandatory = $true)][string]$Label,
    [Parameter(Mandatory = $true)]$ProviderProfile
  )
  if ($Bytes.Length -le 1 -or $Bytes.Length -gt 16384) { throw "$Label has an invalid byte length." }
  Assert-JevNoSensitiveOutput -Bytes $Bytes -Label $Label
  $text = ConvertFrom-JevStrictUtf8 -Bytes $Bytes -Label $Label
  if (-not $text.EndsWith("`n", [StringComparison]::Ordinal) -or
      $text.EndsWith("`n`n", [StringComparison]::Ordinal) -or $text.IndexOf("`r", [StringComparison]::Ordinal) -ge 0) {
    throw "$Label must be one compact JSON object followed by one LF."
  }
  $json = $text.Substring(0, $text.Length - 1)
  if ($json.IndexOfAny([char[]]@(' ', "`t", "`n", "`r")) -ge 0) {
    throw "$Label must be compact JSON without whitespace."
  }
  $document = $null
  try {
    $document = Open-JevJsonDocument -Bytes $script:JevUtf8.GetBytes($json) -Label $Label
    $root = $document.RootElement
    Assert-JevUniqueJsonProperties -Element $root -Label $Label
    Assert-JevJsonPropertySet -Element $root -Expected $script:JevLiveFieldNames -Label $Label
    foreach ($name in @('schema', 'provider', 'endpoint', 'requestedModel', 'resolvedModel', 'choice', 'evidenceFingerprint')) {
      if ($root.GetProperty($name).ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
        throw "$Label contains a non-string identity or result field."
      }
    }
    if ($root.GetRawText() -cne $json -or
        $root.GetProperty('schema').GetString() -cne $script:JevLiveOutputSchema -or
        $root.GetProperty('provider').GetString() -cne [string]$ProviderProfile.provider -or
        $root.GetProperty('endpoint').GetString() -cne [string]$ProviderProfile.endpoint -or
        $root.GetProperty('requestedModel').GetString() -cne [string]$ProviderProfile.requestedModel) {
      throw "$Label does not identify the exact Jev production request for $($ProviderProfile.name)."
    }
    $resolvedModel = $root.GetProperty('resolvedModel').GetString()
    Assert-JevResolvedModel -Model $resolvedModel -ProviderProfile $ProviderProfile
    $choice = $root.GetProperty('choice').GetString()
    if ($choice -cnotin @('yes', 'no', 'needs_user_review')) { throw "$Label contains an invalid choice." }
    [double]$confidence = [double]::NaN
    $confidenceElement = $root.GetProperty('confidence')
    if ($confidenceElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $confidenceElement.TryGetDouble([ref]$confidence) -or [double]::IsNaN($confidence) -or
        [double]::IsInfinity($confidence) -or $confidence -lt 0.0 -or $confidence -gt 1.0) {
      throw "$Label contains an invalid confidence."
    }
    [long]$elapsedMs = 0
    $elapsedElement = $root.GetProperty('elapsedMs')
    if ($elapsedElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $elapsedElement.TryGetInt64([ref]$elapsedMs) -or $elapsedMs -le 0) {
      throw "$Label contains an invalid elapsed time."
    }
    if ($root.GetProperty('synthetic').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        $root.GetProperty('explicitSend').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        $root.GetProperty('mutationCapability').ValueKind -ne [System.Text.Json.JsonValueKind]::False -or
        $root.GetProperty('mutationAttempted').ValueKind -ne [System.Text.Json.JsonValueKind]::False) {
      throw "$Label does not preserve its synthetic, explicit-send and no-mutation contract."
    }
    $fingerprint = $root.GetProperty('evidenceFingerprint').GetString()
    if ($fingerprint -cnotmatch '^[0-9a-f]{64}$') { throw "$Label has no synthetic evidence fingerprint." }
    return [pscustomobject]@{
      schema = $script:JevLiveOutputSchema
      provider = [string]$ProviderProfile.provider
      endpoint = [string]$ProviderProfile.endpoint
      requestedModel = [string]$ProviderProfile.requestedModel
      resolvedModel = $resolvedModel
      choice = $choice
      confidence = $confidence
      elapsedMs = $elapsedMs
      synthetic = $true
      explicitSend = $true
      mutationCapability = $false
      mutationAttempted = $false
      evidenceFingerprint = $fingerprint
    }
  } finally {
    if ($null -ne $document) { $document.Dispose() }
  }
}

function Write-JevNewBytes {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][byte[]]$Bytes
  )
  $stream = $null
  try {
    $stream = [IO.FileStream]::new([IO.Path]::GetFullPath($Path), [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    $stream.Write($Bytes, 0, $Bytes.Length)
    $stream.Flush($true)
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
  }
}

function Publish-JevNewFile {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][byte[]]$Bytes,
    [Parameter(Mandatory = $true)][string]$PendingPrefix,
    [Parameter(Mandatory = $true)][int]$MaximumBytes
  )
  $fullPath = [IO.Path]::GetFullPath($Path)
  if ($Bytes.Length -le 0 -or $Bytes.Length -gt $MaximumBytes) { throw 'Generated Jev evidence has an invalid byte length.' }
  if (Test-Path -LiteralPath $fullPath) { throw 'Jev evidence output already exists; it will not be overwritten.' }
  $pendingPath = Join-Path ([IO.Path]::GetDirectoryName($fullPath)) ($PendingPrefix + [guid]::NewGuid().ToString('N'))
  try {
    Write-JevNewBytes -Path $pendingPath -Bytes $Bytes
    $pending = Read-JevStableFile -Path $pendingPath -Label 'Pending Jev evidence' -IncludeBytes -MaximumBytes $MaximumBytes
    try {
      if ($pending.length -ne $Bytes.Length -or $pending.sha256 -cne (Get-JevSha256Bytes -Bytes $Bytes)) {
        throw 'Pending Jev evidence did not retain its exact bytes.'
      }
    } finally {
      if ($null -ne $pending.bytes) { [Array]::Clear($pending.bytes, 0, $pending.bytes.Length) }
    }
    if (Test-Path -LiteralPath $fullPath) { throw 'Jev evidence output already exists; it will not be overwritten.' }
    [IO.File]::Move($pendingPath, $fullPath, $false)
  } catch {
    if (Test-Path -LiteralPath $pendingPath -PathType Leaf) { [IO.File]::Delete($pendingPath) }
    throw
  }
}

function Publish-JevExecutable {
  param(
    [Parameter(Mandatory = $true)][string]$SourcePath,
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)]$ProviderProfile
  )
  $paths = Get-JevExamplePaths -ProviderProfile $ProviderProfile
  $destinationDirectory = Join-Path $RepoRoot 'target\debug\examples'
  [void][IO.Directory]::CreateDirectory($destinationDirectory)
  [void](Assert-JevDirectoryChain -Path $destinationDirectory -StopAt $RepoRoot -Label 'Canonical Jev executable directory')
  $destination = Join-Path $destinationDirectory $paths.executableName
  if (Test-Path -LiteralPath $destination) {
    [void](Assert-JevRegularFile -Path $destination -Label 'Existing canonical Jev executable')
  }
  $source = Read-JevStableFile -Path $SourcePath -Label 'Isolated Jev executable' -IncludeBytes -MaximumBytes 134217728
  $pending = Join-Path $destinationDirectory ('.' + [string]$ProviderProfile.example + '.pending-' + [guid]::NewGuid().ToString('N') + '.exe')
  try {
    Write-JevNewBytes -Path $pending -Bytes $source.bytes
    $pendingEvidence = Read-JevStableFile -Path $pending -Label 'Pending canonical Jev executable'
    if ($pendingEvidence.length -ne $source.length -or $pendingEvidence.sha256 -cne $source.sha256) {
      throw 'The pending canonical Jev executable does not match the isolated build output.'
    }
    [IO.File]::Move($pending, $destination, $true)
    $lock = Open-JevExactReadLock -Path $destination -ExpectedSha256 $source.sha256 `
      -ExpectedBytes $source.length -Label 'Canonical Jev executable'
    return [pscustomobject]@{
      lock = $lock
      record = [ordered]@{ path = $paths.executableRecorded; bytes = $source.length; sha256 = $source.sha256 }
    }
  } catch {
    if (Test-Path -LiteralPath $pending -PathType Leaf) { [IO.File]::Delete($pending) }
    throw
  } finally {
    if ($null -ne $source.bytes) { [Array]::Clear($source.bytes, 0, $source.bytes.Length) }
  }
}

function Assert-JevBuildContractCurrent {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)]$BootstrapTools,
    [Parameter(Mandatory = $true)]$Snapshot,
    [Parameter(Mandatory = $true)]$Expected
  )
  $current = Get-JevBuildContract -RepoRoot $RepoRoot -Tools $BootstrapTools -Snapshot $Snapshot
  if (($current.evidence | ConvertTo-Json -Depth 8 -Compress) -cne ($Expected.evidence | ConvertTo-Json -Depth 8 -Compress)) {
    throw 'The Jev toolchain, Cargo home, Rustup home or Cargo configuration contract drifted.'
  }
}

function Assert-JevGateInventory {
  param(
    [Parameter(Mandatory = $true)][string]$GateDirectory,
    [Parameter(Mandatory = $true)]
    [ValidateSet('Base', 'WithLog', 'Complete')]
    [string]$State
  )
  $expected = @(
    'cargo-audit.json',
    'connector-build.log',
    'local-ci.log',
    'npm-audit.json',
    $script:JevValidationReceiptName
  )
  if ($State -in @('WithLog', 'Complete')) { $expected += $script:JevLogName }
  if ($State -eq 'Complete') { $expected += $script:JevReceiptName }

  Assert-JevNoAlternateDataStreams -Path $GateDirectory -Label 'Jev live gate directory'
  $items = @(Get-ChildItem -LiteralPath $GateDirectory -Force -ErrorAction Stop)
  foreach ($item in $items) {
    if ($item.PSIsContainer -or (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0)) {
      throw "The Jev live gate contains an unexpected directory or reparse point: $($item.Name)."
    }
    [void](Assert-JevRegularFile -Path $item.FullName -Label "Jev live gate item '$($item.Name)'")
  }

  $actualNames = @($items | ForEach-Object { [string]$_.Name })
  $expectedNames = @($expected)
  [Array]::Sort($actualNames, [StringComparer]::Ordinal)
  [Array]::Sort($expectedNames, [StringComparer]::Ordinal)
  if (($actualNames -join "`n") -cne ($expectedNames -join "`n")) {
    throw "The Jev live gate $State inventory must contain exactly: $($expectedNames -join ', ')."
  }
}

function New-JevFileRecord {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label,
    [Parameter(Mandatory = $true)][string]$RecordedPath
  )
  $file = Read-JevStableFile -Path $Path -Label $Label
  return [ordered]@{ path = $RecordedPath; bytes = $file.length; sha256 = $file.sha256 }
}

function New-JevToolRecord {
  param([Parameter(Mandatory = $true)]$Tool)
  return [ordered]@{ name = [string]$Tool.name; bytes = [long]$Tool.bytes; sha256 = [string]$Tool.sha256 }
}

function New-JevReceiptObject {
  param(
    [Parameter(Mandatory = $true)]$Source,
    [Parameter(Mandatory = $true)]$Snapshot,
    [Parameter(Mandatory = $true)][int]$ReadLockCount,
    [Parameter(Mandatory = $true)]$ValidationReceipt,
    [Parameter(Mandatory = $true)][string]$ExpectedValidationReceiptSha256,
    [Parameter(Mandatory = $true)]$Artifacts,
    [Parameter(Mandatory = $true)]$BuildContract,
    [Parameter(Mandatory = $true)][int]$TimeoutSeconds,
    [Parameter(Mandatory = $true)]$LogRecord,
    [Parameter(Mandatory = $true)]$Validated
  )
  Assert-JevHash -Value $ExpectedValidationReceiptSha256 -Label 'Expected QA validation receipt SHA-256'
  if ([string]$ValidationReceipt.sha256 -cne $ExpectedValidationReceiptSha256) {
    throw 'The Jev receipt cannot bind a QA validation receipt different from the external expected hash.'
  }
  return [ordered]@{
    schema = $script:JevReceiptSchema
    source = [ordered]@{
      head = [string]$Source.head
      tree = [string]$Source.tree
      branch = [string]$Source.branch
      trackedFilesSha256 = [string]$Snapshot.trackedFilesSha256
      trackedFileCount = [long]$Snapshot.count
      readLockCount = [long]$ReadLockCount
      readLocksHeldThroughout = $true
    }
    validationReceipt = [ordered]@{
      path = [string]$ValidationReceipt.path
      bytes = [long]$ValidationReceipt.bytes
      sha256 = [string]$ValidationReceipt.sha256
      schema = [string]$ValidationReceipt.schema
      expectedSha256 = $ExpectedValidationReceiptSha256
      expectedHashMatchedBeforeBuildAndNetwork = $true
      readLockHeldThroughReceiptPublication = $true
    }
    artifacts = $Artifacts
    build = $BuildContract
    execution = [ordered]@{
      offlineBuild = $true
      strictChildEnvironment = $true
      timeoutSeconds = $TimeoutSeconds
      toolTrustBoundary = $script:JevToolTrust
    }
    evidence = [ordered]@{
      log = $LogRecord
      validated = [ordered]@{
        schema = [string]$Validated.schema
        provider = [string]$Validated.provider
        endpoint = [string]$Validated.endpoint
        requestedModel = [string]$Validated.requestedModel
        resolvedModel = [string]$Validated.resolvedModel
        choice = [string]$Validated.choice
        confidence = [double]$Validated.confidence
        elapsedMs = [long]$Validated.elapsedMs
        synthetic = [bool]$Validated.synthetic
        explicitSend = [bool]$Validated.explicitSend
        mutationCapability = [bool]$Validated.mutationCapability
        mutationAttempted = [bool]$Validated.mutationAttempted
        evidenceFingerprint = [string]$Validated.evidenceFingerprint
      }
    }
  }
}

function Assert-JevReceiptBundle {
  param(
    [Parameter(Mandatory = $true)][string]$GateDirectory,
    [Parameter(Mandatory = $true)]$Source,
    [Parameter(Mandatory = $true)]$Snapshot,
    [Parameter(Mandatory = $true)][int]$ReadLockCount,
    [Parameter(Mandatory = $true)]$ValidationReceipt,
    [Parameter(Mandatory = $true)][string]$ExpectedValidationReceiptSha256,
    [Parameter(Mandatory = $true)]$Artifacts,
    [Parameter(Mandatory = $true)]$BuildContract,
    [Parameter(Mandatory = $true)]$ProviderProfile,
    [byte[]]$ReceiptBytes,
    [byte[]]$LogBytes
  )
  Assert-JevHash -Value $ExpectedValidationReceiptSha256 -Label 'Expected QA validation receipt SHA-256'
  if ([string]$ValidationReceipt.sha256 -cne $ExpectedValidationReceiptSha256) {
    throw 'The Jev receipt validator was given inconsistent QA validation root hashes.'
  }
  $providerPaths = Get-JevExamplePaths -ProviderProfile $ProviderProfile
  if ([string]$Artifacts.example.path -cne $providerPaths.sourceRecorded -or
      [string]$Artifacts.executable.path -cne $providerPaths.executableRecorded) {
    throw "The Jev receipt validator was given an example or executable that is not $($ProviderProfile.name)'s."
  }
  $hasReceiptBytes = $PSBoundParameters.ContainsKey('ReceiptBytes')
  $hasLogBytes = $PSBoundParameters.ContainsKey('LogBytes')
  if ($hasReceiptBytes -ne $hasLogBytes) { throw 'Generated Jev receipt validation requires both receipt and log bytes.' }
  if ($hasReceiptBytes) {
    Assert-JevGateInventory -GateDirectory $GateDirectory -State WithLog
    if ($null -eq $ReceiptBytes -or $ReceiptBytes.Length -le 0 -or $ReceiptBytes.Length -gt 65536) {
      throw 'Generated Jev receipt bytes have an invalid length.'
    }
    if ($null -eq $LogBytes -or $LogBytes.Length -le 0 -or $LogBytes.Length -gt 16384) {
      throw 'Generated Jev log bytes have an invalid length.'
    }
    [byte[]]$receiptCopy = $ReceiptBytes.Clone()
    [byte[]]$logCopy = $LogBytes.Clone()
    $receiptFile = [pscustomobject]@{
      path = (Join-Path $GateDirectory $script:JevReceiptName)
      bytes = $receiptCopy
      length = [long]$receiptCopy.Length
      sha256 = Get-JevSha256Bytes -Bytes $receiptCopy
    }
    $logFile = [pscustomobject]@{
      path = (Join-Path $GateDirectory $script:JevLogName)
      bytes = $logCopy
      length = [long]$logCopy.Length
      sha256 = Get-JevSha256Bytes -Bytes $logCopy
    }
  } else {
    Assert-JevGateInventory -GateDirectory $GateDirectory -State Complete
    $receiptFile = Read-JevStableFile -Path (Join-Path $GateDirectory $script:JevReceiptName) -Label 'Jev live receipt' -IncludeBytes -MaximumBytes 65536
    $logFile = Read-JevStableFile -Path (Join-Path $GateDirectory $script:JevLogName) -Label 'Jev live log' -IncludeBytes -MaximumBytes 16384
  }
  $validated = Assert-JevLiveOutput -Bytes $logFile.bytes -Label 'Jev live log' -ProviderProfile $ProviderProfile
  $document = $null
  try {
    $document = Open-JevJsonDocument -Bytes $receiptFile.bytes -Label 'Jev live receipt'
    $root = $document.RootElement
    Assert-JevUniqueJsonProperties -Element $root -Label 'Jev live receipt'
    Assert-JevJsonPropertySet -Element $root -Expected @('schema', 'source', 'validationReceipt', 'artifacts', 'build', 'execution', 'evidence') -Label 'Jev live receipt'
    if ($root.GetProperty('schema').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $root.GetProperty('schema').GetString() -cne $script:JevReceiptSchema) {
      throw "The Jev live receipt is not current schema $($script:JevReceiptSchema); older receipts are refused."
    }

    $sourceElement = $root.GetProperty('source')
    Assert-JevJsonPropertySet -Element $sourceElement -Expected @('head', 'tree', 'branch', 'trackedFilesSha256', 'trackedFileCount', 'readLockCount', 'readLocksHeldThroughout') -Label 'Jev live receipt source'
    [long]$trackedCount = 0
    [long]$lockCount = 0
    if ($sourceElement.GetProperty('head').GetString() -cne [string]$Source.head -or
        $sourceElement.GetProperty('tree').GetString() -cne [string]$Source.tree -or
        $sourceElement.GetProperty('branch').GetString() -cne [string]$Source.branch -or
        $sourceElement.GetProperty('trackedFilesSha256').GetString() -cne [string]$Snapshot.trackedFilesSha256 -or
        -not $sourceElement.GetProperty('trackedFileCount').TryGetInt64([ref]$trackedCount) -or
        -not $sourceElement.GetProperty('readLockCount').TryGetInt64([ref]$lockCount) -or
        $trackedCount -ne [long]$Snapshot.count -or $lockCount -ne $ReadLockCount -or $lockCount -ne $trackedCount -or
        $sourceElement.GetProperty('readLocksHeldThroughout').ValueKind -ne [System.Text.Json.JsonValueKind]::True) {
      throw 'The Jev live receipt is not bound to the current locked source.'
    }

    $validation = $root.GetProperty('validationReceipt')
    Assert-JevJsonPropertySet -Element $validation -Expected @(
      'path', 'bytes', 'sha256', 'schema', 'expectedSha256',
      'expectedHashMatchedBeforeBuildAndNetwork', 'readLockHeldThroughReceiptPublication'
    ) -Label 'Jev live validationReceipt'
    [long]$validationBytes = 0
    if ($validation.GetProperty('path').GetString() -cne [string]$ValidationReceipt.path -or
        -not $validation.GetProperty('bytes').TryGetInt64([ref]$validationBytes) -or
        $validationBytes -ne [long]$ValidationReceipt.bytes -or
        $validation.GetProperty('sha256').GetString() -cne [string]$ValidationReceipt.sha256 -or
        $validation.GetProperty('schema').GetString() -cne 'codehangar/qa-validation-receipt/3' -or
        $validation.GetProperty('expectedSha256').GetString() -cne $ExpectedValidationReceiptSha256 -or
        $validation.GetProperty('expectedSha256').GetString() -cne [string]$ValidationReceipt.sha256 -or
        $validation.GetProperty('expectedHashMatchedBeforeBuildAndNetwork').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        $validation.GetProperty('readLockHeldThroughReceiptPublication').ValueKind -ne [System.Text.Json.JsonValueKind]::True) {
      throw 'The Jev live receipt is not bound to the externally selected QA validation receipt bytes.'
    }
    Assert-JevHash -Value $validation.GetProperty('expectedSha256').GetString() -Label 'Jev live expected validation receipt SHA-256'

    $artifactElement = $root.GetProperty('artifacts')
    Assert-JevJsonPropertySet -Element $artifactElement -Expected @('script', 'example', 'executable', 'tools') -Label 'Jev live artifacts'
    Assert-JevFileRecordElement -Element $artifactElement.GetProperty('script') -Expected $Artifacts.script -Label 'Jev runner artifact'
    Assert-JevFileRecordElement -Element $artifactElement.GetProperty('example') -Expected $Artifacts.example -Label 'Jev example artifact'
    Assert-JevFileRecordElement -Element $artifactElement.GetProperty('executable') -Expected $Artifacts.executable -Label 'Jev executable artifact'
    $toolsElement = $artifactElement.GetProperty('tools')
    Assert-JevJsonPropertySet -Element $toolsElement -Expected @('pwsh', 'git', 'cargo', 'rustc') -Label 'Jev live tools'
    foreach ($name in @('pwsh', 'git', 'cargo', 'rustc')) {
      Assert-JevFileRecordElement -Element $toolsElement.GetProperty($name) -Expected $Artifacts.tools[$name] -Label "Jev $name tool" -WithName
    }

    $build = $root.GetProperty('build')
    $expectedBuildNames = @($BuildContract.PSObject.Properties | ForEach-Object { [string]$_.Name })
    Assert-JevJsonPropertySet -Element $build -Expected $expectedBuildNames -Label 'Jev live build contract'
    if ($build.GetRawText() -cne ($BuildContract | ConvertTo-Json -Depth 8 -Compress)) {
      throw 'The Jev live receipt is not bound to the current isolated build contract.'
    }
    Assert-JevHash -Value $build.GetProperty('contractSha256').GetString() -Label 'Jev build contract SHA-256'

    $execution = $root.GetProperty('execution')
    Assert-JevJsonPropertySet -Element $execution -Expected @('offlineBuild', 'strictChildEnvironment', 'timeoutSeconds', 'toolTrustBoundary') -Label 'Jev live execution'
    [long]$recordedTimeout = 0
    if ($execution.GetProperty('offlineBuild').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        $execution.GetProperty('strictChildEnvironment').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        -not $execution.GetProperty('timeoutSeconds').TryGetInt64([ref]$recordedTimeout) -or
        $recordedTimeout -lt 5 -or $recordedTimeout -gt 300 -or
        $execution.GetProperty('toolTrustBoundary').GetString() -cne $script:JevToolTrust) {
      throw 'The Jev live execution contract is invalid.'
    }

    $evidence = $root.GetProperty('evidence')
    Assert-JevJsonPropertySet -Element $evidence -Expected @('log', 'validated') -Label 'Jev live evidence'
    Assert-JevFileRecordElement -Element $evidence.GetProperty('log') -Expected ([pscustomobject]@{ path = $script:JevLogName; bytes = $logFile.length; sha256 = $logFile.sha256 }) -Label 'Jev live log record'
    $result = $evidence.GetProperty('validated')
    Assert-JevJsonPropertySet -Element $result -Expected $script:JevLiveFieldNames -Label 'Jev live validated result'
    $resultBytes = $script:JevUtf8.GetBytes($result.GetRawText() + "`n")
    $resultValidated = Assert-JevLiveOutput -Bytes $resultBytes -Label 'Jev live receipt validated result' -ProviderProfile $ProviderProfile
    foreach ($name in $script:JevLiveFieldNames) {
      if ($resultValidated.$name -cne $validated.$name) { throw "The Jev live receipt does not match log field $name." }
    }
    return [pscustomobject]@{ receipt = $receiptFile; log = $logFile; validated = $validated; timeoutSeconds = $recordedTimeout }
  } finally {
    if ($null -ne $document) { $document.Dispose() }
    if ($null -ne $receiptFile.bytes) { [Array]::Clear($receiptFile.bytes, 0, $receiptFile.bytes.Length) }
    if ($null -ne $logFile.bytes) { [Array]::Clear($logFile.bytes, 0, $logFile.bytes.Length) }
  }
}

function Assert-JevArtifactSetCurrent {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)]$Artifacts,
    [Parameter(Mandatory = $true)]$Tools,
    [Parameter(Mandatory = $true)]$ProviderProfile
  )
  $providerPaths = Get-JevExamplePaths -ProviderProfile $ProviderProfile
  $currentPwsh = Resolve-JevTool -Name ([string]$Tools.pwsh.name) -ExplicitPath ([string]$Tools.pwsh.path)
  $currentGit = Resolve-JevTool -Name ([string]$Tools.git.name) -ExplicitPath ([string]$Tools.git.path)
  $currentCargo = Resolve-JevTool -Name ([string]$Tools.cargo.name) -ExplicitPath ([string]$Tools.cargo.path)
  $currentRustc = Resolve-JevTool -Name ([string]$Tools.rustc.name) -ExplicitPath ([string]$Tools.rustc.path)
  $current = [ordered]@{
    script = New-JevFileRecord -Path (Join-Path $RepoRoot 'scripts\run-jev-live-smoke.ps1') -Label 'Jev runner' -RecordedPath 'scripts/run-jev-live-smoke.ps1'
    example = New-JevFileRecord -Path (Join-Path $RepoRoot $providerPaths.sourceLocal) -Label 'Jev example' -RecordedPath $providerPaths.sourceRecorded
    executable = New-JevFileRecord -Path (Join-Path $RepoRoot $providerPaths.executableLocal) -Label 'Jev example executable' -RecordedPath $providerPaths.executableRecorded
    tools = [ordered]@{
      pwsh = New-JevToolRecord -Tool $currentPwsh
      git = New-JevToolRecord -Tool $currentGit
      cargo = New-JevToolRecord -Tool $currentCargo
      rustc = New-JevToolRecord -Tool $currentRustc
    }
  }
  if (($current | ConvertTo-Json -Depth 8 -Compress) -cne ($Artifacts | ConvertTo-Json -Depth 8 -Compress)) {
    throw 'A bound Jev runner, example, executable or tool has drifted.'
  }
}

function Assert-JevBuildInputLocks {
  param([Parameter(Mandatory = $true)]$Context)
  if (@($Context.cargoInputLocks).Count -ne [long]$Context.buildContract.evidence.cargoInputReadLockCount -or
      @($Context.toolchainLocks).Count -ne [long]$Context.buildContract.evidence.toolchainReadLockCount) {
    throw 'The Jev Cargo input or toolchain read-lock set is incomplete.'
  }
  foreach ($lock in @($Context.toolLocks)) { Assert-JevExactReadLock -Lock $lock }
  [CodeHangarJevFileCustody]::AssertLocks([CodeHangarJevLockedFile[]]@($Context.cargoInputLocks))
  [CodeHangarJevFileCustody]::AssertLocks([CodeHangarJevLockedFile[]]@($Context.toolchainLocks))
}

function Get-JevRunContext {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$GateDirectory,
    [Parameter(Mandatory = $true)]$ValidationReceiptLock,
    [Parameter(Mandatory = $true)]$ProviderProfile,
    [switch]$RequireExecutable
  )
  $providerPaths = Get-JevExamplePaths -ProviderProfile $ProviderProfile
  Assert-JevExactReadLock -Lock $ValidationReceiptLock
  if (-not [string]::Equals(
      [IO.Path]::GetFullPath([string]$ValidationReceiptLock.path),
      [IO.Path]::GetFullPath((Join-Path $GateDirectory $script:JevValidationReceiptName)),
      [StringComparison]::OrdinalIgnoreCase
    )) {
    throw 'The QA validation receipt read lock is not for the selected gate.'
  }
  $pwshPath = [Environment]::ProcessPath
  $bootstrapTools = [pscustomobject]@{
    pwsh = Resolve-JevTool -Name 'pwsh' -ExplicitPath $pwshPath
    git = Resolve-JevTool -Name 'git.exe'
    cargo = Resolve-JevTool -Name 'cargo.exe'
    rustc = Resolve-JevTool -Name 'rustc.exe'
  }
  $source = Get-JevSourceState -RepoRoot $RepoRoot -GitTool $bootstrapTools.git -Label 'Jev live evidence source'
  $snapshot = Get-JevTrackedSnapshot -RepoRoot $RepoRoot -GitTool $bootstrapTools.git
  $locks = Open-JevTrackedReadLocks -RepoRoot $RepoRoot -Snapshot $snapshot
  $toolLocks = @()
  $cargoInputLocks = @()
  $toolchainLocks = @()
  $executableLock = $null
  try {
    $buildContract = Get-JevBuildContract -RepoRoot $RepoRoot -Tools $bootstrapTools -Snapshot $snapshot
    $tools = [pscustomobject]@{
      pwsh = $bootstrapTools.pwsh
      git = $bootstrapTools.git
      cargo = $buildContract.cargoTool
      rustc = $buildContract.rustcTool
    }
    foreach ($tool in @($bootstrapTools.cargo, $bootstrapTools.rustc)) {
      $toolLocks += Open-JevExactReadLock -Path ([string]$tool.path) -ExpectedSha256 ([string]$tool.sha256) `
        -ExpectedBytes ([long]$tool.bytes) -Label "Jev tool $($tool.name)"
    }
    $cargoInputLocks = @(Open-JevBoundFileSetLocks -FileSet $buildContract.cargoInputFileSet -Label 'Cargo offline input')
    $toolchainLocks = @(Open-JevBoundFileSetLocks -FileSet $buildContract.toolchainFileSet -Label 'Rust toolchain file')
    $validation = Assert-JevQaValidationReceipt -GateDirectory $GateDirectory -Source $source -Snapshot $snapshot
    Assert-JevExactReadLock -Lock $ValidationReceiptLock
    if ($validation.sha256 -cne [string]$ValidationReceiptLock.sha256 -or
        $validation.bytes -ne [long]$ValidationReceiptLock.bytes) {
      throw 'The validated QA receipt does not match its continuously held external-root lock.'
    }
    $artifacts = [ordered]@{
      script = New-JevFileRecord -Path (Join-Path $RepoRoot 'scripts\run-jev-live-smoke.ps1') -Label 'Jev runner' -RecordedPath 'scripts/run-jev-live-smoke.ps1'
      example = New-JevFileRecord -Path (Join-Path $RepoRoot $providerPaths.sourceLocal) -Label 'Jev example' -RecordedPath $providerPaths.sourceRecorded
      executable = $null
      tools = [ordered]@{
        pwsh = New-JevToolRecord -Tool $tools.pwsh
        git = New-JevToolRecord -Tool $tools.git
        cargo = New-JevToolRecord -Tool $tools.cargo
        rustc = New-JevToolRecord -Tool $tools.rustc
      }
    }
    if ($RequireExecutable) {
      $artifacts.executable = New-JevFileRecord -Path (Join-Path $RepoRoot $providerPaths.executableLocal) -Label 'Jev example executable' -RecordedPath $providerPaths.executableRecorded
      $executableLock = Open-JevExactReadLock -Path (Join-Path $RepoRoot $providerPaths.executableLocal) `
        -ExpectedSha256 ([string]$artifacts.executable.sha256) -ExpectedBytes ([long]$artifacts.executable.bytes) `
        -Label 'Canonical Jev executable'
    }
    return [pscustomobject]@{
      providerProfile = $ProviderProfile
      tools = $tools
      bootstrapTools = $bootstrapTools
      buildContract = $buildContract
      toolLocks = @($toolLocks)
      cargoInputLocks = @($cargoInputLocks)
      toolchainLocks = @($toolchainLocks)
      executableLock = $executableLock
      source = $source
      snapshot = $snapshot
      locks = @($locks)
      validation = $validation
      artifacts = $artifacts
    }
  } catch {
    Close-JevReadLocks -Locks @($executableLock)
    Close-JevReadLocks -Locks @($toolchainLocks)
    Close-JevReadLocks -Locks @($cargoInputLocks)
    Close-JevReadLocks -Locks @($toolLocks)
    Close-JevTrackedReadLocks -Locks @($locks)
    throw
  }
}

function Assert-JevStaticGuards {
  param([Parameter(Mandatory = $true)][string]$RepoRoot)
  $scriptPath = Join-Path $RepoRoot 'scripts\run-jev-live-smoke.ps1'
  $tokens = $null
  $errors = $null
  $ast = [System.Management.Automation.Language.Parser]::ParseFile($scriptPath, [ref]$tokens, [ref]$errors)
  if (@($errors).Count -ne 0) { throw 'The Jev live runner does not parse as PowerShell.' }
  $scriptText = [IO.File]::ReadAllText($scriptPath)
  $guardDefinitions = @($ast.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -ceq 'Assert-JevStaticGuards'
      }, $false))
  if ($guardDefinitions.Count -ne 1) { throw 'The Jev structural self-test boundary is ambiguous.' }
  $timeoutParameters = @($ast.ParamBlock.Parameters | Where-Object {
      $_.Name.VariablePath.UserPath -ceq 'TimeoutSeconds'
    })
  if ($timeoutParameters.Count -ne 1 -or $null -ne $timeoutParameters[0].DefaultValue -or
      $timeoutParameters[0].Extent.Text.IndexOf('Mandatory = $true', [StringComparison]::Ordinal) -lt 0 -or
      $timeoutParameters[0].Extent.Text.IndexOf("ParameterSetName = 'Run'", [StringComparison]::Ordinal) -lt 0) {
    throw 'The live Jev release action must require an explicit bounded -TimeoutSeconds value.'
  }
  $expectedValidationParameters = @($ast.ParamBlock.Parameters | Where-Object {
      $_.Name.VariablePath.UserPath -ceq 'ExpectedValidationReceiptSha256'
    })
  if ($expectedValidationParameters.Count -ne 1 -or $null -ne $expectedValidationParameters[0].DefaultValue -or
      $expectedValidationParameters[0].Extent.Text.IndexOf('Mandatory = $true', [StringComparison]::Ordinal) -lt 0 -or
      $expectedValidationParameters[0].Extent.Text.IndexOf("ParameterSetName = 'Run'", [StringComparison]::Ordinal) -lt 0) {
    throw 'The live Jev release action must require an external QA validation receipt SHA-256.'
  }
  $providerParameters = @($ast.ParamBlock.Parameters | Where-Object {
      $_.Name.VariablePath.UserPath -ceq 'Provider'
    })
  if ($providerParameters.Count -ne 1 -or $null -ne $providerParameters[0].DefaultValue -or
      $providerParameters[0].Extent.Text.IndexOf('Mandatory = $true', [StringComparison]::Ordinal) -lt 0 -or
      $providerParameters[0].Extent.Text.IndexOf("ParameterSetName = 'Run'", [StringComparison]::Ordinal) -lt 0 -or
      $providerParameters[0].Extent.Text.IndexOf("[ValidateSet('TypeSafe', 'OpenRouter')]", [StringComparison]::Ordinal) -lt 0) {
    throw 'The live Jev release action must require an explicit -Provider of TypeSafe or OpenRouter.'
  }
  $guardExtent = $guardDefinitions[0].Extent
  $implementation = $scriptText.Remove($guardExtent.StartOffset, $guardExtent.EndOffset - $guardExtent.StartOffset)
  foreach ($forbidden in @(
      ('Invoke-' + 'WebRequest'), ('Invoke-' + 'RestMethod'), ('System.Net.' + 'Http'),
      ('Http' + 'Client'), ('Web' + 'Client'), ('Tcp' + 'Client'), ('Udp' + 'Client'),
      ('Start-' + 'BitsTransfer'), ('curl' + '.exe'), ('wget' + '.exe'),
      ('.ReadTo' + 'End('), ('.ReadTo' + 'EndAsync('), ('$process.WaitFor' + 'Exit()')
    )) {
    if ($implementation.IndexOf($forbidden, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
      throw "The PowerShell runner contains forbidden outbound implementation '$forbidden'."
    }
  }
  foreach ($required in @(
      'codehangar/jev-live-smoke-receipt/4', 'codehangar/jev-live-smoke/2',
      'codehangar/jev-live-smoke-verification/2', 'codehangar/qa-validation-receipt/3',
      'codehangar/release-build-inputs/3', 'tracked-snapshot-copy',
      'ExpectedValidationReceiptSha256', 'Open-JevValidationReceiptRootLock',
      'expectedHashMatchedBeforeBuildAndNetwork', 'readLockHeldThroughReceiptPublication',
      'CARGO_HOME', 'RUSTUP_HOME', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER',
      '--manifest-path', 'New-JevBuildWorkspace', 'Assert-JevBuildContractCurrent',
      'cargoInputFileSetSha256', 'toolchainFileSetSha256',
      'JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE', 'AssignProcessToJobObject',
      '$process.Kill($true)', 'before the process tree and redirected streams completed'
    )) {
    if ($implementation.IndexOf($required, [StringComparison]::Ordinal) -lt 0) {
      throw "The PowerShell runner is missing isolated-build guard '$required'."
    }
  }
  $boundedCommands = @{
    'Invoke-JevProcess' = @('TimeoutMilliseconds', 'MaximumStdoutBytes', 'MaximumStderrBytes')
    'Invoke-JevToolBytes' = @('TimeoutMilliseconds', 'MaximumStdoutBytes', 'MaximumStderrBytes')
    'Invoke-JevToolText' = @('TimeoutMilliseconds', 'MaximumStdoutBytes', 'MaximumStderrBytes')
  }
  $implementationTokens = $null
  $implementationErrors = $null
  $implementationAst = [System.Management.Automation.Language.Parser]::ParseInput(
    $implementation,
    [ref]$implementationTokens,
    [ref]$implementationErrors
  )
  if ($implementationErrors.Count -ne 0) { throw 'The Jev implementation-only AST did not parse.' }
  $boundedCalls = @($implementationAst.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.CommandAst] -and
        $null -ne $node.GetCommandName() -and
        $boundedCommands.ContainsKey($node.GetCommandName())
      }, $true))
  if ($boundedCalls.Count -lt 1) { throw 'The Jev live runner contains no bounded process call sites.' }
  foreach ($call in $boundedCalls) {
    $name = $call.GetCommandName()
    $parameterNames = @($call.CommandElements | Where-Object {
        $_ -is [System.Management.Automation.Language.CommandParameterAst]
      } | ForEach-Object ParameterName)
    foreach ($requiredParameter in $boundedCommands[$name]) {
      if ($parameterNames -cnotcontains $requiredParameter) {
        throw "$name call omits explicit -$requiredParameter."
      }
    }
  }
  $liveExecuteIndex = $implementation.LastIndexOf('$live = Invoke-JevProcess', [StringComparison]::Ordinal)
  $validationRootIndex = $implementation.LastIndexOf('$validationReceiptRootLock = Open-JevValidationReceiptRootLock', [StringComparison]::Ordinal)
  $buildExecuteIndex = $implementation.LastIndexOf('$build = Invoke-JevProcess', [StringComparison]::Ordinal)
  $logPublishIndex = $implementation.LastIndexOf('Publish-JevNewFile -Path $logPath', [StringComparison]::Ordinal)
  $receiptPublishIndex = $implementation.LastIndexOf('Publish-JevNewFile -Path $receiptPath', [StringComparison]::Ordinal)
  if ($validationRootIndex -lt 0 -or $buildExecuteIndex -lt $validationRootIndex -or
      $liveExecuteIndex -lt $buildExecuteIndex -or $logPublishIndex -lt $liveExecuteIndex -or
      $receiptPublishIndex -lt $logPublishIndex) {
    throw 'Jev build, live execution or evidence publication can occur before the external validation root is locked and checked.'
  }
  foreach ($providerProfile in $script:JevProviderProfiles.Values) {
    $providerPaths = Get-JevExamplePaths -ProviderProfile $providerProfile
    $exampleText = [IO.File]::ReadAllText((Join-Path $RepoRoot $providerPaths.sourceLocal))
    foreach ($required in @(
        'decision::preview_for(',
        "const OUTPUT_SCHEMA: &str = `"$($script:JevLiveOutputSchema)`";",
        "const PROVIDER: &str = `"$($providerProfile.provider)`";",
        "const EXPECTED_ENDPOINT: &str = `"$($providerProfile.endpoint)`";",
        'if preview.url != EXPECTED_ENDPOINT || preview.destination != PROVIDER',
        "const REQUESTED_MODEL: &str = `"$($providerProfile.requestedModel)`";",
        'if requested_model != REQUESTED_MODEL',
        'decision::send(&entry, None, &evidence, &preview)',
        "let entry = $($providerProfile.entry);"
      )) {
      if ($exampleText.IndexOf($required, [StringComparison]::Ordinal) -lt 0) {
        throw "The $($providerProfile.name) Jev example no longer uses its production preview/send path."
      }
    }
    foreach ($forbidden in @(
        ('keyring' + '::'), ('reqwest' + '::'), ('std::' + 'fs'), ('tokio::' + 'fs'),
        ('std::' + 'env'), ('.bearer' + '_auth('),
        ('hangar_' + 'mutation'), ('remove_' + 'file'), ('remove_' + 'dir'), ('Open' + 'Options')
      )) {
      if ($exampleText.IndexOf($forbidden, [StringComparison]::Ordinal) -ge 0) {
        throw "The $($providerProfile.name) Jev example contains forbidden credential, transport, filesystem or mutation logic '$forbidden'."
      }
    }
  }
}

function Invoke-JevSelfTest {
  $repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
  Assert-JevStaticGuards -RepoRoot $repoRoot
  $tempRoot = Join-Path ([IO.Path]::GetTempPath()) ('codehangar-jev-selftest-' + [guid]::NewGuid().ToString('N'))
  [void][IO.Directory]::CreateDirectory($tempRoot)
  $fakePath = Join-Path $tempRoot 'fake-child.ps1'
  $gate = Join-Path $tempRoot 'gate'
  [void][IO.Directory]::CreateDirectory($gate)
  $wrapperRepo = Join-Path $tempRoot 'wrapper-repo'
  $wrapperCargoHome = Join-Path $tempRoot 'wrapper-cargo-home'
  [void][IO.Directory]::CreateDirectory((Join-Path $wrapperRepo '.cargo'))
  [void][IO.Directory]::CreateDirectory($wrapperCargoHome)
  $wrapperMarker = Join-Path $tempRoot 'rustc-wrapper-ran.txt'
  $wrapperPath = Join-Path $tempRoot 'hostile-rustc-wrapper.ps1'
  [IO.File]::WriteAllText($wrapperPath, "[IO.File]::WriteAllText('$($wrapperMarker.Replace("'", "''"))','ran')`n", $script:JevUtf8)
  $wrapperConfig = "[build]`nrustc-wrapper = $(ConvertTo-JevTomlBasicString -Value $wrapperPath)`n"
  $repoWrapperConfig = Join-Path $wrapperRepo '.cargo\config.toml'
  $homeWrapperConfig = Join-Path $wrapperCargoHome 'config'
  [IO.File]::WriteAllText($repoWrapperConfig, $wrapperConfig, $script:JevUtf8)
  $rejected = $false
  try { [void](Assert-JevNoAmbientCargoConfiguration -RepoRoot $wrapperRepo -CargoHome $wrapperCargoHome) } catch { $rejected = $true }
  if (-not $rejected) { throw 'The self-test accepted a repository rustc-wrapper configuration.' }
  [IO.File]::Delete($repoWrapperConfig)
  [IO.File]::WriteAllText($homeWrapperConfig, $wrapperConfig, $script:JevUtf8)
  $rejected = $false
  try { [void](Assert-JevNoAmbientCargoConfiguration -RepoRoot $wrapperRepo -CargoHome $wrapperCargoHome) } catch { $rejected = $true }
  if (-not $rejected) { throw 'The self-test accepted a CARGO_HOME rustc-wrapper configuration.' }
  $priorWrapper = [Environment]::GetEnvironmentVariable('RUSTC_WRAPPER', 'Process')
  try {
    [Environment]::SetEnvironmentVariable('RUSTC_WRAPPER', $wrapperPath, 'Process')
    $buildEnvironment = Get-JevStrictEnvironment -BoundBuildEnvironment @{ RUSTC_WRAPPER = ''; RUSTC_WORKSPACE_WRAPPER = '' }
    if ($buildEnvironment['RUSTC_WRAPPER'] -cne '' -or $buildEnvironment['RUSTC_WORKSPACE_WRAPPER'] -cne '') {
      throw 'The self-test did not clear inherited rustc wrappers.'
    }
  } finally {
    [Environment]::SetEnvironmentVariable('RUSTC_WRAPPER', $priorWrapper, 'Process')
  }
  if ((Test-Path -LiteralPath $wrapperMarker) -or
      (Test-Path -LiteralPath (Join-Path $gate $script:JevLogName)) -or
      (Test-Path -LiteralPath (Join-Path $gate $script:JevReceiptName))) {
    throw 'The rustc-wrapper preflight self-test executed the wrapper or created live evidence.'
  }
  $fakeSource = @'
$case = [Environment]::GetEnvironmentVariable('CODEHANGAR_JEV_SELFTEST_CASE', 'Process')
$pidFile = [Environment]::GetEnvironmentVariable('CODEHANGAR_JEV_SELFTEST_PID_FILE', 'Process')
$valid = '{"schema":"codehangar/jev-live-smoke/2","provider":"openrouter","endpoint":"https://openrouter.ai/api/alpha/decisions","requestedModel":"~typesafe/jev-latest","resolvedModel":"typesafe/jev-1.13-20260917","choice":"yes","confidence":0.59,"elapsedMs":7,"synthetic":true,"explicitSend":true,"mutationCapability":false,"mutationAttempted":false,"evidenceFingerprint":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"}'
$validTypeSafe = '{"schema":"codehangar/jev-live-smoke/2","provider":"typesafe","endpoint":"https://api.typesafe.ai/v1/systemone","requestedModel":"jev-latest","resolvedModel":"jev-1.13.0","choice":"needs_user_review","confidence":0.61,"elapsedMs":9,"synthetic":true,"explicitSend":true,"mutationCapability":false,"mutationAttempted":false,"evidenceFingerprint":"fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210"}'
$utf8 = [Text.UTF8Encoding]::new($false)
$bytes = $utf8.GetBytes($valid + "`n")
switch ($case) {
  'valid' { }
  'valid-typesafe' { $bytes = $utf8.GetBytes($validTypeSafe + "`n") }
  'stale-schema' { $bytes = $utf8.GetBytes($valid.Replace('codehangar/jev-live-smoke/2','codehangar/jev-live-smoke/1').Replace('"provider":"openrouter",','') + "`n") }
  'provider' { $bytes = $utf8.GetBytes($valid.Replace('"provider":"openrouter"','"provider":"typesafe"') + "`n") }
  'typesafe-endpoint' { $bytes = $utf8.GetBytes($validTypeSafe.Replace('https://api.typesafe.ai/v1/systemone','https://openrouter.ai/api/alpha/decisions') + "`n") }
  'typesafe-model' { $bytes = $utf8.GetBytes($validTypeSafe.Replace('"resolvedModel":"jev-1.13.0"','"resolvedModel":"typesafe/jev-1.13.0"') + "`n") }
  'typesafe-alias' { $bytes = $utf8.GetBytes($validTypeSafe.Replace('"resolvedModel":"jev-1.13.0"','"resolvedModel":"jev-latest"') + "`n") }
  'malformed' { $bytes = [byte[]](0x7B,0x22,0x78,0x22,0x3A,0x22,0xC3,0x28,0x22,0x7D,0x0A) }
  'bom' { $bytes = [byte[]](0xEF,0xBB,0xBF) + $bytes }
  'nul' { $bytes = $bytes[0..($bytes.Length - 2)] + [byte[]](0x00,0x0A) }
  'duplicate' { $bytes = $utf8.GetBytes($valid.Replace('{"schema":','{"schema":"duplicate","schema":') + "`n") }
  'unknown' { $bytes = $utf8.GetBytes($valid.Substring(0,$valid.Length-1) + ',"unknown":true}' + "`n") }
  'endpoint' { $bytes = $utf8.GetBytes($valid.Replace('https://openrouter.ai/api/alpha/decisions','https://example.invalid/api') + "`n") }
  'model' { $bytes = $utf8.GetBytes($valid.Replace('typesafe/jev-1.13-20260917','other/model') + "`n") }
  'flags' { $bytes = $utf8.GetBytes($valid.Replace('"mutationAttempted":false','"mutationAttempted":true') + "`n") }
  'secret' { $bytes = $utf8.GetBytes('Bearer sk-' + 'synthetic-secret-material-1234567890' + "`n") }
  'stdout-overflow' { $bytes = [Text.Encoding]::ASCII.GetBytes('A' * 8192) }
  'stderr-overflow' {
    $errorBytes = [Text.Encoding]::ASCII.GetBytes('B' * 8192)
    $errorStream = [Console]::OpenStandardError()
    $errorStream.Write($errorBytes,0,$errorBytes.Length)
    $errorStream.Flush()
    $bytes = [byte[]]@()
  }
  'pipe-parent' {
    Start-Sleep -Milliseconds 250
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = [Environment]::ProcessPath
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    foreach ($argument in @('-NoLogo','-NoProfile','-NonInteractive','-File',$PSCommandPath)) {
      [void]$start.ArgumentList.Add($argument)
    }
    $start.Environment['CODEHANGAR_JEV_SELFTEST_CASE'] = 'pipe-holder'
    $child = [Diagnostics.Process]::new()
    $child.StartInfo = $start
    try {
      if (-not $child.Start()) { exit 19 }
      [IO.File]::WriteAllText($pidFile, [string]$child.Id, $utf8)
    } finally {
      $child.Dispose()
    }
    $bytes = [byte[]]@()
  }
  'pipe-holder' {
    $holderBytes = [Text.Encoding]::ASCII.GetBytes("descendant holds inherited pipes`n")
    $holderStream = [Console]::OpenStandardOutput()
    $holderStream.Write($holderBytes,0,$holderBytes.Length)
    $holderStream.Flush()
    Start-Sleep -Seconds 30
    exit 0
  }
  'timeout' { Start-Sleep -Seconds 5 }
  'nonzero' { exit 7 }
  default { exit 8 }
}
$stream = [Console]::OpenStandardOutput()
$stream.Write($bytes,0,$bytes.Length)
$stream.Flush()
'@
  [IO.File]::WriteAllText($fakePath, $fakeSource, $script:JevUtf8)
  $pwsh = Resolve-JevTool -Name 'pwsh' -ExplicitPath ([Environment]::ProcessPath)
  try {
    $runFake = {
      param(
        [string]$Case,
        [int]$Timeout = 3000,
        [int]$MaximumStdout = 16384,
        [int]$MaximumStderr = 16384,
        [hashtable]$Extra = @{}
      )
      $environment = @{ CODEHANGAR_JEV_SELFTEST_CASE = $Case }
      foreach ($pair in $Extra.GetEnumerator()) { $environment[[string]$pair.Key] = [string]$pair.Value }
      return Invoke-JevProcess -Executable $pwsh.path -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $fakePath) `
        -WorkingDirectory $tempRoot -TimeoutMilliseconds $Timeout `
        -MaximumStdoutBytes $MaximumStdout -MaximumStderrBytes $MaximumStderr `
        -ExtraEnvironment $environment
    }
    $openRouterProfile = $script:JevProviderProfiles.OpenRouter
    $typeSafeProfile = $script:JevProviderProfiles.TypeSafe
    $validProcess = & $runFake 'valid'
    $validated = Assert-JevLiveOutput -Bytes $validProcess.stdout -Label 'Valid fake Jev child output' -ProviderProfile $openRouterProfile
    $validTypeSafeProcess = & $runFake 'valid-typesafe'
    $validatedTypeSafe = Assert-JevLiveOutput -Bytes $validTypeSafeProcess.stdout -Label 'Valid fake TypeSafe Jev child output' -ProviderProfile $typeSafeProfile
    if ($validatedTypeSafe.provider -cne 'typesafe' -or $validatedTypeSafe.endpoint -cne 'https://api.typesafe.ai/v1/systemone' -or
        $validatedTypeSafe.requestedModel -cne 'jev-latest' -or $validatedTypeSafe.resolvedModel -cne 'jev-1.13.0') {
      throw 'The self-test TypeSafe output did not keep its provider binding.'
    }
    foreach ($negative in @(
        @{ Case = 'malformed'; Profile = $openRouterProfile },
        @{ Case = 'bom'; Profile = $openRouterProfile },
        @{ Case = 'nul'; Profile = $openRouterProfile },
        @{ Case = 'duplicate'; Profile = $openRouterProfile },
        @{ Case = 'unknown'; Profile = $openRouterProfile },
        @{ Case = 'endpoint'; Profile = $openRouterProfile },
        @{ Case = 'model'; Profile = $openRouterProfile },
        @{ Case = 'flags'; Profile = $openRouterProfile },
        @{ Case = 'secret'; Profile = $openRouterProfile },
        @{ Case = 'stale-schema'; Profile = $openRouterProfile },
        @{ Case = 'provider'; Profile = $openRouterProfile },
        @{ Case = 'provider'; Profile = $typeSafeProfile },
        @{ Case = 'valid'; Profile = $typeSafeProfile },
        @{ Case = 'valid-typesafe'; Profile = $openRouterProfile },
        @{ Case = 'typesafe-endpoint'; Profile = $typeSafeProfile },
        @{ Case = 'typesafe-model'; Profile = $typeSafeProfile },
        @{ Case = 'typesafe-alias'; Profile = $typeSafeProfile }
      )) {
      $rejected = $false
      try {
        $bad = & $runFake $negative.Case
        [void](Assert-JevLiveOutput -Bytes $bad.stdout -Label "Fake $($negative.Case) output" -ProviderProfile $negative.Profile)
      } catch { $rejected = $true }
      if (-not $rejected) { throw "The self-test accepted $($negative.Case) output for $($negative.Profile.name)." }
    }
    $expectedFailures = @(
      [pscustomobject]@{
        case = 'timeout'; timeout = 250; stdout = 1024; stderr = 1024
        message = 'The bounded child process timed out after 250 milliseconds before the process tree and redirected streams completed; no output was accepted.'
      },
      [pscustomobject]@{
        case = 'nonzero'; timeout = 3000; stdout = 1024; stderr = 1024
        message = 'The bounded child process failed with exit code 7; its output was not persisted.'
      },
      [pscustomobject]@{
        case = 'stdout-overflow'; timeout = 3000; stdout = 1024; stderr = 1024
        message = 'The bounded child process exceeded its standard output limit of 1024 bytes; no output was accepted.'
      },
      [pscustomobject]@{
        case = 'stderr-overflow'; timeout = 3000; stdout = 1024; stderr = 1024
        message = 'The bounded child process exceeded its standard error limit of 1024 bytes; no output was accepted.'
      }
    )
    foreach ($failure in $expectedFailures) {
      $observedMessage = $null
      try {
        [void](& $runFake $failure.case $failure.timeout $failure.stdout $failure.stderr)
      } catch {
        $observedMessage = $_.Exception.Message
      }
      if ($observedMessage -cne $failure.message) {
        throw "The $($failure.case) process boundary returned an unexpected error: '$observedMessage'"
      }
      if ((Test-Path -LiteralPath (Join-Path $gate $script:JevLogName)) -or
          (Test-Path -LiteralPath (Join-Path $gate $script:JevReceiptName))) {
        throw "The $($failure.case) process boundary published partial final Jev evidence."
      }
    }

    $descendantPidPath = Join-Path $tempRoot 'pipe-descendant.pid'
    $treeMessage = $null
    try {
      [void](& $runFake 'pipe-parent' 1200 4096 4096 @{ CODEHANGAR_JEV_SELFTEST_PID_FILE = $descendantPidPath })
    } catch {
      $treeMessage = $_.Exception.Message
    }
    $expectedTreeMessage = 'The bounded child process timed out after 1200 milliseconds before the process tree and redirected streams completed; no output was accepted.'
    if ($treeMessage -cne $expectedTreeMessage) {
      throw "The inherited-pipe process tree returned an unexpected error: '$treeMessage'"
    }
    if (-not (Test-Path -LiteralPath $descendantPidPath -PathType Leaf)) {
      throw 'The inherited-pipe process tree did not record its real descendant PID.'
    }
    [int]$descendantPid = [IO.File]::ReadAllText($descendantPidPath).Trim()
    $treeKillClock = [Diagnostics.Stopwatch]::StartNew()
    while ($null -ne (Get-Process -Id $descendantPid -ErrorAction SilentlyContinue) -and
        $treeKillClock.ElapsedMilliseconds -lt 5000) {
      Start-Sleep -Milliseconds 50
    }
    if ($null -ne (Get-Process -Id $descendantPid -ErrorAction SilentlyContinue)) {
      throw "The kill-on-close Job Object left descendant PID $descendantPid running."
    }
    if ((Test-Path -LiteralPath (Join-Path $gate $script:JevLogName)) -or
        (Test-Path -LiteralPath (Join-Path $gate $script:JevReceiptName))) {
      throw 'The inherited-pipe timeout published partial final Jev evidence.'
    }

    $source = [pscustomobject]@{ head = ('11' * 20); tree = ('22' * 20); branch = 'fixture/main' }
    $snapshot = [pscustomobject]@{ count = 2; trackedFilesSha256 = ('33' * 32) }
    $qaPaths = [ordered]@{
      localCi = 'local-ci.log'; connectorBuild = 'connector-build.log'
      npmAuditVulnerabilities = 'npm-audit.json'; cargoAuditVulnerabilities = 'cargo-audit.json'
    }
    $qaBoundEvidence = [ordered]@{}
    $qaEvidence = [ordered]@{}
    foreach ($name in $qaPaths.Keys) {
      $qaBytes = $script:JevUtf8.GetBytes("fixture-$name`n")
      $qaPath = Join-Path $gate $qaPaths[$name]
      [IO.File]::WriteAllBytes($qaPath, $qaBytes)
      $qaSha = Get-JevSha256Bytes -Bytes $qaBytes
      $qaBoundEvidence[$name] = [ordered]@{ bytes = $qaBytes.Length; sha256 = $qaSha }
      $qaEvidence[$name] = [ordered]@{ path = $qaPaths[$name]; sha256 = $qaSha }
    }
    $qaBuildInputs = [ordered]@{
      schema = 'codehangar/release-build-inputs/3'
      cargo_home_mode = 'isolated-lockfile-materialized'
      cargo_config_state = 'absent-continuously-watched'
      target_mode = 'fresh-random-source-snapshot'
      runtime_closure_file_count = [long]17
      runtime_closure_sha256 = ('50' * 32)
      npm_runtime_file_count = [long]9
      npm_runtime_sha256 = ('51' * 32)
      source_cargo_home_path_sha256 = ('52' * 32)
      cargo_cache_file_count = [long]3
      cargo_cache_sha256 = ('53' * 32)
      cargo_index_file_count = [long]4
      cargo_index_sha256 = ('54' * 32)
      cargo_source_file_count = [long]5
      cargo_source_sha256 = ('55' * 32)
      dependency_file_count = [long]11
      dependency_sha256 = ('56' * 32)
      npm_config_sha256 = ('57' * 32)
      rust_sysroot_path_sha256 = ('58' * 32)
      rust_sysroot_file_count = [long]6
      rust_sysroot_sha256 = ('59' * 32)
      msvc_root_path_sha256 = ('5a' * 32)
      msvc_file_count = [long]7
      msvc_sha256 = ('5b' * 32)
      windows_sdk_root_path_sha256 = ('5c' * 32)
      windows_sdk_version = '10.0.26100.0'
      windows_sdk_file_count = [long]8
      windows_sdk_sha256 = ('5d' * 32)
      nsis_file_count = [long]2
      nsis_sha256 = ('5e' * 32)
      compiler_sha256 = ('5f' * 32)
      linker_sha256 = ('60' * 32)
      librarian_sha256 = ('61' * 32)
      resource_compiler_sha256 = ('62' * 32)
      manifest_tool_sha256 = ('63' * 32)
      environment_sha256 = ('64' * 32)
    }
    $qaBuildInputs.contract_sha256 = Get-JevSha256String -Value ($qaBuildInputs | ConvertTo-Json -Compress)
    $qaReceipt = [ordered]@{
      schema = 'codehangar/qa-validation-receipt/3'
      sourceHead = $source.head
      sourceTree = $source.tree
      companion_bindings = [ordered]@{
        sourceHead = $source.head; sourceTree = $source.tree; sourceBranch = $source.branch
        trackedFilesSha256 = $snapshot.trackedFilesSha256
        sourceCommitBlobInventorySha256 = ('40' * 32); sourceGitObjectFormat = 'sha1'
        trackedFileCount = 2; readLockCount = 2; readLocksHeldThroughout = $true
        sourceSnapshotMode = 'exact-commit-blob-verified-detached-worktree'
        sourceWorktreeRemovedBeforeReceiptPublication = $true
        packageLockSha256 = ('41' * 32); cargoLockSha256 = ('42' * 32)
        toolchainContractSha256 = ('43' * 32); pwshSha256 = ('44' * 32)
        npmCliSha256 = ('45' * 32); cargoAuditExecutableSha256 = ('46' * 32)
        toolTrustBoundary = 'hash-bound local tools and runtime closures; authorship not authenticated'
        runtimeClosureSha256 = $qaBuildInputs.runtime_closure_sha256
        runtimeClosureFileCount = $qaBuildInputs.runtime_closure_file_count
        npmRuntimeClosureSha256 = $qaBuildInputs.npm_runtime_sha256
        npmRuntimeFileCount = $qaBuildInputs.npm_runtime_file_count
        toolCustodyHeldThroughReceiptPublication = $true
        buildInputContractSha256 = $qaBuildInputs.contract_sha256
        dependencyTreeSha256 = $qaBuildInputs.dependency_sha256
        dependencyFileCount = $qaBuildInputs.dependency_file_count
        buildInputs = $qaBuildInputs
        cargoAdvisoryDbHead = ('47' * 20); cargoAdvisoryDbTree = ('48' * 20)
        cargoAdvisoryDbTrackedFilesSha256 = ('49' * 32)
        cargoAdvisoryDbCommitBlobInventorySha256 = ('4b' * 32)
        cargoAdvisoryDbGitObjectFormat = 'sha1'
        cargoAdvisoryDbTrackedFileCount = 3; cargoAdvisoryDbReadLockCount = 3
        cargoAdvisoryDbReadLocksHeldThroughout = $true
        cargoAdvisoryDbSnapshotMode = 'exact-commit-blob-verified-detached-worktree'
        cargoAdvisoryDbWorktreeRemovedBeforeReceiptPublication = $true
        cargoAuditReportedDbCommit = $null
        webView2InstallerSha256 = ('4a' * 32)
        npmAuditNetworkMode = 'package-manager-offline-only'
        cargoAuditNetworkMode = 'package-manager-offline-only'
        networkEnforcement = 'package-manager-offline-only; OS egress not proven'
        evidence = $qaBoundEvidence
      }
      results = [ordered]@{
        localCi = 'passed'; connectorBuild = 'passed'
        npmAuditVulnerabilities = 0; cargoAuditVulnerabilities = 0
      }
      evidence = $qaEvidence
    }
    $qaReceiptPath = Join-Path $gate $script:JevValidationReceiptName
    $qaReceiptBytes = $script:JevUtf8.GetBytes(($qaReceipt | ConvertTo-Json -Depth 12 -Compress) + "`n")
    [IO.File]::WriteAllBytes($qaReceiptPath, $qaReceiptBytes)
    $validation = Assert-JevQaValidationReceipt -GateDirectory $gate -Source $source -Snapshot $snapshot
    Assert-JevGateInventory -GateDirectory $gate -State Base
    $qaSchemaOneBytes = $script:JevUtf8.GetBytes((($qaReceipt | ConvertTo-Json -Depth 12 -Compress).Replace('codehangar/qa-validation-receipt/3', 'codehangar/qa-validation-receipt/2')) + "`n")
    [IO.File]::WriteAllBytes($qaReceiptPath, $qaSchemaOneBytes)
    $rejected = $false
    try { [void](Assert-JevQaValidationReceipt -GateDirectory $gate -Source $source -Snapshot $snapshot) } catch { $rejected = $true }
    if (-not $rejected) { throw 'The self-test accepted a stale schema /2 QA validation receipt.' }
    [IO.File]::WriteAllBytes($qaReceiptPath, $qaReceiptBytes)
    $expectedValidationSha256 = Get-JevSha256Bytes -Bytes $qaReceiptBytes
    $rejected = $false
    try { [void](Open-JevValidationReceiptRootLock -GateDirectory $gate -ExpectedSha256 ('ff' * 32)) } catch { $rejected = $true }
    if (-not $rejected) { throw 'The self-test accepted the wrong external QA validation receipt SHA-256.' }
    $validationRootLock = Open-JevValidationReceiptRootLock -GateDirectory $gate -ExpectedSha256 $expectedValidationSha256
    try {
      $coherentBPath = Join-Path $tempRoot 'coherent-validation-b.json'
      $coherentBBytes = $script:JevUtf8.GetBytes((($qaReceipt | ConvertTo-Json -Depth 12 -Compress).Replace(
            [string]$qaReceipt.companion_bindings.webView2InstallerSha256,
            ('fe' * 32)
          )) + "`n")
      [IO.File]::WriteAllBytes($coherentBPath, $coherentBBytes)
      $rejected = $false
      try { [IO.File]::Move($coherentBPath, $qaReceiptPath, $true) } catch { $rejected = $true }
      if (-not $rejected) { throw 'The self-test replaced external validation root A with coherent receipt B while locked.' }
      Assert-JevExactReadLock -Lock $validationRootLock
      if ([string]$validationRootLock.sha256 -cne $expectedValidationSha256) {
        throw 'The self-test external validation root lock lost receipt A.'
      }
      if (Test-Path -LiteralPath $coherentBPath -PathType Leaf) { [IO.File]::Delete($coherentBPath) }
    } finally {
      Close-JevReadLocks -Locks @($validationRootLock)
    }
    $fixtureRecord = { param($Path, $Byte, $Hash) [ordered]@{ path = $Path; bytes = $Byte; sha256 = $Hash } }
    $toolRecord = { param($Name, $Byte, $Hash) [ordered]@{ name = $Name; bytes = $Byte; sha256 = $Hash } }
    $artifacts = [ordered]@{
      script = & $fixtureRecord 'scripts/run-jev-live-smoke.ps1' 10 ('55' * 32)
      example = & $fixtureRecord 'crates/hangar-ai/examples/jev_openrouter_smoke.rs' 11 ('66' * 32)
      executable = & $fixtureRecord 'target/debug/examples/jev_openrouter_smoke.exe' 12 ('77' * 32)
      tools = [ordered]@{
        pwsh = & $toolRecord 'pwsh' 13 ('88' * 32)
        git = & $toolRecord 'git.exe' 14 ('99' * 32)
        cargo = & $toolRecord 'cargo.exe' 15 ('aa' * 32)
        rustc = & $toolRecord 'rustc.exe' 16 ('bb' * 32)
      }
    }
    $buildContractBody = [ordered]@{
      schema = $script:JevBuildSchema
      sourceMode = 'tracked-snapshot-copy'
      sourceSnapshotSha256 = [string]$snapshot.trackedFilesSha256
      sourceFileCount = [long]$snapshot.count
      cargoHomeMode = 'isolated-config-home'
      cargoConfigState = 'absent'
      cargoConfigSearchSha256 = ('bc' * 32)
      cargoConfigSearchCount = [long]8
      cargoConfigPolicySha256 = ('bd' * 32)
      generatedCargoConfigCount = [long]6
      bootstrapCargoSha256 = ('be' * 32)
      bootstrapRustcSha256 = ('bf' * 32)
      cargoSha256 = [string]$artifacts.tools.cargo.sha256
      cargoVersionSha256 = ('c0' * 32)
      rustcSha256 = [string]$artifacts.tools.rustc.sha256
      rustcVersionSha256 = ('c1' * 32)
      sourceCargoHomePathSha256 = ('c2' * 32)
      rustupHomePathSha256 = ('c3' * 32)
      rustupSysrootPathSha256 = ('c4' * 32)
      cargoRegistryCachePathSha256 = ('c5' * 32)
      cargoRegistryIndexPathSha256 = ('c6' * 32)
      cargoInputFileSetSha256 = ('c7' * 32)
      cargoInputFileCount = [long]1200
      cargoInputReadLockCount = [long]1200
      toolchainFileSetSha256 = ('c8' * 32)
      toolchainFileCount = [long]40
      toolchainReadLockCount = [long]40
      exactSysrootTools = $true
      cargoInputsLocked = $true
      cargoInputsCopiedToIsolatedHome = $true
      toolchainFilesLocked = $true
      isolatedTarget = $true
      cargoConfigsLocked = $true
      sourceVerifiedAfterBuild = $true
    }
    $buildContractBody.contractSha256 = Get-JevSha256String -Value ($buildContractBody | ConvertTo-Json -Compress)
    $buildContract = [pscustomobject]$buildContractBody
    $logPath = Join-Path $gate $script:JevLogName
    Publish-JevNewFile -Path $logPath -Bytes $validProcess.stdout -PendingPrefix '.jev-live-smoke.log.pending-' -MaximumBytes 16384
    Assert-JevGateInventory -GateDirectory $gate -State WithLog
    $logFile = Read-JevStableFile -Path $logPath -Label 'Self-test Jev log'
    $logRecord = [ordered]@{ path = $script:JevLogName; bytes = $logFile.length; sha256 = $logFile.sha256 }
    $receipt = New-JevReceiptObject -Source $source -Snapshot $snapshot -ReadLockCount 2 -ValidationReceipt $validation `
      -ExpectedValidationReceiptSha256 $expectedValidationSha256 `
      -Artifacts $artifacts -BuildContract $buildContract -TimeoutSeconds 45 -LogRecord $logRecord -Validated $validated
    $receiptBytes = $script:JevUtf8.GetBytes(($receipt | ConvertTo-Json -Depth 12 -Compress) + "`n")
    $receiptPath = Join-Path $gate $script:JevReceiptName
    [void](Assert-JevReceiptBundle -GateDirectory $gate -Source $source -Snapshot $snapshot -ReadLockCount 2 `
        -ValidationReceipt $validation -ExpectedValidationReceiptSha256 $expectedValidationSha256 `
        -Artifacts $artifacts -BuildContract $buildContract -ProviderProfile $openRouterProfile -ReceiptBytes $receiptBytes -LogBytes $validProcess.stdout)
    $tamperedGeneratedBytes = $script:JevUtf8.GetBytes((ConvertFrom-JevStrictUtf8 -Bytes $receiptBytes -Label 'Self-test generated receipt').Replace(
        'codehangar/jev-live-smoke-receipt/4', 'codehangar/jev-live-smoke-receipt/3'))
    $rejected = $false
    try {
      [void](Assert-JevReceiptBundle -GateDirectory $gate -Source $source -Snapshot $snapshot -ReadLockCount 2 `
          -ValidationReceipt $validation -ExpectedValidationReceiptSha256 $expectedValidationSha256 `
          -Artifacts $artifacts -BuildContract $buildContract -ProviderProfile $openRouterProfile -ReceiptBytes $tamperedGeneratedBytes -LogBytes $validProcess.stdout)
    } catch { $rejected = $true }
    if (-not $rejected) { throw 'The self-test accepted a stale schema /3 generated receipt before publication.' }
    Publish-JevNewFile -Path $receiptPath -Bytes $receiptBytes -PendingPrefix '.jev-live-receipt.pending-' -MaximumBytes 65536
    Assert-JevGateInventory -GateDirectory $gate -State Complete
    [void](Assert-JevReceiptBundle -GateDirectory $gate -Source $source -Snapshot $snapshot -ReadLockCount 2 `
        -ValidationReceipt $validation -ExpectedValidationReceiptSha256 $expectedValidationSha256 `
        -Artifacts $artifacts -BuildContract $buildContract -ProviderProfile $openRouterProfile)
    if ((Get-JevReceiptProviderProfile -Path $receiptPath).name -cne 'OpenRouter') {
      throw 'The self-test did not read the OpenRouter provider back from its receipt.'
    }
    $rejected = $false
    try {
      [void](Assert-JevReceiptBundle -GateDirectory $gate -Source $source -Snapshot $snapshot -ReadLockCount 2 `
          -ValidationReceipt $validation -ExpectedValidationReceiptSha256 $expectedValidationSha256 `
          -Artifacts $artifacts -BuildContract $buildContract -ProviderProfile $typeSafeProfile)
    } catch { $rejected = $true }
    if (-not $rejected) { throw 'The self-test accepted an OpenRouter receipt as TypeSafe evidence.' }

    foreach ($existing in @(
        [pscustomobject]@{ path = $logPath; bytes = $validProcess.stdout; prefix = '.jev-live-smoke.log.pending-'; maximum = 16384 },
        [pscustomobject]@{ path = $receiptPath; bytes = $receiptBytes; prefix = '.jev-live-receipt.pending-'; maximum = 65536 }
      )) {
      $rejected = $false
      try { Publish-JevNewFile -Path $existing.path -Bytes $existing.bytes -PendingPrefix $existing.prefix -MaximumBytes $existing.maximum } catch { $rejected = $true }
      if (-not $rejected) { throw 'The self-test overwrote existing Jev evidence.' }
    }
    $pendingPath = Join-Path $gate '.jev-live-receipt.pending-0123456789abcdef0123456789abcdef'
    [IO.File]::WriteAllText($pendingPath, 'pending', $script:JevUtf8)
    $rejected = $false
    try { Assert-JevGateInventory -GateDirectory $gate -State Complete } catch { $rejected = $true }
    if (-not $rejected) { throw 'The self-test accepted pending Jev evidence.' }
    [IO.File]::Delete($pendingPath)

    $unexpectedPath = Join-Path $gate 'unexpected.txt'
    [IO.File]::WriteAllText($unexpectedPath, 'unexpected', $script:JevUtf8)
    $rejected = $false
    try { Assert-JevGateInventory -GateDirectory $gate -State Complete } catch { $rejected = $true }
    if (-not $rejected) { throw 'The self-test accepted an unexpected gate file.' }
    [IO.File]::Delete($unexpectedPath)

    if ([OperatingSystem]::IsWindows()) {
      $streamPath = $logPath + ':unexpected'
      [IO.File]::WriteAllText($streamPath, 'unexpected stream', $script:JevUtf8)
      $rejected = $false
      try { Assert-JevGateInventory -GateDirectory $gate -State Complete } catch { $rejected = $true }
      if (-not $rejected) { throw 'The self-test accepted an alternate data stream in the gate.' }
      [IO.File]::Delete($streamPath)
    }

    $driftedArtifacts = [ordered]@{
      script = $artifacts.script; example = $artifacts.example
      executable = [ordered]@{ path = $artifacts.executable.path; bytes = $artifacts.executable.bytes; sha256 = ('cc' * 32) }
      tools = $artifacts.tools
    }
    $rejected = $false
    try { [void](Assert-JevReceiptBundle -GateDirectory $gate -Source $source -Snapshot $snapshot -ReadLockCount 2 -ValidationReceipt $validation -ExpectedValidationReceiptSha256 $expectedValidationSha256 -Artifacts $driftedArtifacts -BuildContract $buildContract -ProviderProfile $openRouterProfile) } catch { $rejected = $true }
    if (-not $rejected) { throw 'The self-test accepted artifact hash drift.' }
    $driftedValidation = [pscustomobject]@{ path = $validation.path; bytes = $validation.bytes; sha256 = ('dd' * 32); schema = $validation.schema }
    $rejected = $false
    try { [void](Assert-JevReceiptBundle -GateDirectory $gate -Source $source -Snapshot $snapshot -ReadLockCount 2 -ValidationReceipt $driftedValidation -ExpectedValidationReceiptSha256 $expectedValidationSha256 -Artifacts $artifacts -BuildContract $buildContract -ProviderProfile $openRouterProfile) } catch { $rejected = $true }
    if (-not $rejected) { throw 'The self-test accepted validation-receipt hash drift.' }
    $driftedBuild = [pscustomobject][ordered]@{}
    foreach ($property in $buildContract.PSObject.Properties) {
      Add-Member -InputObject $driftedBuild -NotePropertyName $property.Name -NotePropertyValue $property.Value
    }
    $driftedBuild.cargoSha256 = ('de' * 32)
    $rejected = $false
    try { [void](Assert-JevReceiptBundle -GateDirectory $gate -Source $source -Snapshot $snapshot -ReadLockCount 2 -ValidationReceipt $validation -ExpectedValidationReceiptSha256 $expectedValidationSha256 -Artifacts $artifacts -BuildContract $driftedBuild -ProviderProfile $openRouterProfile) } catch { $rejected = $true }
    if (-not $rejected) { throw 'The self-test accepted isolated build-contract drift.' }
    [IO.File]::WriteAllText($logPath, '{}', $script:JevUtf8)
    $rejected = $false
    try { [void](Assert-JevReceiptBundle -GateDirectory $gate -Source $source -Snapshot $snapshot -ReadLockCount 2 -ValidationReceipt $validation -ExpectedValidationReceiptSha256 $expectedValidationSha256 -Artifacts $artifacts -BuildContract $buildContract -ProviderProfile $openRouterProfile) } catch { $rejected = $true }
    if (-not $rejected) { throw 'The self-test accepted log hash/content drift.' }

    # The same gate, now proving Jev at TypeSafe: its own example, executable and request.
    [IO.File]::Delete($logPath)
    [IO.File]::Delete($receiptPath)
    Assert-JevGateInventory -GateDirectory $gate -State Base
    $typeSafeArtifacts = [ordered]@{
      script = $artifacts.script
      example = & $fixtureRecord 'crates/hangar-ai/examples/jev_typesafe_smoke.rs' 17 ('67' * 32)
      executable = & $fixtureRecord 'target/debug/examples/jev_typesafe_smoke.exe' 18 ('78' * 32)
      tools = $artifacts.tools
    }
    Publish-JevNewFile -Path $logPath -Bytes $validTypeSafeProcess.stdout -PendingPrefix '.jev-live-smoke.log.pending-' -MaximumBytes 16384
    $typeSafeLogFile = Read-JevStableFile -Path $logPath -Label 'Self-test TypeSafe Jev log'
    $typeSafeLogRecord = [ordered]@{ path = $script:JevLogName; bytes = $typeSafeLogFile.length; sha256 = $typeSafeLogFile.sha256 }
    $typeSafeReceipt = New-JevReceiptObject -Source $source -Snapshot $snapshot -ReadLockCount 2 -ValidationReceipt $validation `
      -ExpectedValidationReceiptSha256 $expectedValidationSha256 `
      -Artifacts $typeSafeArtifacts -BuildContract $buildContract -TimeoutSeconds 45 -LogRecord $typeSafeLogRecord -Validated $validatedTypeSafe
    $typeSafeReceiptBytes = $script:JevUtf8.GetBytes(($typeSafeReceipt | ConvertTo-Json -Depth 12 -Compress) + "`n")
    [void](Assert-JevReceiptBundle -GateDirectory $gate -Source $source -Snapshot $snapshot -ReadLockCount 2 `
        -ValidationReceipt $validation -ExpectedValidationReceiptSha256 $expectedValidationSha256 `
        -Artifacts $typeSafeArtifacts -BuildContract $buildContract -ProviderProfile $typeSafeProfile `
        -ReceiptBytes $typeSafeReceiptBytes -LogBytes $validTypeSafeProcess.stdout)
    foreach ($crossCase in @(
        @{ Label = 'TypeSafe evidence checked as OpenRouter'; Artifacts = $typeSafeArtifacts; Profile = $openRouterProfile },
        @{ Label = 'TypeSafe evidence bound to the OpenRouter example'; Artifacts = $artifacts; Profile = $typeSafeProfile }
      )) {
      $rejected = $false
      try {
        [void](Assert-JevReceiptBundle -GateDirectory $gate -Source $source -Snapshot $snapshot -ReadLockCount 2 `
            -ValidationReceipt $validation -ExpectedValidationReceiptSha256 $expectedValidationSha256 `
            -Artifacts $crossCase.Artifacts -BuildContract $buildContract -ProviderProfile $crossCase.Profile `
            -ReceiptBytes $typeSafeReceiptBytes -LogBytes $validTypeSafeProcess.stdout)
      } catch { $rejected = $true }
      if (-not $rejected) { throw "The self-test accepted $($crossCase.Label)." }
    }
    Publish-JevNewFile -Path $receiptPath -Bytes $typeSafeReceiptBytes -PendingPrefix '.jev-live-receipt.pending-' -MaximumBytes 65536
    Assert-JevGateInventory -GateDirectory $gate -State Complete
    [void](Assert-JevReceiptBundle -GateDirectory $gate -Source $source -Snapshot $snapshot -ReadLockCount 2 `
        -ValidationReceipt $validation -ExpectedValidationReceiptSha256 $expectedValidationSha256 `
        -Artifacts $typeSafeArtifacts -BuildContract $buildContract -ProviderProfile $typeSafeProfile)
    if ((Get-JevReceiptProviderProfile -Path $receiptPath).name -cne 'TypeSafe') {
      throw 'The self-test did not read the TypeSafe provider back from its receipt.'
    }
    $receiptVariants = @(
      @{ Label = 'stale schema /3 receipt'; Text = (ConvertFrom-JevStrictUtf8 -Bytes $typeSafeReceiptBytes -Label 'Self-test TypeSafe receipt').Replace('codehangar/jev-live-smoke-receipt/4', 'codehangar/jev-live-smoke-receipt/3') },
      @{ Label = 'unknown provider receipt'; Text = (ConvertFrom-JevStrictUtf8 -Bytes $typeSafeReceiptBytes -Label 'Self-test TypeSafe receipt').Replace('"provider":"typesafe"', '"provider":"elsewhere"') }
    )
    $variantPath = Join-Path $tempRoot $script:JevReceiptName
    foreach ($variant in $receiptVariants) {
      [IO.File]::WriteAllText($variantPath, $variant.Text, $script:JevUtf8)
      $rejected = $false
      try { [void](Get-JevReceiptProviderProfile -Path $variantPath) } catch { $rejected = $true }
      if (-not $rejected) { throw "The self-test accepted a $($variant.Label)." }
      [IO.File]::Delete($variantPath)
    }
  } finally {
    if (Test-Path -LiteralPath $tempRoot -PathType Container) { [IO.Directory]::Delete($tempRoot, $true) }
  }
  Write-Output 'PASS: Jev live evidence runner parser, TypeSafe and OpenRouter provider bindings, external QA receipt root, schema /4 (older refused), build-input /3, strict JSON, separate stream bounds, one process-and-drain deadline, inherited-pipe tree kill, exact failures, drift and no-overwrite self-tests; no Git, build, network or keyring operation ran.'
}

if ($SelfTest) {
  Invoke-JevSelfTest
  return
}

if (-not [OperatingSystem]::IsWindows()) { throw 'The Jev live evidence runner requires Windows.' }
$runProviderProfile = $null
if ($PSCmdlet.ParameterSetName -eq 'Run') {
  $runProviderProfile = $script:JevProviderProfiles[$Provider]
  if ($null -eq $runProviderProfile) {
    throw 'Run requires -Provider TypeSafe or -Provider OpenRouter.'
  }
  if (-not $AcknowledgeSyntheticLiveCall) {
    throw "Run requires -AcknowledgeSyntheticLiveCall because it sends the fixed synthetic fixture to $($runProviderProfile.endpoint) ($($runProviderProfile.name))."
  }
}
if ($PSCmdlet.ParameterSetName -eq 'Verify' -and -not $RequireCurrentSource) {
  throw 'Verify requires -RequireCurrentSource so stale source, receipts, tools and evidence cannot be accepted.'
}
$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..')).TrimEnd('\')
$qaGateRoot = [IO.Path]::GetFullPath((Join-Path $repoRoot '.local\qa-gates')).TrimEnd('\')
if (-not (Test-Path -LiteralPath $qaGateRoot -PathType Container)) { throw 'The canonical .local/qa-gates root does not exist.' }
$gateInput = if ($PSCmdlet.ParameterSetName -eq 'Verify') {
  $receiptInput = if ([IO.Path]::IsPathRooted($ReceiptPath)) { $ReceiptPath } else { Join-Path $repoRoot $ReceiptPath }
  $resolvedReceiptInput = [IO.Path]::GetFullPath($receiptInput)
  if ([IO.Path]::GetFileName($resolvedReceiptInput) -cne $script:JevReceiptName) {
    throw "Verify requires the canonical $($script:JevReceiptName) path."
  }
  [IO.Path]::GetDirectoryName($resolvedReceiptInput)
} else {
  if ([IO.Path]::IsPathRooted($GateDirectory)) { $GateDirectory } else { Join-Path $repoRoot $GateDirectory }
}
$resolvedGate = Assert-JevDirectoryChain -Path $gateInput -StopAt $qaGateRoot -Label 'Jev live gate directory'
if (-not [string]::Equals([IO.Path]::GetDirectoryName($resolvedGate).TrimEnd('\'), $qaGateRoot, [StringComparison]::OrdinalIgnoreCase)) {
  throw 'The Jev live gate directory must be one existing direct child of .local/qa-gates.'
}
$script:JevSensitiveMaterial = @(Get-JevSensitiveMaterial)
Assert-JevStaticGuards -RepoRoot $repoRoot

if ($Verify) {
  $canonicalReceiptPath = Join-Path $resolvedGate $script:JevReceiptName
  if (-not [string]::Equals([IO.Path]::GetFullPath($resolvedReceiptInput), [IO.Path]::GetFullPath($canonicalReceiptPath), [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Verify receipt path does not resolve to the canonical sibling receipt.'
  }
  $context = $null
  $validationReceiptRootLock = $null
  try {
    Assert-JevGateInventory -GateDirectory $resolvedGate -State Complete
    $verifyProviderProfile = Get-JevReceiptProviderProfile -Path $canonicalReceiptPath
    $validationReceiptRootLock = Open-JevValidationReceiptRootLock -GateDirectory $resolvedGate
    $context = Get-JevRunContext -RepoRoot $repoRoot -GateDirectory $resolvedGate `
      -ValidationReceiptLock $validationReceiptRootLock -ProviderProfile $verifyProviderProfile -RequireExecutable
    Assert-JevExactReadLock -Lock $validationReceiptRootLock
    Assert-JevTrackedReadLocks -Snapshot $context.snapshot -Locks $context.locks -Rehash
    Assert-JevBuildInputLocks -Context $context
    Assert-JevExactReadLock -Lock $context.executableLock
    Assert-JevBuildContractCurrent -RepoRoot $repoRoot -BootstrapTools $context.bootstrapTools `
      -Snapshot $context.snapshot -Expected $context.buildContract
    $bundle = Assert-JevReceiptBundle -GateDirectory $resolvedGate -Source $context.source -Snapshot $context.snapshot `
      -ReadLockCount $context.locks.Count -ValidationReceipt $context.validation -Artifacts $context.artifacts `
      -ExpectedValidationReceiptSha256 $context.validation.sha256 `
      -BuildContract $context.buildContract.evidence -ProviderProfile $verifyProviderProfile
    $finalSource = Get-JevSourceState -RepoRoot $repoRoot -GitTool $context.tools.git -Label 'Final Jev live verification source'
    if ($finalSource.head -cne $context.source.head -or $finalSource.tree -cne $context.source.tree -or $finalSource.branch -cne $context.source.branch) {
      throw 'The source changed during Jev live evidence verification.'
    }
    Assert-JevTrackedReadLocks -Snapshot $context.snapshot -Locks $context.locks -Rehash
    Assert-JevBuildInputLocks -Context $context
    Assert-JevExactReadLock -Lock $context.executableLock
    Assert-JevArtifactSetCurrent -RepoRoot $repoRoot -Artifacts $context.artifacts -Tools $context.tools -ProviderProfile $verifyProviderProfile
    Assert-JevBuildContractCurrent -RepoRoot $repoRoot -BootstrapTools $context.bootstrapTools `
      -Snapshot $context.snapshot -Expected $context.buildContract
    $validationAgain = Assert-JevQaValidationReceipt -GateDirectory $resolvedGate -Source $context.source -Snapshot $context.snapshot
    if ($validationAgain.sha256 -cne $context.validation.sha256 -or $validationAgain.bytes -ne $context.validation.bytes) {
      throw 'The QA validation receipt changed during Jev live evidence verification.'
    }
    Assert-JevExactReadLock -Lock $validationReceiptRootLock
    Write-Output ([ordered]@{
      schema = 'codehangar/jev-live-smoke-verification/2'
      status = 'verified'
      provider = $bundle.validated.provider
      endpoint = $bundle.validated.endpoint
      requestedModel = $bundle.validated.requestedModel
      sourceHead = $context.source.head
      sourceTree = $context.source.tree
      receiptSha256 = $bundle.receipt.sha256
      logSha256 = $bundle.log.sha256
      resolvedModel = $bundle.validated.resolvedModel
      choice = $bundle.validated.choice
    } | ConvertTo-Json -Compress)
  } finally {
    if ($null -ne $context) {
      Close-JevReadLocks -Locks @($context.executableLock)
      Close-JevReadLocks -Locks @($context.toolchainLocks)
      Close-JevReadLocks -Locks @($context.cargoInputLocks)
      Close-JevReadLocks -Locks @($context.toolLocks)
      Close-JevTrackedReadLocks -Locks $context.locks
    }
    Close-JevReadLocks -Locks @($validationReceiptRootLock)
  }
  return
}

Assert-JevGateInventory -GateDirectory $resolvedGate -State Base
$context = $null
$buildWorkspace = $null
$executableLock = $null
$validationReceiptRootLock = $null
[byte[]]$liveBytes = $null
[byte[]]$receiptBytes = $null
try {
  $validationReceiptRootLock = Open-JevValidationReceiptRootLock -GateDirectory $resolvedGate `
    -ExpectedSha256 $ExpectedValidationReceiptSha256
  $context = Get-JevRunContext -RepoRoot $repoRoot -GateDirectory $resolvedGate `
    -ValidationReceiptLock $validationReceiptRootLock -ProviderProfile $runProviderProfile
  if ($context.validation.sha256 -cne $ExpectedValidationReceiptSha256) {
    throw 'The parsed QA validation receipt does not match the externally selected receipt hash.'
  }
  Assert-JevExactReadLock -Lock $validationReceiptRootLock
  Assert-JevTrackedReadLocks -Snapshot $context.snapshot -Locks $context.locks -Rehash
  Assert-JevBuildInputLocks -Context $context
  Assert-JevBuildContractCurrent -RepoRoot $repoRoot -BootstrapTools $context.bootstrapTools `
    -Snapshot $context.snapshot -Expected $context.buildContract
  $buildWorkspace = New-JevBuildWorkspace -Snapshot $context.snapshot -SourceLocks $context.locks `
    -CargoInputLocks $context.cargoInputLocks -BuildContract $context.buildContract
  Assert-JevBuildWorkspace -Workspace $buildWorkspace -Snapshot $context.snapshot
  $build = Invoke-JevProcess -Executable $context.tools.cargo.path `
    -Arguments @('build', '--offline', '--locked', '--manifest-path', (Join-Path $buildWorkspace.sourceRoot 'Cargo.toml'), '-p', 'hangar-ai', '--example', [string]$runProviderProfile.example) `
    -WorkingDirectory $buildWorkspace.workRoot -TimeoutMilliseconds 1200000 -MaximumStdoutBytes 1048576 `
    -MaximumStderrBytes 8388608 -AllowStandardError -BoundBuildEnvironment $buildWorkspace.environment
  if ($build.stdout.Length -gt 0) { [Array]::Clear($build.stdout, 0, $build.stdout.Length) }
  Assert-JevBuildWorkspace -Workspace $buildWorkspace -Snapshot $context.snapshot
  Assert-JevBuildContractCurrent -RepoRoot $repoRoot -BootstrapTools $context.bootstrapTools `
    -Snapshot $context.snapshot -Expected $context.buildContract
  $runProviderPaths = Get-JevExamplePaths -ProviderProfile $runProviderProfile
  $publishedExecutable = Publish-JevExecutable -SourcePath (Join-Path $buildWorkspace.targetRoot ('debug\examples\' + $runProviderPaths.executableName)) `
    -RepoRoot $repoRoot -ProviderProfile $runProviderProfile
  $executableLock = $publishedExecutable.lock
  $context.artifacts.executable = $publishedExecutable.record
  Assert-JevArtifactSetCurrent -RepoRoot $repoRoot -Artifacts $context.artifacts -Tools $context.tools -ProviderProfile $runProviderProfile

  $live = Invoke-JevProcess -Executable (Join-Path $repoRoot $runProviderPaths.executableLocal) `
    -Arguments @() -WorkingDirectory $buildWorkspace.workRoot -TimeoutMilliseconds ($TimeoutSeconds * 1000) `
    -MaximumStdoutBytes 16384 -MaximumStderrBytes 16384
  $liveBytes = $live.stdout
  $validated = Assert-JevLiveOutput -Bytes $liveBytes -Label 'Jev live child stdout' -ProviderProfile $runProviderProfile

  $finalSource = Get-JevSourceState -RepoRoot $repoRoot -GitTool $context.tools.git -Label 'Final Jev live source'
  if ($finalSource.head -cne $context.source.head -or $finalSource.tree -cne $context.source.tree -or $finalSource.branch -cne $context.source.branch) {
    throw 'The source changed during the Jev live evidence run.'
  }
  Assert-JevTrackedReadLocks -Snapshot $context.snapshot -Locks $context.locks -Rehash
  Assert-JevBuildWorkspace -Workspace $buildWorkspace -Snapshot $context.snapshot
  Assert-JevBuildInputLocks -Context $context
  Assert-JevExactReadLock -Lock $executableLock
  Assert-JevArtifactSetCurrent -RepoRoot $repoRoot -Artifacts $context.artifacts -Tools $context.tools -ProviderProfile $runProviderProfile
  Assert-JevBuildContractCurrent -RepoRoot $repoRoot -BootstrapTools $context.bootstrapTools `
    -Snapshot $context.snapshot -Expected $context.buildContract
  $validationAgain = Assert-JevQaValidationReceipt -GateDirectory $resolvedGate -Source $context.source -Snapshot $context.snapshot
  if ($validationAgain.sha256 -cne $context.validation.sha256 -or $validationAgain.bytes -ne $context.validation.bytes) {
    throw 'The QA validation receipt changed during the Jev live evidence run.'
  }

  $logPath = Join-Path $resolvedGate $script:JevLogName
  Publish-JevNewFile -Path $logPath -Bytes $liveBytes -PendingPrefix '.jev-live-smoke.log.pending-' -MaximumBytes 16384
  Assert-JevGateInventory -GateDirectory $resolvedGate -State WithLog
  $logFile = Read-JevStableFile -Path $logPath -Label 'Published Jev live log'
  $logRecord = [ordered]@{ path = $script:JevLogName; bytes = $logFile.length; sha256 = $logFile.sha256 }
  $receipt = New-JevReceiptObject -Source $context.source -Snapshot $context.snapshot -ReadLockCount $context.locks.Count `
    -ValidationReceipt $context.validation -ExpectedValidationReceiptSha256 $ExpectedValidationReceiptSha256 `
    -Artifacts $context.artifacts -BuildContract $context.buildContract.evidence -TimeoutSeconds $TimeoutSeconds `
    -LogRecord $logRecord -Validated $validated
  $receiptBytes = $script:JevUtf8.GetBytes(($receipt | ConvertTo-Json -Depth 12 -Compress) + "`n")
  [void](Assert-JevReceiptBundle -GateDirectory $resolvedGate -Source $context.source -Snapshot $context.snapshot `
      -ReadLockCount $context.locks.Count -ValidationReceipt $context.validation -Artifacts $context.artifacts `
      -ExpectedValidationReceiptSha256 $ExpectedValidationReceiptSha256 `
      -BuildContract $context.buildContract.evidence -ProviderProfile $runProviderProfile -ReceiptBytes $receiptBytes -LogBytes $liveBytes)
  Assert-JevTrackedReadLocks -Snapshot $context.snapshot -Locks $context.locks -Rehash
  Assert-JevBuildWorkspace -Workspace $buildWorkspace -Snapshot $context.snapshot
  Assert-JevBuildInputLocks -Context $context
  Assert-JevExactReadLock -Lock $executableLock
  Assert-JevArtifactSetCurrent -RepoRoot $repoRoot -Artifacts $context.artifacts -Tools $context.tools -ProviderProfile $runProviderProfile
  Assert-JevBuildContractCurrent -RepoRoot $repoRoot -BootstrapTools $context.bootstrapTools `
    -Snapshot $context.snapshot -Expected $context.buildContract
  Assert-JevExactReadLock -Lock $validationReceiptRootLock
  $logFinal = Read-JevStableFile -Path $logPath -Label 'Final Jev live log'
  if ($logFinal.sha256 -cne $logRecord.sha256 -or $logFinal.length -ne $logRecord.bytes) { throw 'The Jev live log changed before receipt publication.' }
  $receiptPath = Join-Path $resolvedGate $script:JevReceiptName
  Publish-JevNewFile -Path $receiptPath -Bytes $receiptBytes -PendingPrefix '.jev-live-receipt.pending-' -MaximumBytes 65536
  Assert-JevGateInventory -GateDirectory $resolvedGate -State Complete
  [void](Assert-JevReceiptBundle -GateDirectory $resolvedGate -Source $context.source -Snapshot $context.snapshot `
      -ReadLockCount $context.locks.Count -ValidationReceipt $context.validation -Artifacts $context.artifacts `
      -ExpectedValidationReceiptSha256 $ExpectedValidationReceiptSha256 `
      -BuildContract $context.buildContract.evidence -ProviderProfile $runProviderProfile)
  Assert-JevExactReadLock -Lock $validationReceiptRootLock
  Write-Output ([ordered]@{
    schema = 'codehangar/jev-live-smoke-run/2'
    gateDirectory = $resolvedGate
    provider = $validated.provider
    endpoint = $validated.endpoint
    requestedModel = $validated.requestedModel
    receipt = $receiptPath
    receiptSha256 = (Get-JevSha256Bytes -Bytes $receiptBytes)
    logSha256 = $logRecord.sha256
    sourceHead = $context.source.head
    sourceTree = $context.source.tree
    validationReceiptSha256 = $context.validation.sha256
    resolvedModel = $validated.resolvedModel
    choice = $validated.choice
  } | ConvertTo-Json -Compress)
} finally {
  if ($null -ne $liveBytes) { [Array]::Clear($liveBytes, 0, $liveBytes.Length) }
  if ($null -ne $receiptBytes) { [Array]::Clear($receiptBytes, 0, $receiptBytes.Length) }
  Close-JevReadLocks -Locks @($executableLock)
  Close-JevReadLocks -Locks @($validationReceiptRootLock)
  try {
    Close-JevBuildWorkspace -Workspace $buildWorkspace
  } finally {
    if ($null -ne $context) {
      Close-JevReadLocks -Locks @($context.toolchainLocks)
      Close-JevReadLocks -Locks @($context.cargoInputLocks)
      Close-JevReadLocks -Locks @($context.toolLocks)
      Close-JevTrackedReadLocks -Locks $context.locks
    }
  }
}
