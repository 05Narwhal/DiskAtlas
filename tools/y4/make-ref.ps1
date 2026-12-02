<#
.SYNOPSIS
  Windows-formatted reference VHDs for the Y4 writers (design y4-writers.md section 3), then Windows' own check of
  them (check-win.ps1) as the baseline. Elevated, through the admin runner:
    & "$env:DISK_ATLAS_LANES\ask.ps1" -Kind admin -Text "make the Y4 reference VHDs" -Script tools/y4/make-ref.ps1
    ... -ScriptArgs '-Only','ref-fat12','-Force'       one again

.DESCRIPTION
  Writes into X:\disk-atlas-testing\y4-bases\:
    <name>.vhd            fixed VHD, MBR, one partition, formatted by Windows, with the same file set on each
                          (ref-fat32-4kn: a fixed VHDX with 4096-byte sectors, and <name>.img, the disk's raw bytes)
    <name>.expect.json    what check-win.ps1 verifies (a lane copies VHD + JSON into the queue as its start image)
    <name>.dir-x.txt      `dir /x /s /a` (the 8.3 aliases Windows chose)
    <name>.fsutil.txt     fsutil volume, sector and dirty information
    <name>.boot.bin       the partition's first 4096 bytes after the dismount (boot sector, FSInfo)
  A reference that cannot be made is reported and the others go on. Only VHDs this script creates under
  y4-bases are ever formatted: the disk number is taken from the attached image, never from a drive letter.
#>
[CmdletBinding()]
param([string]$Only = '', [switch]$Force, [switch]$NoCheck)
$ErrorActionPreference = 'Stop'
$Bases = 'X:\disk-atlas-testing\y4-bases'
if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-Error 'Needs elevation: queue it with tools\lanes\ask.ps1 -Kind admin -Script tools/y4/make-ref.ps1.'; exit 2
}
New-Item -ItemType Directory -Force $Bases | Out-Null

# name, format (as check-win names it), VHD size in MiB, what format.com is told
$Refs = @(
    @{ Name = 'ref-fat12'; Format = 'fat12'; MiB = 3; Args = @('/FS:FAT') }
    @{ Name = 'ref-fat16'; Format = 'fat16'; MiB = 64; Args = @('/FS:FAT', '/A:4096') }
    @{ Name = 'ref-fat32'; Format = 'fat32'; MiB = 300; Args = @('/FS:FAT32', '/A:4096') }
    @{ Name = 'ref-fat32-small-clusters'; Format = 'fat32'; MiB = 100; Args = @('/FS:FAT32', '/A:512') }
    # 4096-byte logical sectors exist only in VHDX, which New-VHD (the Hyper-V module) makes.
    @{ Name = 'ref-fat32-4kn'; Format = 'fat32'; MiB = 512; Args = @('/FS:FAT32', '/A:4096'); Sector = 4096 }
    @{ Name = 'ref-exfat-4k'; Format = 'exfat'; MiB = 128; Args = @('/FS:exFAT', '/A:4096') }
    @{ Name = 'ref-exfat-128k'; Format = 'exfat'; MiB = 256; Args = @('/FS:exFAT', '/A:128K') }
    @{ Name = 'ref-udf201'; Format = 'udf'; MiB = 128; Args = @('/FS:UDF', '/R:2.01') }
    @{ Name = 'ref-udf250'; Format = 'udf'; MiB = 128; Args = @('/FS:UDF', '/R:2.50') }
)

