# Y6 EJ3, the elevated half of the live eject run: a small NTFS test VHD to eject, and afterwards its removal.
#   attach: makes X:\disk-atlas-testing\y5-y\ej3\ej3.vhdx, attaches and formats it, then runs the index service in
#           console mode for a moment ("service started after the drive was attached") and keeps what it logged.
#   detach: dismounts and deletes that VHD.
# Only the test VHD is ever touched: every disk number goes through Assert-TestDisk. Never waits for input.
param([Parameter(Mandatory)][ValidateSet('attach', 'detach')][string]$Action)
$ErrorActionPreference = 'Stop'
. 'X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas\tools\y5\vhd-only.ps1'
$dir = 'X:\disk-atlas-testing\y5-y\ej3'
$vhd = Join-Path $dir 'ej3.vhdx'
$out = Join-Path $dir "$Action.log"

function Write-Line([string]$text) {
    Add-Content -LiteralPath $out -Value ('{0} {1}' -f (Get-Date -Format 'HH:mm:ss'), $text)
    Write-Host $text
}
Set-Content -LiteralPath $out -Value "EJ3 vhd $Action $(Get-Date -Format s)"

if ($Action -eq 'detach') {
    if (Test-Path -LiteralPath $vhd) {
        if ((Get-DiskImage -ImagePath $vhd).Attached) {
            $null = Dismount-DiskImage -ImagePath $vhd -Confirm:$false
            Write-Line 'dismounted'
        }
        Remove-Item -LiteralPath $vhd -Force
    }
    Write-Line "ok: test VHD gone ($(-not (Test-Path -LiteralPath $vhd)))"
    return
}

if (Test-Path -LiteralPath $vhd) {
    if ((Get-DiskImage -ImagePath $vhd).Attached) { $null = Dismount-DiskImage -ImagePath $vhd -Confirm:$false }
    Remove-Item -LiteralPath $vhd -Force
}
$script = Join-Path $dir 'create.txt'
Set-Content -LiteralPath $script -Encoding ascii -Value "create vdisk file=`"$vhd`" maximum=256 type=expandable", 'attach vdisk'
$text = diskpart /s $script
if ($LASTEXITCODE -ne 0) { throw "diskpart failed: $($text -join ' / ')" }
Start-Sleep -Seconds 3
$disk = Get-DiskImage -ImagePath $vhd | Get-Disk
$number = [int]$disk.Number
$null = Assert-TestDisk $number
Initialize-Disk -Number $number -PartitionStyle MBR -Confirm:$false
$part = New-Partition -DiskNumber $number -UseMaximumSize -AssignDriveLetter
$letter = [string]$part.DriveLetter
$null = Format-Volume -Partition $part -FileSystem NTFS -NewFileSystemLabel 'EJ3TEST' -Confirm:$false
$root = "${letter}:\"
$null = New-Item -ItemType Directory -Path (Join-Path $root 'inner')
Set-Content -LiteralPath (Join-Path $root 'inner\note.txt') -Value 'EJ3 test file'
Set-Content -LiteralPath (Join-Path $root 'top.txt') -Value 'EJ3 test file'
Write-Line "disk=$number letter=$letter"

# What Plug and Play would be asked about, read only.
$pnp = Get-PnpDevice -Class DiskDrive | Where-Object { $_.FriendlyName -eq $disk.FriendlyName }
foreach ($device in $pnp) {
    $parent = (Get-PnpDeviceProperty -InstanceId $device.InstanceId -KeyName 'DEVPKEY_Device_Parent').Data
    Write-Line "disk node $($device.InstanceId) parent $parent"
}

$exe = Join-Path $dir 'disk-atlas-index.exe'
if (Test-Path -LiteralPath $exe) {
    $log = Join-Path $dir 'service-console.log'
    $service = Start-Process -FilePath $exe -ArgumentList 'console' -PassThru -RedirectStandardError $log `
        -RedirectStandardOutput (Join-Path $dir 'service-console.out') -WindowStyle Hidden
    Start-Sleep -Seconds 20
    Stop-Process -Id $service.Id -Force -Confirm:$false
    foreach ($line in (Get-Content -LiteralPath $log)) { Write-Line "service: $line" }
}
Write-Line 'ok: attached'
