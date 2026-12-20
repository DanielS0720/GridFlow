# Usage: measure-desktop.ps1 <pid> [seconds]. Samples the working set of <pid> once a second for
# 30 s (or [seconds]) and prints the maximum and the last value, in MB (Task 33, D9). Also prints
# the last private bytes, the memory only this process uses.
param([Parameter(Mandatory = $true)][int]$ProcessId, [ValidateRange(1, 3600)][int]$Seconds = 30)

$max = 0
for ($i = 0; $i -lt $Seconds; $i++) {
    $process = Get-Process -Id $ProcessId -ErrorAction Stop
    $last = $process.WorkingSet64
    $private = $process.PrivateMemorySize64
    if ($last -gt $max) { $max = $last }
    Start-Sleep -Seconds 1
}
'rss_max_mb={0:F1}' -f ($max / 1MB)
'rss_last_mb={0:F1}' -f ($last / 1MB)
'private_last_mb={0:F1}' -f ($private / 1MB)
