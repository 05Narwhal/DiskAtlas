# Y4 wrapper: run once in the ordo pane y4-manager. tools\y4\start-all.ps1 [-Units E3,C2] [-Fresh | -Resume] [-NoAdmin]   (see tools/lanes/start-all.ps1)
#   -Resume: continue where the lanes left off (after a usage limit, a crash, an ordo reset).
param([string[]]$Units = @(), [switch]$Fresh, [switch]$Resume, [switch]$NoAdmin)
& (Join-Path $PSScriptRoot '..\lanes\start-all.ps1') -Plan (Join-Path $PSScriptRoot 'plan.psd1') -Units $Units -Fresh:$Fresh -Resume:$Resume -NoAdmin:$NoAdmin
