# Disk Atlas Y4 F5 (writers section 9): attaches the F5 test VHD to WSL as a bare disk (`wsl --mount --bare`, which needs
# an elevated shell: the admin runner), runs tools/y4/f5-vhd.sh drive on it in WSL as root, and always detaches it.
# The VHD must lie under X:\disk-atlas-testing\y4-f\ and the WSL side refuses any disk without the test GPT disk GUID.
# The admin runner resolves tools/ from its own checkout, so lane F runs the copy under X:\disk-atlas-testing\y4-f\.
param(
    [string]$Vhd = 'X:\disk-atlas-testing\y4-f\f5\f5-vhd.vhd',
    [string]$Bin = '/home/julian/y4f5-target/debug/disk_atlas_lib-f5',
    [string]$Logs = '/mnt/x/disk-atlas-testing/y4-f/f5/vhd',
    [string]$Script = '/mnt/x/Documents/Coding/Projects/Desktop-Apps/Cargo/disk-atlas/.worktrees/y4-f/tools/y4/f5-vhd.sh'
)
$ErrorActionPreference = 'Stop'
$full = [IO.Path]::GetFullPath($Vhd)
if (-not $full.StartsWith('X:\disk-atlas-testing\y4-f\', [StringComparison]::OrdinalIgnoreCase)) { throw "not a lane F test VHD: $full" }
if (-not (Test-Path $full)) { throw "no such VHD: $full" }
$log = [IO.Path]::ChangeExtension($full, '.wsl-mount.log')
"=== $(Get-Date -Format s) wsl --mount --bare $full" | Set-Content $log
& wsl.exe --mount --vhd $full --bare 2>&1 | Out-String | Add-Content $log
if ($LASTEXITCODE -ne 0) { "attach failed: exit $LASTEXITCODE" | Add-Content $log; exit 1 }
$rc = 1
try {
    Start-Sleep 2
    & wsl.exe -d kali-linux -u root --exec bash $Script drive $Bin $Logs 2>&1 | Out-String | Add-Content $log
    $rc = $LASTEXITCODE
}
finally {
    & wsl.exe --unmount $full 2>&1 | Out-String | Add-Content $log
    "=== detached; drive exit $rc" | Add-Content $log
}
exit $rc
