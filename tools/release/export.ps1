# Disk Atlas: builds the public GitHub repository from this one (X5 K4, spec Y12).
#
#   tools\release\export.ps1 -Out D:\scratch\DiskAtlas
#   tools\release\export.ps1 -Out D:\scratch\DiskAtlas -CommitAnyway   commit even if the scan found something
#
# What it does, in order:
#   1. Copies every file git tracks (so nothing ignored or untracked) into -Out, a new or empty folder,
#      leaving out the folders below and every path matched by tools\release\denylist.txt.
#   2. Drops the absolute `path = "X:/..."` keys from every Cargo.toml, so the atlas-* libraries come
#      from crates.io, and lets cargo move Cargo.lock over to them. Until the libraries are published
#      that step fails and says so; the export is still written.
#   3. Scans every text file for the private things a public commit must not carry: the git email of
#      this repo, local drive paths, user folders, and any mention of Claude or a co-author trailer.
#      The findings go to the console and to <Out>.scan.txt (beside the export, never inside it).
#   4. If the scan is clean (or -CommitAnyway), `git init -b main` in -Out and one commit, authored as
#      the user.name and user.email of this repo's git config, with no trailer. Nothing is pushed.
param(
    [Parameter(Mandatory)][string]$Out,
    [switch]$CommitAnyway
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
Set-Location $root

# Never in the public tree, whatever git tracks.
$excludedDirs = @('.claude', 'shots', 'graphify-out', '.worktrees', 'target', 'dist')
$excludedNames = @('CLAUDE.md')

$denyFile = Join-Path $PSScriptRoot 'denylist.txt'
$deny = @()
if (Test-Path $denyFile) {
    $deny = Get-Content $denyFile | ForEach-Object { $_.Trim() } | Where-Object { $_ -and -not $_.StartsWith('#') }
}

if (Test-Path $Out) {
    if (Get-ChildItem -Force $Out | Select-Object -First 1) { throw "$Out is not empty" }
} else {
    New-Item -ItemType Directory $Out | Out-Null
}
$Out = (Resolve-Path $Out).Path
if ($Out.StartsWith($root, [System.StringComparison]::OrdinalIgnoreCase)) { throw '-Out must be outside this repository' }

# 1. Copy.
$files = git -c core.quotepath=off ls-files --cached
if ($LASTEXITCODE -ne 0) { throw 'git ls-files failed' }
$copied = 0
$skipped = 0
foreach ($rel in $files) {
    $parts = $rel -split '/'
    $drop = ($parts | Where-Object { $excludedDirs -contains $_ }) -or ($excludedNames -contains $parts[-1])
    if (-not $drop) {
        foreach ($pattern in $deny) {
            if ($rel -like $pattern) { $drop = $true; break }
        }
    }
    $src = Join-Path $root $rel
    if ($drop -or -not (Test-Path -LiteralPath $src -PathType Leaf)) { $skipped++; continue }
    $dst = Join-Path $Out $rel
    New-Item -ItemType Directory -Force (Split-Path $dst -Parent) | Out-Null
    Copy-Item -LiteralPath $src -Destination $dst
    $copied++
}
Write-Host "copied $copied files, left out $skipped"

# 2. Absolute path dependencies.
$absPath = ',\s*path\s*=\s*"[A-Za-z]:[\\/][^"]*"'
foreach ($toml in Get-ChildItem -Path $Out -Recurse -Filter Cargo.toml -File) {
    $text = [System.IO.File]::ReadAllText($toml.FullName)
    $new = [regex]::Replace($text, $absPath, '')
    if ($new -ne $text) {
        [System.IO.File]::WriteAllText($toml.FullName, $new)
        Write-Host "dropped local path keys in $($toml.FullName.Substring($Out.Length + 1))"
    }
}
$lockNote = 'Cargo.lock points at crates.io for the atlas-* libraries.'
Push-Location $Out
$ErrorActionPreference = 'Continue'   # cargo writes progress to stderr
try {
    # Re-resolves only what changed (the atlas-* entries); every other locked version stays.
    cargo metadata --format-version 1 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) {
        $lockNote = 'Cargo.lock NOT updated: cargo could not resolve the atlas-* libraries on crates.io (not published yet?). Publish them, then run the export again.'
    }
} finally { Pop-Location; $ErrorActionPreference = 'Stop' }
Write-Host $lockNote

