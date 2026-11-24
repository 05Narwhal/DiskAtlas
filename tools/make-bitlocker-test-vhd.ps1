# Makes small BitLocker test disks for Disk Atlas (lane F, unit F5).
#
# Run from an ELEVATED PowerShell (Run as administrator), on Windows 10/11 Pro or better:
#   powershell -ExecutionPolicy Bypass -File tools\make-bitlocker-test-vhd.ps1 -OutDir D:\da_bitlocker
#
# It creates two fixed VHDs of 128 MB, each with an NTFS volume holding hello.txt, encrypted with
# BitLocker and then locked and detached. Nothing touches a real disk: it only attaches the VHDs
# it creates in OutDir. Password for both: atlas-test. The recovery passwords are written to
# recovery-xts.txt and recovery-cbc.txt beside the images.
#   bl-xts.vhd  XtsAes128 (the Windows 10/11 default)
#   bl-cbc.vhd  Aes128    (AES-CBC, with the older diffuser-less layout of Windows 8 and later)
param([string]$OutDir = (Join-Path $env:TEMP 'da_bitlocker'))

$ErrorActionPreference = "Stop"
$id = [Security.Principal.WindowsIdentity]::GetCurrent()
if (-not (New-Object Security.Principal.WindowsPrincipal $id).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw "Run this in an elevated PowerShell."
}
New-Item -ItemType Directory -Force $OutDir | Out-Null
$password = ConvertTo-SecureString "atlas-test" -AsPlainText -Force

function Make-Image([string]$name, [string]$method, [string]$recoveryFile) {
    $vhd = Join-Path $OutDir "$name.vhd"
    if (Test-Path $vhd) { Remove-Item $vhd -Force }
    $script = @"
create vdisk file="$vhd" maximum=128 type=fixed
select vdisk file="$vhd"
attach vdisk
create partition primary
format fs=ntfs quick label="ATLASBL"
assign
"@
    $tmp = New-TemporaryFile
    Set-Content $tmp $script
    diskpart /s $tmp | Out-Null
    Remove-Item $tmp
    $volume = Get-Volume | Where-Object FileSystemLabel -eq "ATLASBL" | Select-Object -First 1
    $letter = "$($volume.DriveLetter):"
    Set-Content (Join-Path "$letter\" "hello.txt") "hello from $name"
    Enable-BitLocker -MountPoint $letter -EncryptionMethod $method -PasswordProtector -Password $password -SkipHardwareTest | Out-Null
    $recovery = Add-BitLockerKeyProtector -MountPoint $letter -RecoveryPasswordProtector
    ($recovery.KeyProtector | Where-Object KeyProtectorType -eq "RecoveryPassword").RecoveryPassword |
        Set-Content (Join-Path $OutDir $recoveryFile)
    # Encryption of the used space finishes in seconds on 128 MB.
    while ((Get-BitLockerVolume -MountPoint $letter).VolumeStatus -ne "FullyEncrypted" -and
           (Get-BitLockerVolume -MountPoint $letter).VolumeStatus -ne "FullyEncryptedWipeInProgress") { Start-Sleep 1 }
    Start-Sleep 2
    Lock-BitLocker -MountPoint $letter -ForceDismount | Out-Null
    $detach = @"
select vdisk file="$vhd"
detach vdisk
"@
    $tmp = New-TemporaryFile
    Set-Content $tmp $detach
    diskpart /s $tmp | Out-Null
    Remove-Item $tmp
    Write-Host "made $vhd ($method)"
}

Make-Image "bl-xts" "XtsAes128" "recovery-xts.txt"
Make-Image "bl-cbc" "Aes128" "recovery-cbc.txt"
Write-Host "Done. The test disks are in $OutDir"
