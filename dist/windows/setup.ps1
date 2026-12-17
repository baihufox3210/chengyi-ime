[CmdletBinding()]
param(
    [ValidateSet('Install', 'Unregister', 'EnableStartup', 'DisableStartup')][string]$Action = 'Install',
    [string]$InstallDir = (Join-Path $env:ProgramW6432 'Chengyi IME')
)

$ErrorActionPreference = 'Stop'
$nativeRegsvr = Join-Path $env:SystemRoot 'System32/regsvr32.exe'
$x86Regsvr = Join-Path $env:SystemRoot 'SysWOW64/regsvr32.exe'
$startupLink = Join-Path ([Environment]::GetFolderPath('Startup')) 'Chengyi IME.lnk'

function Register-Dll {
    param([string]$HostExe, [string]$Dll, [string[]]$Options)
    $process = Start-Process -FilePath $HostExe -ArgumentList (@('/s') + @($Options | Where-Object { $_ }) + ('"' + $Dll + '"')) -Wait -PassThru
    if ($process.ExitCode -ne 0) { throw "Registration failed for $Dll (code $($process.ExitCode))" }
}

if ($Action -eq 'EnableStartup') {
    $daemon = Join-Path $InstallDir 'chengyi-ime-daemon.exe'
    if (!(Test-Path -LiteralPath $daemon -PathType Leaf)) { throw 'Install the Windows package first.' }
    $shell = New-Object -ComObject WScript.Shell
    $link = $shell.CreateShortcut($startupLink)
    $link.TargetPath = $daemon
    $link.WorkingDirectory = $InstallDir
    $link.WindowStyle = 7
    $link.Save()
    Start-Process -FilePath $daemon -WorkingDirectory $InstallDir -WindowStyle Hidden
    return
}
if ($Action -eq 'DisableStartup') {
    if (Test-Path -LiteralPath $startupLink) { Remove-Item -LiteralPath $startupLink }
    return
}

$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = [Security.Principal.WindowsPrincipal]::new($identity)
if (!$principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Use an elevated, native 64-bit PowerShell for this action.'
}
if (![Environment]::Is64BitProcess) { throw 'Use native 64-bit PowerShell.' }

if ($Action -eq 'Install') {
    $manifest = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'package.json') -Raw | ConvertFrom-Json
    if ($manifest.architecture -ine $env:PROCESSOR_ARCHITECTURE) {
        # Windows calls x64 AMD64.
        if ($manifest.architecture -ne 'x64' -or $env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
            throw 'The package must match the native PowerShell architecture.'
        }
    }
    if ([IO.Path]::GetFullPath($InstallDir).TrimEnd('\') -ine $PSScriptRoot.TrimEnd('\')) {
        New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
        Get-ChildItem -LiteralPath $PSScriptRoot | Copy-Item -Destination $InstallDir -Recurse -Force
    }
} else {
    $manifest = Get-Content -LiteralPath (Join-Path $InstallDir 'package.json') -Raw | ConvertFrom-Json
}
$native = Join-Path $InstallDir 'chengyi-tsf.dll'
$x86 = Join-Path $InstallDir 'x86/chengyi-tsf.dll'
$nativeMode = @(if ($manifest.arm64x) { '/n', '/i:arm64x' })

if ($Action -eq 'Unregister') {
    Register-Dll $x86Regsvr $x86 @('/u', '/n', '/i:com-only')
    Register-Dll $nativeRegsvr $native (@('/u') + $nativeMode)
} else {
    Register-Dll $nativeRegsvr $native $nativeMode
    Register-Dll $x86Regsvr $x86 @('/n', '/i:com-only')
}
