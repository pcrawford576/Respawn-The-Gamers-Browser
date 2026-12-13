# Builds the Microsoft Store package (.msix) from an already-built respawn.exe.
#
#   powershell -ExecutionPolicy Bypass -File .\src-tauri\msix\build-msix.ps1
#
# The package is left unsigned: the Store signs it when you submit it in Partner Center.
# GitHub runs this after every release build (.github/workflows/release.yml).
#
# -Test installs the package folder on this PC to try it, without signing. It needs
# Settings > System > For developers > Developer Mode turned on. Remove it again with:
#   Get-AppxPackage *RespawnTheGamersBrowser* | Remove-AppxPackage
param(
    [string]$Exe = "",
    [switch]$Test
)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$root = Resolve-Path (Join-Path $here '..\..')
if (-not $Exe) { $Exe = Join-Path $root 'src-tauri\target\release\respawn.exe' }
if (-not (Test-Path $Exe)) { throw "respawn.exe not found at $Exe - build Respawn first (cargo tauri build)." }

# Version: 0.1.7 in tauri.conf.json -> 0.1.7.0 (the Store needs four numbers, the last one 0).
$v = (Get-Content (Join-Path $root 'src-tauri\tauri.conf.json') -Raw | ConvertFrom-Json).version
$msixVersion = "$v.0"

# Windows SDK tools (installed with Visual Studio's C++ tools, and on GitHub's Windows machines).
$kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
$bin = Get-ChildItem $kits -Directory -ErrorAction SilentlyContinue |
    Where-Object { $_.Name -match '^10\.' -and (Test-Path (Join-Path $_.FullName 'x64\makeappx.exe')) } |
    Sort-Object { [version]$_.Name } -Descending | Select-Object -First 1
if (-not $bin) { throw "makeappx.exe not found. Install the Windows SDK (Visual Studio Installer > Individual components > Windows 11 SDK)." }
$makeappx = Join-Path $bin.FullName 'x64\makeappx.exe'
$makepri = Join-Path $bin.FullName 'x64\makepri.exe'

# Package folder: respawn.exe, the icons and the manifest with the version filled in.
$out = Join-Path $root 'src-tauri\target\release\msix'
$layout = Join-Path $out 'layout'
if (Test-Path $layout) { Remove-Item $layout -Recurse -Force }
New-Item -ItemType Directory -Force $layout | Out-Null
Copy-Item $Exe (Join-Path $layout 'respawn.exe')
Copy-Item (Join-Path $here 'Assets') (Join-Path $layout 'Assets') -Recurse
(Get-Content (Join-Path $here 'AppxManifest.xml') -Raw).Replace('__VERSION__', $msixVersion) |
    Set-Content (Join-Path $layout 'AppxManifest.xml') -Encoding utf8

# resources.pri lets Windows pick the right icon size (taskbar, Start, Store).
$priConfig = Join-Path $out 'priconfig.xml'
& $makepri createconfig /cf $priConfig /dq en-US /pv 10.0.0 /o | Out-Null
if ($LASTEXITCODE) { throw "makepri createconfig failed ($LASTEXITCODE)" }
& $makepri new /pr $layout /cf $priConfig /mn (Join-Path $layout 'AppxManifest.xml') /of (Join-Path $layout 'resources.pri') /o | Out-Null
if ($LASTEXITCODE) { throw "makepri new failed ($LASTEXITCODE)" }

if ($Test) {
    Get-AppxPackage *RespawnTheGamersBrowser* | Remove-AppxPackage -ErrorAction SilentlyContinue
    Add-AppxPackage -Register (Join-Path $layout 'AppxManifest.xml')
    Write-Host "Installed Respawn $msixVersion as a Store-style app for testing. Find it in Start as 'Respawn'."
    return
}

$msix = Join-Path $out "Respawn_${msixVersion}_x64.msix"
& $makeappx pack /d $layout /p $msix /o
if ($LASTEXITCODE) { throw "makeappx failed ($LASTEXITCODE)" }
Write-Host "Store package: $msix"
if ($env:GITHUB_OUTPUT) { "path=$msix" >> $env:GITHUB_OUTPUT }
