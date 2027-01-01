# Simulate separate interactive users without changing processes or registering tasks.
$ErrorActionPreference = 'Stop'
$scriptPath = Join-Path $PSScriptRoot 'users.ps1'
$list = [IO.Path]::GetTempFileName()
$first = 'S-1-5-21-1-2-3-1001'
$second = 'S-1-5-21-1-2-3-1002'
$third = 'S-1-5-21-1-2-3-1003'

function Get-CimInstance { $owners }
function Invoke-CimMethod($InputObject) {
    if ($InputObject -eq 'unknown') { throw 'Owner lookup failed' }
    @{ Sid = $InputObject }
}
function Get-Process { $true }
function New-ScheduledTaskAction($Execute, $WorkingDirectory) {
    if ($Execute -ne (Join-Path $WorkingDirectory 'chengyi-ime-daemon.exe')) { throw 'Wrong path' }
    $Execute
}
function New-ScheduledTaskPrincipal($UserId) { $UserId }
function New-ScheduledTaskSettingsSet { 'settings' }
function Register-ScheduledTask($Principal) {
    $attempts.Add($Principal)
    if ($Principal -eq $second) { throw 'Task registration failed' }
}
function Start-ScheduledTask {}
function Get-ScheduledTaskInfo { @{ LastTaskResult = 267009 } }
function Unregister-ScheduledTask {}

try {
    $owners = @()
    & $scriptPath -Action SaveDaemonUsers -List $list
    if ((Get-Item $list).Length) { throw 'Expected an empty list' }
    & $scriptPath -Action StartDaemons -List $list

    $blocked = $false
    try { & $scriptPath -Action SaveDaemonUsers -List (Join-Path $list 'invalid') } catch { $blocked = $true }
    if (!$blocked) { throw 'Could not detect a snapshot write failure' }

    $owners = @('unknown')
    $blocked = $false
    try { & $scriptPath -Action SaveDaemonUsers -List $list } catch { $blocked = $true }
    if (!$blocked) { throw 'An incomplete snapshot was accepted' }

    $owners = @($third, $second, $first, $first, 'S-1-5-18')
    & $scriptPath -Action SaveDaemonUsers -List $list
    if ((Get-Content $list) -join ',' -ne "$first,$second,$third") { throw 'Unexpected snapshot' }

    $owners = @($first)
    $attempts = [Collections.Generic.List[string]]::new()
    $reported = $false
    try { & $scriptPath -Action StartDaemons -List $list } catch { $reported = $_.Exception.Message.Contains($second) }
    if (!$reported -or $attempts -join ',' -ne "$second,$third") { throw 'Incomplete recovery' }
    $results = Get-Content "$list.results"
    if ($results.Count -ne 3 -or $results[2] -ne "$third started") { throw 'Missing recovery results' }
} finally {
    Remove-Item -LiteralPath $list, "$list.results", "$list.error" -ErrorAction SilentlyContinue
}
