[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Installer,
    # Also check the model and the manager, which only complete packages contain.
    [switch]$Complete,
    [string]$PreviousInstaller,
    [string]$ExpectedVersion,
    [string]$HistoryProbe
)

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

$loaded = [IntPtr]::Zero
$started = @()
Add-Type -Namespace Chengyi -Name Native -MemberDefinition @'
[DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
public static extern IntPtr LoadLibraryW(string path);
[DllImport("kernel32.dll")]
public static extern bool FreeLibrary(IntPtr module);
'@

function Install-Package([string]$Package = $Installer) {
    # The installer leaves the daemon running, so wait for the installer alone, not its process tree.
    $p = Start-Process -FilePath $Package -PassThru -ArgumentList @(
        '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', ('/DIR="' + $dir + '"'), ('/LOG="' + $log + '"'))
    if (!$p.WaitForExit(600000)) { throw 'The installer did not finish in 10 minutes.' }
    if ($p.ExitCode -ne 0) { throw "The installer exited with code $($p.ExitCode)." }
    $daemon = Join-Path $dir 'chengyi-ime-daemon.exe'
    $deadline = [DateTime]::UtcNow.AddSeconds(30)
    do {
        Start-Sleep -Milliseconds 250
        & $daemon --check | Out-Null
    } until ($LASTEXITCODE -eq 0 -or [DateTime]::UtcNow -ge $deadline)
    if ($LASTEXITCODE -ne 0) { throw 'The installed daemon does not answer.' }
}

function Assert-UserFiles {
    foreach ($path in $checks.Keys) {
        if ((Get-FileHash -LiteralPath $path).Hash -ne $checks[$path]) {
            throw "User file changed: $path"
        }
    }
}

function Test-History([string]$Version, [int]$Count, [string]$Mode) {
    Assert-UserFiles
    & $HistoryProbe $Version $Count $Mode
    if ($LASTEXITCODE -ne 0) { throw "History check failed on $Version ($Mode, $Count)" }
    Write-Host "History $Mode passed on $Version, stage $Count"
}

$checks = @{}
try {
    if ($PreviousInstaller) {
        if ($env:GITHUB_ACTIONS -ne 'true' -or !$ExpectedVersion) {
            throw 'Cross-version testing requires a disposable runner and a target version.'
        }
        $profileDir = Join-Path $env:LOCALAPPDATA 'chengyi-ime'
        $config = Join-Path $profileDir 'config'
        $plugin = Join-Path $profileDir 'plugins/upgrade-check'
        if (Test-Path $profileDir) { throw 'Expected a clean profile.' }
        New-Item -ItemType Directory -Path $plugin -Force | Out-Null
        Set-Content -LiteralPath $config -Value "typo_fixing = on`nright_context = fast" -Encoding utf8NoBOM
        Set-Content -LiteralPath "$plugin/plugin.conf" -Value "name = Upgrade`ndictionary = words.tsv" -Encoding utf8NoBOM
        Set-Content -LiteralPath "$plugin/words.tsv" -Value "升級`tㄕㄥ ㄐㄧˊ`t100" -Encoding utf8NoBOM
        foreach ($path in @($config, "$plugin/plugin.conf", "$plugin/words.tsv")) {
            $checks[$path] = (Get-FileHash -LiteralPath $path).Hash
        }
        if ($HistoryProbe) { New-Item -ItemType File -Path "$profileDir/.upgrade-test" | Out-Null }
        Install-Package $PreviousInstaller
        Assert-UserFiles
        $uninstall = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{6E3A1C52-8D47-4B0F-9C21-5F7E2A6D4B19}_is1'
        $previous = (Get-ItemProperty -LiteralPath $uninstall).DisplayVersion
        if (!$previous -or $previous -eq $ExpectedVersion) { throw 'Missing previous version.' }
        if ($HistoryProbe) {
            Test-History $previous 1 write
            $keyPath = "$profileDir/keys/history.key"
            $checks[$keyPath] = (Get-FileHash -LiteralPath $keyPath).Hash
        }
        $loaded = [Chengyi.Native]::LoadLibraryW((Join-Path $dir 'chengyi-tsf.dll'))
        if ($loaded -eq [IntPtr]::Zero) { throw 'Cannot load previous TSF DLL.' }
    }
    Install-Package
    if ($PreviousInstaller) {
        if ((Get-ItemProperty -LiteralPath $uninstall).DisplayVersion -ne $ExpectedVersion) {
            throw "Expected $ExpectedVersion after upgrade."
        }
        Assert-UserFiles
        [Chengyi.Native]::FreeLibrary($loaded) | Out-Null
        $loaded = [IntPtr]::Zero
        Write-Host "Upgraded $previous to $ExpectedVersion with the old TSF loaded."
        if ($HistoryProbe) {
            Test-History $ExpectedVersion 2 write
            Install-Package $PreviousInstaller
            if ((Get-ItemProperty -LiteralPath $uninstall).DisplayVersion -ne $previous) {
                throw "Failed to downgrade to $previous"
            }
            Test-History $previous 3 write
            Install-Package
            Test-History $ExpectedVersion 4 write
        }
    }
    foreach ($name in $keys.Keys) {
        if (!(Test-Path -LiteralPath $keys[$name])) { throw "The installer did not register the $name." }
    }
    $server = (Get-ItemProperty -LiteralPath $keys['native COM server']).'(default)'
    if ([IO.Path]::GetFullPath($server) -ine (Join-Path $dir 'chengyi-tsf.dll')) {
        throw "The native COM server points to $server."
    }
    Write-Host 'Installed the package silently and registered both TSF DLLs.'

    if ($Complete) {
        $endpoint = '\\.\pipe\chengyi-installer-' + [Guid]::NewGuid().ToString('N')
        $daemonLog = "$dir-daemon.log"
        $started += Start-Process -FilePath (Join-Path $dir 'chengyi-ime-daemon.exe') -PassThru `
            -ArgumentList @('--no-history', '--endpoint', $endpoint) -RedirectStandardError $daemonLog
        # Simulate a missing login daemon. The manager must recover on its own.
        $daemonExe = Join-Path $dir 'chengyi-ime-daemon.exe'
        Get-Process -Name chengyi-ime-daemon | Where-Object {
            $_.Path -eq $daemonExe -and $_.Id -ne $started[0].Id
        } | Stop-Process -Force
        $started += Start-Process -FilePath (Join-Path $dir 'chengyi-ime-manager.exe') -PassThru
        $deadline = [DateTime]::UtcNow.AddSeconds(30)
        do {
            Start-Sleep -Milliseconds 250
            $model = (Get-Content -LiteralPath $daemonLog -Raw) -match '(?m)^\[chengyi-ime\].*llama\.cpp\r?$'
            $started[1].Refresh()
            $window = $started[1].MainWindowHandle -ne [IntPtr]::Zero
            & $daemonExe --check | Out-Null
            $online = $LASTEXITCODE -eq 0
        } until (($model -and $window -and $online) -or [DateTime]::UtcNow -ge $deadline)
        if (!$online) { throw 'The manager did not recover the default daemon.' }
        if (!$model) { throw 'The installed daemon did not load the bundled model.' }
        if (!$window) { throw 'The installed manager did not open a window.' }
        $started[0].Refresh()
        $backend = $started[0].Modules.ModuleName | Where-Object { $_ -like 'ggml-cpu-*.dll' }
        # Every CI machine has AVX2. Without it the model takes about ten times as long.
        if (!$backend -or $backend -match 'x64|sse42|sandybridge') {
            throw "The daemon runs the model with the CPU backend '$backend'."
        }
        Write-Host "The model runs on $backend."
        Write-Host 'Loaded the bundled model and opened the manager.'
    }

    # Every program with a text field keeps the DLL loaded, so upgrades have to replace it in use.
    $dll = Join-Path $dir 'chengyi-tsf.dll'
    $loaded = [Chengyi.Native]::LoadLibraryW($dll)
    if ($loaded -eq [IntPtr]::Zero) { throw 'Could not load the installed DLL.' }
    foreach ($attempt in 1..2) {
        Install-Package
        if (!(Test-Path -LiteralPath $dll)) { throw 'The upgrade did not install the DLL.' }
        if (!(Get-ChildItem -LiteralPath $dir -Filter 'chengyi-tsf.dll.replaced-*')) {
            throw 'The upgrade did not move the loaded DLL aside.'
        }
    }
    $pending = (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager' `
        -Name PendingFileRenameOperations -ErrorAction SilentlyContinue).PendingFileRenameOperations
    if ($pending | Where-Object { $_.EndsWith('\chengyi-tsf.dll') }) {
        throw 'The upgrade is still waiting for a restart.'
    }
    [Chengyi.Native]::FreeLibrary($loaded) | Out-Null
    $loaded = [IntPtr]::Zero
    Assert-UserFiles
    if ($HistoryProbe) { Test-History $ExpectedVersion 4 read }
    Write-Host 'Upgraded twice while the DLL was in use.'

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
    Assert-UserFiles
    if ($HistoryProbe -and !(Test-Path "$profileDir/history.log")) { throw 'History lost on uninstall.' }
    Write-Host 'Uninstalled the package and removed the TSF registration.'
} catch {
    Get-Content -LiteralPath $log, "$dir-daemon.log" -ErrorAction SilentlyContinue
    throw
} finally {
    if ($loaded -ne [IntPtr]::Zero) { [Chengyi.Native]::FreeLibrary($loaded) | Out-Null }
    $started | Where-Object { !$_.HasExited } | ForEach-Object { $_.Kill() }
}
