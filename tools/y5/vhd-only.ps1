# Guard for elevated Y5 scripts that touch disks (Storage Spaces, Dynamic Disks, any diskpart work). Dot-source it and call
# Assert-TestDisk for every disk number before acting on it:
#   . "$PSScriptRoot\..\..\tools\y5\vhd-only.ps1"      (or the repo path)
#   Assert-TestDisk 7
# It throws unless the disk is a virtual disk whose backing file is a .vhd or .vhdx under X:\disk-atlas-testing, so a wrong
# number, Get-PhysicalDisk -CanPool or a conversion can never reach one of Julian's real disks (Y5 plan, Rules).
$script:TestRoot = 'X:\disk-atlas-testing\'

function Assert-TestDisk([Parameter(Mandatory)][int]$Number) {
    $disk = Get-Disk -Number $Number -ErrorAction Stop
    $file = "$($disk.Location)"
    if ($disk.BusType -ne 'File Backed Virtual' -or $file -notmatch '\.vhdx?$' -or -not $file.StartsWith($script:TestRoot, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "vhd-only: disk $Number ($($disk.FriendlyName), bus $($disk.BusType), '$file') is not a test VHD under $($script:TestRoot): refused"
    }
    $disk
}

function Get-TestDisks {
    # Every disk that passes Assert-TestDisk, for scripts that pool "all available" disks: use this, never Get-PhysicalDisk -CanPool alone.
    Get-Disk | Where-Object { $_.BusType -eq 'File Backed Virtual' -and "$($_.Location)" -match '\.vhdx?$' -and "$($_.Location)".StartsWith($script:TestRoot, [System.StringComparison]::OrdinalIgnoreCase) }
}
