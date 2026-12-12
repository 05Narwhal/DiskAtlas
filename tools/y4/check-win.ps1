<#
.SYNOPSIS
  Windows' own check of the FAT, exFAT, UDF and NTFS images the Y4 lanes write (design y4-writers.md section 3).
  It runs elevated, through the admin runner, never by Julian's hand:
    & "$env:DISK_ATLAS_LANES\ask.ps1" -Kind admin -Text "check-win queue: <n> images" -Script tools/y4/check-win.ps1
    pwsh -File tools\y4\check-win.ps1 -ValidateOnly        no admin, no mounting: validate the queue's expect.json files
    pwsh -File tools\y4\check-win.ps1 -Format fat32,exfat  only these formats
    pwsh -File tools\y4\check-win.ps1 -Only 'f2-*' -Force  only these names, checked again

.DESCRIPTION
  THE QUEUE CONTRACT (every Y4 lane that adds images)
  * A fixed VHD (or, for 4096-byte sectors, a VHDX) at  X:\disk-atlas-testing\y4-queue\<name>.vhd  with  <name>.expect.json  beside it. The VHD carries
    an MBR or GPT with one partition (a bare file system shows up uninitialised in Windows: wrap a raw image with
    tools/y4/wrap-vhd.py). A lane never deletes a queue entry: the script writes <name>.report.txt,
    <name>.result.json and a line in summary.md. A VHD is skipped while its report is newer than it (-Force).
  * expect.json: "name" (the VHD's base name) and "format" (fat12 | fat16 | fat32 | exfat | udf | ntfs) are
    required; the rest is optional. Paths are relative to the volume root, "/" separated.
      { "name": "f2-create", "format": "fat32", "unit": "F2", "note": "free text",
        "password": "BitLocker VHDs only: the test password the lane used",
        "files": [ { "path": "dir/a long name.txt", "size": 12, "sha256": "<64 hex>", "shortName": "ALONGN~1.TXT",
                     "attributes": ["ReadOnly","Hidden","System","Archive"],
                     "created": <FILETIME>, "modified": <FILETIME> } ],
        "absent": [ "deleted/file.txt" ],
        "dirty": false }
    "format" must match what Windows mounts (FAT12/16/32 are told apart by the volume's cluster count).
    "shortName" is the 8.3 name Windows reports. "dirty": false requires `fsutil dirty query` to say it is clean.
  * An image fails on: a chkdsk exit code other than 0 (chkdsk without /f, never a repair), any error or warning
    the Ntfs, fastfat, exfat or udfs drivers log in the System log between the attach and 3 s after the dismount,
    or any difference from expect.json.
  * Read-only attach. If chkdsk cannot run on a read-only volume (exit 3 with a stub of output) a COPY is checked
    attached read-write under <queue>\work\ and deleted.

  Safety: refuses to run unless elevated; touches only .vhd and .vhdx files under the queue folder (which must be under
  X:\disk-atlas-testing); every attached VHD is dismounted in a finally block. Never writes to a queued image.
#>
[CmdletBinding()]
param(
    [switch]$ValidateOnly,
    [switch]$Force,
    [switch]$Keep,
    [string[]]$Format = @(),
    [string]$Only = '',
    [string]$Queue = 'X:\disk-atlas-testing\y4-queue'
)
$ErrorActionPreference = 'Stop'
$Root = 'X:\disk-atlas-testing\'
$Queue = [IO.Path]::GetFullPath($Queue).TrimEnd('\')
if (-not "$Queue\".StartsWith($Root, 'OrdinalIgnoreCase')) { throw "Refusing: the queue must be under $Root ($Queue)." }
$Work = Join-Path $Queue 'work'
$Summary = Join-Path $Queue 'summary.md'
$Formats = 'fat12', 'fat16', 'fat32', 'exfat', 'udf', 'ntfs'
$Format = @($Format | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim().ToLower() } | Where-Object { $_ })

function Test-Elevated {
    ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}
function Assert-UnderQueue([string]$Path) {
    if (-not [IO.Path]::GetFullPath($Path).StartsWith("$Queue\", 'OrdinalIgnoreCase')) { throw "Refusing to touch $Path (outside the queue)." }
}

# ---------- expect.json validation (no mounting; also run first on every real check) ----------
function Test-Expect([string]$Json, [string]$VhdName) {
    $problems = @()
    try { $e = Get-Content -LiteralPath $Json -Raw | ConvertFrom-Json }
    catch { return @("expect.json is not valid JSON: $($_.Exception.Message)") }
    if (-not $e.name) { $problems += 'missing "name"' }
    elseif ($VhdName -and $e.name -ne $VhdName) { $problems += "name '$($e.name)' differs from the file name '$VhdName'" }
    if ("$($e.format)".ToLower() -notin $Formats) { $problems += "`"format`" must be one of $($Formats -join ', ')" }
    foreach ($f in @($e.files)) {
        if (-not $f) { continue }
        if (-not $f.path) { $problems += 'a files[] entry has no path'; continue }
        if ($f.path -match '^[A-Za-z]:|^[\\/]|(^|[\\/])\.\.([\\/]|$)') { $problems += "path '$($f.path)' must be relative, with no '..'" }
        if ($f.sha256 -and $f.sha256 -notmatch '^[0-9a-fA-F]{64}$') { $problems += "sha256 of '$($f.path)' is not 64 hex digits" }
    }
    foreach ($a in @($e.absent)) { if ($a -and $a -match '^[A-Za-z]:|^[\\/]|(^|[\\/])\.\.([\\/]|$)') { $problems += "absent path '$a' must be relative" } }
    return $problems
}

# ---------- volume helpers ----------
function Get-VhdVolume([string]$Vhd) {
    # Windows needs a moment after the attach before the volume is there, longer for UDF.
    for ($i = 0; $i -lt 40; $i++) {
        $disk = Get-DiskImage -ImagePath $Vhd | Get-Disk
        $part = $disk | Get-Partition -ErrorAction SilentlyContinue | Where-Object { $_.Type -ne 'Reserved' } |
            Sort-Object Size -Descending | Select-Object -First 1
        $vol = if ($part) { $part | Get-Volume -ErrorAction SilentlyContinue }
        if ($vol -and $vol.FileSystem) { return [pscustomobject]@{ Disk = $disk; Partition = $part; Volume = $vol } }
        Start-Sleep -Milliseconds 250
    }
    if (-not $part) { throw 'no partition on the VHD (the queue contract needs an MBR or GPT with one partition)' }
    throw 'Windows mounted no file system on the partition'
}
function Get-VolumeRoot($v) {
    if ($v.Volume.DriveLetter) { return "$($v.Volume.DriveLetter):\" }
    if ($v.Volume.UniqueId) { return $v.Volume.UniqueId }
    throw 'the volume has neither a letter nor a GUID path'
}
function Get-VolumeDevice([string]$VolRoot) {
    if ($VolRoot -match '^[A-Za-z]:\\$') { return $VolRoot.Substring(0, 2) }
    $VolRoot.TrimEnd('\')
}
# The first 4096 bytes of the volume (the boot sector, and FAT32's FSInfo at sector 1 for 512 B sectors).
function Read-BootSector([string]$VolRoot) {
    $dev = Get-VolumeDevice $VolRoot
    if ($dev -match '^[A-Za-z]:$') { $dev = "\\.\$dev" }
    $s = [IO.FileStream]::new($dev, 'Open', 'Read', 'ReadWrite', 1)
    try { $b = [byte[]]::new(4096); [void]$s.ReadAtLeast($b, 4096, $false); , $b }
    finally { $s.Dispose() }
}
# Microsoft's FAT specification: the type is decided by the count of clusters and nothing else.
function Get-FatType([byte[]]$b) {
    $bps = [BitConverter]::ToUInt16($b, 11); $spc = $b[13]; $res = [BitConverter]::ToUInt16($b, 14); $nf = $b[16]
    $rootEnt = [BitConverter]::ToUInt16($b, 17)
    $total = [uint64][BitConverter]::ToUInt16($b, 19); if ($total -eq 0) { $total = [BitConverter]::ToUInt32($b, 32) }
    $spf = [uint64][BitConverter]::ToUInt16($b, 22); if ($spf -eq 0) { $spf = [BitConverter]::ToUInt32($b, 36) }
    if (-not $bps -or -not $spc) { return 'unknown' }
    $rootSecs = [math]::Floor(($rootEnt * 32 + $bps - 1) / $bps)
    $clusters = [math]::Floor(($total - $res - $nf * $spf - $rootSecs) / $spc)
    if ($clusters -lt 4085) { 'fat12' } elseif ($clusters -lt 65525) { 'fat16' } else { 'fat32' }
}
function Get-MountedFormat($v, [string]$VolRoot) {
    $fs = "$($v.Volume.FileSystem)"
    if ($fs -in 'FAT', 'FAT32') { return Get-FatType (Read-BootSector $VolRoot) }
    $fs.ToLower()
}
function Invoke-Chkdsk([string]$VolRoot) {
    # No /f, /r or /x, ever. Its input is a file holding N (a question it asks is answered "no", never left waiting for a
    # console that is not there) and it has 4 minutes: a chkdsk that idles is killed and the image fails with that said
    # (F5: one waited 23 minutes on the admin runner).
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("chk-" + [guid]::NewGuid().ToString('N'))
    'N' | Set-Content "$tmp.in"
    try {
        $p = Start-Process chkdsk.exe -ArgumentList (Get-VolumeDevice $VolRoot) -RedirectStandardInput "$tmp.in" `
            -RedirectStandardOutput "$tmp.out" -RedirectStandardError "$tmp.err" -PassThru -WindowStyle Hidden
        if (-not $p.WaitForExit(240000)) {
            try { $p.Kill() } catch {}
            return [pscustomobject]@{ Exit = -1; Output = 'chkdsk did not finish in 4 minutes and was stopped'; Lines = 99 }
        }
        $out = (Get-Content "$tmp.out" -Raw -ErrorAction SilentlyContinue) + (Get-Content "$tmp.err" -Raw -ErrorAction SilentlyContinue)
        $lines = @("$out" -split "`r?`n" | Where-Object { $_.Trim() }).Count
        [pscustomobject]@{ Exit = $p.ExitCode; Output = "$out"; Lines = $lines }
    } finally { Remove-Item "$tmp.*" -Force -ErrorAction SilentlyContinue }
}
# Errors and warnings of the file system drivers since $Since. Events trail the dismount, so wait first.
function Get-FsEvents([datetime]$Since) {
    Start-Sleep -Seconds 3
    $ev = @(Get-WinEvent -FilterHashtable @{ LogName = 'System'; Level = 1, 2, 3; StartTime = $Since } -ErrorAction SilentlyContinue |
            Where-Object { $_.ProviderName -match '(?i)ntfs|fastfat|exfat|udfs' })
    $kinds = @($ev | ForEach-Object { "$($_.ProviderName) id $($_.Id): $(("$($_.Message)" -replace '\s+', ' ').Trim())" } |
            Group-Object | ForEach-Object { "$($_.Count)x $($_.Name)" })
    [pscustomobject]@{ Count = $ev.Count; Kinds = $kinds }
}

# ---------- content checks ----------
function Test-Content([string]$VolRoot, $e, $fail) {
    $base = $VolRoot.TrimEnd('\')
    # A drive that appeared after this session started is not a PSDrive yet.
    if ($VolRoot -match '^([A-Za-z]):\\?$' -and -not (Get-PSDrive -Name $Matches[1] -ErrorAction SilentlyContinue)) {
        New-PSDrive -Name $Matches[1] -PSProvider FileSystem -Root ('{0}:\' -f $Matches[1]) -Scope Script | Out-Null
    }
    foreach ($rel in @($e.absent)) {
        if ($rel -and (Test-Path -LiteralPath "$base\$($rel -replace '/', '\')")) { $fail.Add("absent: '$rel' exists") }
    }
    $fso = New-Object -ComObject Scripting.FileSystemObject
    foreach ($f in @($e.files)) {
        if (-not $f) { continue }
        $p = "$base\$($f.path -replace '/', '\')"
        try { $it = Get-Item -LiteralPath $p -Force -ErrorAction Stop }
        catch { $fail.Add(('missing: {0} (0x{1:X8} {2})' -f $f.path, $_.Exception.HResult, $_.Exception.Message)); continue }
        if ($null -ne $f.size -and -not $it.PSIsContainer -and $it.Length -ne $f.size) { $fail.Add("size: $($f.path) is $($it.Length), expected $($f.size)") }
        if ($f.created -and $it.CreationTimeUtc.ToFileTimeUtc() -ne [long]$f.created) { $fail.Add("created: $($f.path) is $($it.CreationTimeUtc.ToFileTimeUtc()), expected $($f.created)") }
        if ($f.modified -and $it.LastWriteTimeUtc.ToFileTimeUtc() -ne [long]$f.modified) { $fail.Add("modified: $($f.path) is $($it.LastWriteTimeUtc.ToFileTimeUtc()), expected $($f.modified)") }
        if ($f.sha256 -and -not $it.PSIsContainer) {
            try {
                $h = (Get-FileHash -LiteralPath $p -Algorithm SHA256 -ErrorAction Stop).Hash
                if ($h -ne $f.sha256.ToUpper()) { $fail.Add("sha256: $($f.path) is $h") }
            }
            catch { $fail.Add(('unreadable: {0} (0x{1:X8} {2})' -f $f.path, $_.Exception.HResult, $_.Exception.Message)) }
        }
        foreach ($a in @($f.attributes)) {
            if ($a -and -not (($it.Attributes.ToString() -split ',\s*') -contains $a)) { $fail.Add("attribute: $($f.path) lacks $a (has $($it.Attributes))") }
        }
        if ($f.shortName) {
            try {
                $short = if ($it.PSIsContainer) { $fso.GetFolder($p).ShortName } else { $fso.GetFile($p).ShortName }
                if ($short -cne $f.shortName) { $fail.Add("shortName: $($f.path) is '$short', expected '$($f.shortName)'") }
            }
            catch { $fail.Add("shortName: could not read it for $($f.path): $($_.Exception.Message)") }
        }
    }
    if ($e.dirty -eq $false) {
        $q = & fsutil.exe dirty query (Get-VolumeDevice $VolRoot) 2>&1 | Out-String
        # Judged by exit code and the volume's own flag, not by the (localised) words: "is Dirty" without "NOT".
        if ($LASTEXITCODE -ne 0) { $fail.Add("dirty: fsutil could not tell: $($q.Trim())") }
        elseif ($q -match '(?i)\bis dirty\b') { $fail.Add('dirty: the volume is marked dirty') }
    }
}

function Add-SummaryLine([string]$Name, [string]$Status, [string]$Detail) {
    $line = "- $(Get-Date -Format 'yyyy-MM-dd HH:mm') **$Name**: $Status $Detail"
    if (-not (Test-Path $Summary)) { Set-Content $Summary "# y4-queue summary`n" }
    Add-Content $Summary $line
    Write-Host $line
}

# ---------- one image ----------
# Attach, unlock, chkdsk and the file stage; always dismounts. Returns the chkdsk result.
function Test-Attached([string]$Path, [bool]$ReadOnly, $e, $fail, $log) {
    $attached = $false
    try {
        Assert-UnderQueue $Path
        if ($ReadOnly) { Mount-DiskImage -ImagePath $Path -Access ReadOnly | Out-Null }
        else { Mount-DiskImage -ImagePath $Path | Out-Null }
        $attached = $true
        if ($e.password) {
            Start-Sleep 2
            $locked = Get-DiskImage -ImagePath $Path | Get-Disk | Get-Partition | Sort-Object Size -Descending | Select-Object -First 1 | Get-Volume
            Unlock-BitLocker -MountPoint $locked.UniqueId -Password (ConvertTo-SecureString $e.password -AsPlainText -Force) -ErrorAction Stop | Out-Null
            $log.Add('BitLocker VHD: unlocked with the password from expect.json')
        }
        $v = Get-VhdVolume $Path
        if (-not $v.Volume.DriveLetter -and -not $ReadOnly) { $v.Partition | Add-PartitionAccessPath -AssignDriveLetter; $v = Get-VhdVolume $Path }
        $root = Get-VolumeRoot $v
        $chk = Invoke-Chkdsk $root
        # chkdsk that could not run on a read-only volume is the caller's fallback, not a verdict.
        if ($ReadOnly -and $chk.Exit -eq 3 -and $chk.Lines -lt 8) { return $chk }
        if ($chk.Exit -ne 0) { $fail.Add("chkdsk exit code $($chk.Exit) (0 = clean)") }
        $have = Get-MountedFormat $v $root
        $log.Add("Windows mounted: $($v.Volume.FileSystem) ($have) at $root")
        if ($have -ne "$($e.format)".ToLower()) { $fail.Add("format: Windows sees $have, expected $($e.format)") }
        Test-Content $root $e $fail
        return $chk
    }
    finally {
        if ($attached) { try { Dismount-DiskImage -ImagePath $Path | Out-Null } catch { Write-Warning "could not dismount ${Path}: $_" } }
    }
}
function Test-OneImage([IO.FileInfo]$Vhd) {
    $name = [IO.Path]::GetFileNameWithoutExtension($Vhd.Name)
    $expectPath = Join-Path $Vhd.DirectoryName "$name.expect.json"
    $report = Join-Path $Vhd.DirectoryName "$name.report.txt"
    $result = Join-Path $Vhd.DirectoryName "$name.result.json"
    $fail = [System.Collections.Generic.List[string]]::new()
    $log = [System.Collections.Generic.List[string]]::new()
    $path = 'read-only attach'
    $chk = $null; $events = $null; $e = $null
    if (-not (Test-Path $expectPath)) { $fail.Add('no expect.json beside the VHD (the queue contract needs one)') }
    else { foreach ($p in @(Test-Expect $expectPath $name)) { $fail.Add("expect.json: $p") } }
    if ($fail.Count -eq 0) { $e = Get-Content $expectPath -Raw | ConvertFrom-Json }
    if ($e) {
        $copy = $null
        $since = Get-Date
        try {
            $chk = Test-Attached $Vhd.FullName $true $e $fail $log
            if ($chk.Exit -eq 3 -and $chk.Lines -lt 8) {
                $path = 'read-write COPY (chkdsk could not run on the read-only attach)'
                New-Item -ItemType Directory -Force $Work | Out-Null
                $copy = Join-Path $Work $Vhd.Name
                Copy-Item -LiteralPath $Vhd.FullName -Destination $copy -Force
                Set-ItemProperty -LiteralPath $copy -Name IsReadOnly -Value $false
                $chk = Test-Attached $copy $false $e $fail $log
            }
        }
        catch { $fail.Add("check script error: $($_.Exception.Message) at $(($_.InvocationInfo.PositionMessage -replace '\s+', ' '))") }
        finally {
            $events = Get-FsEvents $since
            if ($events.Count -gt 0) { $fail.Add("event log: $($events.Count) file system error(s) or warning(s)"); foreach ($k in $events.Kinds) { $log.Add("event: $k") } }
            if ($copy -and (Test-Path $copy) -and -not $Keep) { Remove-Item -LiteralPath $copy -Force -ErrorAction SilentlyContinue }
        }
    }
    $status = if ($fail.Count -eq 0) { 'CLEAN' } else { 'FAILED' }
    $chkText = if ($chk) { $chk.Output } else { '(not run)' }
    $lines = @("image: $($Vhd.FullName)", "checked: $(Get-Date -Format o)", "path: $path", "status: $status", '', '--- failures ---') + @($fail) +
        @('', '--- notes ---') + @($log) + @('', '--- chkdsk output ---', $chkText)
    Set-Content -LiteralPath $report -Value $lines -Encoding utf8
    $chkExit = if ($chk) { $chk.Exit } else { $null }
    $count = if ($events) { $events.Count } else { $null }
    [pscustomobject]@{ name = $name; format = $e.format; status = $status; path = $path; chkdskExit = $chkExit; events = $count; failures = @($fail); at = (Get-Date -Format o) } |
        ConvertTo-Json | Set-Content -LiteralPath $result -Encoding utf8
    Add-SummaryLine $name $status "($($e.format); $path; $($fail.Count) failure(s); events: $count)"
    return ($status -eq 'CLEAN')
}

# ---------- main ----------
New-Item -ItemType Directory -Force $Queue | Out-Null
$images = @(Get-ChildItem $Queue -File | Where-Object { $_.Extension -in '.vhd', '.vhdx' } | Sort-Object Name | Where-Object {
        $n = $_.BaseName
        if ($Only -and $n -notlike $Only) { return $false }
        if (-not $Format.Count) { return $true }
        $j = Join-Path $Queue "$n.expect.json"
        $have = try { "$((Get-Content $j -Raw | ConvertFrom-Json).format)".ToLower() } catch { '' }
        $have -in $Format
    })
if ($ValidateOnly) {
    $bad = 0
    foreach ($v in $images) {
        $j = Join-Path $Queue "$($v.BaseName).expect.json"
        $p = if (Test-Path $j) { @(Test-Expect $j $v.BaseName) } else { @('no expect.json') }
        if ($p.Count -gt 0) { $bad++; Write-Host "BAD  $($v.BaseName): $($p -join '; ')" } else { Write-Host "ok   $($v.BaseName)" }
    }
    Write-Host "$($images.Count) image(s), $bad bad."
    exit [int]($bad -gt 0)
}
if (-not (Test-Elevated)) { Write-Error 'Needs elevation: queue it with tools\lanes\ask.ps1 -Kind admin -Script tools/y4/check-win.ps1.'; exit 2 }
$bad = 0; $n = 0
foreach ($vhd in $images) {
    $rep = Join-Path $Queue "$($vhd.BaseName).report.txt"
    if (-not $Force -and (Test-Path $rep) -and (Get-Item $rep).LastWriteTime -gt $vhd.LastWriteTime) { continue }
    $n++
    if (-not (Test-OneImage $vhd)) { $bad++ }
}
Write-Host "Checked $n image(s), $bad failed. Reports are beside the images; summary.md has one line each."
exit [int]($bad -gt 0)