# A fixed VHD is the raw disk followed by one 512-byte footer (Microsoft's "Virtual Hard Disk Image Format
# Specification"). Written here because New-VHD needs Hyper-V's module and diskpart is localised.
function New-FixedVhd([string]$Path, [long]$Bytes) {
    $f = [byte[]]::new(512)
    function Put([int]$At, [uint64]$Value, [int]$Len) { for ($i = 0; $i -lt $Len; $i++) { $f[$At + $i] = [byte](($Value -shr (8 * ($Len - 1 - $i))) -band 0xFF) } }
    [Text.Encoding]::ASCII.GetBytes('conectix').CopyTo($f, 0)
    Put 8 2 4; Put 12 0x00010000 4; Put 16 ([uint64]::MaxValue) 8
    Put 24 ([uint64]([DateTime]::UtcNow - [datetime]::new(2000, 1, 1, 0, 0, 0, [DateTimeKind]::Utc)).TotalSeconds) 4
    [Text.Encoding]::ASCII.GetBytes('datl').CopyTo($f, 28); Put 32 0x00010000 4
    [Text.Encoding]::ASCII.GetBytes('Wi2k').CopyTo($f, 36); Put 40 $Bytes 8; Put 48 $Bytes 8
    # CHS geometry, the specification's algorithm.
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

# The same files on every reference; the names are chosen to make Windows show its 8.3 rules.
function Add-FileSet([string]$L) {
    $utf8 = [Text.UTF8Encoding]::new($false)
    function Put([string]$Rel, [byte[]]$Bytes) { [IO.File]::WriteAllBytes("$L\$Rel", $Bytes) }
    New-Item -ItemType Directory "$L\dir", "$L\empty folder" | Out-Null
    Put 'hello.txt' $utf8.GetBytes("hello disk atlas`r`n")
    Put 'empty.bin' ([byte[]]::new(0))
    $rnd = [byte[]]::new(300000); [Random]::new(4).NextBytes($rnd); Put 'dir\random.bin' $rnd
    foreach ($n in 'lower.txt', 'UPPER.TXT', 'MiXed.Txt', 'lowerbas.TXT', 'UPPERBAS.txt', 'a b.txt', 'a+b.txt', '.hidden', 'two.dots.txt', 'noextension', 'long extension.html', 'Ünïcode name ✓.txt') {
        Put $n $utf8.GetBytes($n)
    }
    # Enough colliding long names to reach the hashed aliases after ~4.
    1..12 | ForEach-Object { Put "dir\long file name $_.txt" $utf8.GetBytes("$_") }
    Put 'dir\readonly hidden.txt' $utf8.GetBytes('rh')
    (Get-Item "$L\dir\readonly hidden.txt").Attributes = 'ReadOnly, Hidden, Archive'
    # A deleted entry and a hole in the folder.
    Put 'dir\deleted.txt' $utf8.GetBytes('gone'); Remove-Item "$L\dir\deleted.txt"
}

# The partition's first 4096 bytes, read from the VHD file after the dismount: what Windows leaves on the disk
# (while mounted, the dirty flags are set and FAT32's FSInfo may be stale).
function Save-BootSector([string]$Vhd, [string]$To) {
    $s = [IO.File]::OpenRead($Vhd)
    try {
        $mbr = [byte[]]::new(512); [void]$s.ReadAtLeast($mbr, 512)
        $s.Position = [long][BitConverter]::ToUInt32($mbr, 454) * 512
        $b = [byte[]]::new(4096); [void]$s.ReadAtLeast($b, 4096)
        [IO.File]::WriteAllBytes($To, $b)
    }
    finally { $s.Dispose() }
}

function Write-Expect([string]$L, [hashtable]$r, [string]$Json) {
    $fso = New-Object -ComObject Scripting.FileSystemObject
    $files = @(Get-ChildItem -LiteralPath "$L\" -Recurse -Force | Where-Object { $_.FullName -notlike "$L\System Volume Information*" } | ForEach-Object {
            $e = [ordered]@{ path = $_.FullName.Substring(3) -replace '\\', '/' }
            if (-not $_.PSIsContainer) { $e.size = $_.Length; $e.sha256 = (Get-FileHash -LiteralPath $_.FullName).Hash.ToLower() }
            if ($r.Format -ne 'udf') { $e.shortName = if ($_.PSIsContainer) { $fso.GetFolder($_.FullName).ShortName } else { $fso.GetFile($_.FullName).ShortName } }
            if ($_.Name -eq 'readonly hidden.txt') { $e.attributes = @('ReadOnly', 'Hidden') }
            $e
        })
    [ordered]@{ name = $r.Name; format = $r.Format; unit = 'F0'; note = "formatted by Windows: format $($r.Args -join ' ')"; files = $files; absent = @('dir/deleted.txt'); dirty = $false } |
        ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $Json -Encoding utf8
}

