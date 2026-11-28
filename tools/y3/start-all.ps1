# Y3 wrapper: run once in the ordo pane y3-manager. tools\y3\start-all.ps1 [-Units N3,A4] [-Fresh]   (see tools/lanes/start-all.ps1)
param([string[]]$Units = @(), [switch]$Fresh)
& (Join-Path $PSScriptRoot '..\lanes\start-all.ps1') -Plan (Join-Path $PSScriptRoot 'plan.psd1') -Units $Units -Fresh:$Fresh
