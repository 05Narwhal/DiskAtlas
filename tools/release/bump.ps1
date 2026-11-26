# Disk Atlas: sets the version for a release (X7 U5).
#
#   tools\release\bump.ps1 26.1.0-beta -DryRun    show what would change, write nothing
#   tools\release\bump.ps1 26.1.0-beta            do it
#
# Updates, in this order:
#   1. [workspace.package] version in Cargo.toml (every crate inherits it);
#   2. Cargo.lock, through `cargo update --workspace --offline` (only the workspace members move);
#   3. CHANGELOG.md: the "## [<version>] - unreleased" heading gets today's date.
# It refuses when the version is not YY.minor.patch with an optional -tag, when the CHANGELOG has
# no section for it, or when the version is already set. It does not commit, tag or push.
param(
    [Parameter(Mandatory, Position = 0)][string]$Version,
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
Set-Location $root

if ($Version -notmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?$') { throw "'$Version' is not a version like 26.1.0 or 26.1.0-beta" }

$cargoToml = Join-Path $root 'Cargo.toml'
$changelog = Join-Path $root 'CHANGELOG.md'
$utf8 = New-Object System.Text.UTF8Encoding($false)

# 1. Cargo.toml: the version line inside [workspace.package] only.
$toml = [System.IO.File]::ReadAllText($cargoToml)
$section = [regex]::Match($toml, '(?ms)^\[workspace\.package\]\s*$.*?(?=^\[|\z)')
if (-not $section.Success) { throw '[workspace.package] not found in Cargo.toml' }
$current = [regex]::Match($section.Value, '(?m)^version\s*=\s*"([^"]+)"')
if (-not $current.Success) { throw 'no version in [workspace.package]' }
if ($current.Groups[1].Value -eq $Version) { throw "Cargo.toml is already at $Version" }
$newSection = [regex]::Replace($section.Value, '(?m)^(version\s*=\s*)"[^"]+"', "`${1}`"$Version`"", 1)
$newToml = $toml.Substring(0, $section.Index) + $newSection + $toml.Substring($section.Index + $section.Length)
Write-Host "Cargo.toml     version $($current.Groups[1].Value) -> $Version"

# 3 (checked first so a dry run and a real run refuse alike). CHANGELOG heading.
$log = [System.IO.File]::ReadAllText($changelog)
$today = Get-Date -Format 'yyyy-MM-dd'
$heading = '(?m)^## \[' + [regex]::Escape($Version) + '\] - (unreleased|\d{4}-\d{2}-\d{2})\s*$'
if (-not [regex]::IsMatch($log, $heading)) { throw "CHANGELOG.md has no '## [$Version] - unreleased' section" }
$newLog = [regex]::Replace($log, $heading, "## [$Version] - $today", 1)
Write-Host "CHANGELOG.md   ## [$Version] - $today"

# 2. Cargo.lock: how many workspace members would move.
$members = ([regex]::Matches((Get-Content -Raw (Join-Path $root 'Cargo.lock')), '(?ms)name = "(disk-atlas[^"]*)"\r?\nversion = "' + [regex]::Escape($current.Groups[1].Value) + '"')).Count
Write-Host "Cargo.lock     $members workspace packages move to $Version"

if ($DryRun) { Write-Host 'dry run: nothing written.'; exit 0 }

[System.IO.File]::WriteAllText($cargoToml, $newToml, $utf8)
[System.IO.File]::WriteAllText($changelog, $newLog, $utf8)
cargo update --workspace --offline
if ($LASTEXITCODE -ne 0) { throw 'cargo update --workspace failed; Cargo.toml and CHANGELOG.md are already changed (git diff shows them)' }
Write-Host "done. Review with git diff, then commit and tag v$Version yourself."
