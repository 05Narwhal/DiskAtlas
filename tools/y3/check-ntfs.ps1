<#
.SYNOPSIS
  Windows' own check of the NTFS images the Y3 lanes write (design y3-ntfs-write.md section 10.2). Julian runs it
  elevated at checkpoints:
    pwsh -File tools\y3\check-ntfs.ps1                 check the queue
    pwsh -File tools\y3\check-ntfs.ps1 -Make           first: create the base VHDs
    pwsh -File tools\y3\check-ntfs.ps1 -ValidateOnly   no admin, no mounting: validate the queue's expect.json files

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
    appear in `fsutil usn readjournal`.
  * chkdsk is judged by its exit code (0 = clean), never by its text, so a non-English Windows works.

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
        $it = Get-Item -LiteralPath $p -Force -ErrorAction SilentlyContinue
        if (-not $it) { $fail.Add("missing: $($f.path)"); continue }
        if ($null -ne $f.size -and -not $it.PSIsContainer -and $it.Length -ne $f.size) { $fail.Add("size: $($f.path) is $($it.Length), expected $($f.size)") }
        if ($f.sha256 -and -not $it.PSIsContainer) {
            $h = (Get-FileHash -LiteralPath $p -Algorithm SHA256).Hash
            if ($h -ne $f.sha256.ToUpper()) { $fail.Add("sha256: $($f.path) is $h") }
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
            if ($line -and $acl -notlike "*$line*") { $fail.Add("icacls: $($f.path) lacks '$line'") }
        }
        if ($f.reparse) {
            $q = & fsutil.exe reparsepoint query $p 2>&1 | Out-String
            if ($q -notmatch [regex]::Escape($f.reparse.tag)) { $fail.Add("reparse: $($f.path) tag is not $($f.reparse.tag)") }
            if ($f.reparse.target -and $q -notlike "*$($f.reparse.target)*") { $fail.Add("reparse: $($f.path) target is not '$($f.reparse.target)'") }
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
function Test-OneImage([IO.FileInfo]$Vhd) {
    $name = [IO.Path]::GetFileNameWithoutExtension($Vhd.Name)
    $expectPath = Join-Path $Vhd.DirectoryName "$name.expect.json"
    $report = Join-Path $Vhd.DirectoryName "$name.report.txt"
    $result = Join-Path $Vhd.DirectoryName "$name.result.json"
    $fail = [System.Collections.Generic.List[string]]::new()
    $log = [System.Collections.Generic.List[string]]::new()
    $path = 'read-only attach'
    $chk = $null
    if (-not (Test-Path $expectPath)) { $fail.Add('no expect.json beside the VHD (the queue contract needs one)') }
    else { foreach ($p in @(Test-Expect $expectPath $name)) { $fail.Add("expect.json: $p") } }
    $e = $null
    if ($fail.Count -eq 0) { $e = Get-Content $expectPath -Raw | ConvertFrom-Json }
    if ($e) {
        $attached = $null
        $copy = $null
        try {
            Assert-UnderQueue $Vhd.FullName
            Mount-DiskImage -ImagePath $Vhd.FullName -Access ReadOnly -StorageType VHD | Out-Null
            $attached = $Vhd.FullName
            $v = Get-VhdVolume $Vhd.FullName
            if ($e.password) {
                $log.Add('BitLocker VHD: unlocked with the password from expect.json')
                Unlock-BitLocker -MountPoint $v.Volume.UniqueId -Password (ConvertTo-SecureString $e.password -AsPlainText -Force) -ErrorAction Stop | Out-Null
                $v = Get-VhdVolume $Vhd.FullName
            }
            $root = Get-VolumeRoot $v
            $chk = Invoke-Chkdsk $root
            if ($chk.Exit -eq 3 -and $chk.Lines -lt 8) {
                # chkdsk could not run on the read-only volume: check a read-write COPY (still never /f).
                $path = 'read-write COPY (the read-only attach could not run chkdsk)'
                Dismount-DiskImage -ImagePath $attached | Out-Null
                $attached = $null
                New-Item -ItemType Directory -Force $Work | Out-Null
                $copy = Join-Path $Work $Vhd.Name
                Assert-UnderQueue $copy
                Copy-Item -LiteralPath $Vhd.FullName -Destination $copy -Force
                Set-ItemProperty -LiteralPath $copy -Name IsReadOnly -Value $false
                Mount-DiskImage -ImagePath $copy -StorageType VHD | Out-Null
                $attached = $copy
                $v = Get-VhdVolume $copy
                if (-not $v.Volume.DriveLetter) { $v.Partition | Add-PartitionAccessPath -AssignDriveLetter; $v = Get-VhdVolume $copy }
                $root = Get-VolumeRoot $v
                $chk = Invoke-Chkdsk $root
            }
            if ($chk.Exit -ne 0) { $fail.Add("chkdsk exit code $($chk.Exit) (0 = clean)") }
            Test-Content $root $e $fail $log
        }
        catch { $fail.Add("check script error: $($_.Exception.Message) at $(($_.InvocationInfo.PositionMessage -replace '\s+', ' '))") }
        finally {
            if ($attached) { try { Dismount-DiskImage -ImagePath $attached | Out-Null } catch { Write-Warning "could not dismount ${attached}: $_" } }
            if ($copy -and (Test-Path $copy)) { Remove-Item -LiteralPath $copy -Force -ErrorAction SilentlyContinue }
        }
    }
    $status = if ($fail.Count -eq 0) { 'CLEAN' } else { 'FAILED' }
    $chkText = if ($chk) { $chk.Output } else { '(not run)' }
    $lines = @("image: $($Vhd.FullName)", "checked: $(Get-Date -Format o)", "path: $path", "status: $status", '', '--- failures ---') + @($fail) +
        @('', '--- notes ---') + @($log) + @('', '--- chkdsk output ---', $chkText)
    Set-Content -LiteralPath $report -Value $lines -Encoding utf8
    $chkExit = if ($chk) { $chk.Exit } else { $null }
    [pscustomobject]@{ name = $name; status = $status; path = $path; chkdskExit = $chkExit; failures = @($fail); at = (Get-Date -Format o) } |
        ConvertTo-Json | Set-Content -LiteralPath $result -Encoding utf8
    Add-SummaryLine $name $status "($path; $($fail.Count) failure(s))"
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
    if ($Only -and $name -ne $Only) { continue }
    $rep = Join-Path $Queue "$name.report.txt"
    if (-not $Force -and (Test-Path $rep) -and (Get-Item $rep).LastWriteTime -gt $vhd.LastWriteTime) { continue }
    $n++
    if (-not (Test-OneImage $vhd)) { $bad++ }
}
Write-Host "Checked $n image(s), $bad failed. Reports are beside the images; summary.md has one line each."
exit [int]($bad -gt 0)
