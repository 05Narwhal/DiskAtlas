# Y6 plan for the lane tooling in tools/lanes-next. The work is described in .claude/docs/y6-lanes.md and .claude/docs/y6/.
# NOT USED for now (Julian, 2026-12-24): Y6's lanes are added to the running Y5 plan by tools/y6/add-to-y5.ps1, see "Running inside Y5's run" in y6-lanes.md.
# Never start it while Y5's supervisor runs. Starting it later needs the steps P1 to P10, and the units already done taken out.
@{
    Name      = 'y6'
    Title     = 'Y6'
    Repo      = 'X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas'
    Data      = 'X:\disk-atlas-testing\y6-run'
    PlanDoc   = '.claude/docs/y6-lanes.md'
    Progress  = '.claude/docs/y6-progress'
    Transport = 'wmux'
    Model     = 'sonnet'
    AdvisorModel = 'opus'                  # the built-in advisor until P3 (advise.ps1) replaces it
    Manager   = @{ Model = 'sonnet'; Effort = 'medium'; Profile = 'main' }
    Wmux      = @{ Slots = 6; CoordinatorRatio = 0.35; Watch = 'below' }
    Env       = @{ CARGO_BUILD_JOBS = '4' }
    MinFreeGB = 6
    DevBranch = 'dev'
    GateOwners = @('hand-check', 'check-win')

    # Julian, 2026-12-23: start with 3, the manager goes up to 5 Claude lanes when the work is independent and usage allows it.
    MaxLanes  = 3

    AfterWake = 'tools/y5/fix-audio.ps1'

    Admin     = @{
        Allow      = @('tools/y6/*.ps1', 'X:/disk-atlas-testing/y6-*/*.ps1', 'tools/y4/check-win.ps1', 'tools/y3/check-ntfs.ps1')
        Roots      = @('X:\disk-atlas-testing')
        TimeoutMin = 90
    }

    LaneOrder = @('I', 'B', 'K', 'X', 'E', 'T', 'S')
    Lanes     = @{
        I = @{ Branch = 'y6-i-index';     Units = @('I1', 'I2', 'I3', 'I4', 'I5', 'I6', 'I7', 'I8') }
        B = @{ Branch = 'y6-b-bugs';      Units = @('B1', 'B2', 'B3', 'B4', 'B5', 'B6', 'B7', 'B8');             Wave = 2; StartAfter = @('I6') }
        K = @{ Branch = 'y6-k-proof';     Units = @('K1', 'K10', 'K7', 'K2', 'K3', 'K4', 'K5', 'K6', 'K8', 'K9'); Wave = 2; StartAfter = @('I6') }
        X = @{ Branch = 'y6-x-transfers'; Units = @('X1', 'X2', 'X3', 'X4', 'X5', 'X6');                   Wave = 3; StartAfter = @('I8', 'K7') }
        E = @{ Branch = 'y6-e-eject';     Units = @('E1', 'E2', 'E3', 'E4', 'E5', 'E6');                   Wave = 3; StartAfter = @('I6', 'B3') }
        T = @{ Branch = 'y6-t-tester';    Units = @('T1', 'T2');                                           Wave = 3; StartAfter = @('K6'); Profile = 'local' }
        S = @{ Branch = 'y6-s-split';     Units = @('S1', 'S2', 'S3');                                     Wave = 4; StartAfter = @('I8', 'B8', 'K9', 'X6', 'E6') }
    }
    Final     = @{ Units = @('Z'); Pane = 'I' }

    # Qwen takes nothing that touches a parser, a writer or the GPUI app.
    Tags      = @{ T1 = 'tester'; T2 = 'tester' }
    Effort    = @{
        I1 = 'medium'; I2 = 'high'; I3 = 'high'; I4 = 'medium'; I5 = 'high'; I6 = 'medium'; I7 = 'medium'; I8 = 'medium'
        B1 = 'medium'; B2 = 'medium'; B3 = 'medium'; B4 = 'high'; B5 = 'medium'; B6 = 'medium'; B7 = 'medium'; B8 = 'high'
        K1 = 'high'; K2 = 'medium'; K3 = 'high'; K4 = 'high'; K5 = 'medium'; K6 = 'medium'; K7 = 'medium'; K8 = 'high'; K9 = 'high'; K10 = 'medium'
        X1 = 'high'; X2 = 'high'; X3 = 'high'; X4 = 'high'; X5 = 'medium'; X6 = 'high'
        E1 = 'high'; E2 = 'medium'; E3 = 'medium'; E4 = 'high'; E5 = 'high'; E6 = 'medium'
        T1 = 'medium'; T2 = 'medium'
        S1 = 'high'; S2 = 'high'; S3 = 'medium'
        Z = 'high'
    }
    OpusUnits = @()

    # {lane} {lower} {unit} {doc} {progress} are filled in by launch.ps1.
    Prompts   = @{
        Unit   = 'Lane {lane} of {doc}. Do unit {unit} only. Read {doc} (rules and shared files), then .claude/docs/y6/lane-{lower}.md, then the last entry of {progress}/lane-{lower}.md if it exists. The plan is approved: no process skills, no subagents. First session of the lane: git worktree add .worktrees/y6-{lower} -b <your branch> dev. Questions go through tools\lanes-next\ask.ps1 with -Category technical, creative, scope, bug or irreversible; go on with reversible work while you wait. Set your status with tools\lanes-next\status.ps1. No Claude co-author or session lines in any commit. Exception, lane T: your units are in the last section of .claude/docs/y6/lane-k.md and your brief is tools\lanes-next\tester-brief.md; make no worktree and no branch and change no source file. End as the rules say: progress entry, Open block, hand-off block, status.'
        Resume = 'The previous session of unit {unit} ended without a hand-off. Start with git status (in your worktree and in your atlas-* worktrees under Libraries\Rust) and the last entry of {progress}/lane-{lower}.md. Keep what is there, finish what is missing, and do not redo finished work.'
        Z      = 'Unit Z of {doc}. Read the rules and the section "Unit Z: the gate", then the last entry of each {progress}/lane-*.md, and do its steps in order. The plan is approved: no process skills. Nothing is deleted, pushed or published before Julian answers through tools\lanes-next\ask.ps1. No Claude co-author or session lines in any commit. End with the hand-off block and the status the rules name.'
    }
}
