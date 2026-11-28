# Y2 as a plan for tools/lanes (added 2026-11-28, after Y2 started on tools/y2/manager.ps1). Switching Y2 to the
# new supervisor: stop the y2 manager's manager.ps1, then in the y2-manager pane:
#   ordo spawn --name y2-super --cwd <repo>; ordo send y2-super "pwsh -NoLogo -ExecutionPolicy Bypass -File tools\lanes\launch.ps1 -Plan tools\y2\plan.psd1 -Lane S!"
# and restart the manager with tools\lanes\launch.ps1 -Plan tools\y2\plan.psd1 -Lane M.
@{
    Name = 'y2'; Title = 'Y2'
    Repo = 'X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas'
    Data = 'X:\disk-atlas-testing\y2-run'
    PlanDoc = '.claude/docs/y2-lanes.md'; Progress = '.claude/docs/y2-progress'
    Model = 'sonnet'; Manager = @{ Model = 'haiku'; Effort = 'low' }
    Env = @{ CARGO_BUILD_JOBS = '4' }; MinFreeGB = 6
    LaneOrder = @('H', 'T', 'D', 'L', 'B', 'U')
    Lanes = @{
        H = @{ Branch = 'y2-h-hfs'; Units = @('H2', 'H3', 'H1', 'H4', 'H5') }
        T = @{ Branch = 'y2-t-tabs'; Units = @('T1', 'T2', 'T3') }
        D = @{ Branch = 'y2-d-drag'; Units = @('D1', 'D2', 'D3', 'D4') }
        L = @{ Branch = 'y2-l-list'; Units = @('L1', 'L2', 'L3') }
        B = @{ Branch = 'y2-b-bars'; Units = @('B1', 'B2', 'B3') }
        U = @{ Branch = 'y2-u-settings'; Units = @('U1', 'U2', 'U3') }
    }
    Final = @{ Units = @('Z', 'Z2'); Pane = 'H' }
    Effort = @{
        H1 = 'medium'; H2 = 'high'; H3 = 'high'; H4 = 'high'; H5 = 'high'
        T1 = 'medium'; T2 = 'high'; T3 = 'high'
        D1 = 'high'; D2 = 'medium'; D3 = 'high'; D4 = 'high'
        L1 = 'high'; L2 = 'medium'; L3 = 'medium'
        B1 = 'medium'; B2 = 'medium'; B3 = 'high'
        U1 = 'medium'; U2 = 'medium'; U3 = 'high'
        Z = 'medium'; Z2 = 'medium'
    }
    OpusUnits = @()
    Prompts = @{
        Unit = 'Lane {lane} of {doc}. Do unit {unit} only. Read the Rules there, then {progress}/lane-{lower}.md if it exists, then spec §0, §1 and your lane''s section. The spec is approved: no process skills. Use the advisor only at the moments the Rules name. Questions for Julian: & "$env:DISK_ATLAS_LANES\ask.ps1" -Kind question -Text "..." [-Options a,b] [-Blocking]. End with the hand-off block and the ordo status the Rules name.'
        Resume = 'The previous session of unit {unit} ended without a hand-off (a crash, a usage limit or a full context). Start with git status and the last entry of {progress}/lane-{lower}.md: keep what is committed, finish what is missing, and do not redo work that is done.'
        Z = 'Unit Z of {doc}. Read the Rules and the Unit Z section there, then the last entry of each {progress}/lane-*.md. The spec is approved: no process skills. End with the hand-off block and the ordo status the Rules name.'
        Z2 = 'Unit Z2 of {doc} (the part of unit Z that Z handed off: the docs site and the hand-check list). Read the Rules and the Unit Z section there, then the Z entry in {progress}/lane-z.md. The spec is approved: no process skills. End with the hand-off block and the ordo status the Rules name.'
    }
}
