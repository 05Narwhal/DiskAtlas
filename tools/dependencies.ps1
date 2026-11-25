# Downloads shared by package-windows.ps1 and dev-setup.ps1. Dot-source it, with $cache set to the
# download folder. To update a dependency, change the version, the URL and the hash together (the
# hash of a new download is printed on a mismatch).

$ffmpegDependency = @{
    File   = 'ffmpeg-9.1-essentials_build.zip'
    Url    = 'https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.zip'
    Sha256 = 'b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd'
}

function Get-Dependency($dep) {
    New-Item -ItemType Directory -Force $cache | Out-Null
    $path = Join-Path $cache $dep.File
    for ($try = 1; $try -le 4; $try++) {
        if (-not (Test-Path $path)) {
            Write-Host "downloading $($dep.File) (try $try)"
            try { Invoke-WebRequest -Uri $dep.Url -OutFile $path -UseBasicParsing } catch { Remove-Item $path -ErrorAction SilentlyContinue; continue }
        }
        $actual = (Get-FileHash $path -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actual -eq $dep.Sha256) { return $path }
        Write-Host "hash of $($dep.File) is $actual, expected $($dep.Sha256)"
        Remove-Item $path
    }
    throw "could not fetch a verified $($dep.File)"
}
