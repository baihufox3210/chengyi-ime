[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Stage,
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$OutputDir
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$iscc = (Get-Command iscc.exe -ErrorAction SilentlyContinue).Source
if (!$iscc) {
    $iscc = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe") |
        Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
}
if (!$iscc) {
    choco install innosetup --yes --no-progress | Out-Host
    if ($LASTEXITCODE -ne 0) { throw 'Could not install Inno Setup.' }
    $iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
}

$redist = Join-Path ([IO.Path]::GetTempPath()) ('chengyi-redist-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $redist | Out-Null
foreach ($arch in @('x64', 'x86')) {
    Invoke-WebRequest -Uri "https://aka.ms/vs/17/release/vc_redist.$arch.exe" -OutFile "$redist/vc_redist.$arch.exe"
    $signature = Get-AuthenticodeSignature -LiteralPath "$redist/vc_redist.$arch.exe"
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation') {
        throw "vc_redist.$arch.exe is not signed by Microsoft."
    }
}

New-Item -ItemType Directory -Path $OutputDir -Force | Out-Null
$name = "chengyi-ime-$Version-windows-x64-setup"
& $iscc /Qp "/DStageDir=$((Resolve-Path $Stage).Path)" "/DRedistDir=$redist" "/DAppVersion=$Version" `
    "/DOutputDir=$((Resolve-Path $OutputDir).Path)" "/DOutputName=$name" "$PSScriptRoot/installer.iss" | Out-Host
if ($LASTEXITCODE -ne 0) { throw "ISCC failed with exit code $LASTEXITCODE" }
Remove-Item -LiteralPath $redist -Recurse -Force
Write-Output (Join-Path (Resolve-Path $OutputDir).Path "$name.exe")