# 3. Scan.
$checks = [ordered]@{}
$email = (git config user.email)
if ($email) { $checks['git email'] = [regex]::Escape($email.Trim()) }
$checks['local drive path (X:)'] = '(?i)\bX:[\\/]'
# This machine's user folder; test strings like C:\Users\someone are fine.
if ($env:USERNAME) { $checks['user folder (C:\Users\<you>)'] = "(?i)\bC:[\\/]+Users[\\/]+$([regex]::Escape($env:USERNAME))\b" }
$checks['Claude'] = '(?i)claude'
$checks['Anthropic'] = '(?i)anthropic'
$checks['co-author trailer'] = '(?i)co-authored-by'

$findings = New-Object System.Collections.Generic.List[string]
$counts = [ordered]@{}
foreach ($name in $checks.Keys) { $counts[$name] = 0 }
foreach ($file in Get-ChildItem -Path $Out -Recurse -File -Force) {
    if ($file.FullName -like (Join-Path $Out '.git\*')) { continue }
    $rel = $file.FullName.Substring($Out.Length + 1)
    foreach ($name in $checks.Keys) {
        if ($rel -match $checks[$name]) {
            $findings.Add("[$name] $rel (file name)"); $counts[$name]++
        }
    }
    $bytes = [System.IO.File]::ReadAllBytes($file.FullName)
    if ($bytes.Length -gt 8MB -or [Array]::IndexOf($bytes, [byte]0, 0, [Math]::Min($bytes.Length, 8000)) -ge 0) { continue }
    $lines = [System.Text.Encoding]::UTF8.GetString($bytes) -split "`n"
    for ($i = 0; $i -lt $lines.Length; $i++) {
        foreach ($name in $checks.Keys) {
            if ($lines[$i] -match $checks[$name]) {
                $findings.Add("[$name] ${rel}:$($i + 1)"); $counts[$name]++
            }
        }
    }
}
# Images the README shows must be in the export (screenshots live in docs/screenshots, not shots/).
$counts['README image missing'] = 0
$readme = Join-Path $Out 'README.md'
if (Test-Path $readme) {
    foreach ($m in [regex]::Matches((Get-Content -Raw $readme), '!\[[^\]]*\]\(([^)\s:]+)\)')) {
        if (-not (Test-Path (Join-Path $Out $m.Groups[1].Value))) {
            $findings.Add("[README image missing] $($m.Groups[1].Value)"); $counts['README image missing']++
        }
    }
}
$report = "$Out.scan.txt"
$summary = foreach ($name in $counts.Keys) { '{0,5}  {1}' -f $counts[$name], $name }
@('Disk Atlas export scan', "export: $Out", $lockNote, '', $summary, '', $findings) | Set-Content -Encoding UTF8 $report
Write-Host ''
$summary | ForEach-Object { Write-Host $_ }
Write-Host "full list: $report"

if ($findings.Count -gt 0 -and -not $CommitAnyway) {
    Write-Host "not committed: the scan found $($findings.Count) lines. Fix them here (or add the path to tools\release\denylist.txt) and export again, or pass -CommitAnyway."
    exit 1
}

# 4. Commit as the repo's author, no trailer.
$name = (git config user.name)
if (-not $name -or -not $email) { throw 'git config user.name and user.email must be set' }
$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
Push-Location $Out
try {
    git init -q -b main
    git add -A
    git -c user.name="$($name.Trim())" -c user.email="$($email.Trim())" -c commit.gpgsign=false commit -q -m "Disk Atlas $version"
    if ($LASTEXITCODE -ne 0) { throw 'git commit failed' }
    git log --format='%h %an %s' -1
} finally { Pop-Location }
Write-Host 'Committed on main. Nothing was pushed: add the GitHub remote and push yourself.'
