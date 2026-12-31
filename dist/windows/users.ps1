# Lets the elevated installer act for the other people who are signed in to this computer.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('SaveDaemonUsers', 'StartDaemons')][string]$Action,
    # Holds the SID of everyone whose daemon was running, one per line.
    [string]$List
)

$ErrorActionPreference = 'Stop'
$daemon = Join-Path $PSScriptRoot 'chengyi-ime-daemon.exe'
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
function Invoke-AsUser([string]$Sid, [string]$Program, [string]$Arguments) {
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
        # Not run yet and queued.
        $pending = @(267011, 267045)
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

switch ($Action) {
    'SaveDaemonUsers' { Set-Content -LiteralPath $List -Value @(Get-DaemonUser) -Encoding Ascii }
    'StartDaemons' {
        $running = @(Get-DaemonUser)
        foreach ($sid in Get-Content -LiteralPath $List | Where-Object { $_ -match $person -and $_ -notin $running }) {
            try { Invoke-AsUser $sid $daemon } catch { Write-Warning $_ }
        }
    }

}
