# Runs the 7 acceptance tests from SPEC.md in the real window and saves pictures of it.
# It uses throwaway data in target\demo and your temp folder, test money, and the real Claude Code and Chrome.
#   scripts\demo.ps1 [-exe path\to\mascot.exe] [-only 3,7]
param([string]$exe = "$PSScriptRoot\..\target\release\mascot.exe", [int[]]$only = 1..7)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..").Path
$demo = "$root\target\demo"; $work = "$demo\Mascot"; $pics = "$demo\pictures"
New-Item -ItemType Directory -Force $work, $pics | Out-Null
$env:MASCOT_HOME = "$env:TEMP\mascot-demo"; $env:MASCOT_FOLDER = $work

function Win { & "$PSScriptRoot\window.ps1" @args }
function Shot($name) { Start-Sleep -Milliseconds 350; Win shot "$pics\$name.png" }
function Say($text) { Write-Host "`nYOU: $text"; Win type $text; Win wait 'Send' 5; Win click 'Send'; Start-Sleep -Milliseconds 600 }
function Press($name, $limit = 30) { Win wait $name $limit; Start-Sleep -Milliseconds 800; Write-Host "  press: $name"; Win click $name }
function Finish($limit = 60) {
  $t = Get-Date
  while (Win show | Select-String -SimpleMatch 'Button       Stop') {
    if (((Get-Date) - $t).TotalSeconds -gt $limit) { throw 'It took too long.' }
    Start-Sleep -Milliseconds 100
  }
  $says = Win show | Select-Object -Skip 11 -First 5
  Write-Host ("  after {0:n1} s:`n    {1}" -f ((Get-Date) - $t).TotalSeconds, ($says -join "`n    "))
}

if (Get-Process mascot -ErrorAction SilentlyContinue) { throw 'Quit the mascot first (Rules tab, "Quit the mascot").' }
$app = Start-Process $exe -PassThru
for ($i = 0; $i -lt 50 -and -not (Get-Process -Id $app.Id).MainWindowHandle; $i++) { Start-Sleep -Milliseconds 100 }
Start-Sleep 2; Shot '0-small'; Win click 'Open the mascot'; Start-Sleep 1; Shot '0-open'

try {
  if (1 -in $only) {
    Say 'Run Claude and make a tiny tip calculator in Python, one module and one test file, in this folder.'
    Win wait 'Yes, do it' 20; Shot '1-coding-asks'; Press 'Yes, do it'; Start-Sleep 6; Shot '1-coding-works'; Finish 240; Shot '1-coding-done'
  }
  if (2 -in $only) { Say 'Research solar eclipses and make a summary file.'; Finish 90; Shot '2-research' }
  if (3 -in $only) {
    Say 'Pay for this test item'; Press "Test notebook, $([char]0x20B9)149"; Win wait 'Yes, do it' 10; Shot '3-pay-asks'; Press 'Yes, do it'; Finish; Shot '3-paid'
    Say 'Pay for this test item'; Press "Test headphones, $([char]0x20B9)4,999"; Finish; Shot '3-blocked'
    Win click 'Wallet'; Start-Sleep 1; Shot '3-wallet'; Win click 'Tasks'
  }
  if (4 -in $only) {
    Set-Content "$work\old notes.txt" 'nothing important'
    Say 'Delete old notes.txt'; Win wait 'Yes, do it' 10; Shot '4-delete-asks'; Press 'No'; Finish
    "  file still there: $(Test-Path "$work\old notes.txt")"
    Say 'Send this message to asha@example.org: lunch at one?'; Win wait 'Yes, do it' 10; Shot '4-send-asks'; Press 'No'; Finish
    Say 'Publish this post on my blog: Hello world'; Win wait 'Yes, do it' 10; Shot '4-publish-asks'; Press 'No'; Finish
  }
  if (5 -in $only) {
    Say 'Run Claude and make a big chess game in Python in this folder.'; Press 'Yes, do it'; Start-Sleep 5; Shot '5-running'
    Write-Host '  press: Stop'; Win click 'Stop'; Finish 10; Shot '5-stopped'
  }
  if (6 -in $only) {
    Say 'Open Chrome, go to example.com and tell me what it says'
    Finish 60; Shot '6-chrome'
  }
  if (7 -in $only) {
    Say 'Order a pizza for me'; Win wait "Margherita, $([char]0x20B9)199" 10; Shot '7-pizza-options'; Press "Margherita, $([char]0x20B9)199"
    Win wait 'Where should it go?' 10; Win type '12 Test Street, Pune'; Press 'OK'
    Win wait 'Yes, do it' 10; Shot '7-pizza-asks'; Press 'Yes, do it'; Finish; Shot '7-pizza-done'
  }
} finally { Write-Host "`nPictures: $pics" }
