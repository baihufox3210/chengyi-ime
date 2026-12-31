# Lets the elevated installer act for the other people who are signed in to this computer.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('SaveDaemonUsers', 'StartDaemons', 'RemoveKeyboards')][string]$Action,
    # Holds the SID of everyone whose daemon was running, one per line.
    [string]$List
)

$ErrorActionPreference = 'Stop'
$daemon = Join-Path $PSScriptRoot 'chengyi-ime-daemon.exe'
$tip = '0404:{1FC34C90-3112-45ED-9E84-DD4B5059E886}{261469A0-B4F8-4619-B775-63AD3D3657E8}'
# Local, domain and Microsoft Entra accounts, but no services.
$person = '^S-1-(5-21|12-1)-[0-9-]+$'

function Get-DaemonUser {
    Get-CimInstance Win32_Process -Filter "Name = 'chengyi-ime-daemon.exe'" | ForEach-Object {
        # The process can end in the meantime.
        try { (Invoke-CimMethod -InputObject $_ -MethodName GetOwnerSid).Sid } catch { Write-Warning $_ }
    } | Where-Object { $_ -match $person } | Sort-Object -Unique
}

# Runs a program in the user's own session with the rights they have when they open it
# themselves. Windows only gives the token of another user to its services, such as the task
# scheduler. Deleting the task does not end the program.
function Invoke-AsUser([string]$Sid, [string]$Program, [string]$Arguments, [switch]$Wait) {
    $name = 'Chengyi IME ' + [Guid]::NewGuid().ToString('N')
    $command = @{ Execute = $Program; WorkingDirectory = $PSScriptRoot }
    if ($Arguments) { $command.Argument = $Arguments }
    $task = @{
        TaskName = $name
        Action = New-ScheduledTaskAction @command
        Principal = New-ScheduledTaskPrincipal -UserId $Sid -LogonType Interactive -RunLevel Limited
        # Tasks have a low priority and a time limit unless told otherwise.
        Settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
            -ExecutionTimeLimit ([TimeSpan]::Zero) -Priority 4
    }
    Register-ScheduledTask @task | Out-Null
    try {
        Start-ScheduledTask -TaskName $name
        # Not run yet and queued, then running.
        $pending = @(267011, 267045)
        if ($Wait) { $pending += 267009 }
        $deadline = [DateTime]::UtcNow.AddSeconds(20)
        do {
            Start-Sleep -Milliseconds 200
            $result = (Get-ScheduledTaskInfo -TaskName $name).LastTaskResult
        } while ($result -in $pending -and [DateTime]::UtcNow -lt $deadline)
        if ($result -in $pending) { throw "$Program did not run for $Sid in time." }
        if ($result -notin 0, 267009) { throw "$Program failed for $Sid with code $result." }
    } finally {
        Unregister-ScheduledTask -TaskName $name -Confirm:$false
    }
}

# Only people who are signed in have their settings loaded.
function Get-KeyboardUser {
    Get-ChildItem 'Registry::HKEY_USERS' | ForEach-Object PSChildName | Where-Object { $_ -match $person } |
        Where-Object {
            $languages = "Registry::HKEY_USERS\$_\Control Panel\International\User Profile"
            (Test-Path -LiteralPath $languages) -and
                (Get-ChildItem -LiteralPath $languages | Where-Object { $_.Property -contains $tip })
        }
}

switch ($Action) {
    'SaveDaemonUsers' { Set-Content -LiteralPath $List -Value @(Get-DaemonUser) -Encoding Ascii }
    'StartDaemons' {
        $running = @(Get-DaemonUser)
        foreach ($sid in Get-Content -LiteralPath $List | Where-Object { $_ -match $person -and $_ -notin $running }) {
            try { Invoke-AsUser $sid $daemon } catch { Write-Warning $_ }
        }
    }
    'RemoveKeyboards' {
        $powershell = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
        $keyboard = Join-Path $PSScriptRoot 'keyboard.ps1'
        foreach ($sid in Get-KeyboardUser) {
            try {
                Invoke-AsUser $sid $powershell -Wait `
                    "-NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File `"$keyboard`" -Action Remove"
            } catch { Write-Warning $_ }
        }
    }
}
