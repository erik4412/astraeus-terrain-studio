# Builds dist\Astraeus-Terrain-Studio-Setup-<version>.exe with Windows' built-in IExpress.
# Usage: powershell -File installer\build.ps1 [-Pro]
# -Pro packages dist\astraeus-terrain-studio-pro-<version>.exe (built with `--features pro`) as
# "Astraeus Terrain Studio Pro": its own folder, Start Menu entry and uninstall entry, next to Free.
param([switch]$Pro)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$short = $version -replace '\.0$', ''   # dist files are named 0.5, not 0.5.0
$tag = if ($Pro) { '-pro' } else { '' }
$stage = Join-Path $env:TEMP "ats-installer$tag-$version"
Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Path $stage | Out-Null
Copy-Item (Join-Path $root "dist\astraeus-terrain-studio$tag-$short.exe") (Join-Path $stage 'astraeus-terrain-studio.exe')
foreach ($f in 'install.ps1', 'uninstall.ps1') {
    $text = Get-Content (Join-Path $PSScriptRoot $f) -Raw
    if ($Pro) { $text = $text -replace "'Astraeus Terrain Studio'", "'Astraeus Terrain Studio Pro'" -replace 'AstraeusTerrainStudio\b', 'AstraeusTerrainStudioPro' }
    Set-Content -Path (Join-Path $stage $f) -Value $text -Encoding UTF8
}
$friendly = if ($Pro) { 'Astraeus Terrain Studio Pro Setup' } else { 'Astraeus Terrain Studio Setup' }
# IExpress fails on target paths with spaces, so build in TEMP and copy afterwards.
$tmpOut = Join-Path $env:TEMP "ats-setup$tag-$version.exe"
Remove-Item $tmpOut -ErrorAction SilentlyContinue
$sed = @"
[Version]
Class=IEXPRESS
SEDVersion=3
[Options]
PackagePurpose=InstallApp
ShowInstallProgramWindow=1
HideExtractAnimation=1
UseLongFileName=1
InsideCompressed=0
CAB_FixedSize=0
CAB_ResvCodeSigning=0
RebootMode=N
InstallPrompt=%InstallPrompt%
DisplayLicense=%DisplayLicense%
FinishMessage=%FinishMessage%
TargetName=%TargetName%
FriendlyName=%FriendlyName%
AppLaunched=%AppLaunched%
PostInstallCmd=%PostInstallCmd%
AdminQuietInstCmd=%AdminQuietInstCmd%
UserQuietInstCmd=%UserQuietInstCmd%
SourceFiles=SourceFiles
[Strings]
InstallPrompt=
DisplayLicense=
FinishMessage=
TargetName=$tmpOut
FriendlyName=$friendly
AppLaunched="cmd /c powershell -NoProfile -ExecutionPolicy Bypass -File install.ps1"
PostInstallCmd=<None>
AdminQuietInstCmd="cmd /c powershell -NoProfile -ExecutionPolicy Bypass -File install.ps1"
UserQuietInstCmd="cmd /c powershell -NoProfile -ExecutionPolicy Bypass -File install.ps1"
FILE0="astraeus-terrain-studio.exe"
FILE1="install.ps1"
FILE2="uninstall.ps1"
[SourceFiles]
SourceFiles0=$stage\
[SourceFiles0]
%FILE0%=
%FILE1%=
%FILE2%=
"@
$sedPath = Join-Path $stage 'ats.sed'
Set-Content -Path $sedPath -Value $sed -Encoding ASCII
& "$env:WINDIR\System32\iexpress.exe" /N /Q $sedPath
# IExpress returns before the package is finished: wait for the file to appear and stop growing.
$last = -1
for ($i = 0; $i -lt 60; $i++) {
    Start-Sleep 2
    if (Test-Path $tmpOut) { $len = (Get-Item $tmpOut).Length; if ($len -eq $last -and $len -gt 0) { break }; $last = $len }
}
if (-not (Test-Path $tmpOut)) { throw 'IExpress did not produce the installer.' }
$out = Join-Path $root "dist\Astraeus-Terrain-Studio$(if ($Pro) { '-Pro' })-Setup-$version.exe"
Copy-Item $tmpOut $out -Force
Get-Item $out | Select-Object FullName, Length
