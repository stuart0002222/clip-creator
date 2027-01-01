# Tests pushing a transcript to an Immich asset (description, tag, custom metadata).
# Run from PowerShell 5.1:
#   powershell -ExecutionPolicy Bypass -File tools\test-immich-transcript.ps1
# Options:
#   -Url https://immich.example.com     (default: ImmichUrl from Clip Creator settings)
#   -Video C:\path\to\clip.mp4          (default: a generated 6 second test clip)
#   -SkipTags                           (only test description + metadata)
#   -Description "text to set"          (default: a short sample transcript)
param(
  [string]$Url = "",
  [string]$Video = "",
  [switch]$SkipTags,
  [string]$Description = ""
)
$ErrorActionPreference = 'Stop'

$cfgPath = Join-Path $env:APPDATA 'ClipCreator\ClipCreator.settings.json'
if (-not $Url -and (Test-Path $cfgPath)) {
  try {
    $cfg = Get-Content -Raw -Encoding UTF8 $cfgPath | ConvertFrom-Json
    if ($cfg.ImmichUrl) { $Url = [string]$cfg.ImmichUrl }
  } catch { }
}
if (-not $Url) { $Url = Read-Host 'Immich server address (e.g. https://immich.example.com)' }
$Url = $Url.Trim().TrimEnd('/')
if (-not $Url.StartsWith('http://') -and -not $Url.StartsWith('https://')) { $Url = 'http://' + $Url }
$api = $Url
if (-not $api.EndsWith('/api')) { $api = $api + '/api' }
$site = $Url -replace '/api$', ''

$sec = Read-Host 'Immich API key (typing is hidden)' -AsSecureString
$bstr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($sec)
try { $key = [Runtime.InteropServices.Marshal]::PtrToStringAuto($bstr) } finally { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($bstr) }
if (-not $key) { throw 'No API key entered.' }

function Show-Err($r) {
  if ($r.Text) {
    $t = $r.Text.Trim()
    if ($t.Length -gt 400) { $t = $t.Substring(0, 400) + '...' }
    return "HTTP $($r.Code): $t"
  }
  return "HTTP $($r.Code)"
}

function Curl-Api {
  param([string]$Method, [string]$Path, $Body = $null)
  $cargs = @('-sS', '-X', $Method, ($api + $Path), '-H', "x-api-key: $key", '-H', 'Accept: application/json', '-w', "`n%{http_code}")
  $tmp = $null
  if ($null -ne $Body) {
    $tmp = [IO.Path]::GetTempFileName()
    $json = $Body | ConvertTo-Json -Depth 12 -Compress
    [IO.File]::WriteAllText($tmp, $json, (New-Object System.Text.UTF8Encoding($false)))
    $cargs += @('-H', 'Content-Type: application/json', '--data-binary', "@$tmp")
  }
  $raw = (& curl.exe @cargs) -join "`n"
  if ($tmp) { Remove-Item $tmp -ErrorAction SilentlyContinue }
  $code = 0
  $txt = $raw
  $nl = $raw.LastIndexOf("`n")
  if ($nl -ge 0) {
    $maybe = $raw.Substring($nl + 1).Trim()
    if ([int]::TryParse($maybe, [ref]$code)) { $txt = $raw.Substring(0, $nl) }
  }
  $obj = $null
  if ($txt.Trim()) { try { $obj = $txt | ConvertFrom-Json } catch { } }
  return [pscustomobject]@{ Code = $code; Text = $txt; Json = $obj }
}

# ---- a video to test with (a tiny generated one if none was given) ----
$madeVideo = $false
if (-not $Video) {
  $ff = Join-Path $PSScriptRoot 'ffmpeg.exe'
  if (-not (Test-Path $ff)) { throw 'ffmpeg.exe was not found next to this script. Pass -Video <path> to use your own clip.' }
  $Video = Join-Path $env:TEMP ('cc-immich-test-' + [guid]::NewGuid().ToString('N').Substring(0, 8) + '.mp4')
  & $ff -hide_banner -loglevel error -y -f lavfi -i 'testsrc2=size=640x360:rate=30' -f lavfi -i 'sine=frequency=440:sample_rate=48000' -t 6 -c:v libx264 -pix_fmt yuv420p -c:a aac -shortest $Video
  if ($LASTEXITCODE -ne 0 -or -not (Test-Path $Video)) { throw 'ffmpeg could not make the test video.' }
  $madeVideo = $true
}
if (-not (Test-Path $Video)) { throw "Video not found: $Video" }
$videoFull = (Get-Item $Video).FullName
$videoName = Split-Path $videoFull -Leaf

