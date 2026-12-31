[CmdletBinding()]
param(
    [ValidateSet('x64', 'ARM64')][string]$Architecture = 'x64',
    [ValidateSet('CPU', 'Vulkan')][string]$Backend = 'CPU',
    [string]$Generator,
    [string]$QtRoot,
    [string]$Lexicon,
    [string]$English,
    [string]$Bigram,
    [string]$Unigram,
    [string]$Model,
    [string]$SigningThumbprint,
    [string]$TimestampUrl = 'http://timestamp.digicert.com',
    [switch]$NativeArm64Only
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$buildRoot = Join-Path $root "build/windows-$Architecture"
$stage = Join-Path $buildRoot ('package-' + [Guid]::NewGuid().ToString('N'))
$rustTarget = if ($Architecture -eq 'ARM64') { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }
$feature = if ($Backend -eq 'Vulkan') { 'vulkan' } else { 'llama' }
$generatorArgs = if ($Generator) { @('-G', $Generator) } else { @() }

function Invoke-Native {
    param([string]$Program, [string[]]$Arguments)
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program failed with exit code $LASTEXITCODE" }
}

function Build-Tsf {
    param([string]$Platform, [string]$Target, [string]$Destination)
    $dir = Join-Path $buildRoot "tsf-$Platform"
    Invoke-Native rustup @('target', 'add', $Target)
    Invoke-Native cmake (@('-S', "$root/shells/windows-tsf", '-B', $dir, '-A', $Platform, '-DBUILD_TESTING=OFF') + $generatorArgs)
    Invoke-Native cmake @('--build', $dir, '--config', 'Release')
    Copy-Item -LiteralPath "$dir/Release/chengyi-tsf.dll" -Destination $Destination
}

function Build-Arm64X {
    $shim = Join-Path $buildRoot 'arm64x'
    New-Item -ItemType Directory -Path $shim -Force | Out-Null
    $names = @('DllCanUnloadNow', 'DllGetClassObject', 'DllRegisterServer', 'DllUnregisterServer', 'DllInstall')
    $empty = Join-Path $shim 'empty.cpp'
    Set-Content -LiteralPath $empty -Value '' -Encoding Ascii
    Invoke-Native cl @('/nologo', '/c', "/Fo$shim/arm64.obj", $empty)
    Invoke-Native cl @('/nologo', '/c', '/arm64EC', "/Fo$shim/arm64ec.obj", $empty)
    foreach ($platform in @('arm64', 'x64')) {
        $def = Join-Path $shim "$platform.def"
        @('EXPORTS') + ($names | ForEach-Object { "    $_ = chengyi-tsf-$platform.$_" }) |
            Set-Content -LiteralPath $def -Encoding Ascii
        Invoke-Native link @('/nologo', '/lib', "/machine:$platform", "/def:$def", "/out:$shim/$platform.lib")
    }
    Invoke-Native link @('/nologo', '/dll', '/noentry', '/machine:arm64x',
        "/defArm64Native:$shim/arm64.def", "/def:$shim/x64.def", "$shim/arm64.obj", "$shim/arm64ec.obj",
        "$shim/arm64.lib", "$shim/x64.lib", "/out:$stage/chengyi-tsf.dll")
}

Push-Location $root
try {
    New-Item -ItemType Directory -Path $stage, "$stage/x86", "$stage/models" -Force | Out-Null
    $arm64x = $Architecture -eq 'ARM64' -and !$NativeArm64Only
    if ($arm64x) {
        if ($env:VSCMD_ARG_TGT_ARCH -ne 'arm64') {
            throw 'Build the ARM64X package from an ARM64 Visual Studio developer prompt.'
        }
        Build-Tsf ARM64 $rustTarget "$stage/chengyi-tsf-arm64.dll"
        Build-Tsf x64 x86_64-pc-windows-msvc "$stage/chengyi-tsf-x64.dll"
        Build-Arm64X
    } else {
        Build-Tsf $Architecture $rustTarget "$stage/chengyi-tsf.dll"
    }
    Build-Tsf Win32 i686-pc-windows-msvc "$stage/x86/chengyi-tsf.dll"

    $env:CARGO_TARGET_DIR = Join-Path $buildRoot 'cargo'
    $messages = Invoke-Native cargo @('build', '--locked', '--release', '-p', 'ime-daemon', '--target', $rustTarget,
        '--features', $feature, '--message-format', 'json-render-diagnostics')
    if ($Architecture -eq 'x64') {
        # llama.cpp comes as DLLs here, with one CPU backend for each instruction set.
        $llama = $messages | ForEach-Object { $_ | ConvertFrom-Json } |
            Where-Object { $_.reason -eq 'build-script-executed' -and $_.package_id -match 'llama-cpp-sys-2' }
        if (!$llama) { throw 'Could not find the llama.cpp build.' }
        Copy-Item -Path "$($llama.out_dir)/bin/*.dll", "$($llama.out_dir)/backends/*.dll" -Destination $stage
        foreach ($name in @('ggml-cpu-x64.dll', 'ggml-cpu-haswell.dll')) {
            if (!(Test-Path -LiteralPath "$stage/$name")) { throw "The llama.cpp build did not produce $name." }
        }
    }
    Copy-Item -LiteralPath "$env:CARGO_TARGET_DIR/$rustTarget/release/chengyi-ime-daemon.exe" -Destination $stage

    if ($QtRoot) {
        $QtRoot = (Resolve-Path $QtRoot).Path
        $manager = Join-Path $buildRoot 'manager'
        Invoke-Native cmake (@('-S', "$root/shells/manager", '-B', $manager,
            '-A', $Architecture, "-DCMAKE_PREFIX_PATH=$QtRoot") + $generatorArgs)
        Invoke-Native cmake @('--build', $manager, '--config', 'Release')
        Invoke-Native cmake @('--install', $manager, '--config', 'Release', '--prefix', $stage)
        Invoke-Native "$QtRoot/bin/windeployqt.exe" @('--release', '--no-compiler-runtime',
            '--qmldir', "$root/shells/manager/qml", "$stage/chengyi-ime-manager.exe")
    }

    $files = @{
        "lexicon$([IO.Path]::GetExtension($Lexicon))" = $Lexicon
        'english.txt' = $English
        'bigram.bin' = $Bigram
        'unigram.tsv' = $Unigram
        'models/model.gguf' = $Model
    }
    foreach ($name in $files.Keys) {
        if ($files[$name]) { Copy-Item -LiteralPath $files[$name] -Destination (Join-Path $stage $name) }
    }
    Copy-Item -LiteralPath "$root/data/plugins" -Destination $stage -Recurse
    Copy-Item -LiteralPath "$root/LICENSE", "$root/THIRD_PARTY_LICENSES.md", "$root/shells/windows-tsf/README.md" -Destination $stage

    if ($SigningThumbprint) {
        $binaries = @("$stage/chengyi-tsf.dll", "$stage/x86/chengyi-tsf.dll", "$stage/chengyi-ime-daemon.exe")
        if ($arm64x) { $binaries += "$stage/chengyi-tsf-arm64.dll", "$stage/chengyi-tsf-x64.dll" }
        if ($QtRoot) { $binaries += "$stage/chengyi-ime-manager.exe" }
        $binaries += Get-ChildItem -Path "$stage/ggml*.dll", "$stage/llama*.dll" | ForEach-Object FullName
        foreach ($binary in $binaries) {
            Invoke-Native signtool @('sign', '/sha1', $SigningThumbprint, '/fd', 'SHA256',
                '/tr', $TimestampUrl, '/td', 'SHA256', $binary)
        }
    }
    Write-Output $stage
} finally {
    Pop-Location
}
