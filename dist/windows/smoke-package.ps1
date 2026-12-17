[CmdletBinding()]
param([Parameter(Mandatory)][string]$Zip)

$ErrorActionPreference = 'Stop'
$id = [Guid]::NewGuid().ToString('N')
$tmp = Join-Path ([IO.Path]::GetTempPath()) "chengyi-package-$id"
$package = Join-Path $tmp 'archive'
$installed = Join-Path $tmp 'Installed Chengyi IME'
$endpoint = "\\.\pipe\chengyi-package-$id"
$oldAppData = $env:LOCALAPPDATA
$oldEndpoint = $env:CHENGYI_IME_ENDPOINT
$daemon = $null
$manager = $null
try {
    Expand-Archive -LiteralPath $Zip -DestinationPath $package
    $env:LOCALAPPDATA = New-Item -ItemType Directory -Path "$tmp/user-data" |
        Select-Object -ExpandProperty FullName
    $env:CHENGYI_IME_ENDPOINT = $endpoint

    & "$package/setup.ps1" -Action Install -InstallDir $installed
    Write-Host 'Installed the extracted package and registered both TSF DLLs.'

    $log = "$tmp/daemon.log"
    $daemon = Start-Process -FilePath "$installed/chengyi-ime-daemon.exe" -ArgumentList @('--no-history', '--endpoint', $endpoint) `
        -WorkingDirectory $tmp -RedirectStandardError $log -PassThru
    $deadline = [DateTime]::UtcNow.AddSeconds(30)
    do {
        if ($daemon.HasExited) { throw "The packaged daemon exited ($($daemon.ExitCode))." }
        $ready = (Get-Content -LiteralPath $log -Raw) -match [regex]::Escape($endpoint)
        if (!$ready) { Start-Sleep -Milliseconds 100 }
    } until ($ready -or [DateTime]::UtcNow -ge $deadline)
    if (!$ready) { throw 'The packaged daemon did not open its named pipe.' }
    if ((Get-Content -LiteralPath $log -Raw) -notmatch '(?m)^\[chengyi-ime\].*llama\.cpp\r?$') {
        throw 'The packaged daemon did not load the bundled model.'
    }
    Write-Host 'Started the packaged daemon and loaded the bundled CPU model.'

    $manager = Start-Process -FilePath "$installed/chengyi-ime-manager.exe" -WorkingDirectory $tmp -PassThru
    $deadline = [DateTime]::UtcNow.AddSeconds(15)
    do {
        if ($manager.HasExited) { throw "The packaged manager exited ($($manager.ExitCode))." }
        $manager.Refresh()
        $hasWindow = $manager.MainWindowHandle -ne [IntPtr]::Zero
        if (!$hasWindow) { Start-Sleep -Milliseconds 100 }
    } until ($hasWindow -or [DateTime]::UtcNow -ge $deadline)
    if (!$hasWindow) { throw 'The packaged manager did not open a window.' }
    Write-Host 'Opened the packaged Qt manager.'
} catch {
    Get-Content -LiteralPath "$tmp/daemon.log" -ErrorAction SilentlyContinue
    throw
} finally {
    try {
        foreach ($process in @($manager, $daemon)) {
            if ($process -and !$process.HasExited) {
                $process.Kill()
                $process.WaitForExit()
            }
        }
        if (Test-Path -LiteralPath "$installed/package.json") {
            & "$package/setup.ps1" -Action Unregister -InstallDir $installed
            Write-Host 'Unregistered both TSF DLLs.'
        }
    } finally {
        $env:LOCALAPPDATA = $oldAppData
        $env:CHENGYI_IME_ENDPOINT = $oldEndpoint
        if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Recurse -Force }
    }
}