$failed = @()
foreach ($r in $Refs) {
    if ($Only -and $r.Name -notlike $Only) { continue }
    $vhd = Join-Path $Bases "$($r.Name)$(if ($r.Sector) { '.vhdx' } else { '.vhd' })"
    if ((Test-Path $vhd) -and -not $Force) { Write-Host "$($r.Name): exists, kept"; continue }
    Get-ChildItem $Bases -Filter "$($r.Name).*" -File | Remove-Item -Force
    $attached = $false; $ok = $false
    try {
        if ($r.Sector) { New-VHD -Path $vhd -SizeBytes ($r.MiB * 1MB) -Fixed -LogicalSectorSizeBytes $r.Sector -PhysicalSectorSizeBytes $r.Sector | Out-Null }
        else { New-FixedVhd $vhd ($r.MiB * 1MB) }
        Mount-DiskImage -ImagePath $vhd | Out-Null; $attached = $true
        $disk = Get-DiskImage -ImagePath $vhd | Get-Disk
        if ($disk.BusType -notin 'File Backed Virtual', 'Virtual' -or $disk.Size -ne $r.MiB * 1MB) { throw "disk $($disk.Number) is not the attached image ($($disk.BusType), $($disk.Size) bytes)" }
        Initialize-Disk -Number $disk.Number -PartitionStyle MBR
        $part = New-Partition -DiskNumber $disk.Number -UseMaximumSize -AssignDriveLetter
        $L = "$($part.DriveLetter):"
        $label = 'DAREF'
        $out = & format.com $L @($r.Args) /Q "/V:$label" /Y 2>&1 | Out-String
        if ($LASTEXITCODE -ne 0) { throw "format $($r.Args -join ' ') failed ($LASTEXITCODE): $($out.Trim())" }
        New-PSDrive -Name $L.Substring(0, 1) -PSProvider FileSystem -Root "$L\" -Scope Script -ErrorAction SilentlyContinue | Out-Null
        Add-FileSet $L
        Write-Expect $L $r (Join-Path $Bases "$($r.Name).expect.json")
        # "\*": a quoted argument ending in a backslash reaches cmd mangled.
        [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
        & cmd.exe /d /c "chcp 65001 >nul & dir /x /s /a $L\*" | Set-Content (Join-Path $Bases "$($r.Name).dir-x.txt") -Encoding utf8
        @("format $($r.Args -join ' ')", $out.Trim(), '--- fsutil fsinfo volumeinfo', (& fsutil.exe fsinfo volumeinfo $L 2>&1 | Out-String),
            '--- fsutil fsinfo sectorinfo', (& fsutil.exe fsinfo sectorinfo $L 2>&1 | Out-String), '--- fsutil dirty query', (& fsutil.exe dirty query $L 2>&1 | Out-String),
            '--- Get-Volume', (Get-Volume -DriveLetter $part.DriveLetter | Format-List | Out-String)) |
            Set-Content (Join-Path $Bases "$($r.Name).fsutil.txt") -Encoding utf8
        Dismount-DiskImage -ImagePath $vhd | Out-Null; $attached = $false
        $boot = Join-Path $Bases "$($r.Name).boot.bin"
        if ($r.Sector) {
            # A VHDX is not the raw disk: read the volume of a read-only attach.
            Mount-DiskImage -ImagePath $vhd -Access ReadOnly | Out-Null; $attached = $true
            Start-Sleep 2
            $d = Get-DiskImage -ImagePath $vhd | Get-Disk
            $v = $d | Get-Partition | Get-Volume
            # The whole disk's bytes beside it: no Linux tool here opens a 4096-byte-sector VHDX.
            $in = [IO.FileStream]::new("\\.\PhysicalDrive$($d.Number)", 'Open', 'Read', 'ReadWrite', 1)
            try {
                $out = [IO.File]::Create((Join-Path $Bases "$($r.Name).img"))
                try {
                    $buf = [byte[]]::new(1MB)
                    for ($left = [long]$d.Size; $left -gt 0; $left -= $n) {
                        $n = $in.Read($buf, 0, [int][math]::Min($left, 1MB))
                        if ($n -le 0) { throw 'short read of the attached disk' }
                        $out.Write($buf, 0, $n)
                    }
                }
                finally { $out.Dispose() }
            }
            finally { $in.Dispose() }
            $s = [IO.FileStream]::new("\\.\$($v.DriveLetter):", 'Open', 'Read', 'ReadWrite', 1)
            try { $b = [byte[]]::new(4096); [void]$s.ReadAtLeast($b, 4096); [IO.File]::WriteAllBytes($boot, $b) }
            finally { $s.Dispose() }
        }
        else { Save-BootSector $vhd $boot }
        $ok = $true
        Write-Host "$($r.Name): made"
    }
    catch { $failed += "$($r.Name): $($_.Exception.Message)"; Write-Host "$($r.Name): FAILED $($_.Exception.Message)" }
    finally {
        if ($attached) { try { Dismount-DiskImage -ImagePath $vhd | Out-Null } catch { Write-Warning "could not dismount ${vhd}: $_" } }
        if (-not $ok -and (Test-Path $vhd)) { Remove-Item -LiteralPath $vhd -Force -ErrorAction SilentlyContinue }
    }
}
Set-Content (Join-Path $Bases 'make-ref.log') (@("$(Get-Date -Format s) failures: $($failed.Count)") + $failed) -Encoding utf8
$check = 0
if (-not $NoCheck) {
    & pwsh -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'check-win.ps1') -Queue $Bases -Force
    $check = $LASTEXITCODE
}
exit [int]($failed.Count -gt 0 -or $check -ne 0)
