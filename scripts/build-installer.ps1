# Makes dist\MascotSetup.exe: one file that is the installer, the mascot and the uninstaller.
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
cargo build --release -p mascot-ui
if ($LASTEXITCODE) { throw 'The build failed.' }
New-Item -ItemType Directory -Force dist | Out-Null

# The ears go behind the program. crates\mascot-ui\src\setup.rs (unpack) reads them.
& "$PSScriptRoot\get-ears.ps1"
$out = [IO.File]::Create("$PWD\dist\MascotSetup.exe")
function Add-File($path) { $f = [IO.File]::OpenRead($path); $f.CopyTo($out); $f.Dispose() }
try {
  Add-File "$PWD\target\release\mascot.exe"
  $start = $out.Length
  $names = 'moonshine.dll', 'onnxruntime.dll', 'adapter.ort', 'cross_kv.ort', 'decoder_kv.ort', 'encoder.ort', 'frontend.model.ort',
    'frontend.weights.ort', 'streaming_config.json', 'tokenizer.bin', 'LICENSE-moonshine.txt', 'LICENSE-onnxruntime.txt'
  foreach ($name in $names) {
    $file = Get-Item "ears\$name"
    $out.Write([Text.Encoding]::ASCII.GetBytes($name.PadRight(32, [char]0)), 0, 32)
    $out.Write([BitConverter]::GetBytes([long]$file.Length), 0, 8)
    Add-File $file.FullName
  }
  $out.Write([BitConverter]::GetBytes([long]($out.Length - $start)), 0, 8)
  $out.Write([Text.Encoding]::ASCII.GetBytes('MASCOT01'), 0, 8)
} finally { $out.Dispose() }
cargo test -q -p mascot-ui the_real_setup_file -- --ignored
if ($LASTEXITCODE) { throw 'The setup file is wrong.' }
Get-Item dist\MascotSetup.exe | Select-Object FullName, @{ n = 'MB'; e = { [math]::Round($_.Length / 1MB, 1) } } | Format-List
