# Self-test for Save-QvFailureDiagnostic in run-qa-validation.ps1: a failed child leaves a
# redacted, bounded diagnostic beside (never inside) the evidence directory, and never throws.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$runner = Join-Path $PSScriptRoot 'run-qa-validation.ps1'
$ast = [Management.Automation.Language.Parser]::ParseFile($runner, [ref]$null, [ref]$null)
foreach ($fn in $ast.FindAll({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Protect-QvText', 'Save-QvFailureDiagnostic', 'Save-QvFailureException') }, $true)) {
  . ([ScriptBlock]::Create($fn.Extent.Text))
}
$dir = Join-Path ([IO.Path]::GetTempPath()) ('ch-qa-diag-' + [guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($dir)
try {
$script:QvSensitiveMaterial = @([pscustomobject]@{ name = 'X'; value = 'sk-SECRET-123456' })

# 1. no base -> nothing written
$script:QvFailureDiagnosticBase = $null
Save-QvFailureDiagnostic -Name 'a' -ExitCode 1 -Stdout ([Text.Encoding]::UTF8.GetBytes('x')) -Stderr $null
if (@(Get-ChildItem $dir).Count -ne 0) { throw 'wrote without a base' }

# 2. base set -> redacted tail beside the evidence dir
$script:QvFailureDiagnosticBase = Join-Path $dir 'evidence'
$out = 'line1 sk-SECRET-123456 ' + ('y' * 300000) + ' END-MARKER'
Save-QvFailureDiagnostic -Name 'agentAutomationMeasure' -ExitCode 1 -Stdout ([Text.Encoding]::UTF8.GetBytes($out)) -Stderr ([Text.Encoding]::UTF8.GetBytes('boom sk-SECRET-123456'))
$files = @(Get-ChildItem $dir)
if ($files.Count -ne 1 -or $files[0].Name -notmatch '^evidence\.failure-agentAutomationMeasure-[0-9a-f]{32}\.log$') { throw "bad file: $($files.Name)" }
$text = Get-Content $files[0].FullName -Raw
if ($text -match 'sk-SECRET') { throw 'secret leaked' }
if ($text -notmatch 'END-MARKER' -or $text -notmatch 'boom \[REDACTED\]' -or $text -notmatch 'DIAGNOSTIC ONLY') { throw 'content missing' }
if ($text.Length -gt 270000) { throw 'tail not bounded' }

# 3. PEM never written
$script:QvFailureDiagnosticBase = Join-Path $dir 'pem'
Save-QvFailureDiagnostic -Name 'p' -ExitCode 2 -Stdout ([Text.Encoding]::UTF8.GetBytes(("-----BEGIN " + "PRIVATE KEY-----") + "`nabc")) -Stderr $null
$pem = Get-Content (Get-ChildItem $dir -Filter 'pem.*').FullName -Raw
if ($pem -match ('BEGIN ' + 'PRIVATE KEY') -or $pem -notmatch 'withheld') { throw 'pem leaked' }

# 4. unwritable base -> swallowed, no throw
$script:QvFailureDiagnosticBase = Join-Path $dir 'missing\deeper\x'
Save-QvFailureDiagnostic -Name 'z' -ExitCode 3 -Stdout $null -Stderr $null
# 5. a child-level failure before the evidence directory exists lands beside the requested path
$script:QvFailureDiagnosticBase = $null
$EvidenceDir = Join-Path $dir 'requested-evidence'
try { throw 'materialization broke with sk-SECRET-123456' } catch { $record = $_ }
Save-QvFailureException -Stage 'dependency_materialization' -ErrorRecord $record
$stageFile = @(Get-ChildItem $dir -Filter 'requested-evidence.failure-stage-dependency_materialization-*.log')
if ($stageFile.Count -ne 1) { throw 'stage diagnostic missing' }
$stageText = Get-Content $stageFile[0].FullName -Raw
if ($stageText -match 'sk-SECRET' -or $stageText -notmatch 'materialization broke with \[REDACTED\]' -or $stageText -notmatch "stage 'dependency_materialization'") {
  throw 'stage diagnostic content wrong'
}
if (Test-Path -LiteralPath $EvidenceDir) { throw 'the evidence directory itself was created' }

# 6. the runner really calls them: on the wrong exit code before throwing, and the base is set
#    beside the new evidence directory.
$implementation = [IO.File]::ReadAllText($runner)
$callIndex = $implementation.IndexOf('Save-QvFailureDiagnostic -Name $Name -ExitCode', [StringComparison]::Ordinal)
$throwIndex = $implementation.IndexOf('"$Name failed; no output was accepted."', [StringComparison]::Ordinal)
$exitCheckIndex = $implementation.IndexOf('if ($process.ExitCode -ne $ExpectedExitCode) {', [StringComparison]::Ordinal)
if ($exitCheckIndex -lt 0 -or $callIndex -lt $exitCheckIndex -or $throwIndex -lt $callIndex) { throw 'call site missing or out of order' }
if ($implementation.IndexOf('$script:QvFailureDiagnosticBase = [IO.Path]::GetFullPath($resolvedEvidenceDir)', [StringComparison]::Ordinal) -lt 0) {
  throw 'diagnostic base is not bound to the evidence directory'
}
foreach ($needle in @(
    "  `$childFailureExitCode = Get-QvChildStageExitCode -Stage `$script:QvChildFailureStage`n  Save-QvFailureException -Stage `$script:QvChildFailureStage -ErrorRecord `$_",
    "    Save-QvFailureException -Stage `$script:QvChildFailureStage -ErrorRecord `$_`n    exit (Get-QvChildStageExitCode -Stage `$script:QvChildFailureStage)"
  )) {
  if ($implementation.Replace("`r`n", "`n").IndexOf($needle, [StringComparison]::Ordinal) -lt 0) { throw 'child failure call site missing' }
}
# 7. local CI gets a fresh private HOME (never the profile) for its block only
$normalized = $implementation.Replace("`r`n", "`n")
foreach ($needle in @(
    "`$childHome = Join-Path `$childTempForHome ('ch-home-'",
    "if (Test-Path -LiteralPath `$childHome) { throw 'The local CI home directory already exists.' }",
    "    `$script:QvChildHomeDirectory = `$null`n  }`n  `$localEvidence = `$localValidation.evidence",
    "    `$environment['HOME'] = [string]`$childHomeVariable.Value",
    "    `$environment['USERPROFILE'] = [string]`$childHomeVariable.Value",
    "[void][IO.Directory]::CreateDirectory((Join-Path `$childHome 'AppData\Roaming'))"
  )) {
  if ($normalized.IndexOf($needle, [StringComparison]::Ordinal) -lt 0) { throw "local CI home wiring missing: $needle" }
}
# The only USERPROFILE/HOME the runner ever hands a child is that private directory.
foreach ($assignment in [regex]::Matches($normalized, "\['(USERPROFILE|HOME)'\]\s*=\s*([^\n]+)")) {
  if ($assignment.Groups[2].Value.Trim() -cne '[string]$childHomeVariable.Value') { throw 'the runner hands a child a home other than its private one' }
}
'PASS diagnostic: no-base, redaction, tail bound, PEM withheld, failure swallowed, child stage, call sites, private local CI HOME'
} finally {
  if (Test-Path -LiteralPath $dir) { [IO.Directory]::Delete($dir, $true) }
}
