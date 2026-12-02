# Y3 wrapper: run once in the ordo pane y3-manager. tools\y3\start-all.ps1 [-Units N3,A4] [-Fresh | -Resume] [-NoAdmin]   (see tools/lanes/start-all.ps1)
#   -Resume: continue where the lanes left off (after a usage limit, a crash, an ordo reset).
param([string[]]$Units = @(), [switch]$Fresh, [switch]$Resume, [switch]$NoAdmin)
& (Join-Path $PSScriptRoot '..\lanes\start-all.ps1') -Plan (Join-Path $PSScriptRoot 'plan.psd1') -Units $Units -Fresh:$Fresh -Resume:$Resume -NoAdmin:$NoAdmin
