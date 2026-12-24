# Downloads the voice of the appliance (29 MB) into the folder "voice" and checks every byte.
# Source: huggingface.co/KittenML/kitten-tts-2-nano, Apache 2.0 licence. Files that are fine stay.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue' # the progress bar makes downloads very slow
Set-Location (Split-Path $PSScriptRoot)
New-Item -ItemType Directory -Force voice | Out-Null
Copy-Item docs\licenses\LICENSE-kitten-tts.txt voice
$from = 'https://huggingface.co/KittenML/kitten-tts-2-nano/resolve/0843ae614780b04e4260c91b601e374c4b81250d'
$files = @( # name here, place there, SHA-256
  @('speak.onnx', 'kitten_tts_2_nano_en.onnx', '3a63a18b3f5cb1dbd99d7f53cb60fdb995e23a21e98d21f9f32d378668dab98e'),
  @('voices.npz', 'voices_en.npz', '8dd673489b0130f23dd32d8c8b7cd49cf454cad029eaa6f0cd8c0f386c374e3e'),
  @('signs.json', 'vocab.json', 'f96ba7baac25095152c28d9d23bca33685cd7411aad802f9fb1c9a3d2b06d046'),
  @('words.json', 'g2p/cmu_misaki_us.json', 'ae564e1a76df3501058a5ec99d135d016759c9475042fb6c3811374daee1ef04'),
  @('spell.safetensors', 'g2p/g2p_bart_en_us/model.safetensors', 'dc4a02e62d4fcb4bb4097ecf00db89b8e1a12a549a52ab6adfbba220b80a55c5'),
  @('spell.json', 'g2p/g2p_bart_en_us/config.json', '8deb3537fb29c63cd9f20d75515ae06e4c92f1b6db0703a2d45bca95b33a53a4')
)
foreach ($f in $files) {
  $name, $place, $hash = $f
  $path = "voice\$name"
  if ((Test-Path $path) -and (Get-FileHash $path -Algorithm SHA256).Hash -eq $hash) { continue }
  "download $place"
  Invoke-WebRequest "$from/$place" -OutFile "$path.new" -UseBasicParsing
  $got = (Get-FileHash "$path.new" -Algorithm SHA256).Hash
  if ($got -ne $hash) { Remove-Item "$path.new"; throw "$place is not the file I expect. I did not keep it." }
  Move-Item "$path.new" $path -Force
}
