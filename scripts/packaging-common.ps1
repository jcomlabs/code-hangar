Set-StrictMode -Version Latest
$script:CodeHangarPackagingScriptsRoot = $PSScriptRoot

. (Join-Path $PSScriptRoot 'packaging-intelligence.ps1')
. (Join-Path $PSScriptRoot 'release-git.ps1')

$script:CodeHangarReleaseBuildInputCustody = $null
$script:CodeHangarVerifiedChildBuildEnvironment = $null
$script:CodeHangarChildBuildEnvironmentDiscovery = $false

function Test-CodeHangarBoundBuildEnvironmentValue {
  param(
    [Parameter(Mandatory = $true)][string]$Name,
    [AllowEmptyString()][string]$Value
  )

  $binding = $script:CodeHangarReleaseBuildInputCustody
  if ($null -eq $binding) { $binding = Get-CodeHangarVerifiedChildBuildEnvironment }
  if ($null -eq $binding -or $null -eq $binding.BoundEnvironment) {
    return $false
  }
  $bound = $binding.BoundEnvironment
  return $bound.ContainsKey($Name) -and
    [string]::Equals([string]$bound[$Name], $Value, [System.StringComparison]::Ordinal)
}

function Assert-PackagingEnvironmentOverrides {
  param([System.Collections.IDictionary]$Environment)

  if ($null -eq $Environment) {
    $Environment = [System.Environment]::GetEnvironmentVariables()
  }
  Assert-CodeHangarSafeGitEnvironment -Environment $Environment -Label 'Worktree-bound packaging'
  if (-not $script:CodeHangarChildBuildEnvironmentDiscovery -and
      $null -eq $script:CodeHangarReleaseBuildInputCustody) {
    [void](Get-CodeHangarVerifiedChildBuildEnvironment)
  }
  foreach ($name in @(
      "NODE_PATH",
      "NODE_OPTIONS",
      "NAPI_RS_NATIVE_LIBRARY_PATH",
      "NAPI_RS_FORCE_WASI",
      "NAPI_RS_ENFORCE_VERSION_CHECK",
      "RUSTFLAGS",
      "RUSTDOCFLAGS",
      "RUSTC",
      "RUSTC_WRAPPER",
      "RUSTC_WORKSPACE_WRAPPER",
      "RUSTUP_TOOLCHAIN",
      "RUSTUP_DIST_SERVER",
      "RUSTUP_UPDATE_ROOT",
      "CC",
      "CXX",
      "AR",
      "CL",
      "LINK",
      "CFLAGS",
      "CXXFLAGS",
      "CPPFLAGS",
      "LDFLAGS",
      "CARGO_ENCODED_RUSTFLAGS",
      "CARGO_BUILD_RUSTC",
      "CARGO_BUILD_RUSTC_WRAPPER",
      "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
      "INCLUDE",
      "LIB",
      "LIBPATH",
      "RC",
      "VCINSTALLDIR",
      "VCToolsInstallDir",
      "WindowsSdkDir",
      "WindowsSDKVersion",
      "UniversalCRTSdkDir",
      "UCRTVersion"
    )) {
    $value = $Environment[$name]
    if ($null -ne $value -and -not [string]::IsNullOrWhiteSpace([string]$value) -and
        -not (Test-CodeHangarBoundBuildEnvironmentValue -Name $name -Value ([string]$value))) {
      throw "$name must be empty for worktree-bound packaging."
    }
  }
  foreach ($entry in $Environment.GetEnumerator()) {
    $name = [string]$entry.Key
    $value = [string]$entry.Value
    if ($name.StartsWith("TAURI_", [System.StringComparison]::OrdinalIgnoreCase) -and
        -not [string]::IsNullOrWhiteSpace($value)) {
      throw "$name is a build-affecting TAURI_* override and must be empty while packaging."
    }
    if (($name.StartsWith("CARGO_PROFILE_", [System.StringComparison]::OrdinalIgnoreCase) -or
         $name -match '^CARGO_TARGET_.+_(RUSTFLAGS|LINKER|RUNNER)$' -or
         $name -match '^(CC|CXX|AR)_.+$' -or
         $name -match '^CARGO_(?:REGISTRIES|SOURCE|HTTP)_' -or
         ($name -match '^CARGO_NET_' -and $name -ine 'CARGO_NET_OFFLINE')) -and
        -not [string]::IsNullOrWhiteSpace($value) -and
        -not (Test-CodeHangarBoundBuildEnvironmentValue -Name $name -Value $value)) {
      throw "$name is a build-affecting Cargo override and must be empty while packaging."
    }
  }
}

function Assert-FixedLocalPathChain {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$RequireExisting
  )

  $fullPath = [System.IO.Path]::GetFullPath($Path)
  if ($fullPath.StartsWith("\\", [System.StringComparison]::Ordinal)) {
    throw "$Label must not be a UNC/network path: $fullPath"
  }
  $root = [System.IO.Path]::GetPathRoot($fullPath)
  if ([string]::IsNullOrWhiteSpace($root)) {
    throw "$Label has no local drive root: $fullPath"
  }
  $drive = [System.IO.DriveInfo]::new($root)
  if (-not $drive.IsReady -or $drive.DriveType -ne [System.IO.DriveType]::Fixed) {
    throw "$Label must be on a ready fixed local drive, not $($drive.DriveType): $fullPath"
  }

  $current = $root
  $relative = $fullPath.Substring($root.Length)
  if ($relative.Contains(':')) {
    throw "$Label must not address an alternate data stream: $fullPath"
  }
  $segments = $relative.Split(
    [char[]]@([System.IO.Path]::DirectorySeparatorChar, [System.IO.Path]::AltDirectorySeparatorChar),
    [System.StringSplitOptions]::RemoveEmptyEntries
  )
  foreach ($segment in $segments) {
    $current = [System.IO.Path]::Combine($current, $segment)
    # Query the component itself, including its reparse attribute, without the
    # repeated PowerShell provider dispatch needed by Test-Path and Get-Item.
    # Only the two missing-path errors have the prior optional-leaf semantics;
    # access, device and other I/O failures remain fail-closed.
    $attributes = $null
    try {
      $attributes = [System.IO.File]::GetAttributes($current)
    } catch [System.IO.FileNotFoundException] {
    } catch [System.IO.DirectoryNotFoundException] {
    }
    if ($null -eq $attributes) {
      if ($RequireExisting) {
        throw "$Label path component does not exist: $current"
      }
      break
    }
    if (($attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw "$Label path contains a reparse point: $current"
    }
  }
}

function Get-CodeHangarReleasePathStreams {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label
  )

  if (-not $IsWindows) { return @() }
  $fullPath = [System.IO.Path]::GetFullPath($Path)
  if ($fullPath.StartsWith('\\', [System.StringComparison]::Ordinal)) {
    throw "$Label alternate-data-stream inventory requires a canonical local DOS path."
  }
  # PowerShell's FileSystem provider can resolve ordinary long paths, but its
  # -Stream implementation still uses the legacy MAX_PATH form. Query the
  # already validated local path through the Win32 extended-length spelling so
  # long inputs receive the same ADS inspection as short inputs.
  $queryPath = '\\?\' + $fullPath
  try {
    return @(Get-Item -LiteralPath $queryPath -Stream * -Force -ErrorAction Stop)
  } catch {
    throw [System.InvalidOperationException]::new(
      "$Label alternate-data-stream inventory failed: $fullPath",
      $_.Exception
    )
  }
}

function Resolve-CodeHangarReleaseExecutable {
  param(
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [switch]$RequireAuthenticode
  )

  # A Store (MSIX) install puts an execution alias (a reparse point) first on every PATH
  # its process sees, even one built from scratch. Skip such aliases and take the first
  # regular file; every check below still applies to the one chosen.
  $candidates = @(Get-Command "$Name.exe" -CommandType Application -All -ErrorAction Stop)
  $command = $candidates | Where-Object {
    $candidate = Get-Item -LiteralPath ([System.IO.Path]::GetFullPath($_.Source)) -Force -ErrorAction SilentlyContinue
    $null -ne $candidate -and (($candidate.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -eq 0)
  } | Select-Object -First 1
  if ($null -eq $command) { $command = $candidates | Select-Object -First 1 }
  $path = [System.IO.Path]::GetFullPath($command.Source)
  Assert-FixedLocalPathChain -Path $path -Label "The $Name release executable" -RequireExisting
  $item = Get-Item -LiteralPath $path -Force
  if ($item.PSIsContainer -or (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) -or $item.Length -le 0) {
    throw "The $Name release executable must be a regular non-empty file."
  }
  if (Test-CodeHangarPathInside -Parent $RepoRoot -Child $path) {
    throw "The $Name release executable resolves inside the packaging worktree."
  }
  if ($RequireAuthenticode -and $IsWindows -and
      (Get-AuthenticodeSignature -LiteralPath $path).Status -ne [System.Management.Automation.SignatureStatus]::Valid) {
    throw "The $Name release executable does not have a valid Authenticode signature."
  }
  return $path
}

function Resolve-CodeHangarNasm {
  param(
    [Parameter(Mandatory = $true)][string]$PerlPath,
    [Parameter(Mandatory = $true)][string]$RepoRoot
  )

  # Strawberry Perl carries the assembler OpenSSL needs. Without it OpenSSL is built, with no
  # warning, without the processor's own AES and SHA instructions, and every read of the
  # encrypted list takes two to three times as long.
  $perlRoot = [System.IO.Path]::GetDirectoryName([System.IO.Path]::GetDirectoryName([System.IO.Path]::GetFullPath($PerlPath)))
  $nasm = [System.IO.Path]::GetFullPath((Join-Path $perlRoot '..\c\bin\nasm.exe'))
  Assert-FixedLocalPathChain -Path $nasm -Label 'The NASM assembler beside the native Perl' -RequireExisting
  $item = Get-Item -LiteralPath $nasm -Force
  if ($item.PSIsContainer -or (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) -or $item.Length -le 0) {
    throw 'The NASM assembler must be a regular non-empty file beside the native Perl.'
  }
  if (Test-CodeHangarPathInside -Parent $RepoRoot -Child $nasm) {
    throw 'The NASM assembler resolves inside the packaging source tree.'
  }
  return $nasm
}

function Resolve-CodeHangarNpmCli {
  param(
    [Parameter(Mandatory = $true)][string]$NodePath,
    [Parameter(Mandatory = $true)][string]$RepoRoot
  )

  $nodeDirectory = [System.IO.Path]::GetDirectoryName([System.IO.Path]::GetFullPath($NodePath))
  $npmCli = [System.IO.Path]::GetFullPath((Join-Path $nodeDirectory 'node_modules\npm\bin\npm-cli.js'))
  Assert-FixedLocalPathChain -Path $npmCli -Label 'The npm release CLI' -RequireExisting
  $item = Get-Item -LiteralPath $npmCli -Force
  if ($item.PSIsContainer -or
      (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) -or
      $item.Length -le 0) {
    throw 'The npm release CLI must be a regular non-empty file beside the validated Node.js installation.'
  }
  if (Test-CodeHangarPathInside -Parent $RepoRoot -Child $npmCli) {
    throw 'The npm release CLI resolves inside the packaging source tree.'
  }
  return $npmCli
}

function Invoke-CodeHangarReleaseToolText {
  param(
    [Parameter(Mandatory = $true)][string]$FilePath,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $result = Invoke-CodeHangarBoundedChildProcess `
    -Executable $FilePath `
    -Arguments $Arguments `
    -WorkingDirectory ([string](Get-Location).Path) `
    -TimeoutMilliseconds 30000 `
    -MaximumStdoutBytes 16384 `
    -MaximumStderrBytes 16384 `
    -TrustedPathDirectories @([System.IO.Path]::GetDirectoryName([System.IO.Path]::GetFullPath($FilePath))) `
    -Label $Label
  $text = [System.Text.UTF8Encoding]::new($false, $true).GetString($result.StdoutBytes).Trim()
  if ([string]::IsNullOrWhiteSpace($text) -or $text.Length -gt 16KB -or $text.IndexOf([char]0) -ge 0) {
    throw "$Label returned invalid version evidence."
  }
  return $text
}

function Get-StringSha256 {
  param([Parameter(Mandatory = $true)][string]$Value)

  $bytes = [System.Text.UTF8Encoding]::new($false).GetBytes($Value)
  return [System.Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
}

function Assert-NoCargoConfigChain {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$CargoHome
  )

  foreach ($name in @('config', 'config.toml')) {
    if (Test-Path -LiteralPath (Join-Path $CargoHome $name)) {
      throw "CARGO_HOME contains $name; release packaging requires a configuration-free Cargo home."
    }
  }
  $current = [System.IO.Path]::GetFullPath($RepoRoot)
  while (-not [string]::IsNullOrWhiteSpace($current)) {
    $cargoDirectory = Join-Path $current '.cargo'
    if (Test-Path -LiteralPath $cargoDirectory) {
      $cargoDirectoryItem = Get-Item -LiteralPath $cargoDirectory -Force
      if (-not $cargoDirectoryItem.PSIsContainer -or
          (($cargoDirectoryItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
        throw "The packaging path contains an unsafe Cargo configuration directory: $cargoDirectory"
      }
    }
    foreach ($name in @('.cargo\config', '.cargo\config.toml')) {
      if (Test-Path -LiteralPath (Join-Path $current $name)) {
        throw "The packaging path inherits a Cargo config file; release packaging requires no ambient Cargo config."
      }
    }
    $parent = [System.IO.Path]::GetDirectoryName($current)
    if ([string]::IsNullOrWhiteSpace($parent) -or $parent -eq $current) { break }
    $current = $parent
  }
}

function Open-CodeHangarCargoConfigChainCustody {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$CargoHome
  )

  $root = [System.IO.Path]::GetFullPath($RepoRoot).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  $cargoHomeFull = [System.IO.Path]::GetFullPath($CargoHome).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  Assert-FixedLocalPathChain -Path $root -Label 'The Cargo-config custody source root' -RequireExisting
  Assert-FixedLocalPathChain -Path $cargoHomeFull -Label 'The Cargo-config custody CARGO_HOME' -RequireExisting
  Assert-NoCargoConfigChain -RepoRoot $root -CargoHome $cargoHomeFull

  $plans = [System.Collections.Generic.List[object]]::new()
  $planKeys = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
  foreach ($name in @('config', 'config.toml')) {
    $key = "$cargoHomeFull`n$name"
    if ($planKeys.Add($key)) {
      $plans.Add([pscustomobject]@{ Directory = $cargoHomeFull; Filter = $name; EntryOnly = $false })
    }
  }
  $cargoHomeParent = [System.IO.Path]::GetDirectoryName($cargoHomeFull)
  if (-not [string]::IsNullOrWhiteSpace($cargoHomeParent)) {
    $cargoHomeLeaf = [System.IO.Path]::GetFileName($cargoHomeFull)
    $key = "$cargoHomeParent`n$cargoHomeLeaf"
    if ($planKeys.Add($key)) {
      $plans.Add([pscustomobject]@{ Directory = $cargoHomeParent; Filter = $cargoHomeLeaf; EntryOnly = $true })
    }
  }

  $current = $root
  while (-not [string]::IsNullOrWhiteSpace($current)) {
    $cargoDirectory = Join-Path $current '.cargo'
    $key = "$current`n.cargo"
    if ($planKeys.Add($key)) {
      $plans.Add([pscustomobject]@{ Directory = $current; Filter = '.cargo'; EntryOnly = $true })
    }
    if (Test-Path -LiteralPath $cargoDirectory) {
      $cargoDirectoryItem = Get-Item -LiteralPath $cargoDirectory -Force
      if (-not $cargoDirectoryItem.PSIsContainer -or
          (($cargoDirectoryItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
        throw "The packaging path contains an unsafe Cargo configuration directory: $cargoDirectory"
      }
      foreach ($name in @('config', 'config.toml')) {
        $key = "$cargoDirectory`n$name"
        if ($planKeys.Add($key)) {
          $plans.Add([pscustomobject]@{ Directory = $cargoDirectory; Filter = $name; EntryOnly = $false })
        }
      }
    }
    $parent = [System.IO.Path]::GetDirectoryName($current)
    if ([string]::IsNullOrWhiteSpace($parent) -or $parent -eq $current) { break }
    $current = $parent
  }

  $watchers = [System.Collections.Generic.List[System.IO.FileSystemWatcher]]::new()
  $sourceIdentifiers = [System.Collections.Generic.List[string]]::new()
  try {
    foreach ($plan in $plans) {
      $watcher = [System.IO.FileSystemWatcher]::new([string]$plan.Directory, [string]$plan.Filter)
      $watcher.IncludeSubdirectories = $false
      $watcher.InternalBufferSize = 8192
      $watcher.NotifyFilter = if ([bool]$plan.EntryOnly) {
        [System.IO.NotifyFilters]::FileName -bor [System.IO.NotifyFilters]::DirectoryName
      } else {
        [System.IO.NotifyFilters]::FileName -bor
          [System.IO.NotifyFilters]::DirectoryName -bor
          [System.IO.NotifyFilters]::LastWrite -bor
          [System.IO.NotifyFilters]::Size -bor
          [System.IO.NotifyFilters]::Attributes -bor
          [System.IO.NotifyFilters]::Security
      }
      $watchers.Add($watcher)
      foreach ($eventName in @('Created', 'Changed', 'Deleted', 'Renamed', 'Error')) {
        $sourceIdentifier = "CodeHangarCargoConfig-$([guid]::NewGuid().ToString('N'))"
        [void](Register-ObjectEvent `
          -InputObject $watcher `
          -EventName $eventName `
          -SourceIdentifier $sourceIdentifier)
        $sourceIdentifiers.Add($sourceIdentifier)
      }
      $watcher.EnableRaisingEvents = $true
    }

    # No Cargo process runs while custody is being established. Rechecking
    # after every watcher is live closes setup races before any build begins.
    Assert-NoCargoConfigChain -RepoRoot $root -CargoHome $cargoHomeFull
    return [pscustomobject]@{
      RepoRoot = $root
      CargoHome = $cargoHomeFull
      Watchers = $watchers
      SourceIdentifiers = $sourceIdentifiers
    }
  } catch {
    foreach ($watcher in $watchers) {
      $watcher.EnableRaisingEvents = $false
      $watcher.Dispose()
    }
    foreach ($sourceIdentifier in $sourceIdentifiers) {
      Unregister-Event -SourceIdentifier $sourceIdentifier -ErrorAction SilentlyContinue
      Remove-Event -SourceIdentifier $sourceIdentifier -ErrorAction SilentlyContinue
    }
    throw
  }
}

function Assert-CodeHangarCargoConfigChainCustodyState {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [string]$Label = 'The Cargo configuration chain'
  )

  # FileSystemWatcher delivery is asynchronous. A short quiescence interval
  # makes a just-completed build event observable before release artefacts are
  # copied out of the isolated source tree.
  Start-Sleep -Milliseconds 150
  Assert-NoCargoConfigChain -RepoRoot $Custody.RepoRoot -CargoHome $Custody.CargoHome
  foreach ($watcher in $Custody.Watchers) {
    if (-not $watcher.EnableRaisingEvents) {
      throw "$Label lost a Cargo-config custody watcher."
    }
  }
  foreach ($sourceIdentifier in $Custody.SourceIdentifiers) {
    if (@(Get-Event -SourceIdentifier $sourceIdentifier -ErrorAction SilentlyContinue).Count -gt 0) {
      throw "$Label changed transiently while release inputs were under custody."
    }
  }
  return $true
}

function Close-CodeHangarCargoConfigChainCustody {
  param($Custody)

  if ($null -eq $Custody) { return }
  foreach ($watcher in $Custody.Watchers) {
    try { $watcher.EnableRaisingEvents = $false } catch { }
  }
  foreach ($sourceIdentifier in $Custody.SourceIdentifiers) {
    Unregister-Event -SourceIdentifier $sourceIdentifier -ErrorAction SilentlyContinue
    Remove-Event -SourceIdentifier $sourceIdentifier -ErrorAction SilentlyContinue
  }
  foreach ($watcher in $Custody.Watchers) {
    try { $watcher.Dispose() } catch { }
  }
}

function Get-CodeHangarReleaseToolchain {
  param([Parameter(Mandatory = $true)][string]$RepoRoot)

  Assert-PackagingEnvironmentOverrides
  $root = [System.IO.Path]::GetFullPath($RepoRoot)
  $cargo = Resolve-CodeHangarReleaseExecutable -Name 'cargo' -RepoRoot $root
  $rustc = Resolve-CodeHangarReleaseExecutable -Name 'rustc' -RepoRoot $root
  $node = Resolve-CodeHangarReleaseExecutable -Name 'node' -RepoRoot $root -RequireAuthenticode
  $npmCli = Resolve-CodeHangarNpmCli -NodePath $node -RepoRoot $root
  $git = Resolve-CodeHangarGitExecutable -RepoRoot $root
  $perl = Resolve-CodeHangarReleaseExecutable -Name 'perl' -RepoRoot $root

  $cargoHome = if ([string]::IsNullOrWhiteSpace($env:CARGO_HOME)) {
    [System.IO.Path]::GetDirectoryName([System.IO.Path]::GetDirectoryName($cargo))
  } else {
    [System.IO.Path]::GetFullPath($env:CARGO_HOME)
  }
  $rustupHome = if ([string]::IsNullOrWhiteSpace($env:RUSTUP_HOME)) {
    Join-Path ([System.IO.Path]::GetDirectoryName($cargoHome)) '.rustup'
  } else {
    [System.IO.Path]::GetFullPath($env:RUSTUP_HOME)
  }
  Assert-FixedLocalPathChain -Path $cargoHome -Label 'CARGO_HOME' -RequireExisting
  Assert-FixedLocalPathChain -Path $rustupHome -Label 'RUSTUP_HOME' -RequireExisting
  $sourceCargoHome = $cargoHome
  $cargoHomeEvidence = $cargoHome
  $buildInputContract = 'inactive'
  $activeCustody = $script:CodeHangarReleaseBuildInputCustody
  if ($null -eq $activeCustody) { $activeCustody = Get-CodeHangarVerifiedChildBuildEnvironment }
  if ($null -ne $activeCustody) {
    if (-not ([System.IO.Path]::GetFullPath($cargoHome)).Equals(
        [System.IO.Path]::GetFullPath([string]$activeCustody.IsolatedCargoHome),
        [System.StringComparison]::OrdinalIgnoreCase
      )) {
      throw 'The active release build-input custody does not own CARGO_HOME.'
    }
    $sourceCargoHome = [System.IO.Path]::GetFullPath([string]$activeCustody.SourceCargoHome)
    $cargoHomeEvidence = 'isolated-run-cargo-home'
    if ($null -ne $script:CodeHangarReleaseBuildInputCustody) {
      $buildInputContract = [string]$activeCustody.Evidence.contract_sha256
    } else {
      $buildInputContract = [string]$activeCustody.BuildInputContractSha256
    }
  }
  Assert-FixedLocalPathChain -Path $sourceCargoHome -Label 'The Cargo executable owner home' -RequireExisting
  $expectedCargoBin = [System.IO.Path]::GetFullPath((Join-Path $sourceCargoHome 'bin')).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  foreach ($tool in @($cargo, $rustc)) {
    $toolParent = [System.IO.Path]::GetDirectoryName($tool).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
    if (-not $toolParent.Equals($expectedCargoBin, [System.StringComparison]::OrdinalIgnoreCase)) {
      throw 'cargo and rustc must resolve from the validated CARGO_HOME\bin directory.'
    }
  }
  Assert-NoCargoConfigChain -RepoRoot $root -CargoHome $cargoHome
  $env:CARGO_HOME = $cargoHome
  $env:RUSTUP_HOME = $rustupHome

  $cargoTargetMode = 'unset'
  if (-not [string]::IsNullOrWhiteSpace($env:CARGO_TARGET_DIR)) {
    $actualCargoTarget = [System.IO.Path]::GetFullPath($env:CARGO_TARGET_DIR).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
    $expectedCargoTarget = [System.IO.Path]::GetFullPath((Join-Path $root 'target')).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
    if (-not $actualCargoTarget.Equals($expectedCargoTarget, [System.StringComparison]::OrdinalIgnoreCase)) {
      throw 'The release toolchain CARGO_TARGET_DIR is outside the active source snapshot.'
    }
    # PrepareSigning and BundleSigned use separate random snapshot paths. Bind
    # the enforced target relationship so equivalent isolated runs produce the
    # same receipt contract without trusting either absolute temporary path.
    $cargoTargetMode = 'active-source-target'
  }

  $cargoVersion = Invoke-CodeHangarReleaseToolText -FilePath $cargo -Arguments @('--version', '--verbose') -Label 'cargo version query'
  $rustcVersion = Invoke-CodeHangarReleaseToolText -FilePath $rustc -Arguments @('-Vv') -Label 'rustc version query'
  $nodeVersion = Invoke-CodeHangarReleaseToolText -FilePath $node -Arguments @('--version') -Label 'Node.js version query'
  $npmVersion = Invoke-CodeHangarReleaseToolText -FilePath $node -Arguments @($npmCli, '--version') -Label 'npm version query'
  $gitVersion = Invoke-CodeHangarReleaseToolText -FilePath $git -Arguments @('--version') -Label 'Git version query'
  $evidenceBody = [ordered]@{
    schema = 'codehangar/release-toolchain/2'
    cargo_sha256 = (Get-FileHash -LiteralPath $cargo -Algorithm SHA256).Hash.ToLowerInvariant()
    cargo_version_sha256 = (Get-StringSha256 -Value $cargoVersion).ToLowerInvariant()
    rustc_sha256 = (Get-FileHash -LiteralPath $rustc -Algorithm SHA256).Hash.ToLowerInvariant()
    rustc_version_sha256 = (Get-StringSha256 -Value $rustcVersion).ToLowerInvariant()
    node_sha256 = (Get-FileHash -LiteralPath $node -Algorithm SHA256).Hash.ToLowerInvariant()
    node_version = $nodeVersion
    npm_cli_sha256 = (Get-FileHash -LiteralPath $npmCli -Algorithm SHA256).Hash.ToLowerInvariant()
    npm_version = $npmVersion
    git_sha256 = (Get-FileHash -LiteralPath $git -Algorithm SHA256).Hash.ToLowerInvariant()
    git_version = $gitVersion
    cargo_config = 'absent'
    build_environment_sha256 = Get-StringSha256 -Value (([ordered]@{
        cargo_home = $cargoHomeEvidence
        rustup_home = $rustupHome
        path = [string]$env:PATH
        cargo_target_dir = $cargoTargetMode
        cargo_net_offline = [string]$env:CARGO_NET_OFFLINE
        npm_config_offline = [string]$env:npm_config_offline
        release_build_inputs = $buildInputContract
      }) | ConvertTo-Json -Compress)
  }
  $canonical = $evidenceBody | ConvertTo-Json -Compress
  $contractSha256 = (Get-StringSha256 -Value $canonical).ToLowerInvariant()
  return [pscustomobject]@{
    Cargo = $cargo
    Rustc = $rustc
    Node = $node
    NpmCli = $npmCli
    Git = $git
    Perl = $perl
    Nasm = Resolve-CodeHangarNasm -PerlPath $perl -RepoRoot $root
    CargoHome = $cargoHome
    SourceCargoHome = $sourceCargoHome
    RustupHome = $rustupHome
    Evidence = [pscustomobject]([ordered]@{
      schema = $evidenceBody.schema
      cargo_sha256 = $evidenceBody.cargo_sha256
      cargo_version_sha256 = $evidenceBody.cargo_version_sha256
      rustc_sha256 = $evidenceBody.rustc_sha256
      rustc_version_sha256 = $evidenceBody.rustc_version_sha256
      node_sha256 = $evidenceBody.node_sha256
      node_version = $evidenceBody.node_version
      npm_cli_sha256 = $evidenceBody.npm_cli_sha256
      npm_version = $evidenceBody.npm_version
      git_sha256 = $evidenceBody.git_sha256
      git_version = $evidenceBody.git_version
      cargo_config = $evidenceBody.cargo_config
      build_environment_sha256 = $evidenceBody.build_environment_sha256
      contract_sha256 = $contractSha256
    })
  }
}

function Enter-WorktreePackagingLock {
  param([Parameter(Mandatory = $true)][string]$RepoRoot)

  Assert-FixedLocalPathChain -Path $RepoRoot -Label "The packaging worktree" -RequireExisting
  $lockDirectory = Join-Path $RepoRoot ".local"
  if (-not (Test-Path -LiteralPath $lockDirectory)) {
    [void][System.IO.Directory]::CreateDirectory($lockDirectory)
  }
  Assert-FixedLocalPathChain -Path $lockDirectory -Label "The packaging lock directory" -RequireExisting
  $lockPath = Join-Path $lockDirectory "packaging.lock"
  if (Test-Path -LiteralPath $lockPath) {
    $lockItem = Get-Item -LiteralPath $lockPath -Force
    if ($lockItem.PSIsContainer -or (($lockItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
      throw "The packaging lock must be a regular file: $lockPath"
    }
  }

  try {
    return [System.IO.FileStream]::new(
      $lockPath,
      [System.IO.FileMode]::OpenOrCreate,
      [System.IO.FileAccess]::ReadWrite,
      [System.IO.FileShare]::None
    )
  } catch [System.IO.IOException] {
    throw "Another Code Hangar packaging/preflight process already holds the worktree lock: $lockPath"
  }
}

function Assert-CodeHangarReleaseSnapshotRunPath {
  param(
    [Parameter(Mandatory = $true)][string]$RunRoot,
    [switch]$RequireExisting
  )

  $tempParent = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath()).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  $full = [System.IO.Path]::GetFullPath($RunRoot).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  if (-not ([System.IO.Path]::GetDirectoryName($full)).Equals($tempParent, [System.StringComparison]::OrdinalIgnoreCase) -or
      -not ([System.IO.Path]::GetFileName($full)).StartsWith('ch-rs-', [System.StringComparison]::Ordinal)) {
    throw "Refusing an unsafe release-source snapshot path: $full"
  }
  Assert-FixedLocalPathChain -Path $tempParent -Label 'The release-source snapshot parent' -RequireExisting
  Assert-FixedLocalPathChain -Path $full -Label 'The release-source snapshot run' -RequireExisting:$RequireExisting
  return $full
}

# Rust and OpenSSL write the folder they were compiled in into the finished
# programs, so a build under the builder's own folders carries that account's name.
# Bytes are read as Latin-1 text, so a name can also be there as UTF-8, as Windows
# wide text (a zero byte after each character), in a web address or in its short form.
function Get-CodeHangarBuilderNameForms {
  param([Parameter(Mandatory = $true)][string]$Name)

  $utf8 = [System.Text.Encoding]::Latin1.GetString([System.Text.Encoding]::UTF8.GetBytes($Name))
  $address = [System.Uri]::EscapeDataString($Name)
  $forms = @($Name, $utf8, $address)
  # The short (8.3) form: the first six letters or fewer, then ~ and a number.
  $short = ($Name -replace '[ .]', '')
  $short = $short.Substring(0, [Math]::Min(6, $short.Length))
  $plain = @($forms | Select-Object -Unique | ForEach-Object { [regex]::Escape($_) }) + "$([regex]::Escape($short))~[0-9]+"
  $wide = @(
    -join ($Name.ToCharArray() | ForEach-Object {
        $code = [int]$_
        '\x{0:x2}\x{1:x2}' -f ($code -band 0xff), ($code -shr 8)
      })
    (-join ($short.ToCharArray() | ForEach-Object {
          $code = [int]$_
          '\x{0:x2}\x{1:x2}' -f ($code -band 0xff), ($code -shr 8)
        })) + '~\x00(?:[0-9]\x00)+'
  )
  return [pscustomobject]@{ Plain = $plain -join '|'; Wide = $wide -join '|' }
}

# The names come from Windows itself: the environment variables that hold them can be missing.
function Test-CodeHangarBuilderName {
  param(
    [Parameter(Mandatory = $true)][AllowEmptyString()][string]$Text,
    [string[]]$Names = @(
      [System.Environment]::UserName,
      [System.IO.Path]::GetFileName([System.Environment]::GetFolderPath('UserProfile')),
      [System.IO.Path]::GetFileName([string]$env:USERPROFILE),
      [System.Environment]::MachineName
    )
  )

  $known = @($Names | Where-Object { -not [string]::IsNullOrWhiteSpace($_) } | Select-Object -Unique)
  if ($known.Count -eq 0) {
    throw "The builder's account name isn't known here, so the programs can't be checked for it."
  }
  $options = 'IgnoreCase, CultureInvariant, Compiled'
  foreach ($name in $known) {
    $forms = Get-CodeHangarBuilderNameForms -Name $name
    # Under Users (also in the Users_name spelling some tools use), and as a folder anywhere.
    if ([regex]::IsMatch($Text, "Users[\\/_-]+(?:$($forms.Plain))(?![a-z0-9])|[\\/](?:$($forms.Plain))(?![a-z0-9 ._-])", $options) -or
        [regex]::IsMatch($Text, "U\x00s\x00e\x00r\x00s\x00(?:[\\/_-]\x00)+(?:$($forms.Wide))(?![a-z0-9]\x00)|[\\/]\x00(?:$($forms.Wide))(?![a-z0-9 ._-]\x00)", $options)) {
      return $true
    }
  }
  return $false
}

# Any account's folder, whoever's it is: a release holds none.
function Test-CodeHangarAccountFolder {
  param([Parameter(Mandatory = $true)][AllowEmptyString()][string]$Text)

  $options = 'IgnoreCase, CultureInvariant, Compiled'
  return [regex]::IsMatch($Text, "[a-z]:[\\/]+Users[\\/]+(?!Public\b|Default\b|All Users\b)[a-z0-9]", $options) -or
    [regex]::IsMatch($Text, "[a-z]\x00:\x00(?:[\\/]\x00)+U\x00s\x00e\x00r\x00s\x00(?:[\\/]\x00)+(?!P\x00u\x00b\x00l\x00i\x00c\x00|D\x00e\x00f\x00a\x00u\x00l\x00t\x00)[a-z0-9]\x00", $options)
}

function Assert-CodeHangarNeutralReleaseTemp {
  param([string]$TempPath = [System.IO.Path]::GetTempPath())

  if (Test-CodeHangarBuilderName -Text $TempPath) {
    throw 'TEMP is inside your Windows account folder, so your account name would be compiled into the programs. Set TEMP and TMP to a folder outside it first (docs/PACKAGING.md).'
  }
}

function Assert-CodeHangarNoBuilderName {
  param(
    [Parameter(Mandatory = $true)][string[]]$Paths,
    [Parameter(Mandatory = $true)][string]$Label
  )

  foreach ($path in $Paths) {
    $text = [System.Text.Encoding]::Latin1.GetString([System.IO.File]::ReadAllBytes($path))
    if (Test-CodeHangarBuilderName -Text $text) {
      throw "$Label contains the builder's Windows account name: $([System.IO.Path]::GetFileName($path))"
    }
    if (Test-CodeHangarAccountFolder -Text $text) {
      throw "$Label contains a Windows account name (a folder under Users): $([System.IO.Path]::GetFileName($path))"
    }
  }
}

function Assert-CodeHangarProcessorEncryption {
  param(
    [Parameter(Mandatory = $true)][string[]]$Paths,
    [Parameter(Mandatory = $true)][string]$Label
  )

  # A program built without the assembler works the same, only two to three times slower, so
  # nothing else would notice. This is OpenSSL's own name for that code, kept in the program.
  foreach ($path in $Paths) {
    $text = [System.Text.Encoding]::Latin1.GetString([System.IO.File]::ReadAllBytes($path))
    if (-not $text.Contains('AES for Intel AES-NI', [System.StringComparison]::Ordinal)) {
      throw "$Label was built without the processor's AES instructions: $([System.IO.Path]::GetFileName($path))"
    }
  }
}

function Get-CodeHangarReleaseSourceEntries {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $rootFull = [System.IO.Path]::GetFullPath($Root).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  $entries = [System.Collections.Generic.List[object]]::new()
  foreach ($file in @(Get-CanonicalReleaseTreeFiles -Root $rootFull -Label $Label)) {
    $relative = [System.IO.Path]::GetRelativePath($rootFull, $file.FullName).Replace('\', '/')
    $evidence = Get-StableReleaseArtifactEvidence `
      -Path $file.FullName `
      -Label "$Label file $relative" `
      -AllowEmpty
    $entries.Add([pscustomobject]@{
        RelativePath = $relative
        Path = $evidence.Path
        Length = [long]$evidence.Length
        Sha256 = [string]$evidence.Sha256
      })
  }
  return @($entries)
}

function Get-CodeHangarReleaseCommitBlobInventory {
  param(
    [Parameter(Mandatory = $true)][string]$SourceRepoRoot,
    [Parameter(Mandatory = $true)][string]$SourceCommit,
    [Parameter(Mandatory = $true)][string]$GitExecutable,
    [string]$Label = 'The exact release commit'
  )

  if ($SourceCommit -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$') {
    throw "$Label requires one exact lowercase commit object ID."
  }
  $formatResult = Invoke-CodeHangarGit `
    -RepoRoot $SourceRepoRoot `
    -GitExecutable $GitExecutable `
    -Arguments @('rev-parse', '--show-object-format') `
    -TimeoutMilliseconds 30000 `
    -MaximumStdoutBytes 1024 `
    -MaximumStderrBytes 65536
  $objectFormat = $formatResult.Stdout.Trim()
  if ($formatResult.ExitCode -ne 0 -or
      -not [string]::IsNullOrWhiteSpace($formatResult.Stderr) -or
      $objectFormat -notin @('sha1', 'sha256')) {
    throw "$Label Git object format could not be determined exactly."
  }
  $objectIdLength = if ($objectFormat -ceq 'sha1') { 40 } else { 64 }
  if ($SourceCommit.Length -ne $objectIdLength) {
    throw "$Label commit object ID does not match its repository object format."
  }

  $treeResult = Invoke-CodeHangarGit `
    -RepoRoot $SourceRepoRoot `
    -GitExecutable $GitExecutable `
    -Arguments @('ls-tree', '-r', '-z', '--full-tree', '-l', $SourceCommit) `
    -TimeoutMilliseconds 120000 `
    -MaximumStdoutBytes 67108864 `
    -MaximumStderrBytes 1048576
  if ($treeResult.ExitCode -ne 0 -or -not [string]::IsNullOrWhiteSpace($treeResult.Stderr)) {
    throw "$Label blob inventory query failed."
  }

  $byPath = [System.Collections.Generic.Dictionary[string,object]]::new([System.StringComparer]::Ordinal)
  foreach ($record in @($treeResult.Stdout.Split([char]0, [System.StringSplitOptions]::RemoveEmptyEntries))) {
    if ($record -cnotmatch '^(?<mode>[0-9]{6}) (?<type>[a-z]+) (?<oid>[0-9a-f]+) +(?<size>[0-9]+)\t(?<path>.*)$') {
      throw "$Label returned a malformed commit tree record."
    }
    $mode = [string]$Matches.mode
    $type = [string]$Matches.type
    $oid = [string]$Matches.oid
    $sizeText = [string]$Matches.size
    $relative = [string]$Matches.path
    [long]$length = 0
    $segments = @($relative.Split('/'))
    if ($type -cne 'blob' -or $mode -notin @('100644', '100755') -or
        $oid.Length -ne $objectIdLength -or $oid -cnotmatch '^[0-9a-f]+$' -or
        -not [long]::TryParse(
          $sizeText,
          [System.Globalization.NumberStyles]::None,
          [System.Globalization.CultureInfo]::InvariantCulture,
          [ref]$length
        ) -or $length -lt 0) {
      throw "$Label contains an unsupported Git entry, object ID or size."
    }
    if ([string]::IsNullOrWhiteSpace($relative) -or $relative.Length -gt 32767 -or
        [System.IO.Path]::IsPathRooted($relative) -or $relative.Contains('\') -or
        $relative.Contains(':') -or $relative -match '[\x00-\x1f\x7f]' -or
        @($segments | Where-Object { $_ -in @('', '.', '..') }).Count -ne 0 -or
        $byPath.ContainsKey($relative)) {
      throw "$Label contains an unsafe or duplicate commit path: '$relative'"
    }
    $byPath.Add($relative, [pscustomobject]([ordered]@{
          path = $relative
          mode = $mode
          oid = $oid
          bytes = $length
        }))
    if ($byPath.Count -gt 1000000) {
      throw "$Label exceeds the one-million-file commit inventory limit."
    }
  }
  if ($byPath.Count -le 0) { throw "$Label blob inventory is empty." }

  [string[]]$paths = @($byPath.Keys)
  [System.Array]::Sort($paths, [System.StringComparer]::Ordinal)
  $ordered = [System.Collections.Generic.List[object]]::new()
  foreach ($path in $paths) { $ordered.Add($byPath[$path]) }
  $canonical = @($ordered) | ConvertTo-Json -Depth 4 -Compress
  return [pscustomobject]@{
    Schema = 'codehangar/release-commit-blob-inventory/1'
    ObjectFormat = $objectFormat
    Count = [long]$ordered.Count
    Sha256 = (Get-StringSha256 -Value $canonical).ToLowerInvariant()
    Entries = @($ordered)
  }
}

function Get-CodeHangarMaterializedGitBlobEvidence {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][ValidateSet('sha1', 'sha256')][string]$ObjectFormat,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $fullPath = Assert-RegularReleaseFile -Path $Path -Label $Label -AllowEmpty
  $stream = $null
  $sha256 = $null
  $objectHash = $null
  try {
    $stream = [System.IO.FileStream]::new(
      $fullPath,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    $length = [long]$stream.Length
    $sha256 = [System.Security.Cryptography.IncrementalHash]::CreateHash(
      [System.Security.Cryptography.HashAlgorithmName]::SHA256
    )
    $objectAlgorithm = if ($ObjectFormat -ceq 'sha1') {
      [System.Security.Cryptography.HashAlgorithmName]::SHA1
    } else {
      [System.Security.Cryptography.HashAlgorithmName]::SHA256
    }
    $objectHash = [System.Security.Cryptography.IncrementalHash]::CreateHash($objectAlgorithm)
    $header = [System.Text.Encoding]::ASCII.GetBytes("blob $length" + [char]0)
    $objectHash.AppendData($header)
    $buffer = [byte[]]::new(1048576)
    [long]$observed = 0
    while (($read = $stream.Read($buffer, 0, $buffer.Length)) -gt 0) {
      $sha256.AppendData($buffer, 0, $read)
      $objectHash.AppendData($buffer, 0, $read)
      $observed += $read
    }
    if ($observed -ne $length -or [long]$stream.Length -ne $length) {
      throw "$Label changed while its Git blob identity was computed."
    }
    return [pscustomobject]@{
      Path = $fullPath
      Length = $length
      Sha256 = [System.Convert]::ToHexString($sha256.GetHashAndReset()).ToLowerInvariant()
      Oid = [System.Convert]::ToHexString($objectHash.GetHashAndReset()).ToLowerInvariant()
    }
  } finally {
    if ($null -ne $objectHash) { $objectHash.Dispose() }
    if ($null -ne $sha256) { $sha256.Dispose() }
    if ($null -ne $stream) { $stream.Dispose() }
  }
}

function Assert-CodeHangarReleaseSourceMatchesCommitInventory {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][object[]]$SourceEntries,
    [Parameter(Mandatory = $true)]$CommitInventory,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $root = [System.IO.Path]::GetFullPath($RepoRoot).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  $inventoryEntries = @($CommitInventory.Entries)
  if ([string]$CommitInventory.Schema -cne 'codehangar/release-commit-blob-inventory/1' -or
      [string]$CommitInventory.ObjectFormat -notin @('sha1', 'sha256') -or
      [string]$CommitInventory.Sha256 -cnotmatch '^[0-9a-f]{64}$' -or
      [long]$CommitInventory.Count -le 0 -or
      $inventoryEntries.Count -ne [long]$CommitInventory.Count -or
      @($SourceEntries).Count -ne [long]$CommitInventory.Count) {
    throw "$Label membership differs from the exact commit blob inventory."
  }
  $objectIdLength = if ([string]$CommitInventory.ObjectFormat -ceq 'sha1') { 40 } else { 64 }
  $blobs = [System.Collections.Generic.Dictionary[string,object]]::new([System.StringComparer]::Ordinal)
  $canonicalRecords = [System.Collections.Generic.Dictionary[string,object]]::new([System.StringComparer]::Ordinal)
  foreach ($blob in $inventoryEntries) {
    $blobPath = [string]$blob.path
    if ([string]::IsNullOrWhiteSpace($blobPath) -or
        [string]$blob.mode -notin @('100644', '100755') -or
        [string]$blob.oid -cnotmatch "^[0-9a-f]{$objectIdLength}$" -or
        [long]$blob.bytes -lt 0 -or $blobs.ContainsKey($blobPath)) {
      throw "$Label contains an invalid or duplicate commit inventory member."
    }
    $blobs.Add($blobPath, $blob)
    $canonicalRecords.Add($blobPath, [pscustomobject]([ordered]@{
          path = $blobPath
          mode = [string]$blob.mode
          oid = [string]$blob.oid
          bytes = [long]$blob.bytes
        }))
  }
  [string[]]$canonicalPaths = @($canonicalRecords.Keys)
  [System.Array]::Sort($canonicalPaths, [System.StringComparer]::Ordinal)
  $canonicalList = [System.Collections.Generic.List[object]]::new()
  foreach ($canonicalPath in $canonicalPaths) { $canonicalList.Add($canonicalRecords[$canonicalPath]) }
  $canonicalHash = Get-StringSha256 -Value (@($canonicalList) | ConvertTo-Json -Depth 4 -Compress)
  if ($canonicalHash -cne [string]$CommitInventory.Sha256) {
    throw "$Label commit blob inventory contract hash changed."
  }
  $seen = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
  foreach ($entry in @($SourceEntries)) {
    $relative = [string]$entry.RelativePath
    if (-not $blobs.ContainsKey($relative) -or -not $seen.Add($relative)) {
      throw "$Label contains an extra, omitted or duplicate path: '$relative'"
    }
    $expectedPath = [System.IO.Path]::GetFullPath((Join-Path $root $relative.Replace('/', '\')))
    if (-not (Test-CodeHangarPathInside -Parent $root -Child $expectedPath) -or
        -not $expectedPath.Equals(
          [System.IO.Path]::GetFullPath([string]$entry.Path),
          [System.StringComparison]::OrdinalIgnoreCase
        )) {
      throw "$Label contains an escaping or misbound materialized path: '$relative'"
    }
    $blob = $blobs[$relative]
    $actual = Get-CodeHangarMaterializedGitBlobEvidence `
      -Path $expectedPath `
      -ObjectFormat ([string]$CommitInventory.ObjectFormat) `
      -Label "$Label file $relative"
    if ([long]$actual.Length -ne [long]$entry.Length -or
        [long]$actual.Length -ne [long]$blob.bytes -or
        [string]$actual.Sha256 -cne [string]$entry.Sha256 -or
        [string]$actual.Oid -cne [string]$blob.oid) {
      throw "$Label materialized bytes do not match the exact commit blob: '$relative'"
    }
  }
  if ($seen.Count -ne $blobs.Count) {
    throw "$Label omits one or more exact commit blobs."
  }
  return $true
}

function Expand-CodeHangarReleaseSourceArchiveFromLockedStream {
  param(
    [Parameter(Mandatory = $true)][System.IO.FileStream]$ArchiveStream,
    [Parameter(Mandatory = $true)][string]$DestinationRoot
  )

  if (-not $ArchiveStream.CanRead -or -not $ArchiveStream.CanSeek) {
    throw 'The exact-commit release source archive stream must remain readable and seekable.'
  }
  $root = [System.IO.Path]::GetFullPath($DestinationRoot).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  Assert-FixedLocalPathChain -Path $root -Label 'The isolated release source directory' -RequireExisting
  $rootItem = Get-Item -LiteralPath $root -Force
  if (-not $rootItem.PSIsContainer -or
      (($rootItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) -or
      @(Get-ChildItem -LiteralPath $root -Force -ErrorAction Stop).Count -ne 0) {
    throw 'The isolated release source directory must be a new, empty, non-reparse directory.'
  }

  $archiveLength = [long]$ArchiveStream.Length
  $archiveSha256 = (Get-LockedStreamSha256 -Stream $ArchiveStream).ToLowerInvariant()
  $zip = $null
  try {
    $zip = [System.IO.Compression.ZipArchive]::new(
      $ArchiveStream,
      [System.IO.Compression.ZipArchiveMode]::Read,
      $true
    )
    $seen = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    $plans = [System.Collections.Generic.List[object]]::new()
    foreach ($entry in $zip.Entries) {
      $name = [string]$entry.FullName
      $isDirectory = $name.EndsWith('/', [System.StringComparison]::Ordinal)
      $trimmed = $name.TrimEnd('/')
      if ([string]::IsNullOrWhiteSpace($trimmed) -or
          $trimmed.Contains('\') -or
          $trimmed.Contains(':') -or
          $trimmed -match '[\x00-\x1f\x7f]' -or
          [System.IO.Path]::IsPathRooted($trimmed)) {
        throw "The exact-commit archive contains an unsafe path: $name"
      }
      $destination = [System.IO.Path]::GetFullPath((Join-Path $root $trimmed.Replace('/', '\')))
      if (-not $destination.StartsWith(($root + [System.IO.Path]::DirectorySeparatorChar), [System.StringComparison]::OrdinalIgnoreCase) -or
          -not $seen.Add($destination)) {
        throw "The exact-commit archive contains an escaping or colliding path: $name"
      }
      $kind = (([uint32]$entry.ExternalAttributes -shr 16) -band 0xF000)
      $allowedKinds = if ($isDirectory) { @(0, 0x4000) } else { @(0, 0x8000) }
      if ($kind -notin $allowedKinds) {
        throw "The exact-commit archive contains an unsupported non-regular entry: $name"
      }
      if ($isDirectory -and $entry.Length -ne 0) {
        throw "The exact-commit archive contains an invalid directory entry: $name"
      }
      $plans.Add([pscustomobject]@{
          Entry = $entry
          Destination = $destination
          IsDirectory = $isDirectory
        })
    }
    if ($plans.Count -eq 0) { throw 'The exact-commit archive contains no entries.' }

    # Validation and extraction deliberately share this one path-bound stream.
    # FileShare.Read denies replacement, deletion and writes while these exact
    # bytes are consumed, so no path reopen can select a different archive.
    foreach ($plan in $plans) {
      if ($plan.IsDirectory) {
        [void][System.IO.Directory]::CreateDirectory([string]$plan.Destination)
        continue
      }
      $parent = [System.IO.Path]::GetDirectoryName([string]$plan.Destination)
      if (-not (Test-Path -LiteralPath $parent -PathType Container)) {
        [void][System.IO.Directory]::CreateDirectory($parent)
      }
      $input = $null
      $output = $null
      try {
        $input = $plan.Entry.Open()
        $output = [System.IO.FileStream]::new(
          [string]$plan.Destination,
          [System.IO.FileMode]::CreateNew,
          [System.IO.FileAccess]::Write,
          [System.IO.FileShare]::None
        )
        $input.CopyTo($output, 1048576)
        $output.Flush($true)
        if ([long]$output.Length -ne [long]$plan.Entry.Length) {
          throw "The exact-commit archive entry changed length while it was extracted: $($plan.Entry.FullName)"
        }
      } finally {
        if ($null -ne $output) { $output.Dispose() }
        if ($null -ne $input) { $input.Dispose() }
      }
      [System.IO.File]::SetLastWriteTimeUtc([string]$plan.Destination, $plan.Entry.LastWriteTime.UtcDateTime)
    }
  } finally {
    if ($null -ne $zip) { $zip.Dispose() }
    $ArchiveStream.Position = 0
  }
  if ([long]$ArchiveStream.Length -ne $archiveLength -or
      (Get-LockedStreamSha256 -Stream $ArchiveStream).ToLowerInvariant() -cne $archiveSha256) {
    throw 'The exact-commit release source archive changed while its locked bytes were extracted.'
  }
  return [pscustomobject]@{
    Length = $archiveLength
    Sha256 = $archiveSha256
    EntryCount = [long]$plans.Count
  }
}

function Open-CodeHangarReleaseSourceArchiveStream {
  param(
    [Parameter(Mandatory = $true)][string]$SourceRepoRoot,
    [Parameter(Mandatory = $true)][string]$SourceCommit,
    [Parameter(Mandatory = $true)][string]$GitExecutable,
    [Parameter(Mandatory = $true)][string]$ArchivePath
  )

  $context = Get-CodeHangarGitContext -RepoRoot $SourceRepoRoot -GitExecutable $GitExecutable
  $gitMarker = Assert-CodeHangarPlainExistingPath `
    -Path (Join-Path $context.RepoRoot '.git') `
    -Label 'The release worktree Git metadata marker'
  $archiveFull = [System.IO.Path]::GetFullPath($ArchivePath)
  Assert-FixedLocalPathChain -Path ([System.IO.Path]::GetDirectoryName($archiveFull)) -Label 'The release-source archive directory' -RequireExisting
  if (Test-Path -LiteralPath $archiveFull) {
    throw 'The release-source archive output already exists.'
  }

  $archiveStream = $null
  $process = $null
  $stderrMemory = $null
  $stdoutTask = $null
  $stderrTask = $null
  $job = [IntPtr]::Zero
  $started = $false
  try {
    # Git writes binary ZIP bytes to stdout. This process owns the only writable
    # handle to the new archive and keeps it open with FileShare.Read until the
    # same handle has been validated and extracted by the caller.
    $archiveStream = [System.IO.FileStream]::new(
      $archiveFull,
      [System.IO.FileMode]::CreateNew,
      [System.IO.FileAccess]::ReadWrite,
      [System.IO.FileShare]::Read
    )
    $start = [System.Diagnostics.ProcessStartInfo]::new()
    $start.FileName = [string]$context.GitExecutable
    $start.WorkingDirectory = [string]$context.RepoRoot
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    foreach ($argument in @(
        '--no-pager',
        '--no-replace-objects',
        "--git-dir=$gitMarker",
        "--work-tree=$($context.RepoRoot)",
        '-c', 'core.fsmonitor=false',
        '-c', 'core.untrackedCache=false',
        '-c', 'submodule.recurse=false',
        'archive', '--format=zip', $SourceCommit
      )) {
      [void]$start.ArgumentList.Add([string]$argument)
    }
    $start.Environment.Clear()
    foreach ($pair in (Get-CodeHangarSanitizedChildEnvironment `
        -TrustedPathDirectories @([System.IO.Path]::GetDirectoryName([string]$context.GitExecutable))).GetEnumerator()) {
      $start.Environment[[string]$pair.Key] = [string]$pair.Value
    }

    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $start
    Initialize-CodeHangarBoundedMemoryStreamType
    $stderrMemory = [CodeHangarPackagingBoundedMemoryStream]::new(65536)
    if ($IsWindows) {
      Initialize-CodeHangarPackagingJobType
      $job = [CodeHangarPackagingJob]::CreateKillOnClose()
    }
    if (-not $process.Start()) { throw 'Git archive could not be started.' }
    $started = $true
    if ($IsWindows) {
      try { [CodeHangarPackagingJob]::Assign($job, $process.Handle) }
      catch {
        try { $process.Kill($true) } catch { }
        throw
      }
    }
    $stdoutTask = $process.StandardOutput.BaseStream.CopyToAsync($archiveStream, 1048576)
    $stderrTask = $process.StandardError.BaseStream.CopyToAsync($stderrMemory)
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    while ($true) {
      if ($stdoutTask.IsFaulted -or $stdoutTask.IsCanceled -or
          $stderrTask.IsFaulted -or $stderrTask.IsCanceled) {
        try { $process.Kill($true) } catch { }
        throw 'Git archive exceeded its bounded output/error custody allowance.'
      }
      if ($archiveStream.Length -gt 1GB) {
        try { $process.Kill($true) } catch { }
        throw 'Git archive exceeded the one-gigabyte release-source limit.'
      }
      $processExited = $process.WaitForExit(50)
      if ($processExited -and $stdoutTask.IsCompleted -and $stderrTask.IsCompleted) { break }
      if ($clock.ElapsedMilliseconds -ge 120000) {
        try { $process.Kill($true) } catch { }
        throw 'Git archive exceeded its two-minute process-tree deadline.'
      }
    }
    [void]$stdoutTask.GetAwaiter().GetResult()
    [void]$stderrTask.GetAwaiter().GetResult()
    $stderr = [System.Text.UTF8Encoding]::new($false, $true).GetString($stderrMemory.ToArray())
    if ($process.ExitCode -ne 0) {
      throw "Could not materialize the exact release commit into an isolated snapshot: $($stderr.Trim())"
    }
    $archiveStream.Flush($true)
    if ($archiveStream.Length -le 0) {
      throw 'Git archive returned an empty exact-commit release source archive.'
    }
    $archiveStream.Position = 0
    $result = $archiveStream
    $archiveStream = $null
    return $result
  } finally {
    if ($job -ne [IntPtr]::Zero) { [CodeHangarPackagingJob]::Close($job) }
    if ($started) {
      try { if (-not $process.HasExited) { $process.Kill($true) } } catch { }
      try { $process.StandardOutput.Dispose() } catch { }
      try { $process.StandardError.Dispose() } catch { }
      try { [void]$process.WaitForExit(1000) } catch { }
    }
    if ($null -ne $stderrMemory) { $stderrMemory.Dispose() }
    if ($null -ne $process) { $process.Dispose() }
    if ($null -ne $archiveStream) { $archiveStream.Dispose() }
  }
}

function Assert-CodeHangarReleaseSourceSnapshotState {
  param(
    [Parameter(Mandatory = $true)]$Snapshot,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$SkipDependencyRehash
  )

  $root = [System.IO.Path]::GetFullPath([string]$Snapshot.RepoRoot).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  Assert-FixedLocalPathChain -Path $root -Label $Label -RequireExisting
  if ($null -ne $Snapshot.DependencyCustody -and -not $SkipDependencyRehash) {
    [void](Assert-CodeHangarReleaseDependencyTreeCustodyState `
      -Custody $Snapshot.DependencyCustody `
      -Label "$Label dependency tree")
  }
  if ($null -ne $Snapshot.NpmConfigCustody) {
    [void](Assert-CodeHangarExactFileCustodyState `
      -Custody $Snapshot.NpmConfigCustody `
      -Label "$Label npm configuration")
  }
  if ($Snapshot.PSObject.Properties.Name -contains 'CommitBlobInventory') {
    if ($null -eq $Snapshot.CommitBlobInventory -or
        [string]$Snapshot.CommitBlobInventorySha256 -cne [string]$Snapshot.CommitBlobInventory.Sha256 -or
        [string]$Snapshot.GitObjectFormat -cne [string]$Snapshot.CommitBlobInventory.ObjectFormat) {
      throw "$Label lost its exact commit blob-inventory binding."
    }
    [void](Assert-CodeHangarReleaseSourceMatchesCommitInventory `
        -RepoRoot $root `
        -SourceEntries @($Snapshot.SourceEntries) `
        -CommitInventory $Snapshot.CommitBlobInventory `
        -Label $Label)
  }
  $expected = [System.Collections.Generic.Dictionary[string,object]]::new([System.StringComparer]::Ordinal)
  # A detached worktree adds one Git-owned marker outside the committed blob set.
  # Keep it independently bound; it is never a generated-output allowance.
  if ($Snapshot.PSObject.Properties.Name -contains 'GitMarkerCustody') {
    if ($null -eq $Snapshot.GitMarkerCustody) { throw "$Label lost its Git marker custody." }
    [void](Assert-CodeHangarExactFileCustodyState -Custody $Snapshot.GitMarkerCustody -Label "$Label Git marker")
    $markers = @($Snapshot.GitMarkerCustody.Entries)
    if ($markers.Count -ne 1 -or [string]$markers[0].Name -cne 'git_marker' -or
        -not [string]::Equals([IO.Path]::GetFullPath([string]$markers[0].Path),
          (Join-Path $root '.git'), [StringComparison]::OrdinalIgnoreCase)) {
      throw "$Label Git marker custody does not name its exact worktree marker."
    }
    $expected.Add('.git', $markers[0])
  }
  foreach ($entry in @($Snapshot.SourceEntries)) {
    $expected.Add([string]$entry.RelativePath, $entry)
    $actual = Get-StableReleaseArtifactEvidence `
      -Path ([string]$entry.Path) `
      -Label "$Label file $($entry.RelativePath)" `
      -AllowEmpty
    if ([long]$actual.Length -ne [long]$entry.Length -or [string]$actual.Sha256 -cne [string]$entry.Sha256) {
      throw "$Label committed source file changed: $($entry.RelativePath)"
    }
  }

  foreach ($item in @(Get-ChildItem -LiteralPath $root -Recurse -Force -ErrorAction Stop)) {
    if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw "$Label contains a reparse point: $($item.FullName)"
    }
    if ($item.PSIsContainer) { continue }
    $relative = [System.IO.Path]::GetRelativePath($root, $item.FullName).Replace('\', '/')
    if ($expected.ContainsKey($relative)) { continue }
    $isDependency = $relative.StartsWith('node_modules/', [System.StringComparison]::Ordinal) -or
      $relative.StartsWith('apps/desktop/node_modules/', [System.StringComparison]::Ordinal)
    if ($isDependency -and $null -ne $Snapshot.DependencyPaths) {
      if ($Snapshot.DependencyPaths.Contains($relative)) { continue }
      throw "$Label contains an unbound dependency file: $relative"
    }
    $allowed = $false
    foreach ($prefix in @($Snapshot.AllowedGeneratedPrefixes)) {
      if ($relative.StartsWith([string]$prefix, [System.StringComparison]::Ordinal)) {
        $allowed = $true
        break
      }
    }
    if (-not $allowed) {
      throw "$Label contains an unbound file outside the generated-output areas: $relative"
    }
  }
  return $true
}

function New-CodeHangarReleaseSourceSnapshot {
  param(
    [Parameter(Mandatory = $true)][string]$SourceRepoRoot,
    [Parameter(Mandatory = $true)][string]$SourceCommit,
    [Parameter(Mandatory = $true)][string]$GitExecutable
  )

  if ($SourceCommit -cnotmatch '^[0-9a-f]{40}([0-9a-f]{24})?$') {
    throw 'The release-source snapshot requires one exact lowercase Git commit.'
  }
  $sourceRoot = [System.IO.Path]::GetFullPath($SourceRepoRoot).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  Assert-FixedLocalPathChain -Path $sourceRoot -Label 'The clean release source worktree' -RequireExisting
  $tempParent = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath()).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  Assert-FixedLocalPathChain -Path $tempParent -Label 'The release-source snapshot parent' -RequireExisting
  # Short name: the vendored OpenSSL build tree needs ~147 characters below the source root and its
  # Perl Configure cannot see files past MAX_PATH, even when this runs under a nested private TEMP.
  $runRoot = Join-Path $tempParent "ch-rs-$([guid]::NewGuid().ToString('N'))"
  [void][System.IO.Directory]::CreateDirectory($runRoot)
  $runRoot = Assert-CodeHangarReleaseSnapshotRunPath -RunRoot $runRoot -RequireExisting
  $repoRoot = Join-Path $runRoot 'source'
  $archivePath = Join-Path $runRoot 'source.zip'
  $sourceLocks = $null
  $archiveStream = $null
  $commitInventory = $null
  try {
    # `git archive` is a transport only: committed export-ignore/export-subst
    # attributes are allowed to affect that transport. Bind the expected set
    # independently from the raw tree before accepting any extracted bytes.
    $commitInventory = Get-CodeHangarReleaseCommitBlobInventory `
      -SourceRepoRoot $sourceRoot `
      -SourceCommit $SourceCommit `
      -GitExecutable $GitExecutable `
      -Label 'The exact release commit'
    $archiveStream = Open-CodeHangarReleaseSourceArchiveStream `
      -SourceRepoRoot $sourceRoot `
      -SourceCommit $SourceCommit `
      -GitExecutable $GitExecutable `
      -ArchivePath $archivePath
    [void][System.IO.Directory]::CreateDirectory($repoRoot)
    Assert-FixedLocalPathChain -Path $repoRoot -Label 'The isolated release source directory' -RequireExisting

    try {
      [void](Expand-CodeHangarReleaseSourceArchiveFromLockedStream `
        -ArchiveStream $archiveStream `
        -DestinationRoot $repoRoot)
    } finally {
      $archiveStream.Dispose()
      $archiveStream = $null
    }
    Remove-Item -LiteralPath $archivePath -Force -ErrorAction Stop

    $schema = 'codehangar/release-source-snapshot/1'
    $tree = Get-CanonicalReleaseTreeEvidence `
      -Root $repoRoot `
      -Schema $schema `
      -Label 'The exact-commit release source snapshot' `
      -AllowEmpty
    $entries = @(Get-CodeHangarReleaseSourceEntries -Root $repoRoot -Label 'The exact-commit release source snapshot')
    if ($entries.Count -ne $tree.Count) {
      throw 'The exact-commit release source changed while its custody locks were being prepared.'
    }
    [void](Assert-CodeHangarReleaseSourceMatchesCommitInventory `
        -RepoRoot $repoRoot `
        -SourceEntries $entries `
        -CommitInventory $commitInventory `
        -Label 'The exact-commit release source snapshot')
    $sourceLocks = Open-CanonicalReleaseTreeReadLocks `
      -Root $repoRoot `
      -Schema $schema `
      -Label 'The exact-commit release source snapshot' `
      -ExpectedCount $tree.Count `
      -ExpectedSha256 $tree.Sha256 `
      -AllowEmpty
    # Recompute the Git object IDs after every source path is locked. This
    # closes the verification-to-custody interval before the snapshot is
    # returned to dependency materialisation or a build.
    [void](Assert-CodeHangarReleaseSourceMatchesCommitInventory `
        -RepoRoot $repoRoot `
        -SourceEntries $entries `
        -CommitInventory $commitInventory `
        -Label 'The locked exact-commit release source snapshot')
    $result = [pscustomobject]@{
      RunRoot = $runRoot
      RepoRoot = $repoRoot
      SourceCommit = $SourceCommit
      SourceTree = $tree
      SourceEntries = $entries
      SourceLocks = $sourceLocks.Locks
      CommitBlobInventory = $commitInventory
      CommitBlobInventorySha256 = [string]$commitInventory.Sha256
      GitObjectFormat = [string]$commitInventory.ObjectFormat
      DependencyCustody = $null
      DependencyLocks = $null
      DependencyTree = $null
      DependencyPaths = $null
      NpmConfigCustody = $null
      NpmUserConfig = $null
      NpmGlobalConfig = $null
      AllowedGeneratedPrefixes = @(
        '.local/packaging-generated/',
        # The packaging run's own worktree lock (Enter-WorktreePackagingLock): empty, exact name.
        '.local/packaging.lock',
        # The measuring local CI's own performance baseline (local-ci.ps1 -Measure).
        '.local/perf-baseline.json',
        'apps/desktop/dist/',
        'apps/desktop/node_modules/',
        'apps/desktop/src-tauri/binaries/',
        # Tauri's generated capability schemas (tauri build writes them).
        'apps/desktop/src-tauri/gen/',
        'node_modules/',
        'target/'
      )
    }
    $sourceLocks = $null
    [void](Assert-CodeHangarReleaseSourceSnapshotState -Snapshot $result -Label 'The newly isolated release source snapshot')
    return $result
  } catch {
    if ($null -ne $archiveStream) { $archiveStream.Dispose() }
    if ($null -ne $sourceLocks) { Close-ReleaseArtifactLocks -Locks $sourceLocks.Locks }
    if (Test-Path -LiteralPath $runRoot -PathType Container) {
      $safeRunRoot = Assert-CodeHangarReleaseSnapshotRunPath -RunRoot $runRoot -RequireExisting
      Remove-Item -LiteralPath $safeRunRoot -Recurse -Force -ErrorAction Stop
    }
    throw
  }
}

function Open-CodeHangarReleaseDependencyTreeLocks {
  param([Parameter(Mandatory = $true)]$Snapshot)

  $repoRoot = [System.IO.Path]::GetFullPath([string]$Snapshot.RepoRoot).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  $relativeRoots = [System.Collections.Generic.List[string]]::new()
  $relativeRoots.Add('node_modules')
  if (Test-Path -LiteralPath (Join-Path $repoRoot 'apps\desktop\node_modules') -PathType Container) {
    $relativeRoots.Add('apps/desktop/node_modules')
  }

  $locks = [System.Collections.Generic.List[System.IDisposable]]::new()
  $watchers = [System.Collections.Generic.List[System.IO.FileSystemWatcher]]::new()
  $sourceIdentifiers = [System.Collections.Generic.List[string]]::new()
  $roots = [System.Collections.Generic.List[object]]::new()
  $entries = [System.Collections.Generic.List[object]]::new()
  $paths = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
  $lines = [System.Collections.Generic.List[string]]::new()
  try {
    foreach ($relativeRoot in $relativeRoots) {
      $dependencyRoot = [System.IO.Path]::GetFullPath((Join-Path $repoRoot $relativeRoot.Replace('/', '\')))
      Assert-FixedLocalPathChain -Path $dependencyRoot -Label "The isolated dependency root $relativeRoot" -RequireExisting
      $rootItem = Get-Item -LiteralPath $dependencyRoot -Force
      if (-not $rootItem.PSIsContainer -or
          (($rootItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
        throw "The isolated dependency root is not a real directory: $relativeRoot"
      }
      $watcher = [System.IO.FileSystemWatcher]::new($dependencyRoot)
      $watcher.IncludeSubdirectories = $true
      $watcher.InternalBufferSize = 65536
      $watcher.NotifyFilter = [System.IO.NotifyFilters]::FileName -bor
        [System.IO.NotifyFilters]::DirectoryName -bor
        [System.IO.NotifyFilters]::LastWrite -bor
        [System.IO.NotifyFilters]::Size -bor
        [System.IO.NotifyFilters]::Attributes -bor
        [System.IO.NotifyFilters]::Security
      $watchers.Add($watcher)
      foreach ($eventName in @('Created', 'Changed', 'Deleted', 'Renamed', 'Error')) {
        $sourceIdentifier = "CodeHangarDependencyInput-$([guid]::NewGuid().ToString('N'))"
        [void](Register-ObjectEvent -InputObject $watcher -EventName $eventName -SourceIdentifier $sourceIdentifier)
        $sourceIdentifiers.Add($sourceIdentifier)
      }
      $watcher.EnableRaisingEvents = $true
      $roots.Add([pscustomobject]@{ RelativeRoot = $relativeRoot; Root = $dependencyRoot })
      $items = @(Get-ChildItem -LiteralPath $dependencyRoot -Recurse -Force -ErrorAction Stop)
      foreach ($item in $items) {
        if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
          throw "The isolated dependency tree contains a reparse point: $($item.FullName)"
        }
      }
      foreach ($file in @($items | Where-Object { -not $_.PSIsContainer } | Sort-Object -Property FullName)) {
        $relative = [System.IO.Path]::GetRelativePath($repoRoot, $file.FullName).Replace('\', '/')
        if ([string]::IsNullOrWhiteSpace($relative) -or $relative -match '[=\r\n:]' -or
            $relative.StartsWith('../', [System.StringComparison]::Ordinal) -or
            $relative.Equals('..', [System.StringComparison]::Ordinal) -or
            -not $paths.Add($relative)) {
          throw "The isolated dependency tree contains an unsafe or duplicate path: $relative"
        }
        $stream = $null
        try {
          $stream = [System.IO.FileStream]::new(
            [System.IO.Path]::GetFullPath($file.FullName),
            [System.IO.FileMode]::Open,
            [System.IO.FileAccess]::Read,
            [System.IO.FileShare]::Read
          )
          $lockedItem = Get-Item -LiteralPath $file.FullName -Force
          if ($lockedItem.PSIsContainer -or
              (($lockedItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) -or
              [long]$lockedItem.Length -ne [long]$stream.Length) {
            throw "The isolated dependency file changed while its custody lock was opened: $relative"
          }
          if ($IsWindows -and @(
              Get-CodeHangarReleasePathStreams `
                -Path $file.FullName `
                -Label "The isolated dependency file $relative" |
                Where-Object { $_.Stream -cne ':$DATA' }
            ).Count -ne 0) {
            throw "The isolated dependency file has an alternate data stream: $relative"
          }
          $length = [long]$stream.Length
          $sha256 = (Get-LockedStreamSha256 -Stream $stream).ToLowerInvariant()
          if ([long]$stream.Length -ne $length) {
            throw "The isolated dependency file changed while it was hashed: $relative"
          }
          $lines.Add("$relative=${length}:$sha256")
          $entries.Add([pscustomobject]@{
              RelativePath = $relative
              Path = [System.IO.Path]::GetFullPath($file.FullName)
              Length = $length
              Sha256 = $sha256
              Stream = $stream
            })
          $locks.Add($stream)
          $stream = $null
        } finally {
          if ($null -ne $stream) { $stream.Dispose() }
        }
      }
    }
    if ($paths.Count -eq 0) { throw 'The isolated dependency tree contains no files.' }

    $observed = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    foreach ($relativeRoot in $relativeRoots) {
      $dependencyRoot = Join-Path $repoRoot $relativeRoot.Replace('/', '\')
      foreach ($item in @(Get-ChildItem -LiteralPath $dependencyRoot -Recurse -Force -ErrorAction Stop)) {
        if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
          throw "The isolated dependency tree acquired a reparse point: $($item.FullName)"
        }
        if (-not $item.PSIsContainer) {
          $relative = [System.IO.Path]::GetRelativePath($repoRoot, $item.FullName).Replace('\', '/')
          if (-not $observed.Add($relative)) {
            throw "The isolated dependency tree acquired a duplicate path: $relative"
          }
        }
      }
    }
    if ($observed.Count -ne $paths.Count) {
      throw 'The isolated dependency tree changed while its custody locks were opened.'
    }
    foreach ($path in $paths) {
      if (-not $observed.Contains($path)) {
        throw "The isolated dependency tree changed while its custody locks were opened: $path"
      }
    }

    $ordered = $lines.ToArray()
    [System.Array]::Sort($ordered, [System.StringComparer]::Ordinal)
    $payload = [System.Text.UTF8Encoding]::new($false).GetBytes(
      "schema=codehangar/release-node-modules-snapshot/1`n" + ($ordered -join "`n") + "`n"
    )
    $sha256 = [System.Security.Cryptography.SHA256]::HashData($payload)
    return [pscustomobject]@{
      Tree = [pscustomobject]@{
        Count = [long]$paths.Count
        Sha256 = [System.Convert]::ToHexString($sha256).ToLowerInvariant()
      }
      Paths = $paths
      Locks = $locks
      Entries = @($entries)
      Roots = @($roots)
      Watchers = $watchers
      SourceIdentifiers = $sourceIdentifiers
    }
  } catch {
    foreach ($watcher in $watchers) {
      try { $watcher.EnableRaisingEvents = $false } catch { }
    }
    foreach ($sourceIdentifier in $sourceIdentifiers) {
      Unregister-Event -SourceIdentifier $sourceIdentifier -ErrorAction SilentlyContinue
      Remove-Event -SourceIdentifier $sourceIdentifier -ErrorAction SilentlyContinue
    }
    foreach ($watcher in $watchers) { try { $watcher.Dispose() } catch { } }
    Close-ReleaseArtifactLocks -Locks $locks
    throw
  }
}

function Assert-CodeHangarReleaseDependencyTreeCustodyState {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)][string]$Label
  )

  Start-Sleep -Milliseconds 150
  foreach ($watcher in @($Custody.Watchers)) {
    if (-not $watcher.EnableRaisingEvents) { throw "$Label lost a dependency-tree watcher." }
  }
  foreach ($sourceIdentifier in @($Custody.SourceIdentifiers)) {
    foreach ($eventRecord in @(Get-Event -SourceIdentifier $sourceIdentifier -ErrorAction SilentlyContinue)) {
      $eventArgs = $eventRecord.SourceEventArgs
      if ($null -ne $eventArgs -and [string]$eventArgs.ChangeType -ceq 'Changed' -and
          -not [string]::IsNullOrWhiteSpace([string]$eventArgs.FullPath) -and
          (Test-Path -LiteralPath ([string]$eventArgs.FullPath) -PathType Container)) {
        continue
      }
      throw "$Label changed transiently while artifact inputs were under custody."
    }
  }
  $observed = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
  foreach ($rootRecord in @($Custody.Roots)) {
    foreach ($item in @(Get-ChildItem -LiteralPath $rootRecord.Root -Recurse -Force -ErrorAction Stop)) {
      if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw "$Label acquired a reparse point: $($item.FullName)"
      }
      if ($item.PSIsContainer) { continue }
      $relative = [System.IO.Path]::GetRelativePath(
        [System.IO.Path]::GetDirectoryName([string]$rootRecord.Root),
        $item.FullName
      ).Replace('\', '/')
      if ([string]$rootRecord.RelativeRoot -ceq 'apps/desktop/node_modules') {
        $relative = "apps/desktop/$relative"
      }
      if (-not $observed.Add($relative)) { throw "$Label acquired a duplicate path: $relative" }
    }
  }
  if ($observed.Count -ne [long]$Custody.Tree.Count) {
    throw "$Label dependency inventory changed while under custody."
  }
  foreach ($entry in @($Custody.Entries)) {
    if (-not $observed.Contains([string]$entry.RelativePath) -or
        $null -eq $entry.Stream -or -not $entry.Stream.CanRead -or -not $entry.Stream.CanSeek -or
        [long]$entry.Stream.Length -ne [long]$entry.Length -or
        (Get-LockedStreamSha256 -Stream $entry.Stream).ToLowerInvariant() -cne [string]$entry.Sha256) {
      throw "$Label lost or changed a locked dependency file: $($entry.RelativePath)"
    }
    $actual = Get-StableReleaseArtifactEvidence `
      -Path ([string]$entry.Path) `
      -Label "$Label path $($entry.RelativePath)" `
      -AllowEmpty
    if ([long]$actual.Length -ne [long]$entry.Length -or [string]$actual.Sha256 -cne [string]$entry.Sha256) {
      throw "$Label path no longer names its locked dependency bytes: $($entry.RelativePath)"
    }
  }
  return $true
}

function Close-CodeHangarReleaseDependencyTreeCustody {
  param($Custody)
  if ($null -eq $Custody) { return }
  foreach ($watcher in @($Custody.Watchers)) {
    try { $watcher.EnableRaisingEvents = $false } catch { }
  }
  foreach ($sourceIdentifier in @($Custody.SourceIdentifiers)) {
    Unregister-Event -SourceIdentifier $sourceIdentifier -ErrorAction SilentlyContinue
    Remove-Event -SourceIdentifier $sourceIdentifier -ErrorAction SilentlyContinue
  }
  foreach ($watcher in @($Custody.Watchers)) { try { $watcher.Dispose() } catch { } }
  Close-ReleaseArtifactLocks -Locks $Custody.Locks
}

function Initialize-CodeHangarReleaseNpmConfiguration {
  param([Parameter(Mandatory = $true)]$Snapshot)

  if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
    throw 'LOCALAPPDATA is required to locate the pre-provisioned offline npm cache.'
  }
  $npmCache = [System.IO.Path]::GetFullPath((Join-Path $env:LOCALAPPDATA 'npm-cache'))
  Assert-FixedLocalPathChain -Path $npmCache -Label 'The offline npm cache' -RequireExisting
  $configRoot = Join-Path $Snapshot.RunRoot 'npm-config'
  if (-not (Test-Path -LiteralPath $configRoot)) { [void][System.IO.Directory]::CreateDirectory($configRoot) }
  Assert-FixedLocalPathChain -Path $configRoot -Label 'The isolated npm configuration directory' -RequireExisting
  $userConfig = Join-Path $configRoot 'user.npmrc'
  $globalConfig = Join-Path $configRoot 'global.npmrc'
  $expectedNpmConfigBytes = [System.Text.UTF8Encoding]::new($false).GetBytes("# Code Hangar isolated release configuration`n")
  foreach ($path in @($userConfig, $globalConfig)) {
    if (Test-Path -LiteralPath $path) {
      $item = Get-Item -LiteralPath $path -Force
      if ($item.PSIsContainer -or (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) -or
          [long]$item.Length -ne [long]$expectedNpmConfigBytes.Length -or
          [System.Convert]::ToHexString([System.IO.File]::ReadAllBytes($path)) -cne
            [System.Convert]::ToHexString($expectedNpmConfigBytes)) {
        throw "An isolated npm configuration file is not the expected inert regular file: $path"
      }
    } else {
      $configStream = [System.IO.FileStream]::new(
        $path,
        [System.IO.FileMode]::CreateNew,
        [System.IO.FileAccess]::Write,
        [System.IO.FileShare]::None
      )
      try {
        $configStream.Write($expectedNpmConfigBytes, 0, $expectedNpmConfigBytes.Length)
        $configStream.Flush($true)
      } finally {
        $configStream.Dispose()
      }
    }
  }
  $Snapshot.NpmUserConfig = $userConfig
  $Snapshot.NpmGlobalConfig = $globalConfig
  return [pscustomobject]@{
    Root = $configRoot
    UserConfig = $userConfig
    GlobalConfig = $globalConfig
    Cache = $npmCache
  }
}

function Complete-CodeHangarReleaseSourceDependencies {
  param([Parameter(Mandatory = $true)]$Snapshot, [switch]$DeferFullVerification)

  if ($null -ne $Snapshot.DependencyCustody -or $null -ne $Snapshot.DependencyLocks) {
    throw 'The isolated release source dependencies were already placed under custody.'
  }

  # npm represents a workspace package with a junction on Windows. Accept only
  # that one expected in-snapshot target, then remove the junction itself before
  # hashing, watching and locking the dependency trees.
  $workspaceLink = Join-Path $Snapshot.RepoRoot 'node_modules\@codehangar\desktop'
  if (Test-Path -LiteralPath $workspaceLink) {
    $workspaceLinkItem = Get-Item -LiteralPath $workspaceLink -Force
    if (($workspaceLinkItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -eq 0) {
      throw 'The isolated npm workspace entry is not the expected reparse point.'
    }
    $workspaceTarget = $workspaceLinkItem.ResolveLinkTarget($false)
    $expectedWorkspaceTarget = [System.IO.Path]::GetFullPath((Join-Path $Snapshot.RepoRoot 'apps\desktop'))
    if ($null -eq $workspaceTarget -or
        -not ([System.IO.Path]::GetFullPath($workspaceTarget.FullName)).Equals(
          $expectedWorkspaceTarget,
          [System.StringComparison]::OrdinalIgnoreCase
        )) {
      throw 'The isolated npm workspace entry resolves outside its expected source directory.'
    }
    [System.IO.Directory]::Delete([System.IO.Path]::GetFullPath($workspaceLink), $false)
    if ((Test-Path -LiteralPath $workspaceLink) -or -not (Test-Path -LiteralPath $expectedWorkspaceTarget -PathType Container)) {
      throw 'The isolated npm workspace reparse point could not be removed safely.'
    }
  }

  $npmConfiguration = Initialize-CodeHangarReleaseNpmConfiguration -Snapshot $Snapshot
  $userConfig = [string]$npmConfiguration.UserConfig
  $globalConfig = [string]$npmConfiguration.GlobalConfig

  $dependencyCustody = $null
  $npmConfigCustody = $null
  try {
    $dependencyCustody = Open-CodeHangarReleaseDependencyTreeLocks -Snapshot $Snapshot
    $npmConfigCustody = Open-CodeHangarExactFileCustody `
      -Files @(
        [pscustomobject]@{ Name = 'user'; Path = $userConfig; Label = 'The isolated npm user configuration' },
        [pscustomobject]@{ Name = 'global'; Path = $globalConfig; Label = 'The isolated npm global configuration' }
      ) `
      -Schema 'codehangar/release-npm-config-custody/1' `
      -Label 'The isolated empty npm configuration files'
    $Snapshot.DependencyCustody = $dependencyCustody
    $Snapshot.DependencyTree = $dependencyCustody.Tree
    $Snapshot.DependencyPaths = $dependencyCustody.Paths
    $Snapshot.DependencyLocks = $dependencyCustody.Locks
    $Snapshot.NpmConfigCustody = $npmConfigCustody
    $Snapshot.NpmUserConfig = $userConfig
    $Snapshot.NpmGlobalConfig = $globalConfig
    if (-not $DeferFullVerification) {
      [void](Assert-CodeHangarReleaseDependencyTreeCustodyState -Custody $dependencyCustody -Label 'The isolated dependency tree')
    }
    [void](Assert-CodeHangarExactFileCustodyState -Custody $npmConfigCustody -Label 'The isolated npm configuration')
    [void](Assert-CodeHangarReleaseSourceSnapshotState -Snapshot $Snapshot -Label 'The dependency-materialized release source snapshot' -SkipDependencyRehash:$DeferFullVerification)
    return $Snapshot
  } catch {
    $Snapshot.DependencyCustody = $null
    $Snapshot.DependencyTree = $null
    $Snapshot.DependencyPaths = $null
    $Snapshot.DependencyLocks = $null
    $Snapshot.NpmConfigCustody = $null
    Close-CodeHangarExactFileCustody -Custody $npmConfigCustody
    Close-CodeHangarReleaseDependencyTreeCustody -Custody $dependencyCustody
    throw
  }
}

function Initialize-CodeHangarReleaseSourceDependencies {
  param(
    [Parameter(Mandatory = $true)]$Snapshot,
    [Parameter(Mandatory = $true)]$Toolchain,
    [Parameter(Mandatory = $true)]$ToolchainCustody,
    [switch]$DeferFullVerification
  )

  if ($null -ne $Snapshot.DependencyLocks) {
    throw 'The isolated release source dependencies were already materialized.'
  }
  [void](Assert-CodeHangarReleaseToolchainCustodyState `
      -Custody $ToolchainCustody `
      -Toolchain $Toolchain `
      -SkipRuntimeClosureRehash:$DeferFullVerification `
      -Label 'The npm dependency-materialization toolchain and runtime closure')
  $npmConfiguration = Initialize-CodeHangarReleaseNpmConfiguration -Snapshot $Snapshot
  $npmCache = [string]$npmConfiguration.Cache
  $userConfig = [string]$npmConfiguration.UserConfig
  $globalConfig = [string]$npmConfiguration.GlobalConfig

  [void](Invoke-CodeHangarBoundedChildProcess `
    -Executable $Toolchain.Node `
    -Arguments @(
      $Toolchain.NpmCli,
      'ci', '--offline', '--ignore-scripts', '--no-audit', '--no-fund', '--loglevel=error',
      '--cache', $npmCache,
      '--userconfig', $userConfig,
      '--globalconfig', $globalConfig
    ) `
    -WorkingDirectory $Snapshot.RepoRoot `
    -TimeoutMilliseconds 600000 `
    -MaximumStdoutBytes 65536 `
    -MaximumStderrBytes 65536 `
    -TrustedPathDirectories @([System.IO.Path]::GetDirectoryName($Toolchain.Node)) `
    -Label 'The isolated offline npm dependency materialization')

  [void](Assert-CodeHangarReleaseToolchainCustodyState `
      -Custody $ToolchainCustody `
      -Toolchain $Toolchain `
      -SkipRuntimeClosureRehash:$DeferFullVerification `
      -Label 'The post-npm dependency-materialization toolchain and runtime closure')

  return Complete-CodeHangarReleaseSourceDependencies -Snapshot $Snapshot -DeferFullVerification:$DeferFullVerification
}

function Remove-CodeHangarReleaseSourceSnapshot {
  param([Parameter(Mandatory = $true)]$Snapshot)

  Close-CodeHangarExactFileCustody -Custody $Snapshot.NpmConfigCustody
  $Snapshot.NpmConfigCustody = $null
  Close-CodeHangarReleaseDependencyTreeCustody -Custody $Snapshot.DependencyCustody
  $Snapshot.DependencyCustody = $null
  $Snapshot.DependencyLocks = $null
  Close-ReleaseArtifactLocks -Locks $Snapshot.SourceLocks
  $Snapshot.SourceLocks = $null
  if (Test-Path -LiteralPath $Snapshot.RunRoot -PathType Container) {
    $safeRunRoot = Assert-CodeHangarReleaseSnapshotRunPath -RunRoot $Snapshot.RunRoot -RequireExisting
    Remove-Item -LiteralPath $safeRunRoot -Recurse -Force -ErrorAction Stop
  }
}

function Get-EditionInstallerRegex {
  param([Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition)
  if ($Edition -eq "Local") {
    return '^Code Hangar_.+_x64-setup\.exe$'
  }
  return '^Code Hangar AI Connector_.+_x64-setup\.exe$'
}

function Get-EditionInstallerItems {
  param(
    [Parameter(Mandatory = $true)][string]$NsisDir,
    [Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition
  )
  if (-not (Test-Path -LiteralPath $NsisDir)) { return @() }
  $directory = Get-Item -LiteralPath $NsisDir -Force
  if (-not $directory.PSIsContainer -or (($directory.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "The NSIS output path must be a real directory: $NsisDir"
  }
  $regex = Get-EditionInstallerRegex -Edition $Edition
  return @(
    Get-ChildItem -LiteralPath $NsisDir -Force -ErrorAction Stop |
      Where-Object { $_.Name -match $regex }
  )
}

function Remove-EditionRawInstallers {
  param(
    [Parameter(Mandatory = $true)][string]$NsisDir,
    [Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition
  )
  foreach ($item in @(Get-EditionInstallerItems -NsisDir $NsisDir -Edition $Edition)) {
    if ($item.PSIsContainer -or (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
      throw "Refusing to remove a non-regular/reparse raw $Edition installer candidate: $($item.FullName)"
    }
    Remove-Item -LiteralPath $item.FullName -Force -ErrorAction Stop
  }
  $remaining = @(Get-EditionInstallerItems -NsisDir $NsisDir -Edition $Edition)
  if ($remaining.Count -ne 0) {
    throw "Failed to clear prior raw $Edition installers: $($remaining.FullName -join '; ')"
  }
}

function Test-BasicPortableExecutable {
  param([Parameter(Mandatory = $true)][string]$Path)
  $stream = $null
  $reader = $null
  try {
    $stream = [System.IO.FileStream]::new(
      $Path,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    if ($stream.Length -lt 256) { return $false }
    $reader = [System.IO.BinaryReader]::new($stream)
    if ($reader.ReadUInt16() -ne 0x5A4D) { return $false }
    $stream.Position = 0x3C
    $peOffset = $reader.ReadUInt32()
    if ($peOffset -lt 0x40 -or $peOffset -gt ($stream.Length - 4)) { return $false }
    $stream.Position = $peOffset
    return $reader.ReadUInt32() -eq 0x00004550
  } catch {
    return $false
  } finally {
    if ($null -ne $reader) { $reader.Dispose() }
    elseif ($null -ne $stream) { $stream.Dispose() }
  }
}

function Get-ValidatedFreshInstaller {
  param(
    [Parameter(Mandatory = $true)][string]$NsisDir,
    [Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition,
    [Parameter(Mandatory = $true)][string]$ExpectedFileName,
    [Parameter(Mandatory = $true)][datetime]$StartedAtUtc
  )

  if ([System.IO.Path]::GetFileName($ExpectedFileName) -cne $ExpectedFileName -or
      $ExpectedFileName -notmatch (Get-EditionInstallerRegex -Edition $Edition)) {
    throw "The expected $Edition installer name is not a safe edition filename: $ExpectedFileName"
  }

  $candidates = @(Get-EditionInstallerItems -NsisDir $NsisDir -Edition $Edition)
  if ($candidates.Count -ne 1) {
    $found = if ($candidates.Count -eq 0) { "none" } else { $candidates.FullName -join "; " }
    throw "Expected exactly one newly created raw $Edition installer; found $found."
  }
  $installer = $candidates[0]
  if ($installer.Name -cne $ExpectedFileName) {
    throw "The $Edition installer filename is not the exact version-bound name '$ExpectedFileName': $($installer.Name)"
  }
  if ($installer.PSIsContainer -or (($installer.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "The $Edition installer is not a regular non-reparse file: $($installer.FullName)"
  }
  if ($installer.Length -le 0) {
    throw "The $Edition installer is empty: $($installer.FullName)"
  }
  if ($installer.CreationTimeUtc -le $StartedAtUtc) {
    throw "The $Edition installer was not newly created after this run started: $($installer.FullName)"
  }
  if ($installer.LastWriteTimeUtc -le $StartedAtUtc) {
    throw "The $Edition installer was not written after this run started: $($installer.FullName)"
  }
  if (-not (Test-BasicPortableExecutable -Path $installer.FullName)) {
    throw "The $Edition installer does not have a valid basic PE/MZ structure: $($installer.FullName)"
  }
  $lengthBeforeHash = $installer.Length
  $creationBeforeHash = $installer.CreationTimeUtc
  $writeBeforeHash = $installer.LastWriteTimeUtc
  $sha256 = (Get-FileHash -LiteralPath $installer.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
  $afterHash = Get-Item -LiteralPath $installer.FullName -Force
  if ($afterHash.PSIsContainer -or (($afterHash.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) -or
      $afterHash.Length -ne $lengthBeforeHash -or $afterHash.CreationTimeUtc -ne $creationBeforeHash -or
      $afterHash.LastWriteTimeUtc -ne $writeBeforeHash) {
    throw "The $Edition installer changed while its release hash was being calculated: $($installer.FullName)"
  }
  return [pscustomobject]@{
    Path = $installer.FullName
    Sha256 = $sha256
  }
}

function Assert-RawUnsignedHoldInstaller {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$ExpectedSha256
  )

  $before = Get-StableReleaseArtifactEvidence -Path $Path -Label "The unsigned installer" -RequirePe
  if ($ExpectedSha256 -cnotmatch '^[0-9A-Fa-f]{64}$' -or
      $before.Sha256 -cne $ExpectedSha256.ToLowerInvariant()) {
    throw "The unsigned installer no longer matches its freshly created SHA-256."
  }
  $signature = Get-AuthenticodeSignature -LiteralPath $before.Path -ErrorAction Stop
  if ([string]$signature.Status -cne "NotSigned" -or $null -ne $signature.SignerCertificate) {
    throw "tauri bundle --no-sign unexpectedly produced an Authenticode-bearing setup; refusing to go on with it as unsigned (status: $($signature.Status))."
  }
  $after = Get-StableReleaseArtifactEvidence -Path $before.Path -Label "The unsigned installer" -RequirePe
  if ($after.Length -ne $before.Length -or $after.Sha256 -cne $before.Sha256) {
    throw "The unsigned installer changed during its unsigned-state check."
  }
  return $after
}

function Remove-StagedConnectorSidecars {
  param([Parameter(Mandatory = $true)][string]$SidecarDir)

  if (-not (Test-Path -LiteralPath $SidecarDir)) { return }
  $directory = Get-Item -LiteralPath $SidecarDir -Force
  if (-not $directory.PSIsContainer -or (($directory.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "The staged-sidecar path must be a real directory: $SidecarDir"
  }
  foreach ($item in @(Get-ChildItem -LiteralPath $SidecarDir -Filter "code-hangar-mcp-*.exe" -Force -ErrorAction Stop)) {
    if ($item.PSIsContainer -or (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
      throw "Refusing to remove a non-regular/reparse staged sidecar: $($item.FullName)"
    }
    Remove-Item -LiteralPath $item.FullName -Force -ErrorAction Stop
  }
}

function Read-PinnedWebView2Manifest {
  param([Parameter(Mandatory = $true)][string]$ManifestPath)

  Assert-FixedLocalPathChain -Path $ManifestPath -Label "The pinned WebView2 manifest" -RequireExisting
  $manifestItem = Get-Item -LiteralPath $ManifestPath -Force
  if ($manifestItem.PSIsContainer -or (($manifestItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "The pinned WebView2 manifest must be a regular non-reparse file: $ManifestPath"
  }
  $manifest = Get-Content -LiteralPath $ManifestPath -Raw | ConvertFrom-Json
  $required = @(
    "schemaVersion", "filename", "length", "sha256", "fileVersion", "peMachine",
    "signerSubject", "signerThumbprint", "signerIssuer", "timestampThumbprint"
  )
  $actual = @($manifest.PSObject.Properties.Name)
  $missing = @($required | Where-Object { $_ -notin $actual })
  $extra = @($actual | Where-Object { $_ -notin $required })
  if ($missing.Count -ne 0 -or $extra.Count -ne 0) {
    throw "Pinned WebView2 manifest fields are not exact (missing: $($missing -join ', '); extra: $($extra -join ', '))."
  }
  if ($manifest.schemaVersion -ne 1) { throw "Unsupported pinned WebView2 manifest schemaVersion." }
  if ($manifest.filename -cne "MicrosoftEdgeWebView2RuntimeInstallerX64.exe") {
    throw "Pinned WebView2 manifest has an unsafe/unexpected filename."
  }
  if ([long]$manifest.length -le 0) { throw "Pinned WebView2 manifest length must be positive." }
  if ([string]$manifest.sha256 -cnotmatch "^[0-9A-F]{64}$") {
    throw "Pinned WebView2 manifest SHA-256 must be 64 uppercase hexadecimal characters."
  }
  if ([string]$manifest.fileVersion -cnotmatch "^[0-9]+(\.[0-9]+){3}$") {
    throw "Pinned WebView2 manifest fileVersion is invalid."
  }
  if ([string]$manifest.peMachine -cne "014C") {
    throw "Pinned WebView2 PE Machine must be the audited 014C bootstrap executable."
  }
  foreach ($thumbprintName in @("signerThumbprint", "timestampThumbprint")) {
    if ([string]$manifest.$thumbprintName -cnotmatch "^[0-9A-F]{40}$") {
      throw "Pinned WebView2 manifest $thumbprintName must be 40 uppercase hexadecimal characters."
    }
  }
  return $manifest
}

function Get-LockedStreamSha256 {
  param([Parameter(Mandatory = $true)][System.IO.FileStream]$Stream)

  $sha = [System.Security.Cryptography.SHA256]::Create()
  try {
    $Stream.Position = 0
    $bytes = $sha.ComputeHash($Stream)
    $Stream.Position = 0
    return ([System.BitConverter]::ToString($bytes)).Replace("-", "")
  } finally {
    $sha.Dispose()
  }
}

function Open-CodeHangarExactFileCustody {
  param(
    [Parameter(Mandatory = $true)][object[]]$Files,
    [Parameter(Mandatory = $true)][string]$Schema,
    [Parameter(Mandatory = $true)][string]$Label
  )

  if ($Schema -cnotmatch '^codehangar/[a-z0-9-]+/[0-9]+$' -or $Files.Count -eq 0) {
    throw "$Label has an invalid or empty exact-file custody contract."
  }
  $entries = [System.Collections.Generic.List[object]]::new()
  $locks = [System.Collections.Generic.List[System.IDisposable]]::new()
  $names = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
  try {
    foreach ($file in $Files) {
      $name = [string]$file.Name
      $fileLabel = [string]$file.Label
      if ($name -cnotmatch '^[a-z][a-z0-9_]{0,63}$' -or -not $names.Add($name) -or
          [string]::IsNullOrWhiteSpace($fileLabel)) {
        throw "$Label contains an invalid or duplicate custody member name."
      }
      $path = Assert-RegularReleaseFile -Path ([string]$file.Path) -Label $fileLabel
      $stream = [System.IO.FileStream]::new(
        $path,
        [System.IO.FileMode]::Open,
        [System.IO.FileAccess]::Read,
        [System.IO.FileShare]::Read
      )
      try {
        $length = [long]$stream.Length
        $sha256 = (Get-LockedStreamSha256 -Stream $stream).ToLowerInvariant()
        if ($length -le 0 -or [long]$stream.Length -ne $length) {
          throw "$fileLabel changed while its custody lock was acquired."
        }
        $entries.Add([pscustomobject]@{
            Name = $name
            Label = $fileLabel
            Path = $path
            Length = $length
            Sha256 = $sha256
            Stream = $stream
          })
        $locks.Add($stream)
        $stream = $null
      } finally {
        if ($null -ne $stream) { $stream.Dispose() }
      }
    }
    $contractLines = @($entries | Sort-Object -Property Name | ForEach-Object {
        "$($_.Name)=$($_.Length):$($_.Sha256)"
      })
    $contractSha256 = Get-StringSha256 -Value ("schema=$Schema`n" + ($contractLines -join "`n") + "`n")
    $custody = [pscustomobject]@{
      Schema = $Schema
      Label = $Label
      Entries = @($entries)
      ContractSha256 = $contractSha256
      Locks = $locks
    }
    [void](Assert-CodeHangarExactFileCustodyState -Custody $custody -Label $Label)
    return $custody
  } catch {
    Close-ReleaseArtifactLocks -Locks $locks
    throw
  }
}

function Assert-CodeHangarExactFileCustodyState {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $entries = @($Custody.Entries)
  if ([string]$Custody.Schema -cnotmatch '^codehangar/[a-z0-9-]+/[0-9]+$' -or $entries.Count -eq 0 -or
      [string]$Custody.ContractSha256 -cnotmatch '^[0-9a-f]{64}$') {
    throw "$Label has an invalid exact-file custody state."
  }
  $names = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
  $contractLines = [System.Collections.Generic.List[string]]::new()
  foreach ($entry in $entries) {
    $name = [string]$entry.Name
    if ($name -cnotmatch '^[a-z][a-z0-9_]{0,63}$' -or -not $names.Add($name) -or
        $null -eq $entry.Stream -or -not $entry.Stream.CanRead -or -not $entry.Stream.CanSeek) {
      throw "$Label lost or corrupted an exact-file custody member."
    }
    if ([long]$entry.Stream.Length -ne [long]$entry.Length -or
        (Get-LockedStreamSha256 -Stream $entry.Stream).ToLowerInvariant() -cne [string]$entry.Sha256) {
      throw "$Label exact bytes changed while under custody: $name"
    }
    $actual = Get-StableReleaseArtifactEvidence -Path ([string]$entry.Path) -Label ([string]$entry.Label)
    if ([long]$actual.Length -ne [long]$entry.Length -or [string]$actual.Sha256 -cne [string]$entry.Sha256) {
      throw "$Label path no longer names the exact locked bytes: $name"
    }
    $contractLines.Add("$name=$($entry.Length):$($entry.Sha256)")
  }
  $ordered = $contractLines.ToArray()
  [System.Array]::Sort($ordered, [System.StringComparer]::Ordinal)
  $calculated = Get-StringSha256 -Value ("schema=$([string]$Custody.Schema)`n" + ($ordered -join "`n") + "`n")
  if ($calculated -cne [string]$Custody.ContractSha256) {
    throw "$Label exact-file custody contract hash changed."
  }
  return $true
}

function Close-CodeHangarExactFileCustody {
  param($Custody)

  if ($null -eq $Custody) { return }
  Close-ReleaseArtifactLocks -Locks $Custody.Locks
}

function Open-CodeHangarToolRuntimeClosureCustody {
  param(
    [Parameter(Mandatory = $true)][string]$NpmCliPath,
    [Parameter(Mandatory = $true)][string]$GitExecutable,
    [Parameter(Mandatory = $true)][string]$PwshPath,
    [Parameter(Mandatory = $true)][string]$PerlPath,
    [switch]$DeferFullVerification
  )

  $npmCli = [System.IO.Path]::GetFullPath($NpmCliPath)
  $npmBin = [System.IO.Path]::GetDirectoryName($npmCli)
  $npmRoot = [System.IO.Path]::GetDirectoryName($npmBin)
  if ([string]::IsNullOrWhiteSpace($npmRoot) -or
      -not (Test-CodeHangarPathInside -Parent $npmRoot -Child $npmCli) -or
      [System.IO.Path]::GetRelativePath($npmRoot, $npmCli).Replace('\', '/') -cne 'bin/npm-cli.js') {
    throw 'The npm CLI does not resolve inside the complete npm runtime package root.'
  }

  $pwshRoot = [System.IO.Path]::GetDirectoryName([System.IO.Path]::GetFullPath($PwshPath))
  $gitCommandRoot = [System.IO.Path]::GetDirectoryName([System.IO.Path]::GetFullPath($GitExecutable))
  $gitInstallRoot = [System.IO.Path]::GetDirectoryName($gitCommandRoot)
  $roots = [System.Collections.Generic.List[object]]::new()
  $roots.Add([pscustomobject]@{ Prefix = 'powershell'; Root = $pwshRoot })
  $roots.Add([pscustomobject]@{ Prefix = 'npm'; Root = $npmRoot })
  $roots.Add([pscustomobject]@{ Prefix = 'git-cmd'; Root = $gitCommandRoot })
  $perlBin = [IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($PerlPath))
  $perlRoot = [IO.Path]::GetDirectoryName($perlBin)
  if ([IO.Path]::GetFileName($perlBin) -ine 'bin' -or
      -not (Test-Path -LiteralPath (Join-Path $perlRoot 'lib\Config.pm') -PathType Leaf)) {
    throw 'The selected native Perl must have its complete bin and lib runtime under one fixed local root.'
  }
  $roots.Add([pscustomobject]@{ Prefix = 'perl-runtime'; Root = $perlRoot })

  $architectureRoots = @(
    foreach ($name in @('mingw64', 'ucrt64', 'mingw32')) {
      $bin = Join-Path $gitInstallRoot "$name\bin"
      $libexec = Join-Path $gitInstallRoot "$name\libexec\git-core"
      if ((Test-Path -LiteralPath $bin -PathType Container) -and
          (Test-Path -LiteralPath $libexec -PathType Container)) {
        [pscustomobject]@{ Name = $name; Bin = $bin; Libexec = $libexec }
      }
    }
  )
  if ($architectureRoots.Count -ne 1) {
    throw 'The Git for Windows runtime must expose exactly one supported mingw64, ucrt64 or mingw32 helper layout.'
  }
  $roots.Add([pscustomobject]@{ Prefix = 'git-mingw-bin'; Root = $architectureRoots[0].Bin })
  $roots.Add([pscustomobject]@{ Prefix = 'git-libexec'; Root = $architectureRoots[0].Libexec })
  $gitUsrBin = Join-Path $gitInstallRoot 'usr\bin'
  if (Test-Path -LiteralPath $gitUsrBin -PathType Container) {
    $roots.Add([pscustomobject]@{ Prefix = 'git-usr-bin'; Root = $gitUsrBin })
  }

  # These schema tags are shared deliberately with the QA runner so equal
  # runtime bytes produce equal closure hashes in validation and release
  # receipts rather than two namespace-dependent digests.
  $custody = Open-CodeHangarImmutableBuildTreeCustody `
    -Roots @($roots) `
    -DeferFullVerification:$DeferFullVerification `
    -Schema 'codehangar/qa-tool-runtime-closure/1' `
    -Label 'The PowerShell, npm, Git and native Perl runtime closure'
  try {
    $npmLines = @($custody.FileSet.Entries | Where-Object {
        ([string]$_.Identity).StartsWith('npm/', [System.StringComparison]::Ordinal)
      } | ForEach-Object {
        "$(([string]$_.Identity).Substring(4))=$([long]$_.Length):$([string]$_.Sha256)"
      })
    [System.Array]::Sort($npmLines, [System.StringComparer]::Ordinal)
    if ($npmLines.Count -le 0) { throw 'The complete npm runtime package custody is empty.' }
    $npmContract = Get-StringSha256 -Value (
      "schema=codehangar/qa-npm-runtime-closure/1`n" + ($npmLines -join "`n") + "`n"
    )
    Add-Member -InputObject $custody -NotePropertyName NpmRoot -NotePropertyValue $npmRoot
    Add-Member -InputObject $custody -NotePropertyName NpmFileCount -NotePropertyValue ([long]$npmLines.Count)
    Add-Member -InputObject $custody -NotePropertyName NpmContractSha256 -NotePropertyValue $npmContract
    Add-Member -InputObject $custody -NotePropertyName GitRuntimeLayout -NotePropertyValue ([string]$architectureRoots[0].Name)
    return $custody
  } catch {
    Close-CodeHangarImmutableBuildTreeCustody -Custody $custody
    throw
  }
}

function Open-CodeHangarReleaseToolchainCustody {
  param([Parameter(Mandatory = $true)][string]$RepoRoot, [switch]$DeferFullVerification)

  $root = [System.IO.Path]::GetFullPath($RepoRoot)
  $cargo = Resolve-CodeHangarReleaseExecutable -Name 'cargo' -RepoRoot $root
  $rustc = Resolve-CodeHangarReleaseExecutable -Name 'rustc' -RepoRoot $root
  $node = Resolve-CodeHangarReleaseExecutable -Name 'node' -RepoRoot $root -RequireAuthenticode
  $npmCli = Resolve-CodeHangarNpmCli -NodePath $node -RepoRoot $root
  $git = Resolve-CodeHangarGitExecutable -RepoRoot $root
  $pwsh = Resolve-CodeHangarReleaseExecutable -Name 'pwsh' -RepoRoot $root -RequireAuthenticode
  $perl = Resolve-CodeHangarReleaseExecutable -Name 'perl' -RepoRoot $root
  $nasm = Resolve-CodeHangarNasm -PerlPath $perl -RepoRoot $root
  $exactFiles = $null
  $runtimeClosure = $null
  try {
    $exactFiles = Open-CodeHangarExactFileCustody `
      -Schema 'codehangar/release-toolchain-custody/1' `
      -Label 'The release toolchain' `
      -Files @(
        [pscustomobject]@{ Name = 'cargo'; Path = $cargo; Label = 'The cargo release executable' },
        [pscustomobject]@{ Name = 'rustc'; Path = $rustc; Label = 'The rustc release executable' },
        [pscustomobject]@{ Name = 'node'; Path = $node; Label = 'The Node.js release executable' },
        [pscustomobject]@{ Name = 'npm_cli'; Path = $npmCli; Label = 'The npm release CLI' },
        [pscustomobject]@{ Name = 'git'; Path = $git; Label = 'The Git release executable' },
        [pscustomobject]@{ Name = 'pwsh'; Path = $pwsh; Label = 'The PowerShell release executable' },
        [pscustomobject]@{ Name = 'perl'; Path = $perl; Label = 'The native Perl build executable' },
        [pscustomobject]@{ Name = 'nasm'; Path = $nasm; Label = 'The NASM assembler' }
      )
    $runtimeClosure = Open-CodeHangarToolRuntimeClosureCustody `
      -NpmCliPath $npmCli `
      -GitExecutable $git `
      -PwshPath $pwsh `
      -DeferFullVerification:$DeferFullVerification `
      -PerlPath $perl
    return [pscustomobject]@{
      ExactFiles = $exactFiles
      RuntimeClosure = $runtimeClosure
      Cargo = $cargo
      Rustc = $rustc
      Node = $node
      NpmCli = $npmCli
      Git = $git
      Pwsh = $pwsh
      Perl = $perl
    }
  } catch {
    Close-CodeHangarImmutableBuildTreeCustody -Custody $runtimeClosure
    Close-CodeHangarExactFileCustody -Custody $exactFiles
    throw
  }
}

function Assert-CodeHangarReleaseToolchainCustodyState {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)]$Toolchain,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$SkipRuntimeClosureRehash
  )

  [void](Assert-CodeHangarExactFileCustodyState -Custody $Custody.ExactFiles -Label $Label)
  if (-not $SkipRuntimeClosureRehash) {
    [void](Assert-CodeHangarImmutableBuildTreeCustodyState `
        -Custody $Custody.RuntimeClosure `
        -Label "$Label PowerShell, npm, Git and native Perl runtime closure")
  }
  $expected = @{
    cargo = [pscustomobject]@{ Path = [string]$Toolchain.Cargo; Sha256 = [string]$Toolchain.Evidence.cargo_sha256 }
    rustc = [pscustomobject]@{ Path = [string]$Toolchain.Rustc; Sha256 = [string]$Toolchain.Evidence.rustc_sha256 }
    node = [pscustomobject]@{ Path = [string]$Toolchain.Node; Sha256 = [string]$Toolchain.Evidence.node_sha256 }
    npm_cli = [pscustomobject]@{ Path = [string]$Toolchain.NpmCli; Sha256 = [string]$Toolchain.Evidence.npm_cli_sha256 }
    git = [pscustomobject]@{ Path = [string]$Toolchain.Git; Sha256 = [string]$Toolchain.Evidence.git_sha256 }
    pwsh = [pscustomobject]@{ Path = [string]$Custody.Pwsh; Sha256 = (Get-FileHash -LiteralPath $Custody.Pwsh -Algorithm SHA256).Hash.ToLowerInvariant() }
    perl = [pscustomobject]@{ Path = [string]$Toolchain.Perl; Sha256 = (Get-FileHash -LiteralPath $Toolchain.Perl -Algorithm SHA256).Hash.ToLowerInvariant() }
    nasm = [pscustomobject]@{ Path = [string]$Toolchain.Nasm; Sha256 = (Get-FileHash -LiteralPath $Toolchain.Nasm -Algorithm SHA256).Hash.ToLowerInvariant() }
  }
  foreach ($entry in @($Custody.ExactFiles.Entries)) {
    $current = $expected[[string]$entry.Name]
    if ($null -eq $current -or
        -not ([System.IO.Path]::GetFullPath([string]$entry.Path)).Equals(
          [System.IO.Path]::GetFullPath([string]$current.Path),
          [System.StringComparison]::OrdinalIgnoreCase
        ) -or
        [string]$entry.Sha256 -cne [string]$current.Sha256) {
      throw "$Label no longer matches the hash-bound release toolchain: $($entry.Name)"
    }
  }
  if ($expected.Count -ne @($Custody.ExactFiles.Entries).Count) {
    throw "$Label does not hold every release tool input."
  }
  $npmLines = @($Custody.RuntimeClosure.FileSet.Entries | Where-Object {
      ([string]$_.Identity).StartsWith('npm/', [System.StringComparison]::Ordinal)
    } | ForEach-Object {
      "$(([string]$_.Identity).Substring(4))=$([long]$_.Length):$([string]$_.Sha256)"
    })
  [System.Array]::Sort($npmLines, [System.StringComparer]::Ordinal)
  $npmContract = Get-StringSha256 -Value (
    "schema=codehangar/qa-npm-runtime-closure/1`n" + ($npmLines -join "`n") + "`n"
  )
  if ($npmLines.Count -ne [long]$Custody.RuntimeClosure.NpmFileCount -or
      $npmContract -cne [string]$Custody.RuntimeClosure.NpmContractSha256) {
    throw "$Label npm runtime closure contract changed."
  }
  return $true
}

function Close-CodeHangarReleaseToolchainCustody {
  param($Custody)

  if ($null -eq $Custody) { return }
  Close-CodeHangarImmutableBuildTreeCustody -Custody $Custody.RuntimeClosure
  Close-CodeHangarExactFileCustody -Custody $Custody.ExactFiles
}

function Get-CodeHangarCanonicalPathSha256 {
  param([Parameter(Mandatory = $true)][string]$Path)

  $full = [System.IO.Path]::GetFullPath($Path).TrimEnd(
    [System.IO.Path]::DirectorySeparatorChar,
    [System.IO.Path]::AltDirectorySeparatorChar
  ).ToLowerInvariant().Replace('\', '/')
  return Get-StringSha256 -Value $full
}

function Get-CodeHangarCargoRegistryPackages {
  param([Parameter(Mandatory = $true)][string]$CargoLockPath)

  $lockPath = Assert-RegularReleaseFile -Path $CargoLockPath -Label 'The release Cargo.lock'
  $stream = [System.IO.FileStream]::new(
    $lockPath,
    [System.IO.FileMode]::Open,
    [System.IO.FileAccess]::Read,
    [System.IO.FileShare]::Read
  )
  $reader = $null
  try {
    if ($stream.Length -le 0 -or $stream.Length -gt 8MB) {
      throw 'The release Cargo.lock is empty or exceeds its 8 MiB parser bound.'
    }
    $reader = [System.IO.StreamReader]::new(
      $stream,
      [System.Text.UTF8Encoding]::new($false, $true),
      $false,
      4096,
      $true
    )
    $text = $reader.ReadToEnd()
    $sections = [regex]::Split($text, '(?m)^\[\[package\]\]\s*$')
    $packages = [System.Collections.Generic.Dictionary[string,object]]::new([System.StringComparer]::Ordinal)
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
        throw 'Cargo.lock contains a registry package identity that cannot be custody bound.'
      }
      $id = "$($name.Groups[1].Value)-$($version.Groups[1].Value)"
      if ($packages.ContainsKey($id)) {
        if ([string]$packages[$id].Checksum -cne $checksum.Groups[1].Value) {
          throw "Cargo.lock assigns conflicting checksums to registry package '$id'."
        }
        continue
      }
      $packages.Add($id, [pscustomobject]@{
          Id = $id
          Name = $name.Groups[1].Value
          Version = $version.Groups[1].Value
          Checksum = $checksum.Groups[1].Value
        })
    }
    if ($packages.Count -le 0) { throw 'Cargo.lock contains no crates.io packages to custody bind.' }
    return @($packages.Values | Sort-Object -Property Id)
  } finally {
    if ($null -ne $reader) { $reader.Dispose() }
    $stream.Dispose()
  }
}

function Get-CodeHangarSparseIndexRelativePath {
  param([Parameter(Mandatory = $true)][string]$CrateName)

  $name = $CrateName.ToLowerInvariant()
  if ($name -cnotmatch '^[a-z0-9_-]+$') {
    throw "Cargo.lock contains an unsafe crates.io package name: $CrateName"
  }
  switch ($name.Length) {
    1 { return "1/$name" }
    2 { return "2/$name" }
    3 { return "3/$($name.Substring(0, 1))/$name" }
    default { return "$($name.Substring(0, 2))/$($name.Substring(2, 2))/$name" }
  }
}

function Open-CodeHangarBuildFileSetCustody {
  param(
    [Parameter(Mandatory = $true)][object[]]$Definitions,
    [Parameter(Mandatory = $true)][string]$Schema,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$AllowEmpty,
    [switch]$DeferFullVerification
  )

  if ($Schema -cnotmatch '^codehangar/[a-z0-9-]+/[0-9]+$' -or $Definitions.Count -eq 0) {
    throw "$Label has an invalid or empty file-set custody contract."
  }
  $entries = [System.Collections.Generic.List[object]]::new()
  $locks = [System.Collections.Generic.List[System.IDisposable]]::new()
  $identities = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
  try {
    foreach ($definition in @($Definitions | Sort-Object -Property Identity)) {
      $identity = [string]$definition.Identity
      if ([string]::IsNullOrWhiteSpace($identity) -or $identity -match '[=\r\n\\:]' -or
          $identity.StartsWith('/', [System.StringComparison]::Ordinal) -or
          $identity.Contains('../') -or -not $identities.Add($identity)) {
        throw "$Label contains an unsafe or duplicate canonical identity: $identity"
      }
      $path = Assert-RegularReleaseFile `
        -Path ([string]$definition.Path) `
        -Label "$Label file $identity" `
        -AllowEmpty:$AllowEmpty
      $stream = $null
      try {
        $stream = [System.IO.FileStream]::new(
          $path,
          [System.IO.FileMode]::Open,
          [System.IO.FileAccess]::Read,
          [System.IO.FileShare]::Read
        )
        $length = [long]$stream.Length
        $sha256 = (Get-LockedStreamSha256 -Stream $stream).ToLowerInvariant()
        $expectedSha256 = [string]$definition.ExpectedSha256
        if ((-not $AllowEmpty -and $length -le 0) -or
            (-not [string]::IsNullOrWhiteSpace($expectedSha256) -and
             $sha256 -cne $expectedSha256.ToLowerInvariant())) {
          throw "$Label file does not match its expected bytes: $identity"
        }
        $entries.Add([pscustomobject]@{
            Identity = $identity
            Path = $path
            Length = $length
            Sha256 = $sha256
            Stream = $stream
          })
        $locks.Add($stream)
        $stream = $null
      } finally {
        if ($null -ne $stream) { $stream.Dispose() }
      }
    }
    $lines = @($entries | ForEach-Object {
        "$($_.Identity)=$($_.Length):$($_.Sha256)"
      })
    [System.Array]::Sort($lines, [System.StringComparer]::Ordinal)
    $contractSha256 = Get-StringSha256 -Value ("schema=$Schema`n" + ($lines -join "`n") + "`n")
    $custody = [pscustomobject]@{
      Schema = $Schema
      Label = $Label
      Entries = @($entries)
      Count = [long]$entries.Count
      ContractSha256 = $contractSha256
      Locks = $locks
      AllowEmpty = [bool]$AllowEmpty
    }
    if (-not $DeferFullVerification) {
      [void](Assert-CodeHangarBuildFileSetCustodyState -Custody $custody -Label $Label)
    }
    return $custody
  } catch {
    Close-ReleaseArtifactLocks -Locks $locks
    throw
  }
}

function Assert-CodeHangarBuildFileSetCustodyState {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $entries = @($Custody.Entries)
  $allowEmpty = $Custody.PSObject.Properties.Name -contains 'AllowEmpty' -and [bool]$Custody.AllowEmpty
  if ($entries.Count -le 0 -or [long]$Custody.Count -ne [long]$entries.Count -or
      [string]$Custody.ContractSha256 -cnotmatch '^[0-9a-f]{64}$') {
    throw "$Label has an invalid file-set custody state."
  }
  $identities = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
  $lines = [System.Collections.Generic.List[string]]::new()
  foreach ($entry in $entries) {
    $identity = [string]$entry.Identity
    if (-not $identities.Add($identity) -or $null -eq $entry.Stream -or
        -not $entry.Stream.CanRead -or -not $entry.Stream.CanSeek -or
        [long]$entry.Stream.Length -ne [long]$entry.Length -or
        (Get-LockedStreamSha256 -Stream $entry.Stream).ToLowerInvariant() -cne [string]$entry.Sha256) {
      throw "$Label lost or changed a locked file: $identity"
    }
    if (-not $allowEmpty -and [long]$entry.Length -le 0) {
      throw "$Label contains an empty file outside an allow-empty tree contract: $identity"
    }
    $actual = Get-StableReleaseArtifactEvidence `
      -Path ([string]$entry.Path) `
      -Label "$Label path $identity" `
      -AllowEmpty:$allowEmpty
    if ([long]$actual.Length -ne [long]$entry.Length -or [string]$actual.Sha256 -cne [string]$entry.Sha256) {
      throw "$Label path no longer names its locked bytes: $identity"
    }
    $lines.Add("$identity=$($entry.Length):$($entry.Sha256)")
  }
  $ordered = $lines.ToArray()
  [System.Array]::Sort($ordered, [System.StringComparer]::Ordinal)
  $actualContract = Get-StringSha256 -Value (
    "schema=$([string]$Custody.Schema)`n" + ($ordered -join "`n") + "`n"
  )
  if ($actualContract -cne [string]$Custody.ContractSha256) {
    throw "$Label file-set custody contract changed."
  }
  return $true
}

function Close-CodeHangarBuildFileSetCustody {
  param($Custody)
  if ($null -ne $Custody) { Close-ReleaseArtifactLocks -Locks $Custody.Locks }
}

function Open-CodeHangarImmutableBuildTreeCustody {
  param(
    [Parameter(Mandatory = $true)][object[]]$Roots,
    [Parameter(Mandatory = $true)][string]$Schema,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$DeferFullVerification
  )

  if ($Roots.Count -eq 0) { throw "$Label requires at least one immutable tree root." }
  $rootRecords = [System.Collections.Generic.List[object]]::new()
  $prefixes = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
  $watchers = [System.Collections.Generic.List[System.IO.FileSystemWatcher]]::new()
  $sourceIdentifiers = [System.Collections.Generic.List[string]]::new()
  $fileSet = $null
  try {
    foreach ($plan in $Roots) {
      $prefix = [string]$plan.Prefix
      if ($prefix -cnotmatch '^[a-z][a-z0-9_-]{0,63}$' -or -not $prefixes.Add($prefix)) {
        throw "$Label contains an invalid or duplicate tree prefix."
      }
      $root = [System.IO.Path]::GetFullPath([string]$plan.Root).TrimEnd(
        [System.IO.Path]::DirectorySeparatorChar,
        [System.IO.Path]::AltDirectorySeparatorChar
      )
      Assert-FixedLocalPathChain -Path $root -Label "$Label root $prefix" -RequireExisting
      $rootItem = Get-Item -LiteralPath $root -Force
      if (-not $rootItem.PSIsContainer -or
          (($rootItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
        throw "$Label root must be a real non-reparse directory: $root"
      }
      $watcher = [System.IO.FileSystemWatcher]::new($root)
      $watcher.IncludeSubdirectories = $true
      $watcher.InternalBufferSize = 65536
      $watcher.NotifyFilter = [System.IO.NotifyFilters]::FileName -bor
        [System.IO.NotifyFilters]::DirectoryName -bor
        [System.IO.NotifyFilters]::LastWrite -bor
        [System.IO.NotifyFilters]::Size -bor
        [System.IO.NotifyFilters]::Attributes -bor
        [System.IO.NotifyFilters]::Security
      $watchers.Add($watcher)
      foreach ($eventName in @('Created', 'Changed', 'Deleted', 'Renamed', 'Error')) {
        $sourceIdentifier = "CodeHangarBuildInput-$([guid]::NewGuid().ToString('N'))"
        [void](Register-ObjectEvent -InputObject $watcher -EventName $eventName -SourceIdentifier $sourceIdentifier)
        $sourceIdentifiers.Add($sourceIdentifier)
      }
      $watcher.EnableRaisingEvents = $true
      $rootRecords.Add([pscustomobject]@{ Prefix = $prefix; Root = $root })
    }

    $definitions = [System.Collections.Generic.List[object]]::new()
    foreach ($rootRecord in $rootRecords) {
      $items = @(Get-ChildItem -LiteralPath $rootRecord.Root -Recurse -Force -ErrorAction Stop)
      foreach ($item in $items) {
        if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
          throw "$Label contains a reparse point: $($item.FullName)"
        }
        if ($item.PSIsContainer) { continue }
        $relative = [System.IO.Path]::GetRelativePath($rootRecord.Root, $item.FullName).Replace('\', '/')
        if ([string]::IsNullOrWhiteSpace($relative) -or $relative -match '[=\r\n:]' -or
            $relative.StartsWith('../', [System.StringComparison]::Ordinal) -or $relative -ceq '..') {
          throw "$Label contains an unsafe relative file path: $relative"
        }
        $definitions.Add([pscustomobject]@{
            Identity = "$($rootRecord.Prefix)/$relative"
            Path = $item.FullName
            ExpectedSha256 = ''
          })
      }
    }
    if ($definitions.Count -eq 0) { throw "$Label immutable tree set contains no files." }
    # Complete runtime and dependency roots can legitimately contain empty
    # regular files. They remain exact members of the canonical inventory and
    # are held with the same write/delete-denying handles as non-empty files.
    $fileSet = Open-CodeHangarBuildFileSetCustody `
      -Definitions @($definitions) `
      -Schema $Schema `
      -Label $Label `
      -DeferFullVerification:$DeferFullVerification `
      -AllowEmpty
    $custody = [pscustomobject]@{
      Schema = $Schema
      Label = $Label
      Roots = @($rootRecords)
      FileSet = $fileSet
      Count = [long]$fileSet.Count
      ContractSha256 = [string]$fileSet.ContractSha256
      Watchers = $watchers
      SourceIdentifiers = $sourceIdentifiers
    }
    if (-not $DeferFullVerification) {
      [void](Assert-CodeHangarImmutableBuildTreeCustodyState -Custody $custody -Label $Label)
    }
    return $custody
  } catch {
    Close-CodeHangarBuildFileSetCustody -Custody $fileSet
    foreach ($watcher in $watchers) {
      try { $watcher.EnableRaisingEvents = $false } catch { }
      try { $watcher.Dispose() } catch { }
    }
    foreach ($sourceIdentifier in $sourceIdentifiers) {
      Unregister-Event -SourceIdentifier $sourceIdentifier -ErrorAction SilentlyContinue
      Remove-Event -SourceIdentifier $sourceIdentifier -ErrorAction SilentlyContinue
    }
    throw
  }
}

function Assert-CodeHangarImmutableBuildTreeCustodyState {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)][string]$Label
  )

  Start-Sleep -Milliseconds 150
  foreach ($watcher in $Custody.Watchers) {
    if (-not $watcher.EnableRaisingEvents) { throw "$Label lost an immutable-tree watcher." }
  }
  foreach ($sourceIdentifier in $Custody.SourceIdentifiers) {
    foreach ($eventRecord in @(Get-Event -SourceIdentifier $sourceIdentifier -ErrorAction SilentlyContinue)) {
      $eventArgs = $eventRecord.SourceEventArgs
      if ($null -ne $eventArgs -and [string]$eventArgs.ChangeType -ceq 'Changed' -and
          -not [string]::IsNullOrWhiteSpace([string]$eventArgs.FullPath) -and
          (Test-Path -LiteralPath ([string]$eventArgs.FullPath) -PathType Container)) {
        continue
      }
      throw "$Label changed transiently while artifact inputs were under custody."
    }
  }
  [void](Assert-CodeHangarBuildFileSetCustodyState -Custody $Custody.FileSet -Label $Label)
  $observed = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
  foreach ($rootRecord in $Custody.Roots) {
    foreach ($item in @(Get-ChildItem -LiteralPath $rootRecord.Root -Recurse -Force -ErrorAction Stop)) {
      if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw "$Label acquired a reparse point: $($item.FullName)"
      }
      if ($item.PSIsContainer) { continue }
      $relative = [System.IO.Path]::GetRelativePath($rootRecord.Root, $item.FullName).Replace('\', '/')
      [void]$observed.Add("$($rootRecord.Prefix)/$relative")
    }
  }
  if ($observed.Count -ne [long]$Custody.Count) {
    throw "$Label immutable tree inventory changed while under custody."
  }
  foreach ($entry in $Custody.FileSet.Entries) {
    if (-not $observed.Contains([string]$entry.Identity)) {
      throw "$Label immutable tree lost a custody member: $($entry.Identity)"
    }
  }
  return $true
}

function Close-CodeHangarImmutableBuildTreeCustody {
  param($Custody)
  if ($null -eq $Custody) { return }
  foreach ($watcher in $Custody.Watchers) {
    try { $watcher.EnableRaisingEvents = $false } catch { }
  }
  foreach ($sourceIdentifier in $Custody.SourceIdentifiers) {
    Unregister-Event -SourceIdentifier $sourceIdentifier -ErrorAction SilentlyContinue
    Remove-Event -SourceIdentifier $sourceIdentifier -ErrorAction SilentlyContinue
  }
  foreach ($watcher in $Custody.Watchers) { try { $watcher.Dispose() } catch { } }
  Close-CodeHangarBuildFileSetCustody -Custody $Custody.FileSet
}

function Copy-CodeHangarLockedBuildInput {
  param(
    [Parameter(Mandatory = $true)]$Entry,
    [Parameter(Mandatory = $true)][string]$DestinationPath,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$AllowEmpty
  )

  if ($null -eq $Entry.Stream -or -not $Entry.Stream.CanRead -or -not $Entry.Stream.CanSeek) {
    throw "$Label lost its locked source stream."
  }
  if (-not $AllowEmpty -and [long]$Entry.Length -le 0) {
    throw "$Label refuses an empty locked source outside an allow-empty tree contract."
  }
  $destinationFull = [System.IO.Path]::GetFullPath($DestinationPath)
  $destinationDirectory = [System.IO.Path]::GetDirectoryName($destinationFull)
  if (-not (Test-Path -LiteralPath $destinationDirectory -PathType Container)) {
    [void][System.IO.Directory]::CreateDirectory($destinationDirectory)
  }
  Assert-FixedLocalPathChain -Path $destinationDirectory -Label "$Label destination directory" -RequireExisting
  if (Test-Path -LiteralPath $destinationFull) {
    throw "$Label destination already exists: $destinationFull"
  }
  $output = [System.IO.FileStream]::new(
    $destinationFull,
    [System.IO.FileMode]::CreateNew,
    [System.IO.FileAccess]::Write,
    [System.IO.FileShare]::None
  )
  try {
    $Entry.Stream.Position = 0
    $Entry.Stream.CopyTo($output, 1048576)
    $output.Flush($true)
  } finally {
    $output.Dispose()
    $Entry.Stream.Position = 0
  }
  $copied = Get-StableReleaseArtifactEvidence `
    -Path $destinationFull `
    -Label $Label `
    -AllowEmpty:$AllowEmpty
  if ([long]$copied.Length -ne [long]$Entry.Length -or [string]$copied.Sha256 -cne [string]$Entry.Sha256) {
    throw "$Label destination does not match its locked source bytes."
  }
  return $copied
}

function Open-CodeHangarAmbientCargoInputCustody {
  param(
    [Parameter(Mandatory = $true)][string]$CargoLockPath,
    [Parameter(Mandatory = $true)][string]$SourceCargoHome,
    [switch]$DeferFullVerification
  )

  $cargoHome = [System.IO.Path]::GetFullPath($SourceCargoHome).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  Assert-FixedLocalPathChain -Path $cargoHome -Label 'The source Cargo home' -RequireExisting
  $cacheParent = Join-Path $cargoHome 'registry\cache'
  $indexParent = Join-Path $cargoHome 'registry\index'
  foreach ($entry in @(
      @{ Path = $cacheParent; Label = 'The source Cargo registry archive root' },
      @{ Path = $indexParent; Label = 'The source Cargo registry index root' }
    )) {
    Assert-FixedLocalPathChain -Path $entry.Path -Label $entry.Label -RequireExisting
  }
  $cacheRoots = @(Get-ChildItem -LiteralPath $cacheParent -Directory -Force -ErrorAction Stop)
  $indexRoots = @(Get-ChildItem -LiteralPath $indexParent -Directory -Force -ErrorAction Stop)
  if ($cacheRoots.Count -ne 1 -or $indexRoots.Count -ne 1 -or
      $cacheRoots[0].Name -cne $indexRoots[0].Name -or
      $cacheRoots[0].Name -cnotmatch '^index\.crates\.io-[0-9a-f]{16}$') {
    throw 'Release packaging requires one matching canonical crates.io archive cache and sparse index.'
  }
  $cacheRoot = [System.IO.Path]::GetFullPath($cacheRoots[0].FullName)
  $indexRoot = [System.IO.Path]::GetFullPath($indexRoots[0].FullName)
  $registryName = $cacheRoots[0].Name
  $packages = @(Get-CodeHangarCargoRegistryPackages -CargoLockPath $CargoLockPath)
  $definitions = [System.Collections.Generic.List[object]]::new()
  foreach ($package in $packages) {
    $definitions.Add([pscustomobject]@{
        Identity = "registry/cache/$registryName/$($package.Id).crate"
        Path = Join-Path $cacheRoot "$($package.Id).crate"
        ExpectedSha256 = [string]$package.Checksum
      })
  }
  $definitions.Add([pscustomobject]@{
      Identity = "registry/index/$registryName/config.json"
      Path = Join-Path $indexRoot 'config.json'
      ExpectedSha256 = ''
    })
  $indexEntries = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
  foreach ($package in $packages) {
    [void]$indexEntries.Add((Get-CodeHangarSparseIndexRelativePath -CrateName ([string]$package.Name)))
  }
  foreach ($relative in @($indexEntries | Sort-Object)) {
    $indexPath = [System.IO.Path]::GetFullPath((Join-Path (Join-Path $indexRoot '.cache') $relative.Replace('/', '\')))
    if (-not $indexPath.StartsWith(($indexRoot + [System.IO.Path]::DirectorySeparatorChar), [System.StringComparison]::OrdinalIgnoreCase)) {
      throw "The Cargo sparse-index path escaped its fixed root: $relative"
    }
    $definitions.Add([pscustomobject]@{
        Identity = "registry/index/$registryName/.cache/$relative"
        Path = $indexPath
        ExpectedSha256 = ''
      })
  }
  $custody = Open-CodeHangarBuildFileSetCustody `
    -Definitions @($definitions) `
    -DeferFullVerification:$DeferFullVerification `
    -Schema 'codehangar/ambient-cargo-inputs/1' `
    -Label 'The Cargo.lock selected ambient Cargo inputs'
  return [pscustomobject]@{
    CargoHome = $cargoHome
    RegistryName = $registryName
    Packages = $packages
    Custody = $custody
  }
}

function Get-CodeHangarRustSysrootSelection {
  param([Parameter(Mandatory = $true)]$Toolchain)

  $sysroot = Invoke-CodeHangarReleaseToolText `
    -FilePath $Toolchain.Rustc `
    -Arguments @('--print', 'sysroot') `
    -Label 'rustc sysroot query'
  $sysroot = [System.IO.Path]::GetFullPath($sysroot).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  Assert-FixedLocalPathChain -Path $sysroot -Label 'The selected Rust sysroot' -RequireExisting
  $toolchainsRoot = [System.IO.Path]::GetFullPath((Join-Path $Toolchain.RustupHome 'toolchains')).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  if (-not $sysroot.StartsWith(($toolchainsRoot + [System.IO.Path]::DirectorySeparatorChar), [System.StringComparison]::OrdinalIgnoreCase) -or
      -not ([System.IO.Path]::GetDirectoryName($sysroot)).Equals($toolchainsRoot, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw 'The selected Rust sysroot is not one direct, fixed child of RUSTUP_HOME\toolchains.'
  }
  $toolchainName = [System.IO.Path]::GetFileName($sysroot)
  if ($toolchainName -cnotmatch '^[A-Za-z0-9_.-]+$') { throw 'The selected rustup toolchain name is unsafe.' }
  $cargo = Assert-RegularReleaseFile -Path (Join-Path $sysroot 'bin\cargo.exe') -Label 'The selected sysroot Cargo executable'
  $rustc = Assert-RegularReleaseFile -Path (Join-Path $sysroot 'bin\rustc.exe') -Label 'The selected sysroot rustc executable'
  return [pscustomobject]@{
    Sysroot = $sysroot
    ToolchainName = $toolchainName
    Cargo = $cargo
    Rustc = $rustc
  }
}

function Get-CodeHangarNativeBuildSelection {
  if (-not $IsWindows) { throw 'Release packaging native-input custody requires Windows.' }
  $programFilesX86 = [System.Environment]::GetFolderPath([System.Environment+SpecialFolder]::ProgramFilesX86)
  $vswhere = Join-Path $programFilesX86 'Microsoft Visual Studio\Installer\vswhere.exe'
  $vswhereLock = Open-ReleaseArtifactReadLock -Path $vswhere -Label 'The Visual Studio instance resolver'
  try {
    $vswhereResult = Invoke-CodeHangarBoundedChildProcess `
      -Executable $vswhere `
      -Arguments @('-latest', '-products', '*', '-requires', 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64', '-property', 'installationPath') `
      -WorkingDirectory ([System.IO.Path]::GetDirectoryName($vswhere)) `
      -TimeoutMilliseconds 30000 `
      -MaximumStdoutBytes 16384 `
      -MaximumStderrBytes 16384 `
      -TrustedPathDirectories @([System.IO.Path]::GetDirectoryName($vswhere)) `
      -Label 'The Visual Studio instance resolver'
    $installationLines = @(
      [System.Text.UTF8Encoding]::new($false, $true).GetString($vswhereResult.StdoutBytes) -split '\r?\n'
    )
  } finally {
    $vswhereLock.Dispose()
  }
  $installationLines = @($installationLines | ForEach-Object { ([string]$_).Trim() } | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
  if ($installationLines.Count -ne 1) { throw 'Release packaging requires exactly one latest Visual C++ Build Tools installation.' }
  $vsRoot = [System.IO.Path]::GetFullPath($installationLines[0]).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  Assert-FixedLocalPathChain -Path $vsRoot -Label 'The selected Visual Studio Build Tools root' -RequireExisting
  $vcVersionPath = Join-Path $vsRoot 'VC\Auxiliary\Build\Microsoft.VCToolsVersion.default.txt'
  $vcVersionEvidence = Get-StableReleaseArtifactEvidence -Path $vcVersionPath -Label 'The selected MSVC tools version marker'
  $vcVersion = (Get-Content -LiteralPath $vcVersionEvidence.Path -Raw).Trim()
  if ($vcVersion -cnotmatch '^[0-9]+\.[0-9]+\.[0-9]+$') { throw 'The selected MSVC tools version marker is invalid.' }
  $vcToolsRoot = [System.IO.Path]::GetFullPath((Join-Path $vsRoot "VC\Tools\MSVC\$vcVersion")).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  $vcBin = Join-Path $vcToolsRoot 'bin\Hostx64\x64'
  $vcInclude = Join-Path $vcToolsRoot 'include'
  $vcLib = Join-Path $vcToolsRoot 'lib\x64'

  $sdkRegistry = Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows Kits\Installed Roots' -ErrorAction Stop
  $sdkRoot = [System.IO.Path]::GetFullPath([string]$sdkRegistry.KitsRoot10).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  Assert-FixedLocalPathChain -Path $sdkRoot -Label 'The Windows SDK root' -RequireExisting
  $versions = [System.Collections.Generic.List[version]]::new()
  foreach ($directory in @(Get-ChildItem -LiteralPath (Join-Path $sdkRoot 'Lib') -Directory -Force -ErrorAction Stop)) {
    $parsed = $null
    if ([version]::TryParse($directory.Name, [ref]$parsed)) { $versions.Add($parsed) }
  }
  $candidateVersions = @($versions | Sort-Object -Descending)
  $sdkVersion = $null
  foreach ($candidate in $candidateVersions) {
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
    throw 'No complete x64 Windows SDK version was found under the fixed SDK root.'
  }
  $sdkBin = Join-Path $sdkRoot "bin\$sdkVersion\x64"
  $sdkIncludeRoots = [System.Collections.Generic.List[string]]::new()
  foreach ($name in @('ucrt', 'shared', 'um', 'winrt', 'cppwinrt')) {
    $candidate = Join-Path $sdkRoot "Include\$sdkVersion\$name"
    if (Test-Path -LiteralPath $candidate -PathType Container) { $sdkIncludeRoots.Add($candidate) }
  }
  $sdkLibRoots = @(
    (Join-Path $sdkRoot "Lib\$sdkVersion\ucrt\x64"),
    (Join-Path $sdkRoot "Lib\$sdkVersion\um\x64")
  )
  foreach ($path in @($vcBin, $vcInclude, $vcLib, $sdkBin) + @($sdkIncludeRoots) + @($sdkLibRoots)) {
    Assert-FixedLocalPathChain -Path $path -Label 'A selected native build input root' -RequireExisting
  }
  $tools = [ordered]@{
    Compiler = Assert-RegularReleaseFile -Path (Join-Path $vcBin 'cl.exe') -Label 'The selected MSVC compiler'
    Linker = Assert-RegularReleaseFile -Path (Join-Path $vcBin 'link.exe') -Label 'The selected MSVC linker'
    Librarian = Assert-RegularReleaseFile -Path (Join-Path $vcBin 'lib.exe') -Label 'The selected MSVC librarian'
    ResourceCompiler = Assert-RegularReleaseFile -Path (Join-Path $sdkBin 'rc.exe') -Label 'The selected Windows SDK resource compiler'
    ManifestTool = Assert-RegularReleaseFile -Path (Join-Path $sdkBin 'mt.exe') -Label 'The selected Windows SDK manifest tool'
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

function Get-CodeHangarBuildInputEvidence {
  param([Parameter(Mandatory = $true)]$Custody)

  $normalizedEnvironment = [ordered]@{}
  foreach ($name in @($Custody.BoundEnvironment.Keys | Sort-Object)) {
    $value = [string]$Custody.BoundEnvironment[$name]
    switch -CaseSensitive ($name) {
      'CARGO_HOME' { $value = 'isolated-run-cargo-home' }
      'CARGO_TARGET_DIR' { $value = 'active-source-target' }
      'LOCALAPPDATA' { $value = 'isolated-run-local-app-data' }
      'TEMP' { $value = 'isolated-run-temp' }
      'TMP' { $value = 'isolated-run-temp' }
      'npm_config_cache' { $value = 'isolated-run-npm-cache' }
      'npm_config_userconfig' { $value = 'isolated-run-npm-user-config' }
      'npm_config_globalconfig' { $value = 'isolated-run-npm-global-config' }
    }
    $normalizedEnvironment[$name.ToLowerInvariant()] = $value
  }
  $body = [ordered]@{
    schema = 'codehangar/release-build-inputs/3'
    cargo_home_mode = 'isolated-lockfile-materialized'
    cargo_config_state = 'absent-continuously-watched'
    target_mode = 'fresh-random-source-snapshot'
    runtime_closure_file_count = [long]$Custody.ToolchainCustody.RuntimeClosure.Count
    runtime_closure_sha256 = [string]$Custody.ToolchainCustody.RuntimeClosure.ContractSha256
    npm_runtime_file_count = [long]$Custody.ToolchainCustody.RuntimeClosure.NpmFileCount
    npm_runtime_sha256 = [string]$Custody.ToolchainCustody.RuntimeClosure.NpmContractSha256
    source_cargo_home_path_sha256 = Get-CodeHangarCanonicalPathSha256 -Path $Custody.SourceCargoHome
    cargo_cache_file_count = [long]$Custody.CargoCache.Count
    cargo_cache_sha256 = [string]$Custody.CargoCache.ContractSha256
    cargo_index_file_count = [long]$Custody.CargoIndex.Count
    cargo_index_sha256 = [string]$Custody.CargoIndex.ContractSha256
    cargo_source_file_count = [long]$Custody.CargoSource.Count
    cargo_source_sha256 = [string]$Custody.CargoSource.ContractSha256
    dependency_file_count = [long]$Custody.DependencyTree.Count
    dependency_sha256 = [string]$Custody.DependencyTree.Sha256
    npm_config_sha256 = [string]$Custody.NpmConfigCustody.ContractSha256
    rust_sysroot_path_sha256 = Get-CodeHangarCanonicalPathSha256 -Path $Custody.RustSelection.Sysroot
    rust_sysroot_file_count = [long]$Custody.RustSysroot.Count
    rust_sysroot_sha256 = [string]$Custody.RustSysroot.ContractSha256
    msvc_root_path_sha256 = Get-CodeHangarCanonicalPathSha256 -Path $Custody.NativeSelection.VcToolsRoot
    msvc_file_count = [long]$Custody.Msvc.Count
    msvc_sha256 = [string]$Custody.Msvc.ContractSha256
    windows_sdk_root_path_sha256 = Get-CodeHangarCanonicalPathSha256 -Path $Custody.NativeSelection.SdkRoot
    windows_sdk_version = [string]$Custody.NativeSelection.SdkVersion
    windows_sdk_file_count = [long]$Custody.WindowsSdk.Count
    windows_sdk_sha256 = [string]$Custody.WindowsSdk.ContractSha256
    nsis_file_count = [long]$Custody.Nsis.Count
    nsis_sha256 = [string]$Custody.Nsis.ContractSha256
    compiler_sha256 = (Get-FileHash -LiteralPath $Custody.NativeSelection.Tools.Compiler -Algorithm SHA256).Hash.ToLowerInvariant()
    linker_sha256 = (Get-FileHash -LiteralPath $Custody.NativeSelection.Tools.Linker -Algorithm SHA256).Hash.ToLowerInvariant()
    librarian_sha256 = (Get-FileHash -LiteralPath $Custody.NativeSelection.Tools.Librarian -Algorithm SHA256).Hash.ToLowerInvariant()
    resource_compiler_sha256 = (Get-FileHash -LiteralPath $Custody.NativeSelection.Tools.ResourceCompiler -Algorithm SHA256).Hash.ToLowerInvariant()
    manifest_tool_sha256 = (Get-FileHash -LiteralPath $Custody.NativeSelection.Tools.ManifestTool -Algorithm SHA256).Hash.ToLowerInvariant()
    environment_sha256 = Get-StringSha256 -Value ($normalizedEnvironment | ConvertTo-Json -Compress)
  }
  $body.contract_sha256 = Get-StringSha256 -Value ($body | ConvertTo-Json -Compress)
  return [pscustomobject]$body
}

function Assert-CodeHangarBuildInputEvidence {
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
  Assert-ExactObjectPropertyNames -Object $Evidence -Expected $properties -Label $Label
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
    if ([long]$Evidence.$name -le 0) { throw "$Label $name must be positive." }
  }
  foreach ($name in @($properties | Where-Object { $_ -like '*sha256' })) {
    if ([string]$Evidence.$name -cnotmatch '^[0-9a-f]{64}$') { throw "$Label $name is invalid." }
  }
  $body = [ordered]@{}
  foreach ($name in $properties) {
    if ($name -ceq 'contract_sha256') { continue }
    $body[$name] = $Evidence.$name
  }
  if ((Get-StringSha256 -Value ($body | ConvertTo-Json -Compress)) -cne [string]$Evidence.contract_sha256) {
    throw "$Label contract hash is invalid."
  }
  return $true
}

function New-CodeHangarBoundBuildEnvironment {
  param(
    [Parameter(Mandatory = $true)]$Toolchain,
    [Parameter(Mandatory = $true)]$ToolchainCustody,
    [Parameter(Mandatory = $true)]$RustSelection,
    [Parameter(Mandatory = $true)]$NativeSelection,
    [Parameter(Mandatory = $true)][string]$IsolatedCargoHome,
    [Parameter(Mandatory = $true)][string]$IsolatedTargetDirectory,
    [Parameter(Mandatory = $true)][string]$IsolatedRunRoot,
    [Parameter(Mandatory = $true)][string]$NpmUserConfig,
    [Parameter(Mandatory = $true)][string]$NpmGlobalConfig
  )

  $pathEntries = [System.Collections.Generic.List[string]]::new()
  $seen = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
  $windowsEnvironment = Get-CodeHangarMachineWindowsEnvironmentBindings
  $systemRoot = [string]$windowsEnvironment.SystemRoot
  $systemDrive = [string]$windowsEnvironment.SystemDrive
  $programData = [string]$windowsEnvironment.ProgramData
  foreach ($candidate in @(
      ([System.IO.Path]::GetDirectoryName([System.IO.Path]::GetFullPath([string]$ToolchainCustody.Pwsh))),
      ([System.IO.Path]::GetDirectoryName([string]$Toolchain.Cargo)),
      (Join-Path $RustSelection.Sysroot 'bin'),
      $NativeSelection.VcBin,
      $NativeSelection.SdkBin,
      ([System.IO.Path]::GetDirectoryName([string]$Toolchain.Node)),
      ([System.IO.Path]::GetDirectoryName([string]$Toolchain.Git)),
      ([System.IO.Path]::GetDirectoryName([string]$Toolchain.Perl)),
      (Join-Path $systemRoot 'System32'),
      $systemRoot,
      (Join-Path $systemRoot 'System32\WindowsPowerShell\v1.0'),
      # Last, so nothing else in that folder (a C compiler, a linker) can win a name.
      ([System.IO.Path]::GetDirectoryName([string]$Toolchain.Nasm))
    )) {
    if ([string]::IsNullOrWhiteSpace([string]$candidate)) { continue }
    $full = [System.IO.Path]::GetFullPath([string]$candidate).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
    Assert-FixedLocalPathChain -Path $full -Label 'A release build PATH directory' -RequireExisting
    if ($seen.Add($full)) { $pathEntries.Add($full) }
  }
  $includeRoots = @($NativeSelection.VcInclude) + @($NativeSelection.SdkIncludeRoots)
  $libRoots = @($NativeSelection.VcLib) + @($NativeSelection.SdkLibRoots)
  $targetSuffix = 'X86_64_PC_WINDOWS_MSVC'
  $isolatedTemp = Join-Path $IsolatedRunRoot 'temp'
  $isolatedNpmCache = Join-Path $IsolatedRunRoot 'npm-runtime-cache'
  foreach ($directory in @($isolatedTemp, $isolatedNpmCache)) {
    if (-not (Test-Path -LiteralPath $directory)) { [void][System.IO.Directory]::CreateDirectory($directory) }
    Assert-FixedLocalPathChain -Path $directory -Label 'An isolated release runtime directory' -RequireExisting
  }
  $localAppData = Join-Path $IsolatedRunRoot 'local-app-data'
  Assert-FixedLocalPathChain -Path $localAppData -Label 'The isolated release LOCALAPPDATA' -RequireExisting
  $environment = [System.Collections.Generic.Dictionary[string,string]]::new([System.StringComparer]::OrdinalIgnoreCase)
  foreach ($pair in ([ordered]@{
      SystemRoot = $systemRoot
      WINDIR = $systemRoot
      SystemDrive = $systemDrive
      ProgramData = $programData
      TEMP = [System.IO.Path]::GetFullPath($isolatedTemp)
      TMP = [System.IO.Path]::GetFullPath($isolatedTemp)
      COMSPEC = [System.IO.Path]::GetFullPath((Join-Path $systemRoot 'System32\cmd.exe'))
      # PowerShell adds .CPL at startup; pin that exact host-normalized value.
      PATHEXT = '.COM;.EXE;.BAT;.CMD;.CPL'
      LOCALAPPDATA = [System.IO.Path]::GetFullPath($localAppData)
      CARGO_HOME = [System.IO.Path]::GetFullPath($IsolatedCargoHome)
      CARGO_TARGET_DIR = [System.IO.Path]::GetFullPath($IsolatedTargetDirectory)
      RUSTUP_HOME = [System.IO.Path]::GetFullPath([string]$Toolchain.RustupHome)
      RUSTUP_TOOLCHAIN = [string]$RustSelection.ToolchainName
      RUSTC = [string]$RustSelection.Rustc
      RUSTC_WRAPPER = ''
      RUSTC_WORKSPACE_WRAPPER = ''
      RUSTFLAGS = ''
      RUSTDOCFLAGS = ''
      CARGO_ENCODED_RUSTFLAGS = ''
      CARGO_NET_OFFLINE = 'true'
      CARGO_INCREMENTAL = '0'
      CARGO_TERM_COLOR = 'never'
      npm_config_offline = 'true'
      npm_config_audit = 'false'
      npm_config_fund = 'false'
      npm_config_userconfig = [System.IO.Path]::GetFullPath($NpmUserConfig)
      npm_config_globalconfig = [System.IO.Path]::GetFullPath($NpmGlobalConfig)
      npm_config_cache = [System.IO.Path]::GetFullPath($isolatedNpmCache)
      GIT_NO_LAZY_FETCH = '1'
      GIT_NO_REPLACE_OBJECTS = '1'
      GIT_OPTIONAL_LOCKS = '0'
      GIT_PAGER = 'cat'
      GIT_TERMINAL_PROMPT = '0'
      NO_COLOR = '1'
      DOTNET_CLI_TELEMETRY_OPTOUT = '1'
      POWERSHELL_TELEMETRY_OPTOUT = '1'
      # blake3 recognizes only empty/cl/cl.exe here; cc-rs still uses the absolute target-specific compiler below.
      CC = ''
      CXX = [string]$NativeSelection.Tools.Compiler
      AR = [string]$NativeSelection.Tools.Librarian
      RC = [string]$NativeSelection.Tools.ResourceCompiler
      INCLUDE = $includeRoots -join [System.IO.Path]::PathSeparator
      LIB = $libRoots -join [System.IO.Path]::PathSeparator
      LIBPATH = $libRoots -join [System.IO.Path]::PathSeparator
      VCINSTALLDIR = ([System.IO.Path]::GetFullPath((Join-Path $NativeSelection.VsRoot 'VC')) + '\')
      VCToolsInstallDir = ([System.IO.Path]::GetFullPath($NativeSelection.VcToolsRoot) + '\')
      WindowsSdkDir = ([System.IO.Path]::GetFullPath($NativeSelection.SdkRoot) + '\')
      WindowsSDKVersion = ([string]$NativeSelection.SdkVersion + '\')
      UniversalCRTSdkDir = ([System.IO.Path]::GetFullPath($NativeSelection.SdkRoot) + '\')
      UCRTVersion = [string]$NativeSelection.SdkVersion
      # OpenSSL's build then fails without the assembler instead of leaving it out.
      OPENSSL_RUST_USE_NASM = '1'
      PATH = $pathEntries -join [System.IO.Path]::PathSeparator
    }).GetEnumerator()) {
    $environment[[string]$pair.Key] = [string]$pair.Value
  }
  $environment["CC_$targetSuffix"] = [string]$NativeSelection.Tools.Compiler
  $environment["CXX_$targetSuffix"] = [string]$NativeSelection.Tools.Compiler
  $environment["AR_$targetSuffix"] = [string]$NativeSelection.Tools.Librarian
  $environment["CARGO_TARGET_${targetSuffix}_LINKER"] = [string]$NativeSelection.Tools.Linker
  return $environment
}

function Read-CodeHangarChildBuildEnvironmentDocument {
  param(
    [Parameter(Mandatory = $true)][byte[]]$Bytes,
    [Parameter(Mandatory = $true)][string]$ExpectedSha256
  )
  if ($ExpectedSha256 -cnotmatch '^[0-9a-f]{64}$' -or $Bytes.Length -eq 0 -or $Bytes.Length -gt 65536 -or
      ($Bytes.Length -ge 3 -and $Bytes[0] -eq 239 -and $Bytes[1] -eq 187 -and $Bytes[2] -eq 191) -or
      [Array]::IndexOf($Bytes, [byte]0) -ge 0 -or
      [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Bytes)).ToLowerInvariant() -cne $ExpectedSha256) {
    throw 'The child build-environment contract has invalid bytes or a mismatched pinned SHA-256.'
  }
  $text = [Text.UTF8Encoding]::new($false, $true).GetString($Bytes)
  $document = [Text.Json.JsonDocument]::Parse($text)
  try {
    $root = $document.RootElement
    if ($root.ValueKind -ne [Text.Json.JsonValueKind]::Object) { throw 'The child build-environment contract must be an object.' }
    $expected = @('schema', 'repoRoot', 'runRoot', 'sourceHead', 'sourceTree', 'sourceCargoHome', 'rustupHome',
      'buildInputContractSha256', 'tools', 'toolHashes', 'environment')
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($property in $root.EnumerateObject()) {
      if (-not $seen.Add($property.Name) -or $property.Name -cnotin $expected) { throw 'The child contract has a duplicate or unknown property.' }
      if ($property.Name -cin @('tools', 'toolHashes', 'environment')) {
        if ($property.Value.ValueKind -ne [Text.Json.JsonValueKind]::Object) { throw 'A child contract map must be an object.' }
        $mapSeen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
        foreach ($entry in $property.Value.EnumerateObject()) {
          if (-not $mapSeen.Add($entry.Name) -or $entry.Value.ValueKind -ne [Text.Json.JsonValueKind]::String -or
              $entry.Name -cnotmatch '^[A-Za-z][A-Za-z0-9_]*$') { throw 'A child contract map has a duplicate, invalid name or non-string value.' }
          if ($property.Name -cne 'environment' -and $entry.Name -cnotin @('Cargo', 'Rustc', 'Node', 'NpmCli', 'Git', 'Pwsh')) {
            throw 'A child contract tool map has an unknown tool.'
          }
        }
        if ($property.Name -cne 'environment' -and $mapSeen.Count -ne 6) { throw 'A child contract tool map is incomplete.' }
      } elseif ($property.Value.ValueKind -ne [Text.Json.JsonValueKind]::String -or
          [string]::IsNullOrWhiteSpace($property.Value.GetString())) { throw 'A child contract field must be one nonempty string.' }
    }
    if ($seen.Count -ne $expected.Count) { throw 'The child build-environment contract is incomplete.' }
    $contract = ConvertFrom-Json -InputObject $text -AsHashtable
    if ($contract.schema -cne 'codehangar/child-build-environment/1' -or
        $contract.sourceHead -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
        $contract.sourceTree -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$' -or
        $contract.buildInputContractSha256 -cnotmatch '^[0-9a-f]{64}$') { throw 'The child contract schema or source/input identity is invalid.' }
    foreach ($hash in $contract.toolHashes.Values) {
      if ($hash -cnotmatch '^[0-9a-f]{64}$') { throw 'A child contract tool hash is invalid.' }
    }
    return $contract
  } finally { $document.Dispose() }
}

function New-CodeHangarChildBuildEnvironmentContract {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)]$Snapshot,
    [Parameter(Mandatory = $true)][string]$SourceHead,
    [Parameter(Mandatory = $true)][string]$SourceTree
  )
  if ($script:CodeHangarReleaseBuildInputCustody -ne $Custody -or $Custody.Closed) {
    throw 'Only the active live parent custody may create a child environment contract.'
  }
  [void](Assert-CodeHangarBuildInputEvidence -Evidence $Custody.Evidence -Label 'The child environment contract parent evidence')
  if ($null -ne $Custody.ChildEnvironmentContract) { throw 'The parent already owns a child environment contract.' }
  $tools = [ordered]@{}
  $hashes = [ordered]@{}
  foreach ($name in @('Cargo', 'Rustc', 'Node', 'NpmCli', 'Git', 'Pwsh')) {
    $path = if ($name -ceq 'Pwsh') { [string]$Custody.ToolchainCustody.Pwsh } else { [string]$Custody.Toolchain.$name }
    $tools[$name] = $path
    $hashes[$name] = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
  }
  $contract = [ordered]@{
    schema = 'codehangar/child-build-environment/1'
    repoRoot = [IO.Path]::GetFullPath([string]$Snapshot.RepoRoot)
    runRoot = [IO.Path]::GetFullPath([string]$Snapshot.RunRoot)
    sourceHead = $SourceHead
    sourceTree = $SourceTree
    sourceCargoHome = [string]$Custody.SourceCargoHome
    rustupHome = [string]$Custody.Toolchain.RustupHome
    buildInputContractSha256 = [string]$Custody.Evidence.contract_sha256
    tools = $tools
    toolHashes = $hashes
    environment = $Custody.BoundEnvironment
  }
  $bytes = [Text.UTF8Encoding]::new($false).GetBytes(($contract | ConvertTo-Json -Depth 5 -Compress) + "`n")
  $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
  [void](Read-CodeHangarChildBuildEnvironmentDocument -Bytes $bytes -ExpectedSha256 $hash)
  $path = Join-Path $Snapshot.RunRoot 'child-build-environment.json'
  Assert-FixedLocalPathChain -Path $path -Label 'The new child environment contract'
  $stream = [IO.FileStream]::new($path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
  try { $stream.Write($bytes, 0, $bytes.Length); $stream.Flush($true) } finally { $stream.Dispose() }
  $lock = $null
  try {
    $lock = Open-ReleaseArtifactReadLock -Path $path -Label 'The parent-held child environment contract'
    $prior = @{}
    foreach ($name in @('CODE_HANGAR_BUILD_ENVIRONMENT_CONTRACT_PATH', 'CODE_HANGAR_BUILD_ENVIRONMENT_CONTRACT_SHA256')) {
      $prior[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
    }
    $Custody.ChildEnvironmentContract = [pscustomobject]@{ Path = $path; Sha256 = $hash; Stream = $lock; Prior = $prior }
    $env:CODE_HANGAR_BUILD_ENVIRONMENT_CONTRACT_PATH = $path
    $env:CODE_HANGAR_BUILD_ENVIRONMENT_CONTRACT_SHA256 = $hash
    $lock = $null
  } finally { if ($null -ne $lock) { $lock.Dispose() } }
}

function Get-CodeHangarVerifiedChildBuildEnvironment {
  # The transport locates hash-pinned data. It never supplies an active custody object.
  # Tools and the complete environment are independently derived before this view is accepted.
  if ($script:CodeHangarChildBuildEnvironmentDiscovery) { return $null }
  if ($null -ne $script:CodeHangarVerifiedChildBuildEnvironment) {
    $view = $script:CodeHangarVerifiedChildBuildEnvironment
    if (-not $view.Stream.CanRead -or
        [string]$env:CODE_HANGAR_BUILD_ENVIRONMENT_CONTRACT_PATH -cne $view.Path -or
        [string]$env:CODE_HANGAR_BUILD_ENVIRONMENT_CONTRACT_SHA256 -cne $view.Sha256) {
      throw 'The verified child environment lost its contract lock or transport binding.'
    }
    return $view
  }
  $path = [Environment]::GetEnvironmentVariable('CODE_HANGAR_BUILD_ENVIRONMENT_CONTRACT_PATH', 'Process')
  $hash = [Environment]::GetEnvironmentVariable('CODE_HANGAR_BUILD_ENVIRONMENT_CONTRACT_SHA256', 'Process')
  if ($null -eq $path -and $null -eq $hash) { return $null }
  if ([string]::IsNullOrWhiteSpace($path) -or -not [IO.Path]::IsPathFullyQualified($path) -or $hash -cnotmatch '^[0-9a-f]{64}$') {
    throw 'The child build-environment transport is incomplete or invalid.'
  }
  $lock = Open-ReleaseArtifactReadLock -Path $path -Label 'The child build-environment contract'
  try {
    if ($lock.Length -le 0 -or $lock.Length -gt 65536) { throw 'The child build-environment contract size is invalid.' }
    $bytes = [byte[]]::new([int]$lock.Length)
    $lock.Position = 0
    $lock.ReadExactly($bytes)
    $contract = Read-CodeHangarChildBuildEnvironmentDocument -Bytes $bytes -ExpectedSha256 $hash
    foreach ($candidate in @($contract.repoRoot, $contract.runRoot, $contract.sourceCargoHome, $contract.rustupHome) + @($contract.tools.Values)) {
      if (-not [IO.Path]::IsPathFullyQualified([string]$candidate)) { throw 'A child contract path is not an absolute path.' }
    }
    $repoRoot = [IO.Path]::GetFullPath((Split-Path -Parent $script:CodeHangarPackagingScriptsRoot))
    $runRoot = [IO.Path]::GetFullPath([string]$contract.runRoot)
    if (-not [string]::Equals([string]$contract.repoRoot, $repoRoot, [StringComparison]::OrdinalIgnoreCase) -or
        -not [string]::Equals([IO.Path]::GetDirectoryName($repoRoot), $runRoot, [StringComparison]::OrdinalIgnoreCase) -or
        [IO.Path]::GetFileName($runRoot) -cnotmatch '^ch-rs-[0-9a-f]{32}$' -or
        -not [string]::Equals([IO.Path]::GetFullPath($path), (Join-Path $runRoot 'child-build-environment.json'), [StringComparison]::OrdinalIgnoreCase)) {
      throw 'The child contract is outside its exact source snapshot and run root.'
    }
    foreach ($directory in @($repoRoot, $runRoot, (Join-Path $runRoot 'cargo-home'), (Join-Path $runRoot 'temp'),
        (Join-Path $runRoot 'npm-runtime-cache'), (Join-Path $runRoot 'local-app-data'), (Join-Path $runRoot 'npm-config'))) {
      Assert-FixedLocalPathChain -Path $directory -Label 'An existing child environment directory' -RequireExisting
      if (-not (Get-Item -LiteralPath $directory -Force).PSIsContainer) { throw 'A child environment directory is not a directory.' }
    }
    foreach ($name in @('user.npmrc', 'global.npmrc')) {
      $configPath = Join-Path (Join-Path $runRoot 'npm-config') $name
      [void](Assert-RegularReleaseFile -Path $configPath -Label 'An inert child npm configuration')
      if ([IO.File]::ReadAllText($configPath, [Text.UTF8Encoding]::new($false, $true)) -cne "# Code Hangar isolated release configuration`n") {
        throw 'A child npm configuration is not the exact inert configuration.'
      }
    }
    $inherited = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($entry in ([Environment]::GetEnvironmentVariables()).GetEnumerator()) {
      $inherited[[string]$entry.Key] = [string]$entry.Value
    }
    $prior = @{}
    $script:CodeHangarChildBuildEnvironmentDiscovery = $true
    try {
      # Discover under the same empty override policy as an ordinary release invocation.
      foreach ($entry in $inherited.GetEnumerator()) {
        $name = [string]$entry.Key
        if ($name -match '^(RUST|CC$|CXX$|AR$|CL$|LINK$|CFLAGS$|CXXFLAGS$|CPPFLAGS$|LDFLAGS$|INCLUDE$|LIB$|LIBPATH$|RC$|VCINSTALLDIR$|VCToolsInstallDir$|WindowsSdkDir$|WindowsSDKVersion$|UniversalCRTSdkDir$|UCRTVersion$|CARGO_BUILD_RUSTC|CARGO_ENCODED_RUSTFLAGS$|CARGO_PROFILE_|CARGO_TARGET_.+_(RUSTFLAGS|LINKER|RUNNER)$|(CC|CXX|AR)_)' -or
            $name -cin @('CARGO_HOME', 'RUSTUP_HOME')) {
          $prior[$name] = [string]$entry.Value
          [Environment]::SetEnvironmentVariable($name, $null, 'Process')
        }
      }
      $cargo = Resolve-CodeHangarReleaseExecutable -Name 'cargo' -RepoRoot $repoRoot
      $sourceCargoHome = [IO.Path]::GetDirectoryName([IO.Path]::GetDirectoryName($cargo))
      if (-not [string]::Equals($sourceCargoHome, [string]$contract.sourceCargoHome, [StringComparison]::OrdinalIgnoreCase)) {
        throw 'The child source Cargo home differs from the independently resolved executable owner.'
      }
      $env:CARGO_HOME = $sourceCargoHome
      $env:RUSTUP_HOME = [string]$contract.rustupHome
      $toolchain = Get-CodeHangarReleaseToolchain -RepoRoot $repoRoot
      $pwsh = Resolve-CodeHangarReleaseExecutable -Name 'pwsh' -RepoRoot $repoRoot -RequireAuthenticode
      foreach ($name in @('Cargo', 'Rustc', 'Node', 'NpmCli', 'Git', 'Pwsh')) {
        $actual = if ($name -ceq 'Pwsh') { $pwsh } else { [string]$toolchain.$name }
        if (-not [string]::Equals($actual, [string]$contract.tools[$name], [StringComparison]::OrdinalIgnoreCase) -or
            (Get-FileHash -LiteralPath $actual -Algorithm SHA256).Hash.ToLowerInvariant() -cne [string]$contract.toolHashes[$name]) {
          throw 'A child tool differs from the independently resolved hash-pinned selection.'
        }
      }
      $rust = Get-CodeHangarRustSysrootSelection -Toolchain $toolchain
      $native = Get-CodeHangarNativeBuildSelection
      $expected = New-CodeHangarBoundBuildEnvironment -Toolchain $toolchain -ToolchainCustody ([pscustomobject]@{ Pwsh = $pwsh }) `
        -RustSelection $rust -NativeSelection $native -IsolatedCargoHome (Join-Path $runRoot 'cargo-home') `
        -IsolatedTargetDirectory (Join-Path $repoRoot 'target') -IsolatedRunRoot $runRoot `
        -NpmUserConfig (Join-Path $runRoot 'npm-config\user.npmrc') -NpmGlobalConfig (Join-Path $runRoot 'npm-config\global.npmrc')
      if ($expected.Count -ne $contract.environment.Count) { throw 'The child contract environment has extra or missing entries.' }
      foreach ($entry in $expected.GetEnumerator()) {
        if (-not $contract.environment.Contains($entry.Key) -or
            -not [string]::Equals([string]$contract.environment[$entry.Key], $entry.Value, [StringComparison]::Ordinal) -or
            -not [string]::Equals([string]$inherited[$entry.Key], $entry.Value, [StringComparison]::Ordinal)) {
          throw "The child environment differs from its independently derived contract: $($entry.Key)"
        }
      }
      foreach ($query in @(@('rev-parse', 'HEAD'), @('show', '-s', '--format=%T', 'HEAD'))) {
        $result = Invoke-CodeHangarGit -RepoRoot $repoRoot -GitExecutable $toolchain.Git -Arguments $query
        $identity = if ($query[0] -ceq 'rev-parse') { $contract.sourceHead } else { $contract.sourceTree }
        if ($result.ExitCode -ne 0 -or $result.Stdout.Trim() -cne $identity) { throw 'The child source commit or tree differs from the parent contract.' }
      }
    } finally {
      [Environment]::SetEnvironmentVariable('CARGO_HOME', $null, 'Process')
      [Environment]::SetEnvironmentVariable('RUSTUP_HOME', $null, 'Process')
      foreach ($entry in $prior.GetEnumerator()) { [Environment]::SetEnvironmentVariable($entry.Key, $entry.Value, 'Process') }
      $script:CodeHangarChildBuildEnvironmentDiscovery = $false
    }
    $script:CodeHangarVerifiedChildBuildEnvironment = [pscustomobject]@{
      BoundEnvironment = $expected; SourceCargoHome = $sourceCargoHome; IsolatedCargoHome = (Join-Path $runRoot 'cargo-home')
      BuildInputContractSha256 = [string]$contract.buildInputContractSha256; Path = $path; Sha256 = $hash; Stream = $lock
    }
    $lock = $null
    return $script:CodeHangarVerifiedChildBuildEnvironment
  } finally { if ($null -ne $lock) { $lock.Dispose() } }
}

function Initialize-CodeHangarReleaseBuildInputCustody {
  param(
    [Parameter(Mandatory = $true)]$Snapshot,
    [Parameter(Mandatory = $true)]$Toolchain,
    [Parameter(Mandatory = $true)]$ToolchainCustody,
    [switch]$DeferFullVerification
  )

  if ($null -ne $script:CodeHangarReleaseBuildInputCustody) {
    throw 'Release build-input custody is already active.'
  }
  $rustSysroot = $null
  $msvc = $null
  $windowsSdk = $null
  $ambientCargo = $null
  $cargoCache = $null
  $cargoIndex = $null
  $cargoSource = $null
  $ambientNsis = $null
  $nsis = $null
  $cargoConfigCustody = $null
  $context = $null
  try {
    [void](Assert-CodeHangarReleaseToolchainCustodyState `
        -Custody $ToolchainCustody `
        -Toolchain $Toolchain `
        -SkipRuntimeClosureRehash:$DeferFullVerification `
        -Label 'The pre-build release toolchain and runtime closure')
    if ($null -eq $Snapshot.DependencyCustody -or $null -eq $Snapshot.NpmConfigCustody -or
        [string]::IsNullOrWhiteSpace([string]$Snapshot.NpmUserConfig) -or
        [string]::IsNullOrWhiteSpace([string]$Snapshot.NpmGlobalConfig)) {
      throw 'Release build-input custody requires the dependency tree and inert npm configuration to already be locked.'
    }
    if (-not $DeferFullVerification) {
      [void](Assert-CodeHangarReleaseDependencyTreeCustodyState `
        -Custody $Snapshot.DependencyCustody `
        -Label 'The pre-build isolated dependency tree')
    }
    [void](Assert-CodeHangarExactFileCustodyState `
      -Custody $Snapshot.NpmConfigCustody `
      -Label 'The pre-build isolated npm configuration')
    $isolatedTargetDirectory = [System.IO.Path]::GetFullPath((Join-Path $Snapshot.RepoRoot 'target'))
    if (Test-Path -LiteralPath $isolatedTargetDirectory) {
      throw 'The fresh release source snapshot already contains a reusable Cargo target directory.'
    }
    $rustSelection = Get-CodeHangarRustSysrootSelection -Toolchain $Toolchain
    $nativeSelection = Get-CodeHangarNativeBuildSelection
    $rustSysroot = Open-CodeHangarImmutableBuildTreeCustody `
      -DeferFullVerification:$DeferFullVerification `
      -Roots @([pscustomobject]@{ Prefix = 'rust-sysroot'; Root = $rustSelection.Sysroot }) `
      -Schema 'codehangar/rust-sysroot-inputs/1' `
      -Label 'The selected Rust sysroot'
    $msvc = Open-CodeHangarImmutableBuildTreeCustody `
      -DeferFullVerification:$DeferFullVerification `
      -Roots @(
        [pscustomobject]@{ Prefix = 'msvc-bin'; Root = $nativeSelection.VcBin },
        [pscustomobject]@{ Prefix = 'msvc-include'; Root = $nativeSelection.VcInclude },
        [pscustomobject]@{ Prefix = 'msvc-lib'; Root = $nativeSelection.VcLib }
      ) `
      -Schema 'codehangar/msvc-build-inputs/1' `
      -Label 'The selected MSVC compiler and linker inputs'
    $sdkRoots = [System.Collections.Generic.List[object]]::new()
    $sdkRoots.Add([pscustomobject]@{ Prefix = 'sdk-bin'; Root = $nativeSelection.SdkBin })
    $index = 0
    foreach ($root in $nativeSelection.SdkIncludeRoots) {
      $sdkRoots.Add([pscustomobject]@{ Prefix = "sdk-include-$index"; Root = $root })
      $index++
    }
    $index = 0
    foreach ($root in $nativeSelection.SdkLibRoots) {
      $sdkRoots.Add([pscustomobject]@{ Prefix = "sdk-lib-$index"; Root = $root })
      $index++
    }
    $windowsSdk = Open-CodeHangarImmutableBuildTreeCustody `
      -DeferFullVerification:$DeferFullVerification `
      -Roots @($sdkRoots) `
      -Schema 'codehangar/windows-sdk-build-inputs/1' `
      -Label 'The selected Windows SDK inputs'

    [void](Get-ValidatedNsisCompiler)
    $sourceNsisRoot = [System.IO.Path]::GetFullPath((Join-Path $env:LOCALAPPDATA 'tauri\NSIS'))
    $ambientNsis = Open-CodeHangarImmutableBuildTreeCustody `
      -DeferFullVerification:$DeferFullVerification `
      -Roots @([pscustomobject]@{ Prefix = 'nsis'; Root = $sourceNsisRoot }) `
      -Schema 'codehangar/ambient-nsis-inputs/1' `
      -Label 'The selected Tauri NSIS toolchain'
    $isolatedLocalAppData = Join-Path $Snapshot.RunRoot 'local-app-data'
    $isolatedNsisRoot = Join-Path $isolatedLocalAppData 'tauri\NSIS'
    [void][System.IO.Directory]::CreateDirectory($isolatedNsisRoot)
    Assert-FixedLocalPathChain -Path $isolatedNsisRoot -Label 'The isolated Tauri NSIS toolchain root' -RequireExisting
    foreach ($entry in @($ambientNsis.FileSet.Entries)) {
      $identity = [string]$entry.Identity
      if (-not $identity.StartsWith('nsis/', [System.StringComparison]::Ordinal)) {
        throw 'The selected Tauri NSIS toolchain produced an unexpected custody identity.'
      }
      [void](Copy-CodeHangarLockedBuildInput `
        -Entry $entry `
        -DestinationPath (Join-Path $isolatedNsisRoot $identity.Substring(5).Replace('/', '\')) `
        -Label "The isolated NSIS input $identity" `
        -AllowEmpty:([bool]$ambientNsis.FileSet.AllowEmpty))
    }
    $nsis = Open-CodeHangarImmutableBuildTreeCustody `
      -DeferFullVerification:$DeferFullVerification `
      -Roots @([pscustomobject]@{ Prefix = 'nsis'; Root = $isolatedNsisRoot }) `
      -Schema 'codehangar/isolated-nsis-inputs/1' `
      -Label 'The isolated Tauri NSIS toolchain'
    Close-CodeHangarImmutableBuildTreeCustody -Custody $ambientNsis
    $ambientNsis = $null

    $cargoLockPath = Join-Path $Snapshot.RepoRoot 'Cargo.lock'
    $ambientCargo = Open-CodeHangarAmbientCargoInputCustody `
      -DeferFullVerification:$DeferFullVerification `
      -CargoLockPath $cargoLockPath `
      -SourceCargoHome $Toolchain.CargoHome
    $isolatedCargoHome = Join-Path $Snapshot.RunRoot 'cargo-home'
    if (Test-Path -LiteralPath $isolatedCargoHome) {
      throw 'The isolated release Cargo home already exists.'
    }
    [void][System.IO.Directory]::CreateDirectory($isolatedCargoHome)
    Assert-FixedLocalPathChain -Path $isolatedCargoHome -Label 'The isolated release Cargo home' -RequireExisting
    foreach ($entry in $ambientCargo.Custody.Entries) {
      $destination = Join-Path $isolatedCargoHome ([string]$entry.Identity).Replace('/', '\')
      [void](Copy-CodeHangarLockedBuildInput `
        -Entry $entry `
        -DestinationPath $destination `
        -Label "The isolated Cargo input $($entry.Identity)" `
        -AllowEmpty:([bool]$ambientCargo.Custody.AllowEmpty))
    }

    $boundEnvironment = New-CodeHangarBoundBuildEnvironment `
      -Toolchain $Toolchain `
      -ToolchainCustody $ToolchainCustody `
      -RustSelection $rustSelection `
      -NativeSelection $nativeSelection `
      -IsolatedCargoHome $isolatedCargoHome `
      -IsolatedTargetDirectory $isolatedTargetDirectory `
      -IsolatedRunRoot $Snapshot.RunRoot `
      -NpmUserConfig $Snapshot.NpmUserConfig `
      -NpmGlobalConfig $Snapshot.NpmGlobalConfig
    $priorBoundEnvironment = @{}
    foreach ($name in $boundEnvironment.Keys) {
      $priorBoundEnvironment[[string]$name] = [pscustomobject]@{
        Exists = Test-Path -LiteralPath "Env:$([string]$name)"
        Value = [System.Environment]::GetEnvironmentVariable([string]$name, 'Process')
      }
    }
    $context = [pscustomobject]@{
      SnapshotRepoRoot = [System.IO.Path]::GetFullPath([string]$Snapshot.RepoRoot)
      Toolchain = $Toolchain
      ToolchainCustody = $ToolchainCustody
      SourceCargoHome = [string]$Toolchain.CargoHome
      IsolatedCargoHome = $isolatedCargoHome
      RustSelection = $rustSelection
      NativeSelection = $nativeSelection
      RustSysroot = $rustSysroot
      Msvc = $msvc
      WindowsSdk = $windowsSdk
      Nsis = $nsis
      DependencyCustody = $Snapshot.DependencyCustody
      DependencyTree = $Snapshot.DependencyTree
      NpmConfigCustody = $Snapshot.NpmConfigCustody
      IsolatedTargetDirectory = $isolatedTargetDirectory
      CargoCache = $null
      CargoIndex = $null
      CargoSource = $null
      CargoConfigCustody = $null
      BoundEnvironment = $boundEnvironment
      PriorEnvironment = $priorBoundEnvironment
      ChildEnvironmentContract = $null
      Evidence = $null
      Closed = $false
    }
    $script:CodeHangarReleaseBuildInputCustody = $context
    foreach ($pair in $boundEnvironment.GetEnumerator()) {
      Set-Item -LiteralPath "Env:$([string]$pair.Key)" -Value ([string]$pair.Value)
    }
    $confirmedSysroot = Invoke-CodeHangarReleaseToolText `
      -FilePath $rustSelection.Rustc `
      -Arguments @('--print', 'sysroot') `
      -Label 'the exact selected rustc sysroot confirmation'
    if (-not ([System.IO.Path]::GetFullPath($confirmedSysroot)).Equals(
        [System.IO.Path]::GetFullPath($rustSelection.Sysroot),
        [System.StringComparison]::OrdinalIgnoreCase
      )) {
      throw 'The exact selected rustc did not confirm the custody-bound sysroot.'
    }
    $cargoConfigCustody = Open-CodeHangarCargoConfigChainCustody `
      -RepoRoot $Snapshot.RepoRoot `
      -CargoHome $isolatedCargoHome
    $context.CargoConfigCustody = $cargoConfigCustody

    Push-Location $Snapshot.RepoRoot
    try {
      Invoke-CheckedExternalCommand `
        -FilePath $rustSelection.Cargo `
        -Arguments @('metadata', '--format-version', '1', '--locked', '--offline', '--all-features', '--filter-platform', 'x86_64-pc-windows-msvc') `
        -FailureLabel 'The isolated Cargo source materialization' `
        -SuppressStandardOutput
    } finally {
      Pop-Location
    }
    [void](Assert-CodeHangarCargoConfigChainCustodyState `
      -Custody $cargoConfigCustody `
      -Label 'The Cargo configuration chain after isolated registry materialization')

    $registryName = [string]$ambientCargo.RegistryName
    $cacheRoot = Join-Path $isolatedCargoHome "registry\cache\$registryName"
    $indexRoot = Join-Path $isolatedCargoHome "registry\index\$registryName"
    $sourceRoot = Join-Path $isolatedCargoHome "registry\src\$registryName"
    $sourceDirectories = @(Get-ChildItem -LiteralPath $sourceRoot -Directory -Force -ErrorAction Stop)
    $packageIds = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    foreach ($package in $ambientCargo.Packages) { [void]$packageIds.Add([string]$package.Id) }
    if ($sourceDirectories.Count -le 0) { throw 'Cargo metadata materialized no isolated registry source directories.' }
    foreach ($directory in $sourceDirectories) {
      if (-not $packageIds.Contains($directory.Name)) {
        throw "The isolated Cargo source tree contains a package outside Cargo.lock: $($directory.Name)"
      }
    }
    $cargoCache = Open-CodeHangarImmutableBuildTreeCustody `
      -DeferFullVerification:$DeferFullVerification `
      -Roots @([pscustomobject]@{ Prefix = 'cargo-cache'; Root = $cacheRoot }) `
      -Schema 'codehangar/isolated-cargo-cache/1' `
      -Label 'The isolated Cargo archive cache'
    $context.CargoCache = $cargoCache
    $cargoIndex = Open-CodeHangarImmutableBuildTreeCustody `
      -DeferFullVerification:$DeferFullVerification `
      -Roots @([pscustomobject]@{ Prefix = 'cargo-index'; Root = $indexRoot }) `
      -Schema 'codehangar/isolated-cargo-index/1' `
      -Label 'The isolated Cargo sparse index'
    $context.CargoIndex = $cargoIndex
    $cargoSource = Open-CodeHangarImmutableBuildTreeCustody `
      -DeferFullVerification:$DeferFullVerification `
      -Roots @([pscustomobject]@{ Prefix = 'cargo-source'; Root = $sourceRoot }) `
      -Schema 'codehangar/isolated-cargo-source/1' `
      -Label 'The isolated Cargo source tree'
    $context.CargoSource = $cargoSource
    Close-CodeHangarBuildFileSetCustody -Custody $ambientCargo.Custody
    $ambientCargo = $null
    $context.Evidence = Get-CodeHangarBuildInputEvidence -Custody $context
    [void](Assert-CodeHangarBuildInputEvidence -Evidence $context.Evidence -Label 'The release build-input evidence')
    if (-not $DeferFullVerification) {
      [void](Assert-CodeHangarReleaseBuildInputCustodyState -Custody $context -Label 'The initialized release build inputs')
    }
    return $context
  } catch {
    if ($null -ne $context) {
      Close-CodeHangarReleaseBuildInputCustody -Custody $context
      $cargoSource = $null
      $cargoIndex = $null
      $cargoCache = $null
      $cargoConfigCustody = $null
      $nsis = $null
      $windowsSdk = $null
      $msvc = $null
      $rustSysroot = $null
    }
    Close-CodeHangarImmutableBuildTreeCustody -Custody $cargoSource
    Close-CodeHangarImmutableBuildTreeCustody -Custody $cargoIndex
    Close-CodeHangarImmutableBuildTreeCustody -Custody $cargoCache
    if ($null -ne $ambientCargo) { Close-CodeHangarBuildFileSetCustody -Custody $ambientCargo.Custody }
    Close-CodeHangarImmutableBuildTreeCustody -Custody $ambientNsis
    Close-CodeHangarImmutableBuildTreeCustody -Custody $nsis
    Close-CodeHangarCargoConfigChainCustody -Custody $cargoConfigCustody
    Close-CodeHangarImmutableBuildTreeCustody -Custody $windowsSdk
    Close-CodeHangarImmutableBuildTreeCustody -Custody $msvc
    Close-CodeHangarImmutableBuildTreeCustody -Custody $rustSysroot
    $script:CodeHangarReleaseBuildInputCustody = $null
    throw
  }
}

function Assert-CodeHangarReleaseBuildInputCustodyState {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)][string]$Label
  )

  if ($script:CodeHangarReleaseBuildInputCustody -ne $Custody) {
    throw "$Label is not the active release build-input custody contract."
  }
  if ($null -ne $Custody.ChildEnvironmentContract) {
    $childContract = $Custody.ChildEnvironmentContract
    if (-not $childContract.Stream.CanRead -or
        (Get-LockedStreamSha256 -Stream $childContract.Stream).ToLowerInvariant() -cne $childContract.Sha256 -or
        [string]$env:CODE_HANGAR_BUILD_ENVIRONMENT_CONTRACT_PATH -cne $childContract.Path -or
        [string]$env:CODE_HANGAR_BUILD_ENVIRONMENT_CONTRACT_SHA256 -cne $childContract.Sha256) {
      throw "$Label child environment contract changed or lost its continuously held parent lock."
    }
  }
  [void](Assert-CodeHangarReleaseToolchainCustodyState `
      -Custody $Custody.ToolchainCustody `
      -Toolchain $Custody.Toolchain `
      -Label "$Label release toolchain and runtime closure")
  foreach ($pair in $Custody.BoundEnvironment.GetEnumerator()) {
    $actual = [System.Environment]::GetEnvironmentVariable([string]$pair.Key, 'Process')
    if (-not [string]::Equals($actual, [string]$pair.Value, [System.StringComparison]::Ordinal)) {
      throw "$Label environment changed: $([string]$pair.Key)"
    }
  }
  [void](Assert-CodeHangarImmutableBuildTreeCustodyState -Custody $Custody.CargoCache -Label "$Label Cargo cache")
  [void](Assert-CodeHangarImmutableBuildTreeCustodyState -Custody $Custody.CargoIndex -Label "$Label Cargo index")
  [void](Assert-CodeHangarImmutableBuildTreeCustodyState -Custody $Custody.CargoSource -Label "$Label Cargo source")
  [void](Assert-CodeHangarImmutableBuildTreeCustodyState -Custody $Custody.RustSysroot -Label "$Label Rust sysroot")
  [void](Assert-CodeHangarImmutableBuildTreeCustodyState -Custody $Custody.Msvc -Label "$Label MSVC inputs")
  [void](Assert-CodeHangarImmutableBuildTreeCustodyState -Custody $Custody.WindowsSdk -Label "$Label Windows SDK inputs")
  [void](Assert-CodeHangarImmutableBuildTreeCustodyState -Custody $Custody.Nsis -Label "$Label NSIS inputs")
  [void](Assert-CodeHangarReleaseDependencyTreeCustodyState -Custody $Custody.DependencyCustody -Label "$Label dependency tree")
  [void](Assert-CodeHangarExactFileCustodyState -Custody $Custody.NpmConfigCustody -Label "$Label npm configuration")
  if (Test-Path -LiteralPath $Custody.IsolatedTargetDirectory -PathType Container) {
    Assert-FixedLocalPathChain -Path $Custody.IsolatedTargetDirectory -Label "$Label isolated target" -RequireExisting
  }
  [void](Assert-CodeHangarCargoConfigChainCustodyState -Custody $Custody.CargoConfigCustody -Label "$Label Cargo configuration chain")
  $currentEvidence = Get-CodeHangarBuildInputEvidence -Custody $Custody
  [void](Assert-CodeHangarBuildInputEvidence -Evidence $currentEvidence -Label "$Label evidence")
  if ([string]$currentEvidence.contract_sha256 -cne [string]$Custody.Evidence.contract_sha256) {
    throw "$Label canonical inventory contract changed."
  }
  return $true
}

function Close-CodeHangarReleaseBuildInputCustody {
  param($Custody)
  if ($null -eq $Custody) { return }
  if ($Custody.PSObject.Properties.Name -contains 'Closed' -and [bool]$Custody.Closed) { return }
  if ($Custody.PSObject.Properties.Name -contains 'ChildEnvironmentContract' -and $null -ne $Custody.ChildEnvironmentContract) {
    $childContract = $Custody.ChildEnvironmentContract
    $childContract.Stream.Dispose()
    [IO.File]::Delete($childContract.Path)
    foreach ($entry in $childContract.Prior.GetEnumerator()) { [Environment]::SetEnvironmentVariable($entry.Key, $entry.Value, 'Process') }
    $Custody.ChildEnvironmentContract = $null
  }
  Close-CodeHangarImmutableBuildTreeCustody -Custody $Custody.CargoSource
  Close-CodeHangarImmutableBuildTreeCustody -Custody $Custody.CargoIndex
  Close-CodeHangarImmutableBuildTreeCustody -Custody $Custody.CargoCache
  Close-CodeHangarCargoConfigChainCustody -Custody $Custody.CargoConfigCustody
  Close-CodeHangarImmutableBuildTreeCustody -Custody $Custody.Nsis
  Close-CodeHangarImmutableBuildTreeCustody -Custody $Custody.WindowsSdk
  Close-CodeHangarImmutableBuildTreeCustody -Custody $Custody.Msvc
  Close-CodeHangarImmutableBuildTreeCustody -Custody $Custody.RustSysroot
  if ($script:CodeHangarReleaseBuildInputCustody -eq $Custody) {
    $script:CodeHangarReleaseBuildInputCustody = $null
  }
  if ($null -ne $Custody.PriorEnvironment) {
    foreach ($name in $Custody.BoundEnvironment.Keys) {
      $prior = $Custody.PriorEnvironment[[string]$name]
      if ($null -ne $prior -and [bool]$prior.Exists) {
        Set-Item -LiteralPath "Env:$([string]$name)" -Value ([string]$prior.Value)
      } else {
        Remove-Item -LiteralPath "Env:$([string]$name)" -ErrorAction SilentlyContinue
      }
    }
  }
  if ($Custody.PSObject.Properties.Name -contains 'Closed') { $Custody.Closed = $true }
}

function New-CodeHangarGeneratedPackagingInputEvidence {
  param([Parameter(Mandatory = $true)]$Custody)

  $byName = @{}
  foreach ($entry in @($Custody.Entries)) { $byName[[string]$entry.Name] = $entry }
  if ($byName.Count -ne 2 -or $null -eq $byName.nsis_hook -or $null -eq $byName.tauri_override) {
    throw 'Generated packaging input custody must contain exactly the NSIS hook and Tauri override.'
  }
  $body = [ordered]@{
    schema = 'codehangar/generated-packaging-inputs/1'
    nsis_hook = [ordered]@{
      file_name = 'codehangar-pinned-webview2.nsh'
      length = [long]$byName.nsis_hook.Length
      sha256 = [string]$byName.nsis_hook.Sha256
    }
    tauri_override = [ordered]@{
      file_name = 'tauri.webview2.override.json'
      length = [long]$byName.tauri_override.Length
      sha256 = [string]$byName.tauri_override.Sha256
    }
  }
  return [pscustomobject]([ordered]@{
      schema = $body.schema
      nsis_hook = [pscustomobject]$body.nsis_hook
      tauri_override = [pscustomobject]$body.tauri_override
      contract_sha256 = Get-StringSha256 -Value ($body | ConvertTo-Json -Depth 4 -Compress)
    })
}

function Assert-CodeHangarGeneratedPackagingInputEvidence {
  param(
    [Parameter(Mandatory = $true)]$Evidence,
    [Parameter(Mandatory = $true)][string]$Label
  )

  Assert-ExactObjectPropertyNames `
    -Object $Evidence `
    -Expected @('schema', 'nsis_hook', 'tauri_override', 'contract_sha256') `
    -Label $Label
  if ([string]$Evidence.schema -cne 'codehangar/generated-packaging-inputs/1') {
    throw "$Label schema is unsupported."
  }
  foreach ($entry in @(
      [pscustomobject]@{ Name = 'nsis_hook'; FileName = 'codehangar-pinned-webview2.nsh' },
      [pscustomobject]@{ Name = 'tauri_override'; FileName = 'tauri.webview2.override.json' }
    )) {
    $value = $Evidence.($entry.Name)
    Assert-ExactObjectPropertyNames `
      -Object $value `
      -Expected @('file_name', 'length', 'sha256') `
      -Label "$Label $($entry.Name)"
    if ([string]$value.file_name -cne [string]$entry.FileName -or
        [long]$value.length -le 0 -or
        [string]$value.sha256 -cnotmatch '^[0-9a-f]{64}$') {
      throw "$Label $($entry.Name) evidence is invalid."
    }
  }
  $body = [ordered]@{
    schema = [string]$Evidence.schema
    nsis_hook = [ordered]@{
      file_name = [string]$Evidence.nsis_hook.file_name
      length = [long]$Evidence.nsis_hook.length
      sha256 = [string]$Evidence.nsis_hook.sha256
    }
    tauri_override = [ordered]@{
      file_name = [string]$Evidence.tauri_override.file_name
      length = [long]$Evidence.tauri_override.length
      sha256 = [string]$Evidence.tauri_override.sha256
    }
  }
  if ([string]$Evidence.contract_sha256 -cnotmatch '^[0-9a-f]{64}$' -or
      (Get-StringSha256 -Value ($body | ConvertTo-Json -Depth 4 -Compress)) -cne [string]$Evidence.contract_sha256) {
    throw "$Label contract hash is invalid."
  }
  return $true
}

function Open-CodeHangarGeneratedPackagingInputCustody {
  param(
    [Parameter(Mandatory = $true)][string]$HookPath,
    [Parameter(Mandatory = $true)][string]$OverridePath
  )

  if ([System.IO.Path]::GetFileName($HookPath) -cne 'codehangar-pinned-webview2.nsh' -or
      [System.IO.Path]::GetFileName($OverridePath) -cne 'tauri.webview2.override.json') {
    throw 'Generated packaging input custody requires the canonical hook and override file names.'
  }

  $exactFiles = Open-CodeHangarExactFileCustody `
    -Schema 'codehangar/generated-packaging-input-custody/1' `
    -Label 'The generated packaging inputs' `
    -Files @(
      [pscustomobject]@{ Name = 'nsis_hook'; Path = $HookPath; Label = 'The generated NSIS hook' },
      [pscustomobject]@{ Name = 'tauri_override'; Path = $OverridePath; Label = 'The generated Tauri override' }
    )
  try {
    $evidence = New-CodeHangarGeneratedPackagingInputEvidence -Custody $exactFiles
    [void](Assert-CodeHangarGeneratedPackagingInputEvidence -Evidence $evidence -Label 'The generated packaging inputs')
    return [pscustomobject]@{
      ExactFiles = $exactFiles
      Evidence = $evidence
    }
  } catch {
    Close-CodeHangarExactFileCustody -Custody $exactFiles
    throw
  }
}

function Assert-CodeHangarGeneratedPackagingInputCustodyState {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)][string]$Label
  )

  [void](Assert-CodeHangarExactFileCustodyState -Custody $Custody.ExactFiles -Label $Label)
  [void](Assert-CodeHangarGeneratedPackagingInputEvidence -Evidence $Custody.Evidence -Label $Label)
  $current = New-CodeHangarGeneratedPackagingInputEvidence -Custody $Custody.ExactFiles
  if ([string]$current.contract_sha256 -cne [string]$Custody.Evidence.contract_sha256) {
    throw "$Label no longer matches its exact generated-input contract."
  }
  return $true
}

function Close-CodeHangarGeneratedPackagingInputCustody {
  param($Custody)

  if ($null -eq $Custody) { return }
  Close-CodeHangarExactFileCustody -Custody $Custody.ExactFiles
}

function Add-AuthenticodeImageHashRange {
  param(
    [Parameter(Mandatory = $true)][System.IO.Stream]$Stream,
    [Parameter(Mandatory = $true)][System.Security.Cryptography.HashAlgorithm]$Hash,
    [Parameter(Mandatory = $true)][long]$Offset,
    [Parameter(Mandatory = $true)][long]$Length,
    [Parameter(Mandatory = $true)][string]$Label
  )

  if ($Offset -lt 0 -or $Length -lt 0 -or $Offset -gt ($Stream.Length - $Length)) {
    throw "$Label has an invalid Authenticode image-hash range."
  }
  if ($Length -eq 0) { return }
  $Stream.Position = $Offset
  $buffer = [byte[]]::new([Math]::Min(1048576, [int]$Length))
  $remaining = $Length
  while ($remaining -gt 0) {
    $wanted = [int][Math]::Min([long]$buffer.Length, $remaining)
    $read = $Stream.Read($buffer, 0, $wanted)
    if ($read -ne $wanted) { throw "$Label was truncated while computing its Authenticode image digest." }
    [void]$Hash.TransformBlock($buffer, 0, $read, $buffer, 0)
    $remaining -= $read
  }
}

function Get-CodeHangarAuthenticodeImageSha256FromLockedStream {
  param(
    [Parameter(Mandatory = $true)][System.IO.FileStream]$Stream,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $reader = $null
  $sha = $null
  try {
    if (-not $Stream.CanRead -or $Stream.Length -lt 512) { throw "$Label is too small for Authenticode image hashing." }
    $reader = [System.IO.BinaryReader]::new($Stream, [System.Text.Encoding]::UTF8, $true)
    $Stream.Position = 0
    if ($reader.ReadUInt16() -ne 0x5A4D) { throw "$Label has no MZ header." }
    $Stream.Position = 0x3C
    $peOffset = [long]$reader.ReadUInt32()
    if ($peOffset -lt 0x40 -or $peOffset -gt ($Stream.Length - 24)) {
      throw "$Label has an invalid PE header offset."
    }
    $Stream.Position = $peOffset
    if ($reader.ReadUInt32() -ne 0x00004550) { throw "$Label has no PE signature." }
    $Stream.Position = $peOffset + 20
    $optionalHeaderLength = [long]$reader.ReadUInt16()
    $optionalHeaderOffset = $peOffset + 24
    if ($optionalHeaderLength -lt 112 -or $optionalHeaderOffset -gt ($Stream.Length - $optionalHeaderLength)) {
      throw "$Label has an invalid PE optional-header length."
    }
    $Stream.Position = $optionalHeaderOffset
    $optionalMagic = $reader.ReadUInt16()
    if ($optionalMagic -eq 0x10B) {
      $numberOfRvaAndSizesOffset = $optionalHeaderOffset + 92
      $dataDirectoryOffset = $optionalHeaderOffset + 96
    } elseif ($optionalMagic -eq 0x20B) {
      $numberOfRvaAndSizesOffset = $optionalHeaderOffset + 108
      $dataDirectoryOffset = $optionalHeaderOffset + 112
    } else {
      throw "$Label has an unsupported PE optional-header format."
    }
    $checksumOffset = $optionalHeaderOffset + 64
    $certificateDirectoryOffset = $dataDirectoryOffset + (8 * 4)
    $optionalHeaderEnd = $optionalHeaderOffset + $optionalHeaderLength
    if ($checksumOffset -lt $optionalHeaderOffset -or $checksumOffset + 4 -gt $optionalHeaderEnd -or
        $numberOfRvaAndSizesOffset + 4 -gt $optionalHeaderEnd -or
        $certificateDirectoryOffset + 8 -gt $optionalHeaderEnd) {
      throw "$Label has no complete checksum/security-directory fields for Authenticode image hashing."
    }
    $Stream.Position = $numberOfRvaAndSizesOffset
    if ($reader.ReadUInt32() -lt 5) { throw "$Label has no PE security data-directory entry." }
    $Stream.Position = $certificateDirectoryOffset
    $certificateOffset = [long]$reader.ReadUInt32()
    $certificateLength = [long]$reader.ReadUInt32()
    if (($certificateOffset -eq 0) -xor ($certificateLength -eq 0)) {
      throw "$Label has an invalid partial PE certificate-table reference."
    }
    if ($certificateOffset -ne 0) {
      if ($certificateOffset -lt ($certificateDirectoryOffset + 8) -or $certificateLength -lt 8 -or
           $certificateOffset -gt ($Stream.Length - $certificateLength)) {
        throw "$Label has an invalid PE certificate-table range."
      }
    }

    $sha = [System.Security.Cryptography.SHA256]::Create()
    Add-AuthenticodeImageHashRange -Stream $Stream -Hash $sha -Offset 0 -Length $checksumOffset -Label $Label
    Add-AuthenticodeImageHashRange `
      -Stream $Stream `
      -Hash $sha `
      -Offset ($checksumOffset + 4) `
      -Length ($certificateDirectoryOffset - ($checksumOffset + 4)) `
      -Label $Label
    $afterDirectoryOffset = $certificateDirectoryOffset + 8
    if ($certificateOffset -eq 0) {
      Add-AuthenticodeImageHashRange `
        -Stream $Stream `
        -Hash $sha `
        -Offset $afterDirectoryOffset `
        -Length ($Stream.Length - $afterDirectoryOffset) `
        -Label $Label
    } else {
      Add-AuthenticodeImageHashRange `
        -Stream $Stream `
        -Hash $sha `
        -Offset $afterDirectoryOffset `
        -Length ($certificateOffset - $afterDirectoryOffset) `
        -Label $Label
      $afterCertificateOffset = $certificateOffset + $certificateLength
      Add-AuthenticodeImageHashRange `
        -Stream $Stream `
        -Hash $sha `
        -Offset $afterCertificateOffset `
        -Length ($Stream.Length - $afterCertificateOffset) `
        -Label $Label
    }
    [void]$sha.TransformFinalBlock([byte[]]::new(0), 0, 0)
    return (([System.BitConverter]::ToString($sha.Hash)).Replace('-', '')).ToLowerInvariant()
  } finally {
    if ($null -ne $sha) { $sha.Dispose() }
    if ($null -ne $reader) { $reader.Dispose() }
  }
}

function Get-CodeHangarAuthenticodeImageEvidence {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $fullPath = Assert-RegularReleaseFile -Path $Path -Label $Label -RequirePe
  $stream = $null
  try {
    # A single FileShare.Read handle denies concurrent writers/deleters while
    # both the ordinary receipt hash and the Authenticode-stable image digest
    # are derived. Separate opens here would let a file change between them.
    $stream = [System.IO.FileStream]::new(
      $fullPath,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    if ($IsWindows -and @(
        Get-CodeHangarReleasePathStreams -Path $fullPath -Label $Label |
          Where-Object { $_.Stream -cne ':$DATA' }
      ).Count -ne 0) {
      throw "$Label acquired an alternate data stream before its evidence lock: $fullPath"
    }
    $length = [long]$stream.Length
    $sha256 = (Get-LockedStreamSha256 -Stream $stream).ToLowerInvariant()
    $imageSha256 = Get-CodeHangarAuthenticodeImageSha256FromLockedStream -Stream $stream -Label $Label
    if ($stream.Length -ne $length) {
      throw "$Label changed while its Authenticode image evidence was computed: $fullPath"
    }
    return [pscustomobject]@{
      Path = $fullPath
      FileName = [System.IO.Path]::GetFileName($fullPath)
      Length = $length
      Sha256 = $sha256
      ImageSha256 = $imageSha256
    }
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
  }
}

function Get-CodeHangarAuthenticodeImageSha256 {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label
  )

  return (Get-CodeHangarAuthenticodeImageEvidence -Path $Path -Label $Label).ImageSha256
}

function Get-EmbeddedAuthenticodeCms {
  param([Parameter(Mandatory = $true)][System.IO.FileStream]$Stream)

  $reader = [System.IO.BinaryReader]::new($Stream, [System.Text.Encoding]::UTF8, $true)
  try {
    if ($Stream.Length -lt 512) { throw "Pinned WebView2 input is too small to be a PE file." }
    $Stream.Position = 0
    if ($reader.ReadUInt16() -ne 0x5A4D) { throw "Pinned WebView2 input has no MZ header." }
    $Stream.Position = 0x3C
    $peOffset = $reader.ReadUInt32()
    if ($peOffset -lt 0x40 -or $peOffset -gt ($Stream.Length - 256)) {
      throw "Pinned WebView2 input has an invalid PE offset."
    }
    $Stream.Position = $peOffset
    if ($reader.ReadUInt32() -ne 0x00004550) { throw "Pinned WebView2 input has no PE signature." }
    $machine = $reader.ReadUInt16()
    $Stream.Position = $peOffset + 24
    $optionalMagic = $reader.ReadUInt16()
    if ($optionalMagic -eq 0x10B) {
      $dataDirectory = $peOffset + 24 + 96
    } elseif ($optionalMagic -eq 0x20B) {
      $dataDirectory = $peOffset + 24 + 112
    } else {
      throw "Pinned WebView2 input has an unsupported PE optional-header format."
    }
    $Stream.Position = $dataDirectory + 32
    $certificateOffset = $reader.ReadUInt32()
    $certificateSize = $reader.ReadUInt32()
    if ($certificateOffset -le 0 -or $certificateSize -lt 16 -or
        ([long]$certificateOffset + [long]$certificateSize) -gt $Stream.Length) {
      throw "Pinned WebView2 input has no bounded embedded Authenticode table."
    }
    $Stream.Position = $certificateOffset
    $certificateLength = $reader.ReadUInt32()
    $certificateRevision = $reader.ReadUInt16()
    $certificateType = $reader.ReadUInt16()
    if ($certificateLength -lt 16 -or $certificateLength -gt $certificateSize -or
        $certificateRevision -ne 0x0200 -or $certificateType -ne 0x0002) {
      throw "Pinned WebView2 input has an invalid WIN_CERTIFICATE record."
    }
    $cmsBytes = $reader.ReadBytes([int]$certificateLength - 8)
    if ($cmsBytes.Length -ne ([int]$certificateLength - 8)) {
      throw "Pinned WebView2 Authenticode record is truncated."
    }
    return [pscustomobject]@{
      Machine = ("{0:X4}" -f $machine)
      CmsBytes = $cmsBytes
    }
  } finally {
    $Stream.Position = 0
    $reader.Dispose()
  }
}

function Assert-OfflineCertificateChain {
  param(
    [Parameter(Mandatory = $true)][System.Security.Cryptography.X509Certificates.X509Certificate2]$Certificate,
    [Parameter(Mandatory = $true)]$ExtraCertificates,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $chain = [System.Security.Cryptography.X509Certificates.X509Chain]::new()
  try {
    $chain.ChainPolicy.RevocationMode = [System.Security.Cryptography.X509Certificates.X509RevocationMode]::Offline
    $chain.ChainPolicy.RevocationFlag = [System.Security.Cryptography.X509Certificates.X509RevocationFlag]::ExcludeRoot
    $chain.ChainPolicy.VerificationFlags = [System.Security.Cryptography.X509Certificates.X509VerificationFlags]::NoFlag
    $chain.ChainPolicy.DisableCertificateDownloads = $true
    foreach ($extra in $ExtraCertificates) { [void]$chain.ChainPolicy.ExtraStore.Add($extra) }
    if (-not $chain.Build($Certificate)) {
      $statuses = @($chain.ChainStatus | ForEach-Object { "$($_.Status): $($_.StatusInformation.Trim())" })
      throw "$Label does not build a valid offline certificate chain: $($statuses -join '; ')"
    }
  } finally {
    $chain.Dispose()
  }
}

function Assert-PinnedWebView2EvidenceMatchesManifest {
  param(
    [Parameter(Mandatory = $true)]$Evidence,
    [Parameter(Mandatory = $true)]$Manifest
  )
  $comparisons = [ordered]@{
    Length = [long]$Manifest.length
    Sha256 = [string]$Manifest.sha256
    FileVersion = [string]$Manifest.fileVersion
    PeMachine = [string]$Manifest.peMachine
    SignerSubject = [string]$Manifest.signerSubject
    SignerThumbprint = [string]$Manifest.signerThumbprint
    SignerIssuer = [string]$Manifest.signerIssuer
    TimestampThumbprint = [string]$Manifest.timestampThumbprint
  }
  foreach ($entry in $comparisons.GetEnumerator()) {
    if ([string]$Evidence.($entry.Key) -cne [string]$entry.Value) {
      throw "Pinned WebView2 $($entry.Key) does not match the manifest."
    }
  }
}

function Test-PinnedWebView2LockedInput {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][System.IO.FileStream]$Stream,
    [Parameter(Mandatory = $true)]$Manifest
  )

  if ($Stream.Length -ne [long]$Manifest.length) {
    throw "Pinned WebView2 length mismatch: $($Stream.Length), expected $($Manifest.length)."
  }
  $sha256 = Get-LockedStreamSha256 -Stream $Stream
  if ($sha256 -cne [string]$Manifest.sha256) {
    throw "Pinned WebView2 SHA-256 mismatch: $sha256."
  }
  $pe = Get-EmbeddedAuthenticodeCms -Stream $Stream
  if ($pe.Machine -cne [string]$Manifest.peMachine) {
    throw "Pinned WebView2 PE Machine mismatch: $($pe.Machine), expected $($Manifest.peMachine)."
  }
  # Native version/trust APIs need the extended local spelling at the deep
  # staged path, even though the same pinned bytes were read through System.IO.
  $nativeInputPath = if ($IsWindows) { '\\?\' + [IO.Path]::GetFullPath($Path) } else { $Path }
  $fileVersion = [System.Diagnostics.FileVersionInfo]::GetVersionInfo($nativeInputPath).FileVersion
  if ($fileVersion -cne [string]$Manifest.fileVersion) {
    throw "Pinned WebView2 fileVersion mismatch: $fileVersion."
  }

  Add-Type -AssemblyName System.Security.Cryptography.Pkcs
  $cms = [System.Security.Cryptography.Pkcs.SignedCms]::new()
  $cms.Decode($pe.CmsBytes)
  $cms.CheckSignature($true)
  if ($cms.SignerInfos.Count -ne 1) { throw "Pinned WebView2 must have exactly one primary Authenticode signer." }
  $signer = $cms.SignerInfos[0].Certificate
  if ($signer.Subject -cne [string]$Manifest.signerSubject -or
      $signer.Thumbprint -cne [string]$Manifest.signerThumbprint -or
      $signer.Issuer -cne [string]$Manifest.signerIssuer) {
    throw "Pinned WebView2 signer metadata does not match the manifest."
  }
  Assert-OfflineCertificateChain -Certificate $signer -ExtraCertificates $cms.Certificates -Label "Pinned WebView2 signer"

  $timestampAttributes = @($cms.SignerInfos[0].UnsignedAttributes | Where-Object {
      $_.Oid.Value -eq "1.3.6.1.4.1.311.3.3.1"
    })
  if ($timestampAttributes.Count -ne 1 -or $timestampAttributes[0].Values.Count -ne 1) {
    throw "Pinned WebView2 must have exactly one RFC3161 Authenticode timestamp."
  }
  $timestampCms = [System.Security.Cryptography.Pkcs.SignedCms]::new()
  $timestampCms.Decode($timestampAttributes[0].Values[0].RawData)
  $timestampCms.CheckSignature($true)
  if ($timestampCms.SignerInfos.Count -ne 1) { throw "Pinned WebView2 timestamp must have exactly one signer." }
  $timestampSigner = $timestampCms.SignerInfos[0].Certificate
  if ($timestampSigner.Thumbprint -cne [string]$Manifest.timestampThumbprint) {
    throw "Pinned WebView2 timestamp thumbprint does not match the manifest."
  }
  Assert-OfflineCertificateChain -Certificate $timestampSigner -ExtraCertificates $timestampCms.Certificates -Label "Pinned WebView2 timestamp signer"

  if ($null -eq ("CodeHangar.Packaging.OfflineAuthenticode" -as [type])) {
    Add-Type -Path (Join-Path $script:CodeHangarPackagingScriptsRoot "WebView2Authenticode.cs")
  }
  [CodeHangar.Packaging.OfflineAuthenticode]::VerifyFile($nativeInputPath)
  $Stream.Position = 0
  $evidence = [pscustomobject]@{
    Path = $Path
    Length = $Stream.Length
    Sha256 = $sha256
    FileVersion = $fileVersion
    PeMachine = $pe.Machine
    SignerSubject = $signer.Subject
    SignerThumbprint = $signer.Thumbprint
    SignerIssuer = $signer.Issuer
    TimestampThumbprint = $timestampSigner.Thumbprint
  }
  Assert-PinnedWebView2EvidenceMatchesManifest -Evidence $evidence -Manifest $Manifest
  return $evidence
}

function Open-PinnedWebView2Installer {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)]$Manifest,
    [Parameter(Mandatory = $true)][string]$Label
  )

  if (-not [System.IO.Path]::IsPathFullyQualified($Path)) {
    throw "$Label path must be fully qualified, not relative or drive-ambiguous: $Path"
  }
  Assert-FixedLocalPathChain -Path $Path -Label $Label -RequireExisting
  if ([System.IO.Path]::GetFileName($Path) -cne [string]$Manifest.filename) {
    throw "$Label must have the exact manifest filename '$($Manifest.filename)'."
  }
  $item = Get-Item -LiteralPath $Path -Force
  if ($item.PSIsContainer -or (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "$Label must be a regular non-reparse file: $Path"
  }
  $stream = $null
  try {
    $stream = [System.IO.FileStream]::new(
      $item.FullName,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    $evidence = Test-PinnedWebView2LockedInput -Path $item.FullName -Stream $stream -Manifest $Manifest
    return [pscustomobject]@{ Stream = $stream; Evidence = $evidence }
  } catch {
    if ($null -ne $stream) { $stream.Dispose() }
    throw
  }
}

function Assert-SafeNsisLiteralPath {
  param([Parameter(Mandatory = $true)][string]$Path)
  if ($Path -cnotmatch "^[A-Za-z]:\\[A-Za-z0-9 _.\\-]+$" -or $Path -match '[\r\n"$`]') {
    throw "NSIS source/include path contains unsafe quoting or preprocessor characters: $Path"
  }
}

function Get-TauriConfigArguments {
  param(
    [Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition,
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$OverridePath
  )
  if ($Edition -eq "Connector") {
    return @(
      "--config", (Join-Path $RepoRoot "apps\desktop\src-tauri\tauri.connector.conf.json"),
      "--config", (Join-Path $RepoRoot "apps\desktop\src-tauri\tauri.release-connector.conf.json"),
      "--config", $OverridePath
    )
  }
  return @(
    "--config", (Join-Path $RepoRoot "apps\desktop\src-tauri\tauri.release-local.conf.json"),
    "--config", $OverridePath
  )
}

function Get-TauriCompileConfigArguments {
  param(
    [Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition,
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$OverridePath
  )
  # Release overlays name bundle-only sidecars/resources that deliberately do
  # not exist until the post-Authenticode BundleSigned phase. The compile-only
  # pass still needs the edition overlay and generated offline WebView policy.
  if ($Edition -eq "Connector") {
    return @(
      "--config", (Join-Path $RepoRoot "apps\desktop\src-tauri\tauri.connector.conf.json"),
      "--config", $OverridePath
    )
  }
  return @("--config", $OverridePath)
}

function New-PinnedWebView2PackagingContext {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition,
    [Parameter(Mandatory = $true)][string]$InstallerPath,
    [Parameter(Mandatory = $true)][string]$ManifestPath
  )

  $manifest = Read-PinnedWebView2Manifest -ManifestPath $ManifestPath
  $source = $null
  $staged = $null
  $runDirectory = $null
  $generatedInputCustody = $null
  try {
    $source = Open-PinnedWebView2Installer -Path $InstallerPath -Manifest $manifest -Label "The explicit WebView2 release input"
    $generatedRoot = Join-Path $RepoRoot ".local\packaging-generated"
    if (-not (Test-Path -LiteralPath $generatedRoot)) {
      [void][System.IO.Directory]::CreateDirectory($generatedRoot)
    }
    Assert-FixedLocalPathChain -Path $generatedRoot -Label "The generated packaging root" -RequireExisting
    $runDirectory = Join-Path $generatedRoot ("webview2-{0}-{1}" -f $Edition.ToLowerInvariant(), [guid]::NewGuid().ToString("N"))
    [void][System.IO.Directory]::CreateDirectory($runDirectory)
    Assert-FixedLocalPathChain -Path $runDirectory -Label "The generated packaging run" -RequireExisting

    $stagedPath = Join-Path $runDirectory ([string]$manifest.filename)
    $destination = [System.IO.FileStream]::new(
      $stagedPath,
      [System.IO.FileMode]::CreateNew,
      [System.IO.FileAccess]::Write,
      [System.IO.FileShare]::None
    )
    try {
      $source.Stream.Position = 0
      $source.Stream.CopyTo($destination, 1048576)
      $destination.Flush($true)
    } finally {
      $destination.Dispose()
      $source.Stream.Position = 0
    }
    $staged = Open-PinnedWebView2Installer -Path $stagedPath -Manifest $manifest -Label "The staged WebView2 release input"
    if ($source.Evidence.Sha256 -cne $staged.Evidence.Sha256) {
      throw "Source and staged WebView2 SHA-256 values differ."
    }

    $baseHookPath = Join-Path $RepoRoot "apps\desktop\src-tauri\windows\shell-integration.nsh"
    Assert-FixedLocalPathChain -Path $baseHookPath -Label "The tracked NSIS shell hook" -RequireExisting
    Assert-SafeNsisLiteralPath -Path $stagedPath
    Assert-SafeNsisLiteralPath -Path $baseHookPath
    $hookPath = Join-Path $runDirectory "codehangar-pinned-webview2.nsh"
    $hookTemplate = @'
; GENERATED BY scripts/packaging-common.ps1. DO NOT REUSE.
!define CODEHANGAR_PINNED_WEBVIEW2_READY 1
__EDITION_DEFINE__
!macro CODEHANGAR_INSTALL_PINNED_WEBVIEW2
  ; Prefer an already-present local runtime. Extracting and executing the pinned
  ; offline installer is only required when no runtime directory exists. When the
  ; installer does run, 0x80040828 means the runtime is already installed for the
  ; system — treat that as success so the rest of the per-user install can proceed.
  StrCpy $3 "$PROGRAMFILES32\Microsoft\EdgeWebView\Application"
  IfFileExists "$3" codehangar_webview2_ready 0
  StrCpy $3 "$PROGRAMFILES\Microsoft\EdgeWebView\Application"
  IfFileExists "$3" codehangar_webview2_ready 0
  StrCpy $3 "$LOCALAPPDATA\Microsoft\EdgeWebView\Application"
  IfFileExists "$3" codehangar_webview2_ready 0
  InitPluginsDir
  File /oname=$PLUGINSDIR\__FILENAME__ "__STAGED_PATH__"
  System::Call 'kernel32::SetEnvironmentVariableW(w "CODEHANGAR_PINNED_WEBVIEW2_PATH", w "$PLUGINSDIR\__FILENAME__") i .r2'
  ${If} $2 = 0
    Abort "Could not bind the extracted pinned WebView2 path for verification."
  ${EndIf}
  nsExec::ExecToStack `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -Command "$$path=[Environment]::GetEnvironmentVariable('CODEHANGAR_PINNED_WEBVIEW2_PATH','Process'); if ([String]::IsNullOrWhiteSpace($$path)) { exit 85 }; $$stream=[System.IO.File]::OpenRead($$path); try { $$sha=[System.Security.Cryptography.SHA256]::Create(); try { $$actual=([System.BitConverter]::ToString($$sha.ComputeHash($$stream))).Replace('-',''); if ($$actual -cne '__SHA256__') { exit 86 }; [Console]::Out.Write($$actual) } finally { $$sha.Dispose() } } finally { $$stream.Dispose() }"`
  Pop $0
  Pop $1
  System::Call 'kernel32::SetEnvironmentVariableW(w "CODEHANGAR_PINNED_WEBVIEW2_PATH", p 0) i .r2'
  ${If} $2 = 0
    Abort "Could not clear the pinned WebView2 verification path."
  ${EndIf}
  ${If} $0 != 0
    Abort "Pinned WebView2 hash verification failed before execution (exit $0)."
  ${EndIf}
  ${If} $1 != "__SHA256__"
    Abort "Pinned WebView2 hash verifier returned unexpected evidence."
  ${EndIf}
  DetailPrint "Pinned WebView2 extracted SHA256 verified: $1"
  ExecWait `"$PLUGINSDIR\__FILENAME__" /silent /install` $0
  ${If} $0 = 0
  ${OrIf} $0 = 0x80040828
    Goto codehangar_webview2_ready
  ${EndIf}
  Abort "Pinned WebView2 runtime installation failed before Code Hangar installation (exit $0)."
  codehangar_webview2_ready:
!macroend
!include "__BASE_HOOK__"
'@
    $hook = $hookTemplate.
      Replace("__EDITION_DEFINE__", $(if ($Edition -eq 'Connector') { '!define CODEHANGAR_CONNECTOR_EDITION 1' } else { '; Local edition: no command-line PATH integration.' })).
      Replace("__FILENAME__", [string]$manifest.filename).
      Replace("__STAGED_PATH__", $stagedPath).
      Replace("__SHA256__", [string]$manifest.sha256).
      Replace("__BASE_HOOK__", $baseHookPath)
    $generatedEncoding = [System.Text.UTF8Encoding]::new($false)
    $hookBytes = $generatedEncoding.GetBytes($hook)
    [System.IO.File]::WriteAllBytes($hookPath, $hookBytes)
    $expectedHookSha256 = [System.Convert]::ToHexString(
      [System.Security.Cryptography.SHA256]::HashData($hookBytes)
    ).ToLowerInvariant()

    $overridePath = Join-Path $runDirectory "tauri.webview2.override.json"
    $override = [ordered]@{
      bundle = [ordered]@{
        createUpdaterArtifacts = $false
        windows = [ordered]@{
          minimumWebview2Version = $null
          webviewInstallMode = [ordered]@{ type = "skip" }
          nsis = [ordered]@{ installerHooks = $hookPath }
        }
      }
    }
    $overrideBytes = $generatedEncoding.GetBytes(($override | ConvertTo-Json -Depth 8))
    [System.IO.File]::WriteAllBytes($overridePath, $overrideBytes)
    $expectedOverrideSha256 = [System.Convert]::ToHexString(
      [System.Security.Cryptography.SHA256]::HashData($overrideBytes)
    ).ToLowerInvariant()
    $generatedInputCustody = Open-CodeHangarGeneratedPackagingInputCustody `
      -HookPath $hookPath `
      -OverridePath $overridePath
    if ([long]$generatedInputCustody.Evidence.nsis_hook.length -ne [long]$hookBytes.Length -or
        [string]$generatedInputCustody.Evidence.nsis_hook.sha256 -cne $expectedHookSha256 -or
        [long]$generatedInputCustody.Evidence.tauri_override.length -ne [long]$overrideBytes.Length -or
        [string]$generatedInputCustody.Evidence.tauri_override.sha256 -cne $expectedOverrideSha256) {
      throw 'The generated packaging inputs changed between generation and exact-file custody.'
    }
    $configArguments = @(Get-TauriConfigArguments -Edition $Edition -RepoRoot $RepoRoot -OverridePath $overridePath)
    return [pscustomobject]@{
      Edition = $Edition
      ManifestPath = $ManifestPath
      Manifest = $manifest
      Source = $source
      Staged = $staged
      GeneratedDirectory = $runDirectory
      HookPath = $hookPath
      OverridePath = $overridePath
      BaseHookPath = $baseHookPath
      TauriConfigArguments = $configArguments
      GeneratedInputCustody = $generatedInputCustody
      GeneratedInputEvidence = $generatedInputCustody.Evidence
    }
  } catch {
    Close-CodeHangarGeneratedPackagingInputCustody -Custody $generatedInputCustody
    if ($null -ne $staged) { $staged.Stream.Dispose() }
    if ($null -ne $source) { $source.Stream.Dispose() }
    if ($null -ne $runDirectory -and (Test-Path -LiteralPath $runDirectory)) {
      Remove-Item -LiteralPath $runDirectory -Recurse -Force
    }
    throw
  }
}

function Get-CanonicalReleaseTreeEvidence {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)][string]$Schema,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$AllowEmpty
  )

  $rootFull = [System.IO.Path]::GetFullPath($Root).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  Assert-FixedLocalPathChain -Path $rootFull -Label $Label -RequireExisting
  $rootItem = Get-Item -LiteralPath $rootFull -Force
  if (-not $rootItem.PSIsContainer -or (($rootItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "$Label must be a real non-reparse directory: $rootFull"
  }
  $items = @(Get-ChildItem -LiteralPath $rootFull -Recurse -Force -ErrorAction Stop)
  foreach ($item in $items) {
    if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw "$Label contains a reparse point: $($item.FullName)"
    }
  }
  $files = @($items | Where-Object { -not $_.PSIsContainer })
  if ($files.Count -eq 0) { throw "$Label contains no files." }
  $lines = [System.Collections.Generic.List[string]]::new()
  foreach ($file in $files) {
    $relative = [System.IO.Path]::GetRelativePath($rootFull, $file.FullName).Replace('\', '/')
    if ([string]::IsNullOrWhiteSpace($relative) -or $relative -match '[=\r\n]') {
      throw "$Label contains an unsafe canonical relative path: $relative"
    }
    $evidence = Get-StableReleaseArtifactEvidence `
      -Path $file.FullName `
      -Label "$Label file $relative" `
      -AllowEmpty:$AllowEmpty
    $lines.Add("$relative=$($evidence.Length):$($evidence.Sha256)")
  }
  $ordered = $lines.ToArray()
  [System.Array]::Sort($ordered, [System.StringComparer]::Ordinal)
  $payload = [System.Text.Encoding]::UTF8.GetBytes("schema=$Schema`n" + ($ordered -join "`n") + "`n")
  $sha = [System.Security.Cryptography.SHA256]::Create()
  try {
    return [pscustomobject]@{
      Count = $files.Count
      Sha256 = (([System.BitConverter]::ToString($sha.ComputeHash($payload))).Replace('-', '')).ToLowerInvariant()
    }
  } finally {
    $sha.Dispose()
  }
}

function Assert-CanonicalReleaseTreeEvidence {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)][string]$Schema,
    [Parameter(Mandatory = $true)][string]$Label,
    [Parameter(Mandatory = $true)][long]$ExpectedCount,
    [Parameter(Mandatory = $true)][string]$ExpectedSha256,
    [switch]$AllowEmpty
  )

  if ($ExpectedCount -le 0 -or $ExpectedSha256 -cnotmatch '^[0-9a-f]{64}$') {
    throw "$Label expected tree evidence is invalid."
  }
  $actual = Get-CanonicalReleaseTreeEvidence `
    -Root $Root `
    -Schema $Schema `
    -Label $Label `
    -AllowEmpty:$AllowEmpty
  if ($actual.Count -ne $ExpectedCount -or $actual.Sha256 -cne $ExpectedSha256) {
    throw "$Label no longer matches the receipt-bound tree ($($actual.Count):$($actual.Sha256) != ${ExpectedCount}:$ExpectedSha256)."
  }
  return $actual
}

function Get-CanonicalReleaseTreeFiles {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $rootFull = [System.IO.Path]::GetFullPath($Root).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  Assert-FixedLocalPathChain -Path $rootFull -Label $Label -RequireExisting
  $rootItem = Get-Item -LiteralPath $rootFull -Force
  if (-not $rootItem.PSIsContainer -or (($rootItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "$Label must be a real non-reparse directory: $rootFull"
  }
  $files = @()
  foreach ($item in @(Get-ChildItem -LiteralPath $rootFull -Recurse -Force -ErrorAction Stop)) {
    if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
      throw "$Label contains a reparse point: $($item.FullName)"
    }
    if (-not $item.PSIsContainer) {
      $relative = [System.IO.Path]::GetRelativePath($rootFull, $item.FullName).Replace('\', '/')
      if ([string]::IsNullOrWhiteSpace($relative) -or $relative -match '[=\r\n]' -or
          $relative.StartsWith('../', [System.StringComparison]::Ordinal) -or
          $relative.Equals('..', [System.StringComparison]::Ordinal)) {
        throw "$Label contains an unsafe canonical relative path: $relative"
      }
      $files += $item
    }
  }
  if ($files.Count -eq 0) { throw "$Label contains no files." }
  return @($files | Sort-Object -Property FullName)
}

function Close-ReleaseArtifactLocks {
  param($Locks)

  if ($null -eq $Locks) { return }
  foreach ($lock in $Locks) {
    if ($null -ne $lock) { $lock.Dispose() }
  }
  if ($Locks -is [System.Collections.IList]) { $Locks.Clear() }
}

function Open-CanonicalReleaseTreeReadLocks {
  param(
    [Parameter(Mandatory = $true)][string]$Root,
    [Parameter(Mandatory = $true)][string]$Schema,
    [Parameter(Mandatory = $true)][string]$Label,
    [Parameter(Mandatory = $true)][long]$ExpectedCount,
    [Parameter(Mandatory = $true)][string]$ExpectedSha256,
    [switch]$AllowEmpty
  )

  [void](Assert-CanonicalReleaseTreeEvidence `
    -Root $Root `
    -Schema $Schema `
    -Label $Label `
    -ExpectedCount $ExpectedCount `
    -ExpectedSha256 $ExpectedSha256 `
    -AllowEmpty:$AllowEmpty)
  $locks = [System.Collections.Generic.List[System.IDisposable]]::new()
  try {
    $files = @(Get-CanonicalReleaseTreeFiles -Root $Root -Label $Label)
    if ($files.Count -ne $ExpectedCount) {
      throw "$Label changed while its read locks were being established."
    }
    foreach ($file in $files) {
      $locks.Add((Open-ReleaseArtifactReadLock `
          -Path $file.FullName `
          -Label "$Label file $($file.Name)" `
          -AllowEmpty:$AllowEmpty))
    }
    $tree = Assert-CanonicalReleaseTreeEvidence `
      -Root $Root `
      -Schema $Schema `
      -Label $Label `
      -ExpectedCount $ExpectedCount `
      -ExpectedSha256 $ExpectedSha256 `
      -AllowEmpty:$AllowEmpty
    return [pscustomobject]@{
      Tree = $tree
      Locks = $locks
    }
  } catch {
    Close-ReleaseArtifactLocks -Locks $locks
    throw
  }
}

function Copy-CanonicalReleaseTree {
  param(
    [Parameter(Mandatory = $true)][string]$SourceRoot,
    [Parameter(Mandatory = $true)][string]$DestinationRoot,
    [Parameter(Mandatory = $true)][string]$Schema,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $sourceFull = [System.IO.Path]::GetFullPath($SourceRoot).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  $destinationFull = [System.IO.Path]::GetFullPath($DestinationRoot).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  if ($sourceFull.Equals($destinationFull, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "$Label source and destination directories must be distinct."
  }
  $sourceTree = Get-CanonicalReleaseTreeEvidence -Root $sourceFull -Schema $Schema -Label "$Label source"
  if (Test-Path -LiteralPath $destinationFull) {
    throw "$Label destination directory already exists; refusing to overwrite it: $destinationFull"
  }
  $destinationParent = Split-Path -Parent $destinationFull
  Assert-FixedLocalPathChain -Path $destinationParent -Label "$Label destination parent" -RequireExisting
  [void][System.IO.Directory]::CreateDirectory($destinationFull)
  Assert-FixedLocalPathChain -Path $destinationFull -Label "$Label destination" -RequireExisting

  $files = @(Get-CanonicalReleaseTreeFiles -Root $sourceFull -Label "$Label source")
  if ($files.Count -ne $sourceTree.Count) {
    throw "$Label source changed before its snapshot could be copied."
  }
  foreach ($file in $files) {
    $relative = [System.IO.Path]::GetRelativePath($sourceFull, $file.FullName).Replace('\', '/')
    if ([string]::IsNullOrWhiteSpace($relative) -or $relative -match '[=\r\n]' -or
        $relative.StartsWith('../', [System.StringComparison]::Ordinal) -or
        $relative.Equals('..', [System.StringComparison]::Ordinal)) {
      throw "$Label source contains an unsafe canonical relative path: $relative"
    }
    $destinationPath = [System.IO.Path]::GetFullPath((Join-Path $destinationFull ($relative.Replace('/', '\'))))
    if (-not $destinationPath.StartsWith(($destinationFull + [System.IO.Path]::DirectorySeparatorChar), [System.StringComparison]::OrdinalIgnoreCase)) {
      throw "$Label destination escaped its snapshot root: $destinationPath"
    }
    $destinationDirectory = Split-Path -Parent $destinationPath
    if (-not (Test-Path -LiteralPath $destinationDirectory)) {
      [void][System.IO.Directory]::CreateDirectory($destinationDirectory)
    }
    Assert-FixedLocalPathChain -Path $destinationDirectory -Label "$Label destination directory" -RequireExisting
    $sourceEvidence = Get-StableReleaseArtifactEvidence -Path $file.FullName -Label "$Label source file $relative"
    [void](Set-ExactReleaseArtifact `
      -SourcePath $sourceEvidence.Path `
      -DestinationPath $destinationPath `
      -Label "$Label snapshot file $relative" `
      -ExpectedSha256 $sourceEvidence.Sha256)
  }

  [void](Assert-CanonicalReleaseTreeEvidence `
    -Root $sourceFull `
    -Schema $Schema `
    -Label "$Label source" `
    -ExpectedCount $sourceTree.Count `
    -ExpectedSha256 $sourceTree.Sha256)
  $destinationTree = Assert-CanonicalReleaseTreeEvidence `
    -Root $destinationFull `
    -Schema $Schema `
    -Label "$Label destination" `
    -ExpectedCount $sourceTree.Count `
    -ExpectedSha256 $sourceTree.Sha256
  return [pscustomobject]@{
    Source = $sourceTree
    Destination = $destinationTree
  }
}

function Get-ValidatedNsisCompiler {
  if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
    throw "LOCALAPPDATA is required to locate the pinned NSIS toolchain."
  }
  $nsisRoot = [System.IO.Path]::GetFullPath((Join-Path $env:LOCALAPPDATA "tauri\NSIS"))
  Assert-FixedLocalPathChain -Path $nsisRoot -Label "The Tauri NSIS toolchain" -RequireExisting
  $required = @(
    "makensis.exe",
    "Bin\makensis.exe",
    "Stubs\lzma-x86-unicode",
    "Stubs\lzma_solid-x86-unicode",
    "Plugins\x86-unicode\additional\nsis_tauri_utils.dll",
    "Include\MUI2.nsh",
    "Include\FileFunc.nsh",
    "Include\x64.nsh",
    "Include\nsDialogs.nsh",
    "Include\WinMessages.nsh",
    "Include\Win\COM.nsh",
    "Include\Win\Propkey.nsh",
    "Include\Win\RestartManager.nsh"
  )
  foreach ($relative in $required) {
    $path = Join-Path $nsisRoot $relative
    Assert-FixedLocalPathChain -Path $path -Label "Required pinned NSIS artifact" -RequireExisting
    $item = Get-Item -LiteralPath $path -Force
    if ($item.PSIsContainer -or (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) -or $item.Length -le 0) {
      throw "Required pinned NSIS artifact is not a regular non-empty file: $path"
    }
  }
  $plugin = Join-Path $nsisRoot "Plugins\x86-unicode\additional\nsis_tauri_utils.dll"
  $pluginSha1 = (Get-FileHash -LiteralPath $plugin -Algorithm SHA1).Hash
  if ($pluginSha1 -cne "75197FEE3C6A814FE035788D1C34EAD39349B860") {
    throw "Pinned nsis_tauri_utils.dll SHA-1 does not match tauri-bundler 2.9.2."
  }
  $makensis = Join-Path $nsisRoot "makensis.exe"
  if (-not (Test-BasicPortableExecutable -Path $makensis)) {
    throw "Pinned NSIS makensis.exe does not have a basic PE/MZ structure."
  }
  $versionResult = Invoke-CodeHangarBoundedChildProcess `
    -Executable $makensis `
    -Arguments @('/VERSION') `
    -WorkingDirectory $nsisRoot `
    -TimeoutMilliseconds 30000 `
    -MaximumStdoutBytes 4096 `
    -MaximumStderrBytes 4096 `
    -TrustedPathDirectories @($nsisRoot, (Join-Path $nsisRoot 'Bin')) `
    -Label 'The pinned NSIS compiler version probe'
  $versionOutput = [System.Text.UTF8Encoding]::new($false, $true).GetString($versionResult.StdoutBytes).Trim()
  if ($versionOutput -cne "v3.11") {
    throw "Pinned NSIS compiler is not v3.11 (stdout '$versionOutput')."
  }
  $tree = Get-CanonicalReleaseTreeEvidence `
    -Root $nsisRoot `
    -Schema "codehangar/nsis-tree/1" `
    -Label "The pinned Tauri NSIS 3.11 tree"
  if ($tree.Count -ne 442 -or $tree.Sha256 -cne "037d77f1f7359f9cc5e5f90842ea28dd8b8f17c8f5d35f0a7266f534e700e619") {
    throw "Pinned Tauri NSIS 3.11 tree does not match the audited 442-file digest (found $($tree.Count) files, $($tree.Sha256))."
  }
  return $makensis
}

function Invoke-GeneratedNsisHookSyntaxCheck {
  param([Parameter(Mandatory = $true)]$Context)

  [void](Assert-CodeHangarGeneratedPackagingInputCustodyState `
    -Custody $Context.GeneratedInputCustody `
    -Label 'The generated packaging inputs before NSIS syntax validation')
  $makensis = Get-ValidatedNsisCompiler
  Assert-SafeNsisLiteralPath -Path $Context.HookPath
  $syntaxPath = Join-Path $Context.GeneratedDirectory "hook-syntax-check.nsi"
  $unexpectedOutput = Join-Path $Context.GeneratedDirectory "hook-syntax-check-must-not-exist.exe"
  Assert-SafeNsisLiteralPath -Path $unexpectedOutput
  $template = @'
Unicode true
!include "LogicLib.nsh"
Name "Code Hangar generated hook syntax check"
OutFile "__OUTPUT__"
!include "__HOOK__"
Section
  !insertmacro CODEHANGAR_INSTALL_PINNED_WEBVIEW2
SectionEnd
'@
  $content = $template.Replace("__OUTPUT__", $unexpectedOutput).Replace("__HOOK__", $Context.HookPath)
  [System.IO.File]::WriteAllText($syntaxPath, $content, [System.Text.UTF8Encoding]::new($false))
  Invoke-CheckedExternalCommand `
    -FilePath $makensis `
    -Arguments @('/NOCD', '/PPO', $syntaxPath) `
    -FailureLabel 'Generated NSIS hook real makensis /PPO syntax validation' `
    -SuppressStandardOutput
  if (Test-Path -LiteralPath $unexpectedOutput) {
    throw "NSIS /PPO syntax validation unexpectedly produced an executable."
  }
  [void](Assert-CodeHangarGeneratedPackagingInputCustodyState `
    -Custody $Context.GeneratedInputCustody `
    -Label 'The generated packaging inputs after NSIS syntax validation')
}

function Remove-PinnedWebView2PackagingContext {
  param(
    [Parameter(Mandatory = $true)]$Context,
    [Parameter(Mandatory = $true)][string]$RepoRoot
  )
  if ($null -ne $Context.GeneratedInputCustody) {
    Close-CodeHangarGeneratedPackagingInputCustody -Custody $Context.GeneratedInputCustody
    $Context.GeneratedInputCustody = $null
  }
  if ($null -ne $Context.Staged) { $Context.Staged.Stream.Dispose() }
  if ($null -ne $Context.Source) { $Context.Source.Stream.Dispose() }
  $generatedRoot = [System.IO.Path]::GetFullPath((Join-Path $RepoRoot ".local\packaging-generated"))
  $runDirectory = [System.IO.Path]::GetFullPath([string]$Context.GeneratedDirectory)
  if (-not ([System.IO.Path]::GetDirectoryName($runDirectory)).Equals($generatedRoot, [System.StringComparison]::OrdinalIgnoreCase) -or
      -not ([System.IO.Path]::GetFileName($runDirectory)).StartsWith("webview2-", [System.StringComparison]::Ordinal)) {
    throw "Refusing unsafe generated packaging cleanup: $runDirectory"
  }
  if (Test-Path -LiteralPath $runDirectory) {
    foreach ($item in @(Get-ChildItem -LiteralPath $runDirectory -Recurse -Force -ErrorAction Stop)) {
      if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw "Refusing generated packaging cleanup containing a reparse point: $($item.FullName)"
      }
    }
    Remove-Item -LiteralPath $runDirectory -Recurse -Force -ErrorAction Stop
  }
}

$script:CodeHangarSigningReceiptSchema = "codehangar/signing-preparation/9"
$script:CodeHangarSigningReceiptFileName = "code-hangar-signing-receipt.json"
$script:CodeHangarJevLiveReceiptFileName = "jev-live-receipt.json"
$script:CodeHangarJevLiveLogFileName = "jev-live-smoke.log"
$script:CodeHangarJevLiveReceiptSchema = "codehangar/jev-live-smoke-receipt/4"
$script:CodeHangarJevLiveVerificationSchema = "codehangar/jev-live-smoke-verification/2"
# Where the live Jev proof ran. Mirrors scripts/run-jev-live-smoke.ps1: each provider has one
# fixed endpoint, requested alias and resolved-revision shape.
$script:CodeHangarJevLiveProviders = @{
  typesafe = [pscustomobject]@{
    Endpoint = 'https://api.typesafe.ai/v1/systemone'
    RequestedModel = 'jev-latest'
    ResolvedModelPattern = '^jev-[0-9]{1,4}(?:\.[0-9]{1,4})*(?:-[0-9]{8})?$'
  }
  openrouter = [pscustomobject]@{
    Endpoint = 'https://openrouter.ai/api/alpha/decisions'
    RequestedModel = '~typesafe/jev-latest'
    ResolvedModelPattern = '^(?:typesafe/)?jev-[0-9]{1,4}(?:\.[0-9]{1,4})*(?:-[0-9]{8})?$'
  }
}
$script:CodeHangarFrontendSnapshotSchema = "codehangar/frontend-dist/1"
$script:CodeHangarFrontendSnapshotDirectoryName = "frontend-dist"
$script:CodeHangarFrontendSnapshotManifestFileName = "code-hangar-frontend-dist.json"
$script:CodeHangarReleaseManifestFileName = "code-hangar-release-manifest.json"
$script:CodeHangarReceiptBoundReleaseIdSchema = "codehangar/receipt-bound-release-id/1"

function Get-CodeHangarReceiptBoundReleaseId {
  param(
    [Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition,
    [Parameter(Mandatory = $true)][string]$SigningReceiptSha256
  )

  if ($SigningReceiptSha256 -cnotmatch '^[0-9A-Fa-f]{64}$') {
    throw "The signing-receipt SHA-256 must be exactly 64 hexadecimal characters."
  }
  $canonicalEdition = if ($Edition -ieq "Local") { "Local" } else { "Connector" }
  $payload = "schema=$script:CodeHangarReceiptBoundReleaseIdSchema`nedition=$canonicalEdition`nsigning_receipt_sha256=$($SigningReceiptSha256.ToLowerInvariant())`n"
  $sha = [System.Security.Cryptography.SHA256]::Create()
  try {
    $digest = $sha.ComputeHash([System.Text.Encoding]::UTF8.GetBytes($payload))
    return (([System.BitConverter]::ToString($digest)).Replace('-', '')).ToLowerInvariant()
  } finally {
    $sha.Dispose()
  }
}

function Assert-ReleaseRootPublicBlobHex {
  param([Parameter(Mandatory = $true)][string]$Value)

  if ($Value -cnotmatch '^[0-9A-Fa-f]+$' -or
      $Value.Length -lt 822 -or
      $Value.Length -gt 2112 -or
      ($Value.Length % 2) -ne 0) {
    throw "-ReleaseRootPublicBlobHex must be a bounded 3072..8192-bit BCRYPT RSA public blob encoded as hexadecimal."
  }
  $normalized = $Value.ToUpperInvariant()
  $bytes = [System.Convert]::FromHexString($normalized)
  $magic = [System.BitConverter]::ToUInt32($bytes, 0)
  $bitLength = [System.BitConverter]::ToUInt32($bytes, 4)
  $exponentLength = [System.BitConverter]::ToUInt32($bytes, 8)
  $modulusLength = [System.BitConverter]::ToUInt32($bytes, 12)
  $prime1Length = [System.BitConverter]::ToUInt32($bytes, 16)
  $prime2Length = [System.BitConverter]::ToUInt32($bytes, 20)
  if ($magic -ne 0x31415352 -or
      $bitLength -lt 3072 -or $bitLength -gt 8192 -or ($bitLength % 8) -ne 0 -or
      $exponentLength -lt 3 -or $exponentLength -gt 8 -or
      $modulusLength -ne ($bitLength / 8) -or
      $prime1Length -ne 0 -or $prime2Length -ne 0 -or
      $bytes.Length -ne (24 + $exponentLength + $modulusLength)) {
    throw "-ReleaseRootPublicBlobHex is not a canonical BCRYPT_RSAPUBLIC_BLOB within the audited bounds."
  }
  $modulusOffset = 24 + $exponentLength
  if ($bytes[24] -eq 0 -or ($bytes[$modulusOffset - 1] % 2) -eq 0 -or
      ($bytes[$modulusOffset] -band 0x80) -eq 0 -or
      ($bytes[$bytes.Length - 1] % 2) -eq 0) {
    throw "-ReleaseRootPublicBlobHex contains invalid RSA public parameters."
  }
  return $normalized
}

function Get-CodeHangarHostTargetTriple {
  param([Parameter(Mandatory = $true)][string]$RustcPath)

  $details = @((Invoke-CodeHangarReleaseToolText `
      -FilePath $RustcPath `
      -Arguments @('-Vv') `
      -Label 'rustc host target query') -split "`r?`n")
  $hostLine = $details | Where-Object { $_ -like "host:*" } | Select-Object -First 1
  if ([string]::IsNullOrWhiteSpace($hostLine)) {
    throw "Could not determine the host target triple from rustc."
  }
  $triple = ($hostLine -replace "host:\s*", "").Trim()
  if ($triple -cnotmatch '^[A-Za-z0-9_.-]+$') {
    throw "Could not determine a safe host target triple from rustc: '$triple'"
  }
  if ($triple -cne "x86_64-pc-windows-msvc") {
    throw "Release packaging requires the audited x86_64-pc-windows-msvc host, not '$triple'."
  }
  return $triple
}

function Get-CodeHangarBundleContractSha256 {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition
  )

  $relativePaths = [System.Collections.Generic.List[string]]::new()
  foreach ($path in @(
      "package.json",
      "package-lock.json",
      "Cargo.toml",
      "apps/desktop/package.json",
      "apps/desktop/src-tauri/Cargo.toml",
      "apps/desktop/src-tauri/tauri.conf.json",
      "apps/desktop/src-tauri/windows/shell-integration.nsh",
      "apps/desktop/src-tauri/THIRD-PARTY-LICENSES.txt",
      "scripts/release-inputs/webview2-x64.json",
      "scripts/WebView2Authenticode.cs",
      "scripts/check-frontend-edition.mjs",
      "scripts/new-release-identity-manifest.ps1",
      "scripts/packaging-common.ps1",
      "scripts/release-git.ps1",
      "scripts/packaging-preflight.mjs",
      "scripts/packaging-intelligence.ps1",
      "scripts/check-intelligence-assets.mjs",
      "scripts/check-local-model-release.mjs",
      "scripts/release-inputs/local-runtime.json",
      "crates/hangar-intelligence/resources/catalog.json"
    )) {
    $relativePaths.Add($path)
  }
  if ($Edition -eq "Connector") {
    $relativePaths.Add("apps/desktop/src-tauri/tauri.connector.conf.json")
    $relativePaths.Add("apps/desktop/src-tauri/tauri.release-connector.conf.json")
    $relativePaths.Add("scripts/package-connector.ps1")
    $relativePaths.Add("scripts/run-jev-live-smoke.ps1")
  } else {
    $relativePaths.Add("apps/desktop/src-tauri/tauri.release-local.conf.json")
    $relativePaths.Add("scripts/package-local.ps1")
  }

  $lines = [System.Collections.Generic.List[string]]::new()
  $lines.Add("schema=codehangar/bundle-contract/1")
  $lines.Add("edition=$Edition")
  foreach ($relative in @($relativePaths | Sort-Object)) {
    $fullPath = Join-Path $RepoRoot ($relative.Replace('/', '\'))
    $evidence = Get-StableReleaseArtifactEvidence -Path $fullPath -Label "Bundle-contract input $relative"
    $lines.Add("$relative=$($evidence.Length):$($evidence.Sha256)")
  }
  $payload = [System.Text.Encoding]::UTF8.GetBytes(($lines -join "`n") + "`n")
  $sha = [System.Security.Cryptography.SHA256]::Create()
  try {
    return (([System.BitConverter]::ToString($sha.ComputeHash($payload))).Replace('-', '')).ToLowerInvariant()
  } finally {
    $sha.Dispose()
  }
}

function Assert-RegularReleaseFile {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$RequirePe,
    [switch]$AllowEmpty,
    # Named streams a caller deliberately created and checks itself (the download mark build-d4-qa-set.ps1 adds).
    [string[]]$AllowedStreams = @()
  )

  if (-not [System.IO.Path]::IsPathFullyQualified($Path)) {
    throw "$Label path must be fully qualified: $Path"
  }
  $fullPath = [System.IO.Path]::GetFullPath($Path)
  Assert-FixedLocalPathChain -Path $fullPath -Label $Label -RequireExisting
  $item = Get-Item -LiteralPath $fullPath -Force
  if ($item.PSIsContainer -or
      (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) -or
      (-not $AllowEmpty -and $item.Length -le 0)) {
    $sizeRequirement = if ($AllowEmpty) { 'file' } else { 'non-empty file' }
    throw "$Label must be a regular, non-reparse $sizeRequirement`: $fullPath"
  }
  if ($IsWindows) {
    $namedStreams = @(
      Get-CodeHangarReleasePathStreams -Path $fullPath -Label $Label |
        Where-Object { $_.Stream -cne ':$DATA' -and $_.Stream -cnotin $AllowedStreams }
    )
    if ($namedStreams.Count -ne 0) {
      throw "$Label must not contain alternate data streams: $fullPath"
    }
  }
  if ($RequirePe -and -not (Test-BasicPortableExecutable -Path $fullPath)) {
    throw "$Label does not have a basic PE/MZ structure: $fullPath"
  }
  return $fullPath
}

function Get-StableReleaseArtifactEvidence {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$RequirePe,
    [switch]$AllowEmpty
  )

  $fullPath = Assert-RegularReleaseFile `
    -Path $Path `
    -Label $Label `
    -RequirePe:$RequirePe `
    -AllowEmpty:$AllowEmpty
  $stream = $null
  try {
    $stream = [System.IO.FileStream]::new(
      $fullPath,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    $length = $stream.Length
    $sha256 = (Get-LockedStreamSha256 -Stream $stream).ToLowerInvariant()
    if ($stream.Length -ne $length) {
      throw "$Label changed while it was hashed: $fullPath"
    }
    return [pscustomobject]@{
      Path = $fullPath
      FileName = [System.IO.Path]::GetFileName($fullPath)
      Length = [long]$length
      Sha256 = $sha256
    }
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
  }
}

function Set-ExactReleaseArtifact {
  param(
    [Parameter(Mandatory = $true)][string]$SourcePath,
    [Parameter(Mandatory = $true)][string]$DestinationPath,
    [Parameter(Mandatory = $true)][string]$Label,
    [string]$ExpectedSha256,
    [switch]$RequirePe
  )

  $sourceFull = Assert-RegularReleaseFile -Path $SourcePath -Label "$Label source" -RequirePe:$RequirePe
  $destinationFull = [System.IO.Path]::GetFullPath($DestinationPath)
  Assert-FixedLocalPathChain -Path $destinationFull -Label "$Label destination"
  $destinationDirectory = Split-Path -Parent $destinationFull
  Assert-FixedLocalPathChain -Path $destinationDirectory -Label "$Label destination directory" -RequireExisting
  if ([System.IO.Path]::GetFileName($destinationFull) -in @('', '.', '..')) {
    throw "$Label destination must be a file path."
  }

  if ($sourceFull.Equals($destinationFull, [System.StringComparison]::OrdinalIgnoreCase)) {
    $sameEvidence = Get-StableReleaseArtifactEvidence -Path $sourceFull -Label $Label -RequirePe:$RequirePe
    if (-not [string]::IsNullOrWhiteSpace($ExpectedSha256) -and
        $sameEvidence.Sha256 -cne $ExpectedSha256.ToLowerInvariant()) {
      throw "$Label source SHA-256 does not match the expected value."
    }
    return $sameEvidence
  }

  if (Test-Path -LiteralPath $destinationFull) {
    $existing = Get-Item -LiteralPath $destinationFull -Force
    if ($existing.PSIsContainer -or (($existing.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
      throw "Refusing to replace a non-regular/reparse $Label destination: $destinationFull"
    }
  }

  $temporaryPath = Join-Path $destinationDirectory (".codehangar-stage-{0}.tmp" -f [guid]::NewGuid().ToString("N"))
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
    if (-not [string]::IsNullOrWhiteSpace($ExpectedSha256) -and
        $sourceSha256 -cne $ExpectedSha256.ToLowerInvariant()) {
      throw "$Label source SHA-256 does not match the expected value."
    }
    $destination = [System.IO.FileStream]::new(
      $temporaryPath,
      [System.IO.FileMode]::CreateNew,
      [System.IO.FileAccess]::Write,
      [System.IO.FileShare]::None
    )
    $source.Position = 0
    $source.CopyTo($destination, 1048576)
    $destination.Flush($true)
    $destination.Dispose()
    $destination = $null
    $copied = Get-StableReleaseArtifactEvidence -Path $temporaryPath -Label "$Label temporary copy" -RequirePe:$RequirePe
    if ($copied.Sha256 -cne $sourceSha256) {
      throw "$Label copy changed bytes ($($copied.Sha256) != $sourceSha256)."
    }
    [System.IO.File]::Move($temporaryPath, $destinationFull, $true)
    $result = Get-StableReleaseArtifactEvidence -Path $destinationFull -Label $Label -RequirePe:$RequirePe
    if ($result.Sha256 -cne $sourceSha256) {
      throw "$Label destination changed bytes after atomic placement."
    }
    return $result
  } finally {
    if ($null -ne $destination) { $destination.Dispose() }
    if ($null -ne $source) { $source.Dispose() }
    if (Test-Path -LiteralPath $temporaryPath -PathType Leaf) {
      Remove-Item -LiteralPath $temporaryPath -Force -ErrorAction Stop
    }
  }
}

function Set-NewExactReleaseArtifact {
  param(
    [Parameter(Mandatory = $true)][string]$SourcePath,
    [Parameter(Mandatory = $true)][string]$DestinationPath,
    [Parameter(Mandatory = $true)][string]$Label,
    [string]$ExpectedSha256
  )

  $sourceFull = Assert-RegularReleaseFile -Path $SourcePath -Label "$Label source"
  $destinationFull = [System.IO.Path]::GetFullPath($DestinationPath)
  Assert-FixedLocalPathChain -Path $destinationFull -Label "$Label destination"
  $destinationDirectory = Split-Path -Parent $destinationFull
  Assert-FixedLocalPathChain -Path $destinationDirectory -Label "$Label destination directory" -RequireExisting
  if ([System.IO.Path]::GetFileName($destinationFull) -in @('', '.', '..')) {
    throw "$Label destination must be a file path."
  }
  if (Test-Path -LiteralPath $destinationFull) {
    throw "$Label destination already exists; refusing to overwrite it: $destinationFull"
  }

  $source = $null
  $destination = $null
  $createdDestination = $false
  try {
    $source = [System.IO.FileStream]::new(
      $sourceFull,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    $sourceLength = [long]$source.Length
    if ($sourceLength -le 0) { throw "$Label source must be non-empty." }
    $sourceSha256 = (Get-LockedStreamSha256 -Stream $source).ToLowerInvariant()
    if (-not [string]::IsNullOrWhiteSpace($ExpectedSha256) -and
        $sourceSha256 -cne $ExpectedSha256.ToLowerInvariant()) {
      throw "$Label source SHA-256 does not match the verified value."
    }
    $destination = [System.IO.FileStream]::new(
      $destinationFull,
      [System.IO.FileMode]::CreateNew,
      [System.IO.FileAccess]::Write,
      [System.IO.FileShare]::None
    )
    $createdDestination = $true
    $source.Position = 0
    $source.CopyTo($destination, 1048576)
    $destination.Flush($true)
    $destination.Dispose()
    $destination = $null
    if ($source.Length -ne $sourceLength) { throw "$Label source changed while it was copied." }
    $copied = Get-StableReleaseArtifactEvidence -Path $destinationFull -Label $Label
    if ($copied.Length -ne $sourceLength -or $copied.Sha256 -cne $sourceSha256) {
      throw "$Label destination does not exactly match the verified source bytes."
    }
    $createdDestination = $false
    return $copied
  } finally {
    if ($null -ne $destination) { $destination.Dispose() }
    if ($null -ne $source) { $source.Dispose() }
    if ($createdDestination -and (Test-Path -LiteralPath $destinationFull -PathType Leaf)) {
      $leftover = Get-Item -LiteralPath $destinationFull -Force
      if ($leftover.PSIsContainer -or (($leftover.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
        throw "Refusing unsafe failed-copy cleanup for ${Label}: $destinationFull"
      }
      Remove-Item -LiteralPath $leftover.FullName -Force -ErrorAction Stop
    }
  }
}

function Set-ExactReleaseArtifactFromCustody {
  param(
    [Parameter(Mandatory = $true)]$Custody,
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][string]$DestinationPath,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$RequirePe
  )

  [void](Assert-CodeHangarExactFileCustodyState -Custody $Custody -Label "$Label source custody")
  $matches = @($Custody.Entries | Where-Object { [string]$_.Name -ceq $Name })
  if ($matches.Count -ne 1) { throw "$Label source custody does not contain exactly one '$Name' member." }
  $entry = $matches[0]
  if ($null -eq $entry.Stream -or -not $entry.Stream.CanRead -or -not $entry.Stream.CanSeek) {
    throw "$Label source custody lost its readable stream."
  }
  $destinationFull = [System.IO.Path]::GetFullPath($DestinationPath)
  $destinationDirectory = [System.IO.Path]::GetDirectoryName($destinationFull)
  Assert-FixedLocalPathChain -Path $destinationDirectory -Label "$Label destination directory" -RequireExisting
  if (Test-Path -LiteralPath $destinationFull) {
    throw "$Label destination already exists; custody-bound placement is CreateNew-only: $destinationFull"
  }
  $temporaryPath = Join-Path $destinationDirectory ('.codehangar-locked-stage-{0}.tmp' -f [guid]::NewGuid().ToString('N'))
  $output = $null
  try {
    $output = [System.IO.FileStream]::new(
      $temporaryPath,
      [System.IO.FileMode]::CreateNew,
      [System.IO.FileAccess]::Write,
      [System.IO.FileShare]::None
    )
    $entry.Stream.Position = 0
    $entry.Stream.CopyTo($output, 1048576)
    $output.Flush($true)
    $output.Dispose()
    $output = $null
    $entry.Stream.Position = 0
    $temporary = Get-StableReleaseArtifactEvidence -Path $temporaryPath -Label "$Label temporary custody copy" -RequirePe:$RequirePe
    if ([long]$temporary.Length -ne [long]$entry.Length -or [string]$temporary.Sha256 -cne [string]$entry.Sha256) {
      throw "$Label temporary copy does not match the continuously locked source."
    }
    [System.IO.File]::Move($temporaryPath, $destinationFull, $false)
    $result = Get-StableReleaseArtifactEvidence -Path $destinationFull -Label $Label -RequirePe:$RequirePe
    if ([long]$result.Length -ne [long]$entry.Length -or [string]$result.Sha256 -cne [string]$entry.Sha256) {
      throw "$Label destination changed after custody-bound placement."
    }
    [void](Assert-CodeHangarExactFileCustodyState -Custody $Custody -Label "$Label source custody after copy")
    return $result
  } finally {
    if ($null -ne $output) { $output.Dispose() }
    $entry.Stream.Position = 0
    if (Test-Path -LiteralPath $temporaryPath -PathType Leaf) {
      Remove-Item -LiteralPath $temporaryPath -Force -ErrorAction Stop
    }
  }
}

function Get-CodeHangarProgramDataKnownFolder {
  if (-not $IsWindows) { throw 'The release child ProgramData binding requires Windows.' }
  $baseKey = $null
  $shellFolders = $null
  try {
    $baseKey = [Microsoft.Win32.RegistryKey]::OpenBaseKey(
      [Microsoft.Win32.RegistryHive]::LocalMachine,
      [Microsoft.Win32.RegistryView]::Registry64
    )
    $shellFolders = $baseKey.OpenSubKey(
      'SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders',
      $false
    )
    if ($null -eq $shellFolders) {
      throw 'The machine Common Application Data known-folder registry key is unavailable.'
    }
    $value = [string]$shellFolders.GetValue(
      'Common AppData',
      $null,
      [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames
    )
    if ([string]::IsNullOrWhiteSpace($value) -or
        -not [System.IO.Path]::IsPathFullyQualified($value) -or
        $value.Contains('%')) {
      throw 'The machine Common Application Data known-folder registry value is invalid.'
    }
    return $value
  } finally {
    if ($null -ne $shellFolders) { $shellFolders.Dispose() }
    if ($null -ne $baseKey) { $baseKey.Dispose() }
  }
}

function Get-CodeHangarMachineWindowsRoot {
  if (-not $IsWindows) { throw 'The release child Windows root binding requires Windows.' }
  $baseKey = $null
  $windowsVersion = $null
  try {
    $baseKey = [Microsoft.Win32.RegistryKey]::OpenBaseKey(
      [Microsoft.Win32.RegistryHive]::LocalMachine,
      [Microsoft.Win32.RegistryView]::Registry64
    )
    $windowsVersion = $baseKey.OpenSubKey(
      'SOFTWARE\Microsoft\Windows NT\CurrentVersion',
      $false
    )
    if ($null -eq $windowsVersion) {
      throw 'The machine Windows root registry key is unavailable.'
    }
    $value = [string]$windowsVersion.GetValue(
      'SystemRoot',
      $null,
      [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames
    )
    if ([string]::IsNullOrWhiteSpace($value) -or
        -not [System.IO.Path]::IsPathFullyQualified($value) -or
        $value.Contains('%')) {
      throw 'The machine Windows root registry value is invalid.'
    }
    return $value
  } finally {
    if ($null -ne $windowsVersion) { $windowsVersion.Dispose() }
    if ($null -ne $baseKey) { $baseKey.Dispose() }
  }
}

function Get-CodeHangarMachineWindowsEnvironmentBindings {
  if (-not $IsWindows) { throw 'The release child Windows discovery binding requires Windows.' }
  $systemRoot = [System.IO.Path]::GetFullPath((Get-CodeHangarMachineWindowsRoot)).TrimEnd(
    [System.IO.Path]::DirectorySeparatorChar,
    [System.IO.Path]::AltDirectorySeparatorChar
  )
  Assert-FixedLocalPathChain -Path $systemRoot -Label 'The release child Windows root' -RequireExisting
  if (-not (Get-Item -LiteralPath $systemRoot -Force).PSIsContainer) {
    throw 'The release child Windows root must be a directory.'
  }
  $systemDrive = [System.IO.Path]::GetPathRoot($systemRoot).TrimEnd(
    [System.IO.Path]::DirectorySeparatorChar,
    [System.IO.Path]::AltDirectorySeparatorChar
  )
  if ($systemDrive -cnotmatch '^[A-Za-z]:$') {
    throw 'The release child Windows system drive is invalid.'
  }
  $programData = [System.IO.Path]::GetFullPath((Get-CodeHangarProgramDataKnownFolder)).TrimEnd(
    [System.IO.Path]::DirectorySeparatorChar,
    [System.IO.Path]::AltDirectorySeparatorChar
  )
  Assert-FixedLocalPathChain `
    -Path $programData -Label 'The release child Common Application Data known folder' -RequireExisting
  if (-not (Get-Item -LiteralPath $programData -Force).PSIsContainer) {
    throw 'The release child Common Application Data known folder must be a directory.'
  }
  return [pscustomobject]@{
    SystemRoot = $systemRoot
    SystemDrive = $systemDrive
    ProgramData = $programData
  }
}

function Get-CodeHangarSanitizedChildEnvironment {
  param([string[]]$TrustedPathDirectories = @())

  $environment = [System.Collections.Generic.Dictionary[string,string]]::new([System.StringComparer]::OrdinalIgnoreCase)
  foreach ($name in @(
      'SystemRoot', 'WINDIR', 'TEMP', 'TMP', 'COMSPEC', 'PATHEXT'
    )) {
    $value = [System.Environment]::GetEnvironmentVariable($name, 'Process')
    if (-not [string]::IsNullOrEmpty($value)) { $environment[$name] = $value }
  }
  if ($IsWindows) {
    $windowsEnvironment = Get-CodeHangarMachineWindowsEnvironmentBindings
    $environment['SystemRoot'] = [string]$windowsEnvironment.SystemRoot
    $environment['WINDIR'] = [string]$windowsEnvironment.SystemRoot
    $environment['SystemDrive'] = [string]$windowsEnvironment.SystemDrive
    $environment['ProgramData'] = [string]$windowsEnvironment.ProgramData
  }
  $pathEntries = [System.Collections.Generic.List[string]]::new()
  $seenPathEntries = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
  foreach ($candidate in $TrustedPathDirectories) {
    if ([string]::IsNullOrWhiteSpace($candidate)) { continue }
    $entry = [System.IO.Path]::GetFullPath($candidate).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
    Assert-FixedLocalPathChain -Path $entry -Label 'A trusted child PATH directory' -RequireExisting
    $item = Get-Item -LiteralPath $entry -Force
    if (-not $item.PSIsContainer) { throw "A trusted child PATH entry must be a directory: $entry" }
    if ($seenPathEntries.Add($entry)) { $pathEntries.Add($entry) }
  }
  if ($pathEntries.Count -eq 0) { throw 'The sanitized child environment requires at least one trusted PATH directory.' }
  $environment['PATH'] = $pathEntries -join [System.IO.Path]::PathSeparator
  $environment['NO_COLOR'] = '1'
  $environment['GIT_NO_LAZY_FETCH'] = '1'
  $environment['GIT_NO_REPLACE_OBJECTS'] = '1'
  $environment['GIT_OPTIONAL_LOCKS'] = '0'
  $environment['GIT_PAGER'] = 'cat'
  $environment['GIT_TERMINAL_PROMPT'] = '0'
  $environment['GIT_CONFIG_NOSYSTEM'] = '1'
  $environment['GIT_CONFIG_GLOBAL'] = if ($IsWindows) { 'NUL' } else { '/dev/null' }
  $environment['CARGO_NET_OFFLINE'] = 'true'
  $environment['npm_config_offline'] = 'true'
  $environment['npm_config_audit'] = 'false'
  $environment['npm_config_fund'] = 'false'
  $environment['DOTNET_CLI_TELEMETRY_OPTOUT'] = '1'
  $environment['POWERSHELL_TELEMETRY_OPTOUT'] = '1'
  $childBinding = $script:CodeHangarReleaseBuildInputCustody
  if ($null -eq $childBinding) { $childBinding = Get-CodeHangarVerifiedChildBuildEnvironment }
  if ($null -ne $childBinding) {
    foreach ($pair in $childBinding.BoundEnvironment.GetEnumerator()) {
      $name = [string]$pair.Key
      $value = [string]$pair.Value
      if ($IsWindows -and $name -iin @('SystemRoot', 'WINDIR', 'SystemDrive', 'ProgramData')) {
        if (-not $environment.ContainsKey($name) -or
            -not [string]::Equals([string]$environment[$name], $value, [StringComparison]::Ordinal)) {
          throw "The custody-bound $name differs from the validated machine Windows discovery binding."
        }
      }
      $environment[$name] = $value
    }
    foreach ($name in @('CODE_HANGAR_BUILD_ENVIRONMENT_CONTRACT_PATH', 'CODE_HANGAR_BUILD_ENVIRONMENT_CONTRACT_SHA256')) {
      $value = [Environment]::GetEnvironmentVariable($name, 'Process')
      if (-not [string]::IsNullOrWhiteSpace($value)) { $environment[$name] = $value }
    }
    $releaseRoot = [System.Environment]::GetEnvironmentVariable(
      'CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX',
      'Process'
    )
    if (-not [string]::IsNullOrWhiteSpace($releaseRoot)) {
      $environment['CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX'] = $releaseRoot
    }
  }
  return $environment
}

function Initialize-CodeHangarBoundedMemoryStreamType {
  if ($null -ne ('CodeHangarPackagingBoundedMemoryStream' -as [type])) { return }
  Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Threading;
using System.Threading.Tasks;

public sealed class CodeHangarPackagingBoundedMemoryStream : MemoryStream
{
    private readonly long maximumLength;

    public CodeHangarPackagingBoundedMemoryStream(long maximumLength)
    {
        if (maximumLength <= 0) throw new ArgumentOutOfRangeException(nameof(maximumLength));
        this.maximumLength = maximumLength;
    }

    private void Guard(int count)
    {
        if (count < 0 || Length > maximumLength - count)
            throw new IOException("The child process exceeded its bounded output limit.");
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
'@
}

function Initialize-CodeHangarPackagingJobType {
  if ($null -ne ('CodeHangarPackagingJob' -as [type])) { return }
  Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;

public static class CodeHangarPackagingJob
{
    private const uint JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x00002000;
    private const int JobObjectExtendedLimitInformation = 9;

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
    private static extern bool SetInformationJobObject(IntPtr job, int infoClass, IntPtr info, uint length);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CloseHandle(IntPtr handle);

    public static IntPtr CreateKillOnClose()
    {
        IntPtr job = CreateJobObject(IntPtr.Zero, null);
        if (job == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not create the packaging job object.");
        var limits = new JOBOBJECT_EXTENDED_LIMIT_INFORMATION();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        int size = Marshal.SizeOf<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>();
        IntPtr buffer = Marshal.AllocHGlobal(size);
        try
        {
            Marshal.StructureToPtr(limits, buffer, false);
            if (!SetInformationJobObject(job, JobObjectExtendedLimitInformation, buffer, (uint)size))
            {
                int error = Marshal.GetLastWin32Error();
                CloseHandle(job);
                throw new Win32Exception(error, "Could not configure the packaging job object.");
            }
            return job;
        }
        finally
        {
            Marshal.FreeHGlobal(buffer);
        }
    }

    public static void Assign(IntPtr job, IntPtr process)
    {
        if (!AssignProcessToJobObject(job, process))
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Could not assign the packaging child to its kill-on-close job.");
    }

    public static void Close(IntPtr job)
    {
        if (job != IntPtr.Zero) CloseHandle(job);
    }
}
'@
}

function Invoke-CodeHangarBoundedChildProcess {
  param(
    [Parameter(Mandatory = $true)][string]$Executable,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$WorkingDirectory,
    [Parameter(Mandatory = $true)][int]$TimeoutMilliseconds,
    [Parameter(Mandatory = $true)][int]$MaximumStdoutBytes,
    [Parameter(Mandatory = $true)][int]$MaximumStderrBytes,
    [string[]]$TrustedPathDirectories = @(),
    [switch]$ReadOnlySourceCargoHome,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $executableFull = Assert-RegularReleaseFile -Path $Executable -Label "$Label executable"
  Assert-FixedLocalPathChain -Path $WorkingDirectory -Label "$Label working directory" -RequireExisting
  if ($TimeoutMilliseconds -lt 1000 -or $TimeoutMilliseconds -gt 600000 -or
      $MaximumStdoutBytes -lt 1024 -or $MaximumStdoutBytes -gt 65536 -or
      $MaximumStderrBytes -lt 1024 -or $MaximumStderrBytes -gt 65536) {
    throw "$Label process bounds are invalid."
  }
  $start = [System.Diagnostics.ProcessStartInfo]::new()
  $start.FileName = $executableFull
  $start.WorkingDirectory = [System.IO.Path]::GetFullPath($WorkingDirectory)
  $start.UseShellExecute = $false
  $start.CreateNoWindow = $true
  $start.RedirectStandardOutput = $true
  $start.RedirectStandardError = $true
  foreach ($argument in $Arguments) { [void]$start.ArgumentList.Add($argument) }
  $start.Environment.Clear()
  $childPathDirectories = @([System.IO.Path]::GetDirectoryName($executableFull)) + @($TrustedPathDirectories)
  foreach ($pair in (Get-CodeHangarSanitizedChildEnvironment -TrustedPathDirectories $childPathDirectories).GetEnumerator()) {
    $start.Environment[[string]$pair.Key] = [string]$pair.Value
  }
  if ($ReadOnlySourceCargoHome) {
    $expectedRepoRoot = Split-Path -Parent $script:CodeHangarPackagingScriptsRoot
    $expectedPwsh = Resolve-CodeHangarReleaseExecutable -Name 'pwsh' -RepoRoot $expectedRepoRoot -RequireAuthenticode
    $expectedVerifyRunner = [IO.Path]::GetFullPath((Join-Path $expectedRepoRoot (Join-Path 'scripts' 'run-jev-live-smoke.ps1')))
    if (-not $executableFull.Equals($expectedPwsh, [StringComparison]::OrdinalIgnoreCase) -or
        $Arguments.Count -ne 9 -or
        $Arguments[0] -cne '-NoLogo' -or
        $Arguments[1] -cne '-NoProfile' -or
        $Arguments[2] -cne '-NonInteractive' -or
        $Arguments[3] -cne '-File' -or
        -not [IO.Path]::IsPathFullyQualified($Arguments[4]) -or
        -not [IO.Path]::GetFullPath($Arguments[4]).Equals($expectedVerifyRunner, [StringComparison]::OrdinalIgnoreCase) -or
        $Arguments[5] -cne '-Verify' -or
        $Arguments[6] -cne '-ReceiptPath' -or
        $Arguments[8] -cne '-RequireCurrentSource') {
      throw 'Source Cargo home child binding is restricted to the exact tracked JEV live evidence verifier.'
    }
    $binding = $script:CodeHangarReleaseBuildInputCustody
    if ($null -eq $binding) { $binding = Get-CodeHangarVerifiedChildBuildEnvironment }
    if ($null -ne $binding -and -not [string]::IsNullOrWhiteSpace([string]$binding.SourceCargoHome)) {
      $start.Environment['CARGO_HOME'] = [string]$binding.SourceCargoHome
    }
  }

  $process = [System.Diagnostics.Process]::new()
  $process.StartInfo = $start
  Initialize-CodeHangarBoundedMemoryStreamType
  $stdoutMemory = [CodeHangarPackagingBoundedMemoryStream]::new($MaximumStdoutBytes)
  $stderrMemory = [CodeHangarPackagingBoundedMemoryStream]::new($MaximumStderrBytes)
  [byte[]]$stdoutBytes = $null
  [byte[]]$stderrBytes = $null
  $clock = [System.Diagnostics.Stopwatch]::StartNew()
  $stdoutTask = $null
  $stderrTask = $null
  $started = $false
  $job = [IntPtr]::Zero
  try {
    if ($IsWindows) {
      Initialize-CodeHangarPackagingJobType
      $job = [CodeHangarPackagingJob]::CreateKillOnClose()
    }
    if (-not $process.Start()) { throw "$Label did not start." }
    $started = $true
    if ($IsWindows) {
      try {
        [CodeHangarPackagingJob]::Assign($job, $process.Handle)
      } catch {
        try { $process.Kill($true) } catch { }
        throw
      }
    }
    $stdoutTask = $process.StandardOutput.BaseStream.CopyToAsync($stdoutMemory)
    $stderrTask = $process.StandardError.BaseStream.CopyToAsync($stderrMemory)
    while ($true) {
      if ($stdoutTask.IsFaulted -or $stdoutTask.IsCanceled -or
          $stderrTask.IsFaulted -or $stderrTask.IsCanceled) {
        try { $process.Kill($true) } catch { }
        try { $process.StandardOutput.Dispose() } catch { }
        try { $process.StandardError.Dispose() } catch { }
        [void]$process.WaitForExit(1000)
        throw "$Label exceeded its bounded output allowance."
      }
      $processExited = $process.WaitForExit(50)
      if ($processExited -and $stdoutTask.IsCompleted -and $stderrTask.IsCompleted) { break }
      if ($clock.ElapsedMilliseconds -ge $TimeoutMilliseconds) {
        try { $process.Kill($true) } catch { }
        try { $process.StandardOutput.Dispose() } catch { }
        try { $process.StandardError.Dispose() } catch { }
        [void]$process.WaitForExit(1000)
        throw "$Label exceeded its bounded timeout."
      }
    }
    if ($stdoutTask.IsFaulted -or $stdoutTask.IsCanceled -or
        $stderrTask.IsFaulted -or $stderrTask.IsCanceled) {
      throw "$Label exceeded its bounded output allowance."
    }
    [void]$stdoutTask.GetAwaiter().GetResult()
    [void]$stderrTask.GetAwaiter().GetResult()
    $stdoutBytes = $stdoutMemory.ToArray()
    $stderrBytes = $stderrMemory.ToArray()
    if ($stdoutBytes.Length -gt $MaximumStdoutBytes -or $stderrBytes.Length -gt $MaximumStderrBytes) {
      throw "$Label exceeded its bounded output allowance."
    }
    if ($process.ExitCode -ne 0) { throw "$Label failed with exit code $($process.ExitCode)." }
    if ($stderrBytes.Length -ne 0) { throw "$Label wrote unexpected standard error." }
    return [pscustomobject]@{ StdoutBytes = $stdoutBytes; ExitCode = $process.ExitCode }
  } finally {
    if ($job -ne [IntPtr]::Zero) {
      [CodeHangarPackagingJob]::Close($job)
      $job = [IntPtr]::Zero
    }
    if ($started) {
      try {
        if (-not $process.HasExited) { $process.Kill($true) }
      } catch { }
      try { $process.StandardOutput.Dispose() } catch { }
      try { $process.StandardError.Dispose() } catch { }
      try { [void]$process.WaitForExit(1000) } catch { }
    }
    $stdoutMemory.Dispose()
    $stderrMemory.Dispose()
    $process.Dispose()
  }
}

function Assert-CodeHangarJsonObjectProperties {
  param(
    [Parameter(Mandatory = $true)][System.Text.Json.JsonElement]$Element,
    [Parameter(Mandatory = $true)][string[]]$Expected,
    [Parameter(Mandatory = $true)][string]$Label
  )

  if ($Element.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) {
    throw "$Label must be a JSON object."
  }
  $actual = @($Element.EnumerateObject() | ForEach-Object { [string]$_.Name })
  $actualSorted = @($actual)
  $expectedSorted = @($Expected)
  [System.Array]::Sort($actualSorted, [System.StringComparer]::Ordinal)
  [System.Array]::Sort($expectedSorted, [System.StringComparer]::Ordinal)
  if (($actualSorted -join "`n") -cne ($expectedSorted -join "`n")) {
    throw "$Label has unexpected, missing or duplicate fields."
  }
}

function Assert-CodeHangarJevLiveReceiptBuildContract {
  param(
    [Parameter(Mandatory = $true)][System.IO.FileStream]$ReceiptStream,
    [Parameter(Mandatory = $true)][string]$ExpectedSourceCommit,
    [Parameter(Mandatory = $true)][string]$ExpectedSourceTree
  )

  if ($ReceiptStream.Length -le 0 -or $ReceiptStream.Length -gt 65536) {
    throw 'The JEV live receipt has an invalid byte length.'
  }
  [byte[]]$bytes = [byte[]]::new([int]$ReceiptStream.Length)
  $document = $null
  try {
    $ReceiptStream.Position = 0
    $offset = 0
    while ($offset -lt $bytes.Length) {
      $read = $ReceiptStream.Read($bytes, $offset, $bytes.Length - $offset)
      if ($read -le 0) { throw 'The JEV live receipt was truncated while its build contract was read.' }
      $offset += $read
    }
    $ReceiptStream.Position = 0
    try {
      $receiptMemory = [System.ReadOnlyMemory[byte]]::new($bytes)
      $document = [System.Text.Json.JsonDocument]::Parse($receiptMemory)
    } catch [System.Text.Json.JsonException] {
      throw "The JEV live receipt is not strict JSON: $($_.Exception.Message)"
    }
    $root = $document.RootElement
    Assert-CodeHangarJsonObjectProperties -Element $root -Expected @(
      'schema', 'source', 'validationReceipt', 'artifacts', 'build', 'execution', 'evidence'
    ) -Label 'The JEV live receipt'
    $schema = $root.GetProperty('schema')
    if ($schema.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
        $schema.GetString() -cne $script:CodeHangarJevLiveReceiptSchema) {
      throw "The JEV live receipt must use current schema $($script:CodeHangarJevLiveReceiptSchema); older receipts are refused."
    }
    foreach ($name in @('validationReceipt', 'artifacts', 'build', 'execution', 'evidence')) {
      if ($root.GetProperty($name).ValueKind -ne [System.Text.Json.JsonValueKind]::Object) {
        throw "The JEV live receipt.$name value must be an object."
      }
    }

    $validationReceipt = $root.GetProperty('validationReceipt')
    Assert-CodeHangarJsonObjectProperties -Element $validationReceipt -Expected @(
      'path', 'bytes', 'sha256', 'schema', 'expectedSha256',
      'expectedHashMatchedBeforeBuildAndNetwork', 'readLockHeldThroughReceiptPublication'
    ) -Label 'The JEV live validation receipt'
    foreach ($name in @('path', 'sha256', 'schema', 'expectedSha256')) {
      if ($validationReceipt.GetProperty($name).ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
        throw "The JEV live validation receipt.$name value must be a string."
      }
    }
    [long]$validationReceiptBytes = 0
    $validationReceiptPath = $validationReceipt.GetProperty('path').GetString()
    $validationReceiptSha256 = $validationReceipt.GetProperty('sha256').GetString()
    if ([string]::IsNullOrWhiteSpace($validationReceiptPath) -or
        $validationReceiptPath.Length -gt 32767 -or
        $validationReceiptPath -match '[\x00-\x1f\x7f]' -or
        $validationReceipt.GetProperty('bytes').ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $validationReceipt.GetProperty('bytes').TryGetInt64([ref]$validationReceiptBytes) -or
        $validationReceiptBytes -le 0 -or
        $validationReceiptSha256 -cnotmatch '^[0-9a-f]{64}$' -or
        $validationReceipt.GetProperty('schema').GetString() -cne 'codehangar/qa-validation-receipt/3' -or
        $validationReceipt.GetProperty('expectedSha256').GetString() -cne $validationReceiptSha256 -or
        $validationReceipt.GetProperty('expectedHashMatchedBeforeBuildAndNetwork').ValueKind -ne [System.Text.Json.JsonValueKind]::True -or
        $validationReceipt.GetProperty('readLockHeldThroughReceiptPublication').ValueKind -ne [System.Text.Json.JsonValueKind]::True) {
      throw 'The JEV live validation-receipt custody evidence is invalid.'
    }

    $source = $root.GetProperty('source')
    Assert-CodeHangarJsonObjectProperties -Element $source -Expected @(
      'head', 'tree', 'branch', 'trackedFilesSha256', 'trackedFileCount', 'readLockCount', 'readLocksHeldThroughout'
    ) -Label 'The JEV live receipt source'
    foreach ($name in @('head', 'tree', 'branch', 'trackedFilesSha256')) {
      if ($source.GetProperty($name).ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
        throw "The JEV live receipt source.$name value must be a string."
      }
    }
    [long]$trackedFileCount = 0
    [long]$sourceReadLockCount = 0
    $branch = $source.GetProperty('branch').GetString()
    if ($source.GetProperty('head').GetString() -cne $ExpectedSourceCommit -or
        $source.GetProperty('tree').GetString() -cne $ExpectedSourceTree -or
        [string]::IsNullOrWhiteSpace($branch) -or $branch.Length -gt 256 -or $branch -match '[\x00-\x1f\x7f]' -or
        $source.GetProperty('trackedFilesSha256').GetString() -cnotmatch '^[0-9a-f]{64}$' -or
        $source.GetProperty('trackedFileCount').ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $source.GetProperty('trackedFileCount').TryGetInt64([ref]$trackedFileCount) -or
        $source.GetProperty('readLockCount').ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
        -not $source.GetProperty('readLockCount').TryGetInt64([ref]$sourceReadLockCount) -or
        $trackedFileCount -le 0 -or $sourceReadLockCount -ne $trackedFileCount -or
        $source.GetProperty('readLocksHeldThroughout').ValueKind -ne [System.Text.Json.JsonValueKind]::True) {
      throw 'The JEV live receipt source does not describe the expected continuously locked source.'
    }

    $artifacts = $root.GetProperty('artifacts')
    Assert-CodeHangarJsonObjectProperties -Element $artifacts -Expected @('script', 'example', 'executable', 'tools') -Label 'The JEV live receipt artifacts'
    $tools = $artifacts.GetProperty('tools')
    Assert-CodeHangarJsonObjectProperties -Element $tools -Expected @('pwsh', 'git', 'cargo', 'rustc') -Label 'The JEV live receipt tools'
    $toolHashes = @{}
    foreach ($name in @('cargo', 'rustc')) {
      $tool = $tools.GetProperty($name)
      Assert-CodeHangarJsonObjectProperties -Element $tool -Expected @('name', 'bytes', 'sha256') -Label "The JEV live receipt $name tool"
      [long]$toolBytes = 0
      if ($tool.GetProperty('name').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
          $tool.GetProperty('name').GetString() -cne "$name.exe" -or
          $tool.GetProperty('bytes').ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
          -not $tool.GetProperty('bytes').TryGetInt64([ref]$toolBytes) -or $toolBytes -le 0 -or
          $tool.GetProperty('sha256').ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
          $tool.GetProperty('sha256').GetString() -cnotmatch '^[0-9a-f]{64}$') {
        throw "The JEV live receipt $name tool evidence is invalid."
      }
      $toolHashes[$name] = $tool.GetProperty('sha256').GetString()
    }

    $buildNames = @(
      'schema', 'sourceMode', 'sourceSnapshotSha256', 'sourceFileCount',
      'cargoHomeMode', 'cargoConfigState', 'cargoConfigSearchSha256', 'cargoConfigSearchCount',
      'cargoConfigPolicySha256', 'generatedCargoConfigCount', 'bootstrapCargoSha256',
      'bootstrapRustcSha256', 'cargoSha256', 'cargoVersionSha256', 'rustcSha256',
      'rustcVersionSha256', 'sourceCargoHomePathSha256', 'rustupHomePathSha256',
      'rustupSysrootPathSha256', 'cargoRegistryCachePathSha256', 'cargoRegistryIndexPathSha256',
      'cargoInputFileSetSha256', 'cargoInputFileCount', 'cargoInputReadLockCount',
      'toolchainFileSetSha256', 'toolchainFileCount', 'toolchainReadLockCount',
      'exactSysrootTools', 'cargoInputsLocked', 'cargoInputsCopiedToIsolatedHome',
      'toolchainFilesLocked', 'isolatedTarget', 'cargoConfigsLocked', 'sourceVerifiedAfterBuild',
      'contractSha256'
    )
    $build = $root.GetProperty('build')
    Assert-CodeHangarJsonObjectProperties -Element $build -Expected $buildNames -Label 'The JEV live receipt build contract'
    $stringNames = @(
      'schema', 'sourceMode', 'sourceSnapshotSha256', 'cargoHomeMode', 'cargoConfigState',
      'cargoConfigSearchSha256', 'cargoConfigPolicySha256', 'bootstrapCargoSha256',
      'bootstrapRustcSha256', 'cargoSha256', 'cargoVersionSha256', 'rustcSha256',
      'rustcVersionSha256', 'sourceCargoHomePathSha256', 'rustupHomePathSha256',
      'rustupSysrootPathSha256', 'cargoRegistryCachePathSha256', 'cargoRegistryIndexPathSha256',
      'cargoInputFileSetSha256', 'toolchainFileSetSha256', 'contractSha256'
    )
    $countNames = @(
      'sourceFileCount', 'cargoConfigSearchCount', 'generatedCargoConfigCount',
      'cargoInputFileCount', 'cargoInputReadLockCount', 'toolchainFileCount', 'toolchainReadLockCount'
    )
    $booleanNames = @(
      'exactSysrootTools', 'cargoInputsLocked', 'cargoInputsCopiedToIsolatedHome',
      'toolchainFilesLocked', 'isolatedTarget', 'cargoConfigsLocked', 'sourceVerifiedAfterBuild'
    )
    $stringValues = @{}
    foreach ($name in $stringNames) {
      $property = $build.GetProperty($name)
      if ($property.ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
        throw "The JEV live receipt build.$name value must be a string."
      }
      $stringValues[$name] = $property.GetString()
    }
    $countValues = @{}
    foreach ($name in $countNames) {
      [long]$value = 0
      $property = $build.GetProperty($name)
      if ($property.ValueKind -ne [System.Text.Json.JsonValueKind]::Number -or
          -not $property.TryGetInt64([ref]$value)) {
        throw "The JEV live receipt build.$name value must be an integer."
      }
      $countValues[$name] = $value
    }
    foreach ($name in $booleanNames) {
      if ($build.GetProperty($name).ValueKind -ne [System.Text.Json.JsonValueKind]::True) {
        throw "The JEV live receipt build.$name value must be true."
      }
    }
    foreach ($name in @($stringNames | Where-Object { $_ -notin @('schema', 'sourceMode', 'cargoHomeMode', 'cargoConfigState') })) {
      if ($stringValues[$name] -cnotmatch '^[0-9a-f]{64}$') {
        throw "The JEV live receipt build.$name value must be a lowercase SHA-256."
      }
    }
    $policy = [ordered]@{
      source = 'exact tracked-file snapshot copied from held read locks'
      workingDirectory = 'new isolated directory outside the source snapshot'
      cargoHome = 'new isolated directory with generated locked configuration'
      cargoInputs = 'Cargo.lock checksum-bound crate archives and sparse index copied under read locks; offline only'
      target = 'new isolated target directory'
      rustc = 'exact hash-bound executable'
      rustcWrapper = 'disabled by explicit child environment'
      cargoConfigs = 'generated exact files held under read locks'
    }
    $expectedPolicySha256 = Get-StringSha256 -Value ($policy | ConvertTo-Json -Compress)
    if ($stringValues.schema -cne 'codehangar/jev-isolated-build/1' -or
        $stringValues.sourceMode -cne 'tracked-snapshot-copy' -or
        $stringValues.cargoHomeMode -cne 'isolated-config-home' -or
        $stringValues.cargoConfigState -cne 'absent' -or
        $stringValues.sourceSnapshotSha256 -cne $source.GetProperty('trackedFilesSha256').GetString() -or
        $countValues.sourceFileCount -ne $trackedFileCount -or
        $countValues.cargoConfigSearchCount -le 0 -or
        $stringValues.cargoConfigPolicySha256 -cne $expectedPolicySha256 -or
        $countValues.generatedCargoConfigCount -ne 6 -or
        $stringValues.cargoSha256 -cne $toolHashes.cargo -or
        $stringValues.rustcSha256 -cne $toolHashes.rustc -or
        $countValues.cargoInputFileCount -le 0 -or
        $countValues.cargoInputReadLockCount -ne $countValues.cargoInputFileCount -or
        $countValues.toolchainFileCount -le 0 -or
        $countValues.toolchainReadLockCount -ne $countValues.toolchainFileCount) {
      throw 'The JEV live receipt isolated build contract is semantically invalid.'
    }

    $canonicalBuild = [ordered]@{}
    foreach ($name in @($buildNames | Where-Object { $_ -cne 'contractSha256' })) {
      if ($name -in $stringNames) { $canonicalBuild[$name] = [string]$stringValues[$name] }
      elseif ($name -in $countNames) { $canonicalBuild[$name] = [long]$countValues[$name] }
      else { $canonicalBuild[$name] = $true }
    }
    $calculatedContractSha256 = Get-StringSha256 -Value ($canonicalBuild | ConvertTo-Json -Compress)
    if ($stringValues.contractSha256 -cne $calculatedContractSha256) {
      throw 'The JEV live receipt isolated build contract SHA-256 is invalid.'
    }

    # Which provider the live call proved; the tracked -Verify child re-validates the whole
    # result and must report the same provider.
    $evidence = $root.GetProperty('evidence')
    $validatedNames = @($evidence.EnumerateObject() | Where-Object { $_.Name -ceq 'validated' })
    if ($validatedNames.Count -ne 1 -or $validatedNames[0].Value.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) {
      throw 'The JEV live receipt does not record which provider answered.'
    }
    $validatedResult = $validatedNames[0].Value
    $providerValues = @{}
    foreach ($name in @('provider', 'endpoint', 'requestedModel')) {
      $found = @($validatedResult.EnumerateObject() | Where-Object { $_.Name -ceq $name })
      if ($found.Count -ne 1 -or $found[0].Value.ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
        throw 'The JEV live receipt does not record which provider answered.'
      }
      $providerValues[$name] = $found[0].Value.GetString()
    }
    $providerName = [string]$providerValues.provider
    if (-not $script:CodeHangarJevLiveProviders.ContainsKey($providerName) -or
        $providerName -cnotin @('typesafe', 'openrouter')) {
      throw 'The JEV live receipt names an unknown provider.'
    }
    $providerProfile = $script:CodeHangarJevLiveProviders[$providerName]
    if ([string]$providerValues.endpoint -cne $providerProfile.Endpoint -or
        [string]$providerValues.requestedModel -cne $providerProfile.RequestedModel) {
      throw 'The JEV live receipt endpoint or requested model does not match its provider.'
    }
    return [pscustomobject]@{
      SourceFileCount = $trackedFileCount
      ContractSha256 = $calculatedContractSha256
      Provider = $providerName
    }
  } finally {
    if ($null -ne $document) { $document.Dispose() }
    if ($null -ne $bytes) { [System.Array]::Clear($bytes, 0, $bytes.Length) }
    $ReceiptStream.Position = 0
  }
}

function Assert-CodeHangarExpectedJevLiveReceiptHash {
  param(
    [Parameter(Mandatory = $true)][System.IO.FileStream]$ReceiptStream,
    [Parameter(Mandatory = $true)][string]$ExpectedSha256
  )

  $actualSha256 = (Get-LockedStreamSha256 -Stream $ReceiptStream).ToLowerInvariant()
  if ($ExpectedSha256 -cnotmatch '^[0-9A-Fa-f]{64}$' -or
      $actualSha256 -cne $ExpectedSha256.ToLowerInvariant()) {
    throw 'The JEV live receipt does not match -ExpectedJevLiveReceiptSha256.'
  }
  return $actualSha256
}

function Copy-VerifiedCodeHangarJevLiveArtifacts {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$JevLiveReceiptPath,
    [Parameter(Mandatory = $true)][string]$ExpectedJevLiveReceiptSha256,
    [Parameter(Mandatory = $true)][string]$SigningDirectory,
    [Parameter(Mandatory = $true)][string]$ExpectedSourceCommit
  )

  $receiptInput = if ([System.IO.Path]::IsPathRooted($JevLiveReceiptPath)) {
    $JevLiveReceiptPath
  } else {
    Join-Path $RepoRoot $JevLiveReceiptPath
  }
  $receiptPath = Assert-RegularReleaseFile -Path ([System.IO.Path]::GetFullPath($receiptInput)) -Label 'The JEV live receipt'
  if ([System.IO.Path]::GetFileName($receiptPath) -cne $script:CodeHangarJevLiveReceiptFileName) {
    throw "-JevLiveReceiptPath must name the canonical $script:CodeHangarJevLiveReceiptFileName file."
  }
  $logPath = Assert-RegularReleaseFile `
    -Path (Join-Path ([System.IO.Path]::GetDirectoryName($receiptPath)) $script:CodeHangarJevLiveLogFileName) `
    -Label 'The sibling JEV live smoke log'
  $runnerRelative = 'scripts/run-jev-live-smoke.ps1'
  $runnerPath = Assert-RegularReleaseFile -Path (Join-Path $RepoRoot $runnerRelative.Replace('/', '\')) -Label 'The tracked JEV live evidence runner'
  $tracked = Invoke-CodeHangarGit `
    -RepoRoot $RepoRoot `
    -GitExecutable $script:CodeHangarReleaseToolchain.Git `
    -Arguments @('ls-files', '--error-unmatch', '--', $runnerRelative)
  if ($tracked.ExitCode -ne 0 -or $tracked.Stdout.Trim() -cne $runnerRelative) {
    throw 'Connector PrepareSigning requires scripts/run-jev-live-smoke.ps1 to be tracked by the prepared source commit.'
  }
  $pwsh = Resolve-CodeHangarReleaseExecutable -Name 'pwsh' -RepoRoot $RepoRoot -RequireAuthenticode
  $receiptLock = $null
  $logLock = $null
  $runnerLock = $null
  $pwshLock = $null
  try {
    $receiptLock = Open-ReleaseArtifactReadLock -Path $receiptPath -Label 'The verified JEV live receipt source'
    # Anchor the same write/delete-denying stream used by every subsequent
    # parser/verifier/copy step to the hash recorded outside this preparation.
    $receiptSha256 = Assert-CodeHangarExpectedJevLiveReceiptHash `
      -ReceiptStream $receiptLock `
      -ExpectedSha256 $ExpectedJevLiveReceiptSha256
    $logLock = Open-ReleaseArtifactReadLock -Path $logPath -Label 'The verified JEV live smoke log source'
    $runnerLock = Open-ReleaseArtifactReadLock -Path $runnerPath -Label 'The tracked JEV live evidence runner'
    $pwshLock = Open-ReleaseArtifactReadLock -Path $pwsh -Label 'The trusted PowerShell verifier executable'
    if ((Get-AuthenticodeSignature -LiteralPath $pwsh -ErrorAction Stop).Status -ne [System.Management.Automation.SignatureStatus]::Valid) {
      throw 'The locked PowerShell verifier executable does not have a valid Authenticode signature.'
    }
    $sourceCommitBefore = Get-CodeHangarCleanSourceCommit `
      -RepoRoot $RepoRoot `
      -Label 'JEV live evidence verification' `
      -GitExecutable $script:CodeHangarReleaseToolchain.Git
    if ($sourceCommitBefore -cne $ExpectedSourceCommit) {
      throw 'The source commit changed before JEV live evidence verification.'
    }
    $sourceTreeResult = Invoke-CodeHangarGit `
      -RepoRoot $RepoRoot `
      -GitExecutable $script:CodeHangarReleaseToolchain.Git `
      -Arguments @('show', '-s', '--format=%T', 'HEAD')
    $expectedSourceTree = $sourceTreeResult.Stdout.Trim().ToLowerInvariant()
    if ($sourceTreeResult.ExitCode -ne 0 -or $expectedSourceTree -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$') {
      throw 'Could not determine the exact current source tree for JEV live evidence verification.'
    }
    $receiptContract = Assert-CodeHangarJevLiveReceiptBuildContract `
      -ReceiptStream $receiptLock `
      -ExpectedSourceCommit $ExpectedSourceCommit `
      -ExpectedSourceTree $expectedSourceTree
    $receiptProvider = $script:CodeHangarJevLiveProviders[[string]$receiptContract.Provider]
    $verification = Invoke-CodeHangarBoundedChildProcess `
      -Executable $pwsh `
      -Arguments @(
        '-NoLogo', '-NoProfile', '-NonInteractive', '-File', $runnerPath,
        '-Verify', '-ReceiptPath', $receiptPath, '-RequireCurrentSource'
      ) `
      -WorkingDirectory $RepoRoot `
      -TimeoutMilliseconds 300000 `
      -MaximumStdoutBytes 65536 `
      -MaximumStderrBytes 65536 `
      -TrustedPathDirectories @(
        [System.IO.Path]::GetDirectoryName($script:CodeHangarReleaseToolchain.Git),
        [System.IO.Path]::GetDirectoryName($script:CodeHangarReleaseToolchain.Cargo),
        [System.IO.Path]::GetDirectoryName($script:CodeHangarReleaseToolchain.Rustc),
        [System.Environment]::GetFolderPath([System.Environment+SpecialFolder]::System)
      ) `
      -ReadOnlySourceCargoHome `
      -Label 'Tracked JEV live evidence verification'
    try {
      $verificationText = [System.Text.UTF8Encoding]::new($false, $true).GetString($verification.StdoutBytes).TrimEnd([char[]]@("`r", "`n"))
    } catch [System.Text.DecoderFallbackException] {
      throw 'Tracked JEV live evidence verification output is not strict UTF-8.'
    }
    if ([string]::IsNullOrWhiteSpace($verificationText) -or $verificationText.IndexOf([char]0) -ge 0) {
      throw 'Tracked JEV live evidence verification returned invalid output.'
    }
    if ($verificationText.IndexOf("`n", [System.StringComparison]::Ordinal) -ge 0 -or
        $verificationText.IndexOf("`r", [System.StringComparison]::Ordinal) -ge 0) {
      throw 'Tracked JEV live evidence verification output must be exactly one JSON line.'
    }
    $verificationDocument = $null
    try {
      $verificationDocument = [System.Text.Json.JsonDocument]::Parse($verificationText)
      $verificationRoot = $verificationDocument.RootElement
      if ($verificationRoot.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) {
        throw 'Tracked JEV live evidence verification output must be a JSON object.'
      }
      $expectedVerificationProperties = @(
        'schema', 'status', 'provider', 'endpoint', 'requestedModel', 'sourceHead', 'sourceTree',
        'receiptSha256', 'logSha256', 'resolvedModel', 'choice'
      )
      $actualVerificationProperties = @($verificationRoot.EnumerateObject() | ForEach-Object { $_.Name } | Sort-Object)
      if (($actualVerificationProperties -join "`n") -cne (@($expectedVerificationProperties | Sort-Object) -join "`n")) {
        throw 'Tracked JEV live evidence verification output has unexpected, missing or duplicate fields.'
      }
      $verificationValues = [ordered]@{}
      foreach ($name in $expectedVerificationProperties) {
        $property = $verificationRoot.GetProperty($name)
        if ($property.ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
          throw "Tracked JEV live evidence verification output.$name must be a string."
        }
        $verificationValues[$name] = $property.GetString()
      }
      $verificationResult = [pscustomobject]$verificationValues
    } catch [System.Text.Json.JsonException] {
      throw "Tracked JEV live evidence verification did not return strict JSON: $($_.Exception.Message)"
    } finally {
      if ($null -ne $verificationDocument) { $verificationDocument.Dispose() }
    }
    if ([string]$verificationResult.schema -cne $script:CodeHangarJevLiveVerificationSchema -or
        [string]$verificationResult.status -cne 'verified' -or
        [string]$verificationResult.provider -cne [string]$receiptContract.Provider -or
        [string]$verificationResult.endpoint -cne [string]$receiptProvider.Endpoint -or
        [string]$verificationResult.requestedModel -cne [string]$receiptProvider.RequestedModel -or
        [string]$verificationResult.sourceHead -cne $ExpectedSourceCommit -or
        [string]$verificationResult.sourceTree -cne $expectedSourceTree -or
        [string]$verificationResult.receiptSha256 -cnotmatch '^[0-9a-f]{64}$' -or
        [string]$verificationResult.logSha256 -cnotmatch '^[0-9a-f]{64}$' -or
        [string]$verificationResult.resolvedModel -cnotmatch [string]$receiptProvider.ResolvedModelPattern -or
        [string]$verificationResult.choice -cnotin @('yes', 'no', 'needs_user_review')) {
      throw 'Tracked JEV live evidence verification did not report a supported verified result.'
    }
    $sourceCommitAfter = Get-CodeHangarCleanSourceCommit `
      -RepoRoot $RepoRoot `
      -Label 'JEV live evidence verification, after the verifier' `
      -GitExecutable $script:CodeHangarReleaseToolchain.Git
    $sourceTreeAfterResult = Invoke-CodeHangarGit `
      -RepoRoot $RepoRoot `
      -GitExecutable $script:CodeHangarReleaseToolchain.Git `
      -Arguments @('show', '-s', '--format=%T', 'HEAD')
    $sourceTreeAfter = $sourceTreeAfterResult.Stdout.Trim().ToLowerInvariant()
    if ($sourceCommitAfter -cne $ExpectedSourceCommit -or
        $sourceTreeAfterResult.ExitCode -ne 0 -or
        $sourceTreeAfter -cne $expectedSourceTree) {
      throw 'The source changed during JEV live evidence verification.'
    }
    $receiptEvidence = Get-StableReleaseArtifactEvidence -Path $receiptPath -Label 'The verified JEV live receipt source'
    $logEvidence = Get-StableReleaseArtifactEvidence -Path $logPath -Label 'The verified JEV live smoke log source'
    if ([string]$verificationResult.receiptSha256 -cne $receiptEvidence.Sha256 -or
        [string]$verificationResult.logSha256 -cne $logEvidence.Sha256) {
      throw 'Tracked JEV live evidence verification output does not bind the locked source artifacts.'
    }
    $receiptCopy = Set-NewExactReleaseArtifact `
      -SourcePath $receiptPath `
      -DestinationPath (Join-Path $SigningDirectory $script:CodeHangarJevLiveReceiptFileName) `
      -Label 'Prepared JEV live receipt continuity copy' `
      -ExpectedSha256 $receiptEvidence.Sha256
    $logCopy = Set-NewExactReleaseArtifact `
      -SourcePath $logPath `
      -DestinationPath (Join-Path $SigningDirectory $script:CodeHangarJevLiveLogFileName) `
      -Label 'Prepared JEV live smoke log continuity copy' `
      -ExpectedSha256 $logEvidence.Sha256
    return [pscustomobject]@{ Receipt = $receiptCopy; Log = $logCopy }
  } finally {
    if ($null -ne $pwshLock) { $pwshLock.Dispose() }
    if ($null -ne $runnerLock) { $runnerLock.Dispose() }
    if ($null -ne $logLock) { $logLock.Dispose() }
    if ($null -ne $receiptLock) { $receiptLock.Dispose() }
  }
}

function Assert-ReceiptBoundCodeHangarJevLiveArtifacts {
  param(
    [Parameter(Mandatory = $true)]$Preparation,
    [Parameter(Mandatory = $true)][string]$Label
  )

  if ($null -eq $Preparation.JevLiveReceipt -or $null -eq $Preparation.JevLiveLog) {
    throw "$Label is missing the receipt-bound JEV live evidence."
  }
  foreach ($artifact in @(
      @{ Evidence = $Preparation.JevLiveReceipt; Receipt = $Preparation.Receipt.artifacts.jev_live_receipt; Name = 'receipt' },
      @{ Evidence = $Preparation.JevLiveLog; Receipt = $Preparation.Receipt.artifacts.jev_live_log; Name = 'smoke log' }
    )) {
    $current = Get-StableReleaseArtifactEvidence -Path $artifact.Evidence.Path -Label "$Label $($artifact.Name)"
    if ($current.Length -ne [long]$artifact.Receipt.length -or
        $current.Sha256 -cne [string]$artifact.Receipt.sha256) {
      throw "$Label $($artifact.Name) no longer matches the PrepareSigning receipt."
    }
  }
}

function Remove-ExactReleaseArtifact {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if (-not (Test-Path -LiteralPath $Path)) { return }
  $item = Get-Item -LiteralPath $Path -Force
  if ($item.PSIsContainer -or (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "Refusing to remove a non-regular/reparse ${Label}: $Path"
  }
  Remove-Item -LiteralPath $item.FullName -Force -ErrorAction Stop
}

function Remove-StagedReleaseArtifacts {
  param([Parameter(Mandatory = $true)][string]$SidecarDir)

  if (-not (Test-Path -LiteralPath $SidecarDir)) { return }
  Assert-FixedLocalPathChain -Path $SidecarDir -Label "The staged release-artifact directory" -RequireExisting
  $directory = Get-Item -LiteralPath $SidecarDir -Force
  if (-not $directory.PSIsContainer -or (($directory.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "The staged release-artifact path must be a real directory: $SidecarDir"
  }
  foreach ($pattern in @(
      "code-hangar-elevated-*.exe",
      "code-hangar-mcp-*.exe",
      "code-hangar-x86_64-pc-windows-msvc.exe",
      $script:CodeHangarReleaseManifestFileName
    )) {
    foreach ($item in @(Get-ChildItem -LiteralPath $SidecarDir -Filter $pattern -File -Force -ErrorAction Stop)) {
      if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw "Refusing to remove a reparse staged release artifact: $($item.FullName)"
      }
      Remove-Item -LiteralPath $item.FullName -Force -ErrorAction Stop
    }
  }
}

function Assert-ExactObjectPropertyNames {
  param(
    [Parameter(Mandatory = $true)]$Object,
    [Parameter(Mandatory = $true)][string[]]$Expected,
    [Parameter(Mandatory = $true)][string]$Label
  )
  if ($null -eq $Object) { throw "$Label is missing." }
  $actual = @($Object.PSObject.Properties.Name | Sort-Object)
  $wanted = @($Expected | Sort-Object)
  if (($actual -join "`n") -cne ($wanted -join "`n")) {
    throw "$Label has unexpected or missing fields (found: $($actual -join ', '))."
  }
}

function ConvertTo-SigningReceiptArtifact {
  param(
    [Parameter(Mandatory = $true)]$Evidence,
    [Parameter(Mandatory = $true)][string]$FileName,
    [switch]$IncludeAuthenticodeImageSha256
  )
  $artifact = [ordered]@{
    file_name = $FileName
    length = [long]$Evidence.Length
    sha256 = [string]$Evidence.Sha256
  }
  if ($IncludeAuthenticodeImageSha256) {
    $lockedEvidence = Get-CodeHangarAuthenticodeImageEvidence `
      -Path $Evidence.Path `
      -Label "Prepared $FileName"
    if ($lockedEvidence.Length -ne [long]$Evidence.Length -or
        $lockedEvidence.Sha256 -cne [string]$Evidence.Sha256) {
      throw "Prepared $FileName changed after its exact-copy evidence was recorded; refusing to write an ambiguous signing receipt."
    }
    $artifact.authenticode_image_sha256 = $lockedEvidence.ImageSha256
  }
  return $artifact
}

function New-CodeHangarFrontendSnapshot {
  param(
    [Parameter(Mandatory = $true)][string]$SigningDirectory,
    [Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition,
    [Parameter(Mandatory = $true)][string]$FrontendDistPath
  )

  Assert-FixedLocalPathChain -Path $SigningDirectory -Label "The signing-preparation directory" -RequireExisting
  $snapshotDirectory = Join-Path $SigningDirectory $script:CodeHangarFrontendSnapshotDirectoryName
  $manifestPath = Join-Path $SigningDirectory $script:CodeHangarFrontendSnapshotManifestFileName
  if (Test-Path -LiteralPath $snapshotDirectory) {
    throw "Prepared frontend snapshot directory already exists; refusing to overwrite it: $snapshotDirectory"
  }
  if (Test-Path -LiteralPath $manifestPath) {
    throw "Prepared frontend snapshot manifest already exists; refusing to overwrite it: $manifestPath"
  }
  $copy = Copy-CanonicalReleaseTree `
    -SourceRoot $FrontendDistPath `
    -DestinationRoot $snapshotDirectory `
    -Schema $script:CodeHangarFrontendSnapshotSchema `
    -Label "$Edition prepared frontend snapshot"
  $manifest = [ordered]@{
    schema = $script:CodeHangarFrontendSnapshotSchema
    edition = $Edition
    directory_name = $script:CodeHangarFrontendSnapshotDirectoryName
    file_count = [long]$copy.Destination.Count
    tree_sha256 = [string]$copy.Destination.Sha256
  }
  $manifestBytes = [System.Text.UTF8Encoding]::new($false).GetBytes(($manifest | ConvertTo-Json -Depth 5 -Compress))
  $stream = [System.IO.FileStream]::new($manifestPath, 'CreateNew', 'Write', 'None')
  try {
    $stream.Write($manifestBytes, 0, $manifestBytes.Length)
    $stream.Flush($true)
  } finally {
    $stream.Dispose()
  }
  $manifestEvidence = Get-StableReleaseArtifactEvidence -Path $manifestPath -Label "The prepared frontend snapshot manifest"
  return [pscustomobject]@{
    Directory = $snapshotDirectory
    Manifest = $manifestEvidence
    Tree = $copy.Destination
  }
}

function Assert-CodeHangarFrontendSnapshotReceipt {
  param(
    [Parameter(Mandatory = $true)]$Frontend,
    [Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition,
    [Parameter(Mandatory = $true)][string]$Label
  )

  Assert-ExactObjectPropertyNames -Object $Frontend -Expected @("directory_name", "manifest", "tree") -Label $Label
  if ([string]$Frontend.directory_name -cne $script:CodeHangarFrontendSnapshotDirectoryName) {
    throw "$Label directory name must be exactly $script:CodeHangarFrontendSnapshotDirectoryName."
  }
  Assert-SigningReceiptArtifact `
    -Artifact $Frontend.manifest `
    -ExpectedFileName $script:CodeHangarFrontendSnapshotManifestFileName `
    -Label "$Label manifest"
  Assert-ExactObjectPropertyNames -Object $Frontend.tree -Expected @("file_count", "sha256") -Label "$Label tree"
  if ([string]$Frontend.tree.file_count -cnotmatch '^[1-9][0-9]*$') {
    throw "$Label tree file count must be a positive decimal integer."
  }
  if ([string]$Frontend.tree.sha256 -cnotmatch '^[0-9a-f]{64}$') {
    throw "$Label tree SHA-256 must be 64 lowercase hexadecimal characters."
  }
}

function Read-AndValidateCodeHangarFrontendSnapshot {
  param(
    [Parameter(Mandatory = $true)][string]$SigningDirectory,
    [Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition,
    [Parameter(Mandatory = $true)]$FrontendReceipt
  )

  Assert-CodeHangarFrontendSnapshotReceipt -Frontend $FrontendReceipt -Edition $Edition -Label "The prepared frontend snapshot receipt"
  $directory = [System.IO.Path]::GetFullPath($SigningDirectory)
  Assert-FixedLocalPathChain -Path $directory -Label "The signing-preparation directory" -RequireExisting
  $snapshotDirectory = Join-Path $directory $script:CodeHangarFrontendSnapshotDirectoryName
  $manifestPath = Assert-RegularReleaseFile `
    -Path (Join-Path $directory $script:CodeHangarFrontendSnapshotManifestFileName) `
    -Label "The prepared frontend snapshot manifest"
  $manifestStream = $null
  $manifestReader = $null
  try {
    $manifestStream = [System.IO.FileStream]::new(
      $manifestPath,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    $manifestLength = $manifestStream.Length
    if ($manifestLength -le 0 -or $manifestLength -gt 64KB) {
      throw "The prepared frontend snapshot manifest must be non-empty and no larger than 64 KiB."
    }
    $manifestSha256 = (Get-LockedStreamSha256 -Stream $manifestStream).ToLowerInvariant()
    if ($manifestLength -ne [long]$FrontendReceipt.manifest.length -or
        $manifestSha256 -cne [string]$FrontendReceipt.manifest.sha256) {
      throw "The prepared frontend snapshot manifest no longer matches the signing receipt."
    }
    $manifestReader = [System.IO.StreamReader]::new(
      $manifestStream,
      [System.Text.UTF8Encoding]::new($false, $true),
      $false,
      4096,
      $true
    )
    try {
      $manifest = $manifestReader.ReadToEnd() | ConvertFrom-Json -DateKind String
    } catch {
      throw "The prepared frontend snapshot manifest is not strict UTF-8 JSON: $($_.Exception.Message)"
    }
    if ($manifestStream.Length -ne $manifestLength) {
      throw "The prepared frontend snapshot manifest changed while it was read."
    }
    $manifestEvidence = [pscustomobject]@{
      Path = $manifestPath
      FileName = [System.IO.Path]::GetFileName($manifestPath)
      Length = [long]$manifestLength
      Sha256 = $manifestSha256
    }
  } finally {
    if ($null -ne $manifestReader) { $manifestReader.Dispose() }
    if ($null -ne $manifestStream) { $manifestStream.Dispose() }
  }
  Assert-ExactObjectPropertyNames -Object $manifest -Expected @("schema", "edition", "directory_name", "file_count", "tree_sha256") -Label "The prepared frontend snapshot manifest"
  if ([string]$manifest.schema -cne $script:CodeHangarFrontendSnapshotSchema) { throw "The prepared frontend snapshot manifest schema is unsupported." }
  if ([string]$manifest.edition -cne $Edition) { throw "The prepared frontend snapshot manifest edition does not match $Edition." }
  if ([string]$manifest.directory_name -cne $script:CodeHangarFrontendSnapshotDirectoryName) {
    throw "The prepared frontend snapshot manifest directory name is invalid."
  }
  if ([string]$manifest.file_count -cnotmatch '^[1-9][0-9]*$' -or
      [long]$manifest.file_count -ne [long]$FrontendReceipt.tree.file_count) {
    throw "The prepared frontend snapshot manifest file count does not match the signing receipt."
  }
  if ([string]$manifest.tree_sha256 -cnotmatch '^[0-9a-f]{64}$' -or
      [string]$manifest.tree_sha256 -cne [string]$FrontendReceipt.tree.sha256) {
    throw "The prepared frontend snapshot manifest tree SHA-256 does not match the signing receipt."
  }
  $tree = Assert-CanonicalReleaseTreeEvidence `
    -Root $snapshotDirectory `
    -Schema $script:CodeHangarFrontendSnapshotSchema `
    -Label "The prepared frontend snapshot" `
    -ExpectedCount ([long]$FrontendReceipt.tree.file_count) `
    -ExpectedSha256 ([string]$FrontendReceipt.tree.sha256)
  return [pscustomobject]@{
    Directory = $snapshotDirectory
    Manifest = $manifestEvidence
    Tree = $tree
  }
}

function Assert-CodeHangarFrontendSnapshotState {
  param(
    [Parameter(Mandatory = $true)]$FrontendSnapshot,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $manifest = Get-StableReleaseArtifactEvidence -Path $FrontendSnapshot.Manifest.Path -Label "$Label manifest"
  if ($manifest.Length -ne [long]$FrontendSnapshot.Manifest.Length -or
      $manifest.Sha256 -cne [string]$FrontendSnapshot.Manifest.Sha256) {
    throw "$Label manifest no longer matches the receipt-bound bytes."
  }
  return (Assert-CanonicalReleaseTreeEvidence `
    -Root $FrontendSnapshot.Directory `
    -Schema $script:CodeHangarFrontendSnapshotSchema `
    -Label $Label `
    -ExpectedCount ([long]$FrontendSnapshot.Tree.Count) `
    -ExpectedSha256 ([string]$FrontendSnapshot.Tree.Sha256))
}

function Open-CodeHangarFrontendSnapshotReadLocks {
  param(
    [Parameter(Mandatory = $true)]$FrontendSnapshot,
    [Parameter(Mandatory = $true)][string]$Label
  )

  [void](Assert-CodeHangarFrontendSnapshotState -FrontendSnapshot $FrontendSnapshot -Label $Label)
  $treeLocks = $null
  $manifestLock = $null
  try {
    $treeLocks = Open-CanonicalReleaseTreeReadLocks `
      -Root $FrontendSnapshot.Directory `
      -Schema $script:CodeHangarFrontendSnapshotSchema `
      -Label $Label `
      -ExpectedCount ([long]$FrontendSnapshot.Tree.Count) `
      -ExpectedSha256 ([string]$FrontendSnapshot.Tree.Sha256)
    $manifestLock = Open-ReleaseArtifactReadLock -Path $FrontendSnapshot.Manifest.Path -Label "$Label manifest"
    [void](Assert-CodeHangarFrontendSnapshotState -FrontendSnapshot $FrontendSnapshot -Label $Label)
    return [pscustomobject]@{
      TreeLocks = $treeLocks.Locks
      ManifestLock = $manifestLock
    }
  } catch {
    if ($null -ne $manifestLock) { $manifestLock.Dispose() }
    if ($null -ne $treeLocks) { Close-ReleaseArtifactLocks -Locks $treeLocks.Locks }
    throw
  }
}

# A release is built from one exact commit with nothing else in the worktree: no local edits,
# nothing staged, no untracked files. Local git only. Returns the lowercase HEAD commit.
function Assert-CodeHangarCleanSourceState {
  param(
    [AllowEmptyString()][string]$Head,
    [int]$HeadExitCode,
    [AllowEmptyCollection()][string[]]$Porcelain,
    [int]$StatusExitCode,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $commit = ([string]$Head).Trim()
  if ($HeadExitCode -ne 0 -or $commit -cnotmatch '^[0-9a-fA-F]{40}([0-9a-fA-F]{24})?$') {
    throw "${Label}: Code Hangar couldn't read the current commit (git rev-parse HEAD), so it won't package. Package from a git checkout with at least one commit."
  }
  if ($StatusExitCode -ne 0) {
    throw "${Label}: Code Hangar couldn't check the worktree (git status), so it won't package."
  }
  $changes = @($Porcelain | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
  if ($changes.Count -gt 0) {
    $shown = ($changes | Select-Object -First 10) -join "; "
    throw "${Label}: the worktree has $($changes.Count) uncommitted or untracked change(s), so Code Hangar won't package it. Commit, stash or remove them and run again. First changes: $shown"
  }
  return $commit.ToLowerInvariant()
}

function Get-CodeHangarCleanSourceCommit {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$Label,
    [string]$GitExecutable
  )

  Assert-PackagingEnvironmentOverrides
  $context = Get-CodeHangarGitContext -RepoRoot $RepoRoot -GitExecutable $GitExecutable
  $headResult = Invoke-CodeHangarGit `
    -RepoRoot $context.RepoRoot `
    -GitExecutable $context.GitExecutable `
    -Arguments @('rev-parse', '--verify', 'HEAD')
  $statusResult = Invoke-CodeHangarGit `
    -RepoRoot $context.RepoRoot `
    -GitExecutable $context.GitExecutable `
    -Arguments @('status', '--porcelain=v1', '--untracked-files=all')
  $porcelain = if ([string]::IsNullOrEmpty($statusResult.Stdout)) {
    @()
  } else {
    @($statusResult.Stdout -split '\r?\n' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
  }
  return Assert-CodeHangarCleanSourceState `
    -Head $headResult.Stdout `
    -HeadExitCode $headResult.ExitCode `
    -Porcelain $porcelain `
    -StatusExitCode $statusResult.ExitCode `
    -Label $Label
}

function Assert-CodeHangarToolchainEvidence {
  param(
    [Parameter(Mandatory = $true)]$Evidence,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $propertyNames = @(
    'schema',
    'cargo_sha256',
    'cargo_version_sha256',
    'rustc_sha256',
    'rustc_version_sha256',
    'node_sha256',
    'node_version',
    'npm_cli_sha256',
    'npm_version',
    'git_sha256',
    'git_version',
    'cargo_config',
    'build_environment_sha256',
    'contract_sha256'
  )
  Assert-ExactObjectPropertyNames -Object $Evidence -Expected $propertyNames -Label $Label
  if ([string]$Evidence.schema -cne 'codehangar/release-toolchain/2') {
    throw "$Label schema is unsupported."
  }
  foreach ($name in @(
      'cargo_sha256',
      'cargo_version_sha256',
      'rustc_sha256',
      'rustc_version_sha256',
      'node_sha256',
      'npm_cli_sha256',
      'git_sha256',
      'build_environment_sha256',
      'contract_sha256'
    )) {
    if ([string]$Evidence.$name -cnotmatch '^[0-9a-f]{64}$') {
      throw "$Label $name must be 64 lowercase hexadecimal characters."
    }
  }
  if ([string]$Evidence.node_version -cnotmatch '^v[0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.-]+)?$') {
    throw "$Label Node.js version evidence is invalid."
  }
  if ([string]$Evidence.npm_version -cnotmatch '^[0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.-]+)?$') {
    throw "$Label npm version evidence is invalid."
  }
  if ([string]$Evidence.git_version -cnotmatch '^git version [0-9]+\.[0-9]+\.[0-9]+(?:\.[A-Za-z0-9.-]+)?(?:\.windows\.[0-9]+)?$') {
    throw "$Label Git version evidence is invalid."
  }
  if ([string]$Evidence.cargo_config -cne 'absent') {
    throw "$Label must prove that the Cargo configuration chain was absent."
  }
  $body = [ordered]@{
    schema = [string]$Evidence.schema
    cargo_sha256 = [string]$Evidence.cargo_sha256
    cargo_version_sha256 = [string]$Evidence.cargo_version_sha256
    rustc_sha256 = [string]$Evidence.rustc_sha256
    rustc_version_sha256 = [string]$Evidence.rustc_version_sha256
    node_sha256 = [string]$Evidence.node_sha256
    node_version = [string]$Evidence.node_version
    npm_cli_sha256 = [string]$Evidence.npm_cli_sha256
    npm_version = [string]$Evidence.npm_version
    git_sha256 = [string]$Evidence.git_sha256
    git_version = [string]$Evidence.git_version
    cargo_config = [string]$Evidence.cargo_config
    build_environment_sha256 = [string]$Evidence.build_environment_sha256
  }
  $calculated = Get-StringSha256 -Value ($body | ConvertTo-Json -Compress)
  if ($calculated -cne [string]$Evidence.contract_sha256) {
    throw "$Label contract hash is invalid."
  }
}

function Write-CodeHangarSigningReceipt {
  param(
    [Parameter(Mandatory = $true)][string]$SigningDirectory,
    [Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition,
    [Parameter(Mandatory = $true)][string]$Version,
    [Parameter(Mandatory = $true)][string]$TargetTriple,
    [Parameter(Mandatory = $true)][string]$PublicBlobHex,
    [Parameter(Mandatory = $true)][string]$CargoLockSha256,
    [Parameter(Mandatory = $true)][string]$BundleContractSha256,
    [Parameter(Mandatory = $true)][string]$SourceCommit,
    [Parameter(Mandatory = $true)]$ToolchainEvidence,
    [Parameter(Mandatory = $true)]$BuildInputEvidence,
    [Parameter(Mandatory = $true)]$GeneratedPackagingInputEvidence,
    [Parameter(Mandatory = $true)]$ParentEvidence,
    [Parameter(Mandatory = $true)]$HelperEvidence,
    [Parameter(Mandatory = $true)]$VerifierEvidence,
    [Parameter(Mandatory = $true)]$FrontendSnapshot,
    [Parameter(Mandatory = $true)]$IntelligenceEvidence,
    $McpEvidence,
    $CliEvidence,
    $JevLiveReceiptEvidence,
    $JevLiveLogEvidence
  )

  Assert-FixedLocalPathChain -Path $SigningDirectory -Label "The signing-preparation directory" -RequireExisting
  if ($SourceCommit -cnotmatch '^[0-9a-f]{40}([0-9a-f]{24})?$') {
    throw "The signing receipt source commit must be a full lowercase git commit id."
  }
  $receiptPath = Join-Path $SigningDirectory $script:CodeHangarSigningReceiptFileName
  if (Test-Path -LiteralPath $receiptPath) {
    throw "Signing receipt already exists; refusing to overwrite it: $receiptPath"
  }
  [void](Assert-CodeHangarFrontendSnapshotState -FrontendSnapshot $FrontendSnapshot -Label "The prepared frontend snapshot")
  [void](Assert-IntelligenceSnapshot -SigningDirectory $SigningDirectory -Evidence $IntelligenceEvidence)
  Assert-CodeHangarToolchainEvidence -Evidence $ToolchainEvidence -Label 'The prepared release toolchain'
  [void](Assert-CodeHangarBuildInputEvidence -Evidence $BuildInputEvidence -Label 'The prepared release build inputs')
  [void](Assert-CodeHangarGeneratedPackagingInputEvidence `
    -Evidence $GeneratedPackagingInputEvidence `
    -Label 'The prepared generated packaging inputs')
  $artifacts = [ordered]@{
    parent = ConvertTo-SigningReceiptArtifact -Evidence $ParentEvidence -FileName "code-hangar-desktop.exe" -IncludeAuthenticodeImageSha256
    helper = ConvertTo-SigningReceiptArtifact -Evidence $HelperEvidence -FileName "code-hangar-elevated.exe" -IncludeAuthenticodeImageSha256
    verifier = ConvertTo-SigningReceiptArtifact -Evidence $VerifierEvidence -FileName "code-hangar-release-verify.exe"
  }
  if ($Edition -eq "Connector") {
    if ($null -eq $McpEvidence) { throw "Connector signing preparation requires MCP evidence." }
    if ($null -eq $CliEvidence) { throw "Connector signing preparation requires CLI evidence." }
    if ($null -eq $JevLiveReceiptEvidence -or $null -eq $JevLiveLogEvidence) {
      throw "Connector signing preparation requires verified JEV live receipt and log evidence."
    }
    $artifacts.mcp = ConvertTo-SigningReceiptArtifact -Evidence $McpEvidence -FileName "code-hangar-mcp.exe"
    $artifacts.cli = ConvertTo-SigningReceiptArtifact -Evidence $CliEvidence -FileName "code-hangar.exe" -IncludeAuthenticodeImageSha256
    $artifacts.jev_live_receipt = ConvertTo-SigningReceiptArtifact -Evidence $JevLiveReceiptEvidence -FileName $script:CodeHangarJevLiveReceiptFileName
    $artifacts.jev_live_log = ConvertTo-SigningReceiptArtifact -Evidence $JevLiveLogEvidence -FileName $script:CodeHangarJevLiveLogFileName
  } elseif ($null -ne $McpEvidence) {
    throw "Local signing preparation must not contain MCP evidence."
  } elseif ($null -ne $CliEvidence) {
    throw "Local signing preparation must not contain CLI evidence."
  } elseif ($null -ne $JevLiveReceiptEvidence -or $null -ne $JevLiveLogEvidence) {
    throw "Local signing preparation must not contain JEV live evidence."
  }
  $frontend = [ordered]@{
    directory_name = $script:CodeHangarFrontendSnapshotDirectoryName
    manifest = ConvertTo-SigningReceiptArtifact `
      -Evidence $FrontendSnapshot.Manifest `
      -FileName $script:CodeHangarFrontendSnapshotManifestFileName
    tree = [ordered]@{
      file_count = [long]$FrontendSnapshot.Tree.Count
      sha256 = [string]$FrontendSnapshot.Tree.Sha256
    }
  }
  $receipt = [ordered]@{
    schema = $script:CodeHangarSigningReceiptSchema
    edition = $Edition
    version = $Version
    target_triple = $TargetTriple
    release_root_public_blob_hex = $PublicBlobHex
    cargo_lock_sha256 = $CargoLockSha256.ToLowerInvariant()
    bundle_contract_sha256 = $BundleContractSha256.ToLowerInvariant()
    source_commit = $SourceCommit
    toolchain = $ToolchainEvidence
    build_inputs = $BuildInputEvidence
    generated_packaging_inputs = $GeneratedPackagingInputEvidence
    prepared_at_utc = [datetime]::UtcNow.ToString("yyyy-MM-ddTHH:mm:ss.fffffffZ", [System.Globalization.CultureInfo]::InvariantCulture)
    frontend = $frontend
    intelligence = $IntelligenceEvidence
    artifacts = $artifacts
  }
  $json = $receipt | ConvertTo-Json -Depth 8
  $stream = [System.IO.FileStream]::new($receiptPath, 'CreateNew', 'Write', 'None')
  try {
    $bytes = [System.Text.UTF8Encoding]::new($false).GetBytes($json)
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Flush($true)
  } finally {
    $stream.Dispose()
  }
  return Get-StableReleaseArtifactEvidence -Path $receiptPath -Label "The signing receipt"
}

function Assert-SigningReceiptArtifact {
  param(
    [Parameter(Mandatory = $true)]$Artifact,
    [Parameter(Mandatory = $true)][string]$ExpectedFileName,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$RequireAuthenticodeImageSha256
  )
  $expectedProperties = if ($RequireAuthenticodeImageSha256) {
    @("file_name", "length", "sha256", "authenticode_image_sha256")
  } else {
    @("file_name", "length", "sha256")
  }
  Assert-ExactObjectPropertyNames -Object $Artifact -Expected $expectedProperties -Label $Label
  if ([string]$Artifact.file_name -cne $ExpectedFileName) {
    throw "$Label file name must be exactly $ExpectedFileName."
  }
  if ([long]$Artifact.length -le 0) { throw "$Label length must be positive." }
  if ([string]$Artifact.sha256 -cnotmatch '^[0-9a-f]{64}$') {
    throw "$Label SHA-256 must be 64 lowercase hexadecimal characters."
  }
  if ($RequireAuthenticodeImageSha256 -and
      [string]$Artifact.authenticode_image_sha256 -cnotmatch '^[0-9a-f]{64}$') {
    throw "$Label Authenticode image SHA-256 must be 64 lowercase hexadecimal characters."
  }
}

function Read-AndValidateCodeHangarSigningReceipt {
  param(
    [Parameter(Mandatory = $true)][string]$SigningDirectory,
    [Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition,
    [Parameter(Mandatory = $true)][string]$ExpectedVersion,
    [Parameter(Mandatory = $true)][string]$ExpectedTargetTriple,
    [Parameter(Mandatory = $true)][string]$ExpectedPublicBlobHex,
    [Parameter(Mandatory = $true)][string]$ExpectedCargoLockSha256,
    [Parameter(Mandatory = $true)][string]$ExpectedBundleContractSha256,
    [Parameter(Mandatory = $true)][string]$ExpectedReceiptSha256,
    [Parameter(Mandatory = $true)][string]$ExpectedSourceCommit,
    [Parameter(Mandatory = $true)]$ExpectedToolchainEvidence,
    [Parameter(Mandatory = $true)]$ExpectedBuildInputEvidence
  )

  if (-not [System.IO.Path]::IsPathFullyQualified($SigningDirectory)) {
    throw "-SigningDirectory must be fully qualified."
  }
  $directory = [System.IO.Path]::GetFullPath($SigningDirectory)
  Assert-FixedLocalPathChain -Path $directory -Label "The signing-preparation directory" -RequireExisting
  $receiptPath = Assert-RegularReleaseFile `
    -Path (Join-Path $directory $script:CodeHangarSigningReceiptFileName) `
    -Label "The signing receipt"
  $receiptStream = $null
  $receiptReader = $null
  try {
    # Hash and parse the same write/delete-denying open file. Closing the hash
    # handle before Get-Content would leave a replacement window in the very
    # check that anchors the preparation directory to an externally recorded
    # -ExpectedSigningReceiptSha256.
    $receiptStream = [System.IO.FileStream]::new(
      $receiptPath,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    $receiptLength = $receiptStream.Length
    if ($receiptLength -le 0 -or $receiptLength -gt 64KB) {
      throw "The signing receipt must be non-empty and no larger than 64 KiB."
    }
    $receiptSha256 = (Get-LockedStreamSha256 -Stream $receiptStream).ToLowerInvariant()
    if ($ExpectedReceiptSha256 -cnotmatch '^[0-9A-Fa-f]{64}$' -or
        $receiptSha256 -cne $ExpectedReceiptSha256.ToLowerInvariant()) {
      throw "The signing receipt does not match -ExpectedSigningReceiptSha256."
    }
    $receiptReader = [System.IO.StreamReader]::new(
      $receiptStream,
      [System.Text.UTF8Encoding]::new($false, $true),
      $false,
      4096,
      $true
    )
    try {
      $receipt = $receiptReader.ReadToEnd() | ConvertFrom-Json -DateKind String
    } catch {
      throw "The signing receipt is not strict UTF-8 JSON: $($_.Exception.Message)"
    }
    if ($receiptStream.Length -ne $receiptLength) {
      throw "The signing receipt changed while it was read."
    }
    $receiptEvidence = [pscustomobject]@{
      Path = $receiptPath
      FileName = [System.IO.Path]::GetFileName($receiptPath)
      Length = [long]$receiptLength
      Sha256 = $receiptSha256
    }
  } finally {
    if ($null -ne $receiptReader) { $receiptReader.Dispose() }
    if ($null -ne $receiptStream) { $receiptStream.Dispose() }
  }
  Assert-ExactObjectPropertyNames -Object $receipt -Expected @(
    "schema", "edition", "version", "target_triple", "release_root_public_blob_hex",
    "cargo_lock_sha256", "bundle_contract_sha256", "source_commit", "toolchain", "build_inputs", "generated_packaging_inputs", "prepared_at_utc", "frontend", "intelligence", "artifacts"
  ) -Label "The signing receipt"
  if ([string]$receipt.schema -cne $script:CodeHangarSigningReceiptSchema) { throw "The signing receipt schema is unsupported." }
  if ([string]$receipt.edition -cne $Edition) { throw "The signing receipt edition does not match $Edition." }
  if ([string]$receipt.version -cne $ExpectedVersion) { throw "The signing receipt version does not match $ExpectedVersion." }
  if ([string]$receipt.target_triple -cne $ExpectedTargetTriple) { throw "The signing receipt target triple does not match $ExpectedTargetTriple." }
  if ([string]$receipt.release_root_public_blob_hex -cne $ExpectedPublicBlobHex) { throw "The signing receipt release root does not match the explicit public blob." }
  if ([string]$receipt.cargo_lock_sha256 -cne $ExpectedCargoLockSha256.ToLowerInvariant()) { throw "Cargo.lock changed after PrepareSigning; rerun preparation from the intended source state." }
  if ([string]$receipt.bundle_contract_sha256 -cnotmatch '^[0-9a-f]{64}$' -or
      [string]$receipt.bundle_contract_sha256 -cne $ExpectedBundleContractSha256.ToLowerInvariant()) {
    throw "The canonical bundle contract changed after PrepareSigning; rerun preparation before bundling."
  }
  if ([string]$receipt.source_commit -cnotmatch '^[0-9a-f]{40}([0-9a-f]{24})?$' -or
      [string]$receipt.source_commit -cne $ExpectedSourceCommit.ToLowerInvariant()) {
    throw "The source commit changed after PrepareSigning (receipt $([string]$receipt.source_commit), now $ExpectedSourceCommit); check out the prepared commit or rerun preparation."
  }
  Assert-CodeHangarToolchainEvidence -Evidence $ExpectedToolchainEvidence -Label 'The current release toolchain'
  Assert-CodeHangarToolchainEvidence -Evidence $receipt.toolchain -Label 'The receipt release toolchain'
  if ([string]$receipt.toolchain.contract_sha256 -cne [string]$ExpectedToolchainEvidence.contract_sha256) {
    throw 'The release toolchain or build environment changed after PrepareSigning; rerun preparation.'
  }
  [void](Assert-CodeHangarBuildInputEvidence -Evidence $ExpectedBuildInputEvidence -Label 'The current release build inputs')
  [void](Assert-CodeHangarBuildInputEvidence -Evidence $receipt.build_inputs -Label 'The receipt release build inputs')
  if ([string]$receipt.build_inputs.contract_sha256 -cne [string]$ExpectedBuildInputEvidence.contract_sha256) {
    throw 'The Cargo, Rust, linker or Windows SDK build inputs changed after PrepareSigning; rerun preparation.'
  }
  [void](Assert-CodeHangarGeneratedPackagingInputEvidence `
    -Evidence $receipt.generated_packaging_inputs `
    -Label 'The receipt generated packaging inputs')
  $parsedPreparedAt = [datetime]::MinValue
  if (-not [datetime]::TryParseExact(
      [string]$receipt.prepared_at_utc,
      "yyyy-MM-ddTHH:mm:ss.fffffffZ",
      [System.Globalization.CultureInfo]::InvariantCulture,
      [System.Globalization.DateTimeStyles]::AssumeUniversal,
      [ref]$parsedPreparedAt
    )) {
    throw "The signing receipt timestamp is invalid."
  }

  $artifactNames = if ($Edition -eq "Connector") {
    @("parent", "helper", "verifier", "mcp", "cli", "jev_live_receipt", "jev_live_log")
  } else {
    @("parent", "helper", "verifier")
  }
  Assert-ExactObjectPropertyNames -Object $receipt.artifacts -Expected $artifactNames -Label "The signing receipt artifacts"
  Assert-SigningReceiptArtifact -Artifact $receipt.artifacts.parent -ExpectedFileName "code-hangar-desktop.exe" -Label "Prepared parent" -RequireAuthenticodeImageSha256
  Assert-SigningReceiptArtifact -Artifact $receipt.artifacts.helper -ExpectedFileName "code-hangar-elevated.exe" -Label "Prepared helper" -RequireAuthenticodeImageSha256
  Assert-SigningReceiptArtifact -Artifact $receipt.artifacts.verifier -ExpectedFileName "code-hangar-release-verify.exe" -Label "Prepared verifier"
  if ($Edition -eq "Connector") {
    Assert-SigningReceiptArtifact -Artifact $receipt.artifacts.mcp -ExpectedFileName "code-hangar-mcp.exe" -Label "Prepared MCP"
    Assert-SigningReceiptArtifact -Artifact $receipt.artifacts.cli -ExpectedFileName "code-hangar.exe" -Label "Prepared CLI" -RequireAuthenticodeImageSha256
    Assert-SigningReceiptArtifact -Artifact $receipt.artifacts.jev_live_receipt -ExpectedFileName $script:CodeHangarJevLiveReceiptFileName -Label "Prepared JEV live receipt"
    Assert-SigningReceiptArtifact -Artifact $receipt.artifacts.jev_live_log -ExpectedFileName $script:CodeHangarJevLiveLogFileName -Label "Prepared JEV live smoke log"
  }

  $verifierPath = Join-Path $directory "code-hangar-release-verify.exe"
  $verifierEvidence = Get-StableReleaseArtifactEvidence -Path $verifierPath -Label "The prepared release verifier" -RequirePe
  if ($verifierEvidence.Length -ne [long]$receipt.artifacts.verifier.length -or
      $verifierEvidence.Sha256 -cne [string]$receipt.artifacts.verifier.sha256) {
    throw "The prepared release verifier no longer matches the PrepareSigning receipt."
  }
  $mcpEvidence = $null
  $cliEvidence = $null
  $jevLiveReceiptEvidence = $null
  $jevLiveLogEvidence = $null
  if ($Edition -eq "Connector") {
    $mcpPath = Join-Path $directory "code-hangar-mcp.exe"
    $mcpEvidence = Get-StableReleaseArtifactEvidence -Path $mcpPath -Label "The prepared MCP sidecar" -RequirePe
    if ($mcpEvidence.Length -ne [long]$receipt.artifacts.mcp.length -or
        $mcpEvidence.Sha256 -cne [string]$receipt.artifacts.mcp.sha256) {
      throw "The prepared MCP sidecar no longer matches the PrepareSigning receipt."
    }
    $cliPath = Join-Path $directory "code-hangar.exe"
    $cliEvidence = Get-StableReleaseArtifactEvidence -Path $cliPath -Label "The prepared CLI" -RequirePe
    $cliIsPrepared = $cliEvidence.Length -eq [long]$receipt.artifacts.cli.length -and
      $cliEvidence.Sha256 -ceq [string]$receipt.artifacts.cli.sha256
    if (-not $cliIsPrepared) {
      # Only the external Authenticode step may change the CLI; BundleSigned's
      # post-sign and valid-signature checks still run afterwards.
      $cliImage = $null
      if ($cliEvidence.Length -gt [long]$receipt.artifacts.cli.length) {
        try { $cliImage = Get-CodeHangarAuthenticodeImageEvidence -Path $cliPath -Label "The prepared CLI" } catch { $cliImage = $null }
      }
      if ($null -eq $cliImage -or $cliImage.Length -ne $cliEvidence.Length -or
          $cliImage.Sha256 -cne $cliEvidence.Sha256 -or
          $cliImage.ImageSha256 -cne [string]$receipt.artifacts.cli.authenticode_image_sha256) {
        throw "The prepared CLI no longer matches the PrepareSigning receipt."
      }
    }
    $jevLiveReceiptPath = Join-Path $directory $script:CodeHangarJevLiveReceiptFileName
    $jevLiveReceiptEvidence = Get-StableReleaseArtifactEvidence -Path $jevLiveReceiptPath -Label 'The prepared JEV live receipt'
    if ($jevLiveReceiptEvidence.Length -ne [long]$receipt.artifacts.jev_live_receipt.length -or
        $jevLiveReceiptEvidence.Sha256 -cne [string]$receipt.artifacts.jev_live_receipt.sha256) {
      throw 'The prepared JEV live receipt no longer matches the PrepareSigning receipt.'
    }
    $jevLiveLogPath = Join-Path $directory $script:CodeHangarJevLiveLogFileName
    $jevLiveLogEvidence = Get-StableReleaseArtifactEvidence -Path $jevLiveLogPath -Label 'The prepared JEV live smoke log'
    if ($jevLiveLogEvidence.Length -ne [long]$receipt.artifacts.jev_live_log.length -or
        $jevLiveLogEvidence.Sha256 -cne [string]$receipt.artifacts.jev_live_log.sha256) {
      throw 'The prepared JEV live smoke log no longer matches the PrepareSigning receipt.'
    }
  }
  $intelligenceRoot = Assert-IntelligenceSnapshot -SigningDirectory $directory -Evidence $receipt.intelligence
  $frontend = Read-AndValidateCodeHangarFrontendSnapshot `
    -SigningDirectory $directory `
    -Edition $Edition `
    -FrontendReceipt $receipt.frontend
  return [pscustomobject]@{
    Directory = $directory
    Path = $receiptPath
    Evidence = $receiptEvidence
    Receipt = $receipt
    Frontend = $frontend
    IntelligenceRoot = $intelligenceRoot
    Verifier = $verifierEvidence
    Mcp = $mcpEvidence
    Cli = $cliEvidence
    JevLiveReceipt = $jevLiveReceiptEvidence
    JevLiveLog = $jevLiveLogEvidence
  }
}

function Assert-PostSigningArtifactMatchesReceipt {
  param(
    [Parameter(Mandatory = $true)]$SignedEvidence,
    [Parameter(Mandatory = $true)]$PreparedReceiptArtifact,
    [Parameter(Mandatory = $true)][string]$Label
  )

  Assert-SigningReceiptArtifact `
    -Artifact $PreparedReceiptArtifact `
    -ExpectedFileName $SignedEvidence.FileName `
    -Label "$Label prepared receipt artifact" `
    -RequireAuthenticodeImageSha256
  if ($SignedEvidence.Length -le [long]$PreparedReceiptArtifact.length -or
      $SignedEvidence.Sha256 -ceq [string]$PreparedReceiptArtifact.sha256) {
    throw "$Label does not show a byte-changing post-PrepareSigning Authenticode step."
  }
  $lockedSignedEvidence = Get-CodeHangarAuthenticodeImageEvidence -Path $SignedEvidence.Path -Label $Label
  if ($lockedSignedEvidence.Length -ne [long]$SignedEvidence.Length -or
      $lockedSignedEvidence.Sha256 -cne [string]$SignedEvidence.Sha256) {
    throw "$Label changed after its signed-byte evidence was recorded."
  }
  if ($lockedSignedEvidence.ImageSha256 -cne [string]$PreparedReceiptArtifact.authenticode_image_sha256) {
    throw "$Label Authenticode image SHA-256 no longer matches the prepared receipt; refusing a substituted post-sign binary."
  }
  return $lockedSignedEvidence.ImageSha256
}

# The certificate Code Hangar's own programs are signed with (public: it's in every signature).
$script:CodeHangarReleaseSignerThumbprint = '8904007FEC66F69E529427A8AED2001E87F92D04'

function Assert-CodeHangarValidAuthenticodeLeaf {
  param(
    [Parameter(Mandatory = $true)]$Evidence,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $before = Get-StableReleaseArtifactEvidence -Path $Evidence.Path -Label $Label -RequirePe
  if ($before.Length -ne [long]$Evidence.Length -or $before.Sha256 -cne [string]$Evidence.Sha256) {
    throw "$Label changed before Authenticode validation."
  }
  $signature = Get-AuthenticodeSignature -LiteralPath $before.Path -ErrorAction Stop
  if ($signature.Status -ne [System.Management.Automation.SignatureStatus]::Valid -or
      $null -eq $signature.SignerCertificate) {
    throw "$Label must carry a currently valid Authenticode signature (status: $($signature.Status))."
  }
  if ($signature.SignerCertificate.Thumbprint -cne $script:CodeHangarReleaseSignerThumbprint) {
    throw "$Label is signed with another certificate than Code Hangar's own."
  }
  $after = Get-StableReleaseArtifactEvidence -Path $before.Path -Label $Label -RequirePe
  if ($after.Length -ne $before.Length -or $after.Sha256 -cne $before.Sha256) {
    throw "$Label changed while its Authenticode signature was validated."
  }
  return $after
}

function Invoke-CodeHangarReleaseVerifier {
  param(
    [Parameter(Mandatory = $true)][string]$VerifierPath,
    [Parameter(Mandatory = $true)][string]$InstallDirectory,
    [Parameter(Mandatory = $true)][string]$ExpectedParentSha256,
    [Parameter(Mandatory = $true)][string]$ExpectedHelperSha256
  )

  $verifier = Assert-RegularReleaseFile -Path $VerifierPath -Label "The receipt-bound release verifier" -RequirePe
  Assert-FixedLocalPathChain -Path $InstallDirectory -Label "The signed installation proof directory" -RequireExisting
  $result = Invoke-CodeHangarBoundedChildProcess `
    -Executable $verifier `
    -Arguments @([System.IO.Path]::GetFullPath($InstallDirectory)) `
    -WorkingDirectory $InstallDirectory `
    -TimeoutMilliseconds 30000 `
    -MaximumStdoutBytes 65536 `
    -MaximumStderrBytes 65536 `
    -Label 'Receipt-bound release verification'
  try {
    $stdout = [System.Text.UTF8Encoding]::new($false, $true).GetString($result.StdoutBytes).Trim()
  } catch [System.Text.DecoderFallbackException] {
    throw 'Receipt-bound release verifier returned non-UTF-8 output.'
  }
  try {
    $proof = $stdout | ConvertFrom-Json
  } catch {
    throw "Receipt-bound release verifier returned invalid JSON: $stdout"
  }
  Assert-ExactObjectPropertyNames -Object $proof -Expected @(
    "release_id", "manifest_sha256", "parent_sha256", "helper_sha256"
  ) -Label "The release verification proof"
  foreach ($field in @("release_id", "manifest_sha256", "parent_sha256", "helper_sha256")) {
    if ([string]$proof.$field -cnotmatch '^[0-9a-f]{64}$') {
      throw "Release verification proof field $field is not a lowercase SHA-256/release identifier."
    }
  }
  if ([string]$proof.parent_sha256 -cne $ExpectedParentSha256.ToLowerInvariant() -or
      [string]$proof.helper_sha256 -cne $ExpectedHelperSha256.ToLowerInvariant()) {
    throw "Release verifier proof does not match the exact staged parent/helper bytes."
  }
  return $proof
}

function Open-ReleaseArtifactReadLock {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label,
    [switch]$AllowEmpty,
    [string[]]$AllowedStreams = @()
  )
  $fullPath = Assert-RegularReleaseFile `
    -Path $Path `
    -Label $Label `
    -AllowEmpty:$AllowEmpty `
    -AllowedStreams $AllowedStreams
  $stream = $null
  try {
    $stream = [System.IO.FileStream]::new(
      $fullPath,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    if ($IsWindows -and @(
        Get-CodeHangarReleasePathStreams -Path $fullPath -Label $Label |
          Where-Object { $_.Stream -cne ':$DATA' -and $_.Stream -cnotin $AllowedStreams }
      ).Count -ne 0) {
      throw "$Label acquired an alternate data stream before its read lock: $fullPath"
    }
    $result = $stream
    $stream = $null
    return $result
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
  }
}

function New-GeneratedReleaseDirectory {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition
  )
  $generatedRoot = Join-Path $RepoRoot ".local\packaging-generated"
  if (-not (Test-Path -LiteralPath $generatedRoot)) {
    [void][System.IO.Directory]::CreateDirectory($generatedRoot)
  }
  Assert-FixedLocalPathChain -Path $generatedRoot -Label "The generated packaging root" -RequireExisting
  $runDirectory = Join-Path $generatedRoot ("release-signed-{0}-{1}" -f $Edition.ToLowerInvariant(), [guid]::NewGuid().ToString("N"))
  [void][System.IO.Directory]::CreateDirectory($runDirectory)
  Assert-FixedLocalPathChain -Path $runDirectory -Label "The generated signed-release run" -RequireExisting
  return $runDirectory
}

function Remove-GeneratedReleaseDirectory {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$RunDirectory
  )
  $generatedRoot = [System.IO.Path]::GetFullPath((Join-Path $RepoRoot ".local\packaging-generated"))
  $resolved = [System.IO.Path]::GetFullPath($RunDirectory)
  if (-not ([System.IO.Path]::GetDirectoryName($resolved)).Equals($generatedRoot, [System.StringComparison]::OrdinalIgnoreCase) -or
      -not ([System.IO.Path]::GetFileName($resolved)).StartsWith("release-signed-", [System.StringComparison]::Ordinal)) {
    throw "Refusing unsafe generated signed-release cleanup: $resolved"
  }
  if (Test-Path -LiteralPath $resolved) {
    foreach ($item in @(Get-ChildItem -LiteralPath $resolved -Recurse -Force -ErrorAction Stop)) {
      if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw "Refusing signed-release cleanup containing a reparse point: $($item.FullName)"
      }
    }
    Remove-Item -LiteralPath $resolved -Recurse -Force -ErrorAction Stop
  }
}

function Assert-RealReleaseDirectory {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label
  )

  $fullPath = [System.IO.Path]::GetFullPath($Path)
  Assert-FixedLocalPathChain -Path $fullPath -Label $Label -RequireExisting
  $item = Get-Item -LiteralPath $fullPath -Force
  if (-not $item.PSIsContainer -or (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)) {
    throw "$Label must be a real non-reparse directory: $fullPath"
  }
  return $fullPath
}

function Enter-CodeHangarFrontendSnapshotBundleContext {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)]$FrontendSnapshot,
    [Parameter(Mandatory = $true)][string]$RunDirectory
  )

  $desktopRoot = Assert-RealReleaseDirectory -Path (Join-Path $RepoRoot "apps\desktop") -Label "The desktop frontend worktree"
  $frontendDist = Assert-RealReleaseDirectory -Path (Join-Path $desktopRoot "dist") -Label "The mutable worktree frontend dist"
  $runDirectoryFull = Assert-RealReleaseDirectory -Path $RunDirectory -Label "The generated signed-release run"
  if (-not ([System.IO.Path]::GetPathRoot($frontendDist)).Equals([System.IO.Path]::GetPathRoot($runDirectoryFull), [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "The frontend snapshot restore run must stay on the worktree volume."
  }
  $priorDirectory = Join-Path $runDirectoryFull "frontend-dist-prior"
  $stagedDirectory = Join-Path $runDirectoryFull "frontend-dist-staged"
  $bundleOutputDirectory = Join-Path $runDirectoryFull "frontend-dist-bundle-output"
  foreach ($path in @($priorDirectory, $stagedDirectory, $bundleOutputDirectory)) {
    if (Test-Path -LiteralPath $path) { throw "The generated frontend bundle workspace is not empty: $path" }
  }
  $priorTree = Get-CanonicalReleaseTreeEvidence `
    -Root $frontendDist `
    -Schema $script:CodeHangarFrontendSnapshotSchema `
    -Label "The pre-bundle worktree frontend dist"
  $context = [pscustomobject]@{
    FrontendDist = $frontendDist
    PriorDirectory = $priorDirectory
    StagedDirectory = $stagedDirectory
    BundleOutputDirectory = $bundleOutputDirectory
    PriorTree = $priorTree
    FrontendSnapshot = $FrontendSnapshot
    SnapshotTreeLocks = $null
    SnapshotManifestLock = $null
    PriorTreeLocks = $null
    ActiveTreeLocks = $null
    PriorWasMoved = $false
    ActiveWasInstalled = $false
    Restored = $false
  }
  try {
    $snapshotLocks = Open-CodeHangarFrontendSnapshotReadLocks `
      -FrontendSnapshot $FrontendSnapshot `
      -Label "The receipt-bound frontend snapshot"
    $context.SnapshotTreeLocks = $snapshotLocks.TreeLocks
    $context.SnapshotManifestLock = $snapshotLocks.ManifestLock

    [System.IO.Directory]::Move($frontendDist, $priorDirectory)
    $context.PriorWasMoved = $true
    $priorLocks = Open-CanonicalReleaseTreeReadLocks `
      -Root $priorDirectory `
      -Schema $script:CodeHangarFrontendSnapshotSchema `
      -Label "The preserved pre-bundle worktree frontend dist" `
      -ExpectedCount $priorTree.Count `
      -ExpectedSha256 $priorTree.Sha256
    $context.PriorTreeLocks = $priorLocks.Locks

    [void](Copy-CanonicalReleaseTree `
      -SourceRoot $FrontendSnapshot.Directory `
      -DestinationRoot $stagedDirectory `
      -Schema $script:CodeHangarFrontendSnapshotSchema `
      -Label "The receipt-bound frontend snapshot restore")
    [void](Assert-CodeHangarFrontendSnapshotState -FrontendSnapshot $FrontendSnapshot -Label "The receipt-bound frontend snapshot")
    [System.IO.Directory]::Move($stagedDirectory, $frontendDist)
    $context.ActiveWasInstalled = $true
    $activeLocks = Open-CanonicalReleaseTreeReadLocks `
      -Root $frontendDist `
      -Schema $script:CodeHangarFrontendSnapshotSchema `
      -Label "The restored receipt-bound worktree frontend dist" `
      -ExpectedCount $FrontendSnapshot.Tree.Count `
      -ExpectedSha256 $FrontendSnapshot.Tree.Sha256
    $context.ActiveTreeLocks = $activeLocks.Locks
    return $context
  } catch {
    try {
      Restore-CodeHangarFrontendSnapshotBundleContext -Context $context
    } catch {
      throw "Frontend snapshot restore setup failed and its rollback also failed: $($_.Exception.Message)"
    }
    throw
  }
}

function Assert-CodeHangarFrontendSnapshotBundleContextState {
  param([Parameter(Mandatory = $true)]$Context)

  [void](Assert-CodeHangarFrontendSnapshotState `
    -FrontendSnapshot $Context.FrontendSnapshot `
    -Label "The receipt-bound frontend snapshot")
  [void](Assert-CanonicalReleaseTreeEvidence `
    -Root $Context.FrontendDist `
    -Schema $script:CodeHangarFrontendSnapshotSchema `
    -Label "The restored receipt-bound worktree frontend dist" `
    -ExpectedCount $Context.FrontendSnapshot.Tree.Count `
    -ExpectedSha256 $Context.FrontendSnapshot.Tree.Sha256)
  [void](Assert-CanonicalReleaseTreeEvidence `
    -Root $Context.PriorDirectory `
    -Schema $script:CodeHangarFrontendSnapshotSchema `
    -Label "The preserved pre-bundle worktree frontend dist" `
    -ExpectedCount $Context.PriorTree.Count `
    -ExpectedSha256 $Context.PriorTree.Sha256)
}

function Restore-CodeHangarFrontendSnapshotBundleContext {
  param([Parameter(Mandatory = $true)]$Context)

  if ($Context.Restored) { return }
  try {
    Close-ReleaseArtifactLocks -Locks $Context.ActiveTreeLocks
    $Context.ActiveTreeLocks = $null
    Close-ReleaseArtifactLocks -Locks $Context.PriorTreeLocks
    $Context.PriorTreeLocks = $null
    if (-not $Context.PriorWasMoved) {
      $Context.Restored = $true
      return
    }
    if (Test-Path -LiteralPath $Context.FrontendDist) {
      [void](Assert-RealReleaseDirectory -Path $Context.FrontendDist -Label "The temporary receipt-bound frontend dist")
      if (Test-Path -LiteralPath $Context.BundleOutputDirectory) {
        throw "The generated frontend bundle-output directory already exists: $($Context.BundleOutputDirectory)"
      }
      [System.IO.Directory]::Move($Context.FrontendDist, $Context.BundleOutputDirectory)
    }
    [void](Assert-RealReleaseDirectory -Path $Context.PriorDirectory -Label "The preserved pre-bundle frontend dist")
    [System.IO.Directory]::Move($Context.PriorDirectory, $Context.FrontendDist)
    $Context.Restored = $true
    [void](Assert-CanonicalReleaseTreeEvidence `
      -Root $Context.FrontendDist `
      -Schema $script:CodeHangarFrontendSnapshotSchema `
      -Label "The restored pre-bundle worktree frontend dist" `
      -ExpectedCount $Context.PriorTree.Count `
      -ExpectedSha256 $Context.PriorTree.Sha256)
  } finally {
    if ($null -ne $Context.SnapshotManifestLock) {
      $Context.SnapshotManifestLock.Dispose()
      $Context.SnapshotManifestLock = $null
    }
    Close-ReleaseArtifactLocks -Locks $Context.SnapshotTreeLocks
    $Context.SnapshotTreeLocks = $null
  }
}

function Initialize-CodeHangarOfflinePackagingEnvironment {
  param([Parameter(Mandatory = $true)][string]$RepoRoot)

  Assert-FixedLocalPathChain -Path $RepoRoot -Label "The packaging worktree" -RequireExisting
  $repoTarget = [System.IO.Path]::GetFullPath((Join-Path $RepoRoot "target")).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  if (-not [string]::IsNullOrWhiteSpace($env:CARGO_BUILD_TARGET)) {
    throw "CARGO_BUILD_TARGET changes Cargo's output layout and is refused for release packaging. Clear it and retry."
  }
  if (-not [string]::IsNullOrWhiteSpace($env:CARGO_TARGET_DIR)) {
    $requested = $env:CARGO_TARGET_DIR
    if (-not [System.IO.Path]::IsPathRooted($requested)) { $requested = Join-Path $RepoRoot $requested }
    $requested = [System.IO.Path]::GetFullPath($requested).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
    if (-not $requested.Equals($repoTarget, [System.StringComparison]::OrdinalIgnoreCase)) {
      throw "CARGO_TARGET_DIR must be this worktree's target directory ($repoTarget), not $requested."
    }
  }
  Assert-FixedLocalPathChain -Path $repoTarget -Label "The worktree target path"
  if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) { throw "LOCALAPPDATA is required to locate Tauri's user cache." }
  $tauriCache = [System.IO.Path]::GetFullPath((Join-Path $env:LOCALAPPDATA "tauri"))
  Assert-FixedLocalPathChain -Path $tauriCache -Label "The Tauri user cache" -RequireExisting
  $env:CARGO_TARGET_DIR = $repoTarget
  $env:CARGO_NET_OFFLINE = "true"
  $env:npm_config_offline = "true"
  return $repoTarget
}

function Invoke-CheckedExternalCommand {
  param(
    [Parameter(Mandatory = $true)][string]$FilePath,
    [Parameter(Mandatory = $true)][string[]]$Arguments,
    [Parameter(Mandatory = $true)][string]$FailureLabel,
    [switch]$SuppressStandardOutput,
    [switch]$ReadOnlyNodePreflight,
    [ValidateRange(1000, 7200000)][int]$TimeoutMilliseconds = 1800000,
    [ValidateRange(1024, 67108864)][int]$MaximumStdoutBytes = 16777216,
    [ValidateRange(1024, 16777216)][int]$MaximumStderrBytes = 4194304
  )
  $executable = Assert-RegularReleaseFile -Path $FilePath -Label "$FailureLabel executable"
  $workingDirectory = [System.IO.Path]::GetFullPath([string](Get-Location).Path)
  Assert-FixedLocalPathChain -Path $workingDirectory -Label "$FailureLabel working directory" -RequireExisting
  $start = [System.Diagnostics.ProcessStartInfo]::new()
  $start.FileName = $executable
  $start.WorkingDirectory = $workingDirectory
  $start.UseShellExecute = $false
  $start.CreateNoWindow = $true
  $start.RedirectStandardOutput = $true
  $start.RedirectStandardError = $true
  foreach ($argument in $Arguments) { [void]$start.ArgumentList.Add([string]$argument) }
  $start.Environment.Clear()
  foreach ($pair in (Get-CodeHangarSanitizedChildEnvironment `
      -TrustedPathDirectories @([System.IO.Path]::GetDirectoryName($executable))).GetEnumerator()) {
    $start.Environment[[string]$pair.Key] = [string]$pair.Value
  }
  if ($ReadOnlyNodePreflight) {
    Assert-PackagingEnvironmentOverrides
    $preflightRepoRoot = Split-Path -Parent $script:CodeHangarPackagingScriptsRoot
    if ($null -ne $script:CodeHangarReleaseBuildInputCustody -and
        -not $script:CodeHangarReleaseBuildInputCustody.Closed -and
        $script:CodeHangarReleaseBuildInputCustody.PSObject.Properties.Name -contains 'SnapshotRepoRoot' -and
        -not [string]::IsNullOrWhiteSpace([string]$script:CodeHangarReleaseBuildInputCustody.SnapshotRepoRoot)) {
      $preflightRepoRoot = [string]$script:CodeHangarReleaseBuildInputCustody.SnapshotRepoRoot
    }
    $preflightPath = [IO.Path]::GetFullPath((Join-Path $preflightRepoRoot 'scripts\packaging-preflight.mjs'))
    $node = Resolve-CodeHangarReleaseExecutable -Name 'node' -RepoRoot $preflightRepoRoot -RequireAuthenticode
    if (-not $executable.Equals($node, [StringComparison]::OrdinalIgnoreCase) -or $Arguments.Count -lt 2 -or
        -not [IO.Path]::IsPathFullyQualified($Arguments[0]) -or
        -not [IO.Path]::GetFullPath($Arguments[0]).Equals($preflightPath, [StringComparison]::OrdinalIgnoreCase) -or
        $Arguments[1] -cnotin @('--self-test', '--toolchain', '--tauri')) {
      throw 'Read-only Node environment isolation is restricted to the exact canonical packaging preflight script.'
    }
    $binding = $script:CodeHangarReleaseBuildInputCustody
    if ($null -eq $binding) { $binding = Get-CodeHangarVerifiedChildBuildEnvironment }
    if ($null -ne $binding) {
      foreach ($name in $binding.BoundEnvironment.Keys) {
        if ($name -match '^(RUST|CC$|CXX$|AR$|CL$|LINK$|CFLAGS$|CXXFLAGS$|CPPFLAGS$|LDFLAGS$|INCLUDE$|LIB$|LIBPATH$|RC$|VCINSTALLDIR$|VCToolsInstallDir$|WindowsSdkDir$|WindowsSDKVersion$|UniversalCRTSdkDir$|UCRTVersion$|CARGO_BUILD_RUSTC|CARGO_ENCODED_RUSTFLAGS$|CARGO_TARGET_.+_(RUSTFLAGS|LINKER|RUNNER)$|(CC|CXX|AR)_)') {
          [void]$start.Environment.Remove([string]$name)
        }
      }
    }
  }
  $process = [System.Diagnostics.Process]::new()
  $process.StartInfo = $start
  Initialize-CodeHangarBoundedMemoryStreamType
  $stdoutMemory = if ($SuppressStandardOutput) {
    $null
  } else {
    [CodeHangarPackagingBoundedMemoryStream]::new($MaximumStdoutBytes)
  }
  $stderrMemory = [CodeHangarPackagingBoundedMemoryStream]::new($MaximumStderrBytes)
  $copyCancellation = [System.Threading.CancellationTokenSource]::new()
  $job = [IntPtr]::Zero
  $started = $false
  $stdoutTask = $null
  $stderrTask = $null
  $accepted = $false
  $clock = [System.Diagnostics.Stopwatch]::StartNew()
  try {
    if ($IsWindows) {
      Initialize-CodeHangarPackagingJobType
      $job = [CodeHangarPackagingJob]::CreateKillOnClose()
    }
    if (-not $process.Start()) { throw "$FailureLabel did not start." }
    $started = $true
    if ($IsWindows) {
      try { [CodeHangarPackagingJob]::Assign($job, $process.Handle) }
      catch {
        try { $process.Kill($true) } catch { }
        throw
      }
    }
    $stdoutTarget = if ($SuppressStandardOutput) { [System.IO.Stream]::Null } else { $stdoutMemory }
    $stdoutTask = $process.StandardOutput.BaseStream.CopyToAsync(
      $stdoutTarget,
      81920,
      $copyCancellation.Token
    )
    $stderrTask = $process.StandardError.BaseStream.CopyToAsync(
      $stderrMemory,
      81920,
      $copyCancellation.Token
    )
    $processExited = $false
    while (-not $processExited -or -not $stdoutTask.IsCompleted -or -not $stderrTask.IsCompleted) {
      if ($stdoutTask.IsFaulted -or $stderrTask.IsFaulted) {
        if ($job -ne [IntPtr]::Zero) {
          [CodeHangarPackagingJob]::Close($job)
          $job = [IntPtr]::Zero
        } else {
          try { $process.Kill($true) } catch { }
        }
        throw "$FailureLabel exceeded its bounded stdout/stderr allowance."
      }
      if ($stdoutTask.IsCanceled -or $stderrTask.IsCanceled) {
        throw "$FailureLabel redirected stream capture was cancelled."
      }
      if ($clock.ElapsedMilliseconds -ge $TimeoutMilliseconds) {
        # Close the kill-on-close Job before waiting for either redirected pipe.
        # A descendant that inherited stdout/stderr is therefore terminated
        # within the same process-and-drain deadline rather than deadlocking the
        # caller after the direct child has exited.
        if ($job -ne [IntPtr]::Zero) {
          [CodeHangarPackagingJob]::Close($job)
          $job = [IntPtr]::Zero
        } else {
          try { $process.Kill($true) } catch { }
        }
        throw "$FailureLabel exceeded its single $TimeoutMilliseconds millisecond process-and-drain deadline."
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
      throw "$FailureLabel exceeded its bounded stdout/stderr allowance."
    }
    if ($stdoutTask.IsCanceled -or $stderrTask.IsCanceled) {
      throw "$FailureLabel redirected stream capture was cancelled."
    }
    if ($clock.ElapsedMilliseconds -ge $TimeoutMilliseconds) {
      throw "$FailureLabel exceeded its single $TimeoutMilliseconds millisecond process-and-drain deadline."
    }
    [void]$stdoutTask.GetAwaiter().GetResult()
    [void]$stderrTask.GetAwaiter().GetResult()
    [byte[]]$stdoutBytes = [byte[]]::new(0)
    if (-not $SuppressStandardOutput) { $stdoutBytes = $stdoutMemory.ToArray() }
    [byte[]]$stderrBytes = [byte[]]::new(0)
    $stderrBytes = $stderrMemory.ToArray()
    $accepted = $true

    if (-not $SuppressStandardOutput -and $stdoutBytes.Length -gt 0) {
      $destination = [Console]::OpenStandardOutput()
      $destination.Write($stdoutBytes, 0, $stdoutBytes.Length)
      $destination.Flush()
    }
    if ($stderrBytes.Length -gt 0) {
      $destination = [Console]::OpenStandardError()
      $destination.Write($stderrBytes, 0, $stderrBytes.Length)
      $destination.Flush()
    }
    if ($process.ExitCode -ne 0) { throw "$FailureLabel failed with exit code $($process.ExitCode)." }
  } finally {
    $clock.Stop()
    if (-not $accepted) { $copyCancellation.Cancel() }
    if ($job -ne [IntPtr]::Zero) { [CodeHangarPackagingJob]::Close($job) }
    if ($started) {
      try { if (-not $process.HasExited) { $process.Kill($true) } } catch { }
      try { $process.StandardOutput.BaseStream.Dispose() } catch { }
      try { $process.StandardError.BaseStream.Dispose() } catch { }
      try { [void]$process.WaitForExit(5000) } catch { }
      $pendingCopies = @(@($stdoutTask, $stderrTask) | Where-Object { $null -ne $_ -and -not $_.IsCompleted })
      if ($pendingCopies.Count -ne 0) {
        try { [void][System.Threading.Tasks.Task]::WaitAll([System.Threading.Tasks.Task[]]$pendingCopies, 5000) } catch { }
      }
    }
    if ($null -ne $stdoutMemory) { $stdoutMemory.Dispose() }
    $stderrMemory.Dispose()
    $copyCancellation.Dispose()
    $process.Dispose()
  }
}

function Invoke-CodeHangarFrontendEditionCheck {
  param(
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition,
    [Parameter(Mandatory = $true)][string]$FailureLabel,
    [Parameter(Mandatory = $true)][string]$NodePath,
    [string]$FrontendDirectory
  )

  $desktopRoot = Join-Path $RepoRoot "apps\desktop"
  Assert-FixedLocalPathChain -Path $desktopRoot -Label "The desktop frontend worktree" -RequireExisting
  Push-Location $desktopRoot
  try {
    $checkArguments = @("../../scripts/check-frontend-edition.mjs", $Edition.ToLowerInvariant())
    if (-not [string]::IsNullOrWhiteSpace($FrontendDirectory)) { $checkArguments += $FrontendDirectory }
    Invoke-CheckedExternalCommand `
      -FilePath $NodePath `
      -Arguments $checkArguments `
      -FailureLabel $FailureLabel
  } finally {
    Pop-Location
  }
}

function Assert-CodeHangarPackagingMode {
  param(
    [switch]$PreflightOnly,
    [switch]$PrepareSigning,
    [switch]$BundleSigned,
    [switch]$SelfTest
  )
  $selected = 0
  foreach ($mode in @($PreflightOnly, $PrepareSigning, $BundleSigned, $SelfTest)) {
    if ([bool]$mode) { $selected++ }
  }
  if ($selected -ne 1) {
    throw "Choose exactly one explicit mode: -PreflightOnly, -PrepareSigning, -BundleSigned or -SelfTest. The default invocation never creates an installer."
  }
}

function Assert-CodeHangarJevLiveReceiptParameterGate {
  param(
    [Parameter(Mandatory = $true)][ValidateSet('Local', 'Connector')][string]$Edition,
    [string]$JevLiveReceiptPath,
    [string]$ExpectedJevLiveReceiptSha256,
    [switch]$PreflightOnly,
    [switch]$PrepareSigning,
    [switch]$BundleSigned,
    [switch]$SelfTest
  )

  $hasJevLiveReceipt = -not [string]::IsNullOrWhiteSpace($JevLiveReceiptPath)
  $hasExpectedJevHash = -not [string]::IsNullOrWhiteSpace($ExpectedJevLiveReceiptSha256)
  if ($Edition -eq 'Connector' -and $PrepareSigning) {
    if (-not $hasJevLiveReceipt -or -not $hasExpectedJevHash) {
      throw 'Connector -PrepareSigning requires -JevLiveReceiptPath and -ExpectedJevLiveReceiptSha256.'
    }
    if ($ExpectedJevLiveReceiptSha256 -cnotmatch '^[0-9A-Fa-f]{64}$') {
      throw '-ExpectedJevLiveReceiptSha256 must be exactly 64 hexadecimal characters.'
    }
    return
  }
  if (-not $hasJevLiveReceipt -and -not $hasExpectedJevHash) { return }
  if ($BundleSigned) {
    throw '-BundleSigned does not accept -JevLiveReceiptPath or -ExpectedJevLiveReceiptSha256; it reuses the receipt-bound copies from PrepareSigning.'
  }
  if ($PreflightOnly) { throw '-PreflightOnly does not accept -JevLiveReceiptPath or -ExpectedJevLiveReceiptSha256.' }
  if ($SelfTest) { throw '-SelfTest does not accept -JevLiveReceiptPath or -ExpectedJevLiveReceiptSha256.' }
  throw "$Edition -PrepareSigning does not accept -JevLiveReceiptPath or -ExpectedJevLiveReceiptSha256."
}

function Set-CodeHangarNsisBundleTypeMarker {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Label
  )
  # Tauri 2.11 NSIS bundling rewrites BUNDLE_TYPE_VAR_UNK -> BUNDLE_TYPE_VAR_NSS
  # in the parent image. That must happen before Authenticode, otherwise the
  # installed parent SHA-256 diverges from the RSA-PSS manifest.
  $full = Assert-RegularReleaseFile -Path $Path -Label $Label -RequirePe
  $latin1 = [System.Text.Encoding]::GetEncoding(28591)
  $bytes = [System.IO.File]::ReadAllBytes($full)
  $text = $latin1.GetString($bytes)
  $unk = "BUNDLE_TYPE_VAR_UNK"
  $nss = "BUNDLE_TYPE_VAR_NSS"
  $unkCount = ([regex]::Matches($text, [regex]::Escape($unk))).Count
  $nssCount = ([regex]::Matches($text, [regex]::Escape($nss))).Count
  if ($unkCount -eq 0 -and $nssCount -eq 1) { return }
  if ($unkCount -ne 1 -or $nssCount -ne 0) {
    throw "$Label must contain exactly one $unk marker before Authenticode (found unk=$unkCount nss=$nssCount)."
  }
  $offset = $text.IndexOf($unk, [System.StringComparison]::Ordinal)
  $replacement = $latin1.GetBytes($nss)
  [System.Buffer]::BlockCopy($replacement, 0, $bytes, $offset, $replacement.Length)
  $stream = [System.IO.FileStream]::new($full, 'Open', 'Write', 'None')
  try {
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Flush($true)
  } finally {
    $stream.Dispose()
  }
  $verify = $latin1.GetString([System.IO.File]::ReadAllBytes($full))
  if (([regex]::Matches($verify, [regex]::Escape($nss))).Count -ne 1 -or $verify.Contains($unk)) {
    throw "$Label NSIS bundle-type rewrite did not produce exactly one NSS marker."
  }
}

function Invoke-CodeHangarPrepareSigning {
  param(
    [Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition,
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$TargetDir,
    [Parameter(Mandatory = $true)]$WebViewContext,
    [Parameter(Mandatory = $true)][string]$ReleaseRootPublicBlobHex,
    [Parameter(Mandatory = $true)][string]$SigningDirectory,
    [Parameter(Mandatory = $true)]$SourceSnapshot,
    [Parameter(Mandatory = $true)]$CargoConfigCustody,
    [Parameter(Mandatory = $true)]$ToolchainCustody,
    [Parameter(Mandatory = $true)]$BuildInputCustody,
    [Parameter(Mandatory = $true)][string]$ExpectedSourceCommit,
    [Parameter(Mandatory = $true)][string]$EvidenceRepoRoot,
    [string]$JevLiveReceiptPath,
    [string]$ExpectedJevLiveReceiptSha256,
    [string]$RuntimeDirectory,
    [string]$BasicModelPackPath
  )

  if (-not [System.IO.Path]::IsPathFullyQualified($SigningDirectory)) {
    throw "-SigningDirectory must be a fully qualified path."
  }
  $signingFull = [System.IO.Path]::GetFullPath($SigningDirectory)
  if (Test-Path -LiteralPath $signingFull) {
    throw "PrepareSigning requires a new, non-existing signing directory: $signingFull"
  }
  if ([string]$SourceSnapshot.SourceCommit -cne $ExpectedSourceCommit -or
      -not ([System.IO.Path]::GetFullPath([string]$SourceSnapshot.RepoRoot)).Equals(
        [System.IO.Path]::GetFullPath($RepoRoot),
        [System.StringComparison]::OrdinalIgnoreCase
      )) {
    throw 'PrepareSigning did not receive the exact isolated snapshot for the captured source commit.'
  }
  [void](Assert-CodeHangarReleaseSourceSnapshotState -Snapshot $SourceSnapshot -Label 'PrepareSigning isolated source, before the build')
  [void](Assert-CodeHangarCargoConfigChainCustodyState `
    -Custody $CargoConfigCustody `
    -Label 'PrepareSigning Cargo configuration chain, before the build')
  [void](Assert-CodeHangarReleaseToolchainCustodyState `
    -Custody $ToolchainCustody `
    -Toolchain $script:CodeHangarReleaseToolchain `
    -Label 'PrepareSigning release toolchain, before the build')
  [void](Assert-CodeHangarReleaseBuildInputCustodyState `
    -Custody $BuildInputCustody `
    -Label 'PrepareSigning exact build inputs, before the build')
  [void](Assert-CodeHangarGeneratedPackagingInputCustodyState `
    -Custody $WebViewContext.GeneratedInputCustody `
    -Label 'PrepareSigning generated packaging inputs, before the build')
  $sourceCommit = $ExpectedSourceCommit
  $signingParent = Split-Path -Parent $signingFull
  Assert-FixedLocalPathChain -Path $signingParent -Label "The signing-directory parent" -RequireExisting
  [void][System.IO.Directory]::CreateDirectory($signingFull)
  Assert-FixedLocalPathChain -Path $signingFull -Label "The new signing-preparation directory" -RequireExisting
  $jevLiveArtifacts = $null
  if ($Edition -eq 'Connector') {
    $jevLiveArtifacts = Copy-VerifiedCodeHangarJevLiveArtifacts `
      -RepoRoot $EvidenceRepoRoot `
      -JevLiveReceiptPath $JevLiveReceiptPath `
      -ExpectedJevLiveReceiptSha256 $ExpectedJevLiveReceiptSha256 `
      -SigningDirectory $signingFull `
      -ExpectedSourceCommit $sourceCommit
  }

  $producedTargetCustodies = [System.Collections.Generic.List[object]]::new()
  try {

  $targetRelease = Join-Path $TargetDir "release"
  $desktopPath = Join-Path $targetRelease "code-hangar-desktop.exe"
  $helperPath = Join-Path $targetRelease "code-hangar-elevated.exe"
  $verifierPath = Join-Path $targetRelease "code-hangar-release-verify.exe"
  $mcpPath = Join-Path $targetRelease "code-hangar-mcp.exe"
  $cliPath = Join-Path $targetRelease "code-hangar.exe"
  $sidecarDir = Join-Path $RepoRoot "apps\desktop\src-tauri\binaries"
  if (-not (Test-Path -LiteralPath $sidecarDir)) { [void][System.IO.Directory]::CreateDirectory($sidecarDir) }
  Assert-FixedLocalPathChain -Path $sidecarDir -Label "The staged-sidecar path" -RequireExisting
  Remove-StagedReleaseArtifacts -SidecarDir $sidecarDir

  foreach ($artifact in @(
      @{ Path = $desktopPath; Label = "prior desktop release output" },
      @{ Path = $helperPath; Label = "prior elevated-helper release output" },
      @{ Path = $verifierPath; Label = "prior release-verifier output" }
    )) {
    Remove-ExactReleaseArtifact -Path $artifact.Path -Label $artifact.Label
  }
  if ($Edition -eq "Connector") {
    Remove-ExactReleaseArtifact -Path $mcpPath -Label "prior MCP release output"
    Remove-ExactReleaseArtifact -Path $cliPath -Label "prior CLI release output"
  }

  $cargoLockPath = Join-Path $RepoRoot "Cargo.lock"
  $cargoLockHash = (Get-FileHash -LiteralPath $cargoLockPath -Algorithm SHA256).Hash.ToLowerInvariant()
  $bundleContractHash = Get-CodeHangarBundleContractSha256 -RepoRoot $RepoRoot -Edition $Edition
  $desktopFeature = if ($Edition -eq "Connector") { "agent_automation" } else { "mutation" }
  Set-Location $RepoRoot
  $intelligenceEvidence = New-RetiredIntelligenceSnapshot -SigningDirectory $signingFull
  $toolchainContractAtStart = [string]$script:CodeHangarReleaseToolchain.Evidence.contract_sha256
  Invoke-CheckedExternalCommand -FilePath $BuildInputCustody.RustSelection.Cargo -Arguments @(
    "build", "--locked", "--offline", "-p", "code-hangar-desktop", "--release", "--features", $desktopFeature
  ) -FailureLabel "$Edition locked/offline desktop preparation"
  Invoke-CheckedExternalCommand -FilePath $BuildInputCustody.RustSelection.Cargo -Arguments @(
    "build", "--locked", "--offline", "-p", "hangar-mutation", "--release", "--features", "mutation",
    "--bin", "code-hangar-elevated", "--bin", "code-hangar-release-verify"
  ) -FailureLabel "$Edition locked/offline helper/verifier preparation"
  $helperTargetCustody = Open-CodeHangarExactFileCustody `
    -Schema 'codehangar/produced-target-custody/1' `
    -Label 'The helper and verifier target outputs' `
    -Files @(
      [pscustomobject]@{ Name = 'helper'; Path = $helperPath; Label = 'The produced elevated helper target' },
      [pscustomobject]@{ Name = 'verifier'; Path = $verifierPath; Label = 'The produced release verifier target' }
    )
  $producedTargetCustodies.Add($helperTargetCustody)
  $mcpBuilt = $null
  $mcpTargetCustody = $null
  $cliBuilt = $null
  $cliTargetCustody = $null
  if ($Edition -eq "Connector") {
    $compileTriple = Get-CodeHangarHostTargetTriple -RustcPath $BuildInputCustody.RustSelection.Rustc
    $stagedMcpPath = Join-Path $sidecarDir "code-hangar-mcp-$compileTriple.exe"
    $stagedCliPath = Join-Path $sidecarDir "code-hangar-$compileTriple.exe"

    Invoke-CheckedExternalCommand -FilePath $BuildInputCustody.RustSelection.Cargo -Arguments @(
      "build", "--locked", "--offline", "-p", "code-hangar-mcp", "--release"
    ) -FailureLabel "Connector locked/offline MCP preparation"
    $mcpRawCustody = Open-CodeHangarExactFileCustody `
      -Schema 'codehangar/produced-target-custody/1' `
      -Label 'The MCP target output' `
      -Files @([pscustomobject]@{ Name = 'mcp'; Path = $mcpPath; Label = 'The produced MCP target' })
    $mcpRawSha256 = $null
    try {
      $mcpRawSha256 = [string](@($mcpRawCustody.Entries)[0]).Sha256
      [void](Set-ExactReleaseArtifactFromCustody `
        -Custody $mcpRawCustody `
        -Name 'mcp' `
        -DestinationPath $stagedMcpPath `
        -Label "The exact MCP compile-only sidecar" `
        -RequirePe)
    } finally {
      Close-CodeHangarExactFileCustody -Custody $mcpRawCustody
    }
    $mcpTargetCustody = Open-CodeHangarExactFileCustody `
      -Schema 'codehangar/produced-target-custody/1' `
      -Label 'The staged MCP sidecar output' `
      -Files @([pscustomobject]@{ Name = 'mcp'; Path = $stagedMcpPath; Label = 'The exact MCP compile-only sidecar' })
    $producedTargetCustodies.Add($mcpTargetCustody)
    $mcpBuilt = @($mcpTargetCustody.Entries)[0]
    if ([string]$mcpBuilt.Sha256 -cne $mcpRawSha256) {
      throw 'The staged MCP compile-only sidecar changed before custody was re-established.'
    }

    Invoke-CheckedExternalCommand -FilePath $BuildInputCustody.RustSelection.Cargo -Arguments @(
      "build", "--locked", "--offline", "-p", "code-hangar-cli", "--release"
    ) -FailureLabel "Connector locked/offline CLI preparation"
    $cliRawCustody = Open-CodeHangarExactFileCustody `
      -Schema 'codehangar/produced-target-custody/1' `
      -Label 'The CLI target output' `
      -Files @([pscustomobject]@{ Name = 'cli'; Path = $cliPath; Label = 'The produced CLI target' })
    $cliRawSha256 = $null
    try {
      $cliRawSha256 = [string](@($cliRawCustody.Entries)[0]).Sha256
      [void](Set-ExactReleaseArtifactFromCustody `
        -Custody $cliRawCustody `
        -Name 'cli' `
        -DestinationPath $stagedCliPath `
        -Label "The exact CLI compile-only sidecar" `
        -RequirePe)
    } finally {
      Close-CodeHangarExactFileCustody -Custody $cliRawCustody
    }
    $cliTargetCustody = Open-CodeHangarExactFileCustody `
      -Schema 'codehangar/produced-target-custody/1' `
      -Label 'The staged CLI sidecar output' `
      -Files @([pscustomobject]@{ Name = 'cli'; Path = $stagedCliPath; Label = 'The exact CLI compile-only sidecar' })
    $producedTargetCustodies.Add($cliTargetCustody)
    $cliBuilt = @($cliTargetCustody.Entries)[0]
    if ([string]$cliBuilt.Sha256 -cne $cliRawSha256) {
      throw 'The staged CLI compile-only sidecar changed before custody was re-established.'
    }
  }

  $tauriCli = Join-Path $RepoRoot "node_modules\@tauri-apps\cli\tauri.js"
  $compileConfigs = @(Get-TauriCompileConfigArguments -Edition $Edition -RepoRoot $RepoRoot -OverridePath $WebViewContext.OverridePath)
  Set-Location (Join-Path $RepoRoot "apps\desktop")
  $tauriArguments = @("build", "--no-bundle", "--no-sign", "--ci", "--features", $desktopFeature) + $compileConfigs
  Invoke-CheckedExternalCommand `
    -FilePath $script:CodeHangarReleaseToolchain.Node `
    -Arguments (@($tauriCli) + $tauriArguments) `
    -FailureLabel "$Edition Tauri compile-only preparation"
  Set-Location $RepoRoot
  $parentTargetCustody = Open-CodeHangarExactFileCustody `
    -Schema 'codehangar/produced-target-custody/1' `
    -Label 'The desktop parent target output' `
    -Files @([pscustomobject]@{ Name = 'parent'; Path = $desktopPath; Label = 'The produced desktop parent target' })
  $producedTargetCustodies.Add($parentTargetCustody)
  Invoke-CodeHangarFrontendEditionCheck `
    -RepoRoot $RepoRoot `
    -Edition $Edition `
    -NodePath $script:CodeHangarReleaseToolchain.Node `
    -FailureLabel "$Edition prepared frontend isolation check"
  [void](Assert-CodeHangarCargoConfigChainCustodyState `
    -Custody $CargoConfigCustody `
    -Label 'PrepareSigning Cargo configuration chain, after the build')

  $cargoLockHashAfter = (Get-FileHash -LiteralPath $cargoLockPath -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($cargoLockHashAfter -cne $cargoLockHash) {
    throw "Cargo.lock changed during PrepareSigning; refusing all prepared artifacts."
  }
  $bundleContractHashAfter = Get-CodeHangarBundleContractSha256 -RepoRoot $RepoRoot -Edition $Edition
  if ($bundleContractHashAfter -cne $bundleContractHash) {
    throw "The canonical bundle contract changed during PrepareSigning; refusing all prepared artifacts."
  }
  $toolchainAfterBuild = Get-CodeHangarReleaseToolchain -RepoRoot $RepoRoot
  if ([string]$toolchainAfterBuild.Evidence.contract_sha256 -cne $toolchainContractAtStart) {
    throw 'The release toolchain or build environment changed during PrepareSigning; refusing all prepared artifacts.'
  }
  [void](Assert-CodeHangarReleaseToolchainCustodyState `
    -Custody $ToolchainCustody `
    -Toolchain $toolchainAfterBuild `
    -Label 'PrepareSigning release toolchain, after the build')
  [void](Assert-CodeHangarGeneratedPackagingInputCustodyState `
    -Custody $WebViewContext.GeneratedInputCustody `
    -Label 'PrepareSigning generated packaging inputs, after the build')
  [void](Assert-CodeHangarReleaseBuildInputCustodyState `
    -Custody $BuildInputCustody `
    -Label 'PrepareSigning exact build inputs, after the build')

  $parentBuilt = @($parentTargetCustody.Entries)[0]
  $helperBuilt = @($helperTargetCustody.Entries | Where-Object { [string]$_.Name -ceq 'helper' })[0]
  $verifierBuilt = @($helperTargetCustody.Entries | Where-Object { [string]$_.Name -ceq 'verifier' })[0]
  if ($parentBuilt.Sha256 -ceq $helperBuilt.Sha256) { throw "Prepared parent and helper unexpectedly have identical bytes." }
  if ($Edition -eq "Connector") {
    [void](Assert-CodeHangarExactFileCustodyState -Custody $mcpTargetCustody -Label 'PrepareSigning staged MCP sidecar, after the build')
    [void](Assert-CodeHangarExactFileCustodyState -Custody $cliTargetCustody -Label 'PrepareSigning staged CLI sidecar, after the build')
    $mcpAfterCompile = Get-StableReleaseArtifactEvidence `
      -Path $mcpPath `
      -Label "The post-compile target MCP copy" `
      -RequirePe
    if ($mcpAfterCompile.Sha256 -cne $mcpBuilt.Sha256) {
      throw "The MCP target copy changed during Connector compile-only preparation."
    }
    $cliAfterCompile = Get-StableReleaseArtifactEvidence `
      -Path $cliPath `
      -Label "The post-compile target CLI copy" `
      -RequirePe
    if ($cliAfterCompile.Sha256 -cne $cliBuilt.Sha256) {
      throw "The CLI target copy changed during Connector compile-only preparation."
    }
  } elseif (Test-Path -LiteralPath $mcpPath) {
    # A previous Connector binary in target/release is not part of Local's
    # receipt or bundle. The staged binaries directory was already cleared.
    Write-Verbose "Ignoring an unstaged target/release MCP artifact in the Local lane."
  }

  $parentCopy = Set-ExactReleaseArtifactFromCustody -Custody $parentTargetCustody -Name 'parent' -DestinationPath (Join-Path $signingFull "code-hangar-desktop.exe") -Label "Prepared parent signing copy" -RequirePe
  Set-CodeHangarNsisBundleTypeMarker -Path $parentCopy.Path -Label "Prepared parent signing copy"
  $parentCopy = Get-StableReleaseArtifactEvidence -Path $parentCopy.Path -Label "The NSIS-bundle-type-stamped parent" -RequirePe
  $helperCopy = Set-ExactReleaseArtifactFromCustody -Custody $helperTargetCustody -Name 'helper' -DestinationPath (Join-Path $signingFull "code-hangar-elevated.exe") -Label "Prepared helper signing copy" -RequirePe
  $verifierCopy = Set-ExactReleaseArtifactFromCustody -Custody $helperTargetCustody -Name 'verifier' -DestinationPath (Join-Path $signingFull "code-hangar-release-verify.exe") -Label "Prepared verifier continuity copy" -RequirePe
  $mcpCopy = $null
  $cliCopy = $null
  if ($Edition -eq "Connector") {
    $mcpCopy = Set-ExactReleaseArtifactFromCustody -Custody $mcpTargetCustody -Name 'mcp' -DestinationPath (Join-Path $signingFull "code-hangar-mcp.exe") -Label "Prepared MCP continuity copy" -RequirePe
    $cliCopy = Set-ExactReleaseArtifactFromCustody -Custody $cliTargetCustody -Name 'cli' -DestinationPath (Join-Path $signingFull "code-hangar.exe") -Label "Prepared CLI signing copy" -RequirePe
  }
  $frontendSnapshot = New-CodeHangarFrontendSnapshot `
    -SigningDirectory $signingFull `
    -Edition $Edition `
    -FrontendDistPath (Join-Path $RepoRoot "apps\desktop\dist")
  Invoke-CodeHangarFrontendEditionCheck -RepoRoot $RepoRoot -Edition $Edition -NodePath $script:CodeHangarReleaseToolchain.Node -FrontendDirectory $frontendSnapshot.Directory -FailureLabel "$Edition immutable signing snapshot isolation"
  $shippedPrograms = @($parentCopy, $helperCopy, $verifierCopy, $mcpCopy, $cliCopy | Where-Object { $null -ne $_ } | ForEach-Object { [string]$_.Path })
  $shippedInterface = @(Get-ChildItem -LiteralPath $frontendSnapshot.Directory -Recurse -File -Force | ForEach-Object { $_.FullName })
  Assert-CodeHangarNoBuilderName -Paths ($shippedPrograms + $shippedInterface) -Label "The prepared $Edition edition"
  $encryptingPrograms = @($parentCopy, $helperCopy, $mcpCopy | Where-Object { $null -ne $_ } | ForEach-Object { [string]$_.Path })
  Assert-CodeHangarProcessorEncryption -Paths $encryptingPrograms -Label "The prepared $Edition edition"
  $version = [string]((Get-Content -LiteralPath (Join-Path $RepoRoot "package.json") -Raw | ConvertFrom-Json).version)
  $triple = Get-CodeHangarHostTargetTriple -RustcPath $BuildInputCustody.RustSelection.Rustc
  [void](Assert-CodeHangarReleaseSourceSnapshotState -Snapshot $SourceSnapshot -Label 'PrepareSigning isolated source, after the build')
  $receipt = Write-CodeHangarSigningReceipt `
    -SigningDirectory $signingFull `
    -Edition $Edition `
    -Version $version `
    -TargetTriple $triple `
    -PublicBlobHex $ReleaseRootPublicBlobHex `
    -CargoLockSha256 $cargoLockHash `
    -BundleContractSha256 $bundleContractHash `
    -SourceCommit $sourceCommit `
    -ToolchainEvidence $toolchainAfterBuild.Evidence `
    -BuildInputEvidence $BuildInputCustody.Evidence `
    -GeneratedPackagingInputEvidence $WebViewContext.GeneratedInputEvidence `
    -ParentEvidence $parentCopy `
    -HelperEvidence $helperCopy `
    -VerifierEvidence $verifierCopy `
    -FrontendSnapshot $frontendSnapshot `
    -IntelligenceEvidence $intelligenceEvidence `
    -McpEvidence $mcpCopy `
    -CliEvidence $cliCopy `
    -JevLiveReceiptEvidence $(if ($null -ne $jevLiveArtifacts) { $jevLiveArtifacts.Receipt } else { $null }) `
    -JevLiveLogEvidence $(if ($null -ne $jevLiveArtifacts) { $jevLiveArtifacts.Log } else { $null })

  Write-Host ""
  Write-Host "$Edition PrepareSigning completed; no installer was created." -ForegroundColor Green
  Write-Host "Signing directory: $signingFull" -ForegroundColor Green
  Write-Host "Receipt SHA256: $($receipt.Sha256)" -ForegroundColor Green
  Write-Host "Source commit: $sourceCommit (exact isolated snapshot of the clean source worktree)" -ForegroundColor Green
  $signingLeaves = if ($Edition -eq 'Connector') { 'code-hangar-desktop.exe, code-hangar-elevated.exe and code-hangar.exe' } else { 'code-hangar-desktop.exe and code-hangar-elevated.exe' }
  Write-Host "Next step: Authenticode-sign $signingLeaves externally, then create $script:CodeHangarReleaseManifestFileName with scripts/new-release-identity-manifest.ps1 using the printed receipt SHA-256 and edition." -ForegroundColor Yellow
  Write-Host "The receipt also binds the verified immutable frontend-dist snapshot ($($frontendSnapshot.Tree.Count) files, $($frontendSnapshot.Tree.Sha256))." -ForegroundColor Yellow
  Write-Host "Do not modify code-hangar-release-verify.exe or, for Connector, code-hangar-mcp.exe and the copied JEV live evidence; BundleSigned binds them to this receipt. The Connector CLI may change only through the external Authenticode step." -ForegroundColor Yellow
  } finally {
    foreach ($custody in $producedTargetCustodies) {
      Close-CodeHangarExactFileCustody -Custody $custody
    }
  }
}

function Get-CodeHangarAcceptedSignedCliHashLine {
  param(
    [Parameter(Mandatory = $true)]
    [ValidatePattern('^[0-9a-fA-F]{64}$')]
    [string]$Sha256
  )

  return "Connector signed CLI SHA256 accepted by BundleSigned (retain this exact value outside SigningDirectory): $($Sha256.ToLowerInvariant())"
}

function Invoke-CodeHangarBundleSigned {
  param(
    [Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition,
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [Parameter(Mandatory = $true)][string]$TargetDir,
    [Parameter(Mandatory = $true)]$WebViewContext,
    [Parameter(Mandatory = $true)][string]$ReleaseRootPublicBlobHex,
    [Parameter(Mandatory = $true)][string]$SigningDirectory,
    [Parameter(Mandatory = $true)][string]$ExpectedSigningReceiptSha256,
    [Parameter(Mandatory = $true)][string]$SignedParentPath,
    [Parameter(Mandatory = $true)][string]$SignedHelperPath,
    [string]$SignedCliPath,
    [Parameter(Mandatory = $true)][string]$ReleaseManifestPath,
    [Parameter(Mandatory = $true)]$SourceSnapshot,
    [Parameter(Mandatory = $true)]$CargoConfigCustody,
    [Parameter(Mandatory = $true)]$ToolchainCustody,
    [Parameter(Mandatory = $true)]$BuildInputCustody,
    [Parameter(Mandatory = $true)][string]$ExpectedSourceCommit,
    [Parameter(Mandatory = $true)][string]$ArtifactOutputTargetDir
  )

  if ([string]$SourceSnapshot.SourceCommit -cne $ExpectedSourceCommit -or
      -not ([System.IO.Path]::GetFullPath([string]$SourceSnapshot.RepoRoot)).Equals(
        [System.IO.Path]::GetFullPath($RepoRoot),
        [System.StringComparison]::OrdinalIgnoreCase
      )) {
    throw 'BundleSigned did not receive the exact isolated snapshot for the captured source commit.'
  }
  [void](Assert-CodeHangarReleaseSourceSnapshotState -Snapshot $SourceSnapshot -Label 'BundleSigned isolated source, before bundling')
  [void](Assert-CodeHangarCargoConfigChainCustodyState `
    -Custody $CargoConfigCustody `
    -Label 'BundleSigned Cargo configuration chain, before bundling')
  [void](Assert-CodeHangarReleaseToolchainCustodyState `
    -Custody $ToolchainCustody `
    -Toolchain $script:CodeHangarReleaseToolchain `
    -Label 'BundleSigned release toolchain, before bundling')
  [void](Assert-CodeHangarReleaseBuildInputCustodyState `
    -Custody $BuildInputCustody `
    -Label 'BundleSigned exact build inputs, before bundling')
  [void](Assert-CodeHangarGeneratedPackagingInputCustodyState `
    -Custody $WebViewContext.GeneratedInputCustody `
    -Label 'BundleSigned generated packaging inputs, before bundling')
  $version = [string]((Get-Content -LiteralPath (Join-Path $RepoRoot "package.json") -Raw | ConvertFrom-Json).version)
  $triple = Get-CodeHangarHostTargetTriple -RustcPath $BuildInputCustody.RustSelection.Rustc
  $cargoLockPath = Join-Path $RepoRoot "Cargo.lock"
  $cargoLockHash = (Get-FileHash -LiteralPath $cargoLockPath -Algorithm SHA256).Hash.ToLowerInvariant()
  $bundleContractHash = Get-CodeHangarBundleContractSha256 -RepoRoot $RepoRoot -Edition $Edition
  $sourceCommit = $ExpectedSourceCommit
  $preparation = Read-AndValidateCodeHangarSigningReceipt `
    -SigningDirectory $SigningDirectory `
    -Edition $Edition `
    -ExpectedVersion $version `
    -ExpectedTargetTriple $triple `
    -ExpectedPublicBlobHex $ReleaseRootPublicBlobHex `
    -ExpectedCargoLockSha256 $cargoLockHash `
    -ExpectedBundleContractSha256 $bundleContractHash `
    -ExpectedReceiptSha256 $ExpectedSigningReceiptSha256 `
    -ExpectedSourceCommit $sourceCommit `
    -ExpectedToolchainEvidence $script:CodeHangarReleaseToolchain.Evidence `
    -ExpectedBuildInputEvidence $BuildInputCustody.Evidence
  $expectedReleaseId = Get-CodeHangarReceiptBoundReleaseId `
    -Edition $Edition `
    -SigningReceiptSha256 $preparation.Evidence.Sha256

  $signedParent = Get-StableReleaseArtifactEvidence -Path $SignedParentPath -Label "The externally Authenticode-signed parent" -RequirePe
  $signedHelper = Get-StableReleaseArtifactEvidence -Path $SignedHelperPath -Label "The externally Authenticode-signed helper" -RequirePe
  $expectedSignedParent = Join-Path $preparation.Directory "code-hangar-desktop.exe"
  $expectedSignedHelper = Join-Path $preparation.Directory "code-hangar-elevated.exe"
  if (-not $signedParent.Path.Equals($expectedSignedParent, [System.StringComparison]::OrdinalIgnoreCase) -or
      -not $signedHelper.Path.Equals($expectedSignedHelper, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "Signed parent/helper must be the canonical in-place files in the receipt-bound SigningDirectory."
  }
  [void](Assert-PostSigningArtifactMatchesReceipt `
    -SignedEvidence $signedParent `
    -PreparedReceiptArtifact $preparation.Receipt.artifacts.parent `
    -Label "The externally Authenticode-signed parent")
  [void](Assert-PostSigningArtifactMatchesReceipt `
    -SignedEvidence $signedHelper `
    -PreparedReceiptArtifact $preparation.Receipt.artifacts.helper `
    -Label "The externally Authenticode-signed helper")
  if ($signedParent.Sha256 -ceq $signedHelper.Sha256) { throw "Signed parent and helper unexpectedly have identical bytes." }
  $signedCli = $null
  if ($Edition -eq 'Connector') {
    $signedCli = Get-StableReleaseArtifactEvidence -Path $SignedCliPath -Label "The externally Authenticode-signed CLI" -RequirePe
    $expectedSignedCli = Join-Path $preparation.Directory "code-hangar.exe"
    if (-not $signedCli.Path.Equals($expectedSignedCli, [System.StringComparison]::OrdinalIgnoreCase)) {
      throw "Signed CLI must be the canonical in-place code-hangar.exe in the receipt-bound SigningDirectory."
    }
    [void](Assert-PostSigningArtifactMatchesReceipt `
      -SignedEvidence $signedCli `
      -PreparedReceiptArtifact $preparation.Receipt.artifacts.cli `
      -Label "The externally Authenticode-signed CLI")
    $signedCli = Assert-CodeHangarValidAuthenticodeLeaf `
      -Evidence $signedCli `
      -Label "The externally Authenticode-signed CLI"
    if ($signedCli.Sha256 -ceq $signedParent.Sha256 -or $signedCli.Sha256 -ceq $signedHelper.Sha256) {
      throw "Signed CLI unexpectedly has bytes identical to another signed release executable."
    }
  } elseif (-not [string]::IsNullOrWhiteSpace($SignedCliPath)) {
    throw "Local BundleSigned must not receive a Connector CLI."
  }
  $manifestFull = Assert-RegularReleaseFile -Path $ReleaseManifestPath -Label "The RSA-PSS release identity manifest"
  if ([System.IO.Path]::GetFileName($manifestFull) -cne $script:CodeHangarReleaseManifestFileName) {
    throw "The release identity manifest leaf name must be exactly $script:CodeHangarReleaseManifestFileName."
  }
  $expectedManifest = Join-Path $preparation.Directory $script:CodeHangarReleaseManifestFileName
  if (-not $manifestFull.Equals($expectedManifest, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "The release identity manifest must be the canonical in-place file in the receipt-bound SigningDirectory."
  }
  $manifestEvidence = Get-StableReleaseArtifactEvidence -Path $manifestFull -Label "The RSA-PSS release identity manifest"
  if ($manifestEvidence.Length -gt 64KB) { throw "The release identity manifest exceeds its 64 KiB bound." }

  $runDirectory = New-GeneratedReleaseDirectory -RepoRoot $RepoRoot -Edition $Edition
  $locks = [System.Collections.Generic.List[System.IDisposable]]::new()
  $bundleInputLocks = [System.Collections.Generic.List[System.IDisposable]]::new()
  $frontendContext = $null
  try {
    $runVerifier = Set-ExactReleaseArtifact `
      -SourcePath $preparation.Verifier.Path `
      -DestinationPath (Join-Path $runDirectory "code-hangar-release-verify.exe") `
      -Label "The receipt-bound run verifier" `
      -ExpectedSha256 $preparation.Verifier.Sha256 `
      -RequirePe
    $locks.Add((Open-ReleaseArtifactReadLock -Path $runVerifier.Path -Label "The receipt-bound run verifier"))
    if ($Edition -eq 'Connector') {
      $locks.Add((Open-ReleaseArtifactReadLock -Path $preparation.JevLiveReceipt.Path -Label 'The receipt-bound JEV live receipt'))
      $locks.Add((Open-ReleaseArtifactReadLock -Path $preparation.JevLiveLog.Path -Label 'The receipt-bound JEV live smoke log'))
      [void](Assert-ReceiptBoundCodeHangarJevLiveArtifacts `
        -Preparation $preparation `
        -Label 'The locked pre-bundle JEV live evidence')
    }
    $preProofDir = Join-Path $runDirectory "pre-bundle-install"
    [void][System.IO.Directory]::CreateDirectory($preProofDir)
    $proofParent = Set-ExactReleaseArtifact -SourcePath $signedParent.Path -DestinationPath (Join-Path $preProofDir "code-hangar-desktop.exe") -Label "Pre-bundle signed parent" -ExpectedSha256 $signedParent.Sha256 -RequirePe
    $proofHelper = Set-ExactReleaseArtifact -SourcePath $signedHelper.Path -DestinationPath (Join-Path $preProofDir "code-hangar-elevated.exe") -Label "Pre-bundle signed helper" -ExpectedSha256 $signedHelper.Sha256 -RequirePe
    $proofManifest = Set-ExactReleaseArtifact -SourcePath $manifestFull -DestinationPath (Join-Path $preProofDir $script:CodeHangarReleaseManifestFileName) -Label "Pre-bundle release manifest" -ExpectedSha256 $manifestEvidence.Sha256
    $proofCli = $null
    if ($Edition -eq 'Connector') {
      $proofCli = Set-ExactReleaseArtifact -SourcePath $signedCli.Path -DestinationPath (Join-Path $preProofDir "code-hangar.exe") -Label "Pre-bundle signed CLI" -ExpectedSha256 $signedCli.Sha256 -RequirePe
    }
    foreach ($entry in @(
        @{ Path = $proofParent.Path; Label = "The pre-bundle signed parent proof" },
        @{ Path = $proofHelper.Path; Label = "The pre-bundle signed helper proof" },
        @{ Path = $proofManifest.Path; Label = "The pre-bundle signed manifest proof" }
      )) {
      $locks.Add((Open-ReleaseArtifactReadLock -Path $entry.Path -Label $entry.Label))
    }
    if ($Edition -eq 'Connector') {
      $locks.Add((Open-ReleaseArtifactReadLock -Path $proofCli.Path -Label "The pre-bundle signed CLI proof"))
    }
    $preProof = Invoke-CodeHangarReleaseVerifier `
      -VerifierPath $runVerifier.Path `
      -InstallDirectory $preProofDir `
      -ExpectedParentSha256 $proofParent.Sha256 `
      -ExpectedHelperSha256 $proofHelper.Sha256
    if ([string]$preProof.manifest_sha256 -cne $proofManifest.Sha256 -or
        [string]$preProof.release_id -cne $expectedReleaseId) {
      throw "Release verifier proof does not match the receipt-bound release manifest identity."
    }

    $targetRelease = Join-Path $TargetDir "release"
    if (-not (Test-Path -LiteralPath $targetRelease)) { [void][System.IO.Directory]::CreateDirectory($targetRelease) }
    Assert-FixedLocalPathChain -Path $targetRelease -Label "The release staging directory" -RequireExisting
    $targetParent = Join-Path $targetRelease "code-hangar-desktop.exe"
    $sidecarDir = Join-Path $RepoRoot "apps\desktop\src-tauri\binaries"
    if (-not (Test-Path -LiteralPath $sidecarDir)) { [void][System.IO.Directory]::CreateDirectory($sidecarDir) }
    Assert-FixedLocalPathChain -Path $sidecarDir -Label "The staged-sidecar path" -RequireExisting
    Remove-StagedReleaseArtifacts -SidecarDir $sidecarDir
    $intelligenceStage = Join-Path $sidecarDir "intelligence"
    if (Test-Path -LiteralPath $intelligenceStage) {
      # Fixed repository child; reject redirects before replacing stale staging.
      Assert-FixedLocalPathChain -Path $intelligenceStage -Label "Prior intelligence stage" -RequireExisting
      [void](Get-CanonicalReleaseTreeFiles -Root $intelligenceStage -Label "Prior intelligence stage")
      Remove-Item -LiteralPath $intelligenceStage -Recurse -Force
    }
    [void](Copy-CanonicalReleaseTree -SourceRoot $preparation.IntelligenceRoot -DestinationRoot $intelligenceStage -Schema $script:IntelligenceTreeSchema -Label "Intelligence bundle snapshot")
    [void](Assert-CanonicalReleaseTreeEvidence -Root $intelligenceStage -Schema $script:IntelligenceTreeSchema -Label "Staged intelligence" -ExpectedCount $preparation.Receipt.intelligence.Count -ExpectedSha256 $preparation.Receipt.intelligence.Sha256)
    foreach ($resource in @(Get-CanonicalReleaseTreeFiles -Root $preparation.IntelligenceRoot -Label "Receipt-bound intelligence")) {
      $locks.Add((Open-ReleaseArtifactReadLock -Path $resource.FullName -Label "Receipt-bound intelligence"))
    }
    $stagedHelper = Join-Path $sidecarDir "code-hangar-elevated-$triple.exe"
    $stagedManifest = Join-Path $sidecarDir $script:CodeHangarReleaseManifestFileName
    $stagedParentEvidence = Set-ExactReleaseArtifact -SourcePath $proofParent.Path -DestinationPath $targetParent -Label "The exact signed desktop bundle input" -ExpectedSha256 $proofParent.Sha256 -RequirePe
    $stagedHelperEvidence = Set-ExactReleaseArtifact -SourcePath $proofHelper.Path -DestinationPath $stagedHelper -Label "The exact signed elevated-helper sidecar" -ExpectedSha256 $proofHelper.Sha256 -RequirePe
    $stagedManifestEvidence = Set-ExactReleaseArtifact -SourcePath $proofManifest.Path -DestinationPath $stagedManifest -Label "The exact signed release-manifest resource" -ExpectedSha256 $proofManifest.Sha256
    $stagedMcpEvidence = $null
    $stagedMcp = $null
    $stagedCliEvidence = $null
    $stagedCli = $null
    if ($Edition -eq "Connector") {
      $stagedMcp = Join-Path $sidecarDir "code-hangar-mcp-$triple.exe"
      $stagedMcpEvidence = Set-ExactReleaseArtifact -SourcePath $preparation.Mcp.Path -DestinationPath $stagedMcp -Label "The receipt-bound MCP sidecar" -ExpectedSha256 $preparation.Mcp.Sha256 -RequirePe
      $stagedCli = Join-Path $sidecarDir "code-hangar-$triple.exe"
      $stagedCliEvidence = Set-ExactReleaseArtifact -SourcePath $proofCli.Path -DestinationPath $stagedCli -Label "The exact signed CLI sidecar" -ExpectedSha256 $proofCli.Sha256 -RequirePe
    }

    foreach ($entry in @(
        @{ Path = $targetParent; Label = "The signed desktop bundle input" },
        @{ Path = $stagedHelper; Label = "The signed helper bundle input" },
        @{ Path = $stagedManifest; Label = "The signed manifest bundle input" }
      )) {
      $bundleInputLocks.Add((Open-ReleaseArtifactReadLock -Path $entry.Path -Label $entry.Label))
    }
    if ($Edition -eq "Connector") {
      $bundleInputLocks.Add((Open-ReleaseArtifactReadLock -Path $stagedMcp -Label "The receipt-bound MCP bundle input"))
      # The CLI is a signed immutable leaf. Keep its write/delete-denying read
      # handle in the long-lived set so it remains under custody while NSIS
      # reads it. Only inputs that Tauri must rewrite belong in
      # $bundleInputLocks, which is released immediately before bundling.
      $locks.Add((Open-ReleaseArtifactReadLock -Path $stagedCli -Label "The signed CLI bundle input"))
    }

    $releaseVersion = $version
    $expectedInstallerName = if ($Edition -eq "Connector") {
      "Code Hangar AI Connector_${releaseVersion}_x64-setup.exe"
    } else {
      "Code Hangar_${releaseVersion}_x64-setup.exe"
    }
    $nsisDir = Join-Path $targetRelease "bundle\nsis"
    Assert-FixedLocalPathChain -Path $nsisDir -Label "The NSIS output path"
    # The isolated source snapshot has no built frontend, and the bundle
    # context needs a prior dist to put back: give it the receipt-bound one.
    $snapshotDist = Join-Path $RepoRoot 'apps\desktop\dist'
    if (-not (Test-Path -LiteralPath $snapshotDist)) {
      [void](Copy-CanonicalReleaseTree -SourceRoot $preparation.Frontend.Directory -DestinationRoot $snapshotDist -Schema $script:CodeHangarFrontendSnapshotSchema -Label 'Isolated-snapshot placeholder frontend dist')
    }
    $frontendContext = Enter-CodeHangarFrontendSnapshotBundleContext `
      -RepoRoot $RepoRoot `
      -FrontendSnapshot $preparation.Frontend `
      -RunDirectory $runDirectory
    Invoke-CodeHangarFrontendEditionCheck `
      -RepoRoot $RepoRoot `
      -Edition $Edition `
      -NodePath $script:CodeHangarReleaseToolchain.Node `
      -FailureLabel "$Edition receipt-bound frontend isolation check"
    Assert-CodeHangarFrontendSnapshotBundleContextState -Context $frontendContext
    $runStartedAtUtc = [datetime]::UtcNow
    Remove-EditionRawInstallers -NsisDir $nsisDir -Edition $Edition
    $desktopFeature = if ($Edition -eq "Connector") { "agent_automation" } else { "mutation" }
    $tauriCli = Join-Path $RepoRoot "node_modules\@tauri-apps\cli\tauri.js"
    Set-Location (Join-Path $RepoRoot "apps\desktop")
    [void](Get-ValidatedNsisCompiler)
    # Tauri 2.11 NSIS stamps the parent with an exclusive open. Keep the
    # receipt-bound proof copies locked; release only these staged inputs.
    # Post-bundle SHA-256 checks below still refuse any mutation.
    Close-ReleaseArtifactLocks -Locks $bundleInputLocks
    $tauriArguments = @("bundle", "--no-sign", "--ci", "--bundles", "nsis", "--features", $desktopFeature) + @($WebViewContext.TauriConfigArguments)
    Invoke-CheckedExternalCommand `
      -FilePath $script:CodeHangarReleaseToolchain.Node `
      -Arguments (@($tauriCli) + $tauriArguments) `
      -FailureLabel "$Edition signed-input NSIS bundling"
    Set-Location $RepoRoot
    [void](Get-ValidatedNsisCompiler)
    Assert-CodeHangarFrontendSnapshotBundleContextState -Context $frontendContext
    [void](Assert-CodeHangarCargoConfigChainCustodyState `
      -Custody $CargoConfigCustody `
      -Label 'BundleSigned Cargo configuration chain, after bundling')

    $cargoLockHashAfter = (Get-FileHash -LiteralPath $cargoLockPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($cargoLockHashAfter -cne $cargoLockHash) { throw "Cargo.lock changed during BundleSigned; refusing the bundle." }
    $bundleContractHashAfter = Get-CodeHangarBundleContractSha256 -RepoRoot $RepoRoot -Edition $Edition
    if ($bundleContractHashAfter -cne $bundleContractHash) { throw "The canonical bundle contract changed during BundleSigned; refusing the bundle." }
    [void](Assert-CodeHangarReleaseSourceSnapshotState -Snapshot $SourceSnapshot -Label 'BundleSigned isolated source, after bundling')
    $toolchainAfterBundle = Get-CodeHangarReleaseToolchain -RepoRoot $RepoRoot
    if ([string]$toolchainAfterBundle.Evidence.contract_sha256 -cne [string]$preparation.Receipt.toolchain.contract_sha256) {
      throw 'The release toolchain or build environment changed during BundleSigned; refusing the bundle.'
    }
    [void](Assert-CodeHangarReleaseToolchainCustodyState `
      -Custody $ToolchainCustody `
      -Toolchain $toolchainAfterBundle `
      -Label 'BundleSigned release toolchain, after bundling')
    [void](Assert-CodeHangarGeneratedPackagingInputCustodyState `
      -Custody $WebViewContext.GeneratedInputCustody `
      -Label 'BundleSigned generated packaging inputs, after bundling')
    [void](Assert-CodeHangarReleaseBuildInputCustodyState `
      -Custody $BuildInputCustody `
      -Label 'BundleSigned exact build inputs, after bundling')
    foreach ($expected in @(
        @{ Path = $targetParent; Label = "Post-bundle signed desktop input"; Sha256 = $stagedParentEvidence.Sha256; Pe = $true },
        @{ Path = $stagedHelper; Label = "Post-bundle signed helper input"; Sha256 = $stagedHelperEvidence.Sha256; Pe = $true },
        @{ Path = $stagedManifest; Label = "Post-bundle release manifest"; Sha256 = $stagedManifestEvidence.Sha256; Pe = $false }
      )) {
      $actual = Get-StableReleaseArtifactEvidence -Path $expected.Path -Label $expected.Label -RequirePe:$expected.Pe
      if ($actual.Sha256 -cne $expected.Sha256) { throw "$($expected.Label) changed during tauri bundle --no-sign." }
    }
    if ($Edition -eq "Connector") {
      $mcpAfter = Get-StableReleaseArtifactEvidence -Path $stagedMcp -Label "Post-bundle MCP sidecar" -RequirePe
      if ($mcpAfter.Sha256 -cne $stagedMcpEvidence.Sha256) { throw "The MCP sidecar changed during tauri bundle --no-sign." }
      $cliAfter = Get-StableReleaseArtifactEvidence -Path $stagedCli -Label "Post-bundle signed CLI sidecar" -RequirePe
      if ($cliAfter.Sha256 -cne $stagedCliEvidence.Sha256) { throw "The signed CLI changed during tauri bundle --no-sign." }
      [void](Assert-CodeHangarValidAuthenticodeLeaf -Evidence $cliAfter -Label "The post-bundle signed CLI")
      [void](Assert-ReceiptBoundCodeHangarJevLiveArtifacts `
        -Preparation $preparation `
        -Label 'The locked post-bundle JEV live evidence')
    }

    [void](Assert-CanonicalReleaseTreeEvidence -Root $intelligenceStage -Schema $script:IntelligenceTreeSchema -Label "Post-bundle intelligence" -ExpectedCount $preparation.Receipt.intelligence.Count -ExpectedSha256 $preparation.Receipt.intelligence.Sha256)
    $postProofDir = Join-Path $runDirectory "post-bundle-install"
    [void][System.IO.Directory]::CreateDirectory($postProofDir)
    $postParent = Set-ExactReleaseArtifact -SourcePath $targetParent -DestinationPath (Join-Path $postProofDir "code-hangar-desktop.exe") -Label "Post-bundle proof parent" -ExpectedSha256 $stagedParentEvidence.Sha256 -RequirePe
    $postHelper = Set-ExactReleaseArtifact -SourcePath $stagedHelper -DestinationPath (Join-Path $postProofDir "code-hangar-elevated.exe") -Label "Post-bundle proof helper" -ExpectedSha256 $stagedHelperEvidence.Sha256 -RequirePe
    $postManifest = Set-ExactReleaseArtifact -SourcePath $stagedManifest -DestinationPath (Join-Path $postProofDir $script:CodeHangarReleaseManifestFileName) -Label "Post-bundle proof manifest" -ExpectedSha256 $stagedManifestEvidence.Sha256
    if ($Edition -eq 'Connector') {
      [void](Set-ExactReleaseArtifact -SourcePath $stagedCli -DestinationPath (Join-Path $postProofDir "code-hangar.exe") -Label "Post-bundle proof CLI" -ExpectedSha256 $stagedCliEvidence.Sha256 -RequirePe)
    }
    $postProof = Invoke-CodeHangarReleaseVerifier `
      -VerifierPath $runVerifier.Path `
      -InstallDirectory $postProofDir `
      -ExpectedParentSha256 $postParent.Sha256 `
      -ExpectedHelperSha256 $postHelper.Sha256
    if ([string]$postProof.release_id -cne $expectedReleaseId -or
        [string]$postProof.release_id -cne [string]$preProof.release_id -or
        [string]$postProof.manifest_sha256 -cne $postManifest.Sha256 -or
        [string]$postProof.manifest_sha256 -cne [string]$preProof.manifest_sha256) {
      throw "Post-bundle release verification no longer matches the pre-bundle release identity."
    }

    Assert-FixedLocalPathChain -Path $nsisDir -Label "The final NSIS output path" -RequireExisting
    $installer = Get-ValidatedFreshInstaller `
      -NsisDir $nsisDir `
      -Edition $Edition `
      -ExpectedFileName $expectedInstallerName `
      -StartedAtUtc $runStartedAtUtc
    $installer = Assert-RawUnsignedHoldInstaller `
      -Path $installer.Path `
      -ExpectedSha256 $installer.Sha256
    $outputNsisDir = Join-Path $ArtifactOutputTargetDir 'release\bundle\nsis'
    if (-not (Test-Path -LiteralPath $outputNsisDir)) {
      [void][System.IO.Directory]::CreateDirectory($outputNsisDir)
    }
    Assert-FixedLocalPathChain -Path $outputNsisDir -Label 'The installer output path' -RequireExisting
    Remove-EditionRawInstallers -NsisDir $outputNsisDir -Edition $Edition
    $installer = Set-ExactReleaseArtifact `
      -SourcePath $installer.Path `
      -DestinationPath (Join-Path $outputNsisDir $expectedInstallerName) `
      -Label "The exported unsigned $Edition installer" `
      -ExpectedSha256 $installer.Sha256 `
      -RequirePe
    $installer = Assert-RawUnsignedHoldInstaller -Path $installer.Path -ExpectedSha256 $installer.Sha256
    Write-Host ""
    Write-Host "$Edition BundleSigned created an installer with verified programs, not signed yet: $($installer.Path)" -ForegroundColor Green
    Write-Host "Unsigned installer SHA256: $($installer.Sha256)" -ForegroundColor Green
    if ($Edition -eq 'Connector') {
      Write-Host (Get-CodeHangarAcceptedSignedCliHashLine -Sha256 $cliAfter.Sha256) -ForegroundColor Green
    }
    Write-Host "Release identity: $($postProof.release_id)" -ForegroundColor Green
    Write-Host "Source commit: $sourceCommit (exact isolated snapshot, the one the signing receipt records)" -ForegroundColor Green
    Write-Host "NOT READY TO PUBLISH: the outer setup is proven NotSigned; the embedded uninstaller is not claimed signed or release-ready. Do not publish; use an audited NSIS signCommand flow and verify both setup and installed uninstaller in a reset VM." -ForegroundColor Yellow
  } finally {
    $frontendRestoreError = $null
    if ($null -ne $frontendContext) {
      try {
        Restore-CodeHangarFrontendSnapshotBundleContext -Context $frontendContext
      } catch {
        $frontendRestoreError = $_
      }
    }
    Close-ReleaseArtifactLocks -Locks $bundleInputLocks
    foreach ($lock in $locks) { $lock.Dispose() }
    $generatedCleanupError = $null
    try {
      Remove-GeneratedReleaseDirectory -RepoRoot $RepoRoot -RunDirectory $runDirectory
    } catch {
      $generatedCleanupError = $_
    }
    if ($null -ne $frontendRestoreError) { throw $frontendRestoreError }
    if ($null -ne $generatedCleanupError) { throw $generatedCleanupError }
  }
}

function Invoke-CodeHangarReleasePackaging {
  param(
    [Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition,
    [Parameter(Mandatory = $true)][string]$RepoRoot,
    [string]$WebView2InstallerPath,
    [string]$RuntimeDirectory,
    [string]$BasicModelPackPath,
    [switch]$PreflightOnly,
    [switch]$PrepareSigning,
    [switch]$BundleSigned,
    [string]$ReleaseRootPublicBlobHex,
    [string]$SigningDirectory,
    [string]$JevLiveReceiptPath,
    [string]$ExpectedJevLiveReceiptSha256,
    [string]$ExpectedSigningReceiptSha256,
    [string]$SignedParentPath,
    [string]$SignedHelperPath,
    [string]$SignedCliPath,
    [string]$ReleaseManifestPath,
    [switch]$SelfTest
  )

  Assert-CodeHangarPackagingMode -PreflightOnly:$PreflightOnly -PrepareSigning:$PrepareSigning -BundleSigned:$BundleSigned -SelfTest:$SelfTest
  if (($PrepareSigning -or $BundleSigned) -and $null -ne (Get-CodeHangarVerifiedChildBuildEnvironment)) {
    throw 'An imported child environment binding cannot authorize release signing or bundling; invoke the canonical release wrapper with an unbound environment.'
  }
  Assert-CodeHangarJevLiveReceiptParameterGate `
    -Edition $Edition `
    -JevLiveReceiptPath $JevLiveReceiptPath `
    -ExpectedJevLiveReceiptSha256 $ExpectedJevLiveReceiptSha256 `
    -PreflightOnly:$PreflightOnly `
    -PrepareSigning:$PrepareSigning `
    -BundleSigned:$BundleSigned `
    -SelfTest:$SelfTest
  $preflightScript = Join-Path $RepoRoot "scripts\packaging-preflight.mjs"
  if ($SelfTest) {
    foreach ($value in @($WebView2InstallerPath, $ReleaseRootPublicBlobHex, $SigningDirectory, $JevLiveReceiptPath, $ExpectedJevLiveReceiptSha256, $ExpectedSigningReceiptSha256, $SignedParentPath, $SignedHelperPath, $SignedCliPath, $ReleaseManifestPath)) {
      if (-not [string]::IsNullOrWhiteSpace($value)) { throw "-SelfTest does not accept release input parameters." }
    }
    Assert-PackagingEnvironmentOverrides
    $script:CodeHangarReleaseToolchain = Get-CodeHangarReleaseToolchain -RepoRoot $RepoRoot
    Invoke-CheckedExternalCommand -FilePath $script:CodeHangarReleaseToolchain.Node `
      -Arguments @($preflightScript, '--self-test') -ReadOnlyNodePreflight -FailureLabel 'Packaging preflight self-test'
    & (Join-Path $RepoRoot "scripts\cli-packaging-selftest.ps1")
    Invoke-PackagingCommonSelfTest -Edition $Edition
    & (Join-Path $RepoRoot "scripts\new-release-identity-manifest.ps1") -SelfTest
    if ($LASTEXITCODE -ne 0) { throw "Release identity manifest self-test failed with exit code $LASTEXITCODE." }
    return
  }

  # This product ships no embedded model. Never silently bundle old inputs.
  if (-not [string]::IsNullOrWhiteSpace($RuntimeDirectory) -or -not [string]::IsNullOrWhiteSpace($BasicModelPackPath)) {
    throw "Embedded model inputs are retired. Omit RuntimeDirectory and BasicModelPackPath."
  }
  if ([string]::IsNullOrWhiteSpace($WebView2InstallerPath)) {
    throw "-WebView2InstallerPath is required. It must identify the explicitly pinned offline installer."
  }
  if ($PreflightOnly) {
    foreach ($value in @($ReleaseRootPublicBlobHex, $SigningDirectory, $JevLiveReceiptPath, $ExpectedJevLiveReceiptSha256, $ExpectedSigningReceiptSha256, $SignedParentPath, $SignedHelperPath, $SignedCliPath, $ReleaseManifestPath)) {
      if (-not [string]::IsNullOrWhiteSpace($value)) { throw "-PreflightOnly does not accept signing or signed-artifact parameters." }
    }
  } elseif ($PrepareSigning) {
    if ([string]::IsNullOrWhiteSpace($ReleaseRootPublicBlobHex) -or [string]::IsNullOrWhiteSpace($SigningDirectory)) {
      throw "-PrepareSigning requires -ReleaseRootPublicBlobHex and a new -SigningDirectory."
    }
    foreach ($value in @($ExpectedSigningReceiptSha256, $SignedParentPath, $SignedHelperPath, $SignedCliPath, $ReleaseManifestPath)) {
      if (-not [string]::IsNullOrWhiteSpace($value)) { throw "-PrepareSigning does not accept signed parent/helper/CLI/manifest inputs." }
    }
  } else {
    foreach ($required in @{
        ReleaseRootPublicBlobHex = $ReleaseRootPublicBlobHex
        SigningDirectory = $SigningDirectory
        ExpectedSigningReceiptSha256 = $ExpectedSigningReceiptSha256
        SignedParentPath = $SignedParentPath
        SignedHelperPath = $SignedHelperPath
        ReleaseManifestPath = $ReleaseManifestPath
      }.GetEnumerator()) {
      if ([string]::IsNullOrWhiteSpace([string]$required.Value)) { throw "-BundleSigned requires -$($required.Key)." }
    }
    if ($Edition -eq 'Connector' -and [string]::IsNullOrWhiteSpace($SignedCliPath)) {
      throw "-BundleSigned requires -SignedCliPath for Connector."
    }
    if ($Edition -eq 'Local' -and -not [string]::IsNullOrWhiteSpace($SignedCliPath)) {
      throw "Local -BundleSigned does not accept -SignedCliPath."
    }
  }

  $normalizedPublicBlob = $null
  if (-not $PreflightOnly) {
    $normalizedPublicBlob = Assert-ReleaseRootPublicBlobHex -Value $ReleaseRootPublicBlobHex
  }
  $priorWorkerHash = $env:CODE_HANGAR_LOCAL_WORKER_SHA256
  $packagingLock = $null
  $webViewContext = $null
  $sourceSnapshot = $null
  $cargoConfigCustody = $null
  $toolchainCustody = $null
  $buildInputCustody = $null
  $activeRepoRoot = [System.IO.Path]::GetFullPath($RepoRoot)
  $capturedSourceCommit = $null
  $packagingEnvironmentNames = @(
    'CARGO_HOME', 'RUSTUP_HOME', 'RUSTUP_TOOLCHAIN', 'RUSTC', 'RUSTC_WRAPPER',
    'RUSTC_WORKSPACE_WRAPPER', 'RUSTFLAGS', 'RUSTDOCFLAGS', 'CARGO_ENCODED_RUSTFLAGS',
    'CARGO_TARGET_DIR', 'CARGO_NET_OFFLINE', 'CARGO_INCREMENTAL', 'CARGO_TERM_COLOR',
    'CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER', 'CC', 'CXX', 'AR',
    'CC_X86_64_PC_WINDOWS_MSVC', 'CXX_X86_64_PC_WINDOWS_MSVC', 'AR_X86_64_PC_WINDOWS_MSVC',
    'RC', 'INCLUDE', 'LIB', 'LIBPATH', 'VCINSTALLDIR', 'VCToolsInstallDir',
    'WindowsSdkDir', 'WindowsSDKVersion', 'UniversalCRTSdkDir', 'UCRTVersion', 'OPENSSL_RUST_USE_NASM',
    'PATH', 'SystemRoot', 'WINDIR', 'SystemDrive', 'ProgramData',
    'TEMP', 'TMP', 'COMSPEC', 'PATHEXT', 'LOCALAPPDATA',
    'npm_config_offline', 'npm_config_audit', 'npm_config_fund', 'npm_config_userconfig',
    'npm_config_globalconfig', 'npm_config_cache', 'GIT_NO_LAZY_FETCH',
    'GIT_NO_REPLACE_OBJECTS', 'GIT_OPTIONAL_LOCKS', 'GIT_PAGER', 'GIT_TERMINAL_PROMPT',
    'GIT_CONFIG_NOSYSTEM', 'GIT_CONFIG_GLOBAL', 'NO_COLOR', 'DOTNET_CLI_TELEMETRY_OPTOUT',
    'POWERSHELL_TELEMETRY_OPTOUT'
  )
  $priorPackagingEnvironment = @{}
  foreach ($name in $packagingEnvironmentNames) {
    $priorPackagingEnvironment[$name] = [pscustomobject]@{
      Exists = Test-Path -LiteralPath "Env:$name"
      Value = [System.Environment]::GetEnvironmentVariable($name, 'Process')
    }
  }
  $hadReleaseRoot = Test-Path Env:\CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX
  $priorReleaseRoot = $env:CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX
  try {
    $packagingLock = Enter-WorktreePackagingLock -RepoRoot $RepoRoot
    Assert-PackagingEnvironmentOverrides
    if (-not $PreflightOnly) {
      Assert-CodeHangarNeutralReleaseTemp
      # Acquire the executable handles before Git reads the commit. The same
      # handles remain live through dependency materialisation and every
      # artifact-producing command, including all later Git/Node/Cargo calls.
      $toolchainCustody = Open-CodeHangarReleaseToolchainCustody -RepoRoot $RepoRoot
      $snapshotGit = [string]$toolchainCustody.Git
      $capturedSourceCommit = Get-CodeHangarCleanSourceCommit `
        -RepoRoot $RepoRoot `
        -Label "$Edition release snapshot capture" `
        -GitExecutable $snapshotGit
      $sourceSnapshot = New-CodeHangarReleaseSourceSnapshot `
        -SourceRepoRoot $RepoRoot `
        -SourceCommit $capturedSourceCommit `
        -GitExecutable $snapshotGit
      $activeRepoRoot = [string]$sourceSnapshot.RepoRoot
    }
    $targetDir = Initialize-CodeHangarOfflinePackagingEnvironment -RepoRoot $activeRepoRoot
    $script:CodeHangarReleaseToolchain = Get-CodeHangarReleaseToolchain -RepoRoot $activeRepoRoot
    if ($null -ne $toolchainCustody) {
      [void](Assert-CodeHangarReleaseToolchainCustodyState `
        -Custody $toolchainCustody `
        -Toolchain $script:CodeHangarReleaseToolchain `
        -Label "$Edition release toolchain before dependency materialisation")
    }
    if ($null -ne $sourceSnapshot) {
      [void](Initialize-CodeHangarReleaseSourceDependencies `
        -Snapshot $sourceSnapshot `
        -Toolchain $script:CodeHangarReleaseToolchain `
        -ToolchainCustody $toolchainCustody)
      [void](Assert-CodeHangarReleaseToolchainCustodyState `
        -Custody $toolchainCustody `
        -Toolchain $script:CodeHangarReleaseToolchain `
        -Label "$Edition release toolchain after dependency materialisation")
      $buildInputCustody = Initialize-CodeHangarReleaseBuildInputCustody `
        -Snapshot $sourceSnapshot `
        -Toolchain $script:CodeHangarReleaseToolchain `
        -ToolchainCustody $toolchainCustody
      $cargoConfigCustody = $buildInputCustody.CargoConfigCustody
      $script:CodeHangarReleaseToolchain = Get-CodeHangarReleaseToolchain -RepoRoot $activeRepoRoot
      [void](Assert-CodeHangarReleaseToolchainCustodyState `
        -Custody $toolchainCustody `
        -Toolchain $script:CodeHangarReleaseToolchain `
        -Label "$Edition release toolchain after build-input isolation")
    }
    if (-not $PreflightOnly) {
      if ($hadReleaseRoot -and -not [string]::IsNullOrWhiteSpace($priorReleaseRoot) -and
          $priorReleaseRoot.ToUpperInvariant() -cne $normalizedPublicBlob) {
        throw "Existing CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX conflicts with the explicit release root."
      }
      $env:CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX = $normalizedPublicBlob
    }

    $preflightScript = Join-Path $activeRepoRoot "scripts\packaging-preflight.mjs"
    $manifestPath = Join-Path $activeRepoRoot "scripts\release-inputs\webview2-x64.json"
    $webViewContext = New-PinnedWebView2PackagingContext `
      -RepoRoot $activeRepoRoot `
      -Edition $Edition `
      -InstallerPath $WebView2InstallerPath `
      -ManifestPath $manifestPath
    Invoke-GeneratedNsisHookSyntaxCheck -Context $webViewContext
    $nodeArgs = @(
      $preflightScript,
      "--tauri",
      "--manifest", $webViewContext.ManifestPath,
      "--webview", $webViewContext.Staged.Evidence.Path,
      "--override", $webViewContext.OverridePath,
      "--hook", $webViewContext.HookPath,
      "--base-hook", $webViewContext.BaseHookPath,
      "--edition", $Edition.ToLowerInvariant()
    )
    for ($index = 1; $index -lt $webViewContext.TauriConfigArguments.Count; $index += 2) {
      $nodeArgs += @("--config-order", $webViewContext.TauriConfigArguments[$index])
    }
    Invoke-CheckedExternalCommand `
      -FilePath $script:CodeHangarReleaseToolchain.Node `
      -Arguments $nodeArgs `
      -ReadOnlyNodePreflight `
      -FailureLabel "$Edition pinned-WebView2 packaging preflight"
    [void](Assert-CodeHangarGeneratedPackagingInputCustodyState `
      -Custody $webViewContext.GeneratedInputCustody `
      -Label "$Edition generated packaging inputs after canonical preflight")
    if ($null -ne $toolchainCustody) {
      [void](Assert-CodeHangarReleaseToolchainCustodyState `
        -Custody $toolchainCustody `
        -Toolchain $script:CodeHangarReleaseToolchain `
        -Label "$Edition release toolchain after canonical preflight")
    }
    if ($PreflightOnly) {
      Write-Host "$Edition packaging preflight passed. No build or packaging command was run." -ForegroundColor Green
      return
    }

    if ($PrepareSigning) {
      Invoke-CodeHangarPrepareSigning `
        -Edition $Edition `
        -RepoRoot $activeRepoRoot `
        -TargetDir $targetDir `
        -WebViewContext $webViewContext `
        -ReleaseRootPublicBlobHex $normalizedPublicBlob `
        -SigningDirectory $SigningDirectory `
        -SourceSnapshot $sourceSnapshot `
        -CargoConfigCustody $cargoConfigCustody `
        -ToolchainCustody $toolchainCustody `
        -BuildInputCustody $buildInputCustody `
        -ExpectedSourceCommit $capturedSourceCommit `
        -EvidenceRepoRoot $RepoRoot `
        -JevLiveReceiptPath $JevLiveReceiptPath `
        -ExpectedJevLiveReceiptSha256 $ExpectedJevLiveReceiptSha256 `
        -RuntimeDirectory $RuntimeDirectory `
        -BasicModelPackPath $BasicModelPackPath
    } else {
      Invoke-CodeHangarBundleSigned `
        -Edition $Edition `
        -RepoRoot $activeRepoRoot `
        -TargetDir $targetDir `
        -WebViewContext $webViewContext `
        -ReleaseRootPublicBlobHex $normalizedPublicBlob `
        -SigningDirectory $SigningDirectory `
        -ExpectedSigningReceiptSha256 $ExpectedSigningReceiptSha256 `
        -SignedParentPath $SignedParentPath `
        -SignedHelperPath $SignedHelperPath `
        -SignedCliPath $SignedCliPath `
        -ReleaseManifestPath $ReleaseManifestPath `
        -SourceSnapshot $sourceSnapshot `
        -CargoConfigCustody $cargoConfigCustody `
        -ToolchainCustody $toolchainCustody `
        -BuildInputCustody $buildInputCustody `
        -ExpectedSourceCommit $capturedSourceCommit `
        -ArtifactOutputTargetDir (Join-Path $RepoRoot 'target')
    }
    [void](Assert-CodeHangarReleaseToolchainCustodyState `
      -Custody $toolchainCustody `
      -Toolchain $script:CodeHangarReleaseToolchain `
      -Label "$Edition release toolchain at artifact-producing phase completion")
    [void](Assert-CodeHangarGeneratedPackagingInputCustodyState `
      -Custody $webViewContext.GeneratedInputCustody `
      -Label "$Edition generated packaging inputs at artifact-producing phase completion")
    [void](Assert-CodeHangarReleaseBuildInputCustodyState `
      -Custody $buildInputCustody `
      -Label "$Edition release build inputs at artifact-producing phase completion")
  } finally {
    $env:CODE_HANGAR_LOCAL_WORKER_SHA256 = $priorWorkerHash
    Set-Location $RepoRoot
    $cleanupError = $null
    try {
      if ($null -ne $webViewContext) {
        Remove-PinnedWebView2PackagingContext -Context $webViewContext -RepoRoot $activeRepoRoot
      }
    } catch {
      $cleanupError = $_
    }
    Close-CodeHangarReleaseBuildInputCustody -Custody $buildInputCustody
    $buildInputCustody = $null
    $cargoConfigCustody = $null
    try {
      if ($null -ne $sourceSnapshot) { Remove-CodeHangarReleaseSourceSnapshot -Snapshot $sourceSnapshot }
    } catch {
      if ($null -eq $cleanupError) { $cleanupError = $_ }
    }
    Close-CodeHangarReleaseToolchainCustody -Custody $toolchainCustody
    $toolchainCustody = $null
    try {
      if ($null -ne $packagingLock) { $packagingLock.Dispose() }
    } finally {
      try {
        if ($hadReleaseRoot) {
          $env:CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX = $priorReleaseRoot
        } else {
          Remove-Item Env:\CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX -ErrorAction SilentlyContinue
        }
      } finally {
        foreach ($name in $packagingEnvironmentNames) {
          $prior = $priorPackagingEnvironment[$name]
          if ($prior.Exists) {
            Set-Item -LiteralPath "Env:$name" -Value ([string]$prior.Value)
          } else {
            Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue
          }
        }
      }
    }
    if ($null -ne $cleanupError) { throw $cleanupError }
  }
}

function Write-PackagingSelfTestPe {
  param([Parameter(Mandatory = $true)][string]$Path)
  $bytes = [byte[]]::new(1024)
  $bytes[0] = 0x4D
  $bytes[1] = 0x5A
  [System.Buffer]::BlockCopy([System.BitConverter]::GetBytes([uint32]0x80), 0, $bytes, 0x3C, 4)
  [System.Buffer]::BlockCopy([System.BitConverter]::GetBytes([uint32]0x00004550), 0, $bytes, 0x80, 4)
  [System.Buffer]::BlockCopy([System.BitConverter]::GetBytes([uint16]0x8664), 0, $bytes, 0x84, 2)
  [System.Buffer]::BlockCopy([System.BitConverter]::GetBytes([uint16]0x00F0), 0, $bytes, 0x94, 2)
  [System.Buffer]::BlockCopy([System.BitConverter]::GetBytes([uint16]0x020B), 0, $bytes, 0x98, 2)
  [System.Buffer]::BlockCopy([System.BitConverter]::GetBytes([uint32]16), 0, $bytes, 0x104, 4)
  [System.IO.File]::WriteAllBytes($Path, $bytes)
}

function Add-PackagingSelfTestAuthenticodeCertificate {
  param([Parameter(Mandatory = $true)][string]$Path)

  $before = [System.IO.File]::ReadAllBytes($Path)
  if ($before.Length -lt 1024) { throw "Self-test PE is unexpectedly short." }
  $peOffset = [System.BitConverter]::ToUInt32($before, 0x3C)
  if ($peOffset -ne 0x80 -or [System.BitConverter]::ToUInt32($before, [int]$peOffset) -ne 0x00004550) {
    throw "Self-test PE has an invalid PE header."
  }
  $optionalHeaderOffset = [int]$peOffset + 24
  if ([System.BitConverter]::ToUInt16($before, $optionalHeaderOffset) -ne 0x020B) {
    throw "Self-test PE has an invalid PE32+ optional header."
  }
  $certificateOffset = [uint32]$before.Length
  $certificateLength = [uint32]16
  $after = [byte[]]::new($before.Length + $certificateLength)
  [System.Buffer]::BlockCopy($before, 0, $after, 0, $before.Length)
  $syntheticChecksum = [System.UInt32]::Parse('AABBCCDD', [System.Globalization.NumberStyles]::HexNumber, [System.Globalization.CultureInfo]::InvariantCulture)
  [System.Buffer]::BlockCopy([System.BitConverter]::GetBytes($syntheticChecksum), 0, $after, $optionalHeaderOffset + 64, 4)
  $certificateDirectoryOffset = $optionalHeaderOffset + 112 + (8 * 4)
  [System.Buffer]::BlockCopy([System.BitConverter]::GetBytes($certificateOffset), 0, $after, $certificateDirectoryOffset, 4)
  [System.Buffer]::BlockCopy([System.BitConverter]::GetBytes($certificateLength), 0, $after, $certificateDirectoryOffset + 4, 4)
  [System.Buffer]::BlockCopy([System.BitConverter]::GetBytes($certificateLength), 0, $after, [int]$certificateOffset, 4)
  [System.Buffer]::BlockCopy([System.BitConverter]::GetBytes([uint16]0x0200), 0, $after, [int]$certificateOffset + 4, 2)
  [System.Buffer]::BlockCopy([System.BitConverter]::GetBytes([uint16]0x0002), 0, $after, [int]$certificateOffset + 6, 2)
  [System.IO.File]::WriteAllBytes($Path, $after)
}

function Invoke-PackagingCommonSelfTest {
  param([Parameter(Mandatory = $true)][ValidateSet("Local", "Connector")][string]$Edition)

  $tempRoot = [System.IO.Path]::GetFullPath((Join-Path ([System.IO.Path]::GetTempPath()) "ch-pkg-st-$([guid]::NewGuid().ToString('N'))"))
  $tempParent = [System.IO.Path]::GetFullPath([System.IO.Path]::GetTempPath()).TrimEnd([System.IO.Path]::DirectorySeparatorChar)
  if (-not ([System.IO.Path]::GetDirectoryName($tempRoot)).Equals($tempParent, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "Refusing unsafe packaging self-test root: $tempRoot"
  }
  [void][System.IO.Directory]::CreateDirectory($tempRoot)
  $lock = $null
  $selfTestGeneratedInputEvidence = $null
  $callerTargetExists = Test-Path Env:\CARGO_TARGET_DIR
  $callerTargetValue = $env:CARGO_TARGET_DIR
  # The self-test owns several disposable source roots. An outer local-ci or
  # exact-commit runner is correctly bound to its own target, but that binding
  # must not cross into these fixtures. Restore it before returning.
  Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
  try {
    $acceptedCliHashFixture = 'ab' * 32
    $acceptedCliHashLine = Get-CodeHangarAcceptedSignedCliHashLine -Sha256 $acceptedCliHashFixture.ToUpperInvariant()
    if ($acceptedCliHashLine -cne "Connector signed CLI SHA256 accepted by BundleSigned (retain this exact value outside SigningDirectory): $acceptedCliHashFixture") {
      throw 'The accepted signed CLI hash line is not exact or normalized.'
    }
    $invalidAcceptedCliHashRejected = $false
    try { [void](Get-CodeHangarAcceptedSignedCliHashLine -Sha256 'not-a-sha256') } catch { $invalidAcceptedCliHashRejected = $true }
    if (-not $invalidAcceptedCliHashRejected) { throw 'The accepted signed CLI hash line allowed an invalid digest.' }

    $toolchainFunctionText = (Get-Command Get-CodeHangarReleaseToolchain -CommandType Function).ScriptBlock.ToString()
    if (-not $toolchainFunctionText.Contains("Join-Path ([System.IO.Path]::GetDirectoryName(`$cargoHome)) '.rustup'")) {
      throw 'The conventional Rustup fallback lost its dot-prefixed directory binding.'
    }
    $bundleFunctionText = (Get-Command Invoke-CodeHangarBundleSigned -CommandType Function).ScriptBlock.ToString()
    $postBundleCliAuthIndex = $bundleFunctionText.LastIndexOf(
      'Assert-CodeHangarValidAuthenticodeLeaf -Evidence $cliAfter',
      [StringComparison]::Ordinal
    )
    $exportedInstallerValidationIndex = $bundleFunctionText.LastIndexOf(
      '$installer = Assert-RawUnsignedHoldInstaller',
      [StringComparison]::Ordinal
    )
    $acceptedCliHashEmissionIndex = $bundleFunctionText.LastIndexOf(
      'Get-CodeHangarAcceptedSignedCliHashLine -Sha256 $cliAfter.Sha256',
      [StringComparison]::Ordinal
    )
    if ($postBundleCliAuthIndex -lt 0 -or
        $exportedInstallerValidationIndex -lt $postBundleCliAuthIndex -or
        $acceptedCliHashEmissionIndex -lt $exportedInstallerValidationIndex) {
      throw 'BundleSigned no longer emits the accepted post-sign CLI hash after signature and exported-installer validation.'
    }

    $initializeCustodyFunctionText = (
      Get-Command Initialize-CodeHangarReleaseBuildInputCustody -CommandType Function
    ).ScriptBlock.ToString()
    $cargoCacheOpenIndex = $initializeCustodyFunctionText.IndexOf(
      '$cargoCache = Open-CodeHangarImmutableBuildTreeCustody',
      [StringComparison]::Ordinal
    )
    $cargoCacheTransferIndex = $initializeCustodyFunctionText.IndexOf(
      '$context.CargoCache = $cargoCache',
      [StringComparison]::Ordinal
    )
    $cargoIndexOpenIndex = $initializeCustodyFunctionText.IndexOf(
      '$cargoIndex = Open-CodeHangarImmutableBuildTreeCustody',
      [StringComparison]::Ordinal
    )
    $cargoIndexTransferIndex = $initializeCustodyFunctionText.IndexOf(
      '$context.CargoIndex = $cargoIndex',
      [StringComparison]::Ordinal
    )
    $cargoSourceOpenIndex = $initializeCustodyFunctionText.IndexOf(
      '$cargoSource = Open-CodeHangarImmutableBuildTreeCustody',
      [StringComparison]::Ordinal
    )
    $cargoSourceTransferIndex = $initializeCustodyFunctionText.IndexOf(
      '$context.CargoSource = $cargoSource',
      [StringComparison]::Ordinal
    )
    if ($cargoCacheOpenIndex -lt 0 -or
        $cargoCacheTransferIndex -le $cargoCacheOpenIndex -or
        $cargoIndexOpenIndex -le $cargoCacheTransferIndex -or
        $cargoIndexTransferIndex -le $cargoIndexOpenIndex -or
        $cargoSourceOpenIndex -le $cargoIndexTransferIndex -or
        $cargoSourceTransferIndex -le $cargoSourceOpenIndex) {
      throw 'Build-input custody no longer transfers each Cargo tree to the cleanup context before opening the next tree.'
    }

    $nodeOptionsRejected = $false
    try {
      Assert-PackagingEnvironmentOverrides -Environment @{ NODE_OPTIONS = "--require untrusted.js" }
    } catch {
      if ($_.Exception.Message -like "NODE_OPTIONS must be empty*") { $nodeOptionsRejected = $true } else { throw }
    }
    if (-not $nodeOptionsRejected) { throw "NODE_OPTIONS override self-test did not fail closed." }

    $snapshotPreflightRoot = Join-Path $tempRoot 'snapshot-preflight-root'
    $snapshotPreflightScripts = Join-Path $snapshotPreflightRoot 'scripts'
    [void][System.IO.Directory]::CreateDirectory($snapshotPreflightScripts)
    $outerPreflightPath = [System.IO.Path]::GetFullPath((Join-Path (Split-Path -Parent $script:CodeHangarPackagingScriptsRoot) (Join-Path 'scripts' 'packaging-preflight.mjs')))
    $snapshotPreflightPath = Join-Path $snapshotPreflightScripts 'packaging-preflight.mjs'
    [System.IO.File]::Copy($outerPreflightPath, $snapshotPreflightPath, $true)
    $priorBuildCustody = $script:CodeHangarReleaseBuildInputCustody
    $priorRustcExists = Test-Path Env:\RUSTC
    $priorRustcValue = $env:RUSTC
    try {
      $boundMap = [System.Collections.Generic.Dictionary[string,string]]::new([System.StringComparer]::OrdinalIgnoreCase)
      $inheritedChildBinding = Get-CodeHangarVerifiedChildBuildEnvironment
      if ($null -ne $inheritedChildBinding -and $null -ne $inheritedChildBinding.BoundEnvironment) {
        foreach ($boundEntry in $inheritedChildBinding.BoundEnvironment.GetEnumerator()) {
          $boundMap[[string]$boundEntry.Key] = [string]$boundEntry.Value
        }
      } else {
        foreach ($winPair in (Get-CodeHangarMachineWindowsEnvironmentBindings).PSObject.Properties) {
          if ($winPair.Name -ceq 'SystemRoot') {
            $boundMap['SystemRoot'] = [string]$winPair.Value
            $boundMap['WINDIR'] = [string]$winPair.Value
          } else {
            $boundMap[[string]$winPair.Name] = [string]$winPair.Value
          }
        }
      }
      $boundMap['RUSTC'] = [string]$script:CodeHangarReleaseToolchain.Rustc
      $env:RUSTC = [string]$script:CodeHangarReleaseToolchain.Rustc
      $script:CodeHangarReleaseBuildInputCustody = [pscustomobject]@{
        SnapshotRepoRoot = $snapshotPreflightRoot
        Closed = $false
        BoundEnvironment = $boundMap
      }
      $outerPreflightRejected = $false
      try {
        Invoke-CheckedExternalCommand `
          -FilePath $script:CodeHangarReleaseToolchain.Node `
          -Arguments @($outerPreflightPath, '--self-test') `
          -ReadOnlyNodePreflight `
          -SuppressStandardOutput `
          -FailureLabel 'Self-test outer preflight under active snapshot custody'
      } catch {
        if ($_.Exception.Message -like '*restricted to the exact canonical packaging preflight script*') {
          $outerPreflightRejected = $true
        } else { throw }
      }
      if (-not $outerPreflightRejected) {
        throw 'Active snapshot custody allowed the mutable outer packaging preflight script.'
      }
      Invoke-CheckedExternalCommand `
        -FilePath $script:CodeHangarReleaseToolchain.Node `
        -Arguments @($snapshotPreflightPath, '--self-test') `
        -ReadOnlyNodePreflight `
        -SuppressStandardOutput `
        -FailureLabel 'Self-test snapshot preflight under active snapshot custody'
    } finally {
      $script:CodeHangarReleaseBuildInputCustody = $priorBuildCustody
      if ($priorRustcExists) { $env:RUSTC = $priorRustcValue } else { Remove-Item Env:\RUSTC -ErrorAction SilentlyContinue }
    }

    foreach ($gitOverride in @(
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_INDEX_FILE",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_NOSYSTEM",
        "GIT_CONFIG_SYSTEM",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_KEY_0",
        "GIT_CONFIG_VALUE_0",
        "GIT_CONFIG_PARAMETERS",
        "GIT_EXEC_PATH",
        "GIT_CEILING_DIRECTORIES",
        "GIT_NAMESPACE",
        "GIT_SHALLOW_FILE",
        "GIT_REPLACE_REF_BASE",
        "GIT_ATTR_NOSYSTEM",
        "GIT_SSH_COMMAND"
      )) {
      $gitOverrideRejected = $false
      try {
        Assert-PackagingEnvironmentOverrides -Environment @{ $gitOverride = "untrusted" }
      } catch {
        if ($_.Exception.Message -like "*refuses inherited $gitOverride*") {
          $gitOverrideRejected = $true
        } else { throw }
      }
      if (-not $gitOverrideRejected) { throw "$gitOverride override self-test did not fail closed." }
    }
    foreach ($safeGitEntry in @(
        @{ GIT_NO_LAZY_FETCH = '1' },
        @{ GIT_PAGER = 'cat' },
        @{ GIT_OPTIONAL_LOCKS = '0' },
        @{ GIT_NO_REPLACE_OBJECTS = '1' },
        @{ GIT_TERMINAL_PROMPT = '0' },
        @{ GIT_CONFIG_NOSYSTEM = '1' },
        @{ GIT_CONFIG_GLOBAL = $(if ($IsWindows) { 'NUL' } else { '/dev/null' }) }
      )) {
      Assert-PackagingEnvironmentOverrides -Environment $safeGitEntry
    }
    foreach ($unsafeGitEntry in @(
        @{ GIT_CONFIG_NOSYSTEM = 'true' },
        @{ GIT_CONFIG_GLOBAL = $(if ($IsWindows) { 'nul' } else { '/DEV/NULL' }) }
      )) {
      $unsafeName = [string]@($unsafeGitEntry.Keys)[0]
      $unsafeRejected = $false
      try {
        Assert-PackagingEnvironmentOverrides -Environment $unsafeGitEntry
      } catch {
        if ($_.Exception.Message -like "*refuses inherited $unsafeName*") {
          $unsafeRejected = $true
        } else { throw }
      }
      if (-not $unsafeRejected) {
        throw "$unsafeName non-canonical safe-value self-test did not fail closed."
      }
    }

    $tauriOverrideRejected = $false
    try {
      Assert-PackagingEnvironmentOverrides -Environment @{ TAURI_CONFIG = "untrusted.json" }
    } catch {
      if ($_.Exception.Message -like "TAURI_CONFIG is a build-affecting TAURI_* override*") { $tauriOverrideRejected = $true } else { throw }
    }
    if (-not $tauriOverrideRejected) { throw "TAURI_* override self-test did not fail closed." }

    $rustFlagsRejected = $false
    try {
      Assert-PackagingEnvironmentOverrides -Environment @{ RUSTFLAGS = "-C target-cpu=native" }
    } catch {
      if ($_.Exception.Message -like "RUSTFLAGS must be empty*") { $rustFlagsRejected = $true } else { throw }
    }
    if (-not $rustFlagsRejected) { throw "RUSTFLAGS override self-test did not fail closed." }

    $accounts = Join-Path $env:SystemDrive 'Users'
    foreach ($case in @(
        @{ Text = "panicked at $accounts\sample-builder\AppData\Local\Temp\x.rs"; Found = $true },
        @{ Text = "$accounts\SAMPLE-BUILDER\x.rs".Replace('\', '/').ToLowerInvariant(); Found = $true },
        @{ Text = "$accounts\SAMPLE-BUILDER\x.ts".Replace('\', '\\'); Found = $true },
        @{ Text = [System.Text.Encoding]::Latin1.GetString([System.Text.Encoding]::Unicode.GetBytes("$accounts\sample-builder\x")); Found = $true },
        @{ Text = "$env:SystemDrive\release\sample-builder\x.rs"; Found = $true },
        @{ Text = "x $accounts\SAMPLE~1\x.rs"; Found = $true },
        @{ Text = [System.Text.Encoding]::Latin1.GetString([System.Text.Encoding]::Unicode.GetBytes("$accounts\SAMPLE~1\x")); Found = $true },
        @{ Text = 'Users_sample-builder_AppData'; Found = $true },
        @{ Text = "$accounts\sample-builders\x.rs"; Found = $false },
        @{ Text = 'built by sample-builder'; Found = $false },
        @{ Text = ''; Found = $false }
      )) {
      if ((Test-CodeHangarBuilderName -Text $case.Text -Names @('sample-builder', '')) -ne $case.Found) {
        throw "The builder-name check gave the wrong answer for: $($case.Text)"
      }
    }
    $accented = "Jo$([char]0xe3)o Exemplo"
    foreach ($text in @(
        "$accounts\$accented\x",
        [System.Text.Encoding]::Latin1.GetString([System.Text.Encoding]::UTF8.GetBytes("$accounts\$accented\x")),
        [System.Text.Encoding]::Latin1.GetString([System.Text.Encoding]::Unicode.GetBytes("$accounts\$accented\x")),
        "file:///$($env:SystemDrive)/Users/$([System.Uri]::EscapeDataString($accented))/x"
      )) {
      if (-not (Test-CodeHangarBuilderName -Text $text -Names @($accented))) {
        throw "The builder-name check missed an accented name: $text"
      }
    }
    $unknownNameRejected = $false
    try { [void](Test-CodeHangarBuilderName -Text 'x' -Names @('', '')) } catch {
      if ($_.Exception.Message -match "isn't known") { $unknownNameRejected = $true } else { throw }
    }
    if (-not $unknownNameRejected) { throw 'The builder-name check passed without a name to look for.' }
    foreach ($case in @(
        @{ Text = "$accounts\somebody\x.rs"; Found = $true },
        @{ Text = [System.Text.Encoding]::Latin1.GetString([System.Text.Encoding]::Unicode.GetBytes("$accounts\somebody\x")); Found = $true },
        @{ Text = "$accounts\Public\x"; Found = $false },
        @{ Text = "$accounts\"; Found = $false },
        @{ Text = "$accounts\<you>\x"; Found = $false }
      )) {
      if ((Test-CodeHangarAccountFolder -Text $case.Text) -ne $case.Found) {
        throw "The account-folder check gave the wrong answer for: $($case.Text)"
      }
    }
    $builderNameFixture = Join-Path $tempRoot 'builder-name.bin'
    $builderName = [System.Environment]::UserName
    [System.IO.File]::WriteAllText($builderNameFixture, "x $env:SystemDrive\work\$builderName\x")
    # With the variables that name the account, and without them.
    $accountVariables = @{ USERNAME = $env:USERNAME; USERPROFILE = $env:USERPROFILE; COMPUTERNAME = $env:COMPUTERNAME }
    try {
      foreach ($withoutVariables in @($false, $true)) {
        if ($withoutVariables) {
          foreach ($variable in $accountVariables.Keys) { Remove-Item -LiteralPath "Env:$variable" -ErrorAction SilentlyContinue }
        }
        foreach ($refused in @(
            { Assert-CodeHangarNoBuilderName -Paths @($builderNameFixture) -Label 'The self-test program' },
            { Assert-CodeHangarNeutralReleaseTemp -TempPath (Join-Path (Join-Path $accounts $builderName) 'Temp') }
          )) {
          $builderNameRejected = $false
          try { & $refused } catch {
            if ($_.Exception.Message -match 'account name') { $builderNameRejected = $true } else { throw }
          }
          if (-not $builderNameRejected) { throw 'The builder-name check did not fail closed.' }
        }
      }
    } finally {
      foreach ($variable in $accountVariables.Keys) {
        if ($null -ne $accountVariables[$variable]) { Set-Item -LiteralPath "Env:$variable" -Value $accountVariables[$variable] }
      }
    }
    Assert-CodeHangarNeutralReleaseTemp -TempPath "$env:SystemDrive\release\"
    $prepareFunctionText = (Get-Command Invoke-CodeHangarPrepareSigning -CommandType Function).ScriptBlock.ToString()
    if ($prepareFunctionText.IndexOf('Assert-CodeHangarNoBuilderName', [StringComparison]::Ordinal) -lt 0 -or
        $prepareFunctionText.IndexOf('Assert-CodeHangarNoBuilderName', [StringComparison]::Ordinal) -gt
        $prepareFunctionText.IndexOf('Write-CodeHangarSigningReceipt', [StringComparison]::Ordinal) -or
        -not (Get-Command Invoke-CodeHangarReleasePackaging -CommandType Function).ScriptBlock.ToString().Contains('Assert-CodeHangarNeutralReleaseTemp')) {
      throw 'The release no longer checks its programs for the builder name before the signing receipt.'
    }

    $encryptionFixture = Join-Path $tempRoot 'processor-encryption.bin'
    [System.IO.File]::WriteAllText($encryptionFixture, "x`0AES for Intel AES-NI, CRYPTOGAMS`0x")
    Assert-CodeHangarProcessorEncryption -Paths @($encryptionFixture) -Label 'The self-test program'
    [System.IO.File]::WriteAllText($encryptionFixture, "x`0AES in plain C`0x")
    $slowEncryptionRejected = $false
    try { Assert-CodeHangarProcessorEncryption -Paths @($encryptionFixture) -Label 'The self-test program' } catch {
      if ($_.Exception.Message -match "without the processor's AES instructions") { $slowEncryptionRejected = $true } else { throw }
    }
    if (-not $slowEncryptionRejected) { throw 'The release accepted a program without the processor AES code.' }
    $encryptionCheckIndex = $prepareFunctionText.IndexOf('Assert-CodeHangarProcessorEncryption', [StringComparison]::Ordinal)
    if ($encryptionCheckIndex -lt 0 -or
        $encryptionCheckIndex -gt $prepareFunctionText.IndexOf('Write-CodeHangarSigningReceipt', [StringComparison]::Ordinal)) {
      throw 'The release no longer checks its programs for the processor AES code before the signing receipt.'
    }
    $missingAssemblerRejected = $false
    try {
      [void](Resolve-CodeHangarNasm -PerlPath (Join-Path $tempRoot 'no-assembler\perl\bin\perl.exe') -RepoRoot $tempRoot)
    } catch {
      if ($_.Exception.Message -match '^The NASM assembler') { $missingAssemblerRejected = $true } else { throw }
    }
    if (-not $missingAssemblerRejected) { throw 'A Perl without the NASM assembler beside it was accepted.' }

    $cargoProfileRejected = $false
    try {
      Assert-PackagingEnvironmentOverrides -Environment @{ CARGO_PROFILE_RELEASE_LTO = "off" }
    } catch {
      if ($_.Exception.Message -like "CARGO_PROFILE_RELEASE_LTO is a build-affecting Cargo override*") { $cargoProfileRejected = $true } else { throw }
    }
    if (-not $cargoProfileRejected) { throw "Cargo profile override self-test did not fail closed." }

    $actualToolchainCustody = Open-CodeHangarReleaseToolchainCustody -RepoRoot $tempRoot
    try {
      $lockedToolchain = Get-CodeHangarReleaseToolchain -RepoRoot $tempRoot
      [void](Assert-CodeHangarReleaseToolchainCustodyState `
        -Custody $actualToolchainCustody `
        -Toolchain $lockedToolchain `
        -Label 'The self-test release toolchain')
      [void](Assert-CodeHangarReleaseToolchainCustodyState `
        -Custody $actualToolchainCustody `
        -Toolchain $lockedToolchain `
        -Label 'The self-test release toolchain after execution')
    } finally {
      Close-CodeHangarReleaseToolchainCustody -Custody $actualToolchainCustody
    }

    $syntheticJevReceiptHash = ('51' * 32)
    Assert-CodeHangarJevLiveReceiptParameterGate `
      -Edition Connector `
      -PrepareSigning `
      -JevLiveReceiptPath 'synthetic-receipt.json' `
      -ExpectedJevLiveReceiptSha256 $syntheticJevReceiptHash
    Assert-CodeHangarJevLiveReceiptParameterGate -Edition Local -PrepareSigning
    Assert-CodeHangarJevLiveReceiptParameterGate -Edition Connector -PreflightOnly
    Assert-CodeHangarJevLiveReceiptParameterGate -Edition Connector -BundleSigned
    Assert-CodeHangarJevLiveReceiptParameterGate -Edition Connector -SelfTest
    foreach ($gateCase in @(
        @{ Edition = 'Connector'; Mode = 'PrepareSigning'; Path = ''; Hash = ''; Pattern = '*requires -JevLiveReceiptPath*'; Label = 'Connector PrepareSigning missing JEV receipt and hash' },
        @{ Edition = 'Connector'; Mode = 'PrepareSigning'; Path = 'synthetic-receipt.json'; Hash = ''; Pattern = '*requires -JevLiveReceiptPath*'; Label = 'Connector PrepareSigning missing expected JEV hash' },
        @{ Edition = 'Connector'; Mode = 'PrepareSigning'; Path = 'synthetic-receipt.json'; Hash = 'invalid'; Pattern = '*must be exactly 64 hexadecimal*'; Label = 'Connector PrepareSigning malformed expected JEV hash' },
        @{ Edition = 'Local'; Mode = 'PrepareSigning'; Path = 'synthetic-receipt.json'; Hash = $syntheticJevReceiptHash; Pattern = '*Local -PrepareSigning does not accept*'; Label = 'Local PrepareSigning JEV receipt' },
        @{ Edition = 'Connector'; Mode = 'PreflightOnly'; Path = 'synthetic-receipt.json'; Hash = $syntheticJevReceiptHash; Pattern = '*PreflightOnly does not accept*'; Label = 'Preflight JEV receipt' },
        @{ Edition = 'Connector'; Mode = 'BundleSigned'; Path = 'synthetic-receipt.json'; Hash = $syntheticJevReceiptHash; Pattern = '*BundleSigned does not accept*'; Label = 'Bundle JEV receipt' },
        @{ Edition = 'Connector'; Mode = 'SelfTest'; Path = 'synthetic-receipt.json'; Hash = $syntheticJevReceiptHash; Pattern = '*SelfTest does not accept*'; Label = 'SelfTest JEV receipt' }
      )) {
      $gateRejected = $false
      try {
        $gateArguments = @{
          Edition = $gateCase.Edition
          JevLiveReceiptPath = $gateCase.Path
          ExpectedJevLiveReceiptSha256 = $gateCase.Hash
        }
        $gateArguments[$gateCase.Mode] = $true
        Assert-CodeHangarJevLiveReceiptParameterGate @gateArguments
      } catch {
        if ($_.Exception.Message -like $gateCase.Pattern) { $gateRejected = $true } else { throw }
      }
      if (-not $gateRejected) { throw "$($gateCase.Label) parameter-gating self-test did not fail closed." }
    }

    $externalJevAnchorPath = Join-Path $tempRoot 'external-jev-receipt-anchor.json'
    [System.IO.File]::WriteAllText($externalJevAnchorPath, '{"synthetic":true}', [System.Text.UTF8Encoding]::new($false))
    $externalJevAnchorSha256 = (Get-FileHash -LiteralPath $externalJevAnchorPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $externalJevAnchorLock = Open-ReleaseArtifactReadLock `
      -Path $externalJevAnchorPath `
      -Label 'The synthetic externally anchored JEV live receipt'
    try {
      $observedJevAnchorSha256 = Assert-CodeHangarExpectedJevLiveReceiptHash `
        -ReceiptStream $externalJevAnchorLock `
        -ExpectedSha256 $externalJevAnchorSha256
      if ($observedJevAnchorSha256 -cne $externalJevAnchorSha256) {
        throw 'The expected JEV live receipt hash self-test returned a different digest.'
      }
      $wrongJevAnchorRejected = $false
      try {
        [void](Assert-CodeHangarExpectedJevLiveReceiptHash `
            -ReceiptStream $externalJevAnchorLock `
            -ExpectedSha256 ('ff' * 32))
      } catch {
        if ($_.Exception.Message -like '*does not match -ExpectedJevLiveReceiptSha256*') {
          $wrongJevAnchorRejected = $true
        } else { throw }
      }
      if (-not $wrongJevAnchorRejected) {
        throw 'The externally anchored JEV live receipt accepted the wrong expected SHA-256.'
      }
    } finally {
      $externalJevAnchorLock.Dispose()
    }

    $syntheticPwsh = Resolve-CodeHangarReleaseExecutable -Name 'pwsh' -RepoRoot $tempRoot -RequireAuthenticode
    $boundEnvironmentRoot = Join-Path $tempRoot 'bound-environment'
    $boundToolDirectory = Join-Path $boundEnvironmentRoot 'ambient-tool-bin'
    $boundRustSysroot = Join-Path $boundEnvironmentRoot 'rust-sysroot'
    $boundVcBin = Join-Path $boundEnvironmentRoot 'vc-bin'
    $boundSdkBin = Join-Path $boundEnvironmentRoot 'sdk-bin'
    $boundVcInclude = Join-Path $boundEnvironmentRoot 'vc-include'
    $boundSdkInclude = Join-Path $boundEnvironmentRoot 'sdk-include'
    $boundVcLib = Join-Path $boundEnvironmentRoot 'vc-lib'
    $boundSdkLib = Join-Path $boundEnvironmentRoot 'sdk-lib'
    $boundRunRoot = Join-Path $boundEnvironmentRoot 'run'
    $boundCargoHome = Join-Path $boundRunRoot 'cargo-home'
    $boundTarget = Join-Path $boundRunRoot 'target'
    foreach ($directory in @(
        $boundToolDirectory,
        (Join-Path $boundRustSysroot 'bin'),
        $boundVcBin,
        $boundSdkBin,
        $boundVcInclude,
        $boundSdkInclude,
        $boundVcLib,
        $boundSdkLib,
        (Join-Path $boundEnvironmentRoot 'rustup-home'),
        (Join-Path $boundEnvironmentRoot 'vs-root\VC'),
        (Join-Path $boundEnvironmentRoot 'vc-tools'),
        (Join-Path $boundEnvironmentRoot 'sdk-root'),
        (Join-Path $boundRunRoot 'local-app-data'),
        $boundCargoHome,
        $boundTarget
      )) {
      [void][System.IO.Directory]::CreateDirectory($directory)
    }
    # A shadow executable in a later tool directory proves that the exact
    # custody-bound PowerShell runtime wins PATH resolution deterministically.
    [System.IO.File]::WriteAllText(
      (Join-Path $boundToolDirectory 'pwsh.exe'),
      'untrusted shadow executable',
      [System.Text.UTF8Encoding]::new($false)
    )
    $boundToolchainFixture = [pscustomobject]@{
      Cargo = Join-Path $boundToolDirectory 'cargo.exe'
      Node = Join-Path $boundToolDirectory 'node.exe'
      Git = Join-Path $boundToolDirectory 'git.exe'
      Perl = Resolve-CodeHangarReleaseExecutable -Name 'perl' -RepoRoot $tempRoot
      Nasm = Resolve-CodeHangarNasm -PerlPath (Resolve-CodeHangarReleaseExecutable -Name 'perl' -RepoRoot $tempRoot) -RepoRoot $tempRoot
      RustupHome = Join-Path $boundEnvironmentRoot 'rustup-home'
    }
    $boundRustFixture = [pscustomobject]@{
      Sysroot = $boundRustSysroot
      ToolchainName = 'self-test-toolchain'
      Rustc = Join-Path $boundRustSysroot 'bin\rustc.exe'
    }
    $boundNativeFixture = [pscustomobject]@{
      VcBin = $boundVcBin
      SdkBin = $boundSdkBin
      VcInclude = $boundVcInclude
      SdkIncludeRoots = @($boundSdkInclude)
      VcLib = $boundVcLib
      SdkLibRoots = @($boundSdkLib)
      VsRoot = Join-Path $boundEnvironmentRoot 'vs-root'
      VcToolsRoot = Join-Path $boundEnvironmentRoot 'vc-tools'
      SdkRoot = Join-Path $boundEnvironmentRoot 'sdk-root'
      SdkVersion = '10.0.selftest'
      Tools = [pscustomobject]@{
        Compiler = Join-Path $boundVcBin 'cl.exe'
        Librarian = Join-Path $boundVcBin 'lib.exe'
        Linker = Join-Path $boundVcBin 'link.exe'
        ResourceCompiler = Join-Path $boundSdkBin 'rc.exe'
      }
    }
    $boundEnvironmentFixture = New-CodeHangarBoundBuildEnvironment `
      -Toolchain $boundToolchainFixture `
      -ToolchainCustody ([pscustomobject]@{ Pwsh = $syntheticPwsh }) `
      -RustSelection $boundRustFixture `
      -NativeSelection $boundNativeFixture `
      -IsolatedCargoHome $boundCargoHome `
      -IsolatedTargetDirectory $boundTarget `
      -IsolatedRunRoot $boundRunRoot `
      -NpmUserConfig (Join-Path $boundRunRoot 'npm-user.ini') `
      -NpmGlobalConfig (Join-Path $boundRunRoot 'npm-global.ini')
    $boundPwshDirectory = [System.IO.Path]::GetDirectoryName([System.IO.Path]::GetFullPath($syntheticPwsh))
    $boundPathEntries = @([string]$boundEnvironmentFixture['PATH'] -split [System.IO.Path]::PathSeparator)
    if ($boundPathEntries.Count -le 0 -or
        -not $boundPathEntries[0].Equals($boundPwshDirectory, [System.StringComparison]::OrdinalIgnoreCase) -or
        @($boundPathEntries | Where-Object {
            $_.Equals($boundPwshDirectory, [System.StringComparison]::OrdinalIgnoreCase)
          }).Count -ne 1) {
      throw 'The bound build PATH did not place the exact PowerShell custody directory first and exactly once.'
    }
    if (-not $boundPathEntries[-1].Equals(
          [System.IO.Path]::GetDirectoryName($boundToolchainFixture.Nasm), [System.StringComparison]::OrdinalIgnoreCase
        ) -or [string]$boundEnvironmentFixture['OPENSSL_RUST_USE_NASM'] -cne '1') {
      throw 'The bound build environment no longer requires the NASM assembler, with its folder last on PATH.'
    }
    $priorBoundPath = $env:PATH
    try {
      $env:PATH = [string]$boundEnvironmentFixture['PATH']
      $resolvedBoundPwsh = Resolve-CodeHangarReleaseExecutable `
        -Name 'pwsh' `
        -RepoRoot $tempRoot `
        -RequireAuthenticode
    } finally {
      $env:PATH = $priorBoundPath
    }
    if (-not ([System.IO.Path]::GetFullPath($resolvedBoundPwsh)).Equals(
        [System.IO.Path]::GetFullPath($syntheticPwsh),
        [System.StringComparison]::OrdinalIgnoreCase
      ) -or
        (Get-FileHash -LiteralPath $resolvedBoundPwsh -Algorithm SHA256).Hash -cne
        (Get-FileHash -LiteralPath $syntheticPwsh -Algorithm SHA256).Hash) {
      throw 'The bound build PATH did not resolve the exact custody-bound PowerShell executable and hash.'
    }
    $expectedWindowsEnvironment = Get-CodeHangarMachineWindowsEnvironmentBindings
    $expectedChildSystemRoot = [string]$expectedWindowsEnvironment.SystemRoot
    $expectedChildSystemDrive = [string]$expectedWindowsEnvironment.SystemDrive
    $expectedChildProgramData = [string]$expectedWindowsEnvironment.ProgramData
    $priorSyntheticSystemRoot = [System.Environment]::GetEnvironmentVariable('SystemRoot', 'Process')
    $priorSyntheticWindir = [System.Environment]::GetEnvironmentVariable('WINDIR', 'Process')
    $priorSyntheticSystemDrive = [System.Environment]::GetEnvironmentVariable('SystemDrive', 'Process')
    $priorSyntheticProgramData = [System.Environment]::GetEnvironmentVariable('ProgramData', 'Process')
    try {
      [System.Environment]::SetEnvironmentVariable('SystemRoot', 'Z:\poisoned-windows', 'Process')
      [System.Environment]::SetEnvironmentVariable('WINDIR', 'Z:\poisoned-windows', 'Process')
      [System.Environment]::SetEnvironmentVariable('SystemDrive', 'Z:', 'Process')
      [System.Environment]::SetEnvironmentVariable('ProgramData', 'Z:\poisoned-program-data', 'Process')
      $sanitizedEnvironment = Get-CodeHangarSanitizedChildEnvironment `
        -TrustedPathDirectories @([System.IO.Path]::GetDirectoryName($syntheticPwsh))
    } finally {
      [System.Environment]::SetEnvironmentVariable('SystemRoot', $priorSyntheticSystemRoot, 'Process')
      [System.Environment]::SetEnvironmentVariable('WINDIR', $priorSyntheticWindir, 'Process')
      [System.Environment]::SetEnvironmentVariable('SystemDrive', $priorSyntheticSystemDrive, 'Process')
      [System.Environment]::SetEnvironmentVariable('ProgramData', $priorSyntheticProgramData, 'Process')
    }
    if ([string]$sanitizedEnvironment['SystemDrive'] -cne $expectedChildSystemDrive -or
        [string]$sanitizedEnvironment['ProgramData'] -cne $expectedChildProgramData -or
        [string]$sanitizedEnvironment['SystemRoot'] -cne $expectedChildSystemRoot -or
        [string]$sanitizedEnvironment['WINDIR'] -cne $expectedChildSystemRoot -or
        $sanitizedEnvironment.ContainsKey('USERPROFILE') -or
        $sanitizedEnvironment.ContainsKey('HOME') -or
        $sanitizedEnvironment.ContainsKey('APPDATA')) {
      throw 'The sanitized child environment trusted ambient Windows discovery variables instead of validated roots.'
    }
    $priorSyntheticCustody = $script:CodeHangarReleaseBuildInputCustody
    $custodyOverrideFailure = $null
    try {
      $invalidBoundEnvironment = [System.Collections.Generic.Dictionary[string,string]]::new(
        [System.StringComparer]::OrdinalIgnoreCase
      )
      $invalidBoundEnvironment['SystemRoot'] = $expectedChildSystemRoot
      $invalidBoundEnvironment['WINDIR'] = $expectedChildSystemRoot
      $invalidBoundEnvironment['SystemDrive'] = $expectedChildSystemDrive
      $invalidBoundEnvironment['programdata'] = 'Z:\poisoned-custody-program-data'
      $script:CodeHangarReleaseBuildInputCustody = [pscustomobject]@{
        BoundEnvironment = $invalidBoundEnvironment
      }
      try {
        [void](Get-CodeHangarSanitizedChildEnvironment `
            -TrustedPathDirectories @([System.IO.Path]::GetDirectoryName($syntheticPwsh)))
      } catch {
        $custodyOverrideFailure = $_.Exception.Message
      }
    } finally {
      $script:CodeHangarReleaseBuildInputCustody = $priorSyntheticCustody
    }
    if ($custodyOverrideFailure -cne
        'The custody-bound programdata differs from the validated machine Windows discovery binding.') {
      throw 'The sanitized child environment accepted a custody override of a validated Windows discovery binding.'
    }
    foreach ($requiredGitDefault in ([ordered]@{
        GIT_NO_LAZY_FETCH = '1'
        GIT_NO_REPLACE_OBJECTS = '1'
        GIT_OPTIONAL_LOCKS = '0'
        GIT_PAGER = 'cat'
        GIT_TERMINAL_PROMPT = '0'
        GIT_CONFIG_NOSYSTEM = '1'
        GIT_CONFIG_GLOBAL = $(if ($IsWindows) { 'NUL' } else { '/dev/null' })
      }).GetEnumerator()) {
      if (-not $sanitizedEnvironment.ContainsKey([string]$requiredGitDefault.Key) -or
          [string]$sanitizedEnvironment[[string]$requiredGitDefault.Key] -cne [string]$requiredGitDefault.Value) {
        throw "The sanitized child environment omitted $([string]$requiredGitDefault.Key)."
      }
    }
    $priorSyntheticSecret = [System.Environment]::GetEnvironmentVariable('CODEHANGAR_PACKAGING_SELFTEST_SECRET', 'Process')
    try {
      [System.Environment]::SetEnvironmentVariable('SystemRoot', 'Z:\poisoned-windows', 'Process')
      [System.Environment]::SetEnvironmentVariable('WINDIR', 'Z:\poisoned-windows', 'Process')
      [System.Environment]::SetEnvironmentVariable('SystemDrive', 'Z:', 'Process')
      [System.Environment]::SetEnvironmentVariable('ProgramData', 'Z:\poisoned-program-data', 'Process')
      [System.Environment]::SetEnvironmentVariable('CODEHANGAR_PACKAGING_SELFTEST_SECRET', 'must-not-reach-child', 'Process')
      $sanitizedChild = Invoke-CodeHangarBoundedChildProcess `
        -Executable $syntheticPwsh `
        -Arguments @(
          '-NoLogo', '-NoProfile', '-NonInteractive', '-Command',
          '$forbidden=@(''CODEHANGAR_PACKAGING_SELFTEST_SECRET'',''USERPROFILE'',''HOME'',''APPDATA'');$leaked=@($forbidden|Where-Object{-not [string]::IsNullOrEmpty([Environment]::GetEnvironmentVariable($_,''Process''))}).Count -ne 0;if($leaked){[Console]::Out.Write(''leaked'')}else{$values=@(''SystemRoot'',''WINDIR'',''SystemDrive'',''ProgramData'')|ForEach-Object{[Environment]::GetEnvironmentVariable($_,''Process'')};[Console]::Out.Write(($values-join ''|''))}'
        ) `
        -WorkingDirectory $tempRoot `
        -TimeoutMilliseconds 30000 `
        -MaximumStdoutBytes 1024 `
        -MaximumStderrBytes 1024 `
        -Label 'Synthetic packaging child'
      $sanitizedText = [System.Text.UTF8Encoding]::new($false, $true).GetString($sanitizedChild.StdoutBytes)
      if ($sanitizedText -cne "$expectedChildSystemRoot|$expectedChildSystemRoot|$expectedChildSystemDrive|$expectedChildProgramData") {
        throw 'The synthetic packaging child inherited a refused value or lost a validated Windows discovery binding.'
      }
    } finally {
      [System.Environment]::SetEnvironmentVariable('SystemRoot', $priorSyntheticSystemRoot, 'Process')
      [System.Environment]::SetEnvironmentVariable('WINDIR', $priorSyntheticWindir, 'Process')
      [System.Environment]::SetEnvironmentVariable('SystemDrive', $priorSyntheticSystemDrive, 'Process')
      [System.Environment]::SetEnvironmentVariable('ProgramData', $priorSyntheticProgramData, 'Process')
      [System.Environment]::SetEnvironmentVariable('CODEHANGAR_PACKAGING_SELFTEST_SECRET', $priorSyntheticSecret, 'Process')
    }
    $boundedOutputRejected = $false
    try {
      [void](Invoke-CodeHangarBoundedChildProcess `
        -Executable $syntheticPwsh `
        -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-Command', "[Console]::Out.Write('x' * 2048)") `
        -WorkingDirectory $tempRoot `
        -TimeoutMilliseconds 30000 `
        -MaximumStdoutBytes 1024 `
        -MaximumStderrBytes 1024 `
        -Label 'Synthetic bounded-output packaging child')
    } catch {
      if ($_.Exception.Message -like '*bounded output*') { $boundedOutputRejected = $true } else { throw }
    }
    if (-not $boundedOutputRejected) { throw 'The packaging child output bound self-test did not fail closed.' }

    $sourceCargoHomeRejected = $false
    try {
      [void](Invoke-CodeHangarBoundedChildProcess `
        -Executable $syntheticPwsh `
        -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-Command', '1') `
        -WorkingDirectory $tempRoot `
        -TimeoutMilliseconds 5000 `
        -MaximumStdoutBytes 1024 `
        -MaximumStderrBytes 1024 `
        -ReadOnlySourceCargoHome `
        -Label 'Synthetic non-verifier ReadOnlySourceCargoHome child')
    } catch {
      if ($_.Exception.Message -like '*restricted to the exact tracked JEV live evidence verifier*') { $sourceCargoHomeRejected = $true } else { throw }
    }
    if (-not $sourceCargoHomeRejected) {
      throw 'Invoke-CodeHangarBoundedChildProcess -ReadOnlySourceCargoHome accepted a non-JEV-verifier command.'
    }

    $syntheticVerifyRunner = [IO.Path]::GetFullPath((Join-Path (Split-Path -Parent $script:CodeHangarPackagingScriptsRoot) (Join-Path 'scripts' 'run-jev-live-smoke.ps1')))
    $syntheticReceiptPath = Join-Path $tempRoot 'synthetic-jev-receipt.json'
    $nonPwshExe = Join-Path ([System.Environment]::GetFolderPath([System.Environment+SpecialFolder]::System)) 'cmd.exe'
    $sourceCargoHomeNonPwshRejected = $false
    try {
      [void](Invoke-CodeHangarBoundedChildProcess `
        -Executable $nonPwshExe `
        -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $syntheticVerifyRunner, '-Verify', '-ReceiptPath', $syntheticReceiptPath, '-RequireCurrentSource') `
        -WorkingDirectory $tempRoot `
        -TimeoutMilliseconds 5000 `
        -MaximumStdoutBytes 1024 `
        -MaximumStderrBytes 1024 `
        -ReadOnlySourceCargoHome `
        -Label 'Synthetic non-pwsh ReadOnlySourceCargoHome child')
    } catch {
      if ($_.Exception.Message -like '*restricted to the exact tracked JEV live evidence verifier*') { $sourceCargoHomeNonPwshRejected = $true } else { throw }
    }
    if (-not $sourceCargoHomeNonPwshRejected) {
      throw 'Invoke-CodeHangarBoundedChildProcess -ReadOnlySourceCargoHome accepted a non-pwsh executable.'
    }

    $sourceCargoHomeMissingRequireCurrentSourceRejected = $false
    try {
      [void](Invoke-CodeHangarBoundedChildProcess `
        -Executable $syntheticPwsh `
        -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-File', $syntheticVerifyRunner, '-Verify', '-ReceiptPath', $syntheticReceiptPath) `
        -WorkingDirectory $tempRoot `
        -TimeoutMilliseconds 5000 `
        -MaximumStdoutBytes 1024 `
        -MaximumStderrBytes 1024 `
        -ReadOnlySourceCargoHome `
        -Label 'Synthetic ReadOnlySourceCargoHome child without RequireCurrentSource')
    } catch {
      if ($_.Exception.Message -like '*restricted to the exact tracked JEV live evidence verifier*') { $sourceCargoHomeMissingRequireCurrentSourceRejected = $true } else { throw }
    }
    if (-not $sourceCargoHomeMissingRequireCurrentSourceRejected) {
      throw 'Invoke-CodeHangarBoundedChildProcess -ReadOnlySourceCargoHome accepted verifier arguments missing -RequireCurrentSource.'
    }

    $sourceCargoHomeSmuggledCommandRejected = $false
    try {
      [void](Invoke-CodeHangarBoundedChildProcess `
        -Executable $syntheticPwsh `
        -Arguments @('-NoLogo', '-Command', '1', '-File', $syntheticVerifyRunner, '-Verify', '-ReceiptPath', $syntheticReceiptPath, '-RequireCurrentSource') `
        -WorkingDirectory $tempRoot `
        -TimeoutMilliseconds 5000 `
        -MaximumStdoutBytes 1024 `
        -MaximumStderrBytes 1024 `
        -ReadOnlySourceCargoHome `
        -Label 'Synthetic ReadOnlySourceCargoHome child with smuggled -Command')
    } catch {
      if ($_.Exception.Message -like '*restricted to the exact tracked JEV live evidence verifier*') { $sourceCargoHomeSmuggledCommandRejected = $true } else { throw }
    }
    if (-not $sourceCargoHomeSmuggledCommandRejected) {
      throw 'Invoke-CodeHangarBoundedChildProcess -ReadOnlySourceCargoHome accepted smuggled -Command arguments.'
    }

    $stderrFirstRejected = $false
    $stderrFirstClock = [System.Diagnostics.Stopwatch]::StartNew()
    try {
      [void](Invoke-CodeHangarBoundedChildProcess `
        -Executable $syntheticPwsh `
        -Arguments @(
          '-NoLogo', '-NoProfile', '-NonInteractive', '-Command',
          "[Console]::Error.Write('e' * 131072);[Console]::Out.Write('unexpected')"
        ) `
        -WorkingDirectory $tempRoot `
        -TimeoutMilliseconds 5000 `
        -MaximumStdoutBytes 1024 `
        -MaximumStderrBytes 1024 `
        -Label 'Synthetic release-verifier stderr-first child')
    } catch {
      if ($_.Exception.Message -like '*bounded output*') { $stderrFirstRejected = $true } else { throw }
    } finally {
      $stderrFirstClock.Stop()
    }
    if (-not $stderrFirstRejected -or $stderrFirstClock.ElapsedMilliseconds -gt 10000) {
      throw 'The release-verifier stderr-first overflow self-test did not drain both pipes concurrently within its total deadline.'
    }

    $retainedPipeTimeoutRejected = $false
    $retainedPipeClock = [System.Diagnostics.Stopwatch]::StartNew()
    $retainedChildPidPath = Join-Path $tempRoot 'retained-verifier-child.pid'
    $retainedChildScript = "[IO.File]::WriteAllText('$($retainedChildPidPath.Replace("'", "''"))',[Diagnostics.Process]::GetCurrentProcess().Id.ToString());Start-Sleep -Seconds 30"
    $retainedChildEncoded = [Convert]::ToBase64String([System.Text.Encoding]::Unicode.GetBytes($retainedChildScript))
    try {
      [void](Invoke-CodeHangarBoundedChildProcess `
        -Executable $syntheticPwsh `
        -Arguments @(
          '-NoLogo', '-NoProfile', '-NonInteractive', '-Command',
          "`$start=[Diagnostics.ProcessStartInfo]::new([Environment]::ProcessPath);`$start.UseShellExecute=`$false;[void]`$start.ArgumentList.Add('-NoLogo');[void]`$start.ArgumentList.Add('-NoProfile');[void]`$start.ArgumentList.Add('-NonInteractive');[void]`$start.ArgumentList.Add('-EncodedCommand');[void]`$start.ArgumentList.Add('$retainedChildEncoded');[void][Diagnostics.Process]::Start(`$start);[Console]::Out.Write('parent-finished')"
        ) `
        -WorkingDirectory $tempRoot `
        -TimeoutMilliseconds 6000 `
        -MaximumStdoutBytes 1024 `
        -MaximumStderrBytes 1024 `
        -Label 'Synthetic retained-pipe packaging child')
    } catch {
      if ($_.Exception.Message -like '*bounded timeout*') { $retainedPipeTimeoutRejected = $true } else { throw }
    } finally {
      $retainedPipeClock.Stop()
    }
    if (-not $retainedPipeTimeoutRejected -or $retainedPipeClock.ElapsedMilliseconds -gt 15000) {
      throw 'The packaging child retained-pipe timeout self-test did not remain bounded.'
    }
    if (-not (Test-Path -LiteralPath $retainedChildPidPath -PathType Leaf)) {
      throw 'The release-verifier process-tree self-test child did not start.'
    }
    $retainedChildPid = [int]([System.IO.File]::ReadAllText($retainedChildPidPath))
    $treeKillClock = [System.Diagnostics.Stopwatch]::StartNew()
    while ($treeKillClock.ElapsedMilliseconds -lt 3000 -and $null -ne (Get-Process -Id $retainedChildPid -ErrorAction SilentlyContinue)) {
      Start-Sleep -Milliseconds 50
    }
    $treeKillClock.Stop()
    if ($null -ne (Get-Process -Id $retainedChildPid -ErrorAction SilentlyContinue)) {
      throw 'The release-verifier timeout did not kill the retained descendant process tree.'
    }

    foreach ($checkedCapCase in @(
        [pscustomobject]@{
          Label = 'stdout'
          Script = "[Console]::Out.Write('o' * 131072)"
        },
        [pscustomobject]@{
          Label = 'stderr'
          Script = "[Console]::Error.Write('e' * 131072)"
        }
      )) {
      $checkedCapRejected = $false
      try {
        Invoke-CheckedExternalCommand `
          -FilePath $syntheticPwsh `
          -Arguments @('-NoLogo', '-NoProfile', '-NonInteractive', '-Command', [string]$checkedCapCase.Script) `
          -FailureLabel "Synthetic checked-command $($checkedCapCase.Label) cap" `
          -TimeoutMilliseconds 5000 `
          -MaximumStdoutBytes 1024 `
          -MaximumStderrBytes 1024
      } catch {
        if ($_.Exception.Message -like '*bounded stdout/stderr allowance*') {
          $checkedCapRejected = $true
        } else { throw }
      }
      if (-not $checkedCapRejected) {
        throw "The checked-command $($checkedCapCase.Label) cap self-test did not fail closed."
      }
    }

    $checkedRetainedChildPidPath = Join-Path $tempRoot 'checked-retained-child.pid'
    $checkedRetainedScript = "[IO.File]::WriteAllText('$($checkedRetainedChildPidPath.Replace("'", "''"))',[Diagnostics.Process]::GetCurrentProcess().Id.ToString());Start-Sleep -Seconds 30"
    $checkedRetainedEncoded = [Convert]::ToBase64String([System.Text.Encoding]::Unicode.GetBytes($checkedRetainedScript))
    $checkedRetainedRejected = $false
    $checkedRetainedClock = [System.Diagnostics.Stopwatch]::StartNew()
    try {
      Invoke-CheckedExternalCommand `
        -FilePath $syntheticPwsh `
        -Arguments @(
          '-NoLogo', '-NoProfile', '-NonInteractive', '-Command',
          "`$start=[Diagnostics.ProcessStartInfo]::new([Environment]::ProcessPath);`$start.UseShellExecute=`$false;[void]`$start.ArgumentList.Add('-NoLogo');[void]`$start.ArgumentList.Add('-NoProfile');[void]`$start.ArgumentList.Add('-NonInteractive');[void]`$start.ArgumentList.Add('-EncodedCommand');[void]`$start.ArgumentList.Add('$checkedRetainedEncoded');[void][Diagnostics.Process]::Start(`$start);[Console]::Out.Write('parent-finished')"
        ) `
        -FailureLabel 'Synthetic checked-command retained-pipe child' `
        -TimeoutMilliseconds 1000 `
        -MaximumStdoutBytes 1024 `
        -MaximumStderrBytes 1024 `
        -SuppressStandardOutput
    } catch {
      if ($_.Exception.Message -like '*single*process-and-drain deadline*') {
        $checkedRetainedRejected = $true
      } else { throw }
    } finally {
      $checkedRetainedClock.Stop()
    }
    if (-not $checkedRetainedRejected -or $checkedRetainedClock.ElapsedMilliseconds -gt 12000) {
      throw 'The checked-command retained-pipe descendant did not fail inside its bounded deadline.'
    }
    if (-not (Test-Path -LiteralPath $checkedRetainedChildPidPath -PathType Leaf)) {
      throw 'The checked-command process-tree self-test child did not start.'
    }
    $checkedRetainedChildPid = [int]([System.IO.File]::ReadAllText($checkedRetainedChildPidPath))
    $checkedTreeKillClock = [System.Diagnostics.Stopwatch]::StartNew()
    while ($checkedTreeKillClock.ElapsedMilliseconds -lt 3000 -and
           $null -ne (Get-Process -Id $checkedRetainedChildPid -ErrorAction SilentlyContinue)) {
      Start-Sleep -Milliseconds 50
    }
    $checkedTreeKillClock.Stop()
    if ($null -ne (Get-Process -Id $checkedRetainedChildPid -ErrorAction SilentlyContinue)) {
      throw 'The checked-command deadline did not kill the retained descendant process tree.'
    }

    # Short on purpose: Git refuses a $GIT_DIR near 220 characters ("'$GIT_DIR' too big") even
    # with core.longpaths, and inside the canonical campaign TEMP is already 136 characters deep.
    $snapshotFixture = Join-Path $tempRoot 'msf'
    [void][System.IO.Directory]::CreateDirectory($snapshotFixture)
    [System.IO.File]::WriteAllText((Join-Path $snapshotFixture 'tracked.txt'), 'committed-source', [System.Text.UTF8Encoding]::new($false))
    [System.IO.File]::WriteAllText((Join-Path $snapshotFixture 'frontend.config.ts'), 'export const marker = "committed";', [System.Text.UTF8Encoding]::new($false))
    [System.IO.File]::WriteAllText((Join-Path $snapshotFixture 'Cargo.toml'), "[workspace]`nmembers = []`n", [System.Text.UTF8Encoding]::new($false))
    [System.IO.File]::WriteAllText((Join-Path $snapshotFixture 'package.json'), '{"name":"snapshot-fixture","private":true}', [System.Text.UTF8Encoding]::new($false))
    [System.IO.File]::WriteAllBytes((Join-Path $snapshotFixture 'empty.txt'), [byte[]]::new(0))
    Invoke-CheckedExternalCommand `
      -FilePath $script:CodeHangarReleaseToolchain.Git `
      -Arguments @('-c', 'init.templateDir=', 'init', '--quiet', '--initial-branch=main', $snapshotFixture) `
      -FailureLabel 'Release-source snapshot fixture initialization'
    # Inside the canonical campaign TEMP is nested twice, so this fixture's object paths pass
    # Windows' 260-character limit; the repository-local setting covers every later Git call.
    Invoke-CheckedExternalCommand `
      -FilePath $script:CodeHangarReleaseToolchain.Git `
      -Arguments @('-C', $snapshotFixture, 'config', 'core.longpaths', 'true') `
      -FailureLabel 'Release-source snapshot fixture long-path setting'
    Invoke-CheckedExternalCommand `
      -FilePath $script:CodeHangarReleaseToolchain.Git `
      -Arguments @('-C', $snapshotFixture, '-c', 'core.hooksPath=NUL', '-c', 'core.autocrlf=false', 'add', '--', 'tracked.txt', 'frontend.config.ts', 'Cargo.toml', 'package.json', 'empty.txt') `
      -FailureLabel 'Release-source snapshot fixture staging'
    Invoke-CheckedExternalCommand `
      -FilePath $script:CodeHangarReleaseToolchain.Git `
      -Arguments @(
        '-C', $snapshotFixture,
        '-c', 'core.hooksPath=NUL',
        '-c', 'core.autocrlf=false',
        '-c', 'user.name=Code Hangar self-test',
        '-c', 'user.email=codehangar@example.invalid',
        'commit', '--quiet', '-m', 'snapshot fixture'
      ) `
      -FailureLabel 'Release-source snapshot fixture commit'
    $snapshotCommitResult = Invoke-CodeHangarGit `
      -RepoRoot $snapshotFixture `
      -GitExecutable $script:CodeHangarReleaseToolchain.Git `
      -Arguments @('rev-parse', '--verify', 'HEAD')
    $snapshotCommit = $snapshotCommitResult.Stdout.Trim().ToLowerInvariant()
    if ($snapshotCommitResult.ExitCode -ne 0 -or $snapshotCommit -cnotmatch '^[0-9a-f]{40}([0-9a-f]{24})?$') {
      throw 'Release-source snapshot fixture did not produce one exact commit.'
    }

    # Behavioral A/B for the archive custody boundary. A validated archive path
    # can name different bytes when reopened; the production path instead keeps
    # one read/delete/write-denying stream from validation through extraction.
    $zipOriginalDirectory = Join-Path $tempRoot 'archive-original'
    $zipSubstituteDirectory = Join-Path $tempRoot 'archive-substitute'
    [void][System.IO.Directory]::CreateDirectory($zipOriginalDirectory)
    [void][System.IO.Directory]::CreateDirectory($zipSubstituteDirectory)
    [System.IO.File]::WriteAllText((Join-Path $zipOriginalDirectory 'payload.txt'), 'original-archive-bytes', [System.Text.UTF8Encoding]::new($false))
    [System.IO.File]::WriteAllText((Join-Path $zipSubstituteDirectory 'payload.txt'), 'substituted-archive-bytes', [System.Text.UTF8Encoding]::new($false))
    $zipOriginal = Join-Path $tempRoot 'source-original.zip'
    $zipSubstitute = Join-Path $tempRoot 'source-substitute.zip'
    $zipPath = Join-Path $tempRoot 'source-path.zip'
    [System.IO.Compression.ZipFile]::CreateFromDirectory($zipOriginalDirectory, $zipOriginal, [System.IO.Compression.CompressionLevel]::NoCompression, $false)
    [System.IO.Compression.ZipFile]::CreateFromDirectory($zipSubstituteDirectory, $zipSubstitute, [System.IO.Compression.CompressionLevel]::NoCompression, $false)
    [System.IO.File]::Copy($zipOriginal, $zipPath, $false)
    [void](Get-StableReleaseArtifactEvidence -Path $zipPath -Label 'The path-reopen archive baseline')
    [System.IO.File]::Copy($zipSubstitute, $zipPath, $true)
    $reopenedArchiveStream = [System.IO.FileStream]::new($zipPath, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read)
    $reopenedArchive = $null
    $reopenedReader = $null
    try {
      $reopenedArchive = [System.IO.Compression.ZipArchive]::new($reopenedArchiveStream, [System.IO.Compression.ZipArchiveMode]::Read, $true)
      $reopenedReader = [System.IO.StreamReader]::new($reopenedArchive.GetEntry('payload.txt').Open(), [System.Text.UTF8Encoding]::new($false, $true))
      if ($reopenedReader.ReadToEnd() -cne 'substituted-archive-bytes') {
        throw 'The source-archive A/B self-test did not reproduce path-reopen substitution.'
      }
    } finally {
      if ($null -ne $reopenedReader) { $reopenedReader.Dispose() }
      if ($null -ne $reopenedArchive) { $reopenedArchive.Dispose() }
      $reopenedArchiveStream.Dispose()
    }

    [System.IO.File]::Copy($zipOriginal, $zipPath, $true)
    $lockedArchiveOutput = Join-Path $tempRoot 'locked-archive-output'
    [void][System.IO.Directory]::CreateDirectory($lockedArchiveOutput)
    $lockedArchiveStream = [System.IO.FileStream]::new(
      $zipPath,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    try {
      $archiveSubstitutionRejected = $false
      try {
        [System.IO.File]::Copy($zipSubstitute, $zipPath, $true)
      } catch {
        $baseException = $_.Exception.GetBaseException()
        if ($baseException -is [System.IO.IOException] -or $baseException -is [System.UnauthorizedAccessException]) {
          $archiveSubstitutionRejected = $true
        } else { throw }
      }
      if (-not $archiveSubstitutionRejected) {
        throw 'Locked source-archive custody allowed a transient path substitution.'
      }
      [void](Expand-CodeHangarReleaseSourceArchiveFromLockedStream `
        -ArchiveStream $lockedArchiveStream `
        -DestinationRoot $lockedArchiveOutput)
    } finally {
      $lockedArchiveStream.Dispose()
    }
    if ([System.IO.File]::ReadAllText((Join-Path $lockedArchiveOutput 'payload.txt')) -cne 'original-archive-bytes') {
      throw 'Locked source-archive extraction did not consume the exact validated bytes.'
    }

    $isolatedSnapshot = $null
    $snapshotCargoConfigCustody = $null
    $originalTrackedBytes = [System.IO.File]::ReadAllBytes((Join-Path $snapshotFixture 'tracked.txt'))
    try {
      $isolatedSnapshot = New-CodeHangarReleaseSourceSnapshot `
        -SourceRepoRoot $snapshotFixture `
        -SourceCommit $snapshotCommit `
        -GitExecutable $script:CodeHangarReleaseToolchain.Git
      $isolatedTracked = Join-Path $isolatedSnapshot.RepoRoot 'tracked.txt'
      if ([System.IO.File]::ReadAllText($isolatedTracked) -cne 'committed-source') {
        throw 'The release-source snapshot did not materialize the committed tracked bytes.'
      }

      $inventoryProbeRoot = Join-Path $tempRoot 'snapshot-inventory-probe'
      [void][System.IO.Directory]::CreateDirectory($inventoryProbeRoot)
      try {
        foreach ($entry in @($isolatedSnapshot.SourceEntries)) {
          $probePath = Join-Path $inventoryProbeRoot ([string]$entry.RelativePath).Replace('/', '\')
          $probeParent = [System.IO.Path]::GetDirectoryName($probePath)
          if (-not (Test-Path -LiteralPath $probeParent -PathType Container)) {
            [void][System.IO.Directory]::CreateDirectory($probeParent)
          }
          [System.IO.File]::Copy([string]$entry.Path, $probePath, $false)
        }
        $probeEntries = @(Get-CodeHangarReleaseSourceEntries `
            -Root $inventoryProbeRoot `
            -Label 'The exact-commit inventory positive probe')
        [void](Assert-CodeHangarReleaseSourceMatchesCommitInventory `
            -RepoRoot $inventoryProbeRoot `
            -SourceEntries $probeEntries `
            -CommitInventory $isolatedSnapshot.CommitBlobInventory `
            -Label 'The exact-commit inventory positive probe')

        $omittedProbePath = Join-Path $inventoryProbeRoot 'tracked.txt'
        [System.IO.File]::Delete($omittedProbePath)
        $omissionRejected = $false
        try {
          $omittedEntries = @(Get-CodeHangarReleaseSourceEntries `
              -Root $inventoryProbeRoot `
              -Label 'The exact-commit omission probe')
          [void](Assert-CodeHangarReleaseSourceMatchesCommitInventory `
              -RepoRoot $inventoryProbeRoot `
              -SourceEntries $omittedEntries `
              -CommitInventory $isolatedSnapshot.CommitBlobInventory `
              -Label 'The exact-commit omission probe')
        } catch {
          if ($_.Exception.Message -like '*membership differs*' -or
              $_.Exception.Message -like '*omits*') { $omissionRejected = $true } else { throw }
        }
        if (-not $omissionRejected) { throw 'The exact-commit snapshot accepted an omitted tracked blob.' }
        [System.IO.File]::Copy($isolatedTracked, $omittedProbePath, $false)

        $extraProbePath = Join-Path $inventoryProbeRoot 'unexpected-extra.txt'
        [System.IO.File]::WriteAllText($extraProbePath, 'extra', [System.Text.UTF8Encoding]::new($false))
        $extraRejected = $false
        try {
          $extraEntries = @(Get-CodeHangarReleaseSourceEntries `
              -Root $inventoryProbeRoot `
              -Label 'The exact-commit extra-file probe')
          [void](Assert-CodeHangarReleaseSourceMatchesCommitInventory `
              -RepoRoot $inventoryProbeRoot `
              -SourceEntries $extraEntries `
              -CommitInventory $isolatedSnapshot.CommitBlobInventory `
              -Label 'The exact-commit extra-file probe')
        } catch {
          if ($_.Exception.Message -like '*membership differs*' -or
              $_.Exception.Message -like '*extra*') { $extraRejected = $true } else { throw }
        }
        if (-not $extraRejected) { throw 'The exact-commit snapshot accepted an extra materialized file.' }
        [System.IO.File]::Delete($extraProbePath)

        [System.IO.File]::WriteAllText($omittedProbePath, 'tampered-source', [System.Text.UTF8Encoding]::new($false))
        $tamperRejected = $false
        try {
          $tamperedEntries = @(Get-CodeHangarReleaseSourceEntries `
              -Root $inventoryProbeRoot `
              -Label 'The exact-commit tamper probe')
          [void](Assert-CodeHangarReleaseSourceMatchesCommitInventory `
              -RepoRoot $inventoryProbeRoot `
              -SourceEntries $tamperedEntries `
              -CommitInventory $isolatedSnapshot.CommitBlobInventory `
              -Label 'The exact-commit tamper probe')
        } catch {
          if ($_.Exception.Message -like '*do not match the exact commit blob*') {
            $tamperRejected = $true
          } else { throw }
        }
        if (-not $tamperRejected) { throw 'The exact-commit snapshot accepted tampered materialized bytes.' }
      } finally {
        if (Test-Path -LiteralPath $inventoryProbeRoot -PathType Container) {
          Remove-Item -LiteralPath $inventoryProbeRoot -Recurse -Force -ErrorAction Stop
        }
      }

      $fixtureCargoDirectory = Join-Path $snapshotFixture '.cargo'
      [void][System.IO.Directory]::CreateDirectory($fixtureCargoDirectory)
      [System.IO.File]::WriteAllText((Join-Path $fixtureCargoDirectory 'config.toml'), '[build] rustflags=["--cfg","transient"]')
      [System.IO.File]::WriteAllText((Join-Path $snapshotFixture 'transient-untracked.ts'), 'transient untracked frontend input')
      [System.IO.File]::WriteAllText((Join-Path $snapshotFixture 'tracked.txt'), 'transient tracked mutation')
      $fakeCargoHome = Join-Path $tempRoot 'snapshot-cargo-home'
      [void][System.IO.Directory]::CreateDirectory($fakeCargoHome)
      Assert-NoCargoConfigChain -RepoRoot $isolatedSnapshot.RepoRoot -CargoHome $fakeCargoHome
      $snapshotCargoConfigCustody = Open-CodeHangarCargoConfigChainCustody `
        -RepoRoot $isolatedSnapshot.RepoRoot `
        -CargoHome $fakeCargoHome
      [void](Assert-CodeHangarReleaseSourceSnapshotState `
        -Snapshot $isolatedSnapshot `
        -Label 'The snapshot during original-worktree transient mutation')
      [void](Assert-CodeHangarCargoConfigChainCustodyState `
        -Custody $snapshotCargoConfigCustody `
        -Label 'The snapshot Cargo configuration chain during original-worktree mutation')
      if ((Test-Path -LiteralPath (Join-Path $isolatedSnapshot.RepoRoot 'transient-untracked.ts')) -or
          (Test-Path -LiteralPath (Join-Path $isolatedSnapshot.RepoRoot '.cargo\config.toml')) -or
          [System.IO.File]::ReadAllText($isolatedTracked) -cne 'committed-source') {
        throw 'A transient tracked, untracked or Cargo-config worktree mutation crossed into the release snapshot.'
      }

      [System.IO.File]::WriteAllBytes((Join-Path $snapshotFixture 'tracked.txt'), $originalTrackedBytes)
      [System.IO.File]::Delete((Join-Path $snapshotFixture 'transient-untracked.ts'))
      [System.IO.File]::Delete((Join-Path $fixtureCargoDirectory 'config.toml'))
      [System.IO.Directory]::Delete($fixtureCargoDirectory)
      [void](Assert-CodeHangarReleaseSourceSnapshotState `
        -Snapshot $isolatedSnapshot `
        -Label 'The snapshot after original-worktree mutation restoration')
      [void](Assert-CodeHangarCargoConfigChainCustodyState `
        -Custody $snapshotCargoConfigCustody `
        -Label 'The snapshot Cargo configuration chain after original-worktree restoration')

      $snapshotCargoDirectory = Join-Path $isolatedSnapshot.RepoRoot '.cargo'
      [void][System.IO.Directory]::CreateDirectory($snapshotCargoDirectory)
      $snapshotCargoConfigPath = Join-Path $snapshotCargoDirectory 'config.toml'
      [System.IO.File]::WriteAllText($snapshotCargoConfigPath, '[build] rustflags=["--cfg","transient"]')
      [System.IO.File]::Delete($snapshotCargoConfigPath)
      [System.IO.Directory]::Delete($snapshotCargoDirectory)
      $transientCargoConfigRejected = $false
      try {
        [void](Assert-CodeHangarCargoConfigChainCustodyState `
          -Custody $snapshotCargoConfigCustody `
          -Label 'The transient snapshot Cargo configuration chain')
      } catch {
        if ($_.Exception.Message -like '*changed transiently while release inputs were under custody*') {
          $transientCargoConfigRejected = $true
        } else { throw }
      }
      if (-not $transientCargoConfigRejected) {
        throw 'Cargo-config custody did not detect a transient create-and-restore mutation.'
      }
      Close-CodeHangarCargoConfigChainCustody -Custody $snapshotCargoConfigCustody
      $snapshotCargoConfigCustody = $null

      $priorTargetExists = Test-Path Env:\CARGO_TARGET_DIR
      $priorTargetValue = $env:CARGO_TARGET_DIR
      $priorCargoOfflineExists = Test-Path Env:\CARGO_NET_OFFLINE
      $priorCargoOfflineValue = $env:CARGO_NET_OFFLINE
      $priorNpmOfflineExists = Test-Path Env:\npm_config_offline
      $priorNpmOfflineValue = $env:npm_config_offline
      $secondSnapshot = $null
      try {
        # The caller may already be bound to its own source-owned target (as
        # local-ci and the canonical QA runner are). Each disposable snapshot
        # must derive a fresh target from its own root instead of inheriting
        # the caller's path across the snapshot boundary.
        Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
        $firstSnapshotTarget = Initialize-CodeHangarOfflinePackagingEnvironment -RepoRoot $isolatedSnapshot.RepoRoot
        $firstSnapshotToolchain = Get-CodeHangarReleaseToolchain -RepoRoot $isolatedSnapshot.RepoRoot
        Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
        $secondSnapshot = New-CodeHangarReleaseSourceSnapshot `
          -SourceRepoRoot $snapshotFixture `
          -SourceCommit $snapshotCommit `
          -GitExecutable $script:CodeHangarReleaseToolchain.Git
        $secondSnapshotTarget = Initialize-CodeHangarOfflinePackagingEnvironment -RepoRoot $secondSnapshot.RepoRoot
        if ([System.IO.Path]::GetFullPath($firstSnapshotTarget).Equals(
            [System.IO.Path]::GetFullPath($secondSnapshotTarget),
            [System.StringComparison]::OrdinalIgnoreCase
          ) -or
            (Test-CodeHangarPathInside -Parent $isolatedSnapshot.RepoRoot -Child $secondSnapshotTarget) -or
            (Test-CodeHangarPathInside -Parent $secondSnapshot.RepoRoot -Child $firstSnapshotTarget)) {
          throw 'Independent release snapshots did not receive distinct source-owned Cargo target directories.'
        }
        $secondSnapshotToolchain = Get-CodeHangarReleaseToolchain -RepoRoot $secondSnapshot.RepoRoot
        if ([string]$firstSnapshotToolchain.Evidence.contract_sha256 -cne
            [string]$secondSnapshotToolchain.Evidence.contract_sha256) {
          throw 'Equivalent isolated snapshots produced different release toolchain contracts.'
        }
      } finally {
        if ($null -ne $secondSnapshot) { Remove-CodeHangarReleaseSourceSnapshot -Snapshot $secondSnapshot }
        if ($priorTargetExists) { $env:CARGO_TARGET_DIR = $priorTargetValue } else { Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue }
        if ($priorCargoOfflineExists) { $env:CARGO_NET_OFFLINE = $priorCargoOfflineValue } else { Remove-Item Env:\CARGO_NET_OFFLINE -ErrorAction SilentlyContinue }
        if ($priorNpmOfflineExists) { $env:npm_config_offline = $priorNpmOfflineValue } else { Remove-Item Env:\npm_config_offline -ErrorAction SilentlyContinue }
      }

      $snapshotWriteRejected = $false
      try {
        [System.IO.File]::AppendAllText($isolatedTracked, 'unexpected snapshot mutation')
      } catch {
        $baseException = $_.Exception.GetBaseException()
        if ($baseException -is [System.IO.IOException] -or $baseException -is [System.UnauthorizedAccessException]) {
          $snapshotWriteRejected = $true
        } else { throw }
      }
      if (-not $snapshotWriteRejected) {
        throw 'The release-source snapshot custody lock allowed a committed input to be mutated.'
      }
    } finally {
      Close-CodeHangarCargoConfigChainCustody -Custody $snapshotCargoConfigCustody
      $snapshotCargoConfigCustody = $null
      if (Test-Path -LiteralPath (Join-Path $snapshotFixture 'tracked.txt')) {
        [System.IO.File]::WriteAllBytes((Join-Path $snapshotFixture 'tracked.txt'), $originalTrackedBytes)
      }
      foreach ($transientPath in @(
          (Join-Path $snapshotFixture 'transient-untracked.ts'),
          (Join-Path $snapshotFixture '.cargo\config.toml')
        )) {
        if (Test-Path -LiteralPath $transientPath -PathType Leaf) { [System.IO.File]::Delete($transientPath) }
      }
      $transientCargoDirectory = Join-Path $snapshotFixture '.cargo'
      if (Test-Path -LiteralPath $transientCargoDirectory -PathType Container) {
        [System.IO.Directory]::Delete($transientCargoDirectory)
      }
      if ($null -ne $isolatedSnapshot) { Remove-CodeHangarReleaseSourceSnapshot -Snapshot $isolatedSnapshot }
    }

    [System.IO.File]::WriteAllText(
      (Join-Path $snapshotFixture '.gitattributes'),
      "ignored.txt export-ignore`n",
      [System.Text.UTF8Encoding]::new($false)
    )
    [System.IO.File]::WriteAllText(
      (Join-Path $snapshotFixture 'ignored.txt'),
      'tracked but omitted by git archive',
      [System.Text.UTF8Encoding]::new($false)
    )
    Invoke-CheckedExternalCommand `
      -FilePath $script:CodeHangarReleaseToolchain.Git `
      -Arguments @('-C', $snapshotFixture, '-c', 'core.hooksPath=NUL', 'add', '--', '.gitattributes', 'ignored.txt') `
      -FailureLabel 'Export-ignore snapshot fixture staging'
    Invoke-CheckedExternalCommand `
      -FilePath $script:CodeHangarReleaseToolchain.Git `
      -Arguments @(
        '-C', $snapshotFixture, '-c', 'core.hooksPath=NUL',
        '-c', 'user.name=Code Hangar self-test', '-c', 'user.email=codehangar@example.invalid',
        'commit', '--quiet', '-m', 'export-ignore fixture'
      ) `
      -FailureLabel 'Export-ignore snapshot fixture commit'
    $exportIgnoreCommitResult = Invoke-CodeHangarGit `
      -RepoRoot $snapshotFixture `
      -GitExecutable $script:CodeHangarReleaseToolchain.Git `
      -Arguments @('rev-parse', '--verify', 'HEAD')
    $exportIgnoreCommit = $exportIgnoreCommitResult.Stdout.Trim().ToLowerInvariant()
    $exportIgnoreRejected = $false
    $unexpectedExportIgnoreSnapshot = $null
    try {
      $unexpectedExportIgnoreSnapshot = New-CodeHangarReleaseSourceSnapshot `
        -SourceRepoRoot $snapshotFixture `
        -SourceCommit $exportIgnoreCommit `
        -GitExecutable $script:CodeHangarReleaseToolchain.Git
    } catch {
      if ($_.Exception.Message -like '*membership differs from the exact commit blob inventory*') {
        $exportIgnoreRejected = $true
      } else { throw }
    } finally {
      if ($null -ne $unexpectedExportIgnoreSnapshot) {
        Remove-CodeHangarReleaseSourceSnapshot -Snapshot $unexpectedExportIgnoreSnapshot
      }
    }
    if (-not $exportIgnoreRejected) {
      throw 'The exact-commit snapshot accepted a tracked export-ignore omission.'
    }

    [System.IO.File]::WriteAllText(
      (Join-Path $snapshotFixture '.gitattributes'),
      "subst.txt export-subst`n",
      [System.Text.UTF8Encoding]::new($false)
    )
    [System.IO.File]::WriteAllText(
      (Join-Path $snapshotFixture 'subst.txt'),
      '$Format:%H$',
      [System.Text.UTF8Encoding]::new($false)
    )
    Invoke-CheckedExternalCommand `
      -FilePath $script:CodeHangarReleaseToolchain.Git `
      -Arguments @('-C', $snapshotFixture, '-c', 'core.hooksPath=NUL', 'add', '--', '.gitattributes', 'ignored.txt', 'subst.txt') `
      -FailureLabel 'Export-subst snapshot fixture staging'
    Invoke-CheckedExternalCommand `
      -FilePath $script:CodeHangarReleaseToolchain.Git `
      -Arguments @(
        '-C', $snapshotFixture, '-c', 'core.hooksPath=NUL',
        '-c', 'user.name=Code Hangar self-test', '-c', 'user.email=codehangar@example.invalid',
        'commit', '--quiet', '-m', 'export-subst fixture'
      ) `
      -FailureLabel 'Export-subst snapshot fixture commit'
    $exportSubstCommitResult = Invoke-CodeHangarGit `
      -RepoRoot $snapshotFixture `
      -GitExecutable $script:CodeHangarReleaseToolchain.Git `
      -Arguments @('rev-parse', '--verify', 'HEAD')
    $exportSubstCommit = $exportSubstCommitResult.Stdout.Trim().ToLowerInvariant()
    $exportSubstRejected = $false
    $unexpectedExportSubstSnapshot = $null
    try {
      $unexpectedExportSubstSnapshot = New-CodeHangarReleaseSourceSnapshot `
        -SourceRepoRoot $snapshotFixture `
        -SourceCommit $exportSubstCommit `
        -GitExecutable $script:CodeHangarReleaseToolchain.Git
    } catch {
      if ($_.Exception.Message -like '*materialized bytes do not match the exact commit blob*') {
        $exportSubstRejected = $true
      } else { throw }
    } finally {
      if ($null -ne $unexpectedExportSubstSnapshot) {
        Remove-CodeHangarReleaseSourceSnapshot -Snapshot $unexpectedExportSubstSnapshot
      }
    }
    if (-not $exportSubstRejected) {
      throw 'The exact-commit snapshot accepted export-subst bytes in place of the committed blob.'
    }

    [System.IO.File]::WriteAllText(
      (Join-Path $snapshotFixture 'link-target.txt'),
      'tracked.txt',
      [System.Text.UTF8Encoding]::new($false)
    )
    $linkBlobResult = Invoke-CodeHangarGit `
      -RepoRoot $snapshotFixture `
      -GitExecutable $script:CodeHangarReleaseToolchain.Git `
      -Arguments @('hash-object', '-w', '--', 'link-target.txt')
    $linkBlob = $linkBlobResult.Stdout.Trim().ToLowerInvariant()
    if ($linkBlobResult.ExitCode -ne 0 -or $linkBlob -cnotmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})$') {
      throw 'The non-regular Git-entry self-test could not create its blob object.'
    }
    $linkIndexResult = Invoke-CodeHangarGit `
      -RepoRoot $snapshotFixture `
      -GitExecutable $script:CodeHangarReleaseToolchain.Git `
      -Arguments @('update-index', '--add', '--cacheinfo', "120000,$linkBlob,synthetic-link")
    if ($linkIndexResult.ExitCode -ne 0) {
      throw 'The non-regular Git-entry self-test could not stage its synthetic symlink.'
    }
    Invoke-CheckedExternalCommand `
      -FilePath $script:CodeHangarReleaseToolchain.Git `
      -Arguments @(
        '-C', $snapshotFixture, '-c', 'core.hooksPath=NUL',
        '-c', 'user.name=Code Hangar self-test', '-c', 'user.email=codehangar@example.invalid',
        'commit', '--quiet', '-m', 'non-regular entry fixture'
      ) `
      -FailureLabel 'Non-regular Git-entry fixture commit'
    $nonRegularCommitResult = Invoke-CodeHangarGit `
      -RepoRoot $snapshotFixture `
      -GitExecutable $script:CodeHangarReleaseToolchain.Git `
      -Arguments @('rev-parse', '--verify', 'HEAD')
    $nonRegularRejected = $false
    try {
      [void](Get-CodeHangarReleaseCommitBlobInventory `
          -SourceRepoRoot $snapshotFixture `
          -SourceCommit ($nonRegularCommitResult.Stdout.Trim().ToLowerInvariant()) `
          -GitExecutable $script:CodeHangarReleaseToolchain.Git `
          -Label 'The non-regular Git-entry fixture')
    } catch {
      if ($_.Exception.Message -like '*unsupported Git entry*') {
        $nonRegularRejected = $true
      } else { throw }
    }
    if (-not $nonRegularRejected) {
      throw 'The exact-commit inventory accepted a non-regular Git entry.'
    }

    $unsafeNsisPathRejected = $false
    try {
      Assert-SafeNsisLiteralPath -Path 'C:\unsafe$path\installer.exe'
    } catch {
      if ($_.Exception.Message -like "NSIS source/include path contains unsafe*") { $unsafeNsisPathRejected = $true } else { throw }
    }
    if (-not $unsafeNsisPathRejected) { throw "Unsafe NSIS quoting self-test did not fail closed." }

    $relativeInputRejected = $false
    try {
      Open-PinnedWebView2Installer -Path ".\MicrosoftEdgeWebView2RuntimeInstallerX64.exe" -Manifest @{} -Label "Self-test WebView2 input"
    } catch {
      if ($_.Exception.Message -like "*path must be fully qualified*") { $relativeInputRejected = $true } else { throw }
    }
    if (-not $relativeInputRejected) { throw "Relative WebView2 input self-test did not fail closed." }

    $realDirectory = Join-Path $tempRoot "real-directory"
    $junctionPath = Join-Path $tempRoot "junction-directory"
    [void][System.IO.Directory]::CreateDirectory($realDirectory)
    [void](New-Item -ItemType Junction -Path $junctionPath -Target $realDirectory -ErrorAction Stop)
    $reparseRejected = $false
    try {
      Assert-FixedLocalPathChain -Path $junctionPath -Label "Self-test junction" -RequireExisting
    } catch {
      if ($_.Exception.Message -like "*contains a reparse point*") { $reparseRejected = $true } else { throw }
    }
    if (-not $reparseRejected) { throw "Reparse-path self-test did not fail closed." }
    Remove-Item -LiteralPath $junctionPath -Force -ErrorAction Stop

    if ($IsWindows) {
      $adsInput = Join-Path $tempRoot 'alternate-stream-input.bin'
      [System.IO.File]::WriteAllBytes($adsInput, [byte[]](1, 2, 3, 4))
      Set-Content -LiteralPath $adsInput -Stream 'codehangar-selftest' -Value 'unexpected' -NoNewline
      $adsRejected = $false
      try {
        [void](Assert-RegularReleaseFile -Path $adsInput -Label 'Self-test alternate-stream input')
      } catch {
        if ($_.Exception.Message -like '*must not contain alternate data streams*') { $adsRejected = $true } else { throw }
      }
      if (-not $adsRejected) { throw 'Alternate-data-stream release input self-test did not fail closed.' }
      Remove-Item -LiteralPath $adsInput -Force -ErrorAction Stop

      $longAdsDirectory = Join-Path $tempRoot 'long-ads-path'
      $longAdsIndex = 0
      while ((Join-Path $longAdsDirectory 'input.bin').Length -le 300) {
        $longAdsIndex++
        $longAdsDirectory = Join-Path $longAdsDirectory (
          'segment-{0:d2}-{1}' -f $longAdsIndex, ('x' * 32)
        )
      }
      [void][System.IO.Directory]::CreateDirectory($longAdsDirectory)
      $longAdsInput = [System.IO.Path]::GetFullPath((Join-Path $longAdsDirectory 'input.bin'))
      [System.IO.File]::WriteAllBytes($longAdsInput, [byte[]](5, 6, 7, 8))
      if ($longAdsInput.Length -le 260) {
        throw 'The long-path alternate-stream self-test did not cross the legacy MAX_PATH boundary.'
      }
      $longPrimaryStreams = @(Get-CodeHangarReleasePathStreams `
          -Path $longAdsInput `
          -Label 'The long-path primary-stream self-test input')
      if ($longPrimaryStreams.Count -ne 1 -or
          [string]$longPrimaryStreams[0].Stream -cne ':$DATA' -or
          [long]$longPrimaryStreams[0].Length -ne 4) {
        throw 'The long-path primary stream did not produce an exact stream inventory.'
      }
      [void](Assert-RegularReleaseFile `
          -Path $longAdsInput `
          -Label 'The long-path primary-stream self-test input')
      $longAdsQueryPath = '\\?\' + $longAdsInput
      Set-Content `
        -LiteralPath $longAdsQueryPath `
        -Stream 'codehangar-selftest' `
        -Value 'unexpected' `
        -NoNewline
      $longAdsRejected = $false
      try {
        [void](Assert-RegularReleaseFile `
            -Path $longAdsInput `
            -Label 'The long-path alternate-stream self-test input')
      } catch {
        if ($_.Exception.Message -like '*must not contain alternate data streams*') {
          $longAdsRejected = $true
        } else { throw }
      }
      $longNamedStreams = @(Get-CodeHangarReleasePathStreams `
          -Path $longAdsInput `
          -Label 'The long-path alternate-stream self-test input' |
          Where-Object { [string]$_.Stream -cne ':$DATA' })
      if (-not $longAdsRejected -or
          $longNamedStreams.Count -ne 1 -or
          [string]$longNamedStreams[0].Stream -cne 'codehangar-selftest') {
        throw 'The long-path alternate-stream release input self-test did not fail closed.'
      }
    }

    $lockedInput = Join-Path $tempRoot "locked-input.bin"
    [System.IO.File]::WriteAllBytes($lockedInput, [byte[]](1, 2, 3, 4))
    $inputLock = [System.IO.FileStream]::new(
      $lockedInput,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    try {
      $writeRejected = $false
      try {
        $unexpectedWriter = [System.IO.FileStream]::new(
          $lockedInput,
          [System.IO.FileMode]::Open,
          [System.IO.FileAccess]::Write,
          [System.IO.FileShare]::Read
        )
        $unexpectedWriter.Dispose()
      } catch [System.IO.IOException] {
        $writeRejected = $true
      }
      if (-not $writeRejected) { throw "Locked WebView2 input allowed a writer." }
      $deleteRejected = $false
      try {
        [System.IO.File]::Delete($lockedInput)
      } catch [System.IO.IOException] {
        $deleteRejected = $true
      }
      if (-not $deleteRejected -or -not (Test-Path -LiteralPath $lockedInput)) {
        throw "Locked WebView2 input allowed deletion."
      }
    } finally {
      $inputLock.Dispose()
    }

    $syntheticToolDirectory = Join-Path $tempRoot 'toolchain-custody'
    [void][System.IO.Directory]::CreateDirectory($syntheticToolDirectory)
    $syntheticToolFiles = [System.Collections.Generic.List[object]]::new()
    foreach ($name in @('cargo', 'rustc', 'node', 'npm_cli', 'git')) {
      $path = Join-Path $syntheticToolDirectory "$name.bin"
      [System.IO.File]::WriteAllText($path, "exact-$name", [System.Text.UTF8Encoding]::new($false))
      $syntheticToolFiles.Add([pscustomobject]@{ Name = $name; Path = $path; Label = "Synthetic $name tool input" })
    }
    $syntheticToolCustody = Open-CodeHangarExactFileCustody `
      -Files @($syntheticToolFiles) `
      -Schema 'codehangar/release-toolchain-custody/1' `
      -Label 'The synthetic release toolchain'
    try {
      $custodyCopyPath = Join-Path $syntheticToolDirectory 'custody-copy.bin'
      $custodyCopy = Set-ExactReleaseArtifactFromCustody `
        -Custody $syntheticToolCustody `
        -Name 'cargo' `
        -DestinationPath $custodyCopyPath `
        -Label 'The synthetic CreateNew custody copy'
      if ([System.IO.File]::ReadAllText($custodyCopy.Path) -cne 'exact-cargo') {
        throw 'The CreateNew custody copy did not preserve the exact locked bytes.'
      }
      $existingCustodyCopyRejected = $false
      try {
        [void](Set-ExactReleaseArtifactFromCustody `
          -Custody $syntheticToolCustody `
          -Name 'cargo' `
          -DestinationPath $custodyCopyPath `
          -Label 'The repeated synthetic CreateNew custody copy')
      } catch {
        if ($_.Exception.Message -like '*CreateNew-only*') { $existingCustodyCopyRejected = $true } else { throw }
      }
      if (-not $existingCustodyCopyRejected -or [System.IO.File]::ReadAllText($custodyCopyPath) -cne 'exact-cargo') {
        throw 'The custody copy helper overwrote or accepted an existing destination.'
      }
      foreach ($entry in @($syntheticToolCustody.Entries)) {
        $replacement = Join-Path $syntheticToolDirectory "$($entry.Name)-replacement.bin"
        [System.IO.File]::WriteAllText($replacement, "substituted-$($entry.Name)", [System.Text.UTF8Encoding]::new($false))
        $transientSwapRejected = $false
        try {
          [System.IO.File]::Copy($replacement, [string]$entry.Path, $true)
        } catch {
          $baseException = $_.Exception.GetBaseException()
          if ($baseException -is [System.IO.IOException] -or $baseException -is [System.UnauthorizedAccessException]) {
            $transientSwapRejected = $true
          } else { throw }
        }
        if (-not $transientSwapRejected) {
          throw "Exact-file custody allowed transient substitution of $($entry.Name)."
        }
      }
      [void](Assert-CodeHangarExactFileCustodyState `
        -Custody $syntheticToolCustody `
        -Label 'The synthetic release toolchain after refused substitutions')
    } finally {
      Close-CodeHangarExactFileCustody -Custody $syntheticToolCustody
    }

    $sidecarTargetFile = Join-Path $syntheticToolDirectory 'sidecar-target.exe'
    $sidecarStagedFile = Join-Path $syntheticToolDirectory 'sidecar-staged.exe'
    Write-PackagingSelfTestPe -Path $sidecarTargetFile
    $sidecarRawCustody = Open-CodeHangarExactFileCustody `
      -Schema 'codehangar/produced-target-custody/1' `
      -Label 'Synthetic sidecar raw target' `
      -Files @([pscustomobject]@{ Name = 'sidecar'; Path = $sidecarTargetFile; Label = 'Synthetic sidecar raw target' })
    $sidecarRawSha256 = $null
    try {
      $sidecarRawSha256 = [string](@($sidecarRawCustody.Entries)[0]).Sha256
      [void](Set-ExactReleaseArtifactFromCustody `
        -Custody $sidecarRawCustody `
        -Name 'sidecar' `
        -DestinationPath $sidecarStagedFile `
        -Label 'Synthetic staged sidecar' `
        -RequirePe)
    } finally {
      Close-CodeHangarExactFileCustody -Custody $sidecarRawCustody
    }
    $sidecarStagedCustody = Open-CodeHangarExactFileCustody `
      -Schema 'codehangar/produced-target-custody/1' `
      -Label 'Synthetic staged sidecar custody' `
      -Files @([pscustomobject]@{ Name = 'sidecar'; Path = $sidecarStagedFile; Label = 'Synthetic staged sidecar' })
    try {
      # Simulate tauri-build::copy_binaries deleting target\release\<sidecar> and
      # copying back from binaries\<sidecar>-<triple> while staged custody stays held.
      [System.IO.File]::Delete($sidecarTargetFile)
      [System.IO.File]::Copy($sidecarStagedFile, $sidecarTargetFile, $false)
      $stagedDeleteRejected = $false
      try {
        [System.IO.File]::Delete($sidecarStagedFile)
      } catch {
        $baseException = $_.Exception.GetBaseException()
        if ($baseException -is [System.IO.IOException] -or $baseException -is [System.UnauthorizedAccessException]) {
          $stagedDeleteRejected = $true
        } else { throw }
      }
      if (-not $stagedDeleteRejected) {
        throw 'Staged sidecar custody allowed deletion while held across tauri-build.'
      }
      [void](Assert-CodeHangarExactFileCustodyState -Custody $sidecarStagedCustody -Label 'Synthetic staged sidecar after copy-back')
      $copiedBackEvidence = Get-StableReleaseArtifactEvidence -Path $sidecarTargetFile -Label 'Synthetic sidecar copy-back' -RequirePe
      if ($copiedBackEvidence.Sha256 -cne $sidecarRawSha256) {
        throw 'Synthetic sidecar copy-back changed bytes.'
      }
    } finally {
      Close-CodeHangarExactFileCustody -Custody $sidecarStagedCustody
    }

    $emptyLockedInput = Join-Path $syntheticToolDirectory 'empty-input.bin'
    [System.IO.File]::WriteAllBytes($emptyLockedInput, [byte[]]::new(0))
    $emptyInputCustody = Open-CodeHangarBuildFileSetCustody `
      -Definitions @([pscustomobject]@{
          Identity = 'empty-input.bin'
          Path = $emptyLockedInput
          ExpectedSha256 = 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855'
        }) `
      -Schema 'codehangar/self-test-empty-inputs/1' `
      -Label 'The synthetic empty build input' `
      -AllowEmpty
    try {
      $emptyEntry = @($emptyInputCustody.Entries)[0]
      $refusedEmptyDestination = Join-Path $syntheticToolDirectory 'empty-copy-refused.bin'
      $emptyWithoutContractRejected = $false
      try {
        [void](Copy-CodeHangarLockedBuildInput `
            -Entry $emptyEntry `
            -DestinationPath $refusedEmptyDestination `
            -Label 'The synthetic empty build input without its tree contract')
      } catch {
        if ($_.Exception.Message -like '*refuses an empty locked source outside an allow-empty tree contract*') {
          $emptyWithoutContractRejected = $true
        } else { throw }
      }
      if (-not $emptyWithoutContractRejected -or (Test-Path -LiteralPath $refusedEmptyDestination)) {
        throw 'The locked-input copy accepted or materialized an empty source without its allow-empty contract.'
      }

      $allowedEmptyDestination = Join-Path $syntheticToolDirectory 'empty-copy-allowed.bin'
      $allowedEmptyCopy = Copy-CodeHangarLockedBuildInput `
        -Entry $emptyEntry `
        -DestinationPath $allowedEmptyDestination `
        -Label 'The synthetic empty build input with its tree contract' `
        -AllowEmpty
      if ([long]$allowedEmptyCopy.Length -ne 0 -or
          [string]$allowedEmptyCopy.Sha256 -cne 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855') {
        throw 'The allow-empty locked-input copy changed the empty source evidence.'
      }
    } finally {
      Close-CodeHangarBuildFileSetCustody -Custody $emptyInputCustody
    }
    $unlockedToolPath = Join-Path $syntheticToolDirectory 'git.bin'
    [System.IO.File]::Copy((Join-Path $syntheticToolDirectory 'git-replacement.bin'), $unlockedToolPath, $true)
    if ([System.IO.File]::ReadAllText($unlockedToolPath) -cne 'substituted-git') {
      throw 'The toolchain-custody A/B self-test did not permit substitution after custody closed.'
    }

    $dependencyRepo = Join-Path $tempRoot 'dependency-custody'
    $dependencyRoot = Join-Path $dependencyRepo 'node_modules\fixture'
    [void][System.IO.Directory]::CreateDirectory($dependencyRoot)
    $dependencyPath = Join-Path $dependencyRoot 'index.js'
    [System.IO.File]::WriteAllText($dependencyPath, 'export const exact = true;', [System.Text.UTF8Encoding]::new($false))
    $emptyDependencyPath = Join-Path $dependencyRoot 'empty.js'
    [System.IO.File]::WriteAllBytes($emptyDependencyPath, [byte[]]::new(0))
    $dependencyCustody = Open-CodeHangarReleaseDependencyTreeLocks `
      -Snapshot ([pscustomobject]@{ RepoRoot = $dependencyRepo })
    try {
      $emptyDependencyEntries = @($dependencyCustody.Entries | Where-Object {
          [string]$_.RelativePath -ceq 'node_modules/fixture/empty.js'
        })
      if ($emptyDependencyEntries.Count -ne 1 -or
          [long]$emptyDependencyEntries[0].Length -ne 0 -or
          [string]$emptyDependencyEntries[0].Sha256 -cne 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855') {
        throw 'Dependency custody did not bind the synthetic empty module to its exact bytes.'
      }
      [void](Assert-CodeHangarReleaseDependencyTreeCustodyState `
        -Custody $dependencyCustody `
        -Label 'The synthetic dependency tree')
      $dependencyMutationRejected = $false
      try {
        [System.IO.File]::WriteAllText($dependencyPath, 'substituted', [System.Text.UTF8Encoding]::new($false))
      } catch {
        $baseException = $_.Exception.GetBaseException()
        if ($baseException -is [System.IO.IOException] -or $baseException -is [System.UnauthorizedAccessException]) {
          $dependencyMutationRejected = $true
        } else { throw }
      }
      if (-not $dependencyMutationRejected) {
        throw 'Dependency custody allowed mutation of a continuously locked module.'
      }
      $transientDependency = Join-Path $dependencyRoot 'transient.js'
      [System.IO.File]::WriteAllText($transientDependency, 'transient', [System.Text.UTF8Encoding]::new($false))
      [System.IO.File]::Delete($transientDependency)
      $transientDependencyRejected = $false
      try {
        [void](Assert-CodeHangarReleaseDependencyTreeCustodyState `
          -Custody $dependencyCustody `
          -Label 'The transient synthetic dependency tree')
      } catch {
        if ($_.Exception.Message -like '*changed transiently*') { $transientDependencyRejected = $true } else { throw }
      }
      if (-not $transientDependencyRejected) {
        throw 'Dependency custody did not detect a transient create-and-delete input.'
      }
    } finally {
      Close-CodeHangarReleaseDependencyTreeCustody -Custody $dependencyCustody
    }
    [System.IO.File]::WriteAllText($dependencyPath, 'mutable-after-close', [System.Text.UTF8Encoding]::new($false))
    if ([System.IO.File]::ReadAllText($dependencyPath) -cne 'mutable-after-close') {
      throw 'Dependency-custody A/B self-test did not permit mutation after custody closed.'
    }

    $immutableRoot = Join-Path $tempRoot 'immutable-build-input'
    [void][System.IO.Directory]::CreateDirectory($immutableRoot)
    $immutablePath = Join-Path $immutableRoot 'input.bin'
    [System.IO.File]::WriteAllText($immutablePath, 'exact immutable input', [System.Text.UTF8Encoding]::new($false))
    $immutableCustody = Open-CodeHangarImmutableBuildTreeCustody `
      -Roots @([pscustomobject]@{ Prefix = 'fixture'; Root = $immutableRoot }) `
      -Schema 'codehangar/self-test-immutable-inputs/1' `
      -Label 'The synthetic immutable build inputs'
    try {
      $transientImmutable = Join-Path $immutableRoot 'transient.bin'
      [System.IO.File]::WriteAllText($transientImmutable, 'transient', [System.Text.UTF8Encoding]::new($false))
      [System.IO.File]::Delete($transientImmutable)
      $transientImmutableRejected = $false
      try {
        [void](Assert-CodeHangarImmutableBuildTreeCustodyState `
          -Custody $immutableCustody `
          -Label 'The transient synthetic immutable build inputs')
      } catch {
        if ($_.Exception.Message -like '*changed transiently*') { $transientImmutableRejected = $true } else { throw }
      }
      if (-not $transientImmutableRejected) {
        throw 'Immutable-tree custody did not detect a transient create-and-delete input.'
      }
    } finally {
      Close-CodeHangarImmutableBuildTreeCustody -Custody $immutableCustody
    }

    $generatedInputDirectory = Join-Path $tempRoot 'generated-input-custody'
    [void][System.IO.Directory]::CreateDirectory($generatedInputDirectory)
    $generatedHookPath = Join-Path $generatedInputDirectory 'codehangar-pinned-webview2.nsh'
    $generatedOverridePath = Join-Path $generatedInputDirectory 'tauri.webview2.override.json'
    [System.IO.File]::WriteAllText($generatedHookPath, '; exact generated hook', [System.Text.UTF8Encoding]::new($false))
    [System.IO.File]::WriteAllText($generatedOverridePath, '{"bundle":{"createUpdaterArtifacts":false}}', [System.Text.UTF8Encoding]::new($false))
    $generatedInputCustody = Open-CodeHangarGeneratedPackagingInputCustody `
      -HookPath $generatedHookPath `
      -OverridePath $generatedOverridePath
    try {
      $selfTestGeneratedInputEvidence = $generatedInputCustody.Evidence
      foreach ($entry in @($generatedInputCustody.ExactFiles.Entries)) {
        $generatedMutationRejected = $false
        try {
          [System.IO.File]::WriteAllText([string]$entry.Path, "substituted-$($entry.Name)", [System.Text.UTF8Encoding]::new($false))
        } catch {
          $baseException = $_.Exception.GetBaseException()
          if ($baseException -is [System.IO.IOException] -or $baseException -is [System.UnauthorizedAccessException]) {
            $generatedMutationRejected = $true
          } else { throw }
        }
        if (-not $generatedMutationRejected) {
          throw "Generated-input custody allowed mutation of $($entry.Name)."
        }

        $generatedReplacement = Join-Path $generatedInputDirectory "$($entry.Name)-replacement.bin"
        [System.IO.File]::WriteAllText(
          $generatedReplacement,
          "replacement-$($entry.Name)",
          [System.Text.UTF8Encoding]::new($false)
        )
        $generatedSubstitutionRejected = $false
        try {
          [System.IO.File]::Copy($generatedReplacement, [string]$entry.Path, $true)
        } catch {
          $baseException = $_.Exception.GetBaseException()
          if ($baseException -is [System.IO.IOException] -or $baseException -is [System.UnauthorizedAccessException]) {
            $generatedSubstitutionRejected = $true
          } else { throw }
        }
        if (-not $generatedSubstitutionRejected) {
          throw "Generated-input custody allowed substitution of $($entry.Name)."
        }
      }
      [void](Assert-CodeHangarGeneratedPackagingInputCustodyState `
        -Custody $generatedInputCustody `
        -Label 'The generated hook and override after refused substitutions')
    } finally {
      Close-CodeHangarGeneratedPackagingInputCustody -Custody $generatedInputCustody
    }
    [System.IO.File]::WriteAllText($generatedHookPath, '; mutable only after custody closes', [System.Text.UTF8Encoding]::new($false))
    if ([System.IO.File]::ReadAllText($generatedHookPath) -cne '; mutable only after custody closes') {
      throw 'The generated-input custody A/B self-test did not permit mutation after custody closed.'
    }

    $nsisParent = Join-Path $tempRoot "code-hangar-desktop.exe"
    Write-PackagingSelfTestPe -Path $nsisParent
    $nsisBundleLocks = [System.Collections.Generic.List[System.IDisposable]]::new()
    $nsisBundleLocks.Add((Open-ReleaseArtifactReadLock -Path $nsisParent -Label "Self-test NSIS parent input"))
    $exclusiveRejected = $false
    try {
      $exclusive = [System.IO.FileStream]::new(
        $nsisParent,
        [System.IO.FileMode]::Open,
        [System.IO.FileAccess]::ReadWrite,
        [System.IO.FileShare]::None
      )
      $exclusive.Dispose()
    } catch [System.IO.IOException] {
      $exclusiveRejected = $true
    }
    if (-not $exclusiveRejected) { throw "NSIS parent read-lock self-test allowed an exclusive stamp." }
    Close-ReleaseArtifactLocks -Locks $nsisBundleLocks
    $exclusive = [System.IO.FileStream]::new(
      $nsisParent,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::ReadWrite,
      [System.IO.FileShare]::None
    )
    $exclusive.Dispose()

    $metadataManifest = [pscustomobject]@{
      length = 4
      sha256 = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
      fileVersion = "1.2.3.4"
      peMachine = "014C"
      signerSubject = "CN=Microsoft Corporation"
      signerThumbprint = "1111111111111111111111111111111111111111"
      signerIssuer = "CN=Microsoft Code Signing PCA 2024"
      timestampThumbprint = "2222222222222222222222222222222222222222"
    }
    $metadataEvidence = [pscustomobject]@{
      Length = 4
      Sha256 = $metadataManifest.sha256
      FileVersion = $metadataManifest.fileVersion
      PeMachine = $metadataManifest.peMachine
      SignerSubject = $metadataManifest.signerSubject
      SignerThumbprint = $metadataManifest.signerThumbprint
      SignerIssuer = $metadataManifest.signerIssuer
      TimestampThumbprint = $metadataManifest.timestampThumbprint
    }
    Assert-PinnedWebView2EvidenceMatchesManifest -Evidence $metadataEvidence -Manifest $metadataManifest
    foreach ($field in @("Length", "Sha256", "FileVersion", "SignerSubject", "SignerThumbprint", "SignerIssuer", "TimestampThumbprint")) {
      $originalValue = $metadataEvidence.$field
      $metadataEvidence.$field = if ($field -eq "Length") { 5 } else { "wrong" }
      $mismatchRejected = $false
      try {
        Assert-PinnedWebView2EvidenceMatchesManifest -Evidence $metadataEvidence -Manifest $metadataManifest
      } catch {
        if ($_.Exception.Message -like "Pinned WebView2 $field does not match*") { $mismatchRejected = $true } else { throw }
      }
      if (-not $mismatchRejected) { throw "$field metadata mismatch self-test did not fail closed." }
      $metadataEvidence.$field = $originalValue
    }

    $lock = Enter-WorktreePackagingLock -RepoRoot $tempRoot
    $secondLockRejected = $false
    try {
      $unexpectedLock = Enter-WorktreePackagingLock -RepoRoot $tempRoot
      $unexpectedLock.Dispose()
    } catch {
      if ($_.Exception.Message -like "Another Code Hangar packaging/preflight process*") {
        $secondLockRejected = $true
      } else {
        throw
      }
    }
    if (-not $secondLockRejected) { throw "Concurrent packaging lock self-test did not fail closed." }

    $nsisDir = Join-Path $tempRoot "nsis"
    [void][System.IO.Directory]::CreateDirectory($nsisDir)
    $localName = "Code Hangar_0.1.3_x64-setup.exe"
    $connectorName = "Code Hangar AI Connector_0.1.3_x64-setup.exe"
    $expectedName = if ($Edition -eq "Local") { $localName } else { $connectorName }
    $otherName = if ($Edition -eq "Local") { $connectorName } else { $localName }
    $expectedPath = Join-Path $nsisDir $expectedName
    $otherPath = Join-Path $nsisDir $otherName
    Write-PackagingSelfTestPe -Path $expectedPath
    Write-PackagingSelfTestPe -Path $otherPath
    Remove-EditionRawInstallers -NsisDir $nsisDir -Edition $Edition
    if (Test-Path -LiteralPath $expectedPath) { throw "Same-edition stale installer was not removed." }
    if (-not (Test-Path -LiteralPath $otherPath -PathType Leaf)) { throw "Other-edition installer was not preserved." }

    Write-PackagingSelfTestPe -Path $expectedPath
    $started = [datetime]::UtcNow
    [System.IO.File]::SetCreationTimeUtc($expectedPath, $started.AddMinutes(-10))
    [System.IO.File]::SetLastWriteTimeUtc($expectedPath, $started.AddMinutes(1))
    $staleTouchedRejected = $false
    try {
      [void](Get-ValidatedFreshInstaller -NsisDir $nsisDir -Edition $Edition -ExpectedFileName $expectedName -StartedAtUtc $started)
    } catch {
      if ($_.Exception.Message -like "*was not newly created after this run started*") {
        $staleTouchedRejected = $true
      } else {
        throw
      }
    }
    if (-not $staleTouchedRejected) { throw "Touched stale installer self-test did not fail closed." }

    Remove-Item -LiteralPath $expectedPath -Force
    $wrongName = if ($Edition -eq "Local") { "Code Hangar_9.9.9_x64-setup.exe" } else { "Code Hangar AI Connector_9.9.9_x64-setup.exe" }
    $wrongPath = Join-Path $nsisDir $wrongName
    Write-PackagingSelfTestPe -Path $wrongPath
    $wrongNameRejected = $false
    try {
      [void](Get-ValidatedFreshInstaller -NsisDir $nsisDir -Edition $Edition -ExpectedFileName $expectedName -StartedAtUtc ([datetime]::UtcNow.AddSeconds(-5)))
    } catch {
      if ($_.Exception.Message -like "*filename is not the exact version-bound name*") {
        $wrongNameRejected = $true
      } else {
        throw
      }
    }
    if (-not $wrongNameRejected) { throw "Wrong-version installer filename self-test did not fail closed." }

    Remove-Item -LiteralPath $wrongPath -Force
    # Use a new output directory for the positive case. NTFS filename tunnelling
    # can deliberately preserve an old CreationTime when the same name is
    # deleted and recreated quickly; production treats that ambiguity as a
    # fail-closed result rather than weakening the stale-file gate.
    $positiveDir = Join-Path $tempRoot "nsis-positive"
    [void][System.IO.Directory]::CreateDirectory($positiveDir)
    $positivePath = Join-Path $positiveDir $expectedName
    $positiveStart = [datetime]::UtcNow.AddSeconds(-5)
    Write-PackagingSelfTestPe -Path $positivePath
    $validated = Get-ValidatedFreshInstaller -NsisDir $positiveDir -Edition $Edition -ExpectedFileName $expectedName -StartedAtUtc $positiveStart
    if ([string]::IsNullOrWhiteSpace($validated.Sha256)) { throw "Fresh installer self-test did not produce SHA-256." }
    $unsignedHold = Assert-RawUnsignedHoldInstaller -Path $validated.Path -ExpectedSha256 $validated.Sha256
    if ($unsignedHold.Sha256 -cne $validated.Sha256) { throw "The unsigned installer self-test changed installer evidence." }

    $publicBlobBytes = [byte[]]::new(24 + 3 + 384)
    [System.BitConverter]::GetBytes([uint32]0x31415352).CopyTo($publicBlobBytes, 0)
    [System.BitConverter]::GetBytes([uint32]3072).CopyTo($publicBlobBytes, 4)
    [System.BitConverter]::GetBytes([uint32]3).CopyTo($publicBlobBytes, 8)
    [System.BitConverter]::GetBytes([uint32]384).CopyTo($publicBlobBytes, 12)
    $publicBlobBytes[24] = 1
    $publicBlobBytes[25] = 0
    $publicBlobBytes[26] = 1
    for ($index = 27; $index -lt $publicBlobBytes.Length; $index++) { $publicBlobBytes[$index] = 0xAB }
    $publicBlob = Assert-ReleaseRootPublicBlobHex -Value (([System.BitConverter]::ToString($publicBlobBytes)).Replace('-', ''))
    $invalidBlobRejected = $false
    try {
      [void](Assert-ReleaseRootPublicBlobHex -Value ('AB' * 32))
    } catch {
      if ($_.Exception.Message -like "*-ReleaseRootPublicBlobHex must be a bounded*") { $invalidBlobRejected = $true } else { throw }
    }
    if (-not $invalidBlobRejected) { throw "Undersized release-root public blob self-test did not fail closed." }

    # Source binding: only a clean worktree at a real commit may be packaged.
    $cleanHead = ('0f' * 20)
    if ((Assert-CodeHangarCleanSourceState -Head "$($cleanHead.ToUpperInvariant())`n" -HeadExitCode 0 -Porcelain @() -StatusExitCode 0 -Label "Self-test") -cne $cleanHead) {
      throw "Clean source-state self-test did not return the lowercase HEAD commit."
    }
    foreach ($dirty in @(
        @{ Head = $cleanHead; HeadExit = 0; Porcelain = @(" M scripts/x.ps1"); StatusExit = 0; Pattern = "*uncommitted or untracked change*" },
        @{ Head = $cleanHead; HeadExit = 0; Porcelain = @("?? new-file.txt"); StatusExit = 0; Pattern = "*uncommitted or untracked change*" },
        @{ Head = $cleanHead; HeadExit = 0; Porcelain = @(); StatusExit = 128; Pattern = "*couldn't check the worktree*" },
        @{ Head = ""; HeadExit = 128; Porcelain = @(); StatusExit = 0; Pattern = "*couldn't read the current commit*" },
        @{ Head = "HEAD"; HeadExit = 0; Porcelain = @(); StatusExit = 0; Pattern = "*couldn't read the current commit*" }
      )) {
      $dirtyRejected = $false
      try {
        [void](Assert-CodeHangarCleanSourceState -Head $dirty.Head -HeadExitCode $dirty.HeadExit -Porcelain $dirty.Porcelain -StatusExitCode $dirty.StatusExit -Label "Self-test")
      } catch {
        if ($_.Exception.Message -like $dirty.Pattern) { $dirtyRejected = $true } else { throw }
      }
      if (-not $dirtyRejected) { throw "Source-state self-test accepted an unclean state: $($dirty.Porcelain -join ', ') / $($dirty.Head)" }
    }
    $gitFixture = Join-Path $tempRoot "source-state-repo"
    [void][System.IO.Directory]::CreateDirectory($gitFixture)
    [void][System.IO.Directory]::CreateDirectory((Join-Path $gitFixture '.git'))
    $gitInit = Invoke-CodeHangarGit -RepoRoot $gitFixture -GitExecutable $script:CodeHangarReleaseToolchain.Git -Arguments @('init', '-q')
    if ($gitInit.ExitCode -ne 0) { throw "Source-state self-test couldn't create a local git fixture." }
    $unbornRejected = $false
    try { [void](Get-CodeHangarCleanSourceCommit -RepoRoot $gitFixture -Label "Self-test") }
    catch { if ($_.Exception.Message -like "*couldn't read the current commit*") { $unbornRejected = $true } else { throw } }
    if (-not $unbornRejected) { throw "Source-state self-test accepted a repository without a commit." }
    [System.IO.File]::WriteAllText((Join-Path $gitFixture "tracked.txt"), "tracked")
    $gitAdd = Invoke-CodeHangarGit -RepoRoot $gitFixture -GitExecutable $script:CodeHangarReleaseToolchain.Git -Arguments @('add', '--', 'tracked.txt')
    if ($gitAdd.ExitCode -ne 0) { throw "Source-state self-test couldn't stage its local git fixture." }
    $gitCommit = Invoke-CodeHangarGit -RepoRoot $gitFixture -GitExecutable $script:CodeHangarReleaseToolchain.Git -Arguments @(
      '-c', 'user.name=selftest', '-c', 'user.email=selftest@example.invalid', 'commit', '-q', '-m', 'selftest'
    )
    if ($gitCommit.ExitCode -ne 0) { throw "Source-state self-test couldn't commit to its local git fixture." }
    $gitHead = Invoke-CodeHangarGit -RepoRoot $gitFixture -GitExecutable $script:CodeHangarReleaseToolchain.Git -Arguments @('rev-parse', '--verify', 'HEAD')
    if ($gitHead.ExitCode -ne 0) { throw "Source-state self-test couldn't read its local git fixture." }
    $fixtureHead = $gitHead.Stdout.Trim().ToLowerInvariant()
    if ((Get-CodeHangarCleanSourceCommit -RepoRoot $gitFixture -Label "Self-test") -cne $fixtureHead) {
      throw "Source-state self-test did not return the clean fixture's HEAD."
    }
    foreach ($change in @(
        @{ Path = "untracked\nested.txt"; Undo = { Remove-Item -LiteralPath (Join-Path $gitFixture "untracked") -Recurse -Force } },
        @{ Path = "tracked.txt"; Undo = { [System.IO.File]::WriteAllText((Join-Path $gitFixture "tracked.txt"), "tracked") } }
      )) {
      $changePath = Join-Path $gitFixture $change.Path
      [void][System.IO.Directory]::CreateDirectory((Split-Path -Parent $changePath))
      [System.IO.File]::WriteAllText($changePath, "changed")
      $changeRejected = $false
      try { [void](Get-CodeHangarCleanSourceCommit -RepoRoot $gitFixture -Label "Self-test") }
      catch { if ($_.Exception.Message -like "*uncommitted or untracked change*") { $changeRejected = $true } else { throw } }
      if (-not $changeRejected) { throw "Source-state self-test accepted a worktree with $($change.Path) changed." }
      & $change.Undo
    }
    if ((Get-CodeHangarCleanSourceCommit -RepoRoot $gitFixture -Label "Self-test") -cne $fixtureHead) {
      throw "Source-state self-test fixture did not return to clean."
    }

    $signingDir = Join-Path $tempRoot "signing-preparation"
    [void][System.IO.Directory]::CreateDirectory($signingDir)
    $preparedPaths = @{
      Parent = Join-Path $signingDir "code-hangar-desktop.exe"
      Helper = Join-Path $signingDir "code-hangar-elevated.exe"
      Verifier = Join-Path $signingDir "code-hangar-release-verify.exe"
      Mcp = Join-Path $signingDir "code-hangar-mcp.exe"
      Cli = Join-Path $signingDir "code-hangar.exe"
    }
    foreach ($path in $preparedPaths.Values) { Write-PackagingSelfTestPe -Path $path }
    # Make every synthetic PE byte-distinct while preserving its PE header.
    [System.IO.File]::AppendAllText($preparedPaths.Parent, "parent")
    [System.IO.File]::AppendAllText($preparedPaths.Helper, "helper")
    [System.IO.File]::AppendAllText($preparedPaths.Verifier, "verifier")
    [System.IO.File]::AppendAllText($preparedPaths.Mcp, "mcp")
    [System.IO.File]::AppendAllText($preparedPaths.Cli, "cli")
    $preparedParent = Get-StableReleaseArtifactEvidence -Path $preparedPaths.Parent -Label "Self-test parent" -RequirePe
    $preparedHelper = Get-StableReleaseArtifactEvidence -Path $preparedPaths.Helper -Label "Self-test helper" -RequirePe
    $preparedVerifier = Get-StableReleaseArtifactEvidence -Path $preparedPaths.Verifier -Label "Self-test verifier" -RequirePe
    $preparedMcp = if ($Edition -eq "Connector") {
      Get-StableReleaseArtifactEvidence -Path $preparedPaths.Mcp -Label "Self-test MCP" -RequirePe
    } else {
      Remove-Item -LiteralPath $preparedPaths.Mcp -Force
      $null
    }
    $preparedCli = if ($Edition -eq "Connector") {
      Get-StableReleaseArtifactEvidence -Path $preparedPaths.Cli -Label "Self-test CLI" -RequirePe
    } else {
      Remove-Item -LiteralPath $preparedPaths.Cli -Force
      $null
    }
    $selfTestSourceCommit = ('ab' * 20)
    $selfTestSourceTree = ('cd' * 20)
    $preparedJevLive = $null
    if ($Edition -eq 'Connector') {
      $jevLiveFixture = Join-Path $tempRoot 'synthetic-jev-live-evidence'
      [void][System.IO.Directory]::CreateDirectory($jevLiveFixture)
      $jevLiveReceiptSource = Join-Path $jevLiveFixture $script:CodeHangarJevLiveReceiptFileName
      $jevLiveLogSource = Join-Path $jevLiveFixture $script:CodeHangarJevLiveLogFileName
      $jevPolicy = [ordered]@{
        source = 'exact tracked-file snapshot copied from held read locks'
        workingDirectory = 'new isolated directory outside the source snapshot'
        cargoHome = 'new isolated directory with generated locked configuration'
        cargoInputs = 'Cargo.lock checksum-bound crate archives and sparse index copied under read locks; offline only'
        target = 'new isolated target directory'
        rustc = 'exact hash-bound executable'
        rustcWrapper = 'disabled by explicit child environment'
        cargoConfigs = 'generated exact files held under read locks'
      }
      $jevBuild = [ordered]@{
        schema = 'codehangar/jev-isolated-build/1'
        sourceMode = 'tracked-snapshot-copy'
        sourceSnapshotSha256 = ('11' * 32)
        sourceFileCount = [long]4
        cargoHomeMode = 'isolated-config-home'
        cargoConfigState = 'absent'
        cargoConfigSearchSha256 = ('12' * 32)
        cargoConfigSearchCount = [long]8
        cargoConfigPolicySha256 = Get-StringSha256 -Value ($jevPolicy | ConvertTo-Json -Compress)
        generatedCargoConfigCount = [long]6
        bootstrapCargoSha256 = ('21' * 32)
        bootstrapRustcSha256 = ('22' * 32)
        cargoSha256 = ('23' * 32)
        cargoVersionSha256 = ('24' * 32)
        rustcSha256 = ('25' * 32)
        rustcVersionSha256 = ('26' * 32)
        sourceCargoHomePathSha256 = ('31' * 32)
        rustupHomePathSha256 = ('32' * 32)
        rustupSysrootPathSha256 = ('33' * 32)
        cargoRegistryCachePathSha256 = ('34' * 32)
        cargoRegistryIndexPathSha256 = ('35' * 32)
        cargoInputFileSetSha256 = ('41' * 32)
        cargoInputFileCount = [long]17
        cargoInputReadLockCount = [long]17
        toolchainFileSetSha256 = ('42' * 32)
        toolchainFileCount = [long]19
        toolchainReadLockCount = [long]19
        exactSysrootTools = $true
        cargoInputsLocked = $true
        cargoInputsCopiedToIsolatedHome = $true
        toolchainFilesLocked = $true
        isolatedTarget = $true
        cargoConfigsLocked = $true
        sourceVerifiedAfterBuild = $true
      }
      $jevBuild.contractSha256 = Get-StringSha256 -Value ($jevBuild | ConvertTo-Json -Compress)
      $jevReceipt = [ordered]@{
        schema = 'codehangar/jev-live-smoke-receipt/4'
        source = [ordered]@{
          head = $selfTestSourceCommit
          tree = $selfTestSourceTree
          branch = 'self-test'
          trackedFilesSha256 = ('11' * 32)
          trackedFileCount = [long]4
          readLockCount = [long]4
          readLocksHeldThroughout = $true
        }
        validationReceipt = [ordered]@{
          path = 'validation-receipt.json'
          bytes = [long]1
          sha256 = ('51' * 32)
          schema = 'codehangar/qa-validation-receipt/3'
          expectedSha256 = ('51' * 32)
          expectedHashMatchedBeforeBuildAndNetwork = $true
          readLockHeldThroughReceiptPublication = $true
        }
        artifacts = [ordered]@{
          script = [ordered]@{ path = 'scripts/run-jev-live-smoke.ps1'; bytes = [long]1; sha256 = ('52' * 32) }
          example = [ordered]@{ path = 'crates/hangar-ai/examples/jev_typesafe_smoke.rs'; bytes = [long]1; sha256 = ('53' * 32) }
          executable = [ordered]@{ path = 'target/jev.exe'; bytes = [long]1; sha256 = ('54' * 32) }
          tools = [ordered]@{
            pwsh = [ordered]@{ name = 'pwsh.exe'; bytes = [long]1; sha256 = ('55' * 32) }
            git = [ordered]@{ name = 'git.exe'; bytes = [long]1; sha256 = ('56' * 32) }
            cargo = [ordered]@{ name = 'cargo.exe'; bytes = [long]1; sha256 = ('23' * 32) }
            rustc = [ordered]@{ name = 'rustc.exe'; bytes = [long]1; sha256 = ('25' * 32) }
          }
        }
        build = $jevBuild
        execution = [ordered]@{ offlineBuild = $true; strictChildEnvironment = $true; timeoutSeconds = [long]30; toolTrustBoundary = 'synthetic self-test' }
        evidence = [ordered]@{ log = [ordered]@{}; validated = [ordered]@{ schema = 'codehangar/jev-live-smoke/2'; provider = 'typesafe'; endpoint = 'https://api.typesafe.ai/v1/systemone'; requestedModel = 'jev-latest' } }
      }
      $validJevReceiptBytes = [System.Text.UTF8Encoding]::new($false).GetBytes(($jevReceipt | ConvertTo-Json -Depth 12 -Compress))
      [System.IO.File]::WriteAllBytes($jevLiveReceiptSource, $validJevReceiptBytes)
      $jevReceiptStream = [System.IO.FileStream]::new($jevLiveReceiptSource, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read)
      try {
        $validJevContract = Assert-CodeHangarJevLiveReceiptBuildContract `
          -ReceiptStream $jevReceiptStream `
          -ExpectedSourceCommit $selfTestSourceCommit `
          -ExpectedSourceTree $selfTestSourceTree
        if ([string]$validJevContract.Provider -cne 'typesafe') {
          throw 'The packaging consumer did not read the TypeSafe provider from the JEV live receipt.'
        }
      } finally {
        $jevReceiptStream.Dispose()
      }

      $jevReceipt.artifacts.tools.cargo.sha256 = ('21' * 32)
      [System.IO.File]::WriteAllText($jevLiveReceiptSource, ($jevReceipt | ConvertTo-Json -Depth 12 -Compress), [System.Text.UTF8Encoding]::new($false))
      $bootstrapShimMismatchRejected = $false
      $jevReceiptStream = [System.IO.FileStream]::new($jevLiveReceiptSource, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read)
      try {
        try {
          [void](Assert-CodeHangarJevLiveReceiptBuildContract -ReceiptStream $jevReceiptStream -ExpectedSourceCommit $selfTestSourceCommit -ExpectedSourceTree $selfTestSourceTree)
        } catch {
          if ($_.Exception.Message -like '*isolated build contract is semantically invalid*') { $bootstrapShimMismatchRejected = $true } else { throw }
        }
      } finally { $jevReceiptStream.Dispose() }
      if (-not $bootstrapShimMismatchRejected) {
        throw 'The packaging consumer accepted a JEV live receipt whose tools.cargo matched bootstrapCargoSha256 instead of sysroot cargoSha256.'
      }
      $jevReceipt.artifacts.tools.cargo.sha256 = ('23' * 32)

      foreach ($providerCase in @(
          [pscustomobject]@{ Field = 'provider'; Invalid = 'elsewhere'; Restore = 'typesafe'; Pattern = '*unknown provider*' },
          [pscustomobject]@{ Field = 'provider'; Invalid = 'openrouter'; Restore = 'typesafe'; Pattern = '*does not match its provider*' },
          [pscustomobject]@{ Field = 'endpoint'; Invalid = 'https://openrouter.ai/api/alpha/decisions'; Restore = 'https://api.typesafe.ai/v1/systemone'; Pattern = '*does not match its provider*' },
          [pscustomobject]@{ Field = 'requestedModel'; Invalid = '~typesafe/jev-latest'; Restore = 'jev-latest'; Pattern = '*does not match its provider*' }
        )) {
        $jevReceipt.evidence.validated[[string]$providerCase.Field] = $providerCase.Invalid
        [System.IO.File]::WriteAllText($jevLiveReceiptSource, ($jevReceipt | ConvertTo-Json -Depth 12 -Compress), [System.Text.UTF8Encoding]::new($false))
        $invalidProviderRejected = $false
        $jevReceiptStream = [System.IO.FileStream]::new($jevLiveReceiptSource, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read)
        try {
          try {
            [void](Assert-CodeHangarJevLiveReceiptBuildContract -ReceiptStream $jevReceiptStream -ExpectedSourceCommit $selfTestSourceCommit -ExpectedSourceTree $selfTestSourceTree)
          } catch {
            if ($_.Exception.Message -like $providerCase.Pattern) { $invalidProviderRejected = $true } else { throw }
          }
        } finally { $jevReceiptStream.Dispose() }
        if (-not $invalidProviderRejected) {
          throw "The packaging consumer accepted an inconsistent JEV live provider field $($providerCase.Field)."
        }
        $jevReceipt.evidence.validated[[string]$providerCase.Field] = $providerCase.Restore
      }

      $jevReceipt.schema = 'codehangar/jev-live-smoke-receipt/3'
      [System.IO.File]::WriteAllText($jevLiveReceiptSource, ($jevReceipt | ConvertTo-Json -Depth 12 -Compress), [System.Text.UTF8Encoding]::new($false))
      $legacyJevRejected = $false
      $jevReceiptStream = [System.IO.FileStream]::new($jevLiveReceiptSource, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read)
      try {
        try {
          [void](Assert-CodeHangarJevLiveReceiptBuildContract -ReceiptStream $jevReceiptStream -ExpectedSourceCommit $selfTestSourceCommit -ExpectedSourceTree $selfTestSourceTree)
        } catch {
          if ($_.Exception.Message -like '*must use current schema*') { $legacyJevRejected = $true } else { throw }
        }
      } finally { $jevReceiptStream.Dispose() }
      if (-not $legacyJevRejected) { throw 'The packaging consumer accepted a legacy JEV live receipt /3.' }

      $jevReceipt.schema = 'codehangar/jev-live-smoke-receipt/4'
      foreach ($validationCustodyCase in @(
          [pscustomobject]@{ Field = 'schema'; Invalid = 'codehangar/qa-validation-receipt/2'; Restore = 'codehangar/qa-validation-receipt/3' },
          [pscustomobject]@{ Field = 'expectedSha256'; Invalid = ('52' * 32); Restore = ('51' * 32) },
          [pscustomobject]@{ Field = 'expectedHashMatchedBeforeBuildAndNetwork'; Invalid = $false; Restore = $true },
          [pscustomobject]@{ Field = 'readLockHeldThroughReceiptPublication'; Invalid = $false; Restore = $true }
        )) {
        $jevReceipt.validationReceipt[[string]$validationCustodyCase.Field] = $validationCustodyCase.Invalid
        [System.IO.File]::WriteAllText($jevLiveReceiptSource, ($jevReceipt | ConvertTo-Json -Depth 12 -Compress), [System.Text.UTF8Encoding]::new($false))
        $invalidValidationCustodyRejected = $false
        $jevReceiptStream = [System.IO.FileStream]::new($jevLiveReceiptSource, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read)
        try {
          try {
            [void](Assert-CodeHangarJevLiveReceiptBuildContract -ReceiptStream $jevReceiptStream -ExpectedSourceCommit $selfTestSourceCommit -ExpectedSourceTree $selfTestSourceTree)
          } catch {
            if ($_.Exception.Message -like '*validation-receipt custody evidence is invalid*') {
              $invalidValidationCustodyRejected = $true
            } else { throw }
          }
        } finally { $jevReceiptStream.Dispose() }
        if (-not $invalidValidationCustodyRejected) {
          throw "The packaging consumer accepted invalid JEV validation-receipt custody field $($validationCustodyCase.Field)."
        }
        $jevReceipt.validationReceipt[[string]$validationCustodyCase.Field] = $validationCustodyCase.Restore
      }

      $jevBuild.generatedCargoConfigCount = [long]5
      [System.IO.File]::WriteAllText($jevLiveReceiptSource, ($jevReceipt | ConvertTo-Json -Depth 12 -Compress), [System.Text.UTF8Encoding]::new($false))
      $invalidJevBuildRejected = $false
      $jevReceiptStream = [System.IO.FileStream]::new($jevLiveReceiptSource, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read)
      try {
        try {
          [void](Assert-CodeHangarJevLiveReceiptBuildContract -ReceiptStream $jevReceiptStream -ExpectedSourceCommit $selfTestSourceCommit -ExpectedSourceTree $selfTestSourceTree)
        } catch {
          if ($_.Exception.Message -like '*build contract is semantically invalid*') { $invalidJevBuildRejected = $true } else { throw }
        }
      } finally { $jevReceiptStream.Dispose() }
      if (-not $invalidJevBuildRejected) { throw 'The packaging consumer accepted invalid JEV isolated-build semantics.' }

      $jevBuild.generatedCargoConfigCount = [long]6
      $jevBuild.contractSha256 = ('ff' * 32)
      [System.IO.File]::WriteAllText($jevLiveReceiptSource, ($jevReceipt | ConvertTo-Json -Depth 12 -Compress), [System.Text.UTF8Encoding]::new($false))
      $invalidJevContractRejected = $false
      $jevReceiptStream = [System.IO.FileStream]::new($jevLiveReceiptSource, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read)
      try {
        try {
          [void](Assert-CodeHangarJevLiveReceiptBuildContract -ReceiptStream $jevReceiptStream -ExpectedSourceCommit $selfTestSourceCommit -ExpectedSourceTree $selfTestSourceTree)
        } catch {
          if ($_.Exception.Message -like '*contract SHA-256 is invalid*') { $invalidJevContractRejected = $true } else { throw }
        }
      } finally { $jevReceiptStream.Dispose() }
      if (-not $invalidJevContractRejected) { throw 'The packaging consumer accepted a forged JEV isolated-build contract hash.' }
      [System.IO.File]::WriteAllBytes($jevLiveReceiptSource, $validJevReceiptBytes)
      [System.IO.File]::WriteAllText($jevLiveLogSource, '{"schema":"codehangar/jev-live-smoke/2","synthetic":true}', [System.Text.UTF8Encoding]::new($false))
      $jevLiveReceiptSourceEvidence = Get-StableReleaseArtifactEvidence -Path $jevLiveReceiptSource -Label 'Synthetic JEV live receipt source'
      $jevLiveLogSourceEvidence = Get-StableReleaseArtifactEvidence -Path $jevLiveLogSource -Label 'Synthetic JEV live smoke log source'
      $preparedJevLive = [pscustomobject]@{
        Receipt = Set-NewExactReleaseArtifact `
          -SourcePath $jevLiveReceiptSource `
          -DestinationPath (Join-Path $signingDir $script:CodeHangarJevLiveReceiptFileName) `
          -Label 'Synthetic prepared JEV live receipt' `
          -ExpectedSha256 $jevLiveReceiptSourceEvidence.Sha256
        Log = Set-NewExactReleaseArtifact `
          -SourcePath $jevLiveLogSource `
          -DestinationPath (Join-Path $signingDir $script:CodeHangarJevLiveLogFileName) `
          -Label 'Synthetic prepared JEV live smoke log' `
          -ExpectedSha256 $jevLiveLogSourceEvidence.Sha256
      }
    } elseif ((Test-Path -LiteralPath (Join-Path $signingDir $script:CodeHangarJevLiveReceiptFileName)) -or
              (Test-Path -LiteralPath (Join-Path $signingDir $script:CodeHangarJevLiveLogFileName))) {
      throw 'Local signing self-test unexpectedly created JEV live evidence.'
    }
    $frontendSource = Join-Path $tempRoot "prepared-frontend-source"
    [void][System.IO.Directory]::CreateDirectory((Join-Path $frontendSource "assets"))
    [System.IO.File]::WriteAllText((Join-Path $frontendSource "index.html"), "<html>$Edition prepared frontend</html>", [System.Text.UTF8Encoding]::new($false))
    [System.IO.File]::WriteAllText((Join-Path $frontendSource "assets\edition-marker.txt"), "$Edition-only-marker", [System.Text.UTF8Encoding]::new($false))
    $frontendSnapshot = New-CodeHangarFrontendSnapshot `
      -SigningDirectory $signingDir `
      -Edition $Edition `
      -FrontendDistPath $frontendSource
    $intelligenceFixture = Join-Path $signingDir "intelligence"
    [void][System.IO.Directory]::CreateDirectory($intelligenceFixture)
    [System.IO.File]::WriteAllText((Join-Path $intelligenceFixture "synthetic-worker"), "synthetic-only")
    $intelligenceEvidence = Get-CanonicalReleaseTreeEvidence -Root $intelligenceFixture -Schema $script:IntelligenceTreeSchema -Label "Synthetic intelligence"
    $mixedPipelineRejected = $false
    try { [void](Assert-IntelligenceSnapshot -SigningDirectory $signingDir -Evidence @('validator diagnostic', $intelligenceEvidence)) }
    catch {
      if ($_.Exception.Message -like 'Intelligence receipt has unexpected or missing fields*') { $mixedPipelineRejected = $true } else { throw }
    }
    if (-not $mixedPipelineRejected) { throw 'Validator stdout contaminated the receipt evidence.' }
    $cargoLockHash = ('12' * 32)
    $bundleContractHash = ('78' * 32)
    $selfTestBuildInputEvidenceBody = [ordered]@{
      schema = 'codehangar/release-build-inputs/3'
      cargo_home_mode = 'isolated-lockfile-materialized'
      cargo_config_state = 'absent-continuously-watched'
      target_mode = 'fresh-random-source-snapshot'
      runtime_closure_file_count = [long]8
      runtime_closure_sha256 = ('14' * 32)
      npm_runtime_file_count = [long]4
      npm_runtime_sha256 = ('15' * 32)
      source_cargo_home_path_sha256 = ('01' * 32)
      cargo_cache_file_count = [long]1
      cargo_cache_sha256 = ('02' * 32)
      cargo_index_file_count = [long]1
      cargo_index_sha256 = ('03' * 32)
      cargo_source_file_count = [long]1
      cargo_source_sha256 = ('04' * 32)
      dependency_file_count = [long]1
      dependency_sha256 = ('05' * 32)
      npm_config_sha256 = ('06' * 32)
      rust_sysroot_path_sha256 = ('07' * 32)
      rust_sysroot_file_count = [long]1
      rust_sysroot_sha256 = ('08' * 32)
      msvc_root_path_sha256 = ('09' * 32)
      msvc_file_count = [long]1
      msvc_sha256 = ('0a' * 32)
      windows_sdk_root_path_sha256 = ('0b' * 32)
      windows_sdk_version = '10.0.26100.0'
      windows_sdk_file_count = [long]1
      windows_sdk_sha256 = ('0c' * 32)
      nsis_file_count = [long]1
      nsis_sha256 = ('0d' * 32)
      compiler_sha256 = ('0e' * 32)
      linker_sha256 = ('0f' * 32)
      librarian_sha256 = ('10' * 32)
      resource_compiler_sha256 = ('11' * 32)
      manifest_tool_sha256 = ('12' * 32)
      environment_sha256 = ('13' * 32)
    }
    $selfTestBuildInputEvidenceBody.contract_sha256 = Get-StringSha256 -Value (
      $selfTestBuildInputEvidenceBody | ConvertTo-Json -Compress
    )
    $selfTestBuildInputEvidence = [pscustomobject]$selfTestBuildInputEvidenceBody
    [void](Assert-CodeHangarBuildInputEvidence `
      -Evidence $selfTestBuildInputEvidence `
      -Label 'The synthetic release build inputs')
    $selfTestReceipt = Write-CodeHangarSigningReceipt `
      -SigningDirectory $signingDir `
      -Edition $Edition `
      -Version "0.1.3" `
      -TargetTriple "x86_64-pc-windows-msvc" `
      -PublicBlobHex $publicBlob `
      -CargoLockSha256 $cargoLockHash `
      -BundleContractSha256 $bundleContractHash `
      -SourceCommit $selfTestSourceCommit `
      -ToolchainEvidence $script:CodeHangarReleaseToolchain.Evidence `
      -BuildInputEvidence $selfTestBuildInputEvidence `
      -GeneratedPackagingInputEvidence $selfTestGeneratedInputEvidence `
      -ParentEvidence $preparedParent `
      -HelperEvidence $preparedHelper `
      -VerifierEvidence $preparedVerifier `
      -FrontendSnapshot $frontendSnapshot `
      -IntelligenceEvidence $intelligenceEvidence `
      -McpEvidence $preparedMcp `
      -CliEvidence $preparedCli `
      -JevLiveReceiptEvidence $(if ($null -ne $preparedJevLive) { $preparedJevLive.Receipt } else { $null }) `
      -JevLiveLogEvidence $(if ($null -ne $preparedJevLive) { $preparedJevLive.Log } else { $null })
    $receiptValidationArgs = @{
      SigningDirectory = $signingDir
      Edition = $Edition
      ExpectedVersion = "0.1.3"
      ExpectedTargetTriple = "x86_64-pc-windows-msvc"
      ExpectedPublicBlobHex = $publicBlob
      ExpectedCargoLockSha256 = $cargoLockHash
      ExpectedBundleContractSha256 = $bundleContractHash
      ExpectedReceiptSha256 = $selfTestReceipt.Sha256
      ExpectedSourceCommit = $selfTestSourceCommit
      ExpectedToolchainEvidence = $script:CodeHangarReleaseToolchain.Evidence
      ExpectedBuildInputEvidence = $selfTestBuildInputEvidence
    }
    $validatedReceipt = Read-AndValidateCodeHangarSigningReceipt @receiptValidationArgs
    if ([string]$validatedReceipt.Receipt.generated_packaging_inputs.contract_sha256 -cne
        [string]$selfTestGeneratedInputEvidence.contract_sha256) {
      throw 'The signing receipt did not bind the exact generated packaging input contract.'
    }
    if ([string]$validatedReceipt.Receipt.build_inputs.contract_sha256 -cne
        [string]$selfTestBuildInputEvidence.contract_sha256) {
      throw 'The signing receipt did not bind the exact dependency, Cargo, Rust, native and NSIS input contract.'
    }
    $forgedGeneratedInputEvidence = ($selfTestGeneratedInputEvidence | ConvertTo-Json -Depth 5 -Compress | ConvertFrom-Json)
    $forgedGeneratedInputEvidence.nsis_hook.sha256 = ('ff' * 32)
    $forgedGeneratedInputRejected = $false
    try {
      [void](Assert-CodeHangarGeneratedPackagingInputEvidence `
        -Evidence $forgedGeneratedInputEvidence `
        -Label 'The forged generated packaging input evidence')
    } catch {
      if ($_.Exception.Message -like '*contract hash is invalid*') { $forgedGeneratedInputRejected = $true } else { throw }
    }
    if (-not $forgedGeneratedInputRejected) {
      throw 'The generated packaging input receipt contract accepted forged file evidence.'
    }
    $intelligenceTestPath = Join-Path $intelligenceFixture "synthetic-worker"
    [System.IO.File]::WriteAllText($intelligenceTestPath, "tampered")
    $intelligenceTamperRejected = $false
    try { [void](Read-AndValidateCodeHangarSigningReceipt @receiptValidationArgs) }
    catch {
      if ($_.Exception.Message -like '*Intelligence snapshot no longer matches*') { $intelligenceTamperRejected = $true } else { throw }
    }
    if (-not $intelligenceTamperRejected) { throw 'Tampered intelligence resources were accepted.' }
    [System.IO.File]::WriteAllText($intelligenceTestPath, "synthetic-only")
    foreach ($artifactCheck in @(
        @{ Name = "parent"; Evidence = $preparedParent },
        @{ Name = "helper"; Evidence = $preparedHelper },
        @{ Name = "verifier"; Evidence = $preparedVerifier }
      )) {
      $artifact = $validatedReceipt.Receipt.artifacts.($artifactCheck.Name)
      if ([long]$artifact.length -ne [long]$artifactCheck.Evidence.Length -or
          [string]$artifact.sha256 -cne [string]$artifactCheck.Evidence.Sha256) {
        throw "Signing receipt did not bind the exact prepared $($artifactCheck.Name) evidence."
      }
    }
    if ($Edition -eq "Connector" -and
        ([long]$validatedReceipt.Receipt.artifacts.mcp.length -ne [long]$preparedMcp.Length -or
         [string]$validatedReceipt.Receipt.artifacts.mcp.sha256 -cne [string]$preparedMcp.Sha256)) {
      throw "Connector signing receipt did not bind the exact prepared MCP evidence."
    }
    if ($Edition -eq "Connector" -and
        ([long]$validatedReceipt.Receipt.artifacts.cli.length -ne [long]$preparedCli.Length -or
         [string]$validatedReceipt.Receipt.artifacts.cli.sha256 -cne [string]$preparedCli.Sha256 -or
         [string]$validatedReceipt.Receipt.artifacts.cli.authenticode_image_sha256 -cnotmatch '^[0-9a-f]{64}$')) {
      throw "Connector signing receipt did not bind the exact prepared CLI evidence and Authenticode image digest."
    }
    if ($Edition -eq 'Local' -and
        @($validatedReceipt.Receipt.artifacts.PSObject.Properties.Name | Where-Object { $_ -ceq 'cli' }).Count -ne 0) {
      throw 'Local signing receipt contained Connector CLI evidence.'
    }
    if ($Edition -eq 'Connector') {
      foreach ($jevArtifact in @(
          @{ Name = 'jev_live_receipt'; Evidence = $preparedJevLive.Receipt },
          @{ Name = 'jev_live_log'; Evidence = $preparedJevLive.Log }
        )) {
        $artifact = $validatedReceipt.Receipt.artifacts.($jevArtifact.Name)
        if ([long]$artifact.length -ne [long]$jevArtifact.Evidence.Length -or
            [string]$artifact.sha256 -cne [string]$jevArtifact.Evidence.Sha256) {
          throw "Connector signing receipt did not bind the exact $($jevArtifact.Name) evidence."
        }
      }
    } elseif (@($validatedReceipt.Receipt.artifacts.PSObject.Properties.Name | Where-Object { $_ -like 'jev_live_*' }).Count -ne 0) {
      throw 'Local signing receipt contained JEV live evidence.'
    }
    if ([string]$validatedReceipt.Receipt.artifacts.parent.authenticode_image_sha256 -cnotmatch '^[0-9a-f]{64}$' -or
        [string]$validatedReceipt.Receipt.artifacts.helper.authenticode_image_sha256 -cnotmatch '^[0-9a-f]{64}$') {
      throw "Signing receipt did not bind prepared Authenticode image digests."
    }
    if ($validatedReceipt.Frontend.Tree.Count -ne $frontendSnapshot.Tree.Count -or
        $validatedReceipt.Frontend.Tree.Sha256 -cne $frontendSnapshot.Tree.Sha256) {
      throw "Signing receipt did not bind the exact prepared frontend snapshot tree."
    }

    $expectedReleaseId = Get-CodeHangarReceiptBoundReleaseId -Edition $Edition -SigningReceiptSha256 $selfTestReceipt.Sha256
    $caseNormalizedReleaseId = Get-CodeHangarReceiptBoundReleaseId -Edition $Edition.ToLowerInvariant() -SigningReceiptSha256 $selfTestReceipt.Sha256
    $otherEdition = if ($Edition -eq "Local") { "Connector" } else { "Local" }
    $otherReleaseId = Get-CodeHangarReceiptBoundReleaseId -Edition $otherEdition -SigningReceiptSha256 $selfTestReceipt.Sha256
    if ($expectedReleaseId -cnotmatch '^[0-9a-f]{64}$' -or
        $expectedReleaseId -cne $caseNormalizedReleaseId -or
        $expectedReleaseId -ceq $otherReleaseId) {
      throw "Receipt-bound release-id self-test did not separate Local and Connector."
    }

    $signedFixtureDirectory = Join-Path $tempRoot "signed-fixtures"
    [void][System.IO.Directory]::CreateDirectory($signedFixtureDirectory)
    $signedParentPath = Join-Path $signedFixtureDirectory "code-hangar-desktop.exe"
    $signedHelperPath = Join-Path $signedFixtureDirectory "code-hangar-elevated.exe"
    $signedCliPath = Join-Path $signedFixtureDirectory "code-hangar.exe"
    [void](Set-ExactReleaseArtifact -SourcePath $preparedParent.Path -DestinationPath $signedParentPath -Label "Self-test signed parent source" -ExpectedSha256 $preparedParent.Sha256 -RequirePe)
    [void](Set-ExactReleaseArtifact -SourcePath $preparedHelper.Path -DestinationPath $signedHelperPath -Label "Self-test signed helper source" -ExpectedSha256 $preparedHelper.Sha256 -RequirePe)
    Add-PackagingSelfTestAuthenticodeCertificate -Path $signedParentPath
    Add-PackagingSelfTestAuthenticodeCertificate -Path $signedHelperPath
    if ($Edition -eq 'Connector') {
      [void](Set-ExactReleaseArtifact -SourcePath $preparedCli.Path -DestinationPath $signedCliPath -Label "Self-test signed CLI source" -ExpectedSha256 $preparedCli.Sha256 -RequirePe)
      Add-PackagingSelfTestAuthenticodeCertificate -Path $signedCliPath
    }
    $signedParentFixture = Get-StableReleaseArtifactEvidence -Path $signedParentPath -Label "Self-test post-sign parent" -RequirePe
    $signedHelperFixture = Get-StableReleaseArtifactEvidence -Path $signedHelperPath -Label "Self-test post-sign helper" -RequirePe
    $signedCliFixture = if ($Edition -eq 'Connector') {
      Get-StableReleaseArtifactEvidence -Path $signedCliPath -Label "Self-test post-sign CLI" -RequirePe
    } else { $null }
    [void](Assert-PostSigningArtifactMatchesReceipt `
      -SignedEvidence $signedParentFixture `
      -PreparedReceiptArtifact $validatedReceipt.Receipt.artifacts.parent `
      -Label "Self-test post-sign parent")
    [void](Assert-PostSigningArtifactMatchesReceipt `
      -SignedEvidence $signedHelperFixture `
      -PreparedReceiptArtifact $validatedReceipt.Receipt.artifacts.helper `
      -Label "Self-test post-sign helper")
    if ($Edition -eq 'Connector') {
      [void](Assert-PostSigningArtifactMatchesReceipt `
        -SignedEvidence $signedCliFixture `
        -PreparedReceiptArtifact $validatedReceipt.Receipt.artifacts.cli `
        -Label "Self-test post-sign CLI")
    }
    $substitutedDirectory = Join-Path $tempRoot "substituted-signed-fixture"
    [void][System.IO.Directory]::CreateDirectory($substitutedDirectory)
    $substitutedParentPath = Join-Path $substitutedDirectory "code-hangar-desktop.exe"
    [void](Set-ExactReleaseArtifact -SourcePath $preparedParent.Path -DestinationPath $substitutedParentPath -Label "Self-test substituted parent source" -ExpectedSha256 $preparedParent.Sha256 -RequirePe)
    [System.IO.File]::AppendAllText($substitutedParentPath, "cross-edition-substitution")
    Add-PackagingSelfTestAuthenticodeCertificate -Path $substitutedParentPath
    $substitutedParent = Get-StableReleaseArtifactEvidence -Path $substitutedParentPath -Label "Self-test substituted post-sign parent" -RequirePe
    $substitutionRejected = $false
    try {
      [void](Assert-PostSigningArtifactMatchesReceipt `
        -SignedEvidence $substitutedParent `
        -PreparedReceiptArtifact $validatedReceipt.Receipt.artifacts.parent `
        -Label "Self-test substituted post-sign parent")
    } catch {
      if ($_.Exception.Message -like "*no longer matches the prepared receipt*") { $substitutionRejected = $true } else { throw }
    }
    if (-not $substitutionRejected) { throw "Cross-edition signed-parent substitution self-test did not fail closed." }
    if ($Edition -eq 'Connector') {
      $substitutedCliPath = Join-Path $substitutedDirectory "code-hangar.exe"
      [void](Set-ExactReleaseArtifact -SourcePath $preparedCli.Path -DestinationPath $substitutedCliPath -Label "Self-test substituted CLI source" -ExpectedSha256 $preparedCli.Sha256 -RequirePe)
      [System.IO.File]::AppendAllText($substitutedCliPath, "substituted-cli")
      Add-PackagingSelfTestAuthenticodeCertificate -Path $substitutedCliPath
      $substitutedCli = Get-StableReleaseArtifactEvidence -Path $substitutedCliPath -Label "Self-test substituted post-sign CLI" -RequirePe
      $cliSubstitutionRejected = $false
      try {
        [void](Assert-PostSigningArtifactMatchesReceipt `
          -SignedEvidence $substitutedCli `
          -PreparedReceiptArtifact $validatedReceipt.Receipt.artifacts.cli `
          -Label "Self-test substituted post-sign CLI")
      } catch {
        if ($_.Exception.Message -like "*no longer matches the prepared receipt*") { $cliSubstitutionRejected = $true } else { throw }
      }
      if (-not $cliSubstitutionRejected) { throw "Signed-CLI substitution self-test did not fail closed." }
    }

    $frontendMarker = Join-Path $validatedReceipt.Frontend.Directory "assets\edition-marker.txt"
    $frontendMarkerBytes = [System.IO.File]::ReadAllBytes($frontendMarker)
    $frontendTamperRejected = $false
    try {
      [System.IO.File]::AppendAllText($frontendMarker, "tampered")
      try {
        [void](Read-AndValidateCodeHangarSigningReceipt @receiptValidationArgs)
      } catch {
        if ($_.Exception.Message -like "*frontend snapshot*no longer matches*") { $frontendTamperRejected = $true } else { throw }
      }
    } finally {
      [System.IO.File]::WriteAllBytes($frontendMarker, $frontendMarkerBytes)
    }
    if (-not $frontendTamperRejected) { throw "Tampered frontend snapshot self-test did not fail closed." }

    $foreignFrontendSource = Join-Path $tempRoot "foreign-frontend-source"
    [void][System.IO.Directory]::CreateDirectory((Join-Path $foreignFrontendSource "assets"))
    [System.IO.File]::WriteAllText((Join-Path $foreignFrontendSource "index.html"), "<html>$otherEdition frontend</html>", [System.Text.UTF8Encoding]::new($false))
    [System.IO.File]::WriteAllText((Join-Path $foreignFrontendSource "assets\edition-marker.txt"), "$otherEdition-only-marker", [System.Text.UTF8Encoding]::new($false))
    $originalFrontendDirectory = "$($validatedReceipt.Frontend.Directory)-original"
    [System.IO.Directory]::Move($validatedReceipt.Frontend.Directory, $originalFrontendDirectory)
    try {
      [void](Copy-CanonicalReleaseTree `
        -SourceRoot $foreignFrontendSource `
        -DestinationRoot $validatedReceipt.Frontend.Directory `
        -Schema $script:CodeHangarFrontendSnapshotSchema `
        -Label "Self-test cross-edition frontend swap")
      $frontendSwapRejected = $false
      try {
        [void](Read-AndValidateCodeHangarSigningReceipt @receiptValidationArgs)
      } catch {
        if ($_.Exception.Message -like "*frontend snapshot*no longer matches*") { $frontendSwapRejected = $true } else { throw }
      }
      if (-not $frontendSwapRejected) { throw "Cross-edition frontend snapshot swap self-test did not fail closed." }
    } finally {
      if (Test-Path -LiteralPath $validatedReceipt.Frontend.Directory) {
        [System.IO.Directory]::Move($validatedReceipt.Frontend.Directory, (Join-Path $tempRoot "foreign-frontend-snapshot-output"))
      }
      [System.IO.Directory]::Move($originalFrontendDirectory, $validatedReceipt.Frontend.Directory)
    }

    $frontendManifestBytes = [System.IO.File]::ReadAllBytes($validatedReceipt.Frontend.Manifest.Path)
    $frontendManifestObject = ([System.Text.UTF8Encoding]::new($false, $true).GetString($frontendManifestBytes) | ConvertFrom-Json -DateKind String)
    $frontendManifestObject.edition = $otherEdition
    [System.IO.File]::WriteAllText(
      $validatedReceipt.Frontend.Manifest.Path,
      ($frontendManifestObject | ConvertTo-Json -Depth 5 -Compress),
      [System.Text.UTF8Encoding]::new($false)
    )
    try {
      $forgedFrontendReceipt = [pscustomobject]@{
        directory_name = $script:CodeHangarFrontendSnapshotDirectoryName
        manifest = [pscustomobject]@{
          file_name = $script:CodeHangarFrontendSnapshotManifestFileName
          length = (Get-Item -LiteralPath $validatedReceipt.Frontend.Manifest.Path).Length
          sha256 = (Get-FileHash -LiteralPath $validatedReceipt.Frontend.Manifest.Path -Algorithm SHA256).Hash.ToLowerInvariant()
        }
        tree = [pscustomobject]@{
          file_count = $validatedReceipt.Frontend.Tree.Count
          sha256 = $validatedReceipt.Frontend.Tree.Sha256
        }
      }
      $frontendEditionRejected = $false
      try {
        [void](Read-AndValidateCodeHangarFrontendSnapshot `
          -SigningDirectory $signingDir `
          -Edition $Edition `
          -FrontendReceipt $forgedFrontendReceipt)
      } catch {
        if ($_.Exception.Message -like "*manifest edition does not match*") { $frontendEditionRejected = $true } else { throw }
      }
      if (-not $frontendEditionRejected) { throw "Frontend snapshot manifest edition-mismatch self-test did not fail closed." }
    } finally {
      [System.IO.File]::WriteAllBytes($validatedReceipt.Frontend.Manifest.Path, $frontendManifestBytes)
    }

    $frontendRestoreRepo = Join-Path $tempRoot "frontend-restore-repo"
    $frontendRestoreDist = Join-Path $frontendRestoreRepo "apps\desktop\dist"
    [void][System.IO.Directory]::CreateDirectory((Join-Path $frontendRestoreDist "assets"))
    [System.IO.File]::WriteAllText((Join-Path $frontendRestoreDist "index.html"), "<html>prior worktree frontend</html>", [System.Text.UTF8Encoding]::new($false))
    [System.IO.File]::WriteAllText((Join-Path $frontendRestoreDist "assets\edition-marker.txt"), "prior-worktree-marker", [System.Text.UTF8Encoding]::new($false))
    $priorFrontendTree = Get-CanonicalReleaseTreeEvidence -Root $frontendRestoreDist -Schema $script:CodeHangarFrontendSnapshotSchema -Label "Self-test prior worktree frontend"
    $frontendRestoreRun = Join-Path $tempRoot "frontend-restore-run"
    [void][System.IO.Directory]::CreateDirectory($frontendRestoreRun)
    $frontendRestoreContext = Enter-CodeHangarFrontendSnapshotBundleContext `
      -RepoRoot $frontendRestoreRepo `
      -FrontendSnapshot $validatedReceipt.Frontend `
      -RunDirectory $frontendRestoreRun
    try {
      Assert-CodeHangarFrontendSnapshotBundleContextState -Context $frontendRestoreContext
      $activeFrontendWriterRejected = $false
      try {
        $unexpectedWriter = [System.IO.FileStream]::new(
          (Join-Path $frontendRestoreDist "assets\edition-marker.txt"),
          [System.IO.FileMode]::Open,
          [System.IO.FileAccess]::Write,
          [System.IO.FileShare]::Read
        )
        $unexpectedWriter.Dispose()
      } catch [System.IO.IOException] {
        $activeFrontendWriterRejected = $true
      }
      if (-not $activeFrontendWriterRejected) { throw "Receipt-bound active frontend snapshot allowed a writer during bundle self-test." }
    } finally {
      Restore-CodeHangarFrontendSnapshotBundleContext -Context $frontendRestoreContext
    }
    $restoredFrontendTree = Get-CanonicalReleaseTreeEvidence -Root $frontendRestoreDist -Schema $script:CodeHangarFrontendSnapshotSchema -Label "Self-test restored worktree frontend"
    if ($restoredFrontendTree.Count -ne $priorFrontendTree.Count -or $restoredFrontendTree.Sha256 -cne $priorFrontendTree.Sha256) {
      throw "Frontend snapshot bundle context did not restore the prior worktree dist exactly."
    }

    $otherToolchainBody = [ordered]@{
      schema = [string]$script:CodeHangarReleaseToolchain.Evidence.schema
      cargo_sha256 = ('de' * 32)
      cargo_version_sha256 = [string]$script:CodeHangarReleaseToolchain.Evidence.cargo_version_sha256
      rustc_sha256 = [string]$script:CodeHangarReleaseToolchain.Evidence.rustc_sha256
      rustc_version_sha256 = [string]$script:CodeHangarReleaseToolchain.Evidence.rustc_version_sha256
      node_sha256 = [string]$script:CodeHangarReleaseToolchain.Evidence.node_sha256
      node_version = [string]$script:CodeHangarReleaseToolchain.Evidence.node_version
      npm_cli_sha256 = [string]$script:CodeHangarReleaseToolchain.Evidence.npm_cli_sha256
      npm_version = [string]$script:CodeHangarReleaseToolchain.Evidence.npm_version
      git_sha256 = [string]$script:CodeHangarReleaseToolchain.Evidence.git_sha256
      git_version = [string]$script:CodeHangarReleaseToolchain.Evidence.git_version
      cargo_config = [string]$script:CodeHangarReleaseToolchain.Evidence.cargo_config
      build_environment_sha256 = [string]$script:CodeHangarReleaseToolchain.Evidence.build_environment_sha256
    }
    $otherToolchainEvidence = [pscustomobject]([ordered]@{
      schema = $otherToolchainBody.schema
      cargo_sha256 = $otherToolchainBody.cargo_sha256
      cargo_version_sha256 = $otherToolchainBody.cargo_version_sha256
      rustc_sha256 = $otherToolchainBody.rustc_sha256
      rustc_version_sha256 = $otherToolchainBody.rustc_version_sha256
      node_sha256 = $otherToolchainBody.node_sha256
      node_version = $otherToolchainBody.node_version
      npm_cli_sha256 = $otherToolchainBody.npm_cli_sha256
      npm_version = $otherToolchainBody.npm_version
      git_sha256 = $otherToolchainBody.git_sha256
      git_version = $otherToolchainBody.git_version
      cargo_config = $otherToolchainBody.cargo_config
      build_environment_sha256 = $otherToolchainBody.build_environment_sha256
      contract_sha256 = Get-StringSha256 -Value ($otherToolchainBody | ConvertTo-Json -Compress)
    })
    foreach ($mismatch in @(
        @{ Parameter = "Edition"; Value = $otherEdition; Pattern = "*edition does not match*"; Label = "edition" },
        @{ Parameter = "ExpectedVersion"; Value = "9.9.9"; Pattern = "*version does not match*"; Label = "version" },
        @{ Parameter = "ExpectedTargetTriple"; Value = "aarch64-pc-windows-msvc"; Pattern = "*target triple does not match*"; Label = "target triple" },
        @{ Parameter = "ExpectedPublicBlobHex"; Value = ('56' * 411); Pattern = "*release root does not match*"; Label = "release root" },
        @{ Parameter = "ExpectedCargoLockSha256"; Value = ('34' * 32); Pattern = "*Cargo.lock changed after PrepareSigning*"; Label = "Cargo.lock" },
        @{ Parameter = "ExpectedBundleContractSha256"; Value = ('9a' * 32); Pattern = "*bundle contract changed after PrepareSigning*"; Label = "bundle contract" },
        @{ Parameter = "ExpectedSourceCommit"; Value = ('cd' * 20); Pattern = "*source commit changed after PrepareSigning*"; Label = "source commit" },
        @{ Parameter = "ExpectedToolchainEvidence"; Value = $otherToolchainEvidence; Pattern = "*toolchain or build environment changed after PrepareSigning*"; Label = "toolchain" }
      )) {
      $mismatchArgs = @{}
      foreach ($key in $receiptValidationArgs.Keys) { $mismatchArgs[$key] = $receiptValidationArgs[$key] }
      $mismatchArgs[$mismatch.Parameter] = $mismatch.Value
      $mismatchRejected = $false
      try {
        [void](Read-AndValidateCodeHangarSigningReceipt @mismatchArgs)
      } catch {
        if ($_.Exception.Message -like $mismatch.Pattern) { $mismatchRejected = $true } else { throw }
      }
      if (-not $mismatchRejected) {
        throw "Signing-receipt $($mismatch.Label) mismatch self-test did not fail closed."
      }
    }

    $wrongReceiptHashRejected = $false
    try {
      $wrongHashArgs = @{}
      foreach ($key in $receiptValidationArgs.Keys) { $wrongHashArgs[$key] = $receiptValidationArgs[$key] }
      $wrongHashArgs.ExpectedReceiptSha256 = ('34' * 32)
      [void](Read-AndValidateCodeHangarSigningReceipt @wrongHashArgs)
    } catch {
      if ($_.Exception.Message -like "*does not match -ExpectedSigningReceiptSha256*") { $wrongReceiptHashRejected = $true } else { throw }
    }
    if (-not $wrongReceiptHashRejected) { throw "Wrong external signing-receipt hash self-test did not fail closed." }

    if ($Edition -eq "Connector") {
      $jevReceiptPath = Join-Path $signingDir $script:CodeHangarJevLiveReceiptFileName
      $originalJevReceiptBytes = [System.IO.File]::ReadAllBytes($jevReceiptPath)
      $tamperedJevReceiptRejected = $false
      try {
        [System.IO.File]::AppendAllText($jevReceiptPath, 'tampered')
        try {
          [void](Read-AndValidateCodeHangarSigningReceipt @receiptValidationArgs)
        } catch {
          if ($_.Exception.Message -like '*prepared JEV live receipt no longer matches*') { $tamperedJevReceiptRejected = $true } else { throw }
        }
      } finally {
        [System.IO.File]::WriteAllBytes($jevReceiptPath, $originalJevReceiptBytes)
      }
      if (-not $tamperedJevReceiptRejected) { throw 'Tampered receipt-bound JEV live receipt self-test did not fail closed.' }

      $jevLogPath = Join-Path $signingDir $script:CodeHangarJevLiveLogFileName
      $originalJevLogBytes = [System.IO.File]::ReadAllBytes($jevLogPath)
      $missingJevLogRejected = $false
      try {
        Remove-Item -LiteralPath $jevLogPath -Force
        try {
          [void](Read-AndValidateCodeHangarSigningReceipt @receiptValidationArgs)
        } catch {
          if ($_.Exception.Message -like '*prepared JEV live smoke log*does not exist*') { $missingJevLogRejected = $true } else { throw }
        }
      } finally {
        [System.IO.File]::WriteAllBytes($jevLogPath, $originalJevLogBytes)
      }
      if (-not $missingJevLogRejected) { throw 'Missing receipt-bound JEV live smoke log self-test did not fail closed.' }

      $originalMcpBytes = [System.IO.File]::ReadAllBytes($preparedPaths.Mcp)
      $tamperedMcpRejected = $false
      try {
        [System.IO.File]::AppendAllText($preparedPaths.Mcp, "tampered")
        try {
          [void](Read-AndValidateCodeHangarSigningReceipt @receiptValidationArgs)
        } catch {
          if ($_.Exception.Message -like "*prepared MCP sidecar no longer matches*") { $tamperedMcpRejected = $true } else { throw }
        }
      } finally {
        [System.IO.File]::WriteAllBytes($preparedPaths.Mcp, $originalMcpBytes)
      }
      if (-not $tamperedMcpRejected) { throw "Tampered receipt-bound MCP self-test did not fail closed." }

      $originalCliBytes = [System.IO.File]::ReadAllBytes($preparedPaths.Cli)
      $tamperedCliRejected = $false
      try {
        [System.IO.File]::AppendAllText($preparedPaths.Cli, "tampered")
        try {
          [void](Read-AndValidateCodeHangarSigningReceipt @receiptValidationArgs)
        } catch {
          if ($_.Exception.Message -like "*prepared CLI no longer matches*") { $tamperedCliRejected = $true } else { throw }
        }
      } finally {
        [System.IO.File]::WriteAllBytes($preparedPaths.Cli, $originalCliBytes)
      }
      if (-not $tamperedCliRejected) { throw "Tampered receipt-bound CLI self-test did not fail closed." }
      $missingCliRejected = $false
      try {
        Remove-Item -LiteralPath $preparedPaths.Cli -Force
        try {
          [void](Read-AndValidateCodeHangarSigningReceipt @receiptValidationArgs)
        } catch {
          if ($_.Exception.Message -like "*prepared CLI*does not exist*") { $missingCliRejected = $true } else { throw }
        }
      } finally {
        [System.IO.File]::WriteAllBytes($preparedPaths.Cli, $originalCliBytes)
      }
      if (-not $missingCliRejected) { throw "Missing receipt-bound CLI self-test did not fail closed." }
    }

    [System.IO.File]::AppendAllText($preparedPaths.Verifier, "tampered")
    $tamperedVerifierRejected = $false
    try {
      [void](Read-AndValidateCodeHangarSigningReceipt @receiptValidationArgs)
    } catch {
      if ($_.Exception.Message -like "*prepared release verifier no longer matches*") { $tamperedVerifierRejected = $true } else { throw }
    }
    if (-not $tamperedVerifierRejected) { throw "Tampered receipt-bound verifier self-test did not fail closed." }

    $copySource = Join-Path $tempRoot "exact-copy-source.exe"
    $copyDestination = Join-Path $tempRoot "exact-copy-destination.exe"
    Write-PackagingSelfTestPe -Path $copySource
    [System.IO.File]::AppendAllText($copySource, "exact")
    Write-PackagingSelfTestPe -Path $copyDestination
    $copySourceEvidence = Get-StableReleaseArtifactEvidence -Path $copySource -Label "Self-test exact-copy source" -RequirePe
    $copyResult = Set-ExactReleaseArtifact -SourcePath $copySource -DestinationPath $copyDestination -Label "Self-test exact-copy destination" -ExpectedSha256 $copySourceEvidence.Sha256 -RequirePe
    if ($copyResult.Sha256 -cne $copySourceEvidence.Sha256) { throw "Exact artifact placement self-test changed bytes." }

    $contractRoot = Join-Path $tempRoot "bundle-contract"
    [void][System.IO.Directory]::CreateDirectory($contractRoot)
    $contractInputs = @(
      "package.json",
      "package-lock.json",
      "Cargo.toml",
      "apps/desktop/package.json",
      "apps/desktop/src-tauri/Cargo.toml",
      "apps/desktop/src-tauri/tauri.conf.json",
      "apps/desktop/src-tauri/tauri.connector.conf.json",
      "apps/desktop/src-tauri/tauri.release-local.conf.json",
       "apps/desktop/src-tauri/tauri.release-connector.conf.json",
       "apps/desktop/src-tauri/windows/shell-integration.nsh",
      "apps/desktop/src-tauri/THIRD-PARTY-LICENSES.txt",
      "scripts/release-inputs/webview2-x64.json",
      "scripts/WebView2Authenticode.cs",
      "scripts/check-frontend-edition.mjs",
      "scripts/new-release-identity-manifest.ps1",
      "scripts/packaging-common.ps1",
      "scripts/release-git.ps1",
      "scripts/packaging-preflight.mjs",
      "scripts/packaging-intelligence.ps1",
      "scripts/check-intelligence-assets.mjs",
      "scripts/check-local-model-release.mjs",
      "scripts/release-inputs/local-runtime.json",
      "crates/hangar-intelligence/resources/catalog.json",
      "scripts/run-jev-live-smoke.ps1",
      "scripts/package-local.ps1",
      "scripts/package-connector.ps1"
    )
    foreach ($relative in $contractInputs) {
      $path = Join-Path $contractRoot $relative
      [void][System.IO.Directory]::CreateDirectory((Split-Path -Parent $path))
      [System.IO.File]::WriteAllText($path, "fixture:$relative", [System.Text.UTF8Encoding]::new($false))
    }
    $contractBefore = Get-CodeHangarBundleContractSha256 -RepoRoot $contractRoot -Edition $Edition
    $editionWrapper = if ($Edition -eq "Connector") { "scripts/package-connector.ps1" } else { "scripts/package-local.ps1" }
    [System.IO.File]::AppendAllText((Join-Path $contractRoot $editionWrapper), "changed")
    $contractAfter = Get-CodeHangarBundleContractSha256 -RepoRoot $contractRoot -Edition $Edition
    if ($contractAfter -ceq $contractBefore) { throw "Bundle-contract drift self-test did not change the digest." }

    $treeRoot = Join-Path $tempRoot "canonical-tree"
    [void][System.IO.Directory]::CreateDirectory((Join-Path $treeRoot "nested"))
    [System.IO.File]::WriteAllText((Join-Path $treeRoot "a.txt"), "a")
    [System.IO.File]::WriteAllText((Join-Path $treeRoot "nested\b.txt"), "b")
    $treeBefore = Get-CanonicalReleaseTreeEvidence -Root $treeRoot -Schema "codehangar/self-test-tree/1" -Label "Self-test canonical tree"
    if ($treeBefore.Count -ne 2 -or $treeBefore.Sha256 -cnotmatch '^[0-9a-f]{64}$') { throw "Canonical tree self-test returned invalid evidence." }
    [System.IO.File]::AppendAllText((Join-Path $treeRoot "nested\b.txt"), "changed")
    $treeAfter = Get-CanonicalReleaseTreeEvidence -Root $treeRoot -Schema "codehangar/self-test-tree/1" -Label "Self-test canonical tree"
    if ($treeAfter.Sha256 -ceq $treeBefore.Sha256) { throw "Canonical tree drift self-test did not change the digest." }
  } finally {
    if ($callerTargetExists) { $env:CARGO_TARGET_DIR = $callerTargetValue } else { Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue }
    if ($null -ne $lock) { $lock.Dispose() }
    $resolvedRoot = [System.IO.Path]::GetFullPath($tempRoot)
    if (([System.IO.Path]::GetDirectoryName($resolvedRoot)).Equals($tempParent, [System.StringComparison]::OrdinalIgnoreCase) -and
        ([System.IO.Path]::GetFileName($resolvedRoot)).StartsWith("ch-pkg-st-", [System.StringComparison]::Ordinal)) {
      Remove-Item -LiteralPath $resolvedRoot -Recurse -Force
    } else {
      throw "Refusing unsafe packaging self-test cleanup: $resolvedRoot"
    }
  }
  Write-Host "Packaging common self-test passed for $Edition."
}
