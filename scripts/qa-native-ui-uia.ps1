[CmdletBinding()]
param([switch]$SelfTest)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$script:QaUiaScriptPath = $MyInvocation.MyCommand.Path

# QA-only UIA helpers. Dot-sourcing performs no COM load, screenshot, or I/O.
# Windows folder-picker buttons often expose a leading space in UIA Name.

function Get-QaUiaNameCandidates {
  param([Parameter(Mandatory = $true)][string]$Name)
  if ([string]::IsNullOrEmpty($Name)) { throw 'A UIA name is required.' }
  $trimmed = $Name.Trim()
  if ([string]::IsNullOrEmpty($trimmed)) { throw 'A UIA name cannot be only whitespace.' }
  $candidates = New-Object 'System.Collections.Generic.List[string]'
  foreach ($item in @($Name, $trimmed, (' ' + $trimmed), ($trimmed + ' '), (' ' + $trimmed + ' '))) {
    if (-not $candidates.Contains($item)) { [void]$candidates.Add($item) }
  }
  return ,$candidates.ToArray()
}

function Select-QaUiaObservedName {
  param(
    [Parameter(Mandatory = $true)][string]$Requested,
    [AllowEmptyCollection()][string[]]$Observed
  )
  $list = @($Observed)
  foreach ($candidate in (Get-QaUiaNameCandidates $Requested)) {
    foreach ($name in $list) {
      if ($null -ne $name -and $name -ceq $candidate) { return $name }
    }
  }
  $trimmed = $Requested.Trim()
  foreach ($name in $list) {
    if ($null -ne $name -and $name.Trim() -ceq $trimmed) { return $name }
  }
  return $null
}

function Test-QaUiaControlTypeName {
  param([string]$ControlType)
  return ($ControlType -in @('Button', 'Pane', 'Window', 'Edit', 'ComboBox', 'Document', 'ToolBar', 'CheckBox', 'TreeItem', 'TabItem'))
}

function New-QaUiaProof {
  param(
    [Parameter(Mandatory = $true)][string]$Action,
    [Parameter(Mandatory = $true)][string]$RequestedName,
    [string]$MatchedName,
    [string]$ControlType,
    [hashtable]$Rect,
    [string]$ScreenshotPath,
    [string]$TypedValue,
    [bool]$Invoked = $false
  )
  if ($Action -notin @('click-by-name', 'set-value', 'folder-picker', 'screenshot')) {
    throw "Unsupported UIA proof action: $Action"
  }
  if ($ControlType -and -not (Test-QaUiaControlTypeName $ControlType)) {
    throw "Unsupported UIA control type: $ControlType"
  }
  $proof = [ordered]@{
    schemaVersion = 1
    purpose = 'synthetic-native-ui-only'
    recordedAt = [datetime]::UtcNow.ToString('o')
    action = $Action
    requestedName = $RequestedName
    matchedName = $MatchedName
    controlType = $ControlType
    invoked = [bool]$Invoked
    typedValue = $TypedValue
    screenshot = $ScreenshotPath
    rect = $Rect
  }
  Assert-QaUiaProof $proof
  return $proof
}

function Assert-QaUiaProof {
  param([object]$Proof)
  if ($Proof.schemaVersion -ne 1 -or $Proof.purpose -ne 'synthetic-native-ui-only') {
    throw 'Invalid UIA proof identity.'
  }
  if ($Proof.action -notin @('click-by-name', 'set-value', 'folder-picker', 'screenshot')) {
    throw 'Invalid UIA proof action.'
  }
  if ([string]::IsNullOrEmpty([string]$Proof.requestedName) -and $Proof.action -ne 'screenshot') {
    throw 'UIA proof is missing the requested name.'
  }
  if ($Proof.controlType -and -not (Test-QaUiaControlTypeName ([string]$Proof.controlType))) {
    throw 'UIA proof control type is not allowed.'
  }
}

function Assert-QaUiaOutputPath {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][ValidateSet('json', 'png')][string]$Kind,
    [string]$Parent
  )
  if ($Path -notmatch '^[A-Za-z]:[\\/]' -or $Path.Substring(2).Contains(':') -or
      $Path -match '(^|[\\/])\.\.?([\\/]|$)' -or $Path -match '[*?]') {
    throw 'UIA proof paths must be fully qualified local files without traversal.'
  }
  $full = [IO.Path]::GetFullPath($Path)
  $expected = if ($Kind -eq 'json') { '.json' } else { '.png' }
  if ([IO.Path]::GetExtension($full) -cne $expected) { throw "UIA $Kind output must use $expected." }
  if ($Parent) {
    $prefix = [IO.Path]::GetFullPath($Parent).TrimEnd('\') + '\'
    if (-not $full.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
      throw "UIA output must stay inside $Parent"
    }
  }
  return $full
}

