# Disk Atlas: builds the release binaries and the one-file Windows installer (X3 P4, spec 4.4).
#
#   tools\package-windows.ps1              release build, writes dist\disk-atlas-setup.exe
#   tools\package-windows.ps1 -Debug       debug binaries (fast; for testing the installer itself)
#   tools\package-windows.ps1 -SkipBuild   reuse the binaries already in target\
#
# The payload is everything the app needs at run time, so nothing is downloaded after install:
#   disk-atlas.exe, disk-atlas-helper.exe, disk-atlas-index.exe (the index service, when the crate exists), pdfium.dll (PDF preview), ffmpeg.exe and ffprobe.exe
#   (video and audio preview), and the licences. pdfium and ffmpeg are downloaded once into
#   target\package-cache and checked against the SHA-256 pinned below. To update one, change the
#   version, the URL and the hash together (the hash of a new download is printed on a mismatch).
param(
    [switch]$Debug,
    [switch]$SkipBuild
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

$profileDir = if ($Debug) { 'debug' } else { 'release' }
$cache = Join-Path $root 'target\package-cache'
$dist = Join-Path $root 'dist'
$stage = Join-Path $dist 'stage'

$deps = @{
    pdfium = @{
        File   = 'pdfium-win-x64.tgz'
        Url    = 'https://github.com/bblanchon/pdfium-binaries/releases/download/chromium/8165/pdfium-win-x64.tgz'
        Sha256 = 'ca7338ae7779b8b1b82f4580305c4d762d214f8df1d54b47647fe3cc75989ded'
    }
}
# The ffmpeg pin and the verified download are shared with dev-setup.ps1.
. (Join-Path $PSScriptRoot 'dependencies.ps1')
$deps.ffmpeg = $ffmpegDependency

# The index service (X3 Z2) lives in crates\index-service; this script also works on a branch without it.
$hasService = Test-Path (Join-Path $root 'crates\index-service\Cargo.toml')

if (-not $SkipBuild) {
    # @(...) keeps an array: a one-element `if` result unwraps to a string, and splatting a string passes each character.
    $flags = @(if (-not $Debug) { '--release' })
    $packages = @('-p', 'disk-atlas', '-p', 'disk-atlas-helper', '-p', 'disk-atlas-installer')
    if ($hasService) { $packages += @('-p', 'disk-atlas-index-service') }
    cargo build @flags @packages
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
}
$bin = Join-Path $root "target\$profileDir"
foreach ($name in 'disk-atlas.exe', 'atlas.exe', 'disk-atlas-helper.exe', 'disk-atlas-setup.exe', 'disk-atlas-pack.exe') {
    if (-not (Test-Path (Join-Path $bin $name))) { throw "missing $name in $bin" }
}
if ($hasService -and -not (Test-Path (Join-Path $bin 'disk-atlas-index.exe'))) { throw "missing disk-atlas-index.exe in $bin" }

# Stage the payload.
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force (Join-Path $stage 'licenses') | Out-Null
Copy-Item (Join-Path $bin 'disk-atlas.exe') $stage
Copy-Item (Join-Path $bin 'atlas.exe') $stage
Copy-Item (Join-Path $bin 'disk-atlas-helper.exe') $stage
if ($hasService) { Copy-Item (Join-Path $bin 'disk-atlas-index.exe') $stage }

$work = Join-Path $dist 'unpack'
if (Test-Path $work) { Remove-Item $work -Recurse -Force }
New-Item -ItemType Directory -Force $work | Out-Null

$pdfium = Get-Dependency $deps.pdfium
tar -xzf $pdfium -C $work bin/pdfium.dll LICENSE
if ($LASTEXITCODE -ne 0) { throw 'could not unpack pdfium' }
Copy-Item (Join-Path $work 'bin\pdfium.dll') $stage
Copy-Item (Join-Path $work 'LICENSE') (Join-Path $stage 'licenses\pdfium-LICENSE.txt')

$ffmpeg = Get-Dependency $deps.ffmpeg
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [System.IO.Compression.ZipFile]::OpenRead($ffmpeg)
try {
    foreach ($entry in $zip.Entries) {
        $target = switch -Wildcard ($entry.FullName) {
            '*/bin/ffmpeg.exe' { Join-Path $stage 'ffmpeg.exe' }
            '*/bin/ffprobe.exe' { Join-Path $stage 'ffprobe.exe' }
            '*/LICENSE' { Join-Path $stage 'licenses\ffmpeg-LICENSE.txt' }
            '*/README.txt' { Join-Path $stage 'licenses\ffmpeg-README.txt' }
            default { $null }
        }
        if ($target) { [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $target, $true) }
    }
} finally { $zip.Dispose() }
foreach ($name in 'ffmpeg.exe', 'ffprobe.exe') {
    if (-not (Test-Path (Join-Path $stage $name))) { throw "$name not found in the ffmpeg archive" }
}

Copy-Item (Join-Path $root 'LICENSE') (Join-Path $stage 'licenses\DiskAtlas-GPL-3.0.txt')
@"
Disk Atlas ships these programs unchanged, as separate executables it starts itself:

  ffmpeg.exe, ffprobe.exe   FFmpeg 9.1, the gyan.dev "essentials" build (GPL v3). Source code and
                            build information: https://www.gyan.dev/ffmpeg/builds/ and
                            https://ffmpeg.org/download.html
  pdfium.dll                PDFium, from https://github.com/bblanchon/pdfium-binaries
                            (BSD-3-Clause and Apache-2.0; see pdfium-LICENSE.txt)

Disk Atlas itself is GPL-3.0-or-later (DiskAtlas-GPL-3.0.txt).
"@ | Set-Content -Encoding UTF8 (Join-Path $stage 'licenses\THIRD-PARTY.txt')

# Pack: setup.exe + zstd archive of the stage folder + trailer.
New-Item -ItemType Directory -Force $dist | Out-Null
$out = Join-Path $dist 'disk-atlas-setup.exe'
& (Join-Path $bin 'disk-atlas-pack.exe') (Join-Path $bin 'disk-atlas-setup.exe') $stage $out
if ($LASTEXITCODE -ne 0) { throw 'packing failed' }
Remove-Item $work -Recurse -Force

# The portable zip: the same payload, unpacked, in one folder (no installer, no registry entries).
$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$zipRoot = Join-Path $dist "zip-work\DiskAtlas-$version"
if (Test-Path (Join-Path $dist 'zip-work')) { Remove-Item (Join-Path $dist 'zip-work') -Recurse -Force }
New-Item -ItemType Directory -Force $zipRoot | Out-Null
Copy-Item (Join-Path $stage '*') $zipRoot -Recurse
$zipOut = Join-Path $dist "disk-atlas-$version-windows-x64-portable.zip"
if (Test-Path $zipOut) { Remove-Item $zipOut }
Compress-Archive -Path $zipRoot -DestinationPath $zipOut -CompressionLevel Optimal
Remove-Item (Join-Path $dist 'zip-work') -Recurse -Force
Write-Host "wrote $zipOut ($([math]::Round((Get-Item $zipOut).Length / 1MB, 1)) MB)"

$size = [math]::Round((Get-Item $out).Length / 1MB, 1)
Write-Host "wrote $out ($size MB)"
Write-Host 'The installer is unsigned: Windows SmartScreen will warn ("Windows protected your PC": More info, Run anyway).'
