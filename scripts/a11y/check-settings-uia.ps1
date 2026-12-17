# Checks the Settings window through UI Automation, as a screen reader sees it.
# Run on an interactive desktop session with the Settings window open:
#   .\scripts\a11y\check-settings-uia.ps1 [-ProcessId 1234] [-WindowTitle 'OpenTaskbar settings']
# The script toggles one switch through TogglePattern and toggles it back, so the
# settings end where they started (nothing is saved).
[CmdletBinding()]
param(
    [ValidateRange(1, 2147483647)][int]$ProcessId,
    [string]$WindowTitle,
    [ValidateRange(1, 120)][int]$TimeoutSeconds = 10
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes

$auto = [System.Windows.Automation.AutomationElement]
$tree = [System.Windows.Automation.TreeScope]
$types = [System.Windows.Automation.ControlType]
$failures = New-Object System.Collections.Generic.List[string]

function Find-SettingsWindow {
    $windows = $auto::RootElement.FindAll(
        $tree::Children,
        [System.Windows.Automation.Condition]::TrueCondition
    )
    foreach ($window in $windows) {
        $current = $window.Current
        if ($script:ProcessId) {
            if ($current.ProcessId -ne $script:ProcessId) { continue }
        } else {
            $process = Get-Process -Id $current.ProcessId -ErrorAction SilentlyContinue
            if (-not $process -or $process.ProcessName -notlike 'opentaskbar*') { continue }
        }
        if ($script:WindowTitle -and $current.Name -ne $script:WindowTitle) { continue }
        $edit = $window.FindFirst(
            $tree::Descendants,
            (New-Object System.Windows.Automation.PropertyCondition(
                $auto::ControlTypeProperty, $types::Edit))
        )
        if ($edit) { return $window }
    }
    return $null
}

$deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
do {
    $window = Find-SettingsWindow
    if ($window) { break }
    Start-Sleep -Milliseconds 250
} while ([DateTime]::UtcNow -lt $deadline)
if (-not $window) {
    throw 'No Settings window with an edit field was found. Open Settings first, or pass -ProcessId / -WindowTitle.'
}
Write-Host "Window: '$($window.Current.Name)' (pid $($window.Current.ProcessId))"

# 1. The tree is populated.
$all = $window.FindAll($tree::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
Write-Host "Descendants: $($all.Count)"
if ($all.Count -le 0) { $failures.Add('FindAll(Descendants) returned no elements.') }

$byType = $all | Group-Object { $_.Current.ControlType.ProgrammaticName } | Sort-Object Count -Descending
$byType | ForEach-Object { Write-Host ("  {0,-28} {1}" -f $_.Name, $_.Count) }

# 2. The search field is an edit control with a name and the Value pattern.
$search = $window.FindFirst(
    $tree::Descendants,
    (New-Object System.Windows.Automation.PropertyCondition($auto::ControlTypeProperty, $types::Edit))
)
if (-not $search) {
    $failures.Add('No edit control (search field) was found.')
} else {
    $name = $search.Current.Name
    Write-Host "Search field: '$name' focusable=$($search.Current.IsKeyboardFocusable)"
    if ([string]::IsNullOrWhiteSpace($name)) { $failures.Add('The search field has no name.') }
    $valuePattern = $null
    if (-not $search.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$valuePattern)) {
        $failures.Add('The search field does not support ValuePattern.')
    }
}

# 3. Interactive controls are named.
$interactive = @($types::Button, $types::CheckBox, $types::ComboBox, $types::Slider, $types::Edit, $types::ListItem, $types::TabItem)
$unnamed = @($all | Where-Object {
        $interactive -contains $_.Current.ControlType -and [string]::IsNullOrWhiteSpace($_.Current.Name)
    })
Write-Host "Unnamed interactive controls: $($unnamed.Count)"
$unnamed | Select-Object -First 10 | ForEach-Object {
    Write-Host ("  {0} automationId={1}" -f $_.Current.ControlType.ProgrammaticName, $_.Current.AutomationId)
}
if ($unnamed.Count -gt 0) { Write-Warning "$($unnamed.Count) interactive controls have no name (listed above)." }

# 4. A switch toggles through TogglePattern and back.
$switches = $window.FindAll(
    $tree::Descendants,
    (New-Object System.Windows.Automation.PropertyCondition($auto::ControlTypeProperty, $types::CheckBox))
)
$toggled = $false
foreach ($switch in $switches) {
    $pattern = $null
    if (-not $switch.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$pattern)) { continue }
    if (-not $switch.Current.IsEnabled) { continue }
    $before = $pattern.Current.ToggleState
    $pattern.Toggle()
    $after = $before
    $wait = [DateTime]::UtcNow.AddSeconds(3)
    while ([DateTime]::UtcNow -lt $wait) {
        Start-Sleep -Milliseconds 100
        $after = $pattern.Current.ToggleState
        if ($after -ne $before) { break }
    }
    Write-Host "Toggled '$($switch.Current.Name)': $before -> $after"
    if ($after -eq $before) { $failures.Add("TogglePattern.Toggle() did not change '$($switch.Current.Name)'.") }
    $pattern.Toggle()
    Start-Sleep -Milliseconds 300
    if ($pattern.Current.ToggleState -ne $before) {
        $failures.Add("Could not restore '$($switch.Current.Name)' to $before.")
    }
    $toggled = $true
    break
}
if (-not $toggled) { $failures.Add('No enabled switch with TogglePattern was found.') }

if ($failures.Count -gt 0) {
    $failures | ForEach-Object { Write-Host "FAIL: $_" -ForegroundColor Red }
    exit 1
}
Write-Host 'PASS: Settings UI Automation tree, search field and TogglePattern verified.' -ForegroundColor Green
