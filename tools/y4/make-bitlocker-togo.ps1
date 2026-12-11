<#
.SYNOPSIS
  BitLocker To Go reference VHDs for unit F4 (design y4-crypto-images.md section 5): a FAT32 and an exFAT volume that
  Windows encrypts with a password and a recovery password, the measurement of their headers, and Windows' own check of
  them. Elevated, through the admin runner (never by hand):
    & "$env:DISK_ATLAS_LANES\ask.ps1" -Kind admin -Text "make the BitLocker To Go reference VHDs" -Script tools/y4/make-bitlocker-togo.ps1
    ... -ScriptArgs '-Only','togo-fat32','-Force'       one again

.DESCRIPTION
  Writes into X:\disk-atlas-testing\y4-bases\:
    <name>.vhd              fixed VHD, MBR, one partition, formatted by Windows, then encrypted (every sector)
    <name>.expect.json      what check-win.ps1 verifies, with "password" (it unlocks the volume first)
    <name>.status.txt       manage-bde -status and -protectors -get, and Get-BitLockerVolume, after the encryption
    <name>.head.bin         the partition's first 64 KiB after the dismount (the boot sector, the header)
    <name>.recovery.txt     the recovery password (a test volume)
  Never prompts: Enable-BitLocker takes the password as a SecureString, and every wait has a limit. Only VHDs this
  script creates under y4-bases are formatted or encrypted: the disk is the one attached from the image.
#>
[CmdletBinding()]
param([string]$Only = '', [switch]$Force, [switch]$NoCheck)
$ErrorActionPreference = 'Stop'
$Bases = 'X:\disk-atlas-testing\y4-bases'
if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-Error 'Needs elevation: queue it with tools\lanes\ask.ps1 -Kind admin -Script tools/y4/make-bitlocker-togo.ps1.'; exit 2
}
New-Item -ItemType Directory -Force $Bases | Out-Null
$Password = 'ToGo-Test-2026'

$Refs = @(
    @{ Name = 'togo-fat32'; Format = 'fat32'; MiB = 100; Args = @('/FS:FAT32', '/A:4096'); Method = 'Aes128' }
    @{ Name = 'togo-exfat'; Format = 'exfat'; MiB = 128; Args = @('/FS:exFAT', '/A:4096'); Method = 'Aes128' }
    @{ Name = 'togo-fat32-xts'; Format = 'fat32'; MiB = 100; Args = @('/FS:FAT32', '/A:4096'); Method = 'XtsAes256' }
    @{ Name = 'togo-exfat-xts'; Format = 'exfat'; MiB = 128; Args = @('/FS:exFAT', '/A:4096'); Method = 'XtsAes256' }
)

# A fixed VHD is the raw disk followed by one 512-byte footer (as in make-ref.ps1).
function New-FixedVhd([string]$Path, [long]$Bytes) {
    $f = [byte[]]::new(512)
    function Put([int]$At, [uint64]$Value, [int]$Len) { for ($i = 0; $i -lt $Len; $i++) { $f[$At + $i] = [byte](($Value -shr (8 * ($Len - 1 - $i))) -band 0xFF) } }
    [Text.Encoding]::ASCII.GetBytes('conectix').CopyTo($f, 0)
    Put 8 2 4; Put 12 0x00010000 4; Put 16 ([uint64]::MaxValue) 8
    Put 24 ([uint64]([DateTime]::UtcNow - [datetime]::new(2000, 1, 1, 0, 0, 0, [DateTimeKind]::Utc)).TotalSeconds) 4
    [Text.Encoding]::ASCII.GetBytes('datl').CopyTo($f, 28); Put 32 0x00010000 4
    [Text.Encoding]::ASCII.GetBytes('Wi2k').CopyTo($f, 36); Put 40 $Bytes 8; Put 48 $Bytes 8
    $total = [long][math]::Min([math]::Floor($Bytes / 512), 65535 * 16 * 255)
    if ($total -ge 65535 * 16 * 63) { $spt = 255; $heads = 16; $cth = [math]::Floor($total / $spt) }
    else {
        $spt = 17; $cth = [math]::Floor($total / $spt); $heads = [long][math]::Max([math]::Floor(($cth + 1023) / 1024), 4)
        if ($cth -ge $heads * 1024 -or $heads -gt 16) { $spt = 31; $heads = 16; $cth = [math]::Floor($total / $spt) }
        if ($cth -ge $heads * 1024) { $spt = 63; $heads = 16; $cth = [math]::Floor($total / $spt) }
    }
    Put 56 ([uint64][math]::Floor($cth / $heads)) 2; $f[58] = [byte]$heads; $f[59] = [byte]$spt
    Put 60 2 4
    [guid]::NewGuid().ToByteArray().CopyTo($f, 68)
    $sum = 0L; foreach ($b in $f) { $sum += $b }
    Put 64 ([uint64]((-bnot $sum) -band 0xFFFFFFFFL)) 4
    $s = [IO.File]::Open($Path, 'CreateNew', 'Write')
    try { $s.SetLength($Bytes); $s.Position = $Bytes; $s.Write($f, 0, 512) } finally { $s.Dispose() }
}

