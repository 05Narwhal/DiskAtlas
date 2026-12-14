# Y5 rehearsal plan: two tiny lanes that exercise the whole tooling on Astera (a question to Julian, a hand-off, an admin job,
# the lane waves, the manager watchdog). Run it with tools\y5\REHEARSAL.md. Nothing here touches Disk Atlas code.
@{
    Name      = 'y5r'                       # session titles y5r-t, y5r-u, y5r-manager; worktrees .worktrees/y5r-<lane>
    Title     = 'Y5 rehearsal'
    Transport = 'astera'
    Repo      = 'X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas'
    Data      = 'X:\disk-atlas-testing\y5-rehearsal'
    PlanDoc   = 'tools/y5/rehearsal-plan.md'
    Progress  = 'tools/y5/rehearsal-progress'
    Model     = 'sonnet'
    Manager   = @{ Model = 'sonnet'; Effort = 'low' }
    Env       = @{}
    MinFreeGB = 2
    DevBranch = 'dev'
    GateOwners = @('hand-check')
    MaxLanes  = 1                           # one lane at a time: U waits for T's slot
    Admin     = @{
        Allow      = @('tools/y5/rehearsal-admin.ps1')
        Roots      = @('X:\disk-atlas-testing')
        TimeoutMin = 5
    }
    LaneOrder = @('T', 'U')
    Lanes     = @{
        T = @{ Branch = 'y5r-t'; Units = @('T1', 'T2') }
        U = @{ Branch = 'y5r-u'; Units = @('U1'); StartAfter = @('T1'); Wave = 2 }
    }
    Effort    = @{ T1 = 'low'; T2 = 'low'; U1 = 'low' }
    OpusUnits = @()
    Prompts   = @{
        Unit   = 'Lane {lane} of {doc}. Do unit {unit} only: read the Rules and your unit''s section in {doc} and do exactly that, nothing else. No process skills, no advisor. Progress file: {progress}/lane-{lower}.md.'
        Resume = 'The previous session of unit {unit} ended without a hand-off. Check git status and the progress file, keep what exists, finish the missing steps of your unit.'
    }
}
