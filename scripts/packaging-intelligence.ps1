# Imported by packaging-common. No downloads, provider calls or model promotion.
$script:IntelligenceTreeSchema = 'codehangar/intelligence-resources/1'

function New-IntelligenceSnapshot {
  param([string]$RepoRoot, [string]$SigningDirectory, [string]$WorkerPath,
        [string]$RuntimeDirectory, [string]$BasicModelPackPath)
  $root = Join-Path $SigningDirectory 'intelligence'
  if (Test-Path -LiteralPath $root) { throw 'Intelligence snapshot already exists.' }
  Assert-FixedLocalPathChain -Path $RuntimeDirectory -Label 'Offline ONNX runtime' -RequireExisting
  Assert-FixedLocalPathChain -Path $BasicModelPackPath -Label 'Offline Basic pack' -RequireExisting
  [void][System.IO.Directory]::CreateDirectory((Join-Path $root 'local-runtime'))
  [void][System.IO.Directory]::CreateDirectory((Join-Path $root 'model-packs'))
  $inputs = @(
    @{ Source = $WorkerPath; Relative = 'code-hangar-local-model.exe'; Pe = $true },
    @{ Source = $BasicModelPackPath; Relative = 'model-packs/Basic.chmodel'; Pe = $false }
  )
  foreach ($name in @('onnxruntime.dll', 'onnxruntime_providers_shared.dll', 'LICENSE', 'ThirdPartyNotices.txt')) {
    $relative = if ($name.EndsWith('.dll')) { "lib/$name" } else { $name }
    $inputs += @{ Source = Join-Path $RuntimeDirectory $relative; Relative = "local-runtime/$name"; Pe = $name.EndsWith('.dll') }
  }
  foreach ($input in $inputs) {
    $evidence = Get-StableReleaseArtifactEvidence -Path $input.Source -Label 'Intelligence input' -RequirePe:$input.Pe
    [void](Set-ExactReleaseArtifact -SourcePath $evidence.Path -DestinationPath (Join-Path $root $input.Relative) -Label 'Intelligence snapshot' -ExpectedSha256 $evidence.Sha256 -RequirePe:$input.Pe)
  }
  # Native stdout is PowerShell pipeline output: do not mix a diagnostic line
  # into the single tree-evidence object returned to the receipt writer.
  [void](Invoke-CheckedExternalCommand -FilePath 'node' -Arguments @((Join-Path $RepoRoot 'scripts/check-intelligence-assets.mjs'), $root) -FailureLabel 'Offline intelligence resources')
  return Get-CanonicalReleaseTreeEvidence -Root $root -Schema $script:IntelligenceTreeSchema -Label 'Intelligence snapshot'
}

function Assert-IntelligenceSnapshot {
  param([string]$SigningDirectory, $Evidence)
  Assert-ExactObjectPropertyNames -Object $Evidence -Expected @('Count', 'Sha256') -Label 'Intelligence receipt'
  $root = Join-Path $SigningDirectory 'intelligence'
  [void](Assert-CanonicalReleaseTreeEvidence -Root $root -Schema $script:IntelligenceTreeSchema -Label 'Intelligence snapshot' -ExpectedCount $Evidence.Count -ExpectedSha256 $Evidence.Sha256)
  return $root
}

# Keep receipt tree binding while recording that this product ships no local model.
# This small marker stays in signing evidence; it is not a Tauri bundle resource.
function New-RetiredIntelligenceSnapshot {
  param([string]$SigningDirectory)
  $root = Join-Path $SigningDirectory 'intelligence'
  if (Test-Path -LiteralPath $root) { throw 'Intelligence snapshot already exists.' }
  [void][System.IO.Directory]::CreateDirectory($root)
  [System.IO.File]::WriteAllText((Join-Path $root 'retired.json'), '{"embeddedModels":false,"reason":"this product ships no local model"}')
  return Get-CanonicalReleaseTreeEvidence -Root $root -Schema $script:IntelligenceTreeSchema -Label 'Retired intelligence marker'
}
