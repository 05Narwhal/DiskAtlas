# A lane asks Julian something, or asks him to look at or run something, without stopping the plan.
#   & "$env:DISK_ATLAS_LANES\ask.ps1" -Kind question -Text "Keep AFP streams on copies to NTFS?" -Options "Keep|Drop"
#   & "$env:DISK_ATLAS_LANES\ask.ps1" -Kind review   -Text "Look at shots\perm-tab-dark.png: is the tab readable?"
#   & "$env:DISK_ATLAS_LANES\ask.ps1" -Kind run      -Text "Plug the SD card reader in and say when" -Blocking   (by hand only: never elevated work)
#   & "$env:DISK_ATLAS_LANES\ask.ps1" -Kind admin    -Text "chkdsk queue: 3 images from lane N" -Script tools/y3/check-ntfs.ps1
# question and decide need -Recommend (what you would answer) and -Because: Julian sees it marked (Recommended) and
# answers once. Kinds: question (a choice or a fact), decide (a design point the advisor could not settle), review (look at
# something), run (Julian does something by hand), admin (an elevated script or command: the manager queues it for the
# admin runner, which runs allowlisted scripts at once and anything else after Julian's "Run"; the result arrives
# as a message). -Options: up to 4 short choices. -Recommend: the option you recommend (with -Options it is
# required; settle it with the advisor first, so Julian answers once) and -Because: why, in a few words.
# -Blocking: you cannot go on without the answer. The script sets the status "ASK <id> ..." (ordo status, or status.ps1 on Astera); end your turn
# then. Without -Blocking, go on with other work. Either way the answer arrives later as a message
# "[Julian via manager, re <id>] ...". After a blocking answer, set `ordo status "WORKING <unit>"` again.
param(
    [Parameter(Mandatory)][ValidateSet('question', 'decide', 'review', 'run', 'admin')][string]$Kind,
    [Parameter(Mandatory)][string]$Text,
    [string[]]$Options = @(),
    [string]$Recommend = '', [string]$Because = '',
    # What kind of decision it is, so the manager knows who settles it while Julian is away: technical (how to do it, ordering, merging,
    # tooling, effort: the manager settles it with the advisor), or creative (look, wording, UX, naming), scope (add or drop a feature,
    # unit or spec'd behaviour), bug (cause unclear, or data at risk), irreversible (publish, push, delete data, real disks, money):
    # those four are always Julian's. Untagged: the manager judges.
    [ValidateSet('', 'technical', 'creative', 'scope', 'bug', 'irreversible')][string]$Category = '',
    # -Kind admin: the script (repo-relative, under tools\) and its arguments, or a free command (always Julian's call).
    [string]$Script = '', [string[]]$ScriptArgs = @(), [string]$Command = '',
    [switch]$Blocking,
    [string]$Plan = $env:DISK_ATLAS_PLAN,
    # The manager files a lane's question for it (a lane that messaged the manager directly): -Pane y3-d -Unit D4.
    [string]$Pane = '', [string]$Unit = '',
    # Explicit lane (Astera sessions, or a worktree the folder rule does not know): -Lane N. Wins over the folder.
    [string]$Lane = ''
)
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'lanes.psm1') -Force
$p = Import-Plan $Plan
$lane = if ($Lane) { $Lane.ToUpper() } else { $env:DISK_ATLAS_LANE }; $unit = if ($Unit) { $Unit } else { $env:DISK_ATLAS_UNIT }
if (Test-Astera) {                                          # an Astera session has no lane environment: its folder says which lane it is
    $ctx = Get-LaneContext $p
    if (-not $lane) { $lane = $ctx.Lane }
    if (-not $unit) { $unit = $ctx.Unit }
}
# PowerShell names ignore case: a local $pane would overwrite -Pane (it did until Y4, which made every lane's ask look
# filed by the manager: -Blocking and the -Recommend checks were silently off). So: $byManager, and $evPane.
$byManager = [bool]$Pane
$evPane = if ($byManager) { $Pane } elseif ($lane -eq 'Z' -and $p.Final) { Get-PaneName $p $p.Final.Pane }   # the final unit runs in a lane's pane, there is no <plan>-z
          elseif ($lane -and $lane -ne 'MGR') { Get-PaneName $p $lane }
          elseif (Test-Wmux) { if ($env:DISK_ATLAS_PANE) { $env:DISK_ATLAS_PANE } elseif ($lane -eq 'MGR') { Get-PaneName $p 'MGR' } else { '' } }   # the wmux manager has no ORDO_PANE: launch.ps1 sets DISK_ATLAS_PANE
          else { $env:ORDO_PANE }
