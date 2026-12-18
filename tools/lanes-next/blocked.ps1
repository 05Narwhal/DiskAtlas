# The manager shows a question to Julian in the wmux sidebar: the manager's pane reads "Needs you" and each option is a button he can
# click without switching to the pane. (wmux transport only; the manager's first prompt names this script.)
#   pwsh -NoProfile -File tools\lanes\blocked.ps1 -Plan <plan> -Text "Keep AFP streams on copies to NTFS?" -Options "Keep|Drop" [-Recommend Keep] [-Event e1217...] [-Keys]
#   pwsh -NoProfile -File tools\lanes\blocked.ps1 -Plan <plan> -Clear         (after his answer: the pane is no longer blocked)
#   pwsh -NoProfile -File tools\lanes\blocked.ps1 -Plan <plan> -Show          (what the sidebar shows now: state, reason, buttons)
# USE -Keys with Claude Code: the button then sends the key "1", "2", ... (list the options in the order of your AskUserQuestion dialog).
# Without -Keys a button types "[Julian via wmux, re <event>] <option>" plus a CR; in a real Claude Code session that is only PASTED into the
# input box (checked 2026-12-17): it is not submitted, and Julian has to press Enter. A script warns when -Keys is left out.
# (Not yet verified against a real AskUserQuestion dialog: that a number key picks the option.)
# One question at a time: a second call REPLACES the first (wmux keeps one). Clicking does not clear the blocked state: run -Clear.
param(
    [Parameter(Mandatory)][string]$Plan,
    [string]$Text = '', [string[]]$Options = @(), [string]$Recommend = '', [string]$Event = '',
    [switch]$Keys, [switch]$Clear, [switch]$Show
)
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan
if (-not (Test-Wmux)) { throw "blocked.ps1 is for the wmux transport (this plan's is '$($p.Transport)')." }
$mgr = Get-PaneName $p 'MGR'
if ($Show) {
    $s = Get-WmuxAgentState $mgr
    if (-not $s) { 'FAILED: no state for the manager pane (is the manager open? is wmux running?).'; exit 1 }
    "state: $($s.state)$(if ($s.blockedReason) { "; reason: $($s.blockedReason)" })"
    foreach ($c in @($s.choices)) { "  $($c.id)  $($c.label)  ->  $(if ($c.key) { "key $($c.key)" } else { "text $($c.text -replace "`r", '<Enter>')" })" }
    return
}
if ($Clear) {
    if (Clear-WmuxBlocked $p) { 'cleared: the manager pane no longer asks for Julian.' } else { 'FAILED: wmux did not accept it.'; exit 1 }
    return
}
if (-not $Text.Trim()) { throw 'Give -Text (the question), or -Clear, or -Show.' }
$Options = @($Options | ForEach-Object { $_ -split '\|' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })     # "A|B" works through pwsh -File too
if ($Options.Count -gt 6) { throw 'At most 6 options (Julian can always answer in his own words in the pane).' }
if ($Recommend -and $Options.Count -and $Options -notcontains $Recommend) { throw "-Recommend '$Recommend' is not one of the options: $($Options -join ' | ')" }
if (-not $Keys) { Write-Warning 'No -Keys: in a Claude Code session the buttons only paste their text into the input box (no submit); Julian must press Enter. Use -Keys for AskUserQuestion dialogs.' }
$choices = @(New-WmuxChoices $Options $Recommend $Event -Keys:$Keys)
if (Set-WmuxBlocked $p $Text $choices) {
    "sidebar: the manager pane now asks Julian, $($choices.Count) button(s)$(if ($Keys) { ' (keys 1..' + $choices.Count + ')' }). Run: blocked.ps1 -Plan $($p.PlanFile) -Clear after his answer."
} else { 'FAILED: wmux did not accept it (is the manager pane open? panes.json names its surface).'; exit 1 }
