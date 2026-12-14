# Per-user installer for Astraeus Terrain Studio (no admin rights needed).
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
$name = 'Astraeus Terrain Studio'
$version = '0.8.0'
$dir = Join-Path $env:LOCALAPPDATA "Programs\$name"
$menu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\AstraeusTerrainStudio'
try {
    $src = Join-Path $PSScriptRoot 'astraeus-terrain-studio.exe'
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    Copy-Item -LiteralPath $src -Destination (Join-Path $dir 'astraeus-terrain-studio.exe') -Force
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'uninstall.ps1') -Destination $dir -Force

    $ws = New-Object -ComObject WScript.Shell
    $lnk = $ws.CreateShortcut((Join-Path $menu "$name.lnk"))
    $lnk.TargetPath = Join-Path $dir 'astraeus-terrain-studio.exe'
    $lnk.WorkingDirectory = $dir
    $lnk.Save()

    New-Item -Path $key -Force | Out-Null
    $props = @{
        DisplayName     = $name
        DisplayVersion  = $version
        Publisher       = 'Astraeus Works'
        InstallLocation = $dir
        DisplayIcon     = (Join-Path $dir 'astraeus-terrain-studio.exe')
        UninstallString = "powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$dir\uninstall.ps1`""
    }
    foreach ($k in $props.Keys) { Set-ItemProperty -Path $key -Name $k -Value $props[$k] }
    Set-ItemProperty -Path $key -Name NoModify -Value 1 -Type DWord
    Set-ItemProperty -Path $key -Name NoRepair -Value 1 -Type DWord

    if ($env:ATS_SILENT) { exit 0 }   # used for automated tests: no dialog
    $r = [System.Windows.Forms.MessageBox]::Show("$name $version is installed.`n`nStart it now?", "$name Setup", 'YesNo', 'Information')
    if ($r -eq 'Yes') { Start-Process (Join-Path $dir 'astraeus-terrain-studio.exe') }
} catch {
    [System.Windows.Forms.MessageBox]::Show("Installation failed:`n$($_.Exception.Message)", "$name Setup", 'OK', 'Error') | Out-Null
    exit 1
}