function Add-FileSet([string]$L) {
    $utf8 = [Text.UTF8Encoding]::new($false)
    function Put([string]$Rel, [byte[]]$Bytes) { [IO.File]::WriteAllBytes("$L\$Rel", $Bytes) }
    New-Item -ItemType Directory "$L\dir", "$L\empty folder" | Out-Null
    Put 'hello.txt' $utf8.GetBytes("hello disk atlas`r`n")
    Put 'empty.bin' ([byte[]]::new(0))
    $rnd = [byte[]]::new(300000); [Random]::new(7).NextBytes($rnd); Put 'dir\random.bin' $rnd
    foreach ($n in 'lower.txt', 'UPPER.TXT', 'a b.txt', 'long extension.html', 'Ünïcode name ✓.txt') { Put $n $utf8.GetBytes($n) }
    1..8 | ForEach-Object { Put "dir\long file name $_.txt" $utf8.GetBytes("$_") }
}

function Write-Expect([string]$L, [hashtable]$r, [string]$Json) {
    $files = @(Get-ChildItem -LiteralPath "$L\" -Recurse -Force | Where-Object { $_.FullName -notlike "$L\System Volume Information*" } | ForEach-Object {
            $e = [ordered]@{ path = $_.FullName.Substring(3) -replace '\\', '/' }
            if (-not $_.PSIsContainer) { $e.size = $_.Length; $e.sha256 = (Get-FileHash -LiteralPath $_.FullName).Hash.ToLower() }
            $e
        })
    [ordered]@{ name = $r.Name; format = $r.Format; unit = 'F4'; password = $Password
        note = "BitLocker To Go ($($r.Method), password and recovery password) on a Windows-formatted $($r.Format) volume: format $($r.Args -join ' ')"
        files = $files; dirty = $false } | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $Json -Encoding utf8
}

