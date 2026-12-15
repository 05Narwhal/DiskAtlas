# Windows Firewall rule for Hop (Disk Atlas device-to-device transfer): inbound UDP for one program, Private and Domain
# networks only. Hop listens on a UDP port the system picks (QUIC) and answers mDNS on 5353, so the rule is per program and
# not per port. Public networks are left out on purpose: a coffee-shop network is not a place to be found by default.
#
#   pwsh -File tools/y5/hop-firewall.ps1 -Action Add    -Program 'C:\Program Files\Disk Atlas\disk-atlas.exe'
#   pwsh -File tools/y5/hop-firewall.ps1 -Action Remove -Program 'C:\Program Files\Disk Atlas\disk-atlas.exe'
#   pwsh -File tools/y5/hop-firewall.ps1 -Action Status
#
# Add and Remove need an elevated shell (the admin runner, or the installer's elevated worker); Status does not. Add is
# idempotent (an earlier rule of the same name for the same program is replaced), Remove deletes only rules this script
# made (group "Disk Atlas Hop"), optionally only those for -Program. -Name changes the display name (tests use their own).
param(
    [ValidateSet('Add', 'Remove', 'Status')][string]$Action = 'Status',
    [string]$Program = '',
    [string]$Name = 'Disk Atlas Hop'
)
$ErrorActionPreference = 'Stop'
$group = 'Disk Atlas Hop'

function Test-Elevated {
    ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Get-HopRules {
    # Rules made by this script: by group, so a rule someone else called "Disk Atlas Hop" is never touched.
    Get-NetFirewallRule -Group $group -ErrorAction SilentlyContinue | Where-Object { -not $Program -or ((Get-NetFirewallApplicationFilter -AssociatedNetFirewallRule $_).Program -ieq $Program) }
}

function Show-Rules {
    $rules = @(Get-HopRules)
    if (-not $rules) { 'no Hop firewall rules'; return }
    foreach ($r in $rules) {
        $app = Get-NetFirewallApplicationFilter -AssociatedNetFirewallRule $r
        $port = Get-NetFirewallPortFilter -AssociatedNetFirewallRule $r
        '{0} | enabled={1} | {2} {3} {4} | profile={5} | program={6}' -f $r.DisplayName, $r.Enabled, $r.Direction, $r.Action, $port.Protocol, $r.Profile, $app.Program
    }
}

if ($Action -eq 'Status') { Show-Rules; exit 0 }
if (-not (Test-Elevated)) { 'REFUSED: Add and Remove need an elevated shell (run through the admin runner).'; exit 1 }

if ($Action -eq 'Add') {
    if (-not $Program) { 'REFUSED: -Program is required.'; exit 1 }
    if (-not [IO.Path]::IsPathRooted($Program) -or $Program -notlike '*.exe' -or $Program -match '[*?]') { "REFUSED: -Program must be the full path of an .exe, got '$Program'."; exit 1 }
    # An older rule for this program and name is replaced, so running the script twice never leaves two.
    Get-HopRules | Where-Object { $_.DisplayName -eq $Name } | Remove-NetFirewallRule
    New-NetFirewallRule -DisplayName $Name -Group $group -Direction Inbound -Action Allow -Protocol UDP -Program $Program `
        -Profile Private, Domain -Description 'Lets Disk Atlas receive files from devices you paired with (Hop) and answer device discovery on private networks.' | Out-Null
    "added: $Name for $Program"
    Show-Rules
    exit 0
}

# Remove
$found = @(Get-HopRules | Where-Object { $_.DisplayName -eq $Name })
if (-not $found) { "nothing to remove for '$Name'"; exit 0 }
$found | Remove-NetFirewallRule
"removed $($found.Count) rule(s) named '$Name'"
Show-Rules
