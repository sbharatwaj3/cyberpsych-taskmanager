# Runs inside Windows PowerShell and answers one request line at a time on stdin/stdout.
# Read-only: S asks for a sample of raw counters, which the Rust side turns into rates.
# Passed on the command line, so it must not contain double quotes.
$ErrorActionPreference = 'SilentlyContinue'
$out = New-Object IO.StreamWriter([Console]::OpenStandardOutput(), (New-Object Text.UTF8Encoding($false)))
$tab = [string][char]9
$cat = @{}
foreach ($n in 'Process', 'Processor Information', 'Memory', 'PhysicalDisk', 'Network Interface', 'GPU Engine', 'Paging File', 'Thermal Zone Information') {
    if ([Diagnostics.PerformanceCounterCategory]::Exists($n)) { $cat[$n] = New-Object Diagnostics.PerformanceCounterCategory $n }
}
function Read-Counters($name) { if ($cat[$name]) { try { $cat[$name].ReadCategory() } catch { $null } } }
function Write-Record { $out.WriteLine((($args | ForEach-Object { ([string]$_) -replace '[\t\r\n]', ' ' }) -join $tab)) }

$total = (Get-CimInstance Win32_ComputerSystem -Property TotalPhysicalMemory).TotalPhysicalMemory
$session = [Diagnostics.Process]::GetCurrentProcess().SessionId
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$known = @{}      # 'pid start' -> already described
$waiting = @{}    # pid -> key and memory of a process that is not described yet
$paths = @{}
$listed = [DateTime]::MinValue
$described = @()
$titles = @{}     # path -> friendly name

while ($null -ne [Console]::In.ReadLine()) {
    $p = Read-Counters 'Process'
    $c = (Read-Counters 'Processor Information')['% processor time']
    # Every counter here is timed by TimeStamp100nSec; CounterTimeStamp runs on another clock.
    Write-Record 'T' $p['% processor time']['_total'].Sample.TimeStamp100nSec $PID
    foreach ($i in $c.Values) {
        if ($i.InstanceName -notlike '*_total') { Write-Record 'C' $i.InstanceName $i.RawValue $i.Sample.TimeStamp100nSec }
    }
    $free = 0
    foreach ($i in (Read-Counters 'Memory')['available bytes'].Values) { $free = $i.RawValue }
    $page = (Read-Counters 'Paging File')['% usage']['_total']
    Write-Record 'M' $total $free $page.Sample.RawValue $page.Sample.BaseValue
    $d = Read-Counters 'PhysicalDisk'
    if ($d) { Write-Record 'D' $d['disk read bytes/sec']['_total'].RawValue $d['disk write bytes/sec']['_total'].RawValue }
    $n = Read-Counters 'Network Interface'
    if ($n) { foreach ($i in $n['bytes received/sec'].Values) { Write-Record 'N' $i.InstanceName $i.RawValue $n['bytes sent/sec'][$i.InstanceName].RawValue } }
    $g = Read-Counters 'GPU Engine'
    if ($g) { foreach ($i in $g['utilization percentage'].Values) { if ($i.RawValue -ne 0) { Write-Record 'G' $i.InstanceName $i.RawValue $i.Sample.TimeStamp100nSec } } }
    $h = Read-Counters 'Thermal Zone Information'
    if ($h) { foreach ($i in $h['temperature'].Values) { Write-Record 'H' $i.InstanceName $i.RawValue } }

    $ids = $p['id process']; $born = $p['elapsed time']; $cpu = $p['% processor time']
    $ram = $p['working set - private']; $read = $p['io read bytes/sec']; $write = $p['io write bytes/sec']
    $alive = @{}
    foreach ($i in $ids.Values) {
        $id = $i.RawValue; $name = $i.InstanceName
        if ($id -eq 0) { continue }
        $start = $born[$name].RawValue
        $key = [string]$id + ' ' + $start
        $alive[$key] = $true
        if (-not $known[$key]) { $waiting[[int]$id] = @{ Key = $key; Ram = $ram[$name].RawValue } }
        $out.WriteLine('P' + $tab + $id + $tab + $start + $tab + $cpu[$name].RawValue + $tab + $ram[$name].RawValue + $tab + $read[$name].RawValue + $tab + $write[$name].RawValue + $tab + $name)
    }
    foreach ($r in $described) { $out.WriteLine($r) }
    $out.WriteLine('.')
    $out.Flush()

    # Slow lookups happen after the answer, biggest programs first, and stop in time for the
    # next request. What is left over continues after the next answer.
    $described = @()
    $budget = [Diagnostics.Stopwatch]::StartNew()
    foreach ($key in @($known.Keys)) { if (-not $alive[$key]) { $known.Remove($key) } }
    foreach ($id in @($waiting.Keys)) { if (-not $alive[$waiting[$id].Key]) { $waiting.Remove($id) } }
    if ($waiting.Count -and ([DateTime]::UtcNow - $listed).TotalSeconds -gt 5) {
        $listed = [DateTime]::UtcNow
        $paths = @{}
        foreach ($w in Get-CimInstance Win32_Process -Property ProcessId, ExecutablePath, CreationDate) { $paths[[int]$w.ProcessId] = $w }
    }
    $live = @{}
    if ($waiting.Count) { foreach ($q in [Diagnostics.Process]::GetProcesses()) { $live[$q.Id] = $q } }
    foreach ($e in @($waiting.GetEnumerator() | Sort-Object { -$_.Value.Ram })) {
        $id = $e.Key; $key = $e.Value.Key
        # Not in the list yet: ask again when it is next refreshed.
        $entry = $paths[$id]
        if (-not $entry) { continue }
        # The PID belonged to another process when the list was made. Its dates are cut to
        # microseconds.
        if ($entry.CreationDate -and [Math]::Abs($entry.CreationDate.ToFileTime() - [long]$key.Split(' ')[1]) -gt 10000) { continue }
        if ($budget.ElapsedMilliseconds -gt 600) { break }
        $known[$key] = $true
        $waiting.Remove($id)
        $owner = ''
        $q = $live[$id]
        try {
            # Windows grants full access only to our own processes. This is for display; the
            # check that counts happens again when a task is ended.
            if ($q.get_SessionId() -eq $session -and $q.get_SafeHandle()) { $owner = $sid }
        } catch { }
        $path = $entry.ExecutablePath
        $title = ''
        if ($path) {
            if (-not $titles.ContainsKey($path)) { $titles[$path] = [Diagnostics.FileVersionInfo]::GetVersionInfo($path).FileDescription }
            $title = $titles[$path]
        }
        $described += (@('I') + $key.Split(' ') + @($owner, $path, $title) | ForEach-Object { ([string]$_) -replace '[\t\r\n]', ' ' }) -join $tab
    }
    foreach ($q in $live.Values) { $q.Dispose() }
}