if (-not $evPane -and ((Test-Astera) -or (Test-Wmux))) { throw 'Could not tell which lane this session is (run it from your lane worktree, or set DISK_ATLAS_PANE).' }
if ($byManager) { $Blocking = $false }                     # the status belongs to the lane's pane, not the manager's
$Options = @($Options | ForEach-Object { $_ -split '\|' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })   # "A|B" works through pwsh -File too
if ($Options.Count -gt 4) { throw 'At most 4 options (Julian can always answer in his own words).' }
# The manager filing a lane's direct message (-Pane) has no recommendation to give: Julian sees "(no recommendation)".
if (@('question', 'decide') -contains $Kind -and -not $Recommend -and -not $byManager) { throw 'A question or decide needs -Recommend "<your answer or one of the options>" and -Because "<why>" (settle it with the advisor first), so Julian answers once.' }
if ($Options.Count -and -not $Recommend -and -not $byManager) { throw 'With -Options, give -Recommend "<one of them>" and -Because "<why>" (ask the advisor first if unsure), so Julian answers once.' }
if ($Recommend -and $Options.Count -and $Options -notcontains $Recommend) { throw "-Recommend '$Recommend' is not one of the options: $($Options -join ' | ')" }
# Y3 lost hours to elevated work sent as 'run' ("please run ... elevated"): Julian had to type it. Anything elevated is
# an admin job, which the admin runner does without him (scripts under tools\<plan>\ or the plan's Admin.Roots).
$elevated = '(?i)\belevat|\bas admin|administrator|\bUAC\b|chkdsk|check-[a-z]+\.ps1|\.ps1\b|Mount-(VHD|DiskImage)|Dismount-|manage-bde|diskpart|fsutil|Initialize-Disk|New-Partition|Format-Volume|bcdedit|icacls .* /setowner|Enable-BitLocker'
$runIt = '(?i)\brun\b.{0,120}\b(elevat|as admin|administrator|UAC)'   # a question or review that is really "run this elevated"
if (-not $byManager -and (($Kind -eq 'run' -and $Text -match $elevated) -or (@('question', 'review') -contains $Kind -and $Text -match $runIt))) {
    throw "This looks like elevated work ('$($Matches[0])'). Do not ask Julian to run it: ask.ps1 -Kind admin -Text ""<why>"" -Script <tools/<plan>/x.ps1 or X:\disk-atlas-testing\<plan>-*\x.ps1> [-ScriptArgs ...]. The admin runner runs it and the result comes back to you. Only a free -Command needs Julian's Run, and only if no script can do it."
}
if ($Kind -eq 'admin' -and -not $Script -and -not $Command) { throw '-Kind admin needs -Script <tools/...ps1> [-ScriptArgs ...] or -Command "<command>".' }
$extra = @{ unit = $unit; options = $Options; blocking = [bool]$Blocking; recommend = $Recommend; because = $Because }
if ($Category) { $extra.category = $Category }
if ($Kind -eq 'admin') { $extra.script = $Script; $extra.args = @($ScriptArgs | Where-Object { $_ }); $extra.command = $Command }
$id = Add-Event $p $Kind $evPane $Text $extra
if ($Blocking) {
    $short = if ($Text.Length -gt 60) { $Text.Substring(0, 60) + '…' } else { $Text }
    Set-LaneStatus $p $evPane "ASK $id $short"
    $setw = if (Test-FileStatus) { "status.ps1 `"WORKING $unit`"" } else { "ordo status `"WORKING $unit`"" }
    "Asked as $id (blocking). End your turn now; the answer arrives as a message '[Julian via manager, re $id] ...'. Then set $setw again."
} elseif ($Kind -eq 'admin') {
    "Asked as $id. The manager queues it for the elevated admin runner (Julian's 'Run' first unless the plan allowlists the script). The result arrives as a message '[manager] admin job ... for $id ...'; go on with other work meanwhile."
} else {
    "Asked as $id (not blocking). Go on with other work; the answer arrives as a message '[Julian via manager, re $id] ...' and may come after this turn."
}
