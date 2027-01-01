[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Daemon,
    [Parameter(Mandatory)][string]$SmokeClient,
    [Parameter(Mandatory)][string]$ServiceTest
)

$ErrorActionPreference = 'Stop'
$Daemon = (Resolve-Path -LiteralPath $Daemon).Path
$SmokeClient = (Resolve-Path -LiteralPath $SmokeClient).Path
$ServiceTest = (Resolve-Path -LiteralPath $ServiceTest).Path
$id = [Guid]::NewGuid().ToString('N')
$tmp = Join-Path ([IO.Path]::GetTempPath()) "chengyi-smoke-$id"
New-Item -ItemType Directory -Path $tmp | Out-Null
$endpoint = "\\.\pipe\chengyi-smoke-$id"
$oldEndpoint = $env:CHENGYI_IME_ENDPOINT
$oldAppData = $env:LOCALAPPDATA
$server = $null
try {
    $env:CHENGYI_IME_ENDPOINT = $endpoint
    $env:LOCALAPPDATA = $tmp
    New-Item -ItemType Directory -Path "$tmp/chengyi-ime" | Out-Null
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot '../../data/plugins') -Destination "$tmp/chengyi-ime" -Recurse
    $server = Start-Process -FilePath $Daemon -ArgumentList @('--endpoint', $endpoint, '--no-llm') -WorkingDirectory $tmp -RedirectStandardError "$tmp/daemon.log" -PassThru
    $deadline = [DateTime]::UtcNow.AddSeconds(15)
    do {
        if ($server.HasExited) { throw 'The daemon exited before opening its named pipe.' }
        $ready = (Get-Content -LiteralPath "$tmp/daemon.log" -Raw) -match [regex]::Escape($endpoint)
        if (!$ready) { Start-Sleep -Milliseconds 50 }
    } until ($ready -or [DateTime]::UtcNow -ge $deadline)
    if (!$ready) { throw 'The daemon did not open its named pipe.' }
    Push-Location $tmp
    try {
        & $SmokeClient daemon
        if ($LASTEXITCODE -ne 0) { throw "TSF client failed with exit code $LASTEXITCODE" }
        & $ServiceTest daemon
        if ($LASTEXITCODE -ne 0) { throw "TSF service failed with exit code $LASTEXITCODE" }
    } finally {
        Pop-Location
    }
} catch {
    Get-Content -LiteralPath "$tmp/daemon.log" -ErrorAction SilentlyContinue
    throw
} finally {
    if ($server -and !$server.HasExited) {
        $server.Kill()
        $server.WaitForExit()
    }
    $env:CHENGYI_IME_ENDPOINT = $oldEndpoint
    $env:LOCALAPPDATA = $oldAppData
    Remove-Item -LiteralPath $tmp -Recurse -Force
}
