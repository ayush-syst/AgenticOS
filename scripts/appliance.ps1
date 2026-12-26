# Builds the appliance (Phase 1) and starts it in QEMU, a virtual machine. It installs nothing in
# Windows, changes no setting, and never touches a real disk: the image is a normal file, and so is
# the encrypted disk of the virtual machine, "disk\mascot.img". It holds the user's data. To begin
# with an empty one, move that file away.
#   appliance.ps1           build the image and start it in a window
#   appliance.ps1 own       the same with our own kernel in place of Linux (Phase 2). It has its own disk,
#                           "disk\own.img", because it keeps the files in another way
#   appliance.ps1 build     only build the image
#   appliance.ps1 test      run the acceptance tests of SPEC.md in the virtual machine
#   appliance.ps1 get       only get the base files (270 MB) into the folder "base"
#   appliance.ps1 core      only build the images with our own kernel (Phase 2). The same source, version
#                           and key always give the same bytes, in any folder.
param([ValidateSet('start', 'own', 'build', 'test', 'get', 'core')][string]$do = 'start',
  [long]$version = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds(), [string]$key = 'keys\system.key',
  [string]$ears = 'ears', [string]$voice = 'voice')
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue' # the progress bar makes downloads very slow
Set-Location (Split-Path $PSScriptRoot)

# The base files. Each one is checked by its checksum before it is used.
$zip = 'https://github.com/ip7z/7zip/releases/download/26.06'
$files = @( # name, address, kind of checksum, checksum
  @('7zr.exe', "$zip/7zr.exe", 'SHA256', 'e80db2dad715a6c5adabe292d31ed54e11f4e9b99ca349827b50573b175891bc'),
  @('7z-x64.exe', "$zip/7z2606-x64.exe", 'SHA256', '9b697f65ecc2d9b0152f5ee96d72dde522a7827690349d9307935dacf40f42ec'),
  @('linux.iso', 'https://dl-cdn.alpinelinux.org/alpine/v3.25/releases/x86_64/alpine-virt-3.25.1-x86_64.iso', 'SHA256', '898a1dbca84095f8d154feb34c190d2e7d0c158057bf4013b41b666212d57352'),
  @('qemu.exe', 'https://qemu.weilnetz.de/w64/qemu-w64-setup-20261218.exe', 'SHA512', 'ce9e978ccf715a9cb987c7097ce7e99eb60567af771672eb215895943e89e3e0fa86dafa21394cd4dcfcb9b3f796515c43daa3dd1bef8983917bcc0466a6d2c8')
)

# No named parameters, so that PowerShell does not take "-p" for itself.
function Run {
  $program, $rest = $args
  & $program @rest
  if ($LASTEXITCODE) { throw "$program ended with error $LASTEXITCODE." }
}

# Unpacks into a new folder and gives it its name only when all went well.
function Unpack($file, $to, $what) {
  if (Test-Path $to) { return }
  "unpack $to"
  if (Test-Path "$to.new") { Remove-Item "$to.new" -Recurse -Force }
  Run base\7zip\7z.exe x $file "-o$to.new" -y -bso0 -bsp0 @what
  Move-Item "$to.new" $to
}

function Get-Base {
  New-Item -ItemType Directory -Force base\download | Out-Null
  foreach ($f in $files) {
    $name, $url, $kind, $hash = $f
    $path = "base\download\$name"
    if ((Test-Path $path) -and (Get-FileHash $path -Algorithm $kind).Hash -eq $hash) { continue }
    "download $url"
    Invoke-WebRequest $url -OutFile "$path.new" -UseBasicParsing
    if ((Get-FileHash "$path.new" -Algorithm $kind).Hash -ne $hash) { Remove-Item "$path.new"; throw "$url is not the file I expect. I did not keep it." }
    Move-Item "$path.new" $path -Force
  }
  if (-not (Test-Path base\7zip)) {
    Run base\download\7zr.exe x base\download\7z-x64.exe '-obase\7zip.new' -y -bso0 -bsp0
    Move-Item base\7zip.new base\7zip
  }
  Unpack base\download\qemu.exe base\qemu @('qemu-system-x86_64.exe', '*.dll', 'share\*')
  Unpack base\download\linux.iso base\linux @('boot\vmlinuz-virt', 'boot\modloop-virt')
  Unpack base\linux\boot\modloop-virt base\drivers @('-r', 'modules.dep', '*.ko')
  # Rust's own parts for the two kinds of program in the image.
  Run rustup target add x86_64-unknown-linux-musl x86_64-unknown-uefi
}

