# Adds the first Y6 lanes to the running Y5 plan (Julian, 2026-12-24). See "Running inside Y5's run" in .claude/docs/y6-lanes.md.
# Prints the commands; -Go sends them. Run once, by the Y5 manager, after Julian's yes. ctl.ps1 refuses a lane or unit that exists.
param([switch]$Go)
$repo = Split-Path (Split-Path $PSScriptRoot)
$ctl = Join-Path $repo 'tools\lanes-next\ctl.ps1'
$plan = Join-Path $repo 'tools\y5\plan.psd1'

function Get-Note([string]$file, [string]$from, [string]$to) {
    "This is Y6 work. Read the section 'Running inside Y5''s run' in .claude/docs/y6-lanes.md, then .claude/docs/y6/$file. Your unit $from<n> is row $to<n> there (same number). Do that row only; a row marked A gets the advisor call on its approach. Follow the Rules of y5-lanes.md for status, progress entry, Open block and hand-off."
}
$cmds = @(
    # The freeze and disk writes come first.
    @{ Do = 'add-lane'; Lane = 'P'; Units = 'IX1,IX2,IX3,IX4,IX5,IX6'; Branch = 'y6-i-index'; Effort = 'high'; Profile = 'main'; Note = (Get-Note 'lane-i.md' 'IX' 'I') }
    @{ Do = 'add-lane'; Lane = 'O'; Units = 'BG1,BG2,BG4,BG6,BG5,BG3'; Branch = 'y6-b-bugs'; Effort = 'medium'; Profile = 'alt'; Note = (Get-Note 'lane-b.md' 'BG' 'B') }
    @{ Do = 'add-lane'; Lane = 'K'; Units = 'K1,K10'; Branch = 'y6-k-proof'; Effort = 'high'; Profile = 'main'; Note = (Get-Note 'lane-k.md' 'K' 'K') }
    @{ Do = 'add-lane'; Lane = 'Y'; Units = 'EJ1'; Branch = 'y6-e-eject'; Effort = 'high'; Profile = 'alt'; Note = (Get-Note 'lane-e.md' 'EJ' 'E') }
    # N takes L6 as N7 and prepares the release in between; L keeps L11 and L13.
    @{ Do = 'add-unit'; Lane = 'N'; Unit = 'RL1'; After = 'N6b'; Effort = 'high'; Note = "Release the data-loss fixes: do the paragraph 'RL1' (where it says N6, the index-split fix is in N6b) in the section 'Running inside Y5''s run' of .claude/docs/y6-lanes.md. Nothing is pushed or published before Julian answers (category irreversible)." }
    @{ Do = 'add-unit'; Lane = 'N'; Unit = 'N7'; After = 'RL1'; Effort = 'high'; Note = "Do row L6 of .claude/docs/y5-lanes.md (ext, Btrfs, XFS, F2FS), the same work you did in N6 for your formats. Read the items other hand-offs left for L6 in .claude/docs/y5-progress/lane-l.md and lane-a.md. Lane L may still edit ext and F2FS for L13: rebase first and keep to the trait methods." }
    @{ Do = 'remove-unit'; Unit = 'L6' }
)
foreach ($c in $cmds) {
    "ctl.ps1 " + (($c.GetEnumerator() | Sort-Object { $_.Key -ne 'Do' }, Key | ForEach-Object { "-$($_.Key) '$($_.Value)'" }) -join ' ')
    if ($Go) { & $ctl -Plan $plan @c }
}
if (-not $Go) { "`nPrinted only. Add -Go to send." }