function Convert-QaUiaRect {
  param($BoundingRectangle)
  if ($null -eq $BoundingRectangle) { return $null }
  function Convert-QaUiaRectValue($value) {
    if ($null -eq $value) { return 0 }
    try {
      $number = [double]$value
      if ([double]::IsNaN($number) -or [double]::IsInfinity($number)) { return 0 }
      if ($number -gt [int]::MaxValue) { return [int]::MaxValue }
      if ($number -lt [int]::MinValue) { return [int]::MinValue }
      return [int][Math]::Round($number)
    } catch {
      return 0
    }
  }
  return @{
    x = Convert-QaUiaRectValue $BoundingRectangle.X
    y = Convert-QaUiaRectValue $BoundingRectangle.Y
    w = Convert-QaUiaRectValue $BoundingRectangle.Width
    h = Convert-QaUiaRectValue $BoundingRectangle.Height
  }
}

function Write-QaUiaProofFile {
  param(
    [Parameter(Mandatory = $true)][object]$Proof,
    [Parameter(Mandatory = $true)][string]$Path,
    [string]$Parent
  )
  Assert-QaUiaProof $Proof
  $full = Assert-QaUiaOutputPath -Path $Path -Kind json -Parent $Parent
  $bytes = [Text.UTF8Encoding]::new($false).GetBytes(($Proof | ConvertTo-Json -Depth 6))
  [IO.File]::WriteAllBytes($full, $bytes)
  return $full
}

function Initialize-QaUiaRuntime {
  if (Get-Variable -Name QaUiaRuntimeReady -Scope Script -ErrorAction SilentlyContinue) {
    if ($script:QaUiaRuntimeReady) { return }
  }
  Add-Type -AssemblyName UIAutomationClient
  Add-Type -AssemblyName System.Drawing
  Add-Type -AssemblyName System.Windows.Forms
  Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class QaUiaPointer {
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint x, uint y, uint data, UIntPtr extra);
}
"@
  $script:QaUiaRuntimeReady = $true
}

function Get-QaUiaRoot {
  Initialize-QaUiaRuntime
  return [System.Windows.Automation.AutomationElement]::RootElement
}

function Find-QaUiaElementByName {
  param(
    [Parameter(Mandatory = $true)][string]$Name,
    [string]$ControlType,
    $Root
  )
  Initialize-QaUiaRuntime
  if ($null -eq $Root) { $Root = Get-QaUiaRoot }
  $scope = [System.Windows.Automation.TreeScope]::Descendants
  foreach ($candidate in (Get-QaUiaNameCandidates $Name)) {
    $nameCond = New-Object System.Windows.Automation.PropertyCondition(
      [System.Windows.Automation.AutomationElement]::NameProperty, $candidate)
    $condition = $nameCond
    if ($ControlType) {
      if (-not (Test-QaUiaControlTypeName $ControlType)) { throw "Unsupported UIA control type: $ControlType" }
      $type = [System.Windows.Automation.ControlType]::$ControlType
      $typeCond = New-Object System.Windows.Automation.PropertyCondition(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $type)
      $condition = New-Object System.Windows.Automation.AndCondition($nameCond, $typeCond)
    }
    $element = $Root.FindFirst($scope, $condition)
    if ($null -ne $element) { return $element }
  }
  return $null
}

function Invoke-QaUiaClickByName {
  param(
    [Parameter(Mandatory = $true)][string]$Name,
    [string]$ControlType,
    $Root
  )
  $element = Find-QaUiaElementByName -Name $Name -ControlType $ControlType -Root $Root
  if ($null -eq $element) { throw "UIA element not found: $Name" }
  $rect = $element.Current.BoundingRectangle
  $invoked = $false
  try {
    $pattern = $element.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
    $pattern.Invoke()
    $invoked = $true
  } catch {
    Initialize-QaUiaRuntime
    $x = [int]($rect.X + ($rect.Width / 2))
    $y = [int]($rect.Y + ($rect.Height / 2))
    [void][QaUiaPointer]::SetCursorPos($x, $y)
    Start-Sleep -Milliseconds 40
    [QaUiaPointer]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 30
    [QaUiaPointer]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
  }
  return New-QaUiaProof -Action 'click-by-name' -RequestedName $Name -MatchedName $element.Current.Name `
    -ControlType $element.Current.ControlType.ProgrammaticName.Replace('ControlType.', '') `
    -Rect (Convert-QaUiaRect $rect) -Invoked $invoked
}