# The planning model, LFM3 1.7B by Liquid AI: a copy of the file that Ollama has on this computer.
# Nothing is downloaded. Without it, the appliance does all clear commands.
$brain = "$PWD\brain\lfm3-1.7b.gguf"
function Get-Brain {
  if (Test-Path $brain) { return $true }
  $store = if ($env:OLLAMA_MODELS) { $env:OLLAMA_MODELS } else { "$HOME\.ollama\models" }
  $hash = '3793e1e6e2266919d6e015287221b41100175a98eddaba92e111aed3b05c93c4'
  if (-not (Test-Path "$store\blobs\sha256-$hash")) { return $false }
  New-Item -ItemType Directory -Force brain | Out-Null
  try {
    Get-Item "$store\blobs\sha256-4d28ca14*" | Copy-Item -Destination brain\LICENSE-lfm.txt
    if (-not (Test-Path brain\LICENSE-lfm.txt)) { throw 'its licence is missing, and it must go along with every copy.' }
    Copy-Item "$store\blobs\sha256-$hash" "$brain.new"
    if ((Get-FileHash "$brain.new" -Algorithm SHA256).Hash -ne $hash) { throw 'the file is damaged.' }
    Move-Item "$brain.new" $brain
    return $true
  } catch {
    # All but the planning works without it.
    Write-Host "I can't use the planning model of Ollama: $_"
    if (Test-Path "$brain.new") { Remove-Item "$brain.new" }
    return $false
  }
}
# With the model, the virtual machine needs more memory and more processors.
$thinking = '-m', '2560', '-smp', '6', '-drive', "if=virtio,format=raw,readonly=on,file=$brain"

$linux = 'x86_64-unknown-linux-musl'
$uefi = 'target\x86_64-unknown-uefi\release'
$now = $version
$out = 'target\appliance'
# Names of folders of this computer would go into the programs. The variables can't hold a name with a
# space. Then all works, but another folder gives other bytes.
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$HOME\.cargo" }
if ("$cargo$PWD" -notmatch ' ') {
  $env:CARGO_TARGET_X86_64_UNKNOWN_UEFI_RUSTFLAGS = "--remap-path-prefix=$cargo=cargo --remap-path-prefix=$PWD=mascot"
  $env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS = $env:CARGO_TARGET_X86_64_UNKNOWN_UEFI_RUSTFLAGS
}

# The image with our program as the first and only program, or with the tests. Or an update.
function New-Image($name, $version, $first, $more) {
  $drivers = (Get-ChildItem base\drivers -Recurse -Filter modules.dep).DirectoryName
  Run cargo run --locked --release -q -p os-image '--' "$out\$name" $key $version $uefi\os-boot.efi base\linux\boot\vmlinuz-virt $drivers $first @more
}

# The programs that both systems need. The window and the service are the same file in both.
function Build-Common {
  New-Item -ItemType Directory -Force $out | Out-Null
  # The secret key makes a system that the appliance trusts. The first build makes it. It never
  # leaves this computer, and the programs only get the public half.
  $env:MASCOT_KEY = Run cargo run --locked --release -q -p os-image '--' key $key
  Run cargo build --locked --release -p os-shell --bin os-shell --target $linux
  Run cargo build --locked --release -p os-boot --target x86_64-unknown-uefi
  # The tests build it once more, with other options.
  Copy-Item "target\$linux\release\os-shell" "$out\mascot"
  # The voice, and the speech model without the parts for Windows.
  if ($voice -eq 'voice') { & scripts\get-voice.ps1 }
  if ($ears -eq 'ears') { & scripts\get-ears.ps1 }
  foreach ($name in 'ears', 'voice') {
    if (Test-Path "$out\$name") { Remove-Item "$out\$name" -Recurse }
    New-Item -ItemType Directory "$out\$name" | Out-Null
  }
  Copy-Item $ears\*.ort, $ears\tokenizer.bin, $ears\LICENSE-moonshine.txt "$out\ears"
  Copy-Item $voice\* "$out\voice"
}

