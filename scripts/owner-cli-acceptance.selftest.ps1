[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Assert-OwnerSelfTest {
  param(
    [Parameter(Mandatory = $true)][bool]$Condition,
    [Parameter(Mandatory = $true)][string]$Message
  )
  if (-not $Condition) { throw $Message }
}

$helperPath = Join-Path $PSScriptRoot 'owner-cli-acceptance.ps1'
$tokens = $null
$parseErrors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile(
  $helperPath,
  [ref]$tokens,
  [ref]$parseErrors
)
Assert-OwnerSelfTest ($parseErrors.Count -eq 0) 'owner-cli-acceptance.ps1 has PowerShell parser errors.'

$parameterNames = @($ast.ParamBlock.Parameters | ForEach-Object { $_.Name.VariablePath.UserPath })
foreach ($required in @(
    'CliPath', 'ExpectedCliSha256', 'ExpectedBrokerIdentifier', 'FixturePath', 'Profile', 'ReceiptPath',
    'CliMode', 'ExpectedInstallDirectory', 'Stage', 'PriorReceiptPath', 'SelfTest'
  )) {
  Assert-OwnerSelfTest ($required -cin $parameterNames) "The owner helper is missing parameter $required."
}

$priorReceiptFunctions = @($ast.FindAll({
      param($node)
      $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -ceq 'Read-OwnerPriorReceipt'
    }, $true))
Assert-OwnerSelfTest ($priorReceiptFunctions.Count -eq 1) 'The owner helper must define Read-OwnerPriorReceipt exactly once.'
$priorReceiptSource = $priorReceiptFunctions[0].Extent.Text
$priorReceiptCommandNames = @($priorReceiptFunctions[0].Body.FindAll({
      param($node)
      $node -is [System.Management.Automation.Language.CommandAst]
    }, $true) | ForEach-Object {
      $commandName = $_.GetCommandName()
      if ($null -ne $commandName) { ($commandName -split '\\')[-1] }
    })
Assert-OwnerSelfTest (@($priorReceiptCommandNames | Where-Object { $_ -ceq 'Get-OwnerBytesSha256' }).Count -eq 1) 'Read-OwnerPriorReceipt must hash its byte array exactly once.'
Assert-OwnerSelfTest (@($priorReceiptCommandNames | Where-Object { $_ -ceq 'Get-FileHash' }).Count -eq 0) 'Read-OwnerPriorReceipt must not invoke Get-FileHash, including by a qualified name.'
Assert-OwnerSelfTest ($priorReceiptSource.Contains('$receiptSha256 = Get-OwnerBytesSha256 -Bytes $bytes', [System.StringComparison]::Ordinal)) 'Read-OwnerPriorReceipt must hash the exact byte array it parses.'
Assert-OwnerSelfTest (-not $priorReceiptSource.Contains('Get-FileHash', [System.StringComparison]::OrdinalIgnoreCase)) 'Read-OwnerPriorReceipt must not reopen the receipt path to compute its digest.'

$source = [System.IO.File]::ReadAllText($helperPath)
foreach ($required in @(
    "Get-Command -Name 'code-hangar' -All",
    '[System.IO.FileMode]::CreateNew',
    "'codehangar/cli-response/1'",
    "'codehangar/owner-cli-acceptance/1'",
    "'codehangar/cli-broker-binding/1'",
    "'codehangar/cli-credential-binding/1'",
    "'codehangar/cleanup-inspection/1'",
    "'codehangar/cleanup-review-request/1'",
    "'codehangar/cli-revocation-attestation/1'",
    "'awaiting_human'",
    "'advisory_only'",
    "'revocation', 'verify'",
    "'verify-rejected'",
    "'verify-revoked'",
    "[string]`$whoEnvelope.error.code -ceq 'authentication_required'",
    'A missing local credential alone was incorrectly accepted as server-side revocation proof.',
    'credentialsReadByHelper = $false',
    'pendingReplayVerified = [bool]$Request.PendingReplayVerified',
    'terminalReplayVerified = [bool]$Request.TerminalReplayVerified',
    'credentialAccountPrefix = $CredentialAccountPrefix',
    "[System.IO.Path]::GetFileName(`$root) -cne 'synthetic-test-project'",
    "CacheNodeId = [long]`$itemsByPath['.cache'].nodeId"
  )) {
  Assert-OwnerSelfTest ($source.Contains($required, [System.StringComparison]::Ordinal)) "The owner helper is missing '$required'."
}

Assert-OwnerSelfTest ($source -notmatch "(?s)'cleanup'\s*,\s*'(?:approve|reject|execute|delete|permanent-delete)'") 'The owner helper contains a destructive or resolving cleanup invocation.'
Assert-OwnerSelfTest ($source -notmatch 'replayed = \[bool\]\$Request\.Replayed') 'The receipt must not claim an unobserved replay.'
Assert-OwnerSelfTest ($source -notmatch 'TerminalReplayVerified\s*=\s*\$true') 'The helper must not claim a terminal replay it does not execute.'
Assert-OwnerSelfTest (-not $source.Contains("'authentication_rejected'", [System.StringComparison]::Ordinal)) 'A stale or changed credential must not count as revoked or absent.'
$networkApiNames = @(
  ('Invoke-' + 'WebRequest'),
  ('Invoke-' + 'RestMethod'),
  ('Http' + 'Client'),
  ('Web' + 'Client'),
  ('System.Net.' + 'Sockets'),
  ('Dns' + '.')
)
$networkApiPattern = '(?i)' + (($networkApiNames | ForEach-Object { [regex]::Escape($_) }) -join '|')
Assert-OwnerSelfTest ($source -notmatch $networkApiPattern) 'The owner helper contains an outbound-network API.'
Assert-OwnerSelfTest ($source -notmatch '(?i)Get-StoredCredential|CredentialManager|PasswordVault|cmd\.exe|powershell\.exe') 'The owner helper reads credentials or launches a shell.'

& $helperPath -SelfTest

Write-Host 'owner-cli-acceptance.selftest: PASS'
