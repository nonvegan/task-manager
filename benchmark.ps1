# Compares this Task Manager with the one of Windows: how long they take to start, and what they use.
# Right-click this file and choose "Run with PowerShell". It takes about four minutes.
#
# It closes and opens the two Task Managers several times, and changes nothing else. It asks for administrator
# rights, because the one of Windows runs with them and hides its numbers from programs without.
# The result is shown, copied, and saved as benchmark.md next to this file. It holds no name or account.

$ErrorActionPreference = 'Stop'
$starts = 5
$settle = 15
$watch = 30
# What this Task Manager is meant to reach.
$targets = @{ Start = 300; Open = 1; Minimized = 0.1; Memory = 50 }

function Get-Running($app) {
    [Diagnostics.Process]::GetProcessesByName($app.Process)
}

function Close-App($app) {
    if (-not (Get-Running $app)) { return }
    Get-Running $app | ForEach-Object { [void]$_.CloseMainWindow() }
    $until = [DateTime]::Now.AddSeconds(5)
    while ((Get-Running $app) -and [DateTime]::Now -lt $until) { Start-Sleep -Milliseconds 100 }
    # One that hides when minimized has no window to close.
    Get-Running $app | ForEach-Object { try { $_.Kill() } catch { } }
    $until = [DateTime]::Now.AddSeconds(10)
    while (Get-Running $app) {
        if ([DateTime]::Now -gt $until) { throw "$($app.Name) does not close." }
        Start-Sleep -Milliseconds 100
    }
    Start-Sleep -Seconds 2
}

# Milliseconds until its window is there.
function Open-App($app) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    if ($app.Arguments) { Start-Process -FilePath $app.Path -ArgumentList $app.Arguments }
    else { Start-Process -FilePath $app.Path }
    while ($true) {
        foreach ($process in Get-Running $app) {
            if ($process.MainWindowHandle -ne [IntPtr]::Zero) {
                $time = $clock.Elapsed.TotalMilliseconds
                $app.Window = $process.MainWindowHandle
                return $time
            }
        }
        if ($clock.Elapsed.TotalSeconds -gt 60) { throw "The window of $($app.Name) did not appear." }
        Start-Sleep -Milliseconds 5
    }
}

# Reads lines such as "list_ms=94.1" that this Task Manager writes about itself.
function Read-Numbers($file) {
    $numbers = [ordered]@{}
    foreach ($line in Get-Content -LiteralPath $file) {
        $name, $value = $line -split '=', 2
        if ($value) { $numbers[$name] = [double]::Parse($value, [Globalization.CultureInfo]::InvariantCulture) }
    }
    return $numbers
}

# Milliseconds from the start of the program until its list was filled and drawn, and the steps before that.
function Read-Start {
    $until = [DateTime]::Now.AddSeconds(10)
    while ([DateTime]::Now -lt $until) {
        if (Test-Path -LiteralPath $times) {
            $numbers = Read-Numbers $times
            if ($numbers.Contains('list_ms')) { return $numbers }
        }
        Start-Sleep -Milliseconds 50
    }
    throw "$($ours.Name) did not say when its list was filled."
}

# Percent of the whole processor that it uses, over some time.
function Watch-Work($app) {
    $before = (Get-Running $app | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Seconds $watch
    $after = (Get-Running $app | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum
    if (-not (Get-Running $app)) { throw "$($app.Name) was closed meanwhile." }
    return 100 * ($after - $before) / $clock.Elapsed.TotalSeconds / [Environment]::ProcessorCount
}

# The same number that Task Manager shows as memory.
function Get-Memory($app) {
    $ids = @(Get-Running $app | ForEach-Object { $_.Id })
    $rows = @(Get-CimInstance -ClassName Win32_PerfRawData_PerfProc_Process | Where-Object { $ids -contains $_.IDProcess })
    if (-not $rows) { throw 'Windows does not tell how much memory the programs use.' }
    return ($rows | Measure-Object -Property WorkingSetPrivate -Sum).Sum / 1MB
}

function Get-Middle($numbers) {
    $sorted = @($numbers | Sort-Object)
    return $sorted[[int][Math]::Floor($sorted.Count / 2)]
}

# With a point, whatever the language of Windows is.
function Write-Number([double]$number, [string]$form, [string]$unit) {
    return $number.ToString($form, [Globalization.CultureInfo]::InvariantCulture) + $unit
}

function Write-Row($what, $number, $other, $form, $unit, $target) {
    $theirs = if ($null -eq $other) { 'cannot be measured' } else { Write-Number $other $form $unit }
    $goal = ''
    $met = ''
    if ($null -ne $target) {
        $goal = 'under ' + (Write-Number $target '0.#' $unit)
        $met = if ($number -lt $target) { 'met' } else { '**missed**' }
    }
    return "| $what | $(Write-Number $number $form $unit) | $theirs | $goal | $met |"
}

function Write-Times($numbers) {
    return @($numbers | ForEach-Object { Write-Number $_ '0' '' }) -join ', '
}

# Again with administrator rights, in a new window.
$me = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    try {
        $again = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"")
        Start-Process -FilePath 'powershell.exe' -Verb RunAs -ArgumentList $again
    }
    catch {
        Write-Host 'Without administrator rights, the Task Manager of Windows cannot be measured.' -ForegroundColor Red
        [void](Read-Host 'Press Enter to close')
    }
    exit
}

