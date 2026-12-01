<#
.SYNOPSIS
  Windows' own check of the NTFS images the Y3 lanes write (design y3-ntfs-write.md section 10.2). Julian runs it
  elevated at checkpoints:
    pwsh -File tools\y3\check-ntfs.ps1                 check the queue
    pwsh -File tools\y3\check-ntfs.ps1 -Make           first: create the base VHDs
    pwsh -File tools\y3\check-ntfs.ps1 -ValidateOnly   no admin, no mounting: validate the queue's expect.json files
    pwsh -File tools\y3\check-ntfs.ps1 -ReadWrite      check a COPY attached read-write, then the same copy read-only
                                                      (-Keep leaves the copy in <queue>\work for a look)

.DESCRIPTION
  THE QUEUE CONTRACT (for lanes N, S and A that add images)
  * A lane writes a fixed VHD to  X:\disk-atlas-testing\y3-queue\<name>.vhd  with  <name>.expect.json  beside it.
    The VHD MUST carry a GPT or MBR with one NTFS partition (a bare NTFS "superfloppy" shows up uninitialised).
    A lane never deletes a queue entry: the script writes <name>.report.txt, <name>.result.json and a line in
    summary.md, which a lane reads. A VHD is skipped when its report is newer than the VHD (-Force checks again).
  * expect.json (every key optional except "name", which equals the VHD's base name; paths are relative to the
    volume root, "/" separated):
      { "name": "n3-create-delete", "unit": "N3", "note": "free text",
        "password": "BitLocker VHDs only: the password the lane used",
        "files": [ { "path": "dir/a.txt", "size": 12, "sha256": "<64 hex>",
                     "attributes": ["ReadOnly","Hidden","System","Archive","Compressed","SparseFile","ReparsePoint"],
                     "streams": { "meta": { "size": 5, "sha256": "<hex>" } },
                     "links": 2,
                     "icacls": ["BUILTIN\\Users:(RX)"],
                     "reparse": { "tag": "0xA000000C", "target": "dir\\b" } } ],
        "absent": [ "deleted/file.txt" ],
        "usn": [ "FILE_CREATE", "FILE_DELETE" ] }
    "links" is the hard-link count, "icacls" lines must each appear in icacls output, "usn" reasons must
    appear in `fsutil usn readjournal`. "created" and "modified" (optional, in files[]) are FILETIME numbers
    (100 ns since 1601, UTC) that Windows must show for the item.
  * chkdsk is judged by its exit code (0 = clean), never by its text, so a non-English Windows works.
  * (N7) chkdsk exit 0 is not enough: every NTFS event 55 (corruption discovered) the System log gets between the
    attach and 3 s after the dismount fails the image. result.json has the count in "events55".
  * (N7) -ReadWrite writes <name>.rw.report.txt and <name>.rw.result.json; it leaves the read-only reports alone.

  THE READ-ONLY ATTACH DECISION (F0; also recorded in the design's "Changes during build")
  Each image is attached read-only and checked with `chkdsk <volume>` (no /f, no /r, never a repair).
  "chkdsk ran and reported a problem" (a nonzero exit with a full report) is a FAILURE.
  "chkdsk could not run" (exit 3 with a stub of under 8 lines of output) falls back to checking a COPY of the VHD
  attached read-write under y3-queue\work\ (deleted afterwards; chkdsk still never gets /f). The report names the path.

  Safety: refuses to run unless elevated; touches only files under the queue and bases folders; every attached VHD
  is dismounted in a finally block. Never writes to a queued image (the read-write fallback is a copy).
#>
[CmdletBinding()]
param(
    [switch]$Make,
    [switch]$ValidateOnly,
    [switch]$Force,
    [switch]$ReadWrite,
    [switch]$Keep,
    [string]$Only = '',
    [string]$Root = 'X:\disk-atlas-testing',
    [string]$Queue = '',
    [string]$Bases = ''
)
$ErrorActionPreference = 'Stop'
if (-not $Queue) { $Queue = Join-Path $Root 'y3-queue' }
if (-not $Bases) { $Bases = Join-Path $Root 'y3-bases' }
$Work = Join-Path $Queue 'work'
$Summary = Join-Path $Queue 'summary.md'
$TestPassword = 'Y3-bitlocker-test-pw-2026'   # test VHDs only, never a real secret

function Test-Elevated {
    ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}
function Assert-UnderQueue([string]$Path) {
    $full = [IO.Path]::GetFullPath($Path)
    $q = [IO.Path]::GetFullPath($Queue).TrimEnd('\') + '\'
    $b = [IO.Path]::GetFullPath($Bases).TrimEnd('\') + '\'
    if (-not ($full.StartsWith($q, 'OrdinalIgnoreCase') -or $full.StartsWith($b, 'OrdinalIgnoreCase'))) {
        throw "Refusing to touch $full (outside the queue and bases folders)."
    }
}

# ---------- expect.json validation (no mounting; also run first on every real check) ----------
function Test-Expect([string]$Json, [string]$VhdName) {
    $problems = @()
    try { $e = Get-Content -LiteralPath $Json -Raw | ConvertFrom-Json }
    catch { return @("expect.json is not valid JSON: $($_.Exception.Message)") }
    if (-not $e.name) { $problems += 'missing "name"' }
    elseif ($VhdName -and $e.name -ne $VhdName) { $problems += "name '$($e.name)' differs from the file name '$VhdName'" }
    foreach ($f in @($e.files)) {
        if (-not $f) { continue }
        if (-not $f.path) { $problems += 'a files[] entry has no path'; continue }
        if ($f.path -match '^[A-Za-z]:|^\\|\.\.') { $problems += "path '$($f.path)' must be relative, with no '..'" }
        if ($f.sha256 -and $f.sha256 -notmatch '^[0-9a-fA-F]{64}$') { $problems += "sha256 of '$($f.path)' is not 64 hex digits" }
        if ($f.reparse -and -not $f.reparse.tag) { $problems += "reparse of '$($f.path)' needs a tag" }
    }
    return $problems
}

# ---------- volume helpers ----------
function Get-VhdVolume([string]$Vhd) {
    $disk = Get-DiskImage -ImagePath $Vhd | Get-Disk
    $part = $disk | Get-Partition | Where-Object { $_.Type -notin 'Reserved', 'System' -and $_.Size -gt 8MB } |
        Sort-Object Size -Descending | Select-Object -First 1
    if (-not $part) { throw 'no data partition on the VHD (the queue contract needs a GPT or MBR with one NTFS partition)' }
    [pscustomobject]@{ Disk = $disk; Partition = $part; Volume = ($part | Get-Volume) }
}
# A drive letter if Windows gave one, else the volume GUID path: no dependence on letters.
function Get-VolumeRoot($v) {
    if ($v.Volume.DriveLetter) { return "$($v.Volume.DriveLetter):\" }
    if ($v.Volume.UniqueId) { return $v.Volume.UniqueId }
    throw 'the volume has neither a letter nor a GUID path'
}
function Invoke-Chkdsk([string]$VolRoot) {
    # No /f, /r or /x, ever.
    $arg = if ($VolRoot -match '^[A-Za-z]:\\$') { $VolRoot.Substring(0, 2) } else { $VolRoot.TrimEnd('\') }
    $out = & chkdsk.exe $arg 2>&1 | Out-String
    $code = $LASTEXITCODE
    [pscustomobject]@{ Exit = $code; Output = $out; Lines = @($out -split "`r?`n" | Where-Object { $_.Trim() }).Count }
}

# ---------- content checks ----------
function Test-Content($root, $e, $fail, $log) {
    $rootNoSlash = $root.TrimEnd('\')
    # A drive that appeared after this session started is not a PSDrive yet: Test-Path and Get-Item say 'Cannot find drive' or 'missing'.
    if ($root -match '^([A-Za-z]):\\?$' -and -not (Get-PSDrive -Name $Matches[1] -ErrorAction SilentlyContinue)) { New-PSDrive -Name $Matches[1] -PSProvider FileSystem -Root ('{0}:\' -f $Matches[1]) -Scope Script | Out-Null }
    foreach ($rel in @($e.absent)) {
        if ($rel -and (Test-Path -LiteralPath (Join-Path $rootNoSlash ($rel -replace '/', '\')))) { $fail.Add("absent: '$rel' exists") }
    }
    foreach ($f in @($e.files)) {
        if (-not $f) { continue }
        $p = Join-Path $rootNoSlash ($f.path -replace '/', '\')
        # Why it is not there matters: "not found" and 0x80070570 (corrupt) are different bugs.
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
        if ($f.streams) {
            $have = @(Get-Item -LiteralPath $p -Stream * -ErrorAction SilentlyContinue)
            foreach ($s in $f.streams.PSObject.Properties) {
                $m = $have | Where-Object { $_.Stream -eq $s.Name }
                if (-not $m) { $fail.Add("stream: $($f.path):$($s.Name) missing"); continue }
                if ($null -ne $s.Value.size -and $m.Length -ne $s.Value.size) { $fail.Add("stream: $($f.path):$($s.Name) is $($m.Length) bytes") }
                if ($s.Value.sha256) {
                    $bytes = [IO.File]::ReadAllBytes("$p`:$($s.Name)")
                    $h = [BitConverter]::ToString([Security.Cryptography.SHA256]::HashData($bytes)) -replace '-', ''
                    if ($h -ne $s.Value.sha256.ToUpper()) { $fail.Add("stream: $($f.path):$($s.Name) sha256 is $h") }
                }
            }
        }
        if ($null -ne $f.links) {
            $n = @(& fsutil.exe hardlink list $p 2>$null).Count
            if ($n -ne $f.links) { $fail.Add("links: $($f.path) has $n names, expected $($f.links)") }
        }
        foreach ($line in @($f.icacls)) {
            $acl = & icacls.exe $p 2>&1 | Out-String
            if ($line -and $acl -notlike "*$line*") { $fail.Add("icacls: $($f.path) lacks '$line'; icacls says: $(($acl -replace '\s+', ' ').Trim())") }
        }
        # (Z3) "icaclsAbsent": lines that must NOT be there (an entry that was removed); "owner": the owner Windows reports.
        foreach ($line in @($f.icaclsAbsent)) {
            $acl = & icacls.exe $p 2>&1 | Out-String
            if ($line -and $acl -like "*$line*") { $fail.Add("icacls: $($f.path) still has '$line'") }
        }
        if ($f.owner) {
            $own = (Get-Acl -LiteralPath $p).Owner
            if ($own -ne $f.owner) { $fail.Add("owner: $($f.path) is '$own', expected '$($f.owner)'") }
        }
        if ($f.reparse) {
            $q = & fsutil.exe reparsepoint query $p 2>&1 | Out-String
            if ($q -notmatch [regex]::Escape($f.reparse.tag)) { $fail.Add("reparse: $($f.path) tag is not $($f.reparse.tag)") }
            if ($f.reparse.target) {
                # fsutil prints the tag and a hex dump, not the names: ask the file system for the target instead.
                $it = Get-Item -LiteralPath $p -Force -ErrorAction SilentlyContinue
                $seen = @(@($it.LinkTarget) + @($it.Target)) | Where-Object { $_ }
                if (-not ($seen | Where-Object { $_ -like "*$($f.reparse.target)*" })) { $fail.Add("reparse: $($f.path) target is not '$($f.reparse.target)' (Windows says: $($seen -join ' | '))") }
            }
            $log.Add("reparse $($f.path): $((($q -split "`r?`n") | Select-Object -First 3) -join ' | ')")
        }
    }
    if ($e.usn) {
        $j = if ($rootNoSlash -match '^[A-Za-z]:$') { & fsutil.exe usn readjournal $rootNoSlash csv 2>&1 | Out-String } else { '' }
        foreach ($r in @($e.usn)) { if ($j -notmatch [regex]::Escape($r)) { $fail.Add("usn: reason $r not in the journal") } }
    }
}

function Add-SummaryLine([string]$Name, [string]$Status, [string]$Detail) {
    $line = "- $(Get-Date -Format 'yyyy-MM-dd HH:mm') **$Name**: $Status $Detail"
    if (-not (Test-Path $Summary)) { Set-Content $Summary "# y3-queue summary`n" }
    Add-Content $Summary $line
    Write-Host $line
}

# ---------- one image ----------
# NTFS event 55 ("a corruption was discovered") since $Since. Events trail the dismount, so wait first.
function Get-Event55([datetime]$Since) {
    Start-Sleep -Seconds 3
    $ev = @(Get-WinEvent -FilterHashtable @{ LogName = 'System'; ProviderName = @('Ntfs', 'Microsoft-Windows-Ntfs'); Id = 55; StartTime = $Since } -ErrorAction SilentlyContinue)
    $kinds = @($ev | ForEach-Object {
            $d = @{}
            ([xml]$_.ToXml()).Event.EventData.Data | ForEach-Object { $d[$_.Name] = $_.'#text' }
            "drive=$($d.DriveName) verb=$($d.Verb) line=$($d.SourceLine) tag=$($d.SourceTag) info=$($d.AdditionalInfo)"
        } | Group-Object | ForEach-Object { "$($_.Count)x $($_.Name)" })
    [pscustomobject]@{ Count = $ev.Count; Kinds = $kinds }
}
# Attach, unlock, chkdsk and (unless -NoContent) the file stage; always dismounts. Returns the chkdsk result.
function Test-Attached([string]$Path, [bool]$ReadOnly, $e, $fail, $log, [string]$Label, [switch]$NoContent) {
    $attached = $false
    try {
        Assert-UnderQueue $Path
        if ($ReadOnly) { Mount-DiskImage -ImagePath $Path -Access ReadOnly -StorageType VHD | Out-Null }
        else { Mount-DiskImage -ImagePath $Path -StorageType VHD | Out-Null }
        $attached = $true
        $v = Get-VhdVolume $Path
        if ($e.password) {
            $log.Add('BitLocker VHD: unlocked with the password from expect.json')
            Unlock-BitLocker -MountPoint $v.Volume.UniqueId -Password (ConvertTo-SecureString $e.password -AsPlainText -Force) -ErrorAction Stop | Out-Null
            $v = Get-VhdVolume $Path
        }
        if (-not $ReadOnly -and -not $v.Volume.DriveLetter) { $v.Partition | Add-PartitionAccessPath -AssignDriveLetter; $v = Get-VhdVolume $Path }
        $root = Get-VolumeRoot $v
        $chk = Invoke-Chkdsk $root
        # chkdsk that could not run on a read-only volume is the caller's fallback, not a verdict.
        if ($ReadOnly -and $chk.Exit -eq 3 -and $chk.Lines -lt 8) { return $chk }
        if ($chk.Exit -ne 0) { $fail.Add("${Label}chkdsk exit code $($chk.Exit) (0 = clean)") }
        if (-not $NoContent) { Test-Content $root $e $fail $log }
        return $chk
    }
    finally {
        if ($attached) { try { Dismount-DiskImage -ImagePath $Path | Out-Null } catch { Write-Warning "could not dismount ${Path}: $_" } }
    }
}
function Test-OneImage([IO.FileInfo]$Vhd) {
    $name = [IO.Path]::GetFileNameWithoutExtension($Vhd.Name)
    $expectPath = Join-Path $Vhd.DirectoryName "$name.expect.json"
    $stem = if ($ReadWrite) { "$name.rw" } else { $name }
    $report = Join-Path $Vhd.DirectoryName "$stem.report.txt"
    $result = Join-Path $Vhd.DirectoryName "$stem.result.json"
    $fail = [System.Collections.Generic.List[string]]::new()
    $log = [System.Collections.Generic.List[string]]::new()
    $path = if ($ReadWrite) { 'read-write COPY, then the same copy read-only' } else { 'read-only attach' }
    $chk = $null
    $events = $null
    if (-not (Test-Path $expectPath)) { $fail.Add('no expect.json beside the VHD (the queue contract needs one)') }
    else { foreach ($p in @(Test-Expect $expectPath $name)) { $fail.Add("expect.json: $p") } }
    $e = $null
    if ($fail.Count -eq 0) { $e = Get-Content $expectPath -Raw | ConvertFrom-Json }
    if ($e) {
        $copy = $null
        $since = Get-Date
        try {
            Assert-UnderQueue $Vhd.FullName
            $needCopy = [bool]$ReadWrite
            if (-not $ReadWrite) {
                $chk = Test-Attached $Vhd.FullName $true $e $fail $log ''
                if ($chk.Exit -eq 3 -and $chk.Lines -lt 8) {
                    # chkdsk could not run on the read-only volume: check a read-write COPY (still never /f).
                    $path = 'read-write COPY (the read-only attach could not run chkdsk)'
                    $needCopy = $true
                }
            }
            if ($needCopy) {
                New-Item -ItemType Directory -Force $Work | Out-Null
                $copy = Join-Path $Work $Vhd.Name
                Assert-UnderQueue $copy
                Copy-Item -LiteralPath $Vhd.FullName -Destination $copy -Force
                Set-ItemProperty -LiteralPath $copy -Name IsReadOnly -Value $false
                $chk = Test-Attached $copy $false $e $fail $log ''
                if ($ReadWrite) {
                    # What Windows left behind after its own read-write mount.
                    $after = Test-Attached $copy $true $e $fail $log 'after the read-write mount: ' -NoContent
                    if ($after.Exit -eq 3 -and $after.Lines -lt 8) { $fail.Add('after the read-write mount: chkdsk could not run read-only') }
                    $log.Add("chkdsk after the read-write mount: exit $($after.Exit)")
                }
            }
        }
        catch { $fail.Add("check script error: $($_.Exception.Message) at $(($_.InvocationInfo.PositionMessage -replace '\s+', ' '))") }
        finally {
            $events = Get-Event55 $since
            if ($events.Count -gt 0) { $fail.Add("event 55: $($events.Count) NTFS corruption event(s)"); foreach ($k in $events.Kinds) { $log.Add("event 55: $k") } }
            if ($copy -and (Test-Path $copy) -and -not $Keep) { Remove-Item -LiteralPath $copy -Force -ErrorAction SilentlyContinue }
        }
    }
    $status = if ($fail.Count -eq 0) { 'CLEAN' } else { 'FAILED' }
    $chkText = if ($chk) { $chk.Output } else { '(not run)' }
    $lines = @("image: $($Vhd.FullName)", "checked: $(Get-Date -Format o)", "path: $path", "status: $status", '', '--- failures ---') + @($fail) +
        @('', '--- notes ---') + @($log) + @('', '--- chkdsk output ---', $chkText)
    Set-Content -LiteralPath $report -Value $lines -Encoding utf8
    $chkExit = if ($chk) { $chk.Exit } else { $null }
    $count55 = if ($events) { $events.Count } else { $null }
    [pscustomobject]@{ name = $name; status = $status; path = $path; chkdskExit = $chkExit; events55 = $count55; failures = @($fail); at = (Get-Date -Format o) } |
        ConvertTo-Json | Set-Content -LiteralPath $result -Encoding utf8
    Add-SummaryLine $stem $status "($path; $($fail.Count) failure(s); event 55: $count55)"
    return ($status -eq 'CLEAN')
}

# ---------- -Make: the base VHDs Windows formats ----------
function New-BaseVhd([string]$Name, [int]$ClusterKB, [scriptblock]$Fill, [string]$BitLockerMethod = '') {
    $vhd = Join-Path $Bases "$Name.vhd"
    Assert-UnderQueue $vhd
    if (Test-Path $vhd) { Write-Host "base $Name exists, kept"; return }
    if (Get-Command New-VHD -ErrorAction SilentlyContinue) { New-VHD -Path $vhd -SizeBytes 128MB -Fixed | Out-Null }
    else {
        $dp = Join-Path $env:TEMP "y3-dp-$Name.txt"
        "create vdisk file=`"$vhd`" maximum=128 type=fixed" | Set-Content $dp
        diskpart /s $dp | Out-Null
        Remove-Item $dp
    }
    try {
        Mount-DiskImage -ImagePath $vhd -StorageType VHD | Out-Null
        $disk = Get-DiskImage -ImagePath $vhd | Get-Disk
        Initialize-Disk -Number $disk.Number -PartitionStyle GPT
        $part = New-Partition -DiskNumber $disk.Number -UseMaximumSize -AssignDriveLetter
        Format-Volume -Partition $part -FileSystem NTFS -AllocationUnitSize ($ClusterKB * 1KB) -NewFileSystemLabel $Name -Confirm:$false | Out-Null
        $L = "$($part.DriveLetter):"
        & $Fill $L
        if ($BitLockerMethod) {
            Enable-BitLocker -MountPoint $L -EncryptionMethod $BitLockerMethod -PasswordProtector -Password (ConvertTo-SecureString $TestPassword -AsPlainText -Force) -SkipHardwareTest | Out-Null
            while ((Get-BitLockerVolume -MountPoint $L).EncryptionPercentage -lt 100) { Start-Sleep 2 }
        }
        $pw = if ($BitLockerMethod) { $TestPassword } else { $null }
        [ordered]@{ name = $Name; clusterKB = $ClusterKB; bitlocker = $BitLockerMethod; password = $pw; made = (Get-Date -Format o) } |
            ConvertTo-Json | Set-Content (Join-Path $Bases "$Name.base.json") -Encoding utf8
    }
    finally { try { Dismount-DiskImage -ImagePath $vhd | Out-Null } catch { } }
    Write-Host "base $Name made"
}
function Invoke-Make {
    New-Item -ItemType Directory -Force $Bases, $Queue | Out-Null
    $files = {
        param($L)
        Set-Content "$L\hello.txt" 'hello'
        New-Item -ItemType Directory "$L\dir" | Out-Null
        Set-Content "$L\dir\inner.txt" 'inner'
    }
    New-BaseVhd 'base-4k' 4 $files
    New-BaseVhd 'base-64k' 64 $files
    New-BaseVhd 'compressed-folder' 4 {
        param($L)
        New-Item -ItemType Directory "$L\comp" | Out-Null
        compact /c "$L\comp" | Out-Null
        1..200 | ForEach-Object { 'compressible line' } | Set-Content "$L\comp\text.txt"
        compact /c "$L\comp\text.txt" | Out-Null
    }
    # (Z3, N7's last open item) small files made by Windows inside a compressed folder: what flags does Windows put on a
    # resident $DATA? Read by the engine afterwards (atlas-ntfs ignored test), never by this script.
    New-BaseVhd 'compressed-tiny' 4 {
        param($L)
        New-Item -ItemType Directory "$L\comp" | Out-Null
        compact /c "$L\comp" | Out-Null
        Set-Content "$L\comp\tiny.txt" 'x'
        Set-Content "$L\comp\small.txt" ('compressible line' * 20)
        Set-Content "$L\plain-tiny.txt" 'x'
        Copy-Item "$L\plain-tiny.txt" "$L\comp\moved-in.txt"
    }
    New-BaseVhd '8dot3-on' 4 { param($L) fsutil 8dot3name set $L 0 | Out-Null; Set-Content "$L\A Long File Name.txt" 'x' }
    New-BaseVhd '8dot3-off' 4 { param($L) fsutil 8dot3name set $L 1 | Out-Null; Set-Content "$L\A Long File Name.txt" 'x' }
    New-BaseVhd 'usn-on' 4 { param($L) fsutil usn createjournal m=1048576 a=65536 $L | Out-Null; Set-Content "$L\u.txt" 'u'; Remove-Item "$L\u.txt" }
    New-BaseVhd 'quota-on' 4 { param($L) fsutil quota enforce $L | Out-Null; Set-Content "$L\q.txt" 'q' }
    New-BaseVhd 'recycle-item' 4 {
        param($L)
        Set-Content "$L\binned.txt" 'binned'
        Add-Type -AssemblyName Microsoft.VisualBasic
        [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile("$L\binned.txt", 'OnlyErrorDialogs', 'SendToRecycleBin')
    }
    New-BaseVhd 'acl-folders' 4 {
        param($L)
        New-Item -ItemType Directory "$L\readonly", "$L\private", "$L\shared" | Out-Null
        icacls "$L\readonly" /inheritance:r /grant 'BUILTIN\Users:(OI)(CI)RX' /grant 'BUILTIN\Administrators:(OI)(CI)F' | Out-Null
        icacls "$L\private" /inheritance:r /grant 'BUILTIN\Administrators:(OI)(CI)F' | Out-Null
        icacls "$L\shared" /grant 'Everyone:(OI)(CI)M' | Out-Null
    }
    foreach ($m in 'Aes128', 'Aes256', 'XtsAes128', 'XtsAes256') {
        New-BaseVhd "bitlocker-$($m.ToLower())" 4 { param($L) Set-Content "$L\secret.txt" 'secret' } $m
    }
    Write-Host "Bases are in $Bases. Copy one into $Queue with its expect.json to queue a check."
}

# ---------- main ----------
if ($ValidateOnly) {
    $bad = 0
    foreach ($j in (Get-ChildItem $Queue -Filter *.expect.json -ErrorAction SilentlyContinue)) {
        $n = $j.Name -replace '\.expect\.json$', ''
        $p = @(Test-Expect $j.FullName $n)
        if (-not (Test-Path (Join-Path $Queue "$n.vhd"))) { $p += 'no matching .vhd' }
        if ($p.Count -gt 0) { $bad++; Write-Host "BAD  ${n}: $($p -join '; ')" } else { Write-Host "ok   $n" }
    }
    exit [int]($bad -gt 0)
}
if (-not (Test-Elevated)) { Write-Error 'Run this elevated (Administrator PowerShell): attaching VHDs and chkdsk need it.'; exit 2 }
if ($Make) { Invoke-Make; exit 0 }
New-Item -ItemType Directory -Force $Queue | Out-Null
$bad = 0
$n = 0
foreach ($vhd in (Get-ChildItem $Queue -Filter *.vhd -File | Sort-Object Name)) {
    $name = [IO.Path]::GetFileNameWithoutExtension($vhd.Name)
    if ($Only -and $name -notlike $Only) { continue }
    $rep = Join-Path $Queue $(if ($ReadWrite) { "$name.rw.report.txt" } else { "$name.report.txt" })
    if (-not $Force -and (Test-Path $rep) -and (Get-Item $rep).LastWriteTime -gt $vhd.LastWriteTime) { continue }
    $n++
    if (-not (Test-OneImage $vhd)) { $bad++ }
}
Write-Host "Checked $n image(s), $bad failed. Reports are beside the images; summary.md has one line each."
exit [int]($bad -gt 0)
