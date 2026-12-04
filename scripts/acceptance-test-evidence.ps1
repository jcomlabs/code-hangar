# QA-only pure parser. Dot-sourcing performs no I/O or native execution.
function Assert-CargoTestEvidence {
  param(
    [AllowEmptyString()][string]$OutputText,
    [AllowEmptyString()][string]$StandardOutput,
    [AllowEmptyString()][string]$StandardError,
    [ValidateRange(0, 2147483647)][int]$ExpectedPassedTests = 0
  )

  if ($PSBoundParameters.ContainsKey('StandardOutput') -or $PSBoundParameters.ContainsKey('StandardError')) {
    if (-not $PSBoundParameters.ContainsKey('StandardOutput') -or -not $PSBoundParameters.ContainsKey('StandardError') -or
        $PSBoundParameters.ContainsKey('OutputText')) {
      throw 'Separate Cargo streams require stdout and stderr without a combined transcript.'
    }
    $diagnostics = $StandardError -replace '\x1B\[[0-9;]*m', ''
    if ($diagnostics -match '(?i)\b(?:truncated output|output (?:was )?truncated|output omitted)\b' -or
        $diagnostics -match '(?m)^\s*(?:test .+ \.\.\. FAILED(?:\s|$)|error: (?:test|doctest) failed(?:\s|$))') {
      throw 'Cargo diagnostic evidence reports failure or truncation.'
    }
    if ($diagnostics -match '(?m)^\s*(?:running \d+ tests?\s*$|test result:)') {
      throw 'Cargo libtest suite evidence must remain ordered in its stdout stream.'
    }
    $evidence = Assert-CargoTestEvidence -OutputText $StandardOutput -ExpectedPassedTests $ExpectedPassedTests
    # Cargo announces executables/doc-tests on stderr; libtest emits its ordered headers/summaries on stdout.
    # Separate captures do not establish a chronology across the two pipes. Reconcile counts instead.
    $announcementPattern = '(?m)^\s*(?:Running (?:unittests|tests[\\/])|Doc-tests(?:\s|$))'
    $diagnosticAnnouncements = [regex]::Matches($diagnostics, $announcementPattern).Count
    $announcements = [regex]::Matches(($StandardOutput -replace '\x1B\[[0-9;]*m', ''), $announcementPattern).Count + $diagnosticAnnouncements
    if ($diagnosticAnnouncements -gt 0 -and $announcements -ne $evidence.completeSuites) {
      throw 'Cargo suite announcements do not match the complete ordered libtest suites.'
    }
    return $evidence
  }

  if ([string]::IsNullOrWhiteSpace($OutputText)) { throw 'Cargo test evidence is absent.' }
  # Cargo normally disables colour on a pipe; permit its ANSI colour sequences
  # without letting a partial or malformed libtest summary count as completion.
  $text = $OutputText -replace '\x1B\[[0-9;]*m', ''
  if ($text -match '(?i)\b(?:truncated output|output (?:was )?truncated|output omitted)\b') {
    throw 'Cargo test evidence is explicitly truncated or omitted.'
  }
  $openSuite = $null
  $awaitingHeader = $false
  $suites = 0
  $passed = 0L
  $ignored = 0L
  $measured = 0L
  $summaryPattern = '^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored; (\d+) measured; (\d+) filtered out; finished in (\d+(?:\.\d+)?)s$'
  foreach ($rawLine in ($text -split "`n")) {
    $line = $rawLine.Trim()
    if ($line -match '^(?:Running (?:unittests|tests[\\/])|Doc-tests(?:\s|$))') {
      if ($null -ne $openSuite -or $awaitingHeader) { throw 'Cargo test evidence ends or restarts before a suite completed.' }
      $awaitingHeader = $true
      continue
    }
    if ($line -match '^running (\d+) tests?$') {
      if ($null -ne $openSuite) { throw 'Cargo test evidence is missing a suite summary.' }
      $openSuite = [long]$Matches[1]
      $awaitingHeader = $false
      continue
    }
    if ($line -match '^test result:') {
      if ($line -notmatch $summaryPattern) { throw 'Cargo test summary is incomplete or malformed.' }
      $outcome = $Matches[1]
      $suitePassed = [long]$Matches[2]
      $suiteFailed = [long]$Matches[3]
      $suiteIgnored = [long]$Matches[4]
      $suiteMeasured = [long]$Matches[5]
      if ($null -eq $openSuite -or $openSuite -ne ($suitePassed + $suiteFailed + $suiteIgnored + $suiteMeasured)) {
        throw 'Cargo test evidence has a missing or inconsistent running-test count.'
      }
      if ($outcome -ne 'ok' -or $suiteFailed -ne 0) { throw 'Cargo test evidence reports a failed test suite.' }
      $suites += 1
      $passed += $suitePassed
      $ignored += $suiteIgnored
      $measured += $suiteMeasured
      $openSuite = $null
      continue
    }
    if ($line -match '^test .+ \.\.\. FAILED(?:\s|$)' -or $line -match '^error: test failed(?:\s|$)') {
      throw 'Cargo test evidence contains an explicit test failure.'
    }
  }
  if ($null -ne $openSuite -or $awaitingHeader) { throw 'Cargo test evidence is truncated before the last suite completed.' }
  if ($suites -eq 0) { throw 'Cargo test evidence has no complete libtest summary.' }
  if ($passed -lt 1) { throw 'Cargo test evidence has zero passed tests; an empty filter or only ignored tests is not acceptance.' }
  if ($ExpectedPassedTests -gt 0 -and $passed -ne $ExpectedPassedTests) {
    throw "Cargo test evidence expected $ExpectedPassedTests passed test(s), but received $passed."
  }
  return [pscustomobject]@{
    format = 'rust-libtest'
    completeSuites = $suites
    passed = $passed
    ignored = $ignored
    measured = $measured
    expectedPassed = $(if ($ExpectedPassedTests -gt 0) { $ExpectedPassedTests } else { $null })
  }
}