function Set-QaUiaNamedValue {
  param(
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][string]$Text,
    [string]$ControlType,
    $Root
  )
  $element = Find-QaUiaElementByName -Name $Name -ControlType $ControlType -Root $Root
  if ($null -eq $element) { throw "UIA value target not found: $Name" }
  $set = $false
  try {
    $value = $element.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $value.SetValue($Text)
    $set = $true
  } catch {
    [void]$element.SetFocus()
    Start-Sleep -Milliseconds 80
    [System.Windows.Forms.SendKeys]::SendWait('^a')
    Start-Sleep -Milliseconds 40
    [System.Windows.Forms.SendKeys]::SendWait($Text)
    $set = $true
  }
  return New-QaUiaProof -Action 'set-value' -RequestedName $Name -MatchedName $element.Current.Name `
    -ControlType $element.Current.ControlType.ProgrammaticName.Replace('ControlType.', '') `
    -Rect (Convert-QaUiaRect $element.Current.BoundingRectangle) -TypedValue $Text -Invoked $set
}

function Set-QaUiaFolderPickerPath {
  param(
    [Parameter(Mandatory = $true)][string]$FolderPath,
    $Root
  )
  $lastError = $null
  foreach ($name in @('Folder:', 'File name:')) {
    try {
      return Set-QaUiaNamedValue -Name $name -Text $FolderPath -Root $Root
    } catch {
      $lastError = $_
    }
  }
  Initialize-QaUiaRuntime
  if ($null -eq $Root) { $Root = Get-QaUiaRoot }
  $editType = New-Object System.Windows.Automation.PropertyCondition(
    [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
    [System.Windows.Automation.ControlType]::Edit)
  $edits = $Root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $editType)
  foreach ($el in $edits) {
    $n = $el.Current.Name
    if ($n -like 'Folder*' -or $n -like '*File name*') {
      $valueSet = $false
      try {
        $value = $el.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
        $value.SetValue($FolderPath)
        $valueSet = $true
      } catch {
        [void]$el.SetFocus()
        Start-Sleep -Milliseconds 80
        [System.Windows.Forms.SendKeys]::SendWait('^a')
        Start-Sleep -Milliseconds 40
        [System.Windows.Forms.SendKeys]::SendWait($FolderPath)
        $valueSet = $true
      }
      return (New-QaUiaProof -Action 'set-value' -RequestedName 'Folder:' -MatchedName $n `
          -ControlType 'Edit' -Rect (Convert-QaUiaRect $el.Current.BoundingRectangle) -TypedValue $FolderPath -Invoked $valueSet)
    }
  }
  throw "Folder picker path field was not found. Last error: $lastError"
}

function Confirm-QaUiaFolderPicker {
  param($Root)
  if ($null -eq $Root) { $Root = Get-QaUiaRoot }
  # Windows common-item dialogs expose a Button named Select Folder at the root.
  # There is often no Pane/Window with that name.
  foreach ($name in @('Select Folder', 'OK')) {
    $button = Find-QaUiaElementByName -Name $name -ControlType 'Button' -Root $Root
    if ($null -ne $button) {
      $proof = Invoke-QaUiaClickByName -Name $name -ControlType 'Button' -Root $Root
      $proof.action = 'folder-picker'
      Assert-QaUiaProof $proof
      return $proof
    }
  }
  throw 'Folder picker confirm button (Select Folder / OK) was not found.'
}

function Save-QaUiaScreenshot {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [string]$Parent,
    $Element
  )
  Initialize-QaUiaRuntime
  $full = Assert-QaUiaOutputPath -Path $Path -Kind png -Parent $Parent
  $bounds = $null
  if ($null -ne $Element) { $bounds = $Element.Current.BoundingRectangle }
  if ($null -eq $bounds -or $bounds.Width -lt 2 -or $bounds.Height -lt 2) {
    $bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $left = $bounds.X; $top = $bounds.Y; $width = $bounds.Width; $height = $bounds.Height
  } else {
    $left = [int]$bounds.X; $top = [int]$bounds.Y
    $width = [int]$bounds.Width; $height = [int]$bounds.Height
  }
  $bitmap = New-Object System.Drawing.Bitmap $width, $height
  $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
  try {
    $graphics.CopyFromScreen($left, $top, 0, 0, (New-Object System.Drawing.Size $width, $height))
    $directory = Split-Path -Parent $full
    if (-not (Test-Path -LiteralPath $directory)) {
      throw "Screenshot directory does not exist: $directory"
    }
    $bitmap.Save($full, [System.Drawing.Imaging.ImageFormat]::Png)
  } finally {
    $graphics.Dispose()
    $bitmap.Dispose()
  }
  return (New-QaUiaProof -Action 'screenshot' -RequestedName 'screenshot' -ScreenshotPath $full -Rect @{
      x = $left; y = $top; w = $width; h = $height
    })
}

function Invoke-QaUiaSelfTest {
  $script:QaUiaSelfTestChecks = 0
  function Check([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw "UIA SelfTest failed: $Message" }
    $script:QaUiaSelfTestChecks++
  }
  function Reject([scriptblock]$Action, [string]$Message) {
    $rejected = $false
    try { & $Action | Out-Null } catch { $rejected = $true }
    Check $rejected $Message
  }

  $candidates = Get-QaUiaNameCandidates 'Select Folder'
  Check ($candidates -contains 'Select Folder') 'exact Select Folder candidate'
  Check ($candidates -contains ' Select Folder') 'leading-space Select Folder candidate'
  Check ((Select-QaUiaObservedName -Requested 'Select Folder' -Observed @(' Select Folder')) -ceq ' Select Folder') 'match leading-space observed name'
  Check ((Select-QaUiaObservedName -Requested 'OK' -Observed @(' OK', 'Open')) -ceq ' OK') 'match leading-space OK'
  Check ($null -eq (Select-QaUiaObservedName -Requested 'Select Folder' -Observed @('Open', 'Cancel'))) 'unknown name is not matched'
  Check ((Select-QaUiaObservedName -Requested 'Folder:' -Observed @('Folder:', 'File name:')) -ceq 'Folder:') 'Folder: field exact match'
  $finiteRect = Convert-QaUiaRect ([pscustomobject]@{ X = 1.4; Y = 3.6; Width = 24; Height = 24 })
  Check ($finiteRect.x -eq 1 -and $finiteRect.y -eq 4 -and $finiteRect.w -eq 24) 'rounded finite UIA rect'
  $infiniteRect = Convert-QaUiaRect ([pscustomobject]@{ X = [double]::PositiveInfinity; Y = 0; Width = 24; Height = 24 })
  Check ($infiniteRect.x -eq 0 -and $infiniteRect.w -eq 24) 'infinite UIA X becomes 0'

  $proof = New-QaUiaProof -Action 'click-by-name' -RequestedName 'Select Folder' -MatchedName ' Select Folder' `
    -ControlType 'Button' -Rect @{ x = 1; y = 2; w = 24; h = 24 } -Invoked $true
  Assert-QaUiaProof $proof
  Check ($proof.matchedName -ceq ' Select Folder') 'proof records the leading-space name'
  Reject { New-QaUiaProof -Action 'click-by-name' -RequestedName 'Select Folder' -ControlType 'Hyperlink' } 'reject unknown control type'
  $checkProof = New-QaUiaProof -Action 'click-by-name' -RequestedName 'Include folders' -MatchedName 'Include folders' `
    -ControlType 'CheckBox' -Rect @{ x = 1; y = 2; w = 24; h = 24 } -Invoked $true
  Assert-QaUiaProof $checkProof
  Check ($checkProof.controlType -ceq 'CheckBox') 'proof allows CheckBox control type'
  Reject { Get-QaUiaNameCandidates '   ' } 'reject whitespace-only name'

  $jsonPath = Assert-QaUiaOutputPath -Path 'C:\CodeHangarOutput\guest-uia-last.json' -Kind json -Parent 'C:\CodeHangarOutput'
  Check ($jsonPath -eq 'C:\CodeHangarOutput\guest-uia-last.json') 'JSON proof path containment'
  Reject { Assert-QaUiaOutputPath -Path 'C:\CodeHangarOutput\..\Windows\temp.json' -Kind json -Parent 'C:\CodeHangarOutput' } 'reject JSON traversal'
  Reject { Assert-QaUiaOutputPath -Path 'C:\CodeHangarOutput\shot.txt' -Kind png -Parent 'C:\CodeHangarOutput' } 'reject non-PNG screenshot'

  $parseErrors = $null
  $parseTokens = $null
  [void][Management.Automation.Language.Parser]::ParseFile($script:QaUiaScriptPath, [ref]$parseTokens, [ref]$parseErrors)
  Check ($parseErrors.Count -eq 0) 'PowerShell parser: qa-native-ui-uia.ps1'
  Check (-not ((Get-Content -LiteralPath $script:QaUiaScriptPath -Raw) -match '[^\x00-\x7f]')) 'ASCII UIA script source'
  Check ($null -eq (Get-Variable -Name QaUiaRuntimeReady -Scope Script -ErrorAction SilentlyContinue)) 'SelfTest did not load UI Automation'
  "PASS: $script:QaUiaSelfTestChecks pure native-UI UIA checks; no COM, screenshot, application or Sandbox actions."
}

if ($SelfTest) {
  Invoke-QaUiaSelfTest
  return
}