# An image or an update with our own kernel, this first program and these files.
function New-Core($name, $version, $first, [string[]]$more) {
  Run cargo run --locked --release -q -p os-image '--' "$out\$name" $key $version $uefi\os-boot.efi $uefi\os-core.efi '-' $first @more
}

function Build-Core {
  Run cargo build --locked --release -p os-program --target x86_64-unknown-uefi
  Run cargo build --locked --release -p os-core --target x86_64-unknown-uefi
  foreach ($name in 'core.img', 'core.recovery.img') { New-Core $name $now $uefi\first.efi @("$out\mascot", "$out\ears", "$out\voice") }
}

function Build-Image {
  Build-Common
  New-Image mascot-os.img $now "target\$linux\release\os-shell" @("$out\ears", "$out\voice")
}

# The virtual machine. The image is read-only. It uses the processor's
# help for virtual machines when Windows already offers it, and works without. With that help, this
# QEMU hangs as soon as a window shows its usual screen (VGA), so it gets another one (virtio).
function Get-Machine($name) {
  $share = Resolve-Path base\qemu\share
  @(
    '-machine', 'q35', '-accel', 'whpx', '-accel', 'tcg', '-cpu', 'max', '-smp', '2', '-m', '1024', '-nic', 'none', '-no-reboot',
    '-drive', "if=pflash,format=raw,readonly=on,file=$share\edk2-x86_64-code.fd",
    '-drive', "if=virtio,format=raw,readonly=on,file=$PWD\$out\$name.img",
    '-vga', 'virtio', '-device', 'virtio-tablet-pci'
  )
}

# A network card. QEMU passes on what goes out, like any program in Windows. Nothing from outside
# can come in, and no setting of Windows changes.
$cable = '-netdev', 'user,id=cable', '-device', 'virtio-net-pci,netdev=cable'

# A new data disk. The appliance only ever writes to a disk with this mark. An existing file is
# never replaced.
function New-Disk($path, $size) {
  if (Test-Path $path) { return }
  [IO.File]::WriteAllBytes("$PWD\$path.new", @())
  # Then the file takes only the space that is used, and Windows does not fill it with zeros first.
  Run fsutil sparse setflag "$path.new"
  $file = [IO.File]::Open("$PWD\$path.new", 'Open')
  try {
    $file.SetLength($size)
    $mark = [Text.Encoding]::ASCII.GetBytes("MASCOT NEW DISK`n")
    $file.Write($mark, 0, $mark.Length)
  } finally { $file.Close() }
  Move-Item "$path.new" $path
}
# The speaker and the microphone of the laptop. Windows opens the microphone only while the user
# holds "Talk".
$sound = '-audiodev', 'dsound,id=sound', '-device', 'virtio-sound-pci,audiodev=sound'
$qemu = "$PWD\base\qemu\qemu-system-x86_64.exe"

