# Run from an interactive session with an idle release build.
# .\scripts\perf\measure-idle.ps1 -Seconds 60 [-ProcessId 1234]
[CmdletBinding()]
param(
    [ValidateRange(1, 86400)][int]$Seconds = 60,
    [ValidateRange(1, 2147483647)][int]$ProcessId
)

$ErrorActionPreference = 'Stop'
if ($PSBoundParameters.ContainsKey('ProcessId')) {
    $process = Get-Process -Id $ProcessId
} else {
    $candidates = @(Get-Process -Name 'opentaskbar*' -ErrorAction SilentlyContinue)
    if ($candidates.Count -ne 1) {
        $candidates | Select-Object Id, ProcessName | Out-Host
        throw 'Specify one running dock process with -ProcessId.'
    }
    $process = $candidates[0]
}

function Get-DedicatedBytes([int]$TargetId) {
    # Instance names include the adapter ID. Sum all adapters for this PID.
    $instances = Get-CimInstance -ClassName Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory -Filter "Name LIKE 'pid[_]${TargetId}[_]%'"
    if ($instances) {
        return ($instances | Measure-Object -Property DedicatedUsage -Sum).Sum
    }
    return $null
}

$gpuAvailable = $true
try { $null = Get-DedicatedBytes $process.Id }
catch {
    $gpuAvailable = $false
    Write-Warning "GPU counters unavailable. $($_.Exception.Message)"
}
$process.Refresh()
$clock = [Diagnostics.Stopwatch]::StartNew()
$previousCpu = $process.TotalProcessorTime.TotalSeconds
$previousTime = $clock.Elapsed.TotalSeconds
$samples = for ($index = 1; $index -le $Seconds; $index++) {
    $delay = [Math]::Ceiling(1000 * $index - $clock.Elapsed.TotalMilliseconds)
    if ($delay -gt 0) { Start-Sleep -Milliseconds $delay }
    $process.Refresh()
    if ($process.HasExited) { throw 'The selected process exited during measurement.' }
    $time = $clock.Elapsed.TotalSeconds
    $cpu = $process.TotalProcessorTime.TotalSeconds
    $privateBytes = $process.PrivateMemorySize64
    $workingSet = $process.WorkingSet64
    $dedicated = $null
    if ($gpuAvailable) {
        try { $dedicated = Get-DedicatedBytes $process.Id }
        catch {
            $gpuAvailable = $false
            Write-Warning "GPU counters unavailable. $($_.Exception.Message)"
        }
    }
    [pscustomobject]@{
        PrivateBytes = $privateBytes
        WorkingSetBytes = $workingSet
        CpuPercent = 100 * ($cpu - $previousCpu) / (($time - $previousTime) * [Environment]::ProcessorCount)
        GpuDedicatedBytes = $dedicated
    }
    $previousCpu = $cpu
    $previousTime = $time
}

Write-Host "$($process.ProcessName) PID $($process.Id), $Seconds samples, CPU normalized to total machine capacity"
foreach ($name in 'PrivateBytes', 'WorkingSetBytes', 'CpuPercent', 'GpuDedicatedBytes') {
    $values = @($samples | ForEach-Object { $_.$name } | Where-Object { $null -ne $_ })
    $stats = $values | Measure-Object -Minimum -Average -Maximum
    [pscustomobject]@{
        Metric = $name
        Samples = $values.Count
        Min = if ($values.Count) { $stats.Minimum } else { 'N/A' }
        Avg = if ($values.Count) { [Math]::Round($stats.Average, 4) } else { 'N/A' }
        Max = if ($values.Count) { $stats.Maximum } else { 'N/A' }
    }
}
