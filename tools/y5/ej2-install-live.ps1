# Y6 EJ2: the installer and the index service, installed for real: install, install again over the running
# service, stop and start the service, uninstall, and nothing left behind.
# Run elevated (the admin runner). No prompts, a limit on every wait, and it removes what it made.
#
# Setup and uninstall run as SYSTEM from a temporary scheduled task, so they work in session 0: the installer
# asks every running Disk Atlas to quit and writes the current user's sign-in entry, and in session 0 that
# reaches nothing of the signed-in user. It installs to %ProgramFiles%\DiskAtlas-y5y-test, without a Start
# menu entry, and never passes --delete-data. It refuses to start if Disk Atlas is installed in any way.
#
# The unelevated half (the app, run by the lane) is told the phase through files in <Work>\flags:
#   installed, stopped, started are written here; go-stop, go-start, go-uninstall are written by the lane.
# A flag that does not come in time ends the run with the uninstall.
param(
    [string]$Setup = 'X:\disk-atlas-testing\y5-y\ej2\disk-atlas-setup.exe',
    [string]$Work = 'X:\disk-atlas-testing\y5-y\ej2',
    [int]$PhaseSeconds = 1500
)
$ErrorActionPreference = 'Stop'

$serviceName = 'DiskAtlasIndex'
$task = 'DiskAtlas-y5y-ej2'
$runName = 'DiskAtlas'
$install = Join-Path $env:ProgramFiles 'DiskAtlas-y5y-test'
$data = Join-Path $env:ProgramData 'DiskAtlas'
$serviceLog = Join-Path $data 'logs\index-service.log'
$uninstallKey = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskAtlas'
$appPathsKey = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\App Paths\disk-atlas.exe'
$envKey = 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
$systemRun = 'Registry::HKEY_USERS\S-1-5-18\Software\Microsoft\Windows\CurrentVersion\Run'
$flags = Join-Path $Work 'flags'
$out = Join-Path $Work 'ej2-live.log'
$script:failed = 0

function Write-Line([string]$text) {
    $line = '{0} {1}' -f (Get-Date -Format 'HH:mm:ss'), $text
    Add-Content -LiteralPath $out -Value $line
    Write-Host $line
}

function Test-Step([string]$title, [bool]$ok) {
    if ($ok) { Write-Line "ok: $title" }
    else {
        Write-Line "FAILED: $title"
        $script:failed += 1
    }
}

function Get-MachinePath {
    $key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey($envKey)
    try {
        $value = $key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        '{0}|{1}' -f $key.GetValueKind('Path'), $value
    }
    finally { $key.Dispose() }
}

function Get-SystemRunValue { (Get-ItemProperty $systemRun -ErrorAction SilentlyContinue).$runName }

# Runs one command line as SYSTEM and gives its exit code; $null when it did not end in time.
# With $until, the task is left once that is true (the uninstaller goes on after its first process).
function Invoke-System([string]$title, [string]$commandLine, [int]$seconds, [scriptblock]$until) {
    Write-Line "== $title (as SYSTEM)"
    $stdout = Join-Path $Work 'step.out'
    Remove-Item -LiteralPath $stdout -ErrorAction SilentlyContinue
    $action = New-ScheduledTaskAction -Execute "$env:SystemRoot\System32\cmd.exe" `
        -Argument "/d /s /c `"$commandLine > `"$stdout`" 2>&1`""
    $principal = New-ScheduledTaskPrincipal -UserId 'S-1-5-18' -LogonType ServiceAccount -RunLevel Highest
    $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
        -ExecutionTimeLimit (New-TimeSpan -Seconds ($seconds + 60))
    Register-ScheduledTask -TaskName $task -Action $action -Principal $principal -Settings $settings -Force | Out-Null
    $code = $null
    try {
        Start-ScheduledTask -TaskName $task
        $deadline = (Get-Date).AddSeconds($seconds)
        while ((Get-Date) -lt $deadline) {
            Start-Sleep -Milliseconds 500
            if ($until) {
                if (& $until) { $code = 0; break }
                continue
            }
            $result = (Get-ScheduledTaskInfo -TaskName $task).LastTaskResult
            # 0x41301 running, 0x41303 not yet run.
            if ($result -ne 267009 -and $result -ne 267011 -and
                (Get-ScheduledTask -TaskName $task).State -ne 'Running') { $code = $result; break }
        }
    }
    finally {
        Stop-ScheduledTask -TaskName $task -ErrorAction SilentlyContinue
        Unregister-ScheduledTask -TaskName $task -Confirm:$false
    }
    foreach ($line in @(Get-Content -LiteralPath $stdout -ErrorAction SilentlyContinue)) { Write-Line "  $line" }
    Write-Line "== exit $code"
    $code
}