if ($do -eq 'core') {
  Build-Common
  Build-Core
  return
}
Get-Base
if ($do -eq 'get') { return }
if ($do -eq 'own') { Build-Common; Build-Core } else { Build-Image }
if ($do -eq 'build') { return }
if ($do -in 'start', 'own') {
  $image, $disk = if ($do -eq 'own') { 'core', 'disk\own.img' } else { 'mascot-os', 'disk\mascot.img' }
  'Close the window or press "Turn off" to end it.'
  New-Item -ItemType Directory -Force disk | Out-Null
  New-Disk $disk 1GB
  # QEMU would let two virtual machines write to one disk, and that destroys it.
  try { [IO.File]::Open("$PWD\$disk", 'Open', 'ReadWrite', 'None').Close() }
  catch { throw 'MascotOS is running already, or another program uses its disk.' }
  $more = @()
  $free = (Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1MB
  if (-not (Get-Brain)) { 'There is no planning model on this computer (lfm3:1.7b in Ollama). It starts without one, and does only clear commands.' }
  elseif ($free -lt 3) { 'Windows has only {0:n1} GB of free memory. The planning model needs 3 GB, so it starts without it. To use it, close some programs and start again.' -f $free }
  else { $more = $thinking }
  Run $qemu @(Get-Machine $image) @cable @sound @more -drive "if=virtio,format=raw,file=$PWD\$disk" -name MascotOS -serial "file:$out\serial.log"
  return
}

if (-not (Get-Brain)) { throw 'The tests need the planning model: lfm3:1.7b in Ollama on this computer.' }
$env:MASCOT_MODEL = $brain

# Test 8: the tests of the shared core inside the appliance, and crashes of the window and the service.
$core = 'policy-engine', 'disk-keys', 'storage', 'wallet-service', 'tool-runtime', 'worker-adapters', 'agent-core', 'mascot-ui', 'os-shell', 'os-program', 'voice', 'thinker' | ForEach-Object { '-p', $_ }
$built = Run cargo test --locked --release @core --target $linux --no-run --message-format=json | ForEach-Object { try { $_ | ConvertFrom-Json } catch {} } | Where-Object executable
$inside = "$out\inside"
if (Test-Path $inside) { Remove-Item $inside -Recurse -Force }
New-Item -ItemType Directory $inside | Out-Null
Copy-Item "$out\mascot" "$inside\mascot"
$first = ($built | Where-Object { $_.target.name -eq 'tests-inside' }).executable
$built | Where-Object { $_.profile.test -and $_.target.kind -notcontains 'example' -and $_.target.name -notin 'boot', 'real', 'known' } |
  ForEach-Object { Copy-Item $_.executable ('{0}\test-{1}-{2}' -f $inside, $_.target.name, $_.target.kind[0]) }
New-Image tests-inside.img $now $first (Get-ChildItem $inside).FullName
Run cargo test --locked -p os-shell --test boot --no-run
# A newer system, one that is ours but does not start, and one that is too large for the disks of before.
New-Image newer.update ($now + 86400) "target\$linux\release\os-shell" @()
New-Image broken.update ($now + 86401) scripts\appliance.ps1 @()
New-Image large.update ($now + 86402) "target\$linux\release\os-shell" @("$out\ears", 'voice')

# Phase 2: our own kernel without Linux, and the same one with mistakes on purpose.
Run cargo build --locked --release -p os-program --target x86_64-unknown-uefi
Run cargo build --locked --release -p os-core --target x86_64-unknown-uefi --features tries
New-Core tries.img $now $uefi\tries.efi @()
Build-Core
New-Core core-small.img $now $uefi\first.efi "$out\mascot"
New-Core ours-newer.update ($now + 86400) $uefi\first.efi "$out\mascot"
New-Core ours-broken.update ($now + 86401) scripts\appliance.ps1 @()
New-Core ours-large.update ($now + 86402) $uefi\first.efi @("$out\mascot", "$out\ears", 'voice')
# The rules, the storage, the wallet and the mascot on our own kernel: the same files as above.
$ours = Get-ChildItem $inside | Where-Object Name -match '^(mascot$|test-(linux|policy_engine|storage|wallet_service)-)' | ForEach-Object FullName
New-Core ours.img $now $uefi\inside.efi $ours

# The same source once more, in another folder and from the beginning. All bytes have to be the same.
# It can't be inside this one, or cargo would read the settings of both.
$copy = "$([IO.Path]::GetTempPath())mascot-same"
if (Test-Path $copy) { Remove-Item $copy -Recurse -Force }
foreach ($f in git ls-files) {
  if (-not (Test-Path $f)) { continue }
  New-Item -ItemType Directory -Force (Split-Path "$copy\$f") | Out-Null
  Copy-Item $f "$copy\$f"
}
Run powershell -ExecutionPolicy Bypass -File "$copy\scripts\appliance.ps1" core -version $now -key "$PWD\keys\system.key" -ears "$PWD\ears" -voice "$PWD\voice"
foreach ($name in 'core.img', 'core.recovery.img') {
  if ((Get-FileHash "$out\$name").Hash -ne (Get-FileHash "$copy\$out\$name").Hash) { throw "The second build of $name is not the same." }
}
Remove-Item $copy -Recurse -Force
'Built twice: the images with our own kernel are the same, to the last byte'
$env:MASCOT_OURS = "$PWD\$out\ours.img"
$env:MASCOT_CORE = "$PWD\$out\core.img"
$env:MASCOT_SMALL = "$PWD\$out\core-small.img"
$env:MASCOT_TRIES = "$PWD\$out\tries.img"

# Both virtual machines run at the same time.
$log = "$out\inside.log"
# A sound card that nobody can hear, to see who may use it.
$card = '-audiodev', 'none,id=sound', '-device', 'virtio-sound-pci,audiodev=sound'
# A disk that begins like a planning model and ends too early.
$bytes = New-Object byte[] 1MB
[Text.Encoding]::ASCII.GetBytes('GGUF').CopyTo($bytes, 0)
[IO.File]::WriteAllBytes("$PWD\$out\damaged.gguf", $bytes)
$options = @(Get-Machine tests-inside) + $cable + $card + @('-drive', "if=virtio,format=raw,readonly=on,file=$PWD\$out\damaged.gguf", '-display', 'none', '-serial', "file:$log")
$machine = Start-Process $qemu ($options | ForEach-Object { "`"$_`"" }) -PassThru -WindowStyle Hidden
try {
  # The real image, used like a person does, without a disk or a network, and with them.
  if (Test-Path "$out\test-disk.img") { Remove-Item "$out\test-disk.img" }
  New-Disk "$out\test-disk.img" 64MB
  $env:MASCOT_DISK = "$PWD\$out\test-disk.img"
  $env:MASCOT_QEMU = (@($qemu) + (Get-Machine mascot-os)) -join "`n"
  $env:MASCOT_IMAGE = "$PWD\$out\mascot-os.img"
  # Somebody who talks to the appliance.
  Add-Type -AssemblyName System.Speech
  $somebody = New-Object System.Speech.Synthesis.SpeechSynthesizer
  $somebody.SetOutputToWaveFile("$PWD\$out\talk.wav", (New-Object System.Speech.AudioFormat.SpeechAudioFormatInfo 48000, 'Sixteen', 'Mono'))
  $somebody.Speak('How much battery and storage do I have?')
  $somebody.Dispose()
  $env:MASCOT_TALK = "$PWD\$out\talk.wav"
  $env:MASCOT_SPEAKER = "$PWD\$out\speaker.wav"
  # Each virtual machine takes 1 GB, so only a few run at the same time.
  Run cargo test --locked -p os-shell --test boot '--' --ignored --nocapture --test-threads=4 --skip it_plans
  foreach ($name in 'speaker.wav', 'speaker.ours.wav') {
    $env:MASCOT_SPEAKER = "$PWD\$out\$name"
    Run cargo test --locked --release -p voice the_appliance_says '--' --ignored --nocapture
  }
  [void]$machine.WaitForExit(300000)
} finally {
  if (-not $machine.HasExited) { $machine.Kill() }
}
# The planning model needs much memory and many processors, so each of these runs alone.
$env:MASCOT_THINKING = $thinking -join "`n"
Run cargo test --locked -p os-shell --test boot it_plans '--' --ignored --nocapture --test-threads=1
Run cargo test --locked --release -p thinker --test known '--' --ignored --test-threads=1
Run cargo test --locked --release -p agent-core --lib most_free_requests '--' --ignored --nocapture
# Both images in a real window, as "start" and "own" show them.
foreach ($image in 'mascot-os', 'core') {
  $log2 = "$out\window-$image.log"
  if (Test-Path $log2) { Remove-Item $log2 }
  $options = @(Get-Machine $image) + $cable + $sound + @('-name', 'MascotOS', '-serial', "file:$log2")
  $machine = Start-Process $qemu ($options | ForEach-Object { "`"$_`"" }) -PassThru
  try {
    $end = (Get-Date).AddSeconds(60)
    do {
      Start-Sleep 1
      $shown = (Test-Path $log2) -and (Select-String -Quiet 'the board is on the screen' $log2)
    } until ($shown -or $machine.HasExited -or (Get-Date) -gt $end)
  } finally {
    if (-not $machine.HasExited) { $machine.Kill() }
  }
  if (-not $shown) { throw "The image $image does not start in a window. See $log2." }
  "In a window: the board is on the screen ($image)"
}
Get-Content $log | Select-String '^INSIDE|^test result|FAILED|panicked'
if (-not (Select-String -Quiet '^INSIDE: all passed' $log)) { throw "Tests inside the appliance failed. See $log." }
'All tests of the appliance passed.'
