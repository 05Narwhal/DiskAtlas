# Sets up what a `cargo run` build needs that the installer would bundle: the pinned ffmpeg, put in
# %LOCALAPPDATA%\DiskAtlas\ffmpeg, which Disk Atlas searches before PATH (X6 Z10). Without it a dev
# run uses whatever ffmpeg is on the PATH, which may be too old for HEVC, VP9 or AV1. Run it once,
# and again after the pin in dependencies.ps1 changes.
#
#   powershell -ExecutionPolicy Bypass -File tools\dev-setup.ps1
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$cache = Join-Path (Split-Path $PSScriptRoot -Parent) 'target\package-cache'
. (Join-Path $PSScriptRoot 'dependencies.ps1')

$target = Join-Path $env:LOCALAPPDATA 'DiskAtlas\ffmpeg'
$archive = Get-Dependency $ffmpegDependency
New-Item -ItemType Directory -Force $target | Out-Null

Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [System.IO.Compression.ZipFile]::OpenRead($archive)
try {
    foreach ($name in 'ffmpeg.exe', 'ffprobe.exe') {
        $entry = $zip.Entries | Where-Object { $_.FullName -like "*/bin/$name" } | Select-Object -First 1
        if (-not $entry) { throw "$name not found in the ffmpeg archive" }
        [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $target $name), $true)
    }
}
finally { $zip.Dispose() }
Write-Host "ffmpeg is in $target"
& (Join-Path $target 'ffmpeg.exe') -version | Select-Object -First 1
