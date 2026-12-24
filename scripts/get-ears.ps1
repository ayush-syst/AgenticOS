# Downloads the speech model and its library (166 MB) into the folder "ears" and checks every byte.
# Source: github.com/moonshine-ai/moonshine, version 0.1.6, MIT licence. Files that are fine stay.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue' # the progress bar makes downloads very slow
Set-Location (Split-Path $PSScriptRoot)
New-Item -ItemType Directory -Force ears | Out-Null
Copy-Item docs\licenses\* ears

$models = 'https://download.moonshine.ai/model/small-streaming-en/quantized_26_11_02'
$wheel = 'https://files.pythonhosted.org/packages/7f/07/aafde753e2819bc5dca333b45a90f3dad475a41da2c97ddd60ccc6e37479/moonshine_voice-0.1.6-py3-none-win_amd64.whl'
$wheelHash = '29a54f9249d41735db62b1f97272905cf114554f293c166f0f4f81655a4a2cfc'
$model = [ordered]@{
  'adapter.ort'           = '100d4806a3ba19b739fa9ae5c952e4d5267983090eea4a085e08d3e0bfd6875b'
  'cross_kv.ort'          = 'aa0ed033b7065ef744c36dce00228c708b43f2f2410e8ec782a960105c8595f7'
  'decoder_kv.ort'        = 'e4fae3869851b861177b5e1619c77ec9262365b2747ec322298d11753e88b38d'
  'encoder.ort'           = 'f61486dc7b017cee99196366dcc977a173f45f2f387b0b7977695d0f0565d234'
  'frontend.model.ort'    = '4a8d5ef7e99a5e3011dbf09ffac4176056587f2aec20f885d606b9f55fbed408'
  'frontend.weights.ort'  = '5379f3dfebe849c6cbacf84f0aa7441956f9572efe1720d44aa267e7dff93056'
  'streaming_config.json' = '26f02b6afb22d60871a5efd85c3d38e569cc0ddb6c5eb6e93d3260152ae8a47a'
  'tokenizer.bin'         = '6884b35fd6377d4c4d32336a0bc152f36b64d1e45b6503683cdc238250a8472d'
}
$library = [ordered]@{ # name here = place in the wheel, checksum
  'moonshine.dll'   = 'moonshine_voice/moonshine.dll', '1d40372b2822b66367ba5fd269fd50ac23d70c145a401960b49e81718f230d24'
  'onnxruntime.dll' = 'moonshine_voice/onnxruntime.dll', 'dec964ab1ee36cc9b0ae247d13b376627992fc57dec0454354017ab8fd84f1ea'
  'test-voice.wav'  = 'moonshine_voice/assets/two_cities.wav', 'f3348494d77cb74a02862f5e685ed09faf3e75832c5cc5c80703282c2cd8b52e' # only for tests
}

function Good($file, $hash) { (Test-Path $file) -and (Get-FileHash $file -Algorithm SHA256).Hash -eq $hash }
function Get-Checked($url, $file, $hash) {
  "download $file"
  Invoke-WebRequest $url -OutFile "$file.new" -UseBasicParsing
  if (-not (Good "$file.new" $hash)) { Remove-Item "$file.new"; throw "$url is not the file I expect. I did not keep it." }
  Move-Item "$file.new" $file -Force
}

foreach ($name in $model.Keys) { if (-not (Good "ears\$name" $model[$name])) { Get-Checked "$models/$name" "ears\$name" $model[$name] } }
$missing = @($library.Keys | Where-Object { -not (Good "ears\$_" $library[$_][1]) })
if ($missing) {
  Get-Checked $wheel 'ears\library.zip' $wheelHash
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  $zip = [IO.Compression.ZipFile]::OpenRead("$PWD\ears\library.zip")
  try { foreach ($name in $missing) { [IO.Compression.ZipFileExtensions]::ExtractToFile($zip.GetEntry($library[$name][0]), "$PWD\ears\$name", $true) } }
  finally { $zip.Dispose() }
  Remove-Item ears\library.zip
  foreach ($name in $missing) { if (-not (Good "ears\$name" $library[$name][1])) { throw "$name is damaged." } }
}
"The ears are ready: $([math]::Round((Get-ChildItem ears | Measure-Object Length -Sum).Sum / 1MB)) MB in $PWD\ears"
