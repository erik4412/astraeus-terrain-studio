# Removes the program, the Start Menu shortcut and the uninstall entry. Your saved projects are never touched.
$name = 'Astraeus Terrain Studio'
$dir = Join-Path $env:LOCALAPPDATA "Programs\$name"
# Only this edition's copy: Free and Pro share the exe name.
Get-Process astraeus-terrain-studio -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$dir\*" } | Stop-Process -Force
Remove-Item -LiteralPath (Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\$name.lnk") -ErrorAction SilentlyContinue
Remove-Item -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\AstraeusTerrainStudio' -ErrorAction SilentlyContinue
# This script lives in $dir, so delete the folder from a separate process after we exit.
Start-Process cmd.exe -WindowStyle Hidden -ArgumentList "/c ping 127.0.0.1 -n 3 >nul & rmdir /s /q `"$dir`""
