[CmdletBinding()]
param([Parameter(Mandatory)][string]$Installer)

$ErrorActionPreference = 'Stop'
$clsid = '{1FC34C90-3112-45ED-9E84-DD4B5059E886}'
$langProfile = '{261469A0-B4F8-4619-B775-63AD3D3657E8}'
$dir = Join-Path ([IO.Path]::GetTempPath()) ('Chengyi IME ' + [Guid]::NewGuid().ToString('N'))
$log = "$dir.log"
$keys = @{
    'native COM server' = "HKLM:\SOFTWARE\Classes\CLSID\$clsid\InProcServer32"
    'x86 COM server' = "HKLM:\SOFTWARE\WOW6432Node\Classes\CLSID\$clsid\InProcServer32"
    'TSF profile' = "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$clsid\LanguageProfile\0x00000404\$langProfile"
}

try {
    # The installer leaves the daemon running, so wait for the installer alone, not its process tree.
    $p = Start-Process -FilePath $Installer -PassThru -ArgumentList @(
        '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', ('/DIR="' + $dir + '"'), ('/LOG="' + $log + '"'))
    if (!$p.WaitForExit(600000)) { throw 'The installer did not finish in 10 minutes.' }
    if ($p.ExitCode -ne 0) { throw "The installer exited with code $($p.ExitCode)." }
    foreach ($name in $keys.Keys) {
        if (!(Test-Path -LiteralPath $keys[$name])) { throw "The installer did not register the $name." }
    }
    $server = (Get-ItemProperty -LiteralPath $keys['native COM server']).'(default)'
    if ([IO.Path]::GetFullPath($server) -ine (Join-Path $dir 'chengyi-tsf.dll')) {
        throw "The native COM server points to $server."
    }
    if (!(Test-Path -LiteralPath (Join-Path $dir 'chengyi-ime-daemon.exe'))) { throw 'The daemon was not installed.' }
    Write-Host 'Installed the package silently and registered both TSF DLLs.'

    $p = Start-Process -FilePath (Join-Path $dir 'unins000.exe') -PassThru `
        -ArgumentList @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
    if (!$p.WaitForExit(600000)) { throw 'The uninstaller did not finish in 10 minutes.' }
    if ($p.ExitCode -ne 0) { throw "The uninstaller exited with code $($p.ExitCode)." }
    $deadline = [DateTime]::UtcNow.AddSeconds(120)
    while ((Test-Path -LiteralPath $keys['native COM server']) -and [DateTime]::UtcNow -lt $deadline) {
        Start-Sleep -Milliseconds 500
    }
    foreach ($name in $keys.Keys) {
        if (Test-Path -LiteralPath $keys[$name]) { throw "The uninstaller left the $name registered." }
    }
    Write-Host 'Uninstalled the package and removed the TSF registration.'
} catch {
    Get-Content -LiteralPath $log -ErrorAction SilentlyContinue
    throw
}
