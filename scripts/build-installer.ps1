# Makes dist\MascotSetup.exe: one file that is the installer, the mascot and the uninstaller.
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
cargo build --release -p mascot-ui
if ($LASTEXITCODE) { throw 'The build failed.' }
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item target\release\mascot.exe dist\MascotSetup.exe -Force
Get-Item dist\MascotSetup.exe | Select-Object FullName, @{ n = 'MB'; e = { [math]::Round($_.Length / 1MB, 1) } } | Format-List
