# Client of the Disk Atlas test pipe (cargo feature `test-driver`, debug builds only).
# Dot-source it, then call Send-Atlas:
#
#   . tools\test-pipe\pipe.ps1
#   Send-Atlas @{ cmd = 'ping' }
#   Send-Atlas @{ cmd = 'open'; path = 'D:\scratch' }
#   Wait-AtlasIdle                       # waits on the app's own state, not on a sleep
#   (Send-Atlas @{ cmd = 'state' }).selected
#   Send-Atlas @{ cmd = 'shot'; name = 'my-shot' }   # a PNG, path in the reply
#
# The pipe is \\.\pipe\disk-atlas-test, or disk-atlas-test-<tag> when the app runs with
# DISK_ATLAS_INSTANCE=<tag> (pass -Tag). The app side is documented in
# crates/app/src/platform/test_pipe.rs. Nothing here touches the mouse, the keyboard or the focus.

Set-StrictMode -Version Latest

function Send-Atlas {
    param(
        [Parameter(Mandatory)][hashtable]$Request,
        [string]$Tag = $env:DISK_ATLAS_INSTANCE,
        [int]$TimeoutMs = 25000
    )
    $name = if ($Tag) { "disk-atlas-test-$Tag" } else { 'disk-atlas-test' }
    $pipe = [System.IO.Pipes.NamedPipeClientStream]::new('.', $name, [System.IO.Pipes.PipeDirection]::InOut)
    try {
        $pipe.Connect($TimeoutMs)
        $enc = [System.Text.UTF8Encoding]::new($false)
        $writer = [System.IO.StreamWriter]::new($pipe, $enc, 4096, $true)
        $writer.AutoFlush = $true
        $reader = [System.IO.StreamReader]::new($pipe, $enc, $false, 4096, $true)
        $writer.WriteLine(($Request | ConvertTo-Json -Compress -Depth 6))
        $line = $reader.ReadLine()
        if ($null -eq $line) { throw 'the app closed the pipe without an answer' }
        $reply = $line | ConvertFrom-Json
        if (-not $reply.ok) { throw "test pipe: $($reply.error)" }
        return $reply
    } finally {
        $pipe.Dispose()
    }
}

# After `search`: waits until the results shown are the ones for these words (plain words only;
# the app lower-cases them). Returns the state.
function Wait-AtlasSearch {
    param([Parameter(Mandatory)][string]$Text, [int]$TimeoutSec = 30, [string]$Tag = $env:DISK_ATLAS_INSTANCE)
    $want = (($Text.ToLowerInvariant() -split '\s+') | Where-Object { $_ }) -join ' '
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSec)
    do {
        $state = Send-Atlas @{ cmd = 'state' } -Tag $Tag
        $have = @($state.result_terms) -join ' '
        if ($state.in_results -and $have -eq $want -and $null -eq $state.search.metadata_progress) { return $state }
        Start-Sleep -Milliseconds 40
    } while ([DateTime]::UtcNow -lt $deadline)
    throw "the results for '$Text' did not arrive"
}

# Waits until the folder is no longer loading and the search has stopped reading file metadata.
# Returns the state.
function Wait-AtlasIdle {
    param([int]$TimeoutSec = 30, [string]$Tag = $env:DISK_ATLAS_INSTANCE)
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSec)
    do {
        $state = Send-Atlas @{ cmd = 'state' } -Tag $Tag
        if ($state.load -ne 'loading' -and $null -eq $state.search.metadata_progress) { return $state }
        Start-Sleep -Milliseconds 40
    } while ([DateTime]::UtcNow -lt $deadline)
    throw 'the app is still busy'
}

# Waits until `-Until` is true of the state, for what follows a command that only queues work (a
# paste, a password, a new window). Returns the state.
function Wait-AtlasState {
    param([Parameter(Mandatory)][scriptblock]$Until, [string]$What = 'the state asked for',
        [int]$TimeoutSec = 30, [string]$Tag = $env:DISK_ATLAS_INSTANCE, [hashtable]$Request = @{ cmd = 'state' })
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSec)
    do {
        $state = Send-Atlas $Request -Tag $Tag
        if ($state | Where-Object $Until) { return $state }
        Start-Sleep -Milliseconds 40
    } while ([DateTime]::UtcNow -lt $deadline)
    throw "$What did not happen"
}
