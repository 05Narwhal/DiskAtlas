# Makes every Astera Claude account use the same setup as ~/.claude: skills, agents, plugins (ecc, superpowers ...),
# the global CLAUDE.md and RTK.md, the project memory and transcripts, and the settings (plugins, hooks, status line,
# auto-mode rules). Credentials, .claude.json and each account's own state stay separate.
#
# Safe to re-run (after installing a plugin or a skill in ~/.claude, or after adding an account in Astera).
# Nothing is deleted: a folder replaced by a link is renamed to <name>.astera-bak-<date> first.
#
#   pwsh -File tools\astera\sync-accounts.ps1            # every account in %APPDATA%\Astera\accounts.json
#   pwsh -File tools\astera\sync-accounts.ps1 -WhatIf    # show what would change
[CmdletBinding(SupportsShouldProcess)]
param([string]$Source = (Join-Path $HOME '.claude'))

$ErrorActionPreference = 'Stop'
$accounts = (Get-Content (Join-Path $env:APPDATA 'Astera\accounts.json') -Raw | ConvertFrom-Json).accounts |
    Where-Object { $_.provider -eq 'claude' -and $_.configDir -and ((Resolve-Path $_.configDir).Path -ne (Resolve-Path $Source).Path) }
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$shared = @('skills', 'agents', 'plugins', 'projects', 'commands', 'session-data')   # folders that become links to $Source

function Merge-Folder([string]$from, [string]$to) {
    # Moves what only the account has into the shared folder (transcripts, a skill Astera installed there), never overwriting.
    Get-ChildItem -LiteralPath $from -Force | ForEach-Object {
        $dest = Join-Path $to $_.Name
        if (-not (Test-Path -LiteralPath $dest)) { Move-Item -LiteralPath $_.FullName -Destination $dest }
        elseif ($_.PSIsContainer -and (Get-Item -LiteralPath $dest).PSIsContainer) { Merge-Folder $_.FullName $dest }
    }
}

foreach ($a in $accounts) {
    $dir = $a.configDir
    Write-Host "== $($a.label)  ($dir)"
    foreach ($name in $shared) {
        $src = Join-Path $Source $name
        if (-not (Test-Path -LiteralPath $src)) { continue }
        $dst = Join-Path $dir $name
        $item = Get-Item -LiteralPath $dst -Force -ErrorAction SilentlyContinue
        if ($item -and $item.LinkType -eq 'Junction' -and $item.Target -eq $src) { Write-Host "  $name already linked"; continue }
        if ($PSCmdlet.ShouldProcess($dst, "link to $src")) {
            if ($item) {
                if ($item.LinkType) { Remove-Item -LiteralPath $dst -Force }   # a link elsewhere: only the link goes
                else { Merge-Folder $dst $src; Rename-Item -LiteralPath $dst -NewName "$name.astera-bak-$stamp" }
            }
            New-Item -ItemType Junction -Path $dst -Target $src | Out-Null
            Write-Host "  $name -> $src"
        }
    }

    # Global instructions: an import, so an edit of ~/.claude/CLAUDE.md (and the RTK.md it imports) reaches every account.
    $md = Join-Path $dir 'CLAUDE.md'
    $want = "@~/.claude/CLAUDE.md`n"
    if (-not (Test-Path $md) -or (Get-Content $md -Raw) -ne $want) {
        if ((Test-Path $md) -and $PSCmdlet.ShouldProcess($md, 'back up')) { Copy-Item $md "$md.astera-bak-$stamp" }
        if ($PSCmdlet.ShouldProcess($md, 'import ~/.claude/CLAUDE.md')) { Set-Content -Path $md -Value $want -NoNewline -Encoding utf8; Write-Host '  CLAUDE.md imports ~/.claude/CLAUDE.md' }
    }

    # Settings: every key of ~/.claude/settings.json wins; keys only the account has stay.
    $sp = Join-Path $dir 'settings.json'
    $acc = if (Test-Path $sp) { Get-Content $sp -Raw | ConvertFrom-Json -AsHashtable } else { @{} }
    $main = Get-Content (Join-Path $Source 'settings.json') -Raw | ConvertFrom-Json -AsHashtable
    foreach ($k in $main.Keys) { $acc[$k] = $main[$k] }
    # Astera sessions are lane sessions (Julian, 2026-12-14): auto mode, so the soft-deny rules guard them (the profiles
    # use --permission ask, so Astera does not start them in bypass), and ecc's hooks on the minimal profile without
    # GateGuard (it cost a restatement before every destructive call). Julian's own ~/.claude keeps "standard".
    $acc['permissions'] = if ($acc['permissions']) { $acc['permissions'] } else { @{} }
    $acc['permissions']['defaultMode'] = 'auto'
    $acc['env'] = if ($acc['env']) { $acc['env'] } else { @{} }
    $acc['env']['ECC_HOOK_PROFILE'] = 'minimal'
    $acc['env']['ECC_GATEGUARD'] = 'off'
    if ($acc['pluginConfigs'] -and $acc['pluginConfigs']['ecc@ecc']) { $acc['pluginConfigs']['ecc@ecc']['options']['hook_profile'] = 'minimal' }
    $json = $acc | ConvertTo-Json -Depth 32
    if (-not (Test-Path $sp) -or (Get-Content $sp -Raw).Trim() -ne $json.Trim()) {
        if ($PSCmdlet.ShouldProcess($sp, 'merge settings from ~/.claude')) {
            if (Test-Path $sp) { Copy-Item $sp "$sp.astera-bak-$stamp" }
            Set-Content -Path $sp -Value $json -Encoding utf8
            Write-Host '  settings.json merged'
        }
    } else { Write-Host '  settings.json up to date' }
}
Write-Host 'Done. Start a new session in Astera to load the plugins.'