if (-not $Description) {
  $Description = "Clip Creator transcript test - $videoName`n" +
    "[00:01] You: Okay, I am dropping in on the market right now.`n" +
    "[00:04] Josh: Two squads, one is pushing from the left side.`n" +
    "[00:09] You: I need a shield battery, do you have one?"
}

# ---- 1. upload ----
$stamp = [DateTime]::UtcNow.ToString('yyyyMMddHHmmss')
$iso = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ss.fffZ')
$upArgs = @('-sS', '-X', 'POST', ($api + '/assets'), '-H', "x-api-key: $key", '-H', 'Accept: application/json', '-w', "`n%{http_code}",
  '-F', ('assetData=@"' + $videoFull + '"'),
  '-F', "filename=$videoName",
  '-F', 'isFavorite=false',
  '-F', "deviceAssetId=cc-test-$stamp",
  '-F', 'deviceId=clip-creator-test',
  '-F', "fileCreatedAt=$iso",
  '-F', "fileModifiedAt=$iso")
$raw = (& curl.exe @upArgs) -join "`n"
$code = 0
$txt = $raw
$nl = $raw.LastIndexOf("`n")
if ($nl -ge 0) {
  $maybe = $raw.Substring($nl + 1).Trim()
  if ([int]::TryParse($maybe, [ref]$code)) { $txt = $raw.Substring(0, $nl) }
}
$upJson = $null
try { $upJson = $txt | ConvertFrom-Json } catch { }
if ($code -lt 200 -or $code -ge 300 -or -not $upJson -or -not $upJson.id) {
  if ($madeVideo) { Remove-Item $videoFull -ErrorAction SilentlyContinue }
  throw "Upload failed (HTTP $code): $txt"
}
$id = [string]$upJson.id
Write-Host "Uploaded: asset $id"

# ---- 2. description ----
$r = Curl-Api 'PATCH' "/assets/$id" @{ description = $Description }
$used = 'PATCH'
if ($r.Code -eq 404 -or $r.Code -eq 405) {
  $r = Curl-Api 'PUT' "/assets/$id" @{ description = $Description }
  $used = 'PUT'
}
if ($r.Code -ge 200 -and $r.Code -lt 300) { Write-Host "Description set ($used /assets/{id})" }
else { Write-Host ("Description FAILED (" + $used + "): " + (Show-Err $r)) }

# ---- 3. tag ----
if (-not $SkipTags) {
  $tag = $null
  $tags = Curl-Api 'GET' '/tags'
  if ($tags.Code -eq 200 -and $tags.Json) {
    $tag = @($tags.Json) | Where-Object { $_.name -eq 'clip-creator-test' -or $_.value -eq 'clip-creator-test' } | Select-Object -First 1
  }
  if (-not $tag) {
    $new = Curl-Api 'POST' '/tags' @{ name = 'clip-creator-test'; color = '#A897FF' }
    if ($new.Code -ge 200 -and $new.Code -lt 300 -and $new.Json -and $new.Json.id) { $tag = $new.Json; Write-Host 'Created tag clip-creator-test' }
    else { Write-Host ("Tag create FAILED: " + (Show-Err $new)) }
  }
  if ($tag) {
    $assign = Curl-Api 'PUT' ("/tags/" + $tag.id + "/assets") @{ ids = @($id) }
    if ($assign.Code -ge 200 -and $assign.Code -lt 300) { Write-Host "Tagged: clip-creator-test" }
    else { Write-Host ("Tag assign FAILED: " + (Show-Err $assign)) }
  }
} else {
  Write-Host 'Tags skipped (-SkipTags)'
}

# ---- 4. custom metadata ----
$metaBody = @{ items = @(
  @{ key = 'clip-creator.transcript'; value = @{ text = $Description; speakers = @('You', 'Josh'); source = 'clip-creator-test'; version = 1 } }
) }
$r = Curl-Api 'PUT' "/assets/$id/metadata" $metaBody
if ($r.Code -ge 200 -and $r.Code -lt 300) { Write-Host 'Custom metadata set (clip-creator.transcript)' }
else { Write-Host ("Custom metadata FAILED: " + (Show-Err $r)) }

# ---- 5. read metadata back ----
$get = Curl-Api 'GET' "/assets/$id/metadata"
if ($get.Code -eq 200) {
  $keys = @($get.Json) | ForEach-Object { $_.key }
  Write-Host ("Metadata on asset: " + (($keys -join ', ')))
} else {
  Write-Host ("Reading metadata FAILED: " + (Show-Err $get))
}

if ($madeVideo) { Remove-Item $videoFull -ErrorAction SilentlyContinue }

Write-Host ''
Write-Host "Open in Immich: $site/photos/$id"
Write-Host 'Check the description, the clip-creator-test tag and the metadata above. Delete this test asset in Immich when done.'
