# Y4 wrapper: tools\y4\launch-lane.ps1 -Lane E -Unit E3 [-Resume]   (see tools/lanes/launch.ps1)
param([Parameter(Mandatory)][string]$Lane, [string]$Unit = '', [switch]$Resume)
& (Join-Path $PSScriptRoot '..\lanes\launch.ps1') -Plan (Join-Path $PSScriptRoot 'plan.psd1') -Lane $Lane -Unit $Unit -Resume:$Resume
exit $LASTEXITCODE
