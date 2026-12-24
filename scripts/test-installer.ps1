# Installs dist\MascotSetup.exe for real, checks it, and removes it again. Stops if a mascot is already there.
$ErrorActionPreference = 'Stop'
$setup = "$PSScriptRoot\..\dist\MascotSetup.exe"
$dir = "$env:LOCALAPPDATA\Programs\Mascot"; $exe = "$dir\mascot.exe"; $data = "$env:LOCALAPPDATA\MascotOS"; $work = "$HOME\Mascot"
$link = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Mascot.lnk"
$entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Mascot'
foreach ($p in $dir, $data, $link, $entry) { if (Test-Path $p) { throw "There is already something here: $p" } }
$hadWork = Test-Path $work

$script:bad = 0
function Check($what, $ok) { if ($ok) { "ok    $what" } else { $script:bad++; "FAIL  $what" } }
function Soon($test, $seconds = 20) {
  for ($i = 0; $i -lt $seconds * 5; $i++) { if (& $test) { return $true }; Start-Sleep -Milliseconds 200 }
  return $false
}
function Run($file, $words) { (Start-Process $file $words -PassThru -Wait:$false | ForEach-Object { [void]$_.Handle; [void]$_.WaitForExit(60000); $_.ExitCode }) }
$ours = { Get-Process mascot -ErrorAction SilentlyContinue | Where-Object Path -eq $exe }

"--- install"
Check 'the installer ends without an error' ((Run $setup 'install --quiet') -eq 0)
Check 'the program is there' (Test-Path $exe)
Check 'the Start Menu entry is there' (Test-Path $link)
Check "Windows lists it: $((Get-ItemProperty $entry -ErrorAction SilentlyContinue).DisplayName)" (Test-Path $entry)
Check 'the window and the service run' (Soon { @(& $ours).Count -ge 2 })
Check 'the service has saved its data' (Soon { Test-Path "$data\session.bin" })
"--- install again (an update while it runs)"
Check 'the update ends without an error' ((Run $setup 'install --quiet') -eq 0)
Check 'it runs again' (Soon { @(& $ours).Count -ge 2 })
Start-Sleep 2
"--- uninstall, keep the data"
Check 'the uninstaller ends without an error' ((Run $exe 'uninstall --quiet') -eq 0)
Check 'nothing runs any more' (Soon { @(& $ours).Count -eq 0 })
Check 'the program folder is gone' (Soon { -not (Test-Path $dir) } 40)
Check 'the Start Menu entry is gone' (-not (Test-Path $link))
Check 'Windows does not list it any more' (-not (Test-Path $entry))
Check 'the data is still there' (Test-Path "$data\policy.bin", "$data\tasks.bin", "$data\audit-head.bin", "$data\session.bin" | Where-Object { $_ })
"--- install, then uninstall with the data"
Check 'the installer ends without an error' ((Run $setup 'install --quiet') -eq 0)
[void](Soon { @(& $ours).Count -ge 2 }); Start-Sleep 2
Check 'the uninstaller ends without an error' ((Run $exe 'uninstall --quiet --delete-data') -eq 0)
Check 'the program folder is gone' (Soon { -not (Test-Path $dir) } 40)
Check 'the data folder is gone' (Soon { -not (Test-Path $data) })
Check 'nothing runs any more' (Soon { @(& $ours).Count -eq 0 })
if (-not $hadWork -and (Test-Path $work) -and -not (Get-ChildItem $work -Force)) { Remove-Item $work } # made by this test, and empty
"RESULT: $script:bad failed"
