# Y3 wrapper: tools\y3\launch-lane.ps1 -Lane N -Unit N3 [-Resume]   (see tools/lanes/launch.ps1)
param([Parameter(Mandatory)][string]$Lane, [string]$Unit = '', [switch]$Resume)
& (Join-Path $PSScriptRoot '..\lanes\launch.ps1') -Plan (Join-Path $PSScriptRoot 'plan.psd1') -Lane $Lane -Unit $Unit -Resume:$Resume
exit $LASTEXITCODE
