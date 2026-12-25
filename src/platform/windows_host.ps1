# Runs inside Windows PowerShell and ends processes for the Rust side, one request line at a
# time. Every request after O works on the process object that O opened and holds, so a PID
# that Windows hands to another program in the meantime can never be hit.
# PowerShell turns an exception in a property into $null, so everything a decision depends on is
# read through its get_ method, which does throw.
# Passed on the command line, so it must not contain double quotes.
$ErrorActionPreference = 'Stop'
$tab = [string][char]9
$sid = [Security.Principal.WindowsIdentity]::GetCurrent()
$admin = (New-Object Security.Principal.WindowsPrincipal $sid).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
$sid = $sid.User.Value
$held = @{}
function Get-Failure($e) {
    while ($e.InnerException) { $e = $e.InnerException }
    if ($e -is [ArgumentException] -or $e -is [InvalidOperationException]) { return 'E' + $tab + 'gone' }
    if ($e -is [ComponentModel.Win32Exception] -and $e.NativeErrorCode -eq 5) { return 'E' + $tab + 'denied' }
    if ($e -is [ComponentModel.Win32Exception] -and $e.NativeErrorCode -eq 87) { return 'E' + $tab + 'gone' }
    'E' + $tab + ($e.Message -replace '[\t\r\n]', ' ')
}
while ($null -ne ($line = [Console]::In.ReadLine())) {
    $verb, [int]$id, [int]$ms = $line.Split(' ')
    try {
        $answer = switch -CaseSensitive ($verb) {
            'M' { 'K' + $tab + $sid }
            'A' {
                # Our own chain of parents. A parent younger than its child is a reused PID.
                $all = (New-Object Diagnostics.PerformanceCounterCategory 'Process').ReadCategory()
                $up = @{}; $born = @{}
                foreach ($i in $all['id process'].Values) {
                    $up[[int]$i.RawValue] = [int]$all['creating process id'][$i.InstanceName].RawValue
                    $born[[int]$i.RawValue] = $all['elapsed time'][$i.InstanceName].RawValue
                }
                $chain = @($PID); $at = $PID
                while ($up[$at] -and $born[$up[$at]] -and $born[$up[$at]] -le $born[$at] -and $chain -notcontains $up[$at]) { $at = $up[$at]; $chain += $at }
                'K' + $tab + ($chain -join $tab)
            }
            'O' {
                $p = [Diagnostics.Process]::GetProcessById($id)
                $null = $p.get_SafeHandle()
                $held[$id] = $p
                'K'
            }
            'I' {
                $p = $held[$id]
                $owner = $sid
                # Without admin rights full access already proves that the process is ours.
                if ($admin) { $owner = (Get-CimInstance Win32_Process -Filter ('ProcessId=' + $id) | Invoke-CimMethod -MethodName GetOwnerSid).Sid }
                if ($p.get_HasExited()) { 'E' + $tab + 'gone' } else { 'K' + $tab + $p.get_StartTime().ToFileTime() + $tab + $owner }
            }
            'S' { 'K' + $tab + [Diagnostics.Process]::GetProcessById($id).get_SessionId() }
            'T' { $held[$id].Kill(); 'K' }
            'W' { 'K' + $tab + [int]$held[$id].WaitForExit($ms) }
            'C' { $held[$id].Dispose(); $held.Remove($id); 'K' }
        }
    } catch {
        $answer = Get-Failure $_.Exception
        # Windows answers access denied for a process that has just exited.
        if ($verb -ceq 'T') { try { if ($held[$id].get_HasExited()) { $answer = 'E' + $tab + 'gone' } } catch { } }
    }
    [Console]::Out.WriteLine($answer)
    [Console]::Out.Flush()
}
