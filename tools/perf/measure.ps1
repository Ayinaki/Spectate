# Measures a live Spectate run and writes one CSV row per sample plus a summary
# shaped like the README performance table.
#
# Windows PowerShell 5.1 only. No admin rights, no installs, no WizTree.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools/perf/measure.ps1 `
#       -Channel xqc -Seconds 60 -Output perf-xqc-1080p60.csv
#
# The app has no command line channel option, so the script writes the channel
# (and a 1280x720 window) into the app's settings.json for the run, then puts
# the original file back, byte for byte, after it stops the app.

[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Channel,
    [Parameter(Mandatory = $true)][int]$Seconds,
    [Parameter(Mandatory = $true)][string]$Output,
    [string]$AppPath = '',
    [string]$MpvPath = ''
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

# Fixed so two runs compare. The warm-up is not a parameter on purpose.
$WarmupSeconds = 30
$WindowWidth = 1280
$WindowHeight = 720
$WindowSize = '1280x720'
$PlaybackTimeoutSeconds = 180
$CounterNames = @(
    '\GPU Engine(*)\Utilization Percentage',
    '\GPU Process Memory(*)\Dedicated Usage'
)

$invariant = [System.Globalization.CultureInfo]::InvariantCulture

function Write-Step([string]$text) {
    Write-Host $text
}

function Format-Number($value, [int]$decimals) {
    if ($null -eq $value) { return '' }
    ([double]$value).ToString('F' + $decimals, $invariant)
}

function Get-Median([double[]]$values) {
    $sorted = @($values | Sort-Object)
    $count = $sorted.Count
    if ($count -eq 0) { return $null }
    if ($count % 2 -eq 1) { return [double]$sorted[[int](($count - 1) / 2)] }
    return ([double]$sorted[$count / 2 - 1] + [double]$sorted[$count / 2]) / 2.0
}

function Format-Stat($values, [int]$decimals, [string]$unit = '') {
    $present = @($values | Where-Object { $null -ne $_ })
    if ($present.Count -eq 0) { return 'n/a' }
    $median = Get-Median $present
    $min = ($present | Measure-Object -Minimum).Minimum
    $max = ($present | Measure-Object -Maximum).Maximum
    return ((Format-Number $median $decimals) + $unit + ' [' + (Format-Number $min $decimals) + ' - ' + (Format-Number $max $decimals) + ']')
}

function Format-Megabytes($bytes) {
    if ($null -eq $bytes) { return '' }
    Format-Number ([double]$bytes / 1MB) 0
}

function Get-ProcessTree([int]$rootPid) {
    $all = Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId
    $found = New-Object System.Collections.Generic.HashSet[int]
    [void]$found.Add($rootPid)
    $grew = $true
    while ($grew) {
        $grew = $false
        foreach ($p in $all) {
            if ($found.Contains([int]$p.ParentProcessId) -and -not $found.Contains([int]$p.ProcessId)) {
                [void]$found.Add([int]$p.ProcessId)
                $grew = $true
            }
        }
    }
    return @($found)
}

# --- Resolve the app -------------------------------------------------------

$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if (-not $AppPath) {
    $candidates = @(
        (Join-Path $repo 'target\release\spectate.exe'),
        (Join-Path $env:LOCALAPPDATA 'Programs\Spectate\spectate.exe'),
        (Join-Path $repo 'target\debug\spectate.exe')
    )
    $AppPath = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
}
if (-not $AppPath -or -not (Test-Path $AppPath)) {
    throw "No Spectate build found. Build one or pass -AppPath."
}
$AppPath = (Resolve-Path $AppPath).Path
$exeDir = Split-Path -Parent $AppPath
if ($AppPath -match '\\target\\debug\\') {
    Write-Warning 'This is a debug build. Its CPU numbers are not comparable to a release build.'
}

$versionFile = [System.IO.Path]::GetTempFileName()
try {
    Start-Process -FilePath $AppPath -ArgumentList '--version' -RedirectStandardOutput $versionFile -Wait -NoNewWindow | Out-Null
    $appVersion = (Get-Content -LiteralPath $versionFile -Raw | Out-String).Trim()
} finally {
    Remove-Item -LiteralPath $versionFile -Force -ErrorAction SilentlyContinue
}
if (-not $appVersion) { $appVersion = 'unknown (--version printed nothing)' }

# mpv is not part of the repo. Use the caller's choice, then the places this
# project keeps it.
$mpvExe = $env:SPECTATE_MPV
$mpvCandidates = @(
    $MpvPath,
    (Join-Path $exeDir 'tools\mpv\mpv.exe'),
    (Join-Path $repo 'tools\mpv\mpv.exe'),
    (Join-Path (Get-Location).Path 'tools\mpv\mpv.exe')
)
foreach ($candidate in $mpvCandidates) {
    if ($candidate -and (Test-Path $candidate)) { $mpvExe = (Resolve-Path $candidate).Path; break }
}
if (-not $mpvExe -or -not (Test-Path $mpvExe)) {
    throw 'mpv.exe not found. Put it in tools\mpv, set SPECTATE_MPV, or pass -MpvPath.'
}

# --- Config location and settings backup -----------------------------------

if (Test-Path (Join-Path $exeDir 'portable.txt')) {
    $configDir = Join-Path $exeDir 'config'
} else {
    $configDir = Join-Path $env:APPDATA 'Spectate'
}
$settingsPath = Join-Path $configDir 'settings.json'
$logPath = Join-Path $configDir 'spectate.log'

$running = @(Get-Process -Name spectate -ErrorAction SilentlyContinue)
if ($running.Count -gt 0) {
    throw "Spectate is already running (pid $($running[0].Id)). Close it, then run the measurement."
}

$hadSettings = Test-Path $settingsPath
$settingsBytes = $null
if ($hadSettings) {
    $settingsBytes = [System.IO.File]::ReadAllBytes($settingsPath)
}

$channelLogin = $Channel.Trim().TrimStart('#').Trim().ToLowerInvariant()
if (-not $channelLogin) { throw 'The channel name is empty.' }

$previousAutoplay = $env:SPECTATE_AUTOPLAY
$previousPlacement = $env:SPECTATE_WINDOW_PLACEMENT
$previousMpv = $env:SPECTATE_MPV
$appProcess = $null
$samplePids = @()
$rows = New-Object System.Collections.Generic.List[object]

function Restore-Settings {
    if ($hadSettings) {
        [System.IO.File]::WriteAllBytes($settingsPath, $settingsBytes)
    } elseif (Test-Path $settingsPath) {
        Remove-Item -LiteralPath $settingsPath -Force
    }
}

try {
    if (-not (Test-Path $configDir)) {
        New-Item -ItemType Directory -Path $configDir -Force | Out-Null
    }
    $settings = if ($hadSettings) {
        Get-Content -LiteralPath $settingsPath -Raw | ConvertFrom-Json
    } else {
        [pscustomobject]@{}
    }
    if (-not $settings.PSObject.Properties['channel']) {
        $settings | Add-Member -NotePropertyName channel -NotePropertyValue $channelLogin
    } else {
        $settings.channel = $channelLogin
    }
    $windowSetting = [pscustomobject]@{ width = [double]$WindowWidth; height = [double]$WindowHeight }
    if (-not $settings.PSObject.Properties['window']) {
        $settings | Add-Member -NotePropertyName window -NotePropertyValue $windowSetting
    } else {
        $settings.window = $windowSetting
    }
    $json = $settings | ConvertTo-Json -Depth 32
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($settingsPath, $json, $utf8NoBom)

    # --- Launch ------------------------------------------------------------

    $env:SPECTATE_AUTOPLAY = '1'
    $env:SPECTATE_WINDOW_PLACEMENT = 'saved'
    $env:SPECTATE_MPV = $mpvExe

    $commandLine = '$env:SPECTATE_AUTOPLAY=1; $env:SPECTATE_WINDOW_PLACEMENT=saved; '
    $commandLine += '$env:SPECTATE_MPV="' + $mpvExe + '"; '
    $commandLine += '& "' + $AppPath + '"'

    Write-Step ''
    Write-Step ('App:       ' + $AppPath)
    Write-Step ('Version:   ' + $appVersion)
    Write-Step ('Channel:   ' + $channelLogin)
    Write-Step ('Window:    ' + $WindowSize + ' (bottom of the secondary display)')
    Write-Step ('Warm-up:   ' + $WarmupSeconds + ' s, then ' + $Seconds + ' s of samples')
    Write-Step ('Output:    ' + [System.IO.Path]::GetFullPath($Output))
    Write-Step ('Command:   ' + $commandLine)
    Write-Step ('mpv:       ' + $mpvExe)
    Write-Step ('Settings:  ' + $settingsPath + ' (restored after the run)')
    Write-Step ''

    $logOffset = 0
    if (Test-Path $logPath) { $logOffset = (Get-Item -LiteralPath $logPath).Length }

    $appProcess = Start-Process -FilePath $AppPath -WorkingDirectory $repo -PassThru
    Write-Step ('Launched pid ' + $appProcess.Id + '. Waiting for playback...')

    # --- Wait for playback -------------------------------------------------

    $startedAt = Get-Date
    $deadline = $startedAt.AddSeconds($PlaybackTimeoutSeconds)
    $playing = $false
    $logTail = ''
    while ((Get-Date) -lt $deadline) {
        if (Test-Path $logPath) {
            $length = (Get-Item -LiteralPath $logPath).Length
            if ($length -lt $logOffset) { $logOffset = 0 }   # rotated
            if ($length -gt $logOffset) {
                $stream = [System.IO.File]::Open($logPath, 'Open', 'Read', 'ReadWrite')
                try {
                    $stream.Seek($logOffset, 'Begin') | Out-Null
                    $reader = New-Object System.IO.StreamReader($stream)
                    $newText = $reader.ReadToEnd()
                    $reader.Dispose()
                } finally { $stream.Dispose() }
                $logOffset = $length
                $logTail = ($logTail + $newText)
                if ($logTail.Length -gt 20000) { $logTail = $logTail.Substring($logTail.Length - 20000) }
                foreach ($line in ($newText -split "`r?`n")) {
                    if ($line -match 'could not start mpv') {
                        throw ('mpv did not start: ' + $line.Trim())
                    }
                    if ($line -match 'playback started' -and $line -match ('channel="?' + [regex]::Escape($channelLogin))) {
                        $playing = $true
                        break
                    }
                }
                if ($playing) { break }
            }
        }
        Start-Sleep -Milliseconds 500
    }

    if (-not $playing) {
        Write-Step ''
        Write-Step ('No playback started for "' + $channelLogin + '" within ' + $PlaybackTimeoutSeconds + ' s.')
        Write-Step 'The channel may be offline, or the app failed to resolve it. Last log lines:'
        Write-Step $logTail
        throw 'No playback.'
    }

    $playbackAt = Get-Date
    Write-Step ('Playback started. Warming up for ' + $WarmupSeconds + ' s.')
    Start-Sleep -Seconds $WarmupSeconds

    # --- Fixed window size -------------------------------------------------

    Add-Type -AssemblyName System.Windows.Forms | Out-Null
    if (-not ('PerfWindow' -as [type])) {
        Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class PerfWindow {
    [DllImport("user32.dll")]
    public static extern bool SetWindowPos(IntPtr hWnd, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")]
    public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
}
'@
    }
    $hwnd = [IntPtr]::Zero
    for ($i = 0; $i -lt 40; $i++) {
        $hwnd = (Get-Process -Id $appProcess.Id).MainWindowHandle
        if ($hwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 250
    }
    $placedRect = $null
    if ($hwnd -ne [IntPtr]::Zero) {
        $screens = [System.Windows.Forms.Screen]::AllScreens
        $screen = $screens | Where-Object { -not $_.Primary } | Select-Object -First 1
        if (-not $screen) { $screen = $screens | Select-Object -First 1 }
        $work = $screen.WorkingArea
        $x = $work.X + [int](($work.Width - $WindowWidth) / 2)
        $y = $work.Y + $work.Height - $WindowHeight
        [PerfWindow]::SetWindowPos($hwnd, [IntPtr]::Zero, $x, $y, $WindowWidth, $WindowHeight, 0x0014) | Out-Null
        Start-Sleep -Milliseconds 500
        $rect = New-Object PerfWindow+RECT
        if ([PerfWindow]::GetWindowRect($hwnd, [ref]$rect)) {
            $placedRect = '' + ($rect.Right - $rect.Left) + 'x' + ($rect.Bottom - $rect.Top)
        }
    } else {
        Write-Warning 'No main window handle. The run continues at the size the app chose.'
    }

    # --- Sample ------------------------------------------------------------

    $cores = [Environment]::ProcessorCount
    $haveGpuEngine = $true
    $haveGpuMemory = $true
    try {
        Get-Counter -Counter '\GPU Engine(*)\Utilization Percentage' -MaxSamples 1 -ErrorAction Stop | Out-Null
    } catch {
        $haveGpuEngine = $false
        Write-Warning ('GPU Engine counter unavailable: ' + $_.Exception.Message + '. That column stays empty.')
    }
    try {
        Get-Counter -Counter '\GPU Process Memory(*)\Dedicated Usage' -MaxSamples 1 -ErrorAction Stop | Out-Null
    } catch {
        $haveGpuMemory = $false
        Write-Warning ('GPU Process Memory counter unavailable: ' + $_.Exception.Message + '. That column stays empty.')
    }

    $csvFull = [System.IO.Path]::GetFullPath($Output)
    $csvDir = Split-Path -Parent $csvFull
    if ($csvDir -and -not (Test-Path $csvDir)) { New-Item -ItemType Directory -Path $csvDir -Force | Out-Null }
    $writer = New-Object System.IO.StreamWriter($csvFull, $false)
    $writer.WriteLine('sample,timestamp_utc,elapsed_s,cpu_total_s,cpu_s_delta,cpu_pct_one_core,cpu_pct_all_cores,working_set_mb,private_mb,gpu_engine_pct,gpu_dedicated_mb,dropped_frames')

    $previousCpu = $null
    $previousAt = $null
    Write-Step ('Sampling ' + $Seconds + ' s at about 1 Hz...')
    try {
        for ($sample = 1; $sample -le $Seconds; $sample++) {
            Start-Sleep -Milliseconds 800
            $now = [DateTime]::UtcNow
            $samplePids = @(Get-ProcessTree $appProcess.Id)
            $procs = @(Get-Process -Id $samplePids -ErrorAction SilentlyContinue)
            $cpuTotal = 0.0
            $workingSet = 0L
            $privateBytes = 0L
            foreach ($p in $procs) {
                $cpuTotal += $p.TotalProcessorTime.TotalSeconds
                $workingSet += $p.WorkingSet64
                $privateBytes += $p.PrivateMemorySize64
            }
            $elapsed = if ($previousAt) { ($now - $previousAt).TotalSeconds } else { 0.0 }
            $delta = if ($null -ne $previousCpu) { $cpuTotal - $previousCpu } else { $null }
            $pctOne = if ($delta -ne $null -and $elapsed -gt 0) { ($delta / $elapsed) * 100.0 } else { $null }
            $pctAll = if ($pctOne -ne $null) { $pctOne / $cores } else { $null }

            $gpuEngine = $null
            $gpuDedicated = $null
            if ($haveGpuEngine -or $haveGpuMemory) {
                try {
                    $samples = (Get-Counter -Counter $CounterNames -MaxSamples 1 -ErrorAction Stop).CounterSamples
                    $pattern = '^pid_(' + ($samplePids -join '|') + ')_'
                    $engineValues = @($samples | Where-Object { $_.Path -match 'gpu engine' -and $_.InstanceName -match $pattern } | ForEach-Object { $_.CookedValue })
                    $memoryValues = @($samples | Where-Object { $_.Path -match 'gpu process memory' -and $_.InstanceName -match $pattern } | ForEach-Object { $_.CookedValue })
                    if ($haveGpuEngine -and $engineValues.Count -gt 0) {
                        $gpuEngine = ($engineValues | Measure-Object -Sum).Sum
                    }
                    if ($haveGpuMemory -and $memoryValues.Count -gt 0) {
                        $gpuDedicated = ($memoryValues | Measure-Object -Sum).Sum
                    }
                } catch {
                    if ($haveGpuEngine) { Write-Warning ('GPU counters stopped responding at sample ' + $sample + ': ' + $_.Exception.Message) }
                    $haveGpuEngine = $false
                    $haveGpuMemory = $false
                }
            }

            $line = @(
                $sample,
                $now.ToString('o', $invariant),
                (Format-Number ($now - $playbackAt).TotalSeconds 1),
                (Format-Number $cpuTotal 2),
                (Format-Number $delta 3),
                (Format-Number $pctOne 2),
                (Format-Number $pctAll 2),
                (Format-Megabytes $workingSet),
                (Format-Megabytes $privateBytes),
                (Format-Number $gpuEngine 2),
                (Format-Megabytes $gpuDedicated),
                ''
            ) -join ','
            $writer.WriteLine($line)
            $writer.Flush()

            $rows.Add([pscustomobject]@{
                cpu_one = $pctOne
                cpu_all = $pctAll
                working_set = $workingSet / 1MB
                private = $privateBytes / 1MB
                gpu_engine = $gpuEngine
                gpu_memory = if ($gpuDedicated -ne $null) { $gpuDedicated / 1MB } else { $null }
            })

            $previousCpu = $cpuTotal
            $previousAt = $now
        }
    } finally {
        $writer.Dispose()
    }

    # --- Playback proof and dropped frames --------------------------------

    $dropped = $null
    if (Test-Path $logPath) {
        $length = (Get-Item -LiteralPath $logPath).Length
        if ($length -gt $logOffset) {
            $stream = [System.IO.File]::Open($logPath, 'Open', 'Read', 'ReadWrite')
            try {
                $stream.Seek($logOffset, 'Begin') | Out-Null
                $reader = New-Object System.IO.StreamReader($stream)
                $newText = $reader.ReadToEnd()
                $reader.Dispose()
            } finally { $stream.Dispose() }
            if ($newText -match 'dropped_frames=(\d+)') { $dropped = [int]$Matches[1] }
        }
    }

    # --- Summary -----------------------------------------------------------

    $summaryPath = $csvFull + '.summary.txt'
    $summary = New-Object System.Collections.Generic.List[string]
    $summary.Add('Spectate performance run')
    $summary.Add('app:      ' + $AppPath)
    $summary.Add('version:  ' + $appVersion)
    $summary.Add('channel:  ' + $channelLogin)
    $summary.Add('window:   ' + $(if ($placedRect) { $placedRect + ' at ' + $x + ',' + $y } else { 'unverified' }))
    $summary.Add('samples:  ' + $rows.Count + ', warm-up ' + $WarmupSeconds + ' s')
    $summary.Add('command:  ' + $commandLine)
    $summary.Add('csv:      ' + $csvFull)
    $summary.Add('')
    $summary.Add('| | Spectate |')
    $summary.Add('|---|---|')
    $summary.Add('| CPU, percent of one core | ' + (Format-Stat ($rows | ForEach-Object { $_.cpu_one }) 1) + ' |')
    $summary.Add('| CPU, percent of all ' + $cores + ' cores | ' + (Format-Stat ($rows | ForEach-Object { $_.cpu_all }) 2) + ' |')
    $summary.Add('| Memory, working set | ' + (Format-Stat ($rows | ForEach-Object { $_.working_set }) 0 ' MB') + ' |')
    $summary.Add('| GPU, engine use summed | ' + (Format-Stat ($rows | ForEach-Object { $_.gpu_engine }) 2 '%') + ' |')
    $summary.Add('| GPU, dedicated memory | ' + (Format-Stat ($rows | ForEach-Object { $_.gpu_memory }) 0 ' MB') + ' |')
    $droppedText = if ($dropped -ne $null) { [string]$dropped } else { 'not reported by Spectate' }
    $summary.Add('| Dropped frames per ' + $Seconds + ' s | ' + $droppedText + ' |')
    $summary.Add('| Private bytes | ' + (Format-Stat ($rows | ForEach-Object { $_.private }) 0 ' MB') + ' |')
    $summary.Add('')
    if ($dropped -eq $null) {
        $summary.Add('Dropped frames: the app shows them in its Stats panel only, so the column is empty.')
    }
    if (-not $haveGpuEngine) { $summary.Add('GPU engine: counter missing on this machine, column left empty.') }
    if (-not $haveGpuMemory) { $summary.Add('GPU memory: counter missing on this machine, column left empty.') }

    $summary | Set-Content -LiteralPath $summaryPath -Encoding UTF8
    Write-Step ''
    $summary | ForEach-Object { Write-Host $_ }
    Write-Step ''
    Write-Step ('CSV: ' + $csvFull)
    Write-Step ('Summary: ' + $summaryPath)
} finally {
    if ($appProcess) {
        try { $samplePids = @(Get-ProcessTree $appProcess.Id) } catch { }
        Stop-Process -Id $appProcess.Id -Force -ErrorAction SilentlyContinue
    }
    foreach ($pidToStop in $samplePids) {
        if ($pidToStop -ne $PID) {
            Stop-Process -Id $pidToStop -Force -ErrorAction SilentlyContinue
        }
    }
    Start-Sleep -Milliseconds 500
    Restore-Settings
    if ($null -eq $previousAutoplay) { Remove-Item Env:SPECTATE_AUTOPLAY -ErrorAction SilentlyContinue } else { $env:SPECTATE_AUTOPLAY = $previousAutoplay }
    if ($null -eq $previousPlacement) { Remove-Item Env:SPECTATE_WINDOW_PLACEMENT -ErrorAction SilentlyContinue } else { $env:SPECTATE_WINDOW_PLACEMENT = $previousPlacement }
    if ($null -eq $previousMpv) { Remove-Item Env:SPECTATE_MPV -ErrorAction SilentlyContinue } else { $env:SPECTATE_MPV = $previousMpv }
}