$failed = @()
foreach ($r in $Refs) {
    if ($Only -and $r.Name -notlike $Only) { continue }
    $vhd = Join-Path $Bases "$($r.Name).vhd"
    if ((Test-Path $vhd) -and -not $Force) { Write-Host "$($r.Name): exists, kept"; continue }
    if (Test-Path $vhd) { try { Dismount-DiskImage -ImagePath $vhd -ErrorAction SilentlyContinue | Out-Null } catch {} }
    Get-ChildItem $Bases -Filter "$($r.Name).*" -File | Remove-Item -Force
    $attached = $false; $ok = $false
    try {
        New-FixedVhd $vhd ($r.MiB * 1MB)
        Mount-DiskImage -ImagePath $vhd | Out-Null; $attached = $true
        $disk = Get-DiskImage -ImagePath $vhd | Get-Disk
        if ($disk.BusType -notin 'File Backed Virtual', 'Virtual' -or $disk.Size -ne $r.MiB * 1MB) { throw "disk $($disk.Number) is not the attached image ($($disk.BusType), $($disk.Size) bytes)" }
        Initialize-Disk -Number $disk.Number -PartitionStyle MBR
        $part = New-Partition -DiskNumber $disk.Number -UseMaximumSize -AssignDriveLetter
        $L = "$($part.DriveLetter):"
        $out = & format.com $L @($r.Args) /Q '/V:DATOGO' /Y 2>&1 | Out-String
        if ($LASTEXITCODE -ne 0) { throw "format $($r.Args -join ' ') failed ($LASTEXITCODE): $($out.Trim())" }
        Add-FileSet $L
        Write-Expect $L $r (Join-Path $Bases "$($r.Name).expect.json")
        $secure = ConvertTo-SecureString $Password -AsPlainText -Force
        # Full encryption (not used-space-only): every sector is ciphertext, which is what a stick that was used has.
        Enable-BitLocker -MountPoint $L -EncryptionMethod $r.Method -PasswordProtector -Password $secure -ErrorAction Stop | Out-Null
        $rec = Add-BitLockerKeyProtector -MountPoint $L -RecoveryPasswordProtector -ErrorAction Stop
        $recovery = ($rec.KeyProtector | Where-Object KeyProtectorType -eq 'RecoveryPassword' | Select-Object -First 1).RecoveryPassword
        $deadline = [DateTime]::UtcNow.AddMinutes(5)
        do {
            Start-Sleep 2
            $s = Get-BitLockerVolume -MountPoint $L
        } while (($s.EncryptionPercentage -lt 100 -or $s.VolumeStatus -ne 'FullyEncrypted') -and [DateTime]::UtcNow -lt $deadline)
        if ($s.VolumeStatus -ne 'FullyEncrypted') { throw "encryption did not finish in 5 minutes: $($s.VolumeStatus) $($s.EncryptionPercentage)%" }
        @('--- manage-bde -status', (& manage-bde.exe -status $L 2>&1 | Out-String), '--- manage-bde -protectors -get', (& manage-bde.exe -protectors -get $L 2>&1 | Out-String),
            '--- Get-BitLockerVolume', ($s | Format-List * | Out-String)) | Set-Content (Join-Path $Bases "$($r.Name).status.txt") -Encoding utf8
        Set-Content (Join-Path $Bases "$($r.Name).recovery.txt") $recovery -Encoding ascii
        Lock-BitLocker -MountPoint $L -ForceDismount -ErrorAction Stop | Out-Null
        Dismount-DiskImage -ImagePath $vhd | Out-Null; $attached = $false
        # The partition's first 64 KiB from the VHD file (a fixed VHD is the raw disk).
        $in = [IO.File]::OpenRead($vhd)
        try {
            $mbr = [byte[]]::new(512); [void]$in.ReadAtLeast($mbr, 512)
            $in.Position = [long][BitConverter]::ToUInt32($mbr, 454) * 512
            $b = [byte[]]::new(65536); [void]$in.ReadAtLeast($b, 65536)
            [IO.File]::WriteAllBytes((Join-Path $Bases "$($r.Name).head.bin"), $b)
        }
        finally { $in.Dispose() }
        $ok = $true
        Write-Host "$($r.Name): made"
    }
    catch { $failed += "$($r.Name): $($_.Exception.Message)"; Write-Host "$($r.Name): FAILED $($_.Exception.Message)" }
    finally {
        if ($attached) { try { Dismount-DiskImage -ImagePath $vhd | Out-Null } catch { Write-Warning "could not dismount ${vhd}: $_" } }
        if (-not $ok -and (Test-Path $vhd)) { Remove-Item -LiteralPath $vhd -Force -ErrorAction SilentlyContinue }
    }
}
Set-Content (Join-Path $Bases 'make-bitlocker-togo.log') (@("$(Get-Date -Format s) failures: $($failed.Count)") + $failed) -Encoding utf8
$check = 0
if (-not $NoCheck) {
    & pwsh -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'check-win.ps1') -Queue $Bases -Only 'togo-*' -Force
    $check = $LASTEXITCODE
}
exit [int]($failed.Count -gt 0 -or $check -ne 0)