$times = Join-Path ([IO.Path]::GetTempPath()) "task-manager-times-$PID.txt"
$costs = Join-Path ([IO.Path]::GetTempPath()) "task-manager-costs-$PID.txt"
$apps = @()
$open = @()
try {
    $path = @('dist\task-manager.exe', 'task-manager.exe') | ForEach-Object { Join-Path $PSScriptRoot $_ } |
        Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    if (-not $path) { throw 'task-manager.exe is not here. Put it next to this file, or in the folder dist.' }
    if ($path.StartsWith('\\')) {
        throw 'This folder is not on a drive of Windows, so the start would be too slow. Copy it to one first.'
    }
    $ours = @{
        Name = 'This one'; Process = 'task-manager'; Path = $path
        Arguments = "--page processes --startup-times `"$times`""; Times = @(); Starts = @()
    }
    $theirs = @{
        Name = 'Windows'; Process = 'Taskmgr'; Path = (Join-Path $env:SystemRoot 'System32\Taskmgr.exe')
        Arguments = $null; Times = @()
    }
    $key = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe'
    if ((Test-Path -LiteralPath $key) -and (Get-ItemProperty -LiteralPath $key).Debugger) {
        throw ('Windows opens another program instead of its own Task Manager. Turn that off first: ' +
            'Settings, "Open this instead of the Windows Task Manager".')
    }

    Write-Host 'This closes both Task Managers and opens them several times, for about four minutes.'
    Write-Host 'Both should be set to the normal update speed, and the one of Windows to its page Processes,'
    Write-Host 'with "More details", not the small list.'
    Write-Host 'Close what else is busy, and leave mouse and keyboard alone meanwhile.'
    [void](Read-Host 'Press Enter to begin')
    $apps = @($ours, $theirs)
    $open = @($apps | Where-Object { Get-Running $_ })
    Add-Type -Namespace Benchmark -Name Window -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr window, int how);
[DllImport("user32.dll")] public static extern bool IsIconic(IntPtr window);
[DllImport("winmm.dll")] public static extern uint timeBeginPeriod(uint milliseconds);
'@
    # Otherwise this script sleeps for at least 15 ms, and the start times come in steps of that. It ends with it.
    [void][Benchmark.Window]::timeBeginPeriod(1)

    foreach ($app in $apps) { Close-App $app }
    # In turns, so that both have the same conditions. The first start of each only warms up.
    foreach ($turn in 0..$starts) {
        foreach ($app in $apps) {
            Remove-Item -LiteralPath $times -ErrorAction SilentlyContinue
            $time = Open-App $app
            $steps = if ($app -eq $ours) { Read-Start } else { $null }
            if ($turn -gt 0) {
                $app.Times += $time
                if ($steps) { $app.Starts += $steps }
            }
            Write-Host ('{0}: window after {1:N0} ms{2}' -f $app.Name, $time, $(if ($turn -eq 0) { ' (does not count)' }))
            Start-Sleep -Seconds 2
            Close-App $app
        }
    }
    foreach ($app in $apps) {
        Write-Host "$($app.Name): watching it for $watch seconds, open..."
        if ($app -eq $ours) { $app.Arguments += " --costs `"$costs`"" }
        [void](Open-App $app)
        Start-Sleep -Seconds $settle
        $app.Busy = Watch-Work $app
        $app.Memory = Get-Memory $app
        Write-Host "$($app.Name): watching it for $watch seconds, minimized..."
        [void][Benchmark.Window]::ShowWindowAsync($app.Window, 6)
        Start-Sleep -Seconds 5
        if (-not [Benchmark.Window]::IsIconic($app.Window)) { throw "$($app.Name) cannot be minimized." }
        $app.Idle = Watch-Work $app
        $app.Size = (Get-Item -LiteralPath $app.Path).Length / 1MB
        $app.Version = (Get-Item -LiteralPath $app.Path).VersionInfo.ProductVersion
        Close-App $app
    }

    # It writes this when it closes.
    $parts = @('It did not say.')
    if (Test-Path -LiteralPath $costs) {
        $numbers = Read-Numbers $costs
        $parts = foreach ($when in 'open', 'minimized') {
            $list = foreach ($name in $numbers.Keys) {
                if ($name.StartsWith("${when}: ")) { "$($name.Substring($when.Length + 2)) $(Write-Number $numbers[$name] '0.00' '')" }
            }
            "- ${when}: $($list -join ', ')"
        }
    }
    $lists = @($ours.Starts | ForEach-Object { $_['list_ms'] })
    $steps = foreach ($name in $ours.Starts[0].Keys) {
        $what = $name -replace '^step_', '' -replace '^window_ms$', 'shown' -replace '^list_ms$', 'filled'
        "$what $(Write-Number (Get-Middle @($ours.Starts | ForEach-Object { $_[$name] })) '0' '')"
    }

    $system = Get-CimInstance -ClassName Win32_OperatingSystem
    $chip = (Get-CimInstance -ClassName Win32_Processor | Select-Object -First 1).Name.Trim()
    $memory = [Math]::Round($system.TotalVisibleMemorySize / 1MB)
    $lines = @(
        "| | This one $($ours.Version) | Windows $($theirs.Version) | Target | |"
        '| --- | ---: | ---: | ---: | --- |'
        (Write-Row 'Start, until the window is there' (Get-Middle $ours.Times) (Get-Middle $theirs.Times) '0' ' ms' $targets.Start)
        (Write-Row 'Start, until the list is filled (its own clock)' (Get-Middle $lists) $null '0' ' ms' $targets.Start)
        (Write-Row 'Processor, open (of all cores)' $ours.Busy $theirs.Busy '0.00' ' %' $targets.Open)
        (Write-Row 'Processor, minimized (of all cores)' $ours.Idle $theirs.Idle '0.00' ' %' $targets.Minimized)
        (Write-Row 'Memory, open' $ours.Memory $theirs.Memory '0.0' ' MB' $targets.Memory)
        (Write-Row 'Size on disk, program file' $ours.Size $theirs.Size '0.0' ' MB' $null)
        ''
        "$($system.Caption.Trim()) $($system.Version), $chip, $memory GB. Middle of $starts starts, after one that doesn't count."
        "All starts in ms: this one $(Write-Times $ours.Times); Windows $(Write-Times $theirs.Times); list filled $(Write-Times $lists)."
        'Both ran with administrator rights. This one then also measures the network speed of every process.'
        ''
        "Steps of its start, in ms: $($steps -join ', ')."
        ''
        'What its parts cost, in ms of processor time per second:'
        ''
        $parts
    )
    $text = $lines -join "`r`n"
    Write-Host ''
    Write-Host $text
    Write-Host ''
    try { Set-Clipboard -Value $text; Write-Host 'Copied. You can paste it now.' -ForegroundColor Green } catch { }
    try {
        $file = Join-Path $PSScriptRoot 'benchmark.md'
        Set-Content -LiteralPath $file -Value $text -Encoding UTF8
        Write-Host 'Saved as benchmark.md.' -ForegroundColor Green
    }
    catch { Write-Host 'benchmark.md could not be saved.' -ForegroundColor Red }
}
catch {
    Write-Host "The comparison stopped: $_" -ForegroundColor Red
}
finally {
    foreach ($app in $apps) { try { Close-App $app } catch { } }
    Remove-Item -LiteralPath $times, $costs -ErrorAction SilentlyContinue
    # As it was before. Explorer starts them without the rights of this script.
    foreach ($app in $open) { Start-Process -FilePath 'explorer.exe' -ArgumentList "`"$($app.Path)`"" }
}
[void](Read-Host 'Press Enter to close')
