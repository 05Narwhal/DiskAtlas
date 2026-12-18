# Makes every Claude Code profile in profiles.json share the source profile's setup (~/.claude): skills, agents, plugins,
# project memory and transcripts (junctions), the global CLAUDE.md (an import) and settings.json (merged: the source's
# keys win, except the profile's 'own' keys; then the profile's overlay and removals). Credentials, .claude.json and
# each profile's session state stay separate. Replaces tools/astera/sync-accounts.ps1 (WMUX-PLAN.md, step 1).
#
# Safe to re-run: after installing a plugin or a skill in ~/.claude, after changing ~/.claude/settings.json, or after
# editing profiles.json. Nothing is deleted. A file that is rewritten is first copied to <name>.bak-<date>, and a real
# folder where a junction should be is reported and left alone, never merged.
#
#   pwsh -File tools\lanes-next\sync-profiles.ps1           # every profile
#   pwsh -File tools\lanes-next\sync-profiles.ps1 -WhatIf   # show what would change
[CmdletBinding(SupportsShouldProcess)]
param([string]$Config = (Join-Path $PSScriptRoot 'profiles.json'))

$ErrorActionPreference = 'Stop'
$cfg = Get-Content $Config -Raw | ConvertFrom-Json -AsHashtable
function Expand-Home([string]$p) { if ($p -like '~*') { Join-Path $HOME $p.Substring(1).TrimStart('/', '\') } else { $p } }
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$src = Expand-Home $cfg.profiles[$cfg.source].dir
$usageScript = (Join-Path $src 'scripts\lane-usage.mjs') -replace '\\', '/'

function Merge-Deep($into, $from) {
    foreach ($k in @($from.Keys)) {
        if ($from[$k] -is [System.Collections.IDictionary] -and $into[$k] -is [System.Collections.IDictionary]) { Merge-Deep $into[$k] $from[$k] }
        else { $into[$k] = $from[$k] }
    }
}
function Save-Json([string]$path, $obj, [string]$what) {
    $json = $obj | ConvertTo-Json -Depth 64
    if ((Test-Path $path) -and (Get-Content $path -Raw).Trim() -eq $json.Trim()) { Write-Host "  $what up to date"; return }
    if ($PSCmdlet.ShouldProcess($path, $what)) {
        if (Test-Path $path) { Copy-Item $path "$path.bak-$stamp" }
        Set-Content -Path $path -Value $json -Encoding utf8
        Write-Host "  $what written"
    }
}

# The source's status line goes through lane-usage.mjs, which records each profile's rate limits and then runs the
# original command. Every profile gets this through the settings merge below.
$mainPath = Join-Path $src 'settings.json'
$main = Get-Content $mainPath -Raw | ConvertFrom-Json -AsHashtable
Write-Host "== $($cfg.source)  ($src)"
if ($main.statusLine -and $main.statusLine.command -notlike '*lane-usage.mjs*') {
    $main.statusLine.command = "node `"$usageScript`" $($main.statusLine.command)"
    Save-Json $mainPath $main 'statusLine wrapped with lane-usage.mjs'
} elseif (-not $main.statusLine) {
    $main.statusLine = [ordered]@{ type = 'command'; command = "node `"$usageScript`"" }
    Save-Json $mainPath $main 'statusLine set to lane-usage.mjs'
} else { Write-Host '  statusLine already records usage' }

foreach ($name in $cfg.profiles.Keys) {
    if ($name -eq $cfg.source) { continue }
    $p = $cfg.profiles[$name]
    $dir = Expand-Home $p.dir
    Write-Host "== $name  ($dir)"
    if (-not (Test-Path $dir) -and $PSCmdlet.ShouldProcess($dir, 'create profile folder')) { New-Item -ItemType Directory $dir | Out-Null }

    foreach ($s in $cfg.shared) {
        $from = Join-Path $src $s
        if (-not (Test-Path -LiteralPath $from)) { continue }
        $to = Join-Path $dir $s
        $item = Get-Item -LiteralPath $to -Force -ErrorAction SilentlyContinue
        if ($item -and $item.LinkType -and ($item.Target | Select-Object -First 1) -eq $from) { Write-Host "  $s already linked"; continue }
        if ($item -and -not $item.LinkType) { Write-Warning "  $s is a real folder in ${dir}: left alone (merge it by hand, then re-run)"; continue }
        if ($PSCmdlet.ShouldProcess($to, "junction to $from")) {
            if ($item) { $item.Delete() }   # a link elsewhere: only the link goes, never its target
            New-Item -ItemType Junction -Path $to -Target $from | Out-Null
            Write-Host "  $s -> $from"
        }
    }

    # Global instructions: identical content (a hardlink, as account 2 has) is left alone; otherwise an import.
    $md = Join-Path $dir 'CLAUDE.md'
    $srcMd = Get-Content (Join-Path $src 'CLAUDE.md') -Raw
    $want = "@$((Join-Path $src 'CLAUDE.md') -replace '\\', '/')`n"
    $have = if (Test-Path $md) { Get-Content $md -Raw } else { $null }
    if ($have -ne $srcMd -and $have -ne $want) {
        if ($PSCmdlet.ShouldProcess($md, 'import the source CLAUDE.md')) {
            if ($have) { Copy-Item $md "$md.bak-$stamp" }
            Set-Content -Path $md -Value $want -NoNewline -Encoding utf8
            Write-Host '  CLAUDE.md imports the source CLAUDE.md'
        }
    } else { Write-Host '  CLAUDE.md up to date' }

    # Settings: the source's keys win, except this profile's own keys; then its overlay and removals.
    $sp = Join-Path $dir 'settings.json'
    $acc = if (Test-Path $sp) { Get-Content $sp -Raw | ConvertFrom-Json -AsHashtable } else { [ordered]@{} }
    $merged = Get-Content $mainPath -Raw | ConvertFrom-Json -AsHashtable
    $merged.statusLine = $main.statusLine          # the wrapped one, also under -WhatIf
    foreach ($k in $cfg.own) { if ($acc.Contains($k)) { $merged[$k] = $acc[$k] } }
    if ($p.overlay) { Merge-Deep $merged $p.overlay }
    foreach ($k in @($p.remove)) { if ($k -and $merged.Contains($k)) { $merged.Remove($k) } }
    Save-Json $sp $merged 'settings.json'

    # A new profile needs no login screen when its model comes from a local server.
    $cj = Join-Path $dir '.claude.json'
    if (-not (Test-Path $cj) -and $PSCmdlet.ShouldProcess($cj, 'create')) {
        Set-Content -Path $cj -Value '{ "hasCompletedOnboarding": true }' -Encoding utf8
        Write-Host '  .claude.json created'
    }
}
Write-Host 'Done. New sessions pick up the change; running sessions keep the settings they started with.'
