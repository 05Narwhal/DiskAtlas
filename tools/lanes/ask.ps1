# A lane asks Julian something, or asks him to look at or run something, without stopping the plan.
#   & "$env:DISK_ATLAS_LANES\ask.ps1" -Kind question -Text "Keep AFP streams on copies to NTFS?" -Options "Keep|Drop"
#   & "$env:DISK_ATLAS_LANES\ask.ps1" -Kind review   -Text "Look at shots\perm-tab-dark.png: is the tab readable?"
#   & "$env:DISK_ATLAS_LANES\ask.ps1" -Kind run      -Text "Run tools\y3\check-ntfs.ps1 elevated: 3 images queued" -Blocking
# Kinds: question (a choice or a fact), decide (a design point the advisor could not settle), review (look at
# something), run (Julian runs something by hand, e.g. an elevated script). -Options: up to 4 short choices.
# -Blocking: you cannot go on without the answer. The script sets `ordo status "ASK <id> ..."`; end your turn
# then. Without -Blocking, go on with other work. Either way the answer arrives later as a message
# "[Julian via manager, re <id>] ...". After a blocking answer, set `ordo status "WORKING <unit>"` again.
param(
    [Parameter(Mandatory)][ValidateSet('question', 'decide', 'review', 'run')][string]$Kind,
    [Parameter(Mandatory)][string]$Text,
    [string[]]$Options = @(),
    [switch]$Blocking,
    [string]$Plan = $env:DISK_ATLAS_PLAN,
    # The manager files a lane's question for it (a lane that messaged the manager directly): -Pane y3-d -Unit D4.
    [string]$Pane = '', [string]$Unit = ''
)
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan
$lane = $env:DISK_ATLAS_LANE; $unit = if ($Unit) { $Unit } else { $env:DISK_ATLAS_UNIT }
$pane = if ($Pane) { $Pane } elseif ($lane -and $lane -ne 'M') { Get-PaneName $p $lane } else { $env:ORDO_PANE }
if ($Pane) { $Blocking = $false }                     # the status belongs to the lane's pane, not the manager's
$Options = @($Options | ForEach-Object { $_ -split '\|' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })   # "A|B" works through pwsh -File too
if ($Options.Count -gt 4) { throw 'At most 4 options (Julian can always answer in his own words).' }
$id = Add-Event $p $Kind $pane $Text @{ unit = $unit; options = $Options; blocking = [bool]$Blocking }
if ($Blocking) {
    $short = if ($Text.Length -gt 60) { $Text.Substring(0, 60) + '…' } else { $Text }
    & ordo status "ASK $id $short" | Out-Null
    "Asked as $id (blocking). End your turn now; the answer arrives as a message '[Julian via manager, re $id] ...'. Then set ordo status `"WORKING $unit`"."
} else {
    "Asked as $id (not blocking). Go on with other work; the answer arrives as a message '[Julian via manager, re $id] ...' and may come after this turn."
}