function Wait-Flag([string]$name) {
    Write-Line "waiting for the flag $name (up to $PhaseSeconds s)"
    $deadline = (Get-Date).AddSeconds($PhaseSeconds)
    while (-not (Test-Path -LiteralPath (Join-Path $flags $name))) {
        if ((Get-Date) -gt $deadline) { throw "the flag $name did not come in $PhaseSeconds s" }
        Start-Sleep -Seconds 2
    }
    Write-Line "flag $name"
}

function Set-Flag([string]$name) { Set-Content -LiteralPath (Join-Path $flags $name) -Value (Get-Date -Format 's') }

function Write-ServiceLog {
    Write-Line '-- service log'
    foreach ($line in @(Get-Content -LiteralPath $serviceLog -ErrorAction SilentlyContinue)) { Write-Line "  $line" }
    Get-Process -Name 'disk-atlas-index' -ErrorAction SilentlyContinue |
        ForEach-Object { Write-Line ('-- service working set: {0:N0} MB' -f ($_.WorkingSet64 / 1MB)) }
}

function Test-Installed([string]$title) {
    Write-Line "-- checks after $title"
    $service = Get-Service -Name $serviceName -ErrorAction SilentlyContinue
    Test-Step 'the service is registered and running' ($null -ne $service -and $service.Status -eq 'Running')
    Test-Step 'the service starts with Windows (AUTO_START)' ([bool]((sc.exe qc $serviceName) -match 'AUTO_START'))
    Test-Step 'the service SID is restricted' ([bool]((sc.exe qsidtype $serviceName) -match 'RESTRICTED'))
    Test-Step 'the service runs from the install folder' ([bool]((sc.exe qc $serviceName) -match [regex]::Escape($install)))
    Test-Step 'Apps and features lists it' ((Get-ItemProperty $uninstallKey -ErrorAction SilentlyContinue).InstallLocation -eq $install)
    $manifest = @(Get-Content -LiteralPath (Join-Path $install 'install-manifest.txt') -ErrorAction SilentlyContinue)
    Test-Step 'the install list records the service' ($manifest -contains 'service=1')
    $run = Get-SystemRunValue
    Write-Line "  sign-in entry of the installing account: $run"
    Test-Step 'the sign-in entry starts the app in the background, nothing else' ($run -eq "`"$install\disk-atlas.exe`" --background")
    $bytes = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes((Join-Path $install 'disk-atlas.exe')))
    Test-Step 'the app asks for no administrator rights when it starts' (-not ($bytes -match 'level="requireAdministrator"|level="highestAvailable"'))
    $tasks = @(Get-ScheduledTask | Where-Object { $_.TaskName -ne $task -and ("$($_.Actions.Execute)" -like '*DiskAtlas-y5y-test*') })
    Test-Step 'no scheduled task was added for it' ($tasks.Count -eq 0)
}

New-Item -ItemType Directory -Force $flags | Out-Null
Set-Content -LiteralPath $out -Value "EJ2 live run $(Get-Date -Format s)"
Remove-Item (Join-Path $flags '*') -ErrorAction SilentlyContinue

# Nothing of a Disk Atlas install may be there: the run would replace or remove it.
$present = @(
    if (Get-Service -Name $serviceName, 'DiskAtlasHelper' -ErrorAction SilentlyContinue) { 'a Disk Atlas service' }
    if (Test-Path $uninstallKey) { 'the Apps and features entry' }
    if (Test-Path $appPathsKey) { 'the App Paths entry' }
    if (Test-Path $install) { $install }
    if (Get-SystemRunValue) { "SYSTEM's sign-in entry" }
    if (-not (Test-Path -LiteralPath $Setup)) { "no setup at $Setup" }
)
if ($present.Count) {
    Write-Line "REFUSED: $($present -join ', '). Nothing was changed."
    Write-Line 'failed steps: 1'
    exit 1
}
$pathBefore = Get-MachinePath
$dataBefore = Test-Path -LiteralPath $data
Write-Line "machine PATH before: $pathBefore"
Write-Line "ProgramData\DiskAtlas before: $dataBefore"

$command = "`"$Setup`" --silent --no-start-menu --dir `"$install`""
try {
    Test-Step 'install' ((Invoke-System 'install' $command 300) -eq 0)
    Test-Installed 'the install'
    Test-Step 'install over the running service' ((Invoke-System 'install again' $command 300) -eq 0)
    Test-Installed 'the second install'
    Set-Flag 'installed'

    Wait-Flag 'go-stop'
    Write-ServiceLog
    Stop-Service -Name $serviceName
    Test-Step 'the service stops' ((Get-Service $serviceName).Status -eq 'Stopped')
    Set-Flag 'stopped'

    Wait-Flag 'go-start'
    Start-Service -Name $serviceName
    Test-Step 'the service starts again' ((Get-Service $serviceName).Status -eq 'Running')
    Set-Flag 'started'

    Wait-Flag 'go-uninstall'
    Write-ServiceLog
}
catch {
    Write-Line "FAILED: $_"
    $script:failed += 1
}
finally {
    $uninstaller = Join-Path $install 'uninstall.exe'
    if (Test-Path -LiteralPath $uninstaller) {
        # The copy goes on after the folder and the service: the firewall rule is its last step.
        $gone = { -not (Test-Path -LiteralPath $install) -and -not (Get-Service -Name $serviceName -ErrorAction SilentlyContinue) -and
            -not (Get-Process -Name 'disk-atlas-uninstall-*' -ErrorAction SilentlyContinue) }
        # The first process only starts a copy of itself from the temp folder; keep the task alive for it.
        $code = Invoke-System 'uninstall' "`"$uninstaller`" --silent & ping -n 320 127.0.0.1 > nul" 300 $gone
        Test-Step 'uninstall' ($code -eq 0)
    }
    else {
        Test-Step 'there is an uninstaller to run' $false
    }

    Write-Line '-- left behind'
    Test-Step 'no service' (-not (Get-Service -Name $serviceName -ErrorAction SilentlyContinue))
    Test-Step 'no service process' (-not (Get-Process -Name 'disk-atlas-index' -ErrorAction SilentlyContinue))
    Test-Step 'no program folder' (-not (Test-Path -LiteralPath $install))
    Test-Step 'no Apps and features entry' (-not (Test-Path $uninstallKey))
    Test-Step 'no App Paths entry' (-not (Test-Path $appPathsKey))
    Test-Step 'the machine PATH is as before' ((Get-MachinePath) -ceq $pathBefore)
    Test-Step 'no sign-in entry' (-not (Get-SystemRunValue))
    $rules = @(Get-NetFirewallRule -Group 'Disk Atlas Hop' -ErrorAction SilentlyContinue |
            Get-NetFirewallApplicationFilter | Where-Object Program -like "$install*")
    Test-Step 'no firewall rule' ($rules.Count -eq 0)
    if (-not $dataBefore) { Test-Step 'no ProgramData\DiskAtlas' (-not (Test-Path -LiteralPath $data)) }

    # Whatever the uninstaller left is removed here, so the PC is as before even after a failure.
    if (Get-Service -Name $serviceName -ErrorAction SilentlyContinue) {
        Stop-Service -Name $serviceName -Force -ErrorAction SilentlyContinue
        sc.exe delete $serviceName | Out-Null
    }
    if (Test-Path -LiteralPath $install) { Remove-Item -LiteralPath $install -Recurse -Force -ErrorAction SilentlyContinue }
    Remove-Item $uninstallKey, $appPathsKey -Recurse -Force -ErrorAction SilentlyContinue
    Remove-ItemProperty -Path $systemRun -Name $runName -ErrorAction SilentlyContinue
    if ((Get-MachinePath) -cne $pathBefore) {
        $key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey($envKey, $true)
        try {
            $kind = $key.GetValueKind('Path')
            $current = $key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
            $kept = ($current -split ';' | Where-Object { $_ -ne $install }) -join ';'
            if ($kept -cne $current) {
                $key.SetValue('Path', $kept, $kind)
                Write-Line 'PATH: took the test folder out again'
            }
        }
        finally { $key.Dispose() }
    }
    Remove-Item -LiteralPath (Join-Path $Work 'step.out') -ErrorAction SilentlyContinue
    Write-Line "failed steps: $script:failed"
}
exit $script:failed
