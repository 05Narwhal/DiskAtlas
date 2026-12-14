# Y4 plan for the lane tooling in tools/lanes (see tools/lanes/README.md). Everything Y4-specific lives here.
@{
    Name      = 'y4'                       # pane prefix (y4-f, y4-manager, y4-super), worktrees .worktrees/y4-<lane>
    Title     = 'Y4'
    Repo      = 'X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas'
    Data      = 'X:\disk-atlas-testing\y4-run'   # supervisor log, events, answers, state, heartbeat
    PlanDoc   = '.claude/docs/y4-lanes.md'
    Progress  = '.claude/docs/y4-progress'
    Model     = 'sonnet'
    # Julian, 2026-12-02: Sonnet, not Haiku (Y3's Haiku paraphrased and misfiled his answers).
    Manager   = @{ Model = 'sonnet'; Effort = 'low' }
    Env       = @{ CARGO_BUILD_JOBS = '3' }  # six lanes on 24 threads
    MinFreeGB = 6                          # no unit is (re)launched while less RAM than this is free
    DevBranch = 'dev'
    GateOwners = @('hand-check', 'check-win')  # owners besides units that an 'unverified' Open item may have

    # The admin lane. Julian, 2026-12-02: every elevated script of the plan and of the lanes' test folders runs
    # without asking; only a free -Command needs his "Run". Roots: folders outside the repo whose .ps1 may be jobs.
    Admin     = @{
        Allow      = @('tools/y4/*.ps1', 'X:/disk-atlas-testing/y4-*/*.ps1', 'tools/y3/check-ntfs.ps1', 'tools/make-bitlocker-test-vhd.ps1')
        Roots      = @('X:\disk-atlas-testing')
        TimeoutMin = 90
    }

    Ordo      = @{ CenterW = 660; CenterH = 300 }

    LaneOrder = @('F', 'E', 'X', 'B', 'C', 'U')
    Lanes     = @{
        F = @{ Branch = 'y4-f-fat';    Units = @('F0', 'F1', 'F2', 'F3', 'F4', 'F5', 'F6', 'F7', 'F8') }
        E = @{ Branch = 'y4-e-ext';    Units = @('E0', 'E1', 'E2', 'E3', 'E4', 'E5', 'E6', 'E7', 'E8', 'E9') }
        X = @{ Branch = 'y4-x-xfs';    Units = @('X0', 'X1', 'X2', 'X3', 'X4', 'X7', 'X5', 'X6', 'X8', 'X9') }  # X7 right after X4: F8 needs it
        B = @{ Branch = 'y4-b-btrfs';  Units = @('B0', 'B1', 'B2', 'B3', 'B4', 'B5', 'B6', 'B7') }
        C = @{ Branch = 'y4-c-crypt';  Units = @('C0', 'C1', 'C2', 'C3', 'C4', 'C5', 'C6', 'C7', 'C8') }
        U = @{ Branch = 'y4-u-app';    Units = @('U1', 'U2', 'U3', 'U4', 'U5', 'U6', 'U7', 'U8', 'U9') }
    }
    Final     = @{ Units = @('Z', 'Z2', 'Z3'); Pane = 'F' }
    Effort    = @{
        F0 = 'medium'; F1 = 'high'; F2 = 'high'; F3 = 'high'; F4 = 'high'; F5 = 'high'; F6 = 'high'; F7 = 'high'; F8 = 'high'
        E0 = 'high'; E1 = 'high'; E2 = 'high'; E3 = 'high'; E4 = 'high'; E5 = 'high'; E6 = 'high'; E7 = 'medium'; E8 = 'high'; E9 = 'high'
        X0 = 'medium'; X1 = 'high'; X2 = 'high'; X3 = 'high'; X4 = 'high'; X5 = 'high'; X6 = 'high'; X7 = 'high'; X8 = 'high'; X9 = 'high'
        B0 = 'medium'; B1 = 'high'; B2 = 'high'; B3 = 'high'; B4 = 'high'; B5 = 'high'; B6 = 'high'; B7 = 'high'
        C0 = 'medium'; C1 = 'high'; C2 = 'high'; C3 = 'high'; C4 = 'high'; C5 = 'high'; C6 = 'high'; C7 = 'high'; C8 = 'high'
        U1 = 'high'; U2 = 'high'; U3 = 'medium'; U4 = 'high'; U5 = 'high'; U6 = 'high'; U7 = 'high'; U8 = 'high'; U9 = 'medium'
        Z = 'high'; Z2 = 'high'; Z3 = 'high'
    }
    OpusUnits = @()                        # Julian, 2026-12-02: none

    # {lane} {lower} {unit} {doc} {progress} are filled in by launch.ps1.
    Prompts   = @{
        Unit   = 'Lane {lane} of {doc}. Do unit {unit} only. Read the Rules there, then {progress}/lane-{lower}.md if it exists, then your design''s §0 and the sections your unit names in the Units table. The design is approved: no process skills. Use the advisor at the moments the Rules name. Questions and reviews for Julian go through tools\lanes\ask.ps1 as the Rules say; elevated work goes to the admin runner (ask.ps1 -Kind admin), never to Julian. No Claude co-author or session lines in any commit. End with your progress entry and its Open block, the hand-off block and the ordo status the Rules name.'
        Resume = 'The previous session of unit {unit} ended without a hand-off (a crash, a usage limit or a full context). Start with git status (in your worktree and in your sibling atlas-* worktrees under Libraries\Rust, which may hold uncommitted work) and the last entry of {progress}/lane-{lower}.md: keep what is committed and what is uncommitted, finish what is missing, and do not redo work that is done.'
        Z      = 'Unit Z of {doc}. Read the Rules and the Unit Z section there, then the last entry of each {progress}/lane-*.md, and resolve every carried item listed below as the Unit Z section says, then its steps 2 to 6 in order. The design is approved: no process skills. Questions and reviews for Julian go through tools\lanes\ask.ps1; nothing is pushed or published before Julian answers "Publish". No Claude co-author or session lines in any commit. End with the hand-off block and the ordo status the Rules name.'
        Z2     = 'Unit Z2 of {doc} (the part of unit Z that Z handed off). Read the Rules and the Unit Z section there, then the Z entry in {progress}/lane-z.md. The design is approved: no process skills. Nothing is pushed or published before Julian answers "Publish". End with your Open block (items only to hand-check or Julian), the hand-off block and the ordo status the Rules name.'
        Z3     = 'Unit Z3 of {doc} (what Z2 handed off). Read the Rules and the Unit Z section there, then the Z and Z2 entries in {progress}/lane-z.md. The design is approved: no process skills. Nothing is pushed or published before Julian answers "Publish". End with your Open block (items only to hand-check or Julian), the hand-off block and the ordo status the Rules name.'
    }
}
